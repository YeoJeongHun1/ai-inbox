//! 세션 제어(0.14.0) — 세션마다 **권한 모드 · 모델 · effort** 를 보고 바꾼다. PC 화면 `components/SessionCtl.tsx` · 폰 `relay/ctl_rpc.rs`(caps `ctl1`,
//! 규격 docs/RELAY.md §4-13) · 보안 SECURITY.md "세션 제어".
//!
//! 실측(Claude Code 2.1.296 · Codex 0.162.1 — 격리 HOME · 가짜 API, 근거 표는 SECURITY.md "세션 제어"):
//! - 실행 중인 대화형 Claude 세션을 밖에서 바꾸는 길은 **허용 확인 창의 훅 응답**뿐이고 그것도 **모드만**이다(`decision.updatedPermissions` 에
//!   `{"type":"setMode","mode":…,"destination":"session"}` — 훅이 닫힌 목록에서 짓는다 · `prompt::answer_mode_by` · `prompt_hook::decide`).
//!   acceptEdits · plan · auto · dontAsk 는 그 자리에서 바뀌고, bypassPermissions 는 그 세션이 bypass 로 시작했거나
//!   `--allow-dangerously-skip-permissions` 로 시작했을 때만 바뀐다(아니면 Claude Code 가 무시 — 이번 요청은 허용된다).
//! - 사용자 설정 파일(`model` · `modelSettings.<모델>.effortLevel` · `permissions.defaultMode`)을 바꾸면 ConfigChange 훅은 불리지만
//!   **도는 세션의 모델·effort·모드는 그대로**다(다음 시작부터). 대기 훅·채널·세션 간 메시지로 넣은 `/model`·`/effort` 는 명령이 아니라 글이다.
//! - **터미널 입력 칸에 쳐 넣으면 먹는다**: 세션이 tmux 안에서 돌면 저장한 값을 바로 넣는다(`session_live` — `/model`·`/effort`·Shift+Tab ·
//!   PC 설정 `ctl_live` 로 끈다). VS Code 계열 IDE 통합 터미널은 보조 확장을 넣으면 같은 판단으로 넣는다(`session_ide`). 밖에서 입력을 넣을 길이
//!   없는 터미널(확장 없는 IDE · 확장이 켜지기 전에 시작한 세션 · JetBrains · iTerm2 …)은 `failed`(까닭) — 아래 덮어쓰기로 다음 이어 실행 때.
//! - 그래서 이 모듈의 덮어쓰기(표 `session_ctl`)는 **이 앱이 그 세션을 다음에 시작·이어 실행할 때** 붙는다 — `deliver::resume_args`(꺼진·쉬는 세션에
//!   말 넣기) · `slash::args`(대화 압축·비우기) · `codex::resume`(꺼진 Codex 스레드) · 새 작업(`deliver::start_session_with`·`codex::start_with`).
//!   CLI 설정 따르기(`cli_prefs`)보다 앞선다(세션 덮어쓰기 > 전역 덮어쓰기 > CLI 설정).
//! - `claude --resume` 은 그 세션의 **모델을 이어 받는다**(옵션 없이 다시 이어도 앞서 준 모델) · effort·모드는 그 실행에만 쓰인다(실측).
//! - `--bg` 로 돈 적 있는 세션을 그때와 **다른 옵션**으로 `--bg --resume` 하면 Claude Code 가 복사본(새 ID)을 만들 수 있다(2.1.296 실측, slash.rs) —
//!   보기의 `copy_risk` 로 알린다(전달 쪽은 복사본을 멈추고 알린다 · `deliver::resume_in_background`).
//! - Codex: 앱이 이어 실행하는 `codex exec resume` 에 `-c model=…`·`-c model_reasoning_effort=…`·`-c sandbox_mode=…`. 열린 대화형 화면(TUI)은
//!   공유 앱 서버의 `thread/settings/update`(실험 API)로 바로 바꾼다 — 화면·다음 턴에 반영(0.162.1 실측 · `session_live::codex_apply`).
//! - **제한을 새로 두지 않는다**: 전부 허용(bypassPermissions · danger-full-access)도 고를 수 있고 경고 한 줄만 붙는다(사용자가 직접 고른 값 —
//!   한 번 더 확인 없음). 폰 말이 그 세션으로 가면 기존 규칙대로 PC 확인을 거친다(`grants::needs_pc_confirm` 이 [`bypass_override`] 도 본다).
//! - 보기의 "지금" 값은 기록(요청·훅)에서 본 값이다 — 바로 넣기(`now`)로 넣은 칸은 새 요청·훅이 값을 알려 올 때까지 넣은 값을 보이고
//!   (`current_src: "live"`), 덮어쓰기가 들어가 있는지는 `in_effect`(모델 별칭 ↔ 전체 이름 포함 · [`agrees`])로 알린다.
//!   tmux 안 Claude 세션의 모드는 화면 아래 줄 이름표가 기록보다 앞선다(`current_src: "screen"` · [`seen_on_screen`]) — Shift+Tab 으로 바꾼
//!   모드는 바꿈 전용 훅 이벤트가 없어 다음 요청의 훅에서야 기록에 남는다(2.1.299 실측).
//! - 감사: 표 `ctl_log`(누가 · 어디서 · 무엇을 · 값 — 모델 이름·모드 이름뿐) · 확인 창으로 바꾼 모드는 `prompt.ctl_mode`.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::cli_prefs::CliPrefs;
use crate::db;

