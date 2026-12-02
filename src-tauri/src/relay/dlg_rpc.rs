//! 폰의 작업 위임 허용·거부 — `dlg_requests`·`dlg_decide`(0.13.0, caps `dlgreq1`, 규격 docs/RELAY.md §4-10). 요청·상태 기계는 `crate::delegate_job`.
//!
//! 이미지(`img_rpc` · §4-9)와 같은 틀이고 더 좁다:
//! - **`hello.p.caps` 에 `dlgreq1` 을 실은 통로에서만** 받는다(아니면 예전과 같은 `unknown_method`). PC 는 그 클라이언트의 `hello.r.caps` 에
//!   **PC 설정 "작업 위임 폰에서도 허용·거부"(기본 켬) ∧ 그 기기의 기기 관리 권한(`grants::approve_ok`)** 일 때만 `dlgreq1` 을 되돌려 싣는다.
//! - 판정은 PC 허용 창과 같은 함수(`delegate_job::decide_by`) — 먼저 답한 쪽만. **쓰기 범위는 폰에서 허용하지 못한다**(`dlg_pc_only` — 거부는 된다).
//!   [허용]은 폰이 본 글의 digest · "폰 답 받기 멈춤" · (Claude 요청이면) 그 세션의 폰 답 막기 · 과금 게이트 · 방향 꺼짐 · 하루 상한을 통과해야 한다.
//! - `dlg_requests` 는 읽기(재전송 기억 안 함), `dlg_decide` 는 `xid1` 재전송 기억에 든다.
//! - 응답에 경로(첨부는 프로젝트 기준 상대 경로만)·세션 ID·위임받은 쪽 출력이 없다. 첨부 내용은 앞 2,000자만(전문은 PC 화면).
//! - 푸시(내용 없음): 이미지와 같은 서버 값 `allow`·`allow_long` — `dlgreq1` 을 알린 자격 기기에만, 20초에 한 번 · 하루 30번.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::grants;
use super::rpc::SchedRej;
use crate::delegate_job::{self, Job};
use crate::delegate_policy::Agent;
use crate::image_job::{state, By, DecideErr};
use crate::{db, text, time};

pub const LIST: &str = "dlg_requests";
pub const DECIDE: &str = "dlg_decide";
pub const METHODS: [&str; 2] = [LIST, DECIDE];
pub const P_MAX: usize = 1024;
pub const RECENT_MS: i64 = 30 * 60_000;
pub const RECENT_MAX: usize = 20;
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 20;
/// 푸시 종류 — 서버가 이미 아는 값(이미지와 같다)
pub const PUSH_NEW: &str = "allow";
pub const PUSH_REMIND: &str = "allow_long";
pub const PUSH_GAP: Duration = Duration::from_secs(20);
pub const PUSH_DAILY: usize = 30;
/// 첨부 내용 미리 보기(글자)
pub const FILE_HEAD: usize = 2_000;
const CAPS_META: &str = "dlg.caps.";
const DIGEST_TAG: &str = "dlgreq1";

pub const REASON_CODES: [&str; 10] = ["no_permission", "dlg_off", "not_found", "dlg_closed", "dlg_expired", "dlg_digest", "dlg_gate", "dlg_pc_only", "paused", "session_blocked"];

const TOO_BIG: &str = "요청이 너무 큽니다";
const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const OFF: &str = "PC 에서 폰의 작업 위임 허용을 꺼 둠";
const NO_PERMISSION: &str = "이 기기에는 기기 관리 권한이 없습니다 — PC 에서 허용해 주세요";
const NOT_FOUND: &str = "요청이 없습니다";
const CLOSED: &str = "이미 처리된 요청입니다";
const EXPIRED: &str = "30분이 지나 취소된 요청입니다";
const DIGEST: &str = "PC 의 요청과 내용이 다릅니다 — 목록을 새로 받아 주세요";
const PAUSED: &str = "PC 에서 폰 답 받기를 멈춤 — 거부만 할 수 있습니다";
const SESSION_BLOCKED: &str = "PC 에서 이 세션의 폰 답을 막아 둠 — 거부만 할 수 있습니다";
const PC_ONLY: &str = "쓰기 범위 요청은 PC 에서만 허용할 수 있습니다 — 폰에서는 거부만 됩니다";

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(msg: impl Into<String>, reason: &'static str) -> SchedRej {
    debug_assert!(REASON_CODES.contains(&reason), "모르는 사유 코드 {reason}");
    SchedRej("rejected", msg.into(), Some(reason))
}

