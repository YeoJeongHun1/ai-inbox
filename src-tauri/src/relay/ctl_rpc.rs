//! 폰의 세션 설정 — `session_ctl_get`·`session_ctl_set`(caps `ctl1`, 규격 docs/RELAY.md §4-13). 보기·저장·판정은 `crate::session_ctl`
//! (PC 화면과 같은 함수).
//!
//! - **`hello.p.caps` 에 `ctl1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 **PC 설정 "폰에서 세션 설정 바꾸기 받기"(`setting.ctl_phone`, 기본 켬 — 저장값이 없을 때만 켬) ∧ 그 기기의 기기 관리 권한**
//!   (`grants::approve_ok`) 일 때만 `ctl1` 을 되돌려 싣는다. 요청마다 같은 판정을 다시 한다.
//! - 폰이 바꾸는 것은 **이 앱이 그 세션을 다음에 시작·이어 실행할 때 붙는 덮어쓰기**다. 저장한 뒤 그 세션이 tmux 안에서 돌면 PC 와 같은 함수로
//!   **바로 넣는다**(`session_live` — 응답에 `applied`·`reason` 가산). 그 밖에 실행 중인 세션에 바로 먹는 길은 허용 확인 창의
//!   [허용하고 모드 바꾸기] — `prompt_decide` 의 `mode`, `perm_rpc`. 값은 그 에이전트의 닫힌 목록(모드·effort)·모델 이름 형식만.
//! - 전부 허용(bypassPermissions · danger-full-access)도 고를 수 있다(경고 한 줄 — 폰이 그린다). 그 세션으로 가는 폰 말은 기존 규칙대로 PC 확인을 거친다
//!   (`grants::needs_pc_confirm` 이 `session_ctl::bypass_override` 를 본다).
//! - 검사 순서: 크기 → 횟수(`busy`) → 형식(`bad_request` — 칸 이름만) → 설정(`ctl_off`) → 기기 자격(`no_permission`) → 세션(`not_found`) →
//!   (`session_ctl_set` 만) `paused` · `session_blocked` · 값(`ctl_value`).
//! - `session_ctl_get` 은 읽기(재전송 기억 안 함), `session_ctl_set` 은 `xid1` 재전송 기억에 든다(`transport::XID_METHODS`).
//! - 진단 기록에는 메서드·칸 이름만(세션 ID·값은 적지 않는다). 푸시는 없다. PC 에는 OS 알림 한 줄("폰에서 세션 설정을 바꿨습니다").

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use super::grants;
use super::rpc::SchedRej;
use crate::{db, session_ctl, session_live};

pub const GET: &str = "session_ctl_get";
pub const SET: &str = "session_ctl_set";
pub const METHODS: [&str; 2] = [GET, SET];
/// PC 설정 "폰에서 세션 설정(모드·모델·effort) 바꾸기 받기"(`setting.ctl_phone` — 0 끔 · 1 켬, **저장값이 없으면 켬**)
pub const SETTING: &str = "ctl_phone";
pub const DEFAULT_ON: i64 = 1;
pub const P_MAX: usize = 4 * 1024;
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 20;

/// PC 설정 "폰이 전부 허용으로 바꾼 세션으로 가는 폰 말은 PC 확인"(`setting.ctl_phone_confirm` — 0 끔 · 1 켬, **저장값이 없으면 켬**) — `grants::needs_pc_confirm`
pub const CONFIRM_SETTING: &str = "ctl_phone_confirm";

pub const REASON_CODES: [&str; 7] = ["ctl_off", "no_permission", "not_found", "ctl_value", "paused", "session_blocked", "ctl_scope"];

const TOO_BIG: &str = "요청이 너무 큽니다";
const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const OFF: &str = "PC 에서 폰의 세션 설정 바꾸기를 꺼 둠";
const NO_PERMISSION: &str = "이 기기에는 기기 관리 권한이 없습니다 — PC 에서 허용해 주세요";
const NOT_FOUND: &str = "세션이 없습니다";
const PAUSED: &str = "PC 에서 폰 답 받기를 멈춤 — 보기만 할 수 있습니다";
const SESSION_BLOCKED: &str = "PC 에서 이 세션의 폰 답을 막아 둠 — 보기만 할 수 있습니다";

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(msg: impl Into<String>, reason: &'static str) -> SchedRej {
    debug_assert!(REASON_CODES.contains(&reason), "모르는 사유 코드 {reason}");
    SchedRej("rejected", msg.into(), Some(reason))
}

pub fn phone_on(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING, DEFAULT_ON) != 0
}

pub fn confirm_on(conn: &Connection) -> bool {
    db::setting_i64(conn, CONFIRM_SETTING, 1) != 0
}

/// PC 화면의 숫자 설정 허용 목록(api.rs)이 부른다 — 이 모듈의 키면 Some(값이 맞나). 폰 rpc 에는 설정을 바꾸는 길이 없다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING || key == CONFIRM_SETTING).then_some(value == 0 || value == 1)
}

fn manager(conn: &Connection, pid: &str) -> bool {
    grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g))
}

