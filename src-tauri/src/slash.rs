//! 세션 명령 — Claude Code 의 `/compact`(대화 압축)·`/clear`(대화 비우기)를 PC 화면의 세션 메뉴와 폰(caps `cmd1`, `relay/cmd_rpc.rs`)에서 시작하고,
//! 입력창 `/` 목록(설치된 스킬·명령의 이름·설명)을 만든다. 규격 docs/RELAY.md §4-12 · 보안 SECURITY.md "세션 명령".
//!
//! 실측(Claude Code 2.1.296, 임시 폴더의 시험 세션 · haiku):
//! - 비대화 `claude -p --resume <id> /compact` → **명령으로 처리**된다(같은 세션 ID 에 `compact_boundary` · 훅 PreCompact(manual) → SessionStart(compact)).
//! - 비대화 `claude -p --resume <id> /clear` → **명령으로 처리**된다(모델 호출 0 · 옛 세션 SessionEnd(reason=clear) → 새 세션 ID 의 SessionStart(clear)).
//!   스트림의 `conversation_reset` 뒤 줄의 `session_id` 가 새 세션이다(`new_conversation_id` 와는 다른 값).
//! - 실행 중인 터미널(TUI) 세션에 앱의 대기 훅(asyncRewake)으로 "/compact" 를 넘기면 **명령이 아니라 글**로 모델에게 간다
//!   (모델이 "직접 입력해 주세요"라고 답하고 구독 사용량만 쓴다). 채널도 모델에게 가는 글이다. 그래서 그런 세션은 안내만 한다 —
//!   **터미널에 글자를 쳐 넣는 길(키 주입·화면 조작)은 만들지 않는다.**
//! - 백그라운드(`--bg`) 세션을 옵션을 붙여 `--bg --resume` 하면 "저장된 옵션을 지키려 복사본을 띄운다"(새 ID) — 이 길은 `--bg` 를 쓰지 않고,
//!   쉬는 백그라운드 세션은 멈춘 뒤(`deliver::stop_session`) 같은 `-p --resume` 으로 돌린다(실측: 같은 ID 에서 압축).
//!
//! 지키는 것:
//! - 인자는 고정 — 명령은 [`Cmd`] 두 값의 고정 글(`/compact`·`/clear`)뿐이고 화면·폰이 보낸 글은 들어가지 않는다. 세션 ID 는 형식 검사.
//!   권한 모드는 `default` 를 명시한다(두 명령은 도구를 쓰지 않는다). 전권 우회 옵션 없음 · 셸을 거치지 않는다.
//! - 살아 있는 프로세스가 있는 세션에는 돌리지 않는다(복사본·동시 쓰기) — 실행 직전에 등록부·채널·백그라운드 관리자를 다시 본다.
//! - CLI 의 stderr 는 버린다(요청 글을 되풀이할 수 있다). stdout 은 1 MiB 까지 읽어 스트림 JSON 의 몇 칸만 보고, 결과는 고정 문구로만 알린다.
//! - `-p` 는 폴더 신뢰 창을 건너뛴다 — 이미 그 폴더에서 돈(이 앱 DB 에 기록이 있는) 세션만 고르고, 작업 폴더가 그대로 있어야 한다.
//! - `/clear` 로 끝난 옛 세션은 기존 규칙(`lifecycle::on_clear` — 삭제 예약 · 이력 보관 · 매번 묻기, docs/CLEAR.md)을 그대로 따른다.
//! - 스킬 목록은 읽기 전용 — 이름·설명(가림·200자)·출처 종류만. 경로·파일 내용·설정 값은 싣지 않는다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::State;

use crate::AppState;
use crate::{channel, db, deliver, lifecycle, paths, text, time};

/// 끝난 명령의 상태를 화면·폰에 보여 주는 시간
pub const KEEP_MS: i64 = 30 * 60_000;
/// 쉬는 백그라운드 세션을 멈추고 내려가길 기다리는 시간(`deliver` 의 이어서 실행과 같다)
const STOP_WAIT: Duration = Duration::from_secs(15);
pub const SKILLS_MAX: usize = 200;
const DESC_MAX: usize = 200;
const SKILL_FILE_MAX: u64 = 64 * 1024;
/// 프로젝트 스킬을 찾아 올라가는 폴더 수
const ANCESTORS_MAX: usize = 12;
const SKILLS_TTL: Duration = Duration::from_secs(30);

// ── 명령 ──────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cmd {
    Compact,
    Clear,
}

impl Cmd {
    pub const ALL: [Cmd; 2] = [Cmd::Compact, Cmd::Clear];

    pub fn name(self) -> &'static str {
        match self {
            Cmd::Compact => "compact",
            Cmd::Clear => "clear",
        }
    }

    pub fn parse(s: &str) -> Option<Cmd> {
        match s {
            "compact" => Some(Cmd::Compact),
            "clear" => Some(Cmd::Clear),
            _ => None,
        }
    }

    /// Claude Code 에 넘기는 고정 글 — 이것 말고는 어떤 글도 명령 자리에 들어가지 않는다
    pub fn slash(self) -> &'static str {
        match self {
            Cmd::Compact => "/compact",
            Cmd::Clear => "/clear",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cmd::Compact => "대화 압축",
            Cmd::Clear => "대화 비우기",
        }
    }

    /// 실행 시간 상한 — 압축은 긴 대화를 요약하느라 오래 걸릴 수 있다, 비우기는 모델을 부르지 않는다
    pub fn limit(self) -> Duration {
        match self {
            Cmd::Compact => Duration::from_secs(15 * 60),
            Cmd::Clear => Duration::from_secs(120),
        }
    }
}