pub fn phone_on(conn: &Connection) -> bool {
    db::setting_i64(conn, delegate_job::PHONE_SETTING, 1) != 0
}

pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == delegate_job::PHONE_SETTING).then_some(value == 0 || value == 1)
}

pub fn eligible(conn: &Connection, pid: &str) -> bool {
    phone_on(conn) && grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g))
}

pub fn note_caps(conn: &Connection, pid: &str, announced: bool) {
    let key = format!("{CAPS_META}{pid}");
    let was = db::get_meta(conn, &key).as_deref() == Some("1");
    if was != announced {
        let _ = db::set_meta(conn, &key, if announced { "1" } else { "0" });
    }
}

fn announced(conn: &Connection, pid: &str) -> bool {
    db::get_meta(conn, &format!("{CAPS_META}{pid}")).as_deref() == Some("1")
}

/// 폰이 본 요청의 digest — SHA-256(UTF-8 `"dlgreq1\n"` ‖ 칸마다 `<UTF-8 바이트 길이(10진)>:<칸>,`) 소문자 16진 64자. 칸 순서: id · from · to · kind · scope ·
/// effort · limit_min(10진) · task · context · 첨부마다 path · sha256. 길이를 앞에 붙여 줄바꿈이 든 칸끼리 경계가 섞이지 않는다.
/// 폰은 자기가 그린 칸으로 다시 계산해 `dlg_decide{allow:true}` 에 싣는다
pub fn digest(j: &Job) -> String {
    let mut h = Sha256::new();
    let limit = j.limit_min.to_string();
    let mut parts: Vec<&str> = vec![&j.id, &j.from, &j.to, &j.kind, &j.scope, &j.effort, &limit, &j.task, &j.context];
    for f in &j.files {
        parts.push(&f.path);
        parts.push(&f.sha256);
    }
    h.update(DIGEST_TAG.as_bytes());
    h.update(b"\n");
    for part in parts {
        h.update(part.len().to_string().as_bytes());
        h.update(b":");
        h.update(part.as_bytes());
        h.update(b",");
    }
    super::hex(&h.finalize())
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Default)]
pub struct Limit {
    by_pid: HashMap<String, VecDeque<Instant>>,
}

impl Limit {
    fn admit(&mut self, pid: &str, now: Instant) -> bool {
        self.by_pid.retain(|_, q| q.back().is_some_and(|t| now.saturating_duration_since(*t) < WINDOW));
        let q = self.by_pid.entry(pid.to_string()).or_default();
        while q.front().is_some_and(|t| now.saturating_duration_since(*t) >= WINDOW) {
            q.pop_front();
        }
        if q.len() >= PER_WINDOW {
            return false;
        }
        q.push_back(now);
        true
    }
}

fn item(dir: &Path, j: &Job, now: i64) -> Value {
    let end = j.created_ms + delegate_job::APPROVE_WAIT_MS;
    let to = j.target().unwrap_or(Agent::Codex);
    let gate = delegate_job::gate_peek(dir, j, now);
    json!({
        "id": j.id,
        "from": j.from,
        "to": j.to,
        "session": text::clip(&j.session_name, 40),
        "verified": j.verified,
        "kind": j.kind,
        "kind_label": delegate_job::kind_label(&j.kind),
        "scope": j.scope,
        "scope_note": delegate_job::scope_note(&j.scope),
        "effort": j.effort,
        "limit_min": j.limit_min,
        "task": j.task,
        "context": j.context,
        "files": j.files.iter().map(|f| json!({"path": f.path, "bytes": f.bytes, "sha256": f.sha256, "head": text::clip(&f.text, FILE_HEAD)})).collect::<Vec<_>>(),
        "pii": j.pii,
        "policy": j.policy.as_ref().map(|p| json!({"best": p.best, "for_caller": p.for_caller, "rule": p.rule, "reasons": p.reasons})),
        "pc_only": j.scope == "write",
        "created_at": time::iso_from_ms(j.created_ms),
        "expires_at": time::iso_from_ms(end),
        "ttl_s": ((end - now).max(0)) / 1000,
        "billing": delegate_job::billing_note(to),
        "route": delegate_job::route_note(to, &j.scope),
        "privacy": delegate_job::privacy_note(to),
        "gate": gate.as_ref().map(|(code, msg)| json!({"code": code, "msg": msg})),
        "digest": digest(j),
    })
}

