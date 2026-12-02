//! 폰의 이미지 위임 허용·거부 — `img_requests`·`img_decide`(0.13.0, caps `imgreq1`, 규격 docs/RELAY.md §4-9). 요청·상태 기계는 `crate::image_job`.
//!
//! - **`hello.p.caps` 에 `imgreq1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 **PC 설정 "폰에서도 허용·거부"(기본 켬) ∧ 그 기기의 기기 관리 권한이 지금 살아 있을 때**(`grants::approve_ok` — 저장값 ·
//!   종류 확정 · 서버 보류 아님 · 실효 단계 manage = 답·예약·관리 모두) 만 `imgreq1` 을 되돌려 싣는다. 요청마다 같은 판정을 다시 한다.
//! - 판정은 PC 허용 창과 **같은 함수**(`image_job::decide_by`) — 상태 파일 잠금 안에서 `pending`·30분 안을 다시 보므로 먼저 답한 쪽만 적용되고
//!   늦은 쪽은 `img_closed`. [허용]은 폰이 본 글의 digest · "폰 답 받기 멈춤" · 그 세션의 폰 답 막기 · 과금 게이트 · 꺼 둠 · 하루 상한을 통과해야 한다.
//!   **거부는 자격 있는 기기면 늘 된다**(digest·게이트와 무관).
//! - 검사 순서: 크기 → 횟수(`busy`) → 형식(`bad_request` — 칸 이름만) → 설정(`img_off`) → 기기 자격(`no_permission`) → 요청(`not_found`·`img_closed`·
//!   `img_expired`) → (허용만) `paused` · `session_blocked` · `img_digest` · `img_gate`. 사유 코드는 오류 프레임 최상위 `reason_code`.
//! - `img_requests` 는 읽기(재전송 기억 안 함), `img_decide` 는 `xid1` 재전송 기억에 든다(같은 `x`·같은 본문 = 처음 성공 응답 — `transport::XID_METHODS`).
//! - 응답·오류에 경로·파일·세션 ID·Codex 출력이 없다. 오류 글(`msg`)은 고정 문구(과금 게이트 까닭만 앱이 지은 글).
//! - 푸시(내용 없음): 새 대기 요청 `k:"allow"` · 만료 5분 전 `k:"allow_long"`(서버의 고정 문구) — **`imgreq1` 을 알린 적 있는 자격 기기**의 티켓에만,
//!   20초에 한 번 · 하루 [`PUSH_DAILY`] 번까지([`PushGate`]). 세션이 요청을 쏟아내도 열린 요청 상한(세션 3 · 전체 10)과 이 간격이 그대로다.
//!   PC 의 "항상 허용"(`crate::image_auto`)은 자동 처리 때 푸시하지 않고 멈춤 `img_auto_pause` · 끝남 `img_auto_end` 때만 같은 길로 보낸다.
//! - 항상 허용은 **폰에서 켜거나 바꿀 수 없다** — 목록에 읽기 칸 `auto_allow`(켜져 있거나 멈췄을 때만 · 세션 ID·요청 글 없음)만 싣는다.
//!   항상 허용으로 허용된 요청은 `recent` 에 `by:"desktop"` + `auto:true` 로 보인다(`by` 의 값은 늘리지 않는다).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::grants;
use super::rpc::SchedRej;
use crate::image_job::{self, state, By, DecideErr, Job};
use crate::{db, text, time};

pub const LIST: &str = "img_requests";
pub const DECIDE: &str = "img_decide";
pub const METHODS: [&str; 2] = [LIST, DECIDE];
/// PC 설정 "폰에서도 허용·거부 받기"(`setting.image_phone` — 0 끔 · 1 켬, 기본 켬). 켜도 기기 관리 권한이 있는 기기만 된다
pub const SETTING: &str = "image_phone";
/// 요청 본문(`p`) 직렬화 바이트 상한
pub const P_MAX: usize = 1024;
/// 닫힌 요청을 목록 `recent` 에 보이는 시간 · 개수
pub const RECENT_MS: i64 = 30 * 60_000;
pub const RECENT_MAX: usize = 20;
/// 기기마다 이 창에 [`PER_WINDOW`] 건까지(목록·답 합쳐서)
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 20;
/// 푸시 종류(서버가 이미 아는 값 — 응답 대기 알림 통): 새 허용 대기 · 오래된 대기 재알림
pub const PUSH_NEW: &str = "allow";
pub const PUSH_REMIND: &str = "allow_long";
/// 이미지 요청 푸시 간격 · 하루 상한(이 PC 에서 — 서버는 따로 사용자당 15초 3회 · 하루 300)
pub const PUSH_GAP: Duration = Duration::from_secs(20);
/// 한 번에 하나만 보낼 때 고르는 순서
const PUSH_ORDER: [&str; 4] = [PUSH_NEW, crate::image_auto::PUSH_PAUSE, crate::image_auto::PUSH_END, PUSH_REMIND];
pub const PUSH_DAILY: usize = 30;
/// 기기가 `imgreq1` 을 알렸다는 표시(meta `img.caps.<pid>` = 1) — 푸시는 이 기기들에만(옛 폰 앱에는 할 수 없는 알림을 보내지 않는다)
const CAPS_META: &str = "img.caps.";
/// digest 머리(규격 §4-9)
const DIGEST_TAG: &str = "imgreq1";