/// `claude` 뒤의 인자 — 고정 옵션(`-p`·출력 형식) + 설정 "CLI 설정 따르기"가 정한 권한 모드·모델(`cli_prefs` — 기본은 붙이지 않음,
/// 따르기를 끄면 `default`) + 형식 검사한 세션 ID + 고정 명령 글(맨 끝). `--bg`·전권 옵션은 어떤 경우에도 없다
pub fn args(sid: &str, cmd: Cmd, prefs: &crate::cli_prefs::CliPrefs) -> Vec<String> {
    let mut a = vec!["-p".to_string()];
    a.extend(crate::cli_prefs::claude_flags(prefs, crate::cli_prefs::claude_slash_mode(prefs)));
    a.extend(["--resume", sid, "--output-format", "stream-json", "--verbose", cmd.slash()].map(str::to_string));
    a
}

// ── 세션 상태 ─────────────────────────────────────────────────────────────────

/// 세션이 지금 어디에 있나(명령을 돌릴 수 있는가 기준)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    /// 꺼짐 — 바로 돌린다
    Ended,
    /// 쉬는 백그라운드 세션 — 멈춘 뒤 돌린다
    Bg,
    /// 터미널(또는 채널)로 실행 중 — 앱이 넣는 말은 명령이 아니라 글이다
    Terminal,
    /// 백그라운드 세션이 일하는 중 · 권한 승인 대기 · 백그라운드 셸 실행 중
    Busy,
    Codex,
    /// 이 앱이 이 세션에 명령을 돌리는 중
    Running,
}

impl Where {
    pub fn as_str(self) -> &'static str {
        match self {
            Where::Ended => "ended",
            Where::Bg => "bg",
            Where::Terminal => "terminal",
            Where::Busy => "busy",
            Where::Codex => "codex",
            Where::Running => "running",
        }
    }
}

/// 못 하는 까닭 — 폰 규격의 `reason_code` 와 같은 이름(RELAY §4-12)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Off,
    NoPermission,
    NotFound,
    Codex,
    Terminal,
    Busy,
    Running,
    Pending,
    NoFolder,
    Stale,
    Limit,
    Paused,
    Blocked,
}

impl Why {
    #[cfg(test)]
    pub const ALL: [Why; 13] = [
        Why::Off,
        Why::NoPermission,
        Why::NotFound,
        Why::Codex,
        Why::Terminal,
        Why::Busy,
        Why::Running,
        Why::Pending,
        Why::NoFolder,
        Why::Stale,
        Why::Limit,
        Why::Paused,
        Why::Blocked,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Why::Off => "cmd_off",
            Why::NoPermission => "no_permission",
            Why::NotFound => "not_found",
            Why::Codex => "cmd_codex",
            Why::Terminal => "cmd_terminal",
            Why::Busy => "cmd_busy",
            Why::Running => "cmd_running",
            Why::Pending => "cmd_pending",
            Why::NoFolder => "cmd_nofolder",
            Why::Stale => "cmd_stale",
            Why::Limit => "cmd_limit",
            Why::Paused => "paused",
            Why::Blocked => "session_blocked",
        }
    }

    /// 사람에게 보이는 문구(PC 화면 · 폰 `note`·`msg`) — 오류 원문·경로 없음
    pub fn note(self, cmd: Cmd) -> String {
        match self {
            Why::Off if cmd == Cmd::Clear => "PC 설정에서 폰의 대화 비우기(/clear)를 꺼 둠".into(),
            Why::Off => "PC 설정에서 폰의 대화 압축·비우기를 꺼 둠".into(),
            Why::NoPermission => "이 기기에는 기기 관리 권한이 없습니다 — PC 에서 허용해 주세요".into(),
            Why::NotFound => "세션이 없습니다".into(),
            Why::Codex => "Codex 세션은 아직 지원하지 않습니다 — Codex 화면에서 직접 입력하세요".into(),
            Why::Terminal => format!(
                "터미널에서 실행 중인 세션입니다 — 그 터미널에서 {} 를 직접 입력하세요(앱이 넣는 말은 명령이 아니라 글로 전달됩니다)",
                cmd.slash()
            ),
            Why::Busy => "세션이 일하는 중입니다(권한 승인 대기 · 백그라운드 셸 실행 포함) — 끝난 뒤 다시 하세요".into(),
            Why::Running => "이 세션에 세션 명령이 이미 도는 중입니다".into(),
            Why::Pending => "이 세션에 아직 넣지 못한 말이 있습니다 — 보낸 말이 처리된 뒤 다시 하세요".into(),
            Why::NoFolder => "세션의 작업 폴더가 없습니다".into(),
            Why::Stale => "그 사이 이 세션에 새 요청이 생겼습니다 — 목록을 다시 받아 확인해 주세요".into(),
            Why::Limit => "방금 끝난 세션 명령이 있습니다 — 잠시 뒤 다시 하세요".into(),
            Why::Paused => "PC 에서 폰 답 받기를 멈춤".into(),
            Why::Blocked => "PC 에서 이 세션의 폰 답을 막아 둠".into(),
        }
    }
}