/// 이 기기가 지금 세션 설정을 쓸 수 있나 — 설정 켬 ∧ 기기 관리 권한(`ctl1` 응답 caps · `prompt_decide` 의 `mode` 도 이것을 본다)
pub fn eligible(conn: &Connection, pid: &str) -> bool {
    phone_on(conn) && manager(conn, pid)
}

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::ctl_limit`)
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

fn session_blocked(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode FROM conoti_session WHERE session_id = ?1", params![sid], |r| r.get::<_, i64>(0)).optional().ok().flatten() == Some(1)
}

/// 보기를 만드는 쪽(시험은 등록부·요청 파일 없이 DB 만 — `view_db`)
pub type ViewFn<'a> = &'a dyn Fn(&Connection, &str) -> Option<session_ctl::CtlView>;
/// 실행 중인 세션에 바로 넣는 쪽(실제는 `session_live::apply` — 시험은 가짜)
pub type ApplyFn<'a> = &'a dyn Fn(&session_live::Ask) -> session_live::Applied;

fn sid_of(o: &serde_json::Map<String, Value>) -> Result<&str, SchedRej> {
    o.get("sid").and_then(Value::as_str).filter(|s| crate::channel::valid_session_id(s)).ok_or_else(|| bad("sid"))
}

fn view_json(v: session_ctl::CtlView) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// `session_ctl_get {sid}` → 보기(RELAY §4-13)
pub fn get(conn: &Connection, p: &Value, view: ViewFn) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let sid = sid_of(o)?;
    view(conn, sid).map(view_json).ok_or_else(|| rejected(NOT_FOUND, "not_found"))
}

/// `session_ctl_set {sid, field, value}` — `value` 가 null 이면 덮어쓰기를 지운다(CLI 설정을 따름). 성공 = 바뀐 뒤의 보기 + 바로 넣기 결과
/// (`applied` · `reason` · `via` 가산 — RELAY §4-13)
pub fn set(conn: &Connection, p: &Value, pid: &str, view: ViewFn, apply: ApplyFn) -> Result<Value, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let sid = sid_of(o)?;
    let field = o.get("field").and_then(Value::as_str).filter(|f| session_ctl::FIELDS.contains(f)).ok_or_else(|| bad("field"))?;
    let value = match o.get("value") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.len() <= 80 => Some(s.as_str()),
        Some(_) => return Err(bad("value")),
    };
    let Some(agent) = session_ctl::agent_of(conn, sid) else { return Err(rejected(NOT_FOUND, "not_found")) };
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(rejected(PAUSED, "paused"));
    }
    if session_blocked(conn, sid) {
        return Err(rejected(SESSION_BLOCKED, "session_blocked"));
    }
    if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
        if !session_ctl::valid(agent, field, v) {
            return Err(rejected("이 세션에 쓸 수 없는 값입니다", "ctl_value"));
        }
        if field == "mode" && crate::prompt_always::wide_mode(v) && !crate::prompt_always::phone_wide_ok(conn, pid) {
            return Err(rejected(crate::prompt_always::WIDE_SCOPE_MSG, "ctl_scope"));
        }
    }
    session_ctl::set(conn, sid, field, value, &format!("phone:{pid}"), "session", &crate::time::now_iso()).map_err(|m| rejected(m, "ctl_value"))?;
    let applied = match session_live::ask(conn, sid, field) {
        Some(a) => {
            let r = apply(&a);
            session_live::record(conn, sid, field, a.value.as_deref(), &r, &crate::time::now_iso());
            r
        }
        None => session_live::Applied::next("세션이 없습니다"),
    };
    view(conn, sid).map(|v| view_json(v.with_applied(&applied))).ok_or_else(|| rejected(NOT_FOUND, "not_found"))
}

/// 요청 하나 — (결과, 바꿨나). `m` 은 [`METHODS`] 중 하나(연결 스레드가 `ctl1` 통로에서만 부른다)
#[allow(clippy::too_many_arguments)]
pub fn call(conn: &Connection, m: &str, p: &Value, pid: &str, limit: &Mutex<Limit>, view: ViewFn, apply: ApplyFn, now: Instant) -> (Result<Value, SchedRej>, bool) {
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
        return (Err(rejected(OFF, "ctl_off")), false);
    }
    if !manager(conn, pid) {
        return (Err(rejected(NO_PERMISSION, "no_permission")), false);
    }
    match m {
        GET => (get(conn, p, view), false),
        SET => {
            let r = set(conn, p, pid, view, apply);
            let changed = r.is_ok();
            (r, changed)
        }
        _ => (Err(("unknown_method", "모르는 요청".to_string()).into()), false),
    }
}

/// 실제 보기(등록부·채널·요청 파일)
pub fn view_real(conn: &Connection, sid: &str) -> Option<session_ctl::CtlView> {
    session_ctl::view_real(conn, sid, chrono::Utc::now().timestamp_millis())
}

/// 진단 기록 한 줄 — 메서드·칸 이름만(세션 ID·값은 적지 않는다)
pub fn log_line(m: &str, p: &Value) -> String {
    match (m, p["field"].as_str().filter(|f| session_ctl::FIELDS.contains(f))) {
        (SET, Some(f)) => format!("session_ctl_set {f}{}", if p["value"].is_null() { " 지움" } else { "" }),
        (SET, None) => "session_ctl_set ?".into(),
        _ => m.to_string(),
    }
}

/// PC 의 OS 알림 한 줄(폰이 바꿨을 때) — 칸 이름만
pub fn set_text(p: &Value) -> &'static str {
    match p["field"].as_str() {
        Some("mode") => "권한 모드를 바꿨습니다",
        Some("model") => "모델을 바꿨습니다",
        _ => "effort 를 바꿨습니다",
    }
}

#[cfg(test)]
#[path = "ctl_rpc_tests.rs"]
mod tests;