/// 거절 사유 코드(오류 프레임 최상위 `reason_code`) — 폰은 모르는 값이면 `msg` 를 그대로 보인다
pub const REASON_CODES: [&str; 9] = ["no_permission", "img_off", "not_found", "img_closed", "img_expired", "img_digest", "img_gate", "paused", "session_blocked"];

const TOO_BIG: &str = "요청이 너무 큽니다";
const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const OFF: &str = "PC 에서 폰의 이미지 요청 허용을 꺼 둠";
const NO_PERMISSION: &str = "이 기기에는 기기 관리 권한이 없습니다 — PC 에서 허용해 주세요";
const NOT_FOUND: &str = "요청이 없습니다";
const CLOSED: &str = "이미 처리된 요청입니다";
const EXPIRED: &str = "30분이 지나 취소된 요청입니다";
const DIGEST: &str = "PC 의 요청과 내용이 다릅니다 — 목록을 새로 받아 주세요";
const PAUSED: &str = "PC 에서 폰 답 받기를 멈춤 — 거부만 할 수 있습니다";
const SESSION_BLOCKED: &str = "PC 에서 이 세션의 폰 답을 막아 둠 — 거부만 할 수 있습니다";

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(msg: impl Into<String>, reason: &'static str) -> SchedRej {
    debug_assert!(REASON_CODES.contains(&reason), "모르는 사유 코드 {reason}");
    SchedRej("rejected", msg.into(), Some(reason))
}

// ── 설정 · 자격 ──────────────────────────────────────────────────────────────

pub fn phone_on(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING, 1) != 0
}

/// PC 화면의 숫자 설정 허용 목록(api.rs)이 부른다 — 이 모듈의 키면 Some(값이 맞나). 폰 rpc 에는 설정을 바꾸는 길이 없다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING).then_some(value == 0 || value == 1)
}

/// 이 기기가 지금 이미지 요청에 답할 수 있나 — 설정 켬 ∧ 기기 관리 권한(`grants::approve_ok`)
pub fn eligible(conn: &Connection, pid: &str) -> bool {
    phone_on(conn) && grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g))
}

/// 인사(caps 를 보낸 클라이언트)마다 — 이 기기가 `imgreq1` 을 알렸는지 적는다(바뀔 때만 쓴다). 푸시 대상 고르기에만 쓴다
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

// ── digest · pc ───────────────────────────────────────────────────────────────

/// 폰이 본 요청의 digest — SHA-256(UTF-8 `"imgreq1\n" ‖ id ‖ "\n" ‖ size ‖ "\n" ‖ out_name ‖ "\n" ‖ prompt`) 소문자 16진 64자.
/// 폰은 **자기가 그린 칸으로 다시 계산해** `img_decide{allow:true}` 에 싣는다(PC 가 준 `digest` 를 그대로 되돌리지 않는다)
pub fn digest(id: &str, size: &str, out_name: &str, prompt: &str) -> String {
    let mut h = Sha256::new();
    for (i, part) in [DIGEST_TAG, id, size, out_name, prompt].iter().enumerate() {
        if i > 0 {
            h.update(b"\n");
        }
        h.update(part.as_bytes());
    }
    super::hex(&h.finalize())
}