/// 등록부에서 본 살아 있는 프로세스
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveInfo {
    pub background: bool,
    pub idle: bool,
    pub shell: bool,
    pub waiting: bool,
}

/// 판정 재료 — [`Env::probe`] 가 채운다(시험은 직접 만든다)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub exists: bool,
    pub codex: bool,
    pub running: bool,
    pub channel: bool,
    pub live: Option<LiveInfo>,
    /// 있는 작업 폴더
    pub folder: Option<PathBuf>,
    /// 아직 넣지 못한 말(`conoti_reply` 의 confirm·delivering)
    pub pending: bool,
    /// 그 세션의 마지막 요청 id(10진 글 · 없으면 빈 글) — 폰 digest 칸
    pub last: String,
    pub name: String,
}

pub fn where_of(p: &Probe) -> Where {
    if p.codex {
        return Where::Codex;
    }
    if p.running {
        return Where::Running;
    }
    if p.channel {
        return Where::Terminal;
    }
    match &p.live {
        None => Where::Ended,
        Some(l) if !l.background => Where::Terminal,
        Some(l) if l.waiting || !l.idle || l.shell => Where::Busy,
        Some(_) => Where::Bg,
    }
}

/// 세션 상태만으로 지금 돌릴 수 있나(폰 설정·자격·횟수는 `relay/cmd_rpc.rs` 가 먼저 본다). 돌릴 수 있으면 어디에서 도는지
pub fn check(p: &Probe) -> Result<Where, Why> {
    if !p.exists {
        return Err(Why::NotFound);
    }
    match where_of(p) {
        Where::Codex => Err(Why::Codex),
        Where::Running => Err(Why::Running),
        Where::Terminal => Err(Why::Terminal),
        Where::Busy => Err(Why::Busy),
        w @ (Where::Ended | Where::Bg) => {
            if p.folder.is_none() {
                Err(Why::NoFolder)
            } else if p.pending {
                Err(Why::Pending)
            } else {
                Ok(w)
            }
        }
    }
}

/// DB 의 세션 줄 + 등록부 — 시험이 아닌 실제 판정
pub fn probe_real(conn: &Connection, sid: &str) -> Probe {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row("SELECT project_dir, agent FROM session WHERE id = ?1", params![sid], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .ok()
        .flatten();
    let Some((dir, agent)) = row.filter(|_| channel::valid_session_id(sid)) else { return Probe::default() };
    let codex = agent.as_deref() == Some("codex");
    let live = if codex {
        None
    } else {
        deliver::live_entry(sid).map(|l| LiveInfo {
            background: l.background,
            idle: l.status.as_deref() == Some("idle"),
            shell: l.shell,
            waiting: l.waiting_for.is_some(),
        })
    };
    let mut p = probe_db(conn, sid, dir, codex);
    p.live = live;
    p.channel = !codex && channel::channel_alive(sid);
    p
}

/// DB 만 보는 부분(등록부·채널 없음) — 시험과 실제가 함께 쓴다
pub fn probe_db(conn: &Connection, sid: &str, dir: Option<String>, codex: bool) -> Probe {
    let pending = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM conoti_reply WHERE session_id = ?1 AND state IN ('confirm', 'delivering'))",
            params![sid],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        != 0;
    let last = conn
        .query_row("SELECT MAX(id) FROM turn WHERE session_id = ?1", params![sid], |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
        .map(|n| n.to_string())
        .unwrap_or_default();
    Probe {
        exists: true,
        codex,
        running: running(sid),
        channel: false,
        live: None,
        folder: dir.map(PathBuf::from).filter(|d| d.is_dir()),
        pending,
        last,
        name: crate::prompt::session_name(conn, sid),
    }
}

// ── 실행 환경 ─────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
pub enum RunErr {
    Spawn,
    Timeout,
}

/// 실행 결과 — (종료 코드, stdout)
pub type ExecOut = Result<(Option<i32>, Vec<u8>), RunErr>;

/// 등록부·프로세스·CLI 를 만지는 부분 — 시험은 바꿔 끼운다
pub trait Env: Send + Sync {
    fn probe(&self, conn: &Connection, sid: &str) -> Probe;
    /// 쉬는 백그라운드 세션을 멈추고 내려갈 때까지 기다린다 — 내려가면 true
    fn stop_bg(&self, sid: &str) -> bool;
    /// 실행 직전: 이 세션에 살아 있는 프로세스(등록부·채널·백그라운드 관리자)가 없나
    fn quiet(&self, sid: &str) -> bool;
    /// 고정 인자로 claude 를 돌려 (종료 코드, stdout) — stderr 는 버린다
    fn exec(&self, cwd: &Path, args: &[String], limit: Duration) -> ExecOut;
}

pub struct RealEnv;

impl Env for RealEnv {
    fn probe(&self, conn: &Connection, sid: &str) -> Probe {
        probe_real(conn, sid)
    }

    fn stop_bg(&self, sid: &str) -> bool {
        deliver::stop_session(sid);
        let until = Instant::now() + STOP_WAIT;
        while (deliver::live_entry(sid).is_some() || deliver::daemon_active(sid)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(500));
        }
        deliver::live_entry(sid).is_none() && !deliver::daemon_active(sid)
    }

    fn quiet(&self, sid: &str) -> bool {
        deliver::live_entry(sid).is_none() && !channel::channel_alive(sid) && !deliver::daemon_active(sid)
    }

    fn exec(&self, cwd: &Path, args: &[String], limit: Duration) -> ExecOut {
        let mut c = deliver::claude_cmd().map_err(|_| RunErr::Spawn)?;
        c.current_dir(cwd).args(args);
        match crate::llm::exec_cli(c, b"", limit) {
            Ok(cap) => Ok((cap.code, cap.stdout)),
            Err(crate::llm::ExecErr::Spawn) => Err(RunErr::Spawn),
            Err(_) => Err(RunErr::Timeout),
        }
    }
}

