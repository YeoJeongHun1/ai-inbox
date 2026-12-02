//! 실행 중인 요청 멈추기 — 데스크톱 입력칸 옆 멈춤 단추. **부모 세션을 멈춘다**(하위 에이전트 하나만 멈추는 길은 없다).
//!
//! 길(차례대로):
//! 1. `claude --bg` 세션(등록부 kind = bg · jobId) → `claude stop <앞 8자>`(`deliver::stop_session`). 세션 프로세스가 끝난다 —
//!    대화는 남고, 다음 말을 보내면 이어서 실행한다. 하위 에이전트도 함께 끝난다.
//! 2. tmux 창·IDE 확장 터미널에서 도는 대화형 세션 → **Escape 한 번**. 화면에 일하는 표시(`esc to interrupt`)가 있고 확인·선택 창이 없을
//!    때만 보낸다 — Escape 는 허용 확인 창에서 '거부'가 되고, 쉬는 입력 칸에서 거듭 누르면 되감기 목록이 뜬다(`session_live::parse` 의 창 판정 재사용).
//! 3. 그 밖(Codex · 넣을 길이 없는 터미널 · Windows 터미널 · 꺼진 세션) → 단추를 흐리게 두고 까닭을 보인다.
//!
//! 멈춤을 확인하면 그 요청에 표식을 남긴다(meta `turn_stop.marks` — `[[요청 ID, 시각], …]`, 최근 [`MARK_CAP`]개).
//! `claude stop` 은 기록에 중단 줄을 남기지 않아 수집이 프로세스가 사라진 뒤 "완료"로 닫는다 — 화면은 표식이 있는 요청을 "중단됨"으로 그린다.
//! DB 의 요청 상태·폰 응답은 바꾸지 않는다(폰에는 멈춤을 열지 않는다).

use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::session_live::{self, Term};
use crate::{db, paths};

type R<T> = Result<T, String>;

/// 표식 저장 키와 개수 상한(오래된 것부터 버린다)
pub const MARK_KEY: &str = "turn_stop.marks";
pub const MARK_CAP: usize = 300;

/// 멈출 수 있는 요청 상태 — 일하는 중 · 하위·백그라운드 작업만 남음 · 허용 확인 대기
pub const STOPPABLE: [&str; 3] = ["running", "background", "waiting"];

/// 화면에 일하는 중이라는 표시(Claude Code 의 작업 줄 — 소문자로 견준다)
const BUSY_MARK: &str = "esc to interrupt";

pub mod why {
    pub const CODEX: &str = "Codex 세션은 아직 앱에서 멈출 수 없습니다 — Codex 화면에서 Esc 를 누르세요";
    pub const GONE: &str = "세션 프로세스가 없습니다 — 이미 멈췄거나 끝났습니다";
    pub const WINDOWS_TERM: &str = "Windows 터미널의 세션은 아직 앱에서 멈출 수 없습니다 — 그 터미널에서 Esc 를 누르세요";
    pub const NOT_FRONT: &str = "그 터미널의 앞 프로그램이 Claude Code 가 아닙니다 — 터미널에서 직접 멈추세요";
    pub const NO_TTY: &str = "세션의 터미널을 찾지 못했습니다 — 터미널에서 Esc 를 누르세요";
    pub const CONFIRM: &str = "세션에 확인 창이 떠 있어 Esc 를 보내지 않았습니다(Esc = 거부) — 카드나 터미널에서 먼저 답하세요";
    pub const IDLE: &str = "화면에 일하는 표시가 보이지 않아 Esc 를 보내지 않았습니다 — 이미 멈췄을 수 있습니다";
    pub const UNREAD: &str = "세션 화면을 읽지 못했습니다 — 터미널에서 Esc 를 누르세요";
    pub const NOT_RUNNING: &str = "이 요청은 진행 중이 아닙니다";
}