/// Claude Code 권한 모드(2.1.296 실행 파일의 목록 — `manual` 은 `default` 의 새 이름이라 넣지 않는다)
pub const CLAUDE_MODES: [&str; 6] = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"];
/// Claude Code `--effort` 값(2.1.296 `claude --help`)
pub const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// Claude Code 모델 별칭(2.1.296 실행 파일) — 목록 밖의 전체 이름(`claude-opus-5-5` 등)도 받는다(`free`)
pub const CLAUDE_MODELS: [&str; 9] = ["opus", "sonnet", "haiku", "fable", "best", "opusplan", "opus[1m]", "sonnet[1m]", "fable[1m]"];
/// Codex 샌드박스(이 화면의 "모드") — 앱이 이어 실행하는 `codex exec` 는 승인 정책이 늘 never 라 샌드박스가 실제 경계다
pub const CODEX_SANDBOXES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];
/// Codex `model_reasoning_effort` 로 받는 값(모델 목록 캐시의 `supported_reasoning_levels` 합집합 + 옛 값)
pub const CODEX_EFFORTS: [&str; 8] = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];
pub const FIELDS: [&str; 3] = ["mode", "model", "effort"];
const MODEL_MAX: usize = 64;
/// 감사 기록은 최근 이만큼만
const LOG_KEEP: i64 = 2000;

/// 전부 허용 값 — 경고 한 줄 · 폰 말은 PC 확인(`grants::needs_pc_confirm`)
pub const BYPASS_WARN: &str = "전부 허용 — 이 뒤로 이 세션은 어떤 도구 실행도 묻지 않고 합니다";
const CODEX_FULL_WARN: &str = "전권 — 샌드박스 없이 명령을 실행합니다(이어 실행은 승인을 묻지 않습니다)";
const DONTASK_NOTE: &str = "묻지 않음 — 미리 허용한 것 밖의 도구는 묻지 않고 거부합니다";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn as_str(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }
}

/// 세션별 덮어쓰기(없음 = CLI 설정·전역 덮어쓰기를 따름). Codex 의 `mode` 는 샌드박스
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ov {
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Ov {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none() && self.model.is_none() && self.effort.is_none()
    }
    fn get(&self, field: &str) -> Option<&String> {
        match field {
            "mode" => self.mode.as_ref(),
            "model" => self.model.as_ref(),
            _ => self.effort.as_ref(),
        }
    }
}

pub fn agent_of(conn: &Connection, sid: &str) -> Option<Agent> {
    let agent: Option<Option<String>> =
        conn.query_row("SELECT agent FROM session WHERE id = ?1", params![sid], |r| r.get(0)).optional().ok().flatten();
    agent.map(|a| if a.as_deref() == Some("codex") { Agent::Codex } else { Agent::Claude })
}

pub fn model_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= MODEL_MAX
        && !v.starts_with('-')
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '[' | ']'))
}

/// 값이 그 에이전트·칸에 맞나(빈 값은 "덮어쓰기 지움"이라 여기 오지 않는다)
pub fn valid(agent: Agent, field: &str, v: &str) -> bool {
    match (agent, field) {
        (Agent::Claude, "mode") => CLAUDE_MODES.contains(&v),
        (Agent::Claude, "effort") => CLAUDE_EFFORTS.contains(&v),
        (Agent::Codex, "mode") => CODEX_SANDBOXES.contains(&v),
        (Agent::Codex, "effort") => CODEX_EFFORTS.contains(&v),
        (_, "model") => model_ok(v),
        _ => false,
    }
}

/// 전부 허용 값인가(Claude bypassPermissions · Codex danger-full-access)
pub fn is_full(v: &str) -> bool {
    v == "bypassPermissions" || v == "danger-full-access"
}