pub fn real_env() -> Arc<dyn Env> {
    Arc::new(RealEnv)
}

// ── 실행 상태 ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Done,
    Failed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Running => "running",
            Phase::Done => "done",
            Phase::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub cmd: Cmd,
    /// `desktop` · `phone:<pid>`
    pub by: String,
    pub phase: Phase,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub note: String,
    pub pre: Option<i64>,
    pub post: Option<i64>,
    pub new_sid: Option<String>,
}

fn jobs() -> &'static Mutex<HashMap<String, Job>> {
    static J: OnceLock<Mutex<HashMap<String, Job>>> = OnceLock::new();
    J.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 그 세션의 마지막 명령(끝난 지 [`KEEP_MS`] 안 · 도는 중)
pub fn job_of(sid: &str, now: i64) -> Option<Job> {
    let mut m = jobs().lock().ok()?;
    m.retain(|_, j| j.ended_ms.is_none_or(|e| now - e < KEEP_MS));
    m.get(sid).cloned()
}

pub fn running(sid: &str) -> bool {
    jobs().lock().map(|m| m.get(sid).is_some_and(|j| j.phase == Phase::Running)).unwrap_or(false)
}

/// 자리 잡기 — 이미 도는 중이면 false(두 번 돌지 않는다)
fn claim(sid: &str, cmd: Cmd, by: &str, now: i64) -> bool {
    let Ok(mut m) = jobs().lock() else { return false };
    if m.get(sid).is_some_and(|j| j.phase == Phase::Running) {
        return false;
    }
    m.insert(
        sid.to_string(),
        Job { cmd, by: by.to_string(), phase: Phase::Running, started_ms: now, ended_ms: None, note: format!("{} 중…", cmd.label()), pre: None, post: None, new_sid: None },
    );
    true
}

/// 화면·폰에 싣는 모양(RELAY §4-12 `job`) — `viewer` 는 보는 폰의 pid(PC 화면이면 None)
pub fn job_json(j: &Job, viewer: Option<&str>) -> Value {
    let (by, mine) = match j.by.strip_prefix("phone:") {
        Some(pid) => ("phone", viewer == Some(pid)),
        None => ("desktop", viewer.is_none()),
    };
    let mut o = json!({
        "cmd": j.cmd.name(),
        "phase": j.phase.as_str(),
        "at": time::iso_from_ms(j.started_ms),
        "by": by,
        "mine": mine,
        "note": j.note,
    });
    if let Some(e) = j.ended_ms {
        o["end"] = json!(time::iso_from_ms(e));
    }
    if let (Some(a), Some(b)) = (j.pre, j.post) {
        o["pre"] = json!(a);
        o["post"] = json!(b);
    }
    if let Some(n) = &j.new_sid {
        o["new_sid"] = json!(n);
    }
    o
}

// ── 알림 ──────────────────────────────────────────────────────────────────────

/// 시작·끝 알림 — 앱이 화면(`slash-changed`)·목록·폰(`{"ev":"changed"}`)에 잇는다(`lib.rs`)
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub sid: String,
    pub cmd: Cmd,
    pub phase: Phase,
    /// 비우기에 성공했으면 새 대화의 세션
    pub new_sid: Option<String>,
    /// 옛 세션이 이번에 처음 "끝난 대화"가 됐다 — 결정 안내(`clear-detected`)를 띄운다
    pub announce: bool,
}

pub type Notifier = Arc<dyn Fn(&Event) + Send + Sync>;

fn notifier() -> &'static Mutex<Option<Notifier>> {
    static N: OnceLock<Mutex<Option<Notifier>>> = OnceLock::new();
    N.get_or_init(|| Mutex::new(None))
}

pub fn set_notifier(f: Notifier) {
    if let Ok(mut g) = notifier().lock() {
        *g = Some(f);
    }
}

fn notify(ev: &Event) {
    let f = notifier().lock().ok().and_then(|g| g.clone());
    if let Some(f) = f {
        f(ev);
    }
}

// ── 결과 읽기 ─────────────────────────────────────────────────────────────────

