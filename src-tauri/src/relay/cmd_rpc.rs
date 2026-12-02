//! 폰의 세션 명령 — `cmd_list`·`cmd_run`(caps `cmd1`, 규격 docs/RELAY.md §4-12). 실행·판정·`/` 목록은 `crate::slash`(PC 화면과 같은 함수).
//!
//! - **`hello.p.caps` 에 `cmd1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 **PC 설정 "폰에서 대화 압축·비우기 받기"(`setting.cmd_phone`, 기본 켬) ∧ 그 기기의 기기 관리 권한**
//!   (`grants::approve_ok` — 저장값 · 종류 확정 · 서버 보류 아님 · 실효 단계 manage) 일 때만 `cmd1` 을 되돌려 싣는다. 요청마다 같은 판정을 다시 한다.
//! - 비우기(`/clear` — 대화 맥락이 사라진다)는 **따로 PC 설정 "폰에서 대화 비우기도 받기"(`setting.cmd_phone_clear`, **기본 켬** — 저장값이 없을 때만 · 설정에서 끌 수 있다)** 도 켜져 있어야 한다.
//! - 폰이 보낸 것은 이름표(`compact`·`clear`)와 세션 ID 뿐 — 명령 글·인자는 PC 가 고정으로 만든다(`slash::args`).
//! - `cmd_run` 은 폰이 **자기가 그린 칸**(세션 · 명령 · 마지막 요청 id)으로 계산한 digest 가 맞아야 한다 — 폰이 본 뒤 새 요청이 생기면 `cmd_stale`.
//! - 검사 순서: 크기 → 횟수(`busy`) → 형식(`bad_request` — 칸 이름만) → 설정(`cmd_off`) → 기기 자격(`no_permission`) → 세션(`not_found`) →
//!   (`cmd_run` 만) `paused` · `session_blocked` · 세션 상태(`slash::check`) · `cmd_stale` · `cmd_limit`(같은 세션 2분 · 폰 하루 20회).
//! - `cmd_list` 는 읽기(재전송 기억 안 함), `cmd_run` 은 `xid1` 재전송 기억에 든다(`transport::XID_METHODS`) — 같은 요청이 두 번 돌지 않는다.
//! - 진단 기록에는 메서드·명령 이름만(세션 ID·digest 는 적지 않는다). 푸시는 없다.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::grants;
use super::rpc::SchedRej;
use crate::db;
use crate::slash::{self, Cmd, Env, Why};

pub const LIST: &str = "cmd_list";
pub const RUN: &str = "cmd_run";
pub const METHODS: [&str; 2] = [LIST, RUN];
/// PC 설정 "폰에서 대화 압축·비우기 받기"(`setting.cmd_phone` — 0 끔 · 1 켬, **기본 켬**). 켜도 기기 관리 권한이 있는 기기만 된다
pub const SETTING: &str = "cmd_phone";
/// PC 설정 "폰에서 대화 비우기(/clear)도 받기"(`setting.cmd_phone_clear` — **저장값이 없으면 켬**(0.14.0 부터 · 끈 값은 그대로 존중)).
/// 폰 쪽의 3초 지연·체크 칸·확인 규칙은 그대로다
pub const SETTING_CLEAR: &str = "cmd_phone_clear";
/// 비우기 설정의 저장값이 없을 때의 값(1 켬)
pub const CLEAR_DEFAULT_ON: i64 = 1;
pub const P_MAX: usize = 4 * 1024;
/// 기기마다 이 창에 [`PER_WINDOW`] 건까지(목록·실행 합쳐서)
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 20;
/// 같은 세션에서 앞 명령이 끝난 뒤 이만큼은 폰에서 다시 시작하지 않는다(두 번 누름 · 되풀이)
pub const COOLDOWN_MS: i64 = 2 * 60_000;
/// 폰이 하루(이 PC 의 날짜)에 시작할 수 있는 수 — 압축은 구독 사용량을 쓴다
pub const DAILY_MAX: i64 = 20;
const DIGEST_TAG: &str = "cmd1";

pub const REASON_CODES: [&str; 13] = [
    "cmd_off",
    "no_permission",
    "not_found",
    "cmd_codex",
    "cmd_terminal",
    "cmd_busy",
    "cmd_running",
    "cmd_pending",
    "cmd_nofolder",
    "cmd_stale",
    "cmd_limit",
    "paused",
    "session_blocked",
];

