//! 폰의 음성 대화 받아쓰기 받기 — `voice_transcript`(0.13.0, caps `voice1`, 규격 docs/RELAY.md §4-7 · 폰·서버 쪽 계약은 코노티 레포
//! `dev/docs/voice-transcript-to-pc.md`). 저장·화면·맥락·지우기는 `crate::voice`.
//!
//! - **`hello.p.caps` 에 `voice1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 `voice1` 을 **설정 "음성 대화 기록 받기"가 켜져 있고 그 기기의 실효 `can_reply` 가 참일 때만** 되돌려 싣는다.
//! - 검사 순서: 크기·횟수 → 형식(`bad_request` — 칸 이름만) → 설정(`voice_off`) → 기기 답 보내기(`no_permission`) → PC 의 "폰 답 받기 멈춤"
//!   (`paused`) → 세션이 그 기기에 보이나(`not_found` — 기록 관리를 허용하지 않은 기기에 보관 세션은 없는 것) → 세션의 폰 답 막기
//!   (`session_blocked`) → 저장(`limit`). 거절은 저장하지 않는다(사진 첨부와 같은 규칙). 거절 사유는 오류 프레임 최상위 `reason_code`.
//! - 오류 글(`msg`)은 고정 문구다 — 받아쓰기 글·`vid`·세션 이름을 싣지 않는다(연결 스레드가 오류를 진단 기록에 적는다).
//! - 재전송 기억(xid)에 넣지 않는다 — (기기, vid, from) 이 이미 멱등이다.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::rpc::{Caller, SchedRej};
use crate::voice::{self, StoreErr, TurnIn};

pub const METHOD: &str = "voice_transcript";
/// 요청 본문(`p`) 직렬화 바이트 상한(계약 — 묶음 48 KiB, 계정 기기 중계의 요청 예산 64 KiB 안)
pub const P_MAX: usize = 48 * 1024;
/// 기기마다 이 창에 [`PER_WINDOW`] 건까지(폰은 턴 확정마다 한 번 · 다시 붙으면 밀린 묶음을 잇달아 — 넘으면 `busy`, 폰은 1→2→4→8→15초 뒤 다시)
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 40;