/// `--output-format stream-json` 에서 보는 칸만
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub boundary: bool,
    pub compact_result: Option<String>,
    pub pre: Option<i64>,
    pub post: Option<i64>,
    pub reset_at: Option<String>,
    pub result_sid: Option<String>,
    pub result_error: Option<bool>,
}

/// 한 줄 64 KiB 넘는 줄(압축 요약 본문 등)은 보지 않는다 — 필요한 칸은 모두 짧은 줄에 있다
pub fn parse_stream(out: &[u8]) -> Stream {
    let mut s = Stream::default();
    for line in out.split(|b| *b == b'\n') {
        if line.is_empty() || line.len() > 64 * 1024 {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        match (v["type"].as_str(), v["subtype"].as_str()) {
            (Some("system"), Some("compact_boundary")) => {
                s.boundary = true;
                s.pre = v["compact_metadata"]["pre_tokens"].as_i64();
                s.post = v["compact_metadata"]["post_tokens"].as_i64();
            }
            (Some("system"), Some("status")) => {
                if let Some(r) = v["compact_result"].as_str() {
                    s.compact_result = Some(text::clip(r, 20));
                }
            }
            (Some("conversation_reset"), _) if v["trigger"].as_str() == Some("clear") => {
                s.reset_at = Some(v["timestamp"].as_str().filter(|t| time::ms_of_iso(t).is_some()).map(str::to_string).unwrap_or_else(time::now_iso));
            }
            (Some("result"), _) => {
                s.result_sid = v["session_id"].as_str().filter(|x| channel::valid_session_id(x)).map(str::to_string);
                s.result_error = v["is_error"].as_bool();
            }
            _ => {}
        }
    }
    s
}

/// 실행 결과
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub note: String,
    pub pre: Option<i64>,
    pub post: Option<i64>,
    pub new_sid: Option<String>,
    pub reset_at: Option<String>,
}

fn failed(note: &str) -> Outcome {
    Outcome { ok: false, note: note.into(), pre: None, post: None, new_sid: None, reset_at: None }
}

pub fn interpret(cmd: Cmd, sid: &str, code: Option<i32>, out: &[u8]) -> Outcome {
    let s = parse_stream(out);
    match cmd {
        Cmd::Compact => {
            if s.boundary || s.compact_result.as_deref() == Some("success") {
                Outcome { ok: true, note: "압축했습니다".into(), pre: s.pre, post: s.post, new_sid: None, reset_at: None }
            } else if code == Some(0) && s.result_sid.is_some() {
                failed("압축하지 못했습니다 — Claude Code 가 압축하지 않았습니다(대화가 너무 짧거나 이미 압축된 상태일 수 있습니다)")
            } else {
                failed("압축하지 못했습니다 — Claude Code 가 오류로 끝났습니다(로그인·사용 한도·세션 기록을 확인하세요)")
            }
        }
        Cmd::Clear => match (s.reset_at, s.result_sid.filter(|n| n != sid)) {
            (Some(at), Some(new)) => Outcome { ok: true, note: "대화를 비웠습니다 — 새 대화가 시작됐습니다".into(), pre: None, post: None, new_sid: Some(new), reset_at: Some(at) },
            _ if code == Some(0) => failed("비우지 못했습니다 — Claude Code 가 대화를 비우지 않았습니다"),
            _ => failed("비우지 못했습니다 — Claude Code 가 오류로 끝났습니다(로그인·세션 기록을 확인하세요)"),
        },
    }
}

// ── 시작 ──────────────────────────────────────────────────────────────────────

/// 명령을 시작한다(바로 돌아오고 실행은 따로 도는 스레드에서). `p` 는 부른 쪽이 방금 본 판정 재료 — 여기서 다시 검사하고 자리를 잡는다.
/// `db_path` 는 끝난 뒤 /clear 처리(lifecycle)에 쓴다
pub fn start(db_path: PathBuf, sid: &str, cmd: Cmd, by: &str, env: Arc<dyn Env>, p: &Probe) -> Result<(), Why> {
    let w = check(p)?;
    let folder = p.folder.clone().ok_or(Why::NoFolder)?;
    if !channel::valid_session_id(sid) {
        return Err(Why::NotFound);
    }
    let now = chrono::Utc::now().timestamp_millis();
    if !claim(sid, cmd, by, now) {
        return Err(Why::Running);
    }
    notify(&Event { sid: sid.to_string(), cmd, phase: Phase::Running, new_sid: None, announce: false });
    let owned = sid.to_string();
    // 세션 제어(`session_ctl`)의 이 세션 덮어쓰기가 전역 설정보다 앞선다 — `-p --resume` 은 옵션과 무관하게 같은 ID(복사본 없음)
    let prefs = db::open(&db_path)
        .map(|c| crate::session_ctl::layered(crate::cli_prefs::load(&c), &crate::session_ctl::load(&c, sid), crate::session_ctl::Agent::Claude))
        .unwrap_or_else(|_| crate::cli_prefs::CliPrefs::inherit());
    let spawned = std::thread::Builder::new().name("slash-cmd".into()).spawn(move || {
        let out = run_job(&owned, cmd, w, &folder, env.as_ref(), &prefs);
        let announce = out.ok && cmd == Cmd::Clear && apply_clear(&db_path, &owned, &out);
        settle(&owned, &out, chrono::Utc::now().timestamp_millis());
        notify(&Event { sid: owned.clone(), cmd, phase: if out.ok { Phase::Done } else { Phase::Failed }, new_sid: out.new_sid.clone(), announce });
    });
    if spawned.is_err() {
        // 스레드를 못 띄웠다(자원 고갈) — 자리를 실패로 돌려놓는다
        settle(sid, &failed("실행하지 못했습니다 — 잠시 뒤 다시 하세요"), now);
        notify(&Event { sid: sid.to_string(), cmd, phase: Phase::Failed, new_sid: None, announce: false });
    }
    Ok(())
}