/// 세션 프로세스 상태에서 정한 길(터미널 찾기 전)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pre {
    /// `claude stop`
    Bg,
    /// 이 PID 의 터미널에 Escape
    Term(i64),
    No(&'static str),
}

/// 길 고르기(순수) — Codex 인가 · 등록부(살아 있는 것만) · Windows 인가
pub fn pre_route(codex: bool, reg: Option<&session_live::Reg>, windows: bool) -> Pre {
    if codex {
        return Pre::No(why::CODEX);
    }
    let Some(r) = reg else { return Pre::No(why::GONE) };
    if r.background {
        return Pre::Bg;
    }
    if windows {
        return Pre::No(why::WINDOWS_TERM);
    }
    Pre::Term(r.pid)
}

/// 화면에 일하는 표시가 있나(아래쪽 25줄만 — 대화 글에 같은 말이 있어도 보내지 않는 쪽으로만 틀린다).
/// `capture-pane` 은 창 아래쪽 빈 줄까지 주므로 [`session_live::parse`] 처럼 **끝의 빈 줄을 뗀 뒤** 센다 —
/// 높은 창에 내용이 짧으면(새 세션·/clear 직후) 일하는 표시가 25줄 밖으로 밀려 단추가 잘못 흐려졌다.
pub fn busy(raw: &str) -> bool {
    let mut lines: Vec<String> = raw.lines().map(|l| session_live::strip_ansi(l).to_lowercase()).collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let low = lines[lines.len().saturating_sub(25)..].join("\n");
    low.contains(BUSY_MARK)
}

/// Escape 를 보내도 되는 화면인가 — 확인·선택 창이 없고 일하는 중일 때만
pub fn escape_ok(raw: &str) -> Result<(), &'static str> {
    if session_live::parse(raw).confirm.is_some() {
        return Err(why::CONFIRM);
    }
    if !busy(raw) {
        return Err(why::IDLE);
    }
    Ok(())
}

// ── 표식 ────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Mark {
    pub turn_id: i64,
    pub at: String,
}

/// 저장값 → 표식(깨진 값·이상한 항목은 건너뛴다)
pub fn parse_marks(raw: Option<&str>) -> Vec<Mark> {
    let Some(v) = raw.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) else { return Vec::new() };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| Some(Mark { turn_id: e.get(0)?.as_i64()?, at: e.get(1)?.as_str()?.to_string() }))
                .collect()
        })
        .unwrap_or_default()
}

/// 표식 하나 더하기 — 같은 요청은 새 시각으로 옮기고, 상한을 넘으면 오래된 것부터 버린다
pub fn add_mark(raw: Option<&str>, turn_id: i64, at: &str, cap: usize) -> String {
    let mut marks: Vec<Mark> = parse_marks(raw).into_iter().filter(|m| m.turn_id != turn_id).collect();
    marks.push(Mark { turn_id, at: at.to_string() });
    let drop = marks.len().saturating_sub(cap);
    let list: Vec<serde_json::Value> = marks[drop..].iter().map(|m| serde_json::json!([m.turn_id, m.at])).collect();
    serde_json::Value::Array(list).to_string()
}

pub fn record(conn: &Connection, turn_id: i64, at: &str) -> rusqlite::Result<()> {
    let next = add_mark(db::get_meta(conn, MARK_KEY).as_deref(), turn_id, at, MARK_CAP);
    db::set_meta(conn, MARK_KEY, &next)
}

/// 이 세션 요청들의 표식
pub fn marks_of(conn: &Connection, session_id: &str) -> Vec<Mark> {
    parse_marks(db::get_meta(conn, MARK_KEY).as_deref())
        .into_iter()
        .filter(|m| {
            conn.query_row("SELECT 1 FROM turn WHERE id = ?1 AND session_id = ?2", params![m.turn_id, session_id], |_| Ok(()))
                .optional()
                .ok()
                .flatten()
                .is_some()
        })
        .collect()
}