const TOO_BIG: &str = "요청이 너무 큽니다";
const BUSY: &str = "잠시 뒤 다시 시도해 주세요";

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(w: Why, cmd: Cmd) -> SchedRej {
    let code = w.code();
    debug_assert!(REASON_CODES.contains(&code), "모르는 사유 코드 {code}");
    SchedRej("rejected", w.note(cmd), Some(code))
}

// ── 설정 · 자격 ──────────────────────────────────────────────────────────────

pub fn phone_on(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING, 1) != 0
}

pub fn clear_on(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING_CLEAR, CLEAR_DEFAULT_ON) != 0
}

/// PC 화면의 숫자 설정 허용 목록(api.rs)이 부른다 — 이 모듈의 키면 Some(값이 맞나). 폰 rpc 에는 설정을 바꾸는 길이 없다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING || key == SETTING_CLEAR).then_some(value == 0 || value == 1)
}

/// 이 기기가 지금 세션 명령을 쓸 수 있나 — 설정 켬 ∧ 기기 관리 권한(`grants::approve_ok`)
pub fn eligible(conn: &Connection, pid: &str) -> bool {
    phone_on(conn) && manager(conn, pid)
}

fn manager(conn: &Connection, pid: &str) -> bool {
    grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g))
}

// ── digest ────────────────────────────────────────────────────────────────────