fn run_job(sid: &str, cmd: Cmd, w: Where, folder: &Path, env: &dyn Env, prefs: &crate::cli_prefs::CliPrefs) -> Outcome {
    // 오프라인 스위치 — `claude -p` 를 띄우지 않고(압축은 모델을 부른다) 쉬는 세션을 멈추지도 않는다
    if !crate::net_gate::allowed() {
        return failed(crate::net_gate::NOTE);
    }
    if w == Where::Bg && !env.stop_bg(sid) {
        return failed("쉬고 있는 백그라운드 세션을 멈추지 못했습니다 — 잠시 뒤 다시 하세요");
    }
    // 실행 직전 다시 — 그 사이 터미널에서 이어서 열었으면 돌리지 않는다(복사본·동시 쓰기)
    if !env.quiet(sid) {
        return failed("세션이 다시 실행 중이라 멈췄습니다 — 터미널에서 직접 입력하거나 끝난 뒤 다시 하세요");
    }
    match env.exec(folder, &args(sid, cmd, prefs), cmd.limit()) {
        Err(RunErr::Spawn) => failed("claude 를 실행하지 못했습니다 — Claude Code 가 설치돼 있는지 확인하세요"),
        Err(RunErr::Timeout) => failed("시간 안에 끝나지 않아 멈췄습니다"),
        Ok((code, stdout)) => interpret(cmd, sid, code, &stdout),
    }
}

/// /clear 성공 — 옛 세션을 "끝난 대화"로(기존 규칙 그대로), 새 대화를 잇는다. 훅이 같은 일을 하면 `on_clear` 가 두 번째를 무시한다(2초 안).
/// 처음 표시했으면 true(결정 안내를 띄운다)
fn apply_clear(db_path: &Path, sid: &str, out: &Outcome) -> bool {
    let Ok(conn) = db::open(db_path) else { return false };
    let at = out.reset_at.clone().unwrap_or_else(time::now_iso);
    let fresh = lifecycle::on_clear(&conn, sid, &at);
    if let Some(n) = &out.new_sid {
        lifecycle::link_successor(&conn, sid, n);
    }
    fresh
}

fn settle(sid: &str, out: &Outcome, now: i64) {
    if let Ok(mut m) = jobs().lock() {
        if let Some(j) = m.get_mut(sid) {
            j.phase = if out.ok { Phase::Done } else { Phase::Failed };
            j.ended_ms = Some(now);
            j.note = out.note.clone();
            j.pre = out.pre;
            j.post = out.post;
            j.new_sid = out.new_sid.clone();
        }
    }
}

// ── 보기(화면·폰 공용) ────────────────────────────────────────────────────────

/// 세션 명령 목록·상태·`/` 목록 — PC 화면(`slash_list`)과 폰(`cmd_list`)이 같은 모양을 받는다.
/// `gate` 는 명령마다 먼저 막는 까닭(폰 설정·멈춤·세션 막기·횟수 — PC 화면은 없음), `viewer` 는 보는 폰의 pid
pub fn view(sid: &str, p: &Probe, viewer: Option<&str>, gate: &dyn Fn(Cmd) -> Option<Why>, now: i64) -> Value {
    let base = check(p).err();
    let cmds: Vec<Value> = Cmd::ALL
        .iter()
        .map(|&c| match gate(c).or(base) {
            None => json!({"cmd": c.name(), "ok": true}),
            Some(w) => json!({"cmd": c.name(), "ok": false, "why": w.code(), "note": w.note(c)}),
        })
        .collect();
    let (skills, more) = skills_cached(p.codex, p.folder.as_deref());
    json!({
        "sid": sid,
        "session": text::clip(&p.name, 40),
        "agent": if p.codex { "codex" } else { "claude" },
        "where": where_of(p).as_str(),
        "last": p.last,
        "cmds": cmds,
        "job": job_of(sid, now).map(|j| job_json(&j, viewer)).unwrap_or(Value::Null),
        "skills": skills,
        "skills_more": more,
    })
}

// ── `/` 목록: 설치된 스킬·명령 ───────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Skill {
    pub name: String,
    pub desc: String,
    /// user · command · project · codex
    pub src: &'static str,
    /// 입력창에 넣을 글 — Claude 는 `/이름 `, Codex 는 `$이름 `
    pub insert: String,
}

/// 찾는 곳(시험은 가짜 폴더)
pub struct Roots {
    pub home: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
}