pub fn load(conn: &Connection, sid: &str) -> Ov {
    conn.query_row("SELECT mode, model, effort FROM session_ctl WHERE session_id = ?1", params![sid], |r| {
        Ok(Ov { mode: r.get(0)?, model: r.get(1)?, effort: r.get(2)? })
    })
    .optional()
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// 덮어쓰기 하나 바꾸기(`value` None = 지움 → CLI 설정을 따름). `by` = desktop · phone:<pid> · `via` = session · task.
/// 같은 값이면 아무것도 쓰지 않는다(감사 기록도 없음)
pub fn set(conn: &Connection, sid: &str, field: &str, value: Option<&str>, by: &str, via: &str, now_iso: &str) -> Result<Ov, String> {
    if !crate::channel::valid_session_id(sid) {
        return Err("세션 ID 형식 오류".into());
    }
    let agent = agent_of(conn, sid).ok_or("세션이 없습니다")?;
    if !FIELDS.contains(&field) {
        return Err("모르는 항목입니다".into());
    }
    let value = value.map(str::trim).filter(|v| !v.is_empty());
    if let Some(v) = value {
        if !valid(agent, field, v) {
            return Err(format!("이 세션에 쓸 수 없는 값입니다: {}", crate::text::clip(v, 40)));
        }
    }
    let mut ov = load(conn, sid);
    if ov.get(field).map(String::as_str) == value {
        return Ok(ov);
    }
    let v = value.map(str::to_string);
    match field {
        "mode" => ov.mode = v,
        "model" => ov.model = v,
        _ => ov.effort = v,
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let wrote = (|| -> rusqlite::Result<()> {
        if ov.is_empty() {
            conn.execute("DELETE FROM session_ctl WHERE session_id = ?1", params![sid])?;
        } else {
            conn.execute(
                "INSERT INTO session_ctl (session_id, mode, model, effort, updated_at, updated_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(session_id) DO UPDATE SET mode = excluded.mode, model = excluded.model, effort = excluded.effort,
                     updated_at = excluded.updated_at, updated_by = excluded.updated_by",
                params![sid, ov.mode, ov.model, ov.effort, now_iso, by],
            )?;
        }
        log(conn, sid, by, via, field, value, now_iso)
    })();
    match wrote.and_then(|_| conn.execute_batch("COMMIT")) {
        Ok(()) => Ok(ov),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e.to_string())
        }
    }
}

/// 새 작업이 고른 값을 그 세션의 덮어쓰기로 남긴다 — 다음 이어 실행이 같은 옵션을 붙여 `--bg` 복사본이 생기지 않게.
/// 세션 행은 아직 없을 수 있다(수집 전) — 값은 `api::start_task` 가 이미 `valid` 로 본 것만 온다
pub fn remember_task(conn: &Connection, sid: &str, agent: Agent, ov: &Ov, now_iso: &str) {
    if ov.is_empty() || !crate::channel::valid_session_id(sid) {
        return;
    }
    let ok = |f: &str, v: &Option<String>| v.as_deref().is_none_or(|x| valid(agent, f, x));
    if !(ok("mode", &ov.mode) && ok("model", &ov.model) && ok("effort", &ov.effort)) {
        return;
    }
    let wrote = conn.execute(
        "INSERT INTO session_ctl (session_id, mode, model, effort, updated_at, updated_by) VALUES (?1, ?2, ?3, ?4, ?5, 'desktop')
         ON CONFLICT(session_id) DO UPDATE SET mode = excluded.mode, model = excluded.model, effort = excluded.effort,
             updated_at = excluded.updated_at, updated_by = excluded.updated_by",
        params![sid, ov.mode, ov.model, ov.effort, now_iso],
    );
    if wrote.is_ok() {
        for (f, v) in [("mode", &ov.mode), ("model", &ov.model), ("effort", &ov.effort)] {
            if let Some(v) = v {
                let _ = log(conn, sid, "desktop", "task", f, Some(v), now_iso);
            }
        }
    }
}

/// 감사 한 줄(값은 모드·모델·effort 이름뿐 — 글·경로 없음)
pub fn log(conn: &Connection, sid: &str, by: &str, via: &str, field: &str, value: Option<&str>, now_iso: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO ctl_log (session_id, at, by, via, field, value) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![sid, now_iso, by, via, field, value],
    )?;
    conn.execute("DELETE FROM ctl_log WHERE id <= (SELECT MAX(id) FROM ctl_log) - ?1", params![LOG_KEEP])?;
    Ok(())
}

/// 이 세션의 덮어쓰기가 전부 허용인가 — 폰 말의 PC 확인 규칙(`grants::needs_pc_confirm`)이 본다
pub fn bypass_override(conn: &Connection, sid: &str) -> bool {
    load(conn, sid).mode.as_deref().is_some_and(is_full)
}

/// 전부 허용 덮어쓰기를 **폰이** 넣었나(`updated_by` = `phone:<pid>`) — 이 세션으로 가는 폰 말은 기기 출처와 상관없이 PC 확인(`grants::needs_pc_confirm`)
pub fn phone_full_override(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode, updated_by FROM session_ctl WHERE session_id = ?1", params![sid], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))
        .optional()
        .ok()
        .flatten()
        .is_some_and(|(m, by)| m.as_deref().is_some_and(is_full) && by.as_deref().is_some_and(|b| b.starts_with("phone:")))
}