/// 이 요청을 앱에서 멈췄나(알림 문구용)
pub fn marked(conn: &Connection, turn_id: i64) -> bool {
    parse_marks(db::get_meta(conn, MARK_KEY).as_deref()).iter().any(|m| m.turn_id == turn_id)
}

/// 멈출 요청이 맞나 — 그 세션의 요청이고 진행 중(일함·백그라운드·허용 대기)일 때만
pub fn check_turn(conn: &Connection, session_id: &str, turn_id: i64) -> Result<(), &'static str> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM turn WHERE id = ?1 AND session_id = ?2", params![turn_id, session_id], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    match status {
        Some(s) if STOPPABLE.contains(&s.as_str()) => Ok(()),
        _ => Err(why::NOT_RUNNING),
    }
}

fn is_codex(conn: &Connection, session_id: &str) -> bool {
    conn.query_row("SELECT agent FROM session WHERE id = ?1", [session_id], |r| r.get::<_, Option<String>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
        .as_deref()
        == Some(crate::codex::AGENT)
}

// ── 터미널 ──────────────────────────────────────────────────────────────────

enum Target {
    Tmux(session_live::Tmux),
    Ide(crate::session_ide::IdeTerm),
}

impl Target {
    fn term(&self) -> &dyn Term {
        match self {
            Target::Tmux(t) => t,
            Target::Ide(t) => t,
        }
    }
    fn via(&self) -> &'static str {
        match self {
            Target::Tmux(_) => "tmux",
            Target::Ide(_) => "ide",
        }
    }
}

/// 그 PID 의 터미널 — tmux 창 → IDE 확장 터미널 차례(`session_live::apply` 와 같은 순서)
fn term_for(pid: i64) -> Result<Target, String> {
    let (tty, front) = session_live::tty_of(pid).ok_or(why::NO_TTY)?;
    let target = match session_live::tmux_bin().and_then(|b| session_live::find_pane(&b, &session_live::tmux_sock_dirs(), &tty)) {
        Some(pane) => Target::Tmux(pane),
        None => match crate::session_ide::find(pid) {
            Some(f) if f.screen => Target::Ide(f.term),
            Some(f) => {
                let host = session_live::host_of(pid);
                let name = if host == session_live::UNKNOWN_HOST { f.ide.as_str() } else { host.as_str() };
                return Err(crate::session_ide::why_text(f.why.as_deref(), name));
            }
            None => return Err(session_live::no_path_reason(&session_live::host_of(pid))),
        },
    };
    if !front {
        return Err(why::NOT_FRONT.into());
    }
    Ok(target)
}

// ── 화면 명령 ────────────────────────────────────────────────────────────────

/// 멈춤 단추의 상태 — 누를 수 있나 · 어떤 길로(bg · tmux · ide) · 못 하면 까닭
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct StopCan {
    pub can: bool,
    pub via: Option<&'static str>,
    pub why: Option<String>,
}

impl StopCan {
    fn yes(via: &'static str) -> Self {
        StopCan { can: true, via: Some(via), why: None }
    }
    fn no(why: impl Into<String>) -> Self {
        StopCan { can: false, via: None, why: Some(why.into()) }
    }
}

/// 멈춘 결과 — 멈춤을 확인했나(표식을 남겼나) · 길 · 알림 한 줄
#[derive(Clone, Debug, Serialize)]
pub struct StopDone {
    pub stopped: bool,
    pub via: Option<&'static str>,
    pub note: String,
}

fn decide(codex: bool, sid: &str) -> (StopCan, Option<Target>, Pre) {
    let reg = if codex { None } else { session_live::reg_in(&paths::registry_dir(), sid) };
    let pre = pre_route(codex, reg.as_ref(), cfg!(windows));
    match pre {
        Pre::No(w) => (StopCan::no(w), None, pre),
        Pre::Bg => (StopCan::yes("bg"), None, pre),
        Pre::Term(pid) => match term_for(pid) {
            Err(w) => (StopCan::no(w), None, pre),
            Ok(t) => match t.term().screen() {
                None => (StopCan::no(why::UNREAD), None, pre),
                Some(raw) => match escape_ok(&raw) {
                    Err(w) => (StopCan::no(w), None, pre),
                    Ok(()) => (StopCan::yes(t.via()), Some(t), pre),
                },
            },
        },
    }
}