impl Roots {
    pub fn current() -> Roots {
        Roots { home: dirs::home_dir().unwrap_or_default(), claude: paths::claude_dir(), codex: paths::codex_dir() }
    }
}

fn valid_name(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:\-]{0,63}$").expect("re")).is_match(s)
}

/// 앞머리(`---` 사이)의 `키: 값` — 한 줄 값과 `>`·`|` 로 이어지는 들여 쓴 줄만(그 밖의 YAML 은 보지 않는다)
pub fn front_matter(src: &str) -> (HashMap<String, String>, &str) {
    let mut out = HashMap::new();
    let s = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut it = s.split_inclusive('\n');
    match it.next() {
        Some(first) if first.trim_end() == "---" => {}
        _ => return (out, s),
    }
    let mut off = s.split_inclusive('\n').next().map(str::len).unwrap_or(0);
    let mut lines: Vec<&str> = Vec::new();
    let mut closed = false;
    for l in it {
        off += l.len();
        if l.trim_end() == "---" {
            closed = true;
            break;
        }
        lines.push(l.trim_end_matches(['\n', '\r']));
    }
    if !closed {
        return (out, s);
    }
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.starts_with([' ', '\t', '#']) {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let key = k.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let mut val = v.trim().to_string();
        if matches!(val.as_str(), ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            let mut parts = Vec::new();
            while i < lines.len() && (lines[i].starts_with([' ', '\t']) || lines[i].trim().is_empty()) {
                parts.push(lines[i].trim());
                i += 1;
            }
            val = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
        } else if val.len() >= 2 && ((val.starts_with('"') && val.ends_with('"')) || (val.starts_with('\'') && val.ends_with('\''))) {
            val = val[1..val.len() - 1].replace("\\\"", "\"").replace("''", "'");
        }
        out.entry(key).or_insert(val);
    }
    (out, s.get(off..).unwrap_or(""))
}

/// 설명 한 줄 — 비밀처럼 보이는 글 가림 · 홈 경로는 ~ · 긴 토큰 같은 글 가림 · 제어 문자·연속 공백 정리 · 200자
pub fn clean_desc(s: &str, home: &Path) -> String {
    static LONG: OnceLock<Regex> = OnceLock::new();
    let mut t = text::redact(s);
    let h = home.to_string_lossy();
    if h.len() > 1 {
        t = t.replace(h.as_ref(), "~");
    }
    let long = LONG.get_or_init(|| Regex::new(r"[A-Za-z0-9+/=_\-]{40,}").expect("re"));
    let t = long.replace_all(&t, "…");
    let flat: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    text::clip(&flat, DESC_MAX)
}