fn closed_at(j: &Job) -> Option<i64> {
    if j.state == state::PENDING || j.task.is_empty() {
        return None;
    }
    j.decided_ms.or(j.finished_ms)
}

pub fn list(dir: &Path, pid: &str, now: i64) -> Value {
    list_with(dir, pid, now, crate::delegate_auto::snapshot().as_ref())
}

pub fn list_with(dir: &Path, pid: &str, now: i64, auto: Option<&crate::delegate_auto::Grant>) -> Value {
    let jobs = delegate_job::all_jobs(dir);
    let open: Vec<&Job> = jobs.iter().filter(|j| j.state == state::PENDING && now - j.created_ms <= delegate_job::APPROVE_WAIT_MS).collect();
    let mut recent: Vec<(&Job, i64)> = jobs.iter().filter_map(|j| closed_at(j).filter(|at| now - at <= RECENT_MS).map(|at| (j, at))).collect();
    recent.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.id.cmp(&a.0.id)));
    recent.truncate(RECENT_MAX);
    let flags = delegate_job::flags_in(dir);
    let mut v = json!({
        "now": time::iso_from_ms(now),
        "enabled": {"claude": flags.claude, "codex": flags.codex},
        "items": open.iter().map(|j| item(dir, j, now)).collect::<Vec<_>>(),
        "recent": recent.iter().map(|(j, at)| {
            let auto = crate::delegate_auto::is_auto(j);
            let mut r = json!({
                "id": j.id,
                "state": j.state,
                "from": j.from,
                "to": j.to,
                "kind": j.kind,
                "by": if auto { Some(delegate_job::BY_DESKTOP) } else { j.decided_by.as_deref() },
                "mine": j.decided_dev.as_deref() == Some(pid),
                "at": time::iso_from_ms(*at),
            });
            if auto {
                r["auto"] = json!(true);
            }
            r
        }).collect::<Vec<_>>(),
    });
    if let Some(a) = crate::delegate_auto::phone_view(auto, &jobs, now) {
        v["auto_allow"] = a;
    }
    v
}

fn session_blocked(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode FROM conoti_session WHERE session_id = ?1", params![sid], |r| r.get::<_, i64>(0)).optional().ok().flatten() == Some(1)
}

/// `dlg_decide {id, allow, digest?}` — 성공 `{id, state}`
pub fn decide(conn: &Connection, dir: &Path, p: &Value, pid: &str, now: i64, gate: &dyn Fn(Agent) -> Result<(), String>) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let id = o.get("id").and_then(Value::as_str).filter(|s| delegate_job::valid_id(s)).ok_or_else(|| bad("id"))?;
    let allow = o.get("allow").and_then(Value::as_bool).ok_or_else(|| bad("allow"))?;
    let seen = match o.get("digest") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if valid_hex64(s) => Some(s.as_str()),
        Some(_) => return Err(bad("digest")),
    };
    if allow && seen.is_none() {
        return Err(bad("digest"));
    }
    let j = delegate_job::read_job(dir, id).ok_or_else(|| rejected(NOT_FOUND, "not_found"))?;
    if j.state == state::EXPIRED || (j.state == state::PENDING && now - j.created_ms > delegate_job::APPROVE_WAIT_MS) {
        return Err(rejected(EXPIRED, "dlg_expired"));
    }
    if j.state != state::PENDING {
        return Err(rejected(CLOSED, "dlg_closed"));
    }
    let g = if allow {
        if j.scope == "write" {
            return Err(rejected(PC_ONLY, "dlg_pc_only"));
        }
        if crate::conoti::flag(conn, "conoti.paused") {
            return Err(rejected(PAUSED, "paused"));
        }
        if j.from == "claude" && session_blocked(conn, &j.session_id) {
            return Err(rejected(SESSION_BLOCKED, "session_blocked"));
        }
        if seen != Some(digest(&j).as_str()) {
            return Err(rejected(DIGEST, "dlg_digest"));
        }
        j.target().map(gate).unwrap_or(Err("대상을 알 수 없습니다".into()))
    } else {
        Ok(())
    };
    match delegate_job::decide_by(dir, id, allow, now, g, By::Phone(pid)) {
        Ok(j) => Ok(json!({"id": j.id, "state": j.state})),
        Err(DecideErr::Closed) => Err(rejected(CLOSED, "dlg_closed")),
        Err(DecideErr::Expired) => Err(rejected(EXPIRED, "dlg_expired")),
        Err(DecideErr::BadId | DecideErr::NotFound) => Err(rejected(NOT_FOUND, "not_found")),
        Err(DecideErr::Gate(msg)) => Err(rejected(msg, "dlg_gate")),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn call(
    conn: &Connection,
    m: &str,
    p: &Value,
    pid: &str,
    limit: &Mutex<Limit>,
    dir: &Path,
    now_ms: i64,
    now: Instant,
    gate: &dyn Fn(Agent) -> Result<(), String>,
) -> (Result<Value, SchedRej>, bool) {
    if !serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX) {
        return (Err(SchedRej("bad_request", TOO_BIG.into(), None)), false);
    }
    if !limit.lock().map(|mut l| l.admit(pid, now)).unwrap_or(false) {
        return (Err(SchedRej("busy", BUSY.into(), None)), false);
    }
    if !(p.is_null() || p.is_object()) {
        return (Err(bad("p")), false);
    }
    if !phone_on(conn) {
        return (Err(rejected(OFF, "dlg_off")), false);
    }
    if !grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g)) {
        return (Err(rejected(NO_PERMISSION, "no_permission")), false);
    }
    match m {
        LIST => (Ok(list(dir, pid, now_ms)), false),
        DECIDE => {
            let r = decide(conn, dir, p, pid, now_ms, gate);
            let changed = r.is_ok();
            (r, changed)
        }
        _ => (Err(("unknown_method", "모르는 요청".to_string()).into()), false),
    }
}