fn session_codex(app: &tauri::AppHandle, sid: &str) -> R<bool> {
    use tauri::Manager;
    let state = app.state::<crate::AppState>();
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(is_codex(&conn, sid))
}

/// 멈춤 단추를 그릴 때 — 프로세스·터미널을 읽으므로(수십~수백 ms) 화면 스레드 밖에서
#[tauri::command]
pub async fn turn_stop_check(app: tauri::AppHandle, session_id: String) -> R<StopCan> {
    if !crate::channel::valid_session_id(&session_id) {
        return Err("세션 ID 가 올바르지 않습니다".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let codex = session_codex(&app, &session_id)?;
        Ok(decide(codex, &session_id).0)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 멈추기 — 진행 중인 그 요청일 때만. 멈춤을 확인하면 표식을 남기고 목록을 다시 읽게 한다
#[tauri::command]
pub async fn turn_stop(app: tauri::AppHandle, session_id: String, turn_id: i64) -> R<StopDone> {
    if !crate::channel::valid_session_id(&session_id) {
        return Err("세션 ID 가 올바르지 않습니다".into());
    }
    let app2 = app.clone();
    let sid = session_id.clone();
    let done = tauri::async_runtime::spawn_blocking(move || -> R<StopDone> {
        use tauri::Manager;
        let codex = {
            let state = app2.state::<crate::AppState>();
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            check_turn(&conn, &sid, turn_id)?;
            is_codex(&conn, &sid)
        };
        let (can, target, pre) = decide(codex, &sid);
        if !can.can {
            return Ok(StopDone { stopped: false, via: None, note: can.why.unwrap_or_default() });
        }
        let stopped = match (&pre, &target) {
            (Pre::Bg, _) => {
                crate::deliver::stop_session(&sid);
                wait_until(Duration::from_secs(4), || session_live::reg_in(&paths::registry_dir(), &sid).is_none())
            }
            (_, Some(t)) => {
                let term = t.term();
                term.key("Escape");
                wait_until(Duration::from_secs(3), || term.screen().is_some_and(|raw| !busy(&raw)))
            }
            _ => false,
        };
        let via = can.via;
        if stopped {
            let state = app2.state::<crate::AppState>();
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            record(&conn, turn_id, &crate::time::now_iso()).map_err(|e| e.to_string())?;
        }
        let note = match (stopped, via) {
            (true, Some("bg")) => "멈췄습니다 — 대화는 남아 있고, 다음 말을 보내면 이어서 실행합니다",
            (true, _) => "멈췄습니다(Esc) — 세션은 열린 채 다음 말을 기다립니다",
            (false, Some("bg")) => "멈추라고 보냈지만 세션 프로세스가 아직 남아 있습니다 — 잠시 뒤 다시 확인하세요",
            (false, _) => "Esc 를 보냈지만 멈춘 것을 확인하지 못했습니다 — 터미널을 확인하세요",
        };
        Ok(StopDone { stopped, via, note: note.into() })
    })
    .await
    .map_err(|e| e.to_string())??;
    if done.stopped {
        crate::sessions_changed(&app, vec![session_id]);
    }
    Ok(done)
}

/// 이 세션에서 앱으로 멈춘 요청들(화면이 "중단됨"으로 그린다)
#[tauri::command]
pub fn turn_stop_marks(state: tauri::State<crate::AppState>, session_id: String) -> R<Vec<Mark>> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(marks_of(&conn, &session_id))
}

fn wait_until(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
#[path = "turn_stop_tests.rs"]
mod tests;