fn read_small(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > SKILL_FILE_MAX {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

fn bool_key(fm: &HashMap<String, String>, k: &str) -> Option<bool> {
    match fm.get(k)?.to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// 모델이 부를 수 있고 사용자 목록에 보이는 것만 — `disable-model-invocation: true`(앱이 넣는 말로는 부를 수 없다)·`user-invocable: false` 는 뺀다
fn usable(fm: &HashMap<String, String>) -> bool {
    bool_key(fm, "disable-model-invocation") != Some(true) && bool_key(fm, "user-invocable") != Some(false)
}

/// `<root>/<이름>/SKILL.md` 들
fn scan_skill_dir(root: &Path, src: &'static str, codex: bool, home: &Path, out: &mut Vec<Skill>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs.into_iter().take(SKILLS_MAX * 2) {
        let dir_name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Codex 의 기본 스킬 묶음(`.system/<이름>`)은 한 단계 더
        if codex && dir_name == ".system" {
            scan_skill_dir(&d, src, codex, home, out);
            continue;
        }
        if dir_name.starts_with('.') {
            continue;
        }
        let Some(body) = read_small(&d.join("SKILL.md")) else { continue };
        let (fm, _) = front_matter(&body);
        if !usable(&fm) {
            continue;
        }
        let name = fm.get("name").filter(|n| !n.is_empty()).cloned().unwrap_or(dir_name);
        if !valid_name(&name) {
            continue;
        }
        let desc = clean_desc(fm.get("description").map(String::as_str).unwrap_or(""), home);
        let insert = if codex { format!("${name} ") } else { format!("/{name} ") };
        out.push(Skill { name, desc, src, insert });
    }
}

/// `<root>/*.md` 명령(Claude Code 의 사용자 정의 명령 — 하위 폴더는 보지 않는다)
fn scan_commands(root: &Path, home: &Path, out: &mut Vec<Skill>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
    files.sort();
    for f in files.into_iter().take(SKILLS_MAX * 2) {
        let Some(name) = f.file_stem().map(|n| n.to_string_lossy().into_owned()).filter(|n| valid_name(n)) else { continue };
        let Some(body) = read_small(&f) else { continue };
        let (fm, rest) = front_matter(&body);
        if !usable(&fm) {
            continue;
        }
        let raw = fm.get("description").cloned().unwrap_or_else(|| {
            rest.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("").to_string()
        });
        out.push(Skill { desc: clean_desc(&raw, home), src: "command", insert: format!("/{name} "), name });
    }
}

/// 작업 폴더에서 위로(홈 바로 아래까지 · 홈 밖이면 [`ANCESTORS_MAX`] 단계까지) — 가까운 폴더가 먼저
fn ancestors(cwd: &Path, home: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for a in cwd.ancestors().take(ANCESTORS_MAX) {
        if a == home || a.parent().is_none() {
            break;
        }
        v.push(a.to_path_buf());
    }
    v
}

/// 그 세션에서 쓸 수 있는 스킬·명령 — (목록, 상한에 걸렸나). 같은 이름은 가까운 것(프로젝트 → 사용자 → 명령)만
pub fn skills_in(codex: bool, cwd: Option<&Path>, roots: &Roots) -> (Vec<Skill>, bool) {
    let mut all = Vec::new();
    let near = cwd.map(|c| ancestors(c, &roots.home)).unwrap_or_default();
    if codex {
        for d in &near {
            scan_skill_dir(&d.join(".codex/skills"), "project", true, &roots.home, &mut all);
        }
        scan_skill_dir(&roots.codex.join("skills"), "codex", true, &roots.home, &mut all);
    } else {
        for d in &near {
            scan_skill_dir(&d.join(".claude/skills"), "project", false, &roots.home, &mut all);
            scan_commands(&d.join(".claude/commands"), &roots.home, &mut all);
        }
        scan_skill_dir(&roots.claude.join("skills"), "user", false, &roots.home, &mut all);
        scan_commands(&roots.claude.join("commands"), &roots.home, &mut all);
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|s| seen.insert(s.name.to_ascii_lowercase()));
    // 앱의 두 명령과 같은 이름은 목록 위의 명령이 맡는다
    all.retain(|s| !matches!(s.name.as_str(), "compact" | "clear"));
    all.sort_by_key(|a| a.name.to_ascii_lowercase());
    let more = all.len() > SKILLS_MAX;
    all.truncate(SKILLS_MAX);
    (all, more)
}

type SkillCache = HashMap<(bool, Option<PathBuf>), (Instant, Vec<Skill>, bool)>;

/// 30초 동안 같은 (도구, 작업 폴더)의 목록을 다시 쓴다 — 입력창이 글자마다 묻지 않게
pub fn skills_cached(codex: bool, cwd: Option<&Path>) -> (Vec<Skill>, bool) {
    // 시험은 실제 홈의 스킬을 읽지 않는다 — 바꿔 끼운 폴더만(없으면 빈 목록)
    #[cfg(test)]
    return TEST_ROOTS.with(|r| r.borrow().as_ref().map(|roots| skills_in(codex, cwd, roots)).unwrap_or_default());
    #[cfg(not(test))]
    skills_cached_real(codex, cwd)
}

#[cfg(test)]
thread_local! {
    pub static TEST_ROOTS: std::cell::RefCell<Option<Roots>> = const { std::cell::RefCell::new(None) };
}

#[cfg_attr(test, allow(dead_code))]
fn skills_cached_real(codex: bool, cwd: Option<&Path>) -> (Vec<Skill>, bool) {
    static C: OnceLock<Mutex<SkillCache>> = OnceLock::new();
    let c = C.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (codex, cwd.map(Path::to_path_buf));
    if let Ok(m) = c.lock() {
        if let Some((at, v, more)) = m.get(&key) {
            if at.elapsed() < SKILLS_TTL {
                return (v.clone(), *more);
            }
        }
    }
    let (v, more) = skills_in(codex, cwd, &Roots::current());
    if let Ok(mut m) = c.lock() {
        if m.len() > 64 {
            m.clear();
        }
        m.insert(key, (Instant::now(), v.clone(), more));
    }
    (v, more)
}

// ── PC 화면 명령 ──────────────────────────────────────────────────────────────

/// 대화 화면·입력창 `/` 목록 — 세션 명령 두 개의 가능 여부·상태와 스킬 목록
#[tauri::command]
pub fn slash_list(state: State<AppState>, sid: String) -> Result<Value, String> {
    let conn = state.conn.lock().map_err(|_| "DB 잠금 실패".to_string())?;
    let p = probe_real(&conn, &sid);
    if !p.exists {
        return Err(Why::NotFound.note(Cmd::Compact));
    }
    Ok(view(&sid, &p, None, &|_| None, chrono::Utc::now().timestamp_millis()))
}

/// 세션 메뉴·입력창의 [대화 압축]·[대화 비우기] — 비우기는 확인 창을 거쳐야(`confirmed`) 한다
#[tauri::command]
pub fn slash_run(state: State<AppState>, sid: String, cmd: String, confirmed: bool) -> Result<(), String> {
    let cmd = Cmd::parse(&cmd).ok_or("모르는 명령입니다")?;
    if cmd == Cmd::Clear && !confirmed {
        return Err("대화 비우기는 확인 창을 거쳐야 합니다".into());
    }
    let p = {
        let conn = state.conn.lock().map_err(|_| "DB 잠금 실패".to_string())?;
        probe_real(&conn, &sid)
    };
    start(paths::db_path(), &sid, cmd, "desktop", real_env(), &p).map_err(|w| w.note(cmd))
}

#[cfg(test)]
#[path = "slash_tests.rs"]
mod tests;