const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const TOO_BIG: &str = "요청이 너무 큽니다";
const VOICE_OFF: &str = "PC 에서 음성 대화 기록 받기를 꺼 둠";
const NO_PERMISSION: &str = "PC 에서 이 기기의 답 보내기를 꺼 둠";
const PAUSED: &str = "PC 에서 폰 답 받기를 멈춤";
const NOT_FOUND: &str = "세션이 없습니다";
const SESSION_BLOCKED: &str = "PC 에서 이 세션의 폰 답을 막아 둠";
const LIMIT: &str = "PC 의 음성 대화 기록 한도를 넘었습니다";
const DB_FAIL: &str = "PC 의 기록에 쓰지 못했습니다";

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::voice_limit`)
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

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(msg: &str, reason: &'static str) -> SchedRej {
    SchedRej("rejected", msg.into(), Some(reason))
}

/// `sid` — 폰 답(`reply.sid`)과 같은 형식
fn valid_sid(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `vid` — 폰이 만든 UUID(형식만 넓게: 8~64자 영숫자·하이픈)
fn valid_vid(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 말 글 — 1~4,000자(코드 포인트), 빈칸만은 안 됨, 제어문자는 줄바꿈·탭만
fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= voice::TEXT_MAX && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// 검사를 마친 요청
#[derive(Debug)]
pub struct Parsed {
    pub sid: String,
    pub vid: String,
    pub from: i64,
    pub turns: Vec<TurnIn>,
    pub ended: bool,
}

/// 형식 검사 — 틀리면 칸 이름만 돌려준다(폰이 보낸 글을 되풀이하지 않는다). 선택 칸(`truncated`·`interrupted`·`input`)과 모르는 칸은 무시
pub fn parse(p: &Value) -> Result<Parsed, SchedRej> {
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let sid = o.get("sid").and_then(Value::as_str).filter(|s| valid_sid(s)).ok_or_else(|| bad("sid"))?;
    let vid = o.get("vid").and_then(Value::as_str).filter(|s| valid_vid(s)).ok_or_else(|| bad("vid"))?;
    let from = o.get("from").and_then(Value::as_u64).filter(|n| *n <= 1_000_000).ok_or_else(|| bad("from"))? as i64;
    let raw = match o.get("turns") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) if a.len() <= voice::BATCH_TURNS => a.as_slice(),
        Some(_) => return Err(bad("turns")),
    };
    let ended = match o.get("ended") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("ended")),
    };
    let mut turns = Vec::with_capacity(raw.len());
    for t in raw {
        let t = t.as_object().ok_or_else(|| bad("turns"))?;
        let role = t.get("role").and_then(Value::as_str).filter(|r| r.len() <= 32).ok_or_else(|| bad("role"))?;
        let text = t.get("text").and_then(Value::as_str).filter(|s| valid_text(s)).ok_or_else(|| bad("text"))?;
        let ts = t.get("ts").and_then(Value::as_str).filter(|s| s.len() <= 64).and_then(crate::time::normalize).ok_or_else(|| bad("ts"))?;
        turns.push(TurnIn { role: voice::role_of(role), text: text.to_string(), ts });
    }
    Ok(Parsed { sid: sid.to_string(), vid: vid.to_string(), from, turns, ended })
}

/// 요청 하나 — (결과, 화면을 새로 그릴 세션). 성공 `{have, ended}`
pub fn call(conn: &Connection, p: &Value, caller: &Caller, limit: &Mutex<Limit>, now_ms: i64, now: Instant) -> (Result<Value, SchedRej>, Option<String>) {
    if !serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX) {
        return (Err(SchedRej("bad_request", TOO_BIG.into(), None)), None);
    }
    if !limit.lock().map(|mut l| l.admit(caller.pid, now)).unwrap_or(false) {
        return (Err(SchedRej("busy", BUSY.into(), None)), None);
    }
    let req = match parse(p) {
        Ok(r) => r,
        Err(e) => return (Err(e), None),
    };
    if let Err(e) = admit(conn, caller, &req.sid) {
        return (Err(e), None);
    }
    match voice::store(conn, caller.pid, &req.sid, &req.vid, req.from, &req.turns, req.ended, now_ms) {
        Ok(s) => {
            let changed = (s.added > 0 || s.closed).then(|| req.sid.clone());
            (Ok(json!({"have": s.have, "ended": s.ended})), changed)
        }
        Err(StoreErr::Limit) => (Err(rejected(LIMIT, "limit")), None),
        Err(StoreErr::OtherSession) => (Err(bad("vid")), None),
        Err(StoreErr::Busy) => (Err(SchedRej("busy", BUSY.into(), None)), None),
        Err(StoreErr::Db) => (Err(SchedRej("internal", DB_FAIL.into(), None)), None),
    }
}

/// 받아도 되나 — 설정 · 기기 답 보내기 · 전체 멈춤 · 세션 보임 · 세션 막기(모듈 머리말의 순서)
fn admit(conn: &Connection, caller: &Caller, sid: &str) -> Result<(), SchedRej> {
    if !voice::accepting(conn) {
        return Err(rejected(VOICE_OFF, "voice_off"));
    }
    if !caller.can_reply {
        return Err(rejected(NO_PERMISSION, "no_permission"));
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(rejected(PAUSED, "paused"));
    }
    let row: Option<(i64, i64)> = conn
        .query_row(
            "SELECT s.hidden, COALESCE((SELECT mode FROM conoti_session c WHERE c.session_id = s.id), 0) FROM session s WHERE s.id = ?1",
            params![sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|_| SchedRej("internal", DB_FAIL.into(), None))?;
    let visible = match row {
        Some((0, _)) => true,
        Some((_, _)) => caller.can_manage,
        None => false,
    };
    if !visible {
        return Err(SchedRej("not_found", NOT_FOUND.into(), None));
    }
    if row.is_some_and(|(_, mode)| mode == 1) {
        return Err(rejected(SESSION_BLOCKED, "session_blocked"));
    }
    Ok(())
}

/// 진단 기록 한 줄(성공) — 요청 이름·턴 수·바이트만(글·역할·vid·세션 없음)
pub fn log_line(p: &Value) -> String {
    let n = p.get("turns").and_then(Value::as_array).map_or(0, Vec::len);
    let bytes = serde_json::to_vec(p).map_or(0, |b| b.len());
    format!("{METHOD} {n}턴 {bytes}B")
}

#[cfg(test)]
#[path = "voice_rpc_tests.rs"]
mod tests;