pub fn log_line(m: &str, p: &Value) -> String {
    match (m, p["allow"].as_bool()) {
        (DECIDE, Some(true)) => "dlg_decide allow".into(),
        (DECIDE, _) => "dlg_decide deny".into(),
        _ => m.to_string(),
    }
}

/// 작업 위임 푸시를 받을 티켓 — `dlgreq1` 을 알린 자격 기기만, 계정마다 가장 최근에 본 기기 하나. 그 계정의 자격 기기가 연결돼 있으면 보내지 않는다
pub fn push_targets(conn: &Connection, connected: &HashSet<String>) -> Vec<String> {
    if !phone_on(conn) || !super::push_enabled(conn) {
        return Vec::new();
    }
    let mut by_acct: HashMap<String, (String, String)> = HashMap::new();
    let mut live: HashSet<String> = HashSet::new();
    for g in grants::load_all(conn) {
        if !announced(conn, &g.pid) || !grants::approve_ok(conn, &g) {
            continue;
        }
        let key = g.acct.clone().unwrap_or_else(|| g.pid.clone());
        if connected.contains(&g.pid) {
            live.insert(key);
            continue;
        }
        let Some(t) = g.ticket.clone() else { continue };
        let seen = g.last_seen.clone().unwrap_or_default();
        match by_acct.get(&key) {
            Some((s, _)) if *s >= seen => {}
            _ => {
                by_acct.insert(key, (seen, t));
            }
        }
    }
    let mut out: Vec<(String, String)> = by_acct.into_iter().filter(|(k, _)| !live.contains(k)).map(|(k, (_, t))| (k, t)).collect();
    out.sort();
    out.into_iter().map(|(_, t)| t).collect()
}

#[derive(Default)]
pub struct PushGate {
    last: Option<Instant>,
    day: String,
    sent: usize,
}

impl PushGate {
    pub fn ready(&self, now: Instant) -> bool {
        self.last.is_none_or(|t| now.saturating_duration_since(t) >= PUSH_GAP)
    }

    pub fn take(&mut self, kinds: &[&'static str], now: Instant, day: &str) -> Option<&'static str> {
        if kinds.is_empty() {
            return None;
        }
        if self.day != day {
            self.day = day.to_string();
            self.sent = 0;
        }
        if self.sent >= PUSH_DAILY {
            return None;
        }
        self.sent += 1;
        self.last = Some(now);
        Some(if kinds.contains(&PUSH_NEW) { PUSH_NEW } else { PUSH_REMIND })
    }
}

#[cfg(test)]
#[path = "dlg_rpc_tests.rs"]
mod tests;