/// 앱이 이 세션을 시작·이어 실행할 때 쓸 옵션 — 전역 설정(`cli_prefs`) 위에 세션 덮어쓰기를 얹는다
pub fn layered(base: CliPrefs, ov: &Ov, agent: Agent) -> CliPrefs {
    let mut p = base;
    match agent {
        Agent::Claude => {
            if ov.mode.is_some() {
                p.claude_mode = ov.mode.clone();
            }
            if ov.model.is_some() {
                p.claude_model = ov.model.clone();
            }
            if ov.effort.is_some() {
                p.claude_effort = ov.effort.clone();
            }
        }
        Agent::Codex => {
            if ov.mode.is_some() {
                p.codex_sandbox = ov.mode.clone();
            }
            if ov.model.is_some() {
                p.codex_model = ov.model.clone();
            }
            if ov.effort.is_some() {
                p.codex_effort = ov.effort.clone();
            }
        }
    }
    p
}

/// DB 를 열어 세션 덮어쓰기까지 얹은 옵션(못 열면 CLI 설정 따르기)
pub fn prefs_for(sid: &str, agent: Agent) -> CliPrefs {
    match db::open(&crate::paths::db_path()) {
        Ok(c) => layered(crate::cli_prefs::load(&c), &load(&c, sid), agent),
        Err(_) => CliPrefs::inherit(),
    }
}

// ── 보기 ──────────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Opt {
    pub v: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn: Option<String>,
    /// Codex 모델이면 그 모델이 받는 effort(모델 목록 캐시) — 없으면 빈 칸
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
}

fn opt(v: &str, label: &str, warn: Option<&str>) -> Opt {
    Opt { v: v.into(), label: label.into(), warn: warn.map(str::to_string), efforts: vec![] }
}

/// 칸 하나의 보기
#[derive(Serialize, Clone, Debug)]
pub struct Field {
    /// 세션이 지금(마지막으로) 쓴 값 — 훅·기록에서 본 것(모르면 없음). 이 칸을 바로 넣기(`now`)로 넣었고 그 뒤 새 요청·훅이 아직
    /// 값을 알려 오지 않았으면 넣은 값(`current_src: "live"`) — 그 뒤 기록이 알려 온 값이 앞선다
    pub current: Option<String>,
    /// (가산) `current` 가 이 앱이 바로 넣은 값이면 `live` · tmux·IDE 확장 화면 아래 줄에서 읽은 모드면 `screen`(모드 칸만) — 기록에서 본 값이면 칸이 없다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_src: Option<&'static str>,
    /// (가산) 덮어쓰기가 지금 세션에 들어가 있나 — 같은 값 · 모델 별칭이 가리키는 전체 이름(`opus` ↔ `claude-opus-5-5`) · 바로 넣은 값.
    /// 덮어쓰기가 없으면 false. 화면의 "다음 이어 실행부터" 표시는 `set` 이 있고 이것이 false 일 때만
    pub in_effect: bool,
    /// 이 앱의 덮어쓰기(없음 = CLI 설정을 따름)
    pub set: Option<String>,
    /// 덮어쓰기가 먹는 때 — `next_start`(이 앱이 다음에 시작·이어 실행할 때) · `unsupported`
    pub when: &'static str,
    /// 적용 시점·한계 설명(사실만)
    pub note: String,
    pub options: Vec<Opt>,
    /// 목록 밖 값(모델 전체 이름)을 받나
    pub free: bool,
}