fn job_digest(j: &Job) -> String {
    digest(&j.id, &j.size, &j.out_name, &j.prompt)
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 푸시 data 의 `pc`(응답 대기 알림 — 서버는 형식만 본다): 환경 id(ULID, 대문자)의 SHA-256 앞 5바이트를 RFC 4648 base32 소문자 8자(패딩 없음)
pub fn pc_tag(env_id: &str) -> String {
    const A: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let d = Sha256::digest(env_id.to_ascii_uppercase().as_bytes());
    let n = d[..5].iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
    (0..8).map(|i| A[((n >> (35 - 5 * i)) & 31) as usize] as char).collect()
}

// ── 요청 횟수 ─────────────────────────────────────────────────────────────────

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::img_limit`)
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

// ── 목록 ──────────────────────────────────────────────────────────────────────

/// 허용 창 하나 — PC 허용 창과 같은 칸(요청 글 전문 · 크기 · 파일 이름 · 실행 경로 · 과금 · 전송 고지 · 세션 확인 여부)
fn item(j: &Job, now: i64, gate: &Option<(&'static str, String)>) -> Value {
    let end = j.created_ms + image_job::APPROVE_WAIT_MS;
    json!({
        "id": j.id,
        "session": text::clip(&j.session_name, 40),
        "verified": j.verified,
        "prompt": j.prompt,
        "size": j.size,
        "out_name": j.out_name,
        "created_at": time::iso_from_ms(j.created_ms),
        "expires_at": time::iso_from_ms(end),
        "ttl_s": ((end - now).max(0)) / 1000,
        "billing": image_job::BILLING_NOTE,
        "route": image_job::ROUTE_NOTE,
        "privacy": image_job::PRIVACY_NOTE,
        "gate": gate.as_ref().map(|(code, msg)| json!({"code": code, "msg": msg})),
        "digest": job_digest(j),
    })
}

/// 허용 창에 올라왔다가 닫힌 시각 — 검사에 걸려 처음부터 거절된 요청(글을 남기지 않는다)은 None
fn closed_at(j: &Job) -> Option<i64> {
    if j.state == state::PENDING || j.prompt.is_empty() {
        return None;
    }
    j.decided_ms.or(j.finished_ms)
}

/// `img_requests` 응답 — 지금 대기(오래된 것부터) + 최근 30분 안에 닫힌 것(최근 것부터, 상태·답한 곳만) + 항상 허용 상태(있을 때만)
pub fn list(dir: &Path, pid: &str, now: i64) -> Value {
    list_with(dir, pid, now, crate::image_auto::snapshot().as_ref())
}

/// [`list`] — 항상 허용 상태를 넘겨받는다(시험)
pub fn list_with(dir: &Path, pid: &str, now: i64, auto: Option<&crate::image_auto::Grant>) -> Value {
    let jobs = image_job::all_jobs(dir);
    let open: Vec<&Job> = jobs.iter().filter(|j| j.state == state::PENDING && now - j.created_ms <= image_job::APPROVE_WAIT_MS).collect();
    let gate = if open.is_empty() { None } else { image_job::gate_peek(dir, now) };
    let mut recent: Vec<(&Job, i64)> = jobs.iter().filter_map(|j| closed_at(j).filter(|at| now - at <= RECENT_MS).map(|at| (j, at))).collect();
    recent.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.id.cmp(&a.0.id)));
    recent.truncate(RECENT_MAX);
    let mut v = json!({
        "now": time::iso_from_ms(now),
        "enabled": image_job::enabled_in(dir),
        "items": open.iter().map(|j| item(j, now, &gate)).collect::<Vec<_>>(),
        "recent": recent.iter().map(|(j, at)| {
            let auto = crate::image_auto::is_auto(j);
            let mut r = json!({
                "id": j.id,
                "state": j.state,
                "by": if auto { Some(image_job::BY_DESKTOP) } else { j.decided_by.as_deref() },
                "mine": j.decided_dev.as_deref() == Some(pid),
                "at": time::iso_from_ms(*at),
            });
            if auto {
                r["auto"] = json!(true);
            }
            r
        }).collect::<Vec<_>>(),
    });
    // 가산 칸 — 항상 허용이 없으면 싣지 않는다(예전 바이트 그대로)
    if let Some(a) = crate::image_auto::phone_view(auto, &jobs, now) {
        v["auto_allow"] = a;
    }
    v
}

// ── 답 ────────────────────────────────────────────────────────────────────────

/// 그 세션의 폰 답을 막아 두었나(`conoti_session.mode = 1` — PC 화면의 세션별 막기)
fn session_blocked(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode FROM conoti_session WHERE session_id = ?1", params![sid], |r| r.get::<_, i64>(0)).optional().ok().flatten() == Some(1)
}

/// `img_decide {id, allow, digest?}` — 성공 `{id, state}`(approved · denied)
pub fn decide(conn: &Connection, dir: &Path, p: &Value, pid: &str, now: i64, billing: &dyn Fn() -> Result<(), String>) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let id = o.get("id").and_then(Value::as_str).filter(|s| image_job::valid_id(s)).ok_or_else(|| bad("id"))?;
    let allow = o.get("allow").and_then(Value::as_bool).ok_or_else(|| bad("allow"))?;
    let seen = match o.get("digest") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if valid_hex64(s) => Some(s.as_str()),
        Some(_) => return Err(bad("digest")),
    };
    if allow && seen.is_none() {
        return Err(bad("digest"));
    }
    let j = image_job::read_job(dir, id).ok_or_else(|| rejected(NOT_FOUND, "not_found"))?;
    if j.state == state::EXPIRED || (j.state == state::PENDING && now - j.created_ms > image_job::APPROVE_WAIT_MS) {
        return Err(rejected(EXPIRED, "img_expired"));
    }
    if j.state != state::PENDING {
        return Err(rejected(CLOSED, "img_closed"));
    }
    let gate = if allow {
        if crate::conoti::flag(conn, "conoti.paused") {
            return Err(rejected(PAUSED, "paused"));
        }
        if session_blocked(conn, &j.session_id) {
            return Err(rejected(SESSION_BLOCKED, "session_blocked"));
        }
        if seen != Some(job_digest(&j).as_str()) {
            return Err(rejected(DIGEST, "img_digest"));
        }
        billing()
    } else {
        Ok(())
    };
    match image_job::decide_by(dir, id, allow, now, gate, By::Phone(pid)) {
        Ok(j) => Ok(json!({"id": j.id, "state": j.state})),
        Err(DecideErr::Closed) => Err(rejected(CLOSED, "img_closed")),
        Err(DecideErr::Expired) => Err(rejected(EXPIRED, "img_expired")),
        Err(DecideErr::BadId | DecideErr::NotFound) => Err(rejected(NOT_FOUND, "not_found")),
        Err(DecideErr::Gate(msg)) => Err(rejected(msg, "img_gate")),
    }
}

/// 요청 하나 — (결과, 허용 창 상태를 바꿨나). `m` 은 [`METHODS`] 중 하나(연결 스레드가 `imgreq1` 통로에서만 부른다)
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
    billing: &dyn Fn() -> Result<(), String>,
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
        return (Err(rejected(OFF, "img_off")), false);
    }
    if !grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g)) {
        return (Err(rejected(NO_PERMISSION, "no_permission")), false);
    }
    match m {
        LIST => (Ok(list(dir, pid, now_ms)), false),
        DECIDE => {
            let r = decide(conn, dir, p, pid, now_ms, billing);
            let changed = r.is_ok();
            (r, changed)
        }
        _ => (Err(("unknown_method", "모르는 요청".to_string()).into()), false),
    }
}

/// 진단 기록 한 줄 — 메서드·결정만(요청 ID·글·digest 는 적지 않는다)
pub fn log_line(m: &str, p: &Value) -> String {
    match (m, p["allow"].as_bool()) {
        (DECIDE, Some(true)) => "img_decide allow".into(),
        (DECIDE, _) => "img_decide deny".into(),
        _ => m.to_string(),
    }
}

// ── 푸시 ──────────────────────────────────────────────────────────────────────

/// 이미지 요청 푸시를 받을 티켓 — `imgreq1` 을 알린 적 있는 **자격 기기**(설정 켬 · 기기 관리 권한)만, 계정마다 가장 최근에 본 기기 하나.
/// 그 계정의 자격 기기가 지금 연결돼 있으면 그 계정에는 보내지 않는다(열린 앱은 `{"ev":"changed"}` 로 안다). PC 의 푸시 설정이 꺼져 있으면 없음
pub fn push_targets(conn: &Connection, connected: &HashSet<String>) -> Vec<String> {
    if !phone_on(conn) || !super::push_enabled(conn) {
        return Vec::new();
    }
    let mut by_acct: HashMap<String, (String, String)> = HashMap::new(); // acct → (last_seen, ticket)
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

/// 이미지 요청 푸시의 간격·하루 상한(연결 스레드 하나). 모인 종류 중 새 요청(`allow`)이 있으면 그것, 아니면 재알림(`allow_long`)
#[derive(Default)]
pub struct PushGate {
    last: Option<Instant>,
    day: String,
    sent: usize,
}

impl PushGate {
    /// 지금 보낼 종류 — 간격 안이면 None(모인 종류는 부르는 쪽이 간직한다). `day` = 이 PC 의 오늘(로컬 날짜)
    pub fn ready(&self, now: Instant) -> bool {
        self.last.is_none_or(|t| now.saturating_duration_since(t) >= PUSH_GAP)
    }

    /// 보낸다고 정한다 — 오늘 상한이면 None(그 알림은 버린다)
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
        // 새 대기 요청이 먼저(서버가 오래전부터 아는 값) → 항상 허용 멈춤 → 끝남 → 오래된 대기
        Some(PUSH_ORDER.iter().copied().find(|k| kinds.contains(k)).unwrap_or(PUSH_REMIND))
    }
}

#[cfg(test)]
#[path = "img_rpc_tests.rs"]
mod tests;