/// 폰이 본 세션의 digest — SHA-256(UTF-8 `"cmd1\n"` ‖ 칸마다 `<UTF-8 바이트 길이(10진)>:<칸>,`) 소문자 16진 64자. 칸 순서: sid · cmd · last
pub fn digest(sid: &str, cmd: &str, last: &str) -> String {
    let mut h = Sha256::new();
    h.update(DIGEST_TAG.as_bytes());
    h.update(b"\n");
    for part in [sid, cmd, last] {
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

// ── 횟수 ──────────────────────────────────────────────────────────────────────

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::cmd_limit`)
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

fn day_key(now_ms: i64) -> String {
    let d = chrono::DateTime::from_timestamp_millis(now_ms).unwrap_or_default().with_timezone(&chrono::Local);
    format!("cmd.phone_day.{}", d.format("%Y-%m-%d"))
}

/// 폰이 오늘 시작한 수
pub fn today_count(conn: &Connection, now_ms: i64) -> i64 {
    db::get_meta(conn, &day_key(now_ms)).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn bump_today(conn: &Connection, now_ms: i64) {
    let n = today_count(conn, now_ms) + 1;
    let _ = db::set_meta(conn, &day_key(now_ms), &n.to_string());
}

// ── 판정 ──────────────────────────────────────────────────────────────────────

fn session_blocked(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode FROM conoti_session WHERE session_id = ?1", params![sid], |r| r.get::<_, i64>(0)).optional().ok().flatten() == Some(1)
}

/// 명령마다 폰에서 먼저 막는 까닭(설정 · 멈춤 · 세션 막기 · 같은 세션 2분) — 목록의 `cmds[].why` 와 실행이 같은 판정
fn gate(conn: &Connection, sid: &str, cmd: Cmd, now_ms: i64) -> Option<Why> {
    if cmd == Cmd::Clear && !clear_on(conn) {
        return Some(Why::Off);
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Some(Why::Paused);
    }
    if session_blocked(conn, sid) {
        return Some(Why::Blocked);
    }
    if slash::job_of(sid, now_ms).is_some_and(|j| j.ended_ms.is_some_and(|e| now_ms - e < COOLDOWN_MS)) {
        return Some(Why::Limit);
    }
    None
}

fn limit_msg(conn: &Connection, sid: &str, now_ms: i64) -> Option<String> {
    if today_count(conn, now_ms) >= DAILY_MAX {
        return Some(format!("폰에서 오늘 시작할 수 있는 세션 명령({DAILY_MAX}회)을 다 썼습니다 — PC 에서는 그대로 할 수 있습니다"));
    }
    slash::job_of(sid, now_ms)
        .filter(|j| j.ended_ms.is_some_and(|e| now_ms - e < COOLDOWN_MS))
        .map(|_| "이 세션에서 방금 끝난 세션 명령이 있습니다 — 2분 뒤 다시 하세요".to_string())
}

fn sid_of(o: &serde_json::Map<String, Value>) -> Result<&str, SchedRej> {
    o.get("sid").and_then(Value::as_str).filter(|s| crate::channel::valid_session_id(s)).ok_or_else(|| bad("sid"))
}

/// `cmd_list {sid}`
pub fn list(conn: &Connection, p: &Value, pid: &str, env: &dyn Env, now_ms: i64) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let sid = sid_of(o)?;
    let pr = env.probe(conn, sid);
    if !pr.exists {
        return Err(rejected(Why::NotFound, Cmd::Compact));
    }
    Ok(slash::view(sid, &pr, Some(pid), &|c| gate(conn, sid, c, now_ms), now_ms))
}

/// `cmd_run {sid, cmd, digest}` — 성공 `{sid, cmd, state:"running"}`. 실행은 따로 도는 스레드(`slash::start`)
pub fn run(conn: &Connection, db_path: &Path, p: &Value, pid: &str, env: Arc<dyn Env>, now_ms: i64) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let sid = sid_of(o)?;
    let cmd = o.get("cmd").and_then(Value::as_str).and_then(Cmd::parse).ok_or_else(|| bad("cmd"))?;
    let seen = o.get("digest").and_then(Value::as_str).filter(|s| valid_hex64(s)).ok_or_else(|| bad("digest"))?;
    if cmd == Cmd::Clear && !clear_on(conn) {
        return Err(rejected(Why::Off, cmd));
    }
    let pr = env.probe(conn, sid);
    if !pr.exists {
        return Err(rejected(Why::NotFound, cmd));
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(rejected(Why::Paused, cmd));
    }
    if session_blocked(conn, sid) {
        return Err(rejected(Why::Blocked, cmd));
    }
    slash::check(&pr).map_err(|w| rejected(w, cmd))?;
    if seen != digest(sid, cmd.name(), &pr.last) {
        return Err(rejected(Why::Stale, cmd));
    }
    if let Some(msg) = limit_msg(conn, sid, now_ms) {
        return Err(SchedRej("rejected", msg, Some(Why::Limit.code())));
    }
    slash::start(db_path.to_path_buf(), sid, cmd, &format!("phone:{pid}"), env, &pr).map_err(|w| rejected(w, cmd))?;
    bump_today(conn, now_ms);
    Ok(json!({"sid": sid, "cmd": cmd.name(), "state": "running"}))
}

/// 요청 하나 — (결과, 명령을 시작했나). `m` 은 [`METHODS`] 중 하나(연결 스레드가 `cmd1` 통로에서만 부른다)
#[allow(clippy::too_many_arguments)]
pub fn call(
    conn: &Connection,
    m: &str,
    p: &Value,
    pid: &str,
    limit: &Mutex<Limit>,
    env: Arc<dyn Env>,
    db_path: &Path,
    now_ms: i64,
    now: Instant,
) -> (Result<Value, SchedRej>, bool) {
    if !serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX) {
        return (Err(SchedRej("bad_request", TOO_BIG.into(), None)), false);
    }
    if !limit.lock().map(|mut l| l.admit(pid, now)).unwrap_or(false) {
        return (Err(SchedRej("busy", BUSY.into(), None)), false);
    }
    if !p.is_object() {
        return (Err(bad("p")), false);
    }
    if !phone_on(conn) {
        return (Err(rejected(Why::Off, Cmd::Compact)), false);
    }
    if !manager(conn, pid) {
        return (Err(rejected(Why::NoPermission, Cmd::Compact)), false);
    }
    match m {
        LIST => (list(conn, p, pid, env.as_ref(), now_ms), false),
        RUN => {
            let r = run(conn, db_path, p, pid, env, now_ms);
            let started = r.is_ok();
            (r, started)
        }
        _ => (Err(("unknown_method", "모르는 요청".to_string()).into()), false),
    }
}

/// 진단 기록 한 줄 — 메서드·명령 이름만(세션 ID·digest 는 적지 않는다)
pub fn log_line(m: &str, p: &Value) -> String {
    match (m, p["cmd"].as_str().and_then(Cmd::parse)) {
        (RUN, Some(c)) => format!("cmd_run {}", c.name()),
        (RUN, None) => "cmd_run ?".into(),
        _ => m.to_string(),
    }
}

/// PC 의 OS 알림 한 줄(폰이 시작했을 때) — 명령 이름만
pub fn run_text(cmd: &str) -> &'static str {
    match Cmd::parse(cmd) {
        Some(Cmd::Clear) => "대화 비우기(/clear)를 시작했습니다",
        _ => "대화 압축(/compact)을 시작했습니다",
    }
}

#[cfg(test)]
#[path = "cmd_rpc_tests.rs"]
mod tests;