/// 지금 떠 있는 허용 확인 — 카드(폰은 `prompt_decide` 의 `mode`)에서 모드를 **즉시** 바꿀 수 있다
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Dialog {
    pub id: String,
    pub tool: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct CtlView {
    pub sid: String,
    pub agent: &'static str,
    pub name: String,
    /// 세션이 지금 어디에 있나(`slash::Where` — ended · bg · terminal · busy · codex · running)
    pub place: &'static str,
    pub mode: Field,
    pub model: Field,
    pub effort: Field,
    pub dialog: Option<Dialog>,
    /// `--bg` 로 돈 적 있는 세션 — 옵션을 바꾸면 다음 이어 실행이 복사본(새 ID)을 만들 수 있다
    pub copy_risk: bool,
    /// 덮어쓰기를 마지막으로 바꾼 때·곳
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
    /// (가산) 실행 중인 대화형 세션의 터미널(`tmux` · `Cursor` · `VS Code` · `iTerm2` · `Terminal` …) — 터미널에서 돌 때만
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    /// (가산) 바꾸면 이 앱이 지금 그 세션에 바로 넣을 수 있나(설정 켬 ∧ (tmux 안 ∨ 화면을 읽는 IDE 확장 터미널) ∧ Claude · 열린 Codex 화면) — `session_live`
    pub live: bool,
    /// (가산) 바로 넣을 수 있는 터미널 세션이 지금 일하는 중 — 바꾸면 이 턴이 끝나 쉴 때 넣는다(칩 '쉬면 바로 적용'). 거짓이면 칸이 없다
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_wait: bool,
    /// (가산) VS Code 계열 IDE 통합 터미널에서 도는 Claude 세션의 확장 연결 — `ok`(바로 넣음) · `missing`(확장이 연결되지 않음 — 설치하면 바로) ·
    /// `untracked`(확장이 켜지기 전에 시작한 세션 — Claude Code 를 다시 시작하면 바로) · `no_shell_integration` · `unreadable`. 그 밖의 터미널은 칸이 없다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ide_ext: Option<&'static str>,
    /// (가산) 이 세션에 바로 넣기의 마지막 결과
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_live: Option<crate::session_live::Last>,
    /// (가산 · `session_ctl_set` 응답에만) 이번 바꾸기의 바로 넣기 결과 — `now` · `pending` · `next_resume` · `failed`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<&'static str>,
}

impl CtlView {
    /// 바꾸기 응답에 이번 결과를 싣는다
    pub fn with_applied(mut self, a: &crate::session_live::Applied) -> Self {
        self.applied = Some(a.applied);
        self.reason = a.reason.clone();
        self.via = a.via;
        self
    }
}

/// Codex 모델 목록 캐시(`~/.codex/models_cache.json`) — 목록에 보이는 모델(`visibility: list`)만, (이름, 표시 이름, effort 목록)
pub fn codex_models_in(path: &std::path::Path) -> Vec<Opt> {
    let Ok(s) = std::fs::read_to_string(path) else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    let mut out = Vec::new();
    for m in v["models"].as_array().into_iter().flatten().take(64) {
        let Some(slug) = m["slug"].as_str().filter(|s| model_ok(s)) else { continue };
        if m["visibility"].as_str().is_some_and(|x| x != "list") {
            continue;
        }
        let label = m["display_name"].as_str().filter(|s| s.chars().count() <= 40 && !s.chars().any(char::is_control)).unwrap_or(slug);
        let efforts = m["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["effort"].as_str())
            .filter(|e| CODEX_EFFORTS.contains(e))
            .map(str::to_string)
            .collect();
        out.push(Opt { v: slug.into(), label: label.into(), warn: None, efforts });
    }
    out
}

fn codex_models() -> Vec<Opt> {
    codex_models_in(&crate::paths::codex_dir().join("models_cache.json"))
}

pub fn mode_options(agent: Agent) -> Vec<Opt> {
    match agent {
        Agent::Claude => vec![
            opt("default", "기본(매번 묻기)", None),
            opt("acceptEdits", "편집 자동 허용", None),
            opt("plan", "계획 모드(실행 안 함)", None),
            opt("auto", "자동(분류기가 판단)", None),
            opt("dontAsk", "묻지 않음(미리 허용한 것만)", Some(DONTASK_NOTE)),
            opt("bypassPermissions", "전부 허용", Some(BYPASS_WARN)),
        ],
        Agent::Codex => vec![
            opt("read-only", "읽기만", None),
            opt("workspace-write", "작업 폴더 쓰기", None),
            opt("danger-full-access", "전권(샌드박스 없음)", Some(CODEX_FULL_WARN)),
        ],
    }
}

pub fn model_options(agent: Agent) -> Vec<Opt> {
    match agent {
        Agent::Claude => CLAUDE_MODELS.iter().map(|m| opt(m, m, None)).collect(),
        Agent::Codex => codex_models(),
    }
}

pub fn effort_options(agent: Agent) -> Vec<Opt> {
    match agent {
        Agent::Claude => CLAUDE_EFFORTS.iter().map(|e| opt(e, e, None)).collect(),
        Agent::Codex => CODEX_EFFORTS[2..].iter().map(|e| opt(e, e, None)).collect(),
    }
}

/// 세션이 지금 쓰는 값(관찰) — 모드: 훅이 받은 마지막 `permission_mode` 와 확인 창으로 바꾼 모드 중 늦은 것 · 모델: 세션의 마지막 모델 ·
/// effort: 마지막 요청의 effort(기록에 남은 것). Codex 모드 = 스레드의 마지막 샌드박스.
/// 함께 돌려주는 것은 칸마다 그 값을 본 때(ms · 모르면 0 — 모드·모델·effort 순): 모델·effort 는 그 값을 실은 마지막 요청의 시작 시각,
/// Claude 모드는 그 훅·확인 창의 시각, Codex 샌드박스는 마지막 요청의 시작 시각
fn observed(conn: &Connection, sid: &str, agent: Agent) -> (Ov, [i64; 3]) {
    let model: Option<String> = conn.query_row("SELECT model FROM session WHERE id = ?1", params![sid], |r| r.get(0)).optional().ok().flatten().flatten();
    let (effort, effort_at): (Option<String>, i64) = conn
        .query_row(
            "SELECT effort, prompt_at FROM turn WHERE session_id = ?1 AND effort IS NOT NULL ORDER BY id DESC LIMIT 1",
            params![sid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
        .map_or((None, 0), |(e, at)| (Some(e), ms_of(&at)));
    // 마지막 요청(조건에 맞는)의 시작 시각 — 조건은 이 파일의 고정 글뿐
    let turn_at = |cond: &str| -> i64 {
        conn.query_row(&format!("SELECT prompt_at FROM turn WHERE session_id = ?1{cond} ORDER BY id DESC LIMIT 1"), params![sid], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .map_or(0, |at| ms_of(&at))
    };
    let model_at = turn_at(" AND model IS NOT NULL");
    let (mode, mode_at) = match agent {
        Agent::Claude => claude_mode_obs(conn, sid).map_or((None, 0), |(m, at)| (Some(m), at)),
        Agent::Codex => (crate::codex::thread_sandbox_kind(sid), turn_at("")),
    };
    let short = |s: Option<String>| s.filter(|x| x.len() <= 80 && !x.chars().any(char::is_control));
    (Ov { mode: short(mode), model: short(model), effort: short(effort) }, [mode_at, model_at, effort_at])
}

fn ms_of(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| d.timestamp_millis()).unwrap_or(0)
}

/// 덮어쓰기 값이 세션이 지금 쓰는 값과 같은가 — 기록에는 모델의 전체 이름이 남으므로 별칭은 그 이름의 갈래로 본다
/// (`opus` ↔ `claude-opus-5-5` · `opusplan` ↔ opus·sonnet · `[1m]` 은 기록으로 알 수 없어 떼고 본다). 모드 `manual` = `default`
pub fn agrees(agent: Agent, field: &str, set: &str, cur: &str) -> bool {
    if set == cur {
        return true;
    }
    match (agent, field) {
        (Agent::Claude, "mode") => [set, cur].iter().all(|m| matches!(*m, "default" | "manual")),
        (Agent::Claude, "model") => model_agrees(set, cur),
        _ => false,
    }
}

fn model_agrees(set: &str, cur: &str) -> bool {
    let strip = |s: &str| s.strip_suffix("[1m]").unwrap_or(s).to_ascii_lowercase();
    let (s, c) = (strip(set), strip(cur));
    if s == c {
        return true;
    }
    let fams: &[&str] = match s.as_str() {
        "opus" => &["opus"],
        "sonnet" => &["sonnet"],
        "haiku" => &["haiku"],
        "fable" => &["fable"],
        "opusplan" => &["opus", "sonnet"],
        _ => return false,
    };
    c.split(|ch: char| !ch.is_ascii_alphanumeric()).any(|t| fams.contains(&t))
}

/// Claude 의 지금 모드와 그것을 본 때(ms)
fn claude_mode_obs(conn: &Connection, sid: &str) -> Option<(String, i64)> {
    let hook: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT at, json_extract(detail, '$.permission_mode') FROM hook_event
              WHERE session_id = ?1 AND json_extract(detail, '$.permission_mode') IS NOT NULL ORDER BY at DESC, id DESC LIMIT 1",
            params![sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    let dialog: Option<(String, String)> = conn
        .query_row(
            "SELECT answered_at, ctl_mode FROM prompt WHERE session_id = ?1 AND ctl_mode IS NOT NULL AND answered_at IS NOT NULL
              ORDER BY answered_at DESC LIMIT 1",
            params![sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    match (hook, dialog) {
        (Some((ha, hm)), Some((da, dm))) => Some(if ms_of(&da) > ms_of(&ha) { (dm, ms_of(&da)) } else { (hm.unwrap_or(dm), ms_of(&ha)) }),
        (Some((ha, hm)), None) => hm.map(|m| (m, ms_of(&ha))),
        (None, Some((da, dm))) => Some((dm, ms_of(&da))),
        (None, None) => None,
    }
}

/// 이 세션에 지금 떠 있는(훅이 기다리는) 본 대화의 허용 확인 — 인자를 읽을 수 있고 대기 시간 안인 것만(카드의 [허용하고 모드 바꾸기]가 되는 것 ·
/// 하위 에이전트 요청은 그 setMode 가 어느 쪽에 먹는지 미실측이라 뺀다)
pub fn open_dialog(conn: &Connection, dir: &std::path::Path, sid: &str, now_ms: i64) -> Option<Dialog> {
    let rows: Vec<(String, Option<String>, Option<String>)> = conn
        .prepare("SELECT id, tool_name, digest FROM prompt WHERE session_id = ?1 AND source = 'hook' AND kind = 'allow' AND state = 'waiting' ORDER BY created_at DESC LIMIT 5")
        .and_then(|mut st| st.query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    rows.into_iter().find_map(|(id, tool, digest)| {
        let r = crate::prompt::read_req(dir, &id)?;
        (crate::prompt::req_ok(&r, &id)
            && Some(&r.digest) == digest.as_ref()
            && now_ms < r.expires_ms
            && r.agent_id.is_none()
            && crate::prompt::read_canonical(&r.canonical).is_some())
            .then(|| Dialog { id, tool: tool.map(|t| crate::text::clip(&t, 80)) })
    })
}

fn note_for(agent: Agent, field: &str, place: &str) -> String {
    let running = match place {
        "terminal" => "터미널에서 실행 중인 세션: tmux 안이면 바꾸는 즉시 그 터미널에 넣고(쉬는 중일 때 — 일하는 중이면 턴이 끝난 뒤), 아니면 ",
        "busy" => "일하는 중인 백그라운드 세션에는 바로 먹지 않습니다. ",
        "codex" => "",
        _ => "",
    };
    match (agent, field) {
        (Agent::Claude, "mode") => format!(
            "{running}이 앱이 이 세션을 다음에 이어 실행할 때 --permission-mode 로 붙습니다. 허용 확인 창이 떠 있으면 카드에서 [허용하고 모드 바꾸기]로 바로 바꿀 수 있습니다."
        ),
        (Agent::Claude, "model") => format!("{running}이 앱이 다음에 이어 실행할 때 --model 로 붙고, 그 뒤 Claude Code 가 이 세션에서 그 모델을 이어 씁니다."),
        (Agent::Claude, _) => format!("{running}이 앱이 다음에 이어 실행할 때 --effort 로 붙습니다(그 실행에만 — 터미널에서 이으면 원래 값)."),
        (Agent::Codex, "mode") => "열린 Codex 화면이 있으면 바로 바꾸고(다음 턴부터), 이 앱이 꺼진 스레드를 이어 실행할 때 sandbox_mode 로 붙습니다.".into(),
        (Agent::Codex, "model") => "열린 Codex 화면이 있으면 바로 바꾸고(다음 턴부터), 이 앱이 꺼진 스레드를 이어 실행할 때 model 로 붙습니다.".into(),
        (Agent::Codex, _) => "열린 Codex 화면이 있으면 바로 바꾸고(다음 턴부터), 이 앱이 꺼진 스레드를 이어 실행할 때 model_reasoning_effort 로 붙습니다.".into(),
    }
}

/// 칸의 "지금" 값 — 이 칸의 바로 넣기 마지막 결과가 `now` 이고 그 값이 지금 덮어쓰기와 같으며, 그 뒤에 새 요청·훅이 값을 알려 오지
/// 않았으면(`seen_at` 이 넣은 때보다 앞섬) 넣은 값(`live`). 아니면 기록에서 본 값 그대로(`pending`·`failed`·`next_resume` 도 그대로)
fn now_value(conn: &Connection, sid: &str, field: &str, seen: Option<String>, set: Option<&str>, seen_at: i64) -> (Option<String>, Option<&'static str>) {
    let Some(set) = set else { return (seen, None) };
    match crate::session_live::last_of(conn, sid, field) {
        Some(l) if l.applied == "now" && l.value.as_deref() == Some(set) && seen_at < ms_of(&l.at) => (Some(set.to_string()), Some("live")),
        _ => (seen, None),
    }
}

/// 세션 하나의 보기. `probe` = 세션 상태(`slash::probe_real` — 시험은 가짜). 없는 세션이면 None
pub fn view(conn: &Connection, sid: &str, probe: &crate::slash::Probe, dialog: Option<Dialog>) -> Option<CtlView> {
    let agent = agent_of(conn, sid)?;
    let ov = load(conn, sid);
    let (cur, seen_at) = observed(conn, sid, agent);
    let place = crate::slash::where_of(probe).as_str();
    let (updated_at, updated_by): (Option<String>, Option<String>) = conn
        .query_row("SELECT updated_at, updated_by FROM session_ctl WHERE session_id = ?1", params![sid], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .ok()
        .flatten()
        .unwrap_or((None, None));
    let field = |f: &str, seen: Option<String>, set: Option<String>, options: Vec<Opt>, free: bool| {
        let (current, current_src) = now_value(conn, sid, f, seen, set.as_deref(), seen_at[FIELDS.iter().position(|x| *x == f).unwrap_or(0)]);
        let in_effect = set.as_deref().is_some_and(|s| current_src.is_some() || current.as_deref().is_some_and(|c| agrees(agent, f, s, c)));
        Field { current, current_src, in_effect, set, when: "next_start", note: note_for(agent, f, place), options, free }
    };
    let copy_risk = agent == Agent::Claude
        && (db::get_meta(conn, &format!("conoti.bg.{sid}")).is_some() || probe.live.as_ref().is_some_and(|l| l.background));
    Some(CtlView {
        sid: sid.to_string(),
        agent: agent.as_str(),
        name: crate::prompt::session_name(conn, sid),
        place,
        mode: field("mode", cur.mode, ov.mode, mode_options(agent), false),
        model: field("model", cur.model, ov.model, model_options(agent), true),
        effort: field("effort", cur.effort, ov.effort, effort_options(agent), false),
        dialog: if agent == Agent::Claude { dialog } else { None },
        copy_risk,
        updated_at,
        updated_by: updated_by.map(|b| if b.starts_with("phone:") { "phone".into() } else { b }),
        term: None,
        live: false,
        live_wait: false,
        ide_ext: None,
        last_live: crate::session_live::last(conn, sid),
        applied: None,
        reason: None,
        via: None,
    })
}

/// tmux 화면 아래 줄에서 읽은 Claude 모드를 "지금" 값으로(`current_src: "screen"`) — 기록(훅)보다 앞선다(Shift+Tab 으로 바꾼 모드는
/// 다음 요청의 훅에서야 기록에 남는다). 바로 넣은 값(`live`)과 같으면 `live` 그대로 둔다
pub fn seen_on_screen(f: &mut Field, mode: &'static str) {
    if f.current_src == Some("live") && f.current.as_deref().is_some_and(|c| agrees(Agent::Claude, "mode", c, mode)) {
        return;
    }
    f.current = Some(mode.to_string());
    f.current_src = Some("screen");
    f.in_effect = f.set.as_deref().is_some_and(|s| agrees(Agent::Claude, "mode", s, mode));
}

/// 실제 환경의 보기(등록부·채널·요청 파일을 본다)
pub fn view_real(conn: &Connection, sid: &str, now_ms: i64) -> Option<CtlView> {
    if !crate::channel::valid_session_id(sid) {
        return None;
    }
    let probe = crate::slash::probe_real(conn, sid);
    let dialog = open_dialog(conn, &crate::prompt::dir(), sid, now_ms);
    let mut v = view(conn, sid, &probe, dialog)?;
    if v.agent == "claude" && v.place == "terminal" {
        if let Some(t) = crate::session_live::term_of(sid) {
            v.live = t.can && crate::session_live::enabled(conn);
            v.live_wait = v.live && t.busy;
            v.term = Some(t.name);
            v.ide_ext = t.ide_ext;
            if let Some(m) = t.mode {
                seen_on_screen(&mut v.mode, m);
            }
        }
    } else if v.agent == "codex" && crate::session_live::codex_open(sid) {
        v.live = crate::session_live::enabled(conn);
        v.term = Some("Codex".into());
    }
    Some(v)
}

// ── Tauri 명령 ───────────────────────────────────────────────────────────────

type R<T> = Result<T, String>;

#[tauri::command]
pub fn session_ctl_get(state: tauri::State<crate::AppState>, session_id: String) -> R<CtlView> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    view_real(&conn, &session_id, chrono::Utc::now().timestamp_millis()).ok_or_else(|| "세션이 없습니다".into())
}

/// 저장한 뒤 실행 중인 세션에 바로 넣기(`session_live` — 수 초 걸릴 수 있어 DB 잠금 밖·화면 스레드 밖에서). 응답 = 보기 + 이번 결과(`applied`)
#[tauri::command]
pub async fn session_ctl_set(app: tauri::AppHandle, session_id: String, field: String, value: Option<String>) -> R<CtlView> {
    let app2 = app.clone();
    let sid = session_id.clone();
    let view = tauri::async_runtime::spawn_blocking(move || -> R<CtlView> {
        let state = { use tauri::Manager; app2.state::<crate::AppState>() };
        let ask = {
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            set(&conn, &sid, &field, value.as_deref(), "desktop", "session", &crate::time::now_iso())?;
            crate::session_live::ask(&conn, &sid, &field).ok_or("세션이 없습니다")?
        };
        let applied = crate::session_live::apply(&ask);
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        crate::session_live::record(&conn, &sid, &field, ask.value.as_deref(), &applied, &crate::time::now_iso());
        Ok(view_real(&conn, &sid, chrono::Utc::now().timestamp_millis()).ok_or("세션이 없습니다")?.with_applied(&applied))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = tauri::Emitter::emit(&app, "ctl-changed", &session_id);
    Ok(view)
}

#[cfg(test)]
#[path = "session_ctl_tests.rs"]
mod tests;
