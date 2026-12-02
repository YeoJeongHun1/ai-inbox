//! 앱이 Claude Code·Codex 를 대신 실행하거나 이어 실행할 때 붙이는 옵션(0.14.0) — **CLI 설정 따르기**(기본 켬)와 항목별 덮어쓰기.
//!
//! - 따르기 켬(저장값 없음 포함): 앱은 권한 모드·모델·샌드박스 옵션을 붙이지 않는다 — CLI 가 원래 읽는 설정(`~/.claude/settings.json` 의
//!   `permissions.defaultMode`·`model`, 프로젝트 `.claude/settings*.json`, `~/.codex/config.toml` 등)을 그대로 쓴다.
//!   Codex 이어 실행은 설정에 샌드박스가 없을 때만 그 스레드가 쓰던 값을 준다(설정이 없을 때 CLI 가 그 스레드에 고른 값 — 전권은 workspace-write 로 낮춤).
//! - 따르기 끔: 이전 방식 — 이어 실행의 권한 모드를 세션 마지막 모드로(전부 허용·모름은 `default`), Codex 샌드박스를 스레드 값으로(전권은 낮춤),
//!   `/compact`·`/clear` 는 `default` 로 고정한다.
//! - 덮어쓰기(항목별, 빈 값 = 덮어쓰지 않음)는 따르기와 상관없이 앞선다: Claude 권한 모드·모델, Codex 샌드박스·모델.
//! - 이 전역 덮어쓰기 선택지에는 전권 값(`bypassPermissions`·`danger-full-access`)이 없다 — CLI 설정이 그렇게 정해 두었으면 따르기 켬일 때 그 모드로 돈다.
//!   **세션 덮어쓰기**(`session_ctl`, 0.14.0)는 사용자가 그 세션에 전부 허용을 직접 고를 수 있다(경고 한 줄 — SECURITY.md "세션 제어" 완화)
//!   — `session_ctl::layered` 가 이 구조에 얹고 `--permission-mode`·`sandbox_mode` 로 붙는다(`--dangerously-skip-permissions` 는 쓰지 않는다).
//! - 고정 유지(이 설정과 무관): 내부 호출(`llm.rs` — 안전 모드·도구 없음·세션 저장 안 함), 작업 위임(`delegate_job.rs` — 읽기 전용·도구 없음),
//!   이미지 위임(`image_job.rs` — 격리 폴더), Codex 이어 실행의 승인 정책 `never`(비대화형 실행이라 답할 사람이 없다).

use rusqlite::Connection;
use serde::Serialize;

use crate::db;

/// 숫자 설정 `setting.cli_follow` — 0 끔 · 1 켬(**저장값 없음 = 켬**)
pub const FOLLOW: &str = "cli_follow";
/// 글 설정(meta `setting.<키>`) — 빈 값·없음 = 덮어쓰지 않음
pub const CLAUDE_MODE: &str = "cli_claude_mode";
pub const CLAUDE_MODEL: &str = "cli_claude_model";
pub const CODEX_SANDBOX: &str = "cli_codex_sandbox";
pub const CODEX_MODEL: &str = "cli_codex_model";
pub const TEXT_KEYS: [&str; 4] = [CLAUDE_MODE, CLAUDE_MODEL, CODEX_SANDBOX, CODEX_MODEL];

/// 덮어쓰기로 고를 수 있는 Claude 권한 모드 — 전부 허용(bypassPermissions)은 없다
pub const CLAUDE_MODES: [&str; 5] = ["default", "acceptEdits", "plan", "auto", "dontAsk"];
/// 덮어쓰기로 고를 수 있는 Codex 샌드박스 — 전권(danger-full-access)은 없다
pub const CODEX_SANDBOXES: [&str; 2] = ["read-only", "workspace-write"];
const MODEL_MAX: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CliPrefs {
    pub follow: bool,
    pub claude_mode: Option<String>,
    pub claude_model: Option<String>,
    pub codex_sandbox: Option<String>,
    pub codex_model: Option<String>,
    /// effort — 전역 설정에는 없고 세션 덮어쓰기(`session_ctl::layered`)·새 작업에서만 채운다(`--effort`)
    pub claude_effort: Option<String>,
    /// Codex `model_reasoning_effort` — 위와 같다
    pub codex_effort: Option<String>,
}

impl CliPrefs {
    /// 저장값이 하나도 없을 때 — 따르기 켬 · 덮어쓰기 없음
    pub fn inherit() -> Self {
        CliPrefs { follow: true, ..Default::default() }
    }
}

pub fn load(conn: &Connection) -> CliPrefs {
    let text = |k: &str| db::get_meta(conn, &format!("setting.{k}")).filter(|v| text_ok(k, v) && !v.is_empty());
    CliPrefs {
        follow: db::setting_i64(conn, FOLLOW, 1) != 0,
        claude_mode: text(CLAUDE_MODE),
        claude_model: text(CLAUDE_MODEL),
        codex_sandbox: text(CODEX_SANDBOX),
        codex_model: text(CODEX_MODEL),
        claude_effort: None,
        codex_effort: None,
    }
}

/// DB 를 못 열면 따르기(저장값 없음과 같다)
pub fn load_or_inherit() -> CliPrefs {
    db::open(&crate::paths::db_path()).map(|c| load(&c)).unwrap_or_else(|_| CliPrefs::inherit())
}

/// 숫자 설정 허용 목록(api.rs)이 부른다 — 이 모듈의 키면 Some(값이 맞나)
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == FOLLOW).then_some(value == 0 || value == 1)
}

fn model_ok(v: &str) -> bool {
    v.len() <= MODEL_MAX
        && !v.starts_with('-')
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '[' | ']'))
}

/// 글 설정 값이 맞나(빈 값 = 덮어쓰지 않음은 늘 맞다). 이 모듈의 키가 아니면 false
pub fn text_ok(key: &str, v: &str) -> bool {
    if v.is_empty() {
        return TEXT_KEYS.contains(&key);
    }
    match key {
        CLAUDE_MODE => CLAUDE_MODES.contains(&v),
        CODEX_SANDBOX => CODEX_SANDBOXES.contains(&v),
        CLAUDE_MODEL | CODEX_MODEL => model_ok(v),
        _ => false,
    }
}

/// 이어 실행(`claude --bg --resume`)의 권한 모드 — 덮어쓰기 > (따르기 끔이면) 세션 마지막 모드 기준 고정 > 없음(CLI 설정)
pub fn claude_resume_mode(p: &CliPrefs, last_mode: Option<&str>) -> Option<String> {
    if let Some(m) = &p.claude_mode {
        return Some(m.clone());
    }
    (!p.follow).then(|| crate::deliver::resume_mode(last_mode).to_string())
}

/// 앱이 띄우는 Claude Code 실행에 붙일 옵션(실행 파일 뒤, 다른 인자 앞) — `mode` 는 위에서 정한 권한 모드
pub fn claude_flags(p: &CliPrefs, mode: Option<String>) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(m) = mode {
        a.extend(["--permission-mode".to_string(), m]);
    }
    if let Some(m) = &p.claude_model {
        a.extend(["--model".to_string(), m.clone()]);
    }
    if let Some(e) = &p.claude_effort {
        a.extend(["--effort".to_string(), e.clone()]);
    }
    a
}

/// 대화 압축·비우기(`claude -p --resume … /compact`)의 권한 모드 — 덮어쓰기 > (따르기 끔이면) `default` > 없음
pub fn claude_slash_mode(p: &CliPrefs) -> Option<String> {
    p.claude_mode.clone().or_else(|| (!p.follow).then(|| "default".to_string()))
}

/// Codex 모델 덮어쓰기(`-c model="…"` 값 — 검증한 글자에는 따옴표·역슬래시가 없다)
pub fn codex_model_override(p: &CliPrefs) -> Option<String> {
    p.codex_model.as_ref().map(|m| format!("model=\"{m}\""))
}

/// Codex effort 덮어쓰기(`-c model_reasoning_effort="…"` — 값은 `session_ctl::CODEX_EFFORTS` 안의 소문자 낱말뿐)
pub fn codex_effort_override(p: &CliPrefs) -> Option<String> {
    p.codex_effort.as_ref().map(|e| format!("model_reasoning_effort=\"{e}\""))
}

/// 따르기 켬 ∧ 권한 모드 덮어쓰기 없음일 때 이 세션을 이어 실행하면 CLI 설정 때문에 **전부 허용**으로 돌 수 있나 — 사용자 설정
/// (`~/.claude/settings.json`)과 그 세션 작업 폴더의 프로젝트 설정(`.claude/settings.json`·`.claude/settings.local.json`)의 `permissions.defaultMode` 를 본다.
/// 폰 말의 "전권 세션은 PC 확인" 규칙(`grants::needs_pc_confirm`)이 세션의 마지막 모드와 함께 본다(관리형 정책 설정·`--settings` 는 보지 않는다)
pub fn inherited_bypass(conn: &Connection, sid: &str) -> bool {
    let p = load(conn);
    if !p.follow || p.claude_mode.is_some() {
        return false;
    }
    let dir: Option<String> = conn
        .query_row("SELECT project_dir FROM session WHERE id = ?1", [sid], |r| r.get(0))
        .ok()
        .flatten();
    let mut files = vec![crate::paths::settings_path()];
    if let Some(d) = dir.filter(|d| !d.is_empty()) {
        let d = std::path::Path::new(&d).join(".claude");
        files.extend([d.join("settings.json"), d.join("settings.local.json")]);
    }
    files.iter().any(|f| default_mode_in(f).as_deref() == Some("bypassPermissions"))
}

fn default_mode_in(path: &std::path::Path) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.pointer("/permissions/defaultMode").and_then(|x| x.as_str()).map(str::to_string)
}

/// 설정 화면에 보일 "지금 CLI 설정" — 사용자 설정 파일만 본다(프로젝트 설정은 폴더마다 달라 여기 싣지 않는다)
#[derive(Serialize, Default)]
pub struct CliSeen {
    pub claude_mode: Option<String>,
    pub claude_model: Option<String>,
    pub codex_model: Option<String>,
    pub codex_sandbox: Option<String>,
}

pub fn seen() -> CliSeen {
    let mut out = CliSeen::default();
    if let Ok(s) = std::fs::read_to_string(crate::paths::settings_path()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            let short = |x: Option<&str>| x.filter(|t| t.len() <= 80).map(str::to_string);
            out.claude_mode = short(v.pointer("/permissions/defaultMode").and_then(|x| x.as_str()));
            out.claude_model = short(v.get("model").and_then(|x| x.as_str()));
        }
    }
    if let Ok(s) = std::fs::read_to_string(crate::paths::codex_dir().join("config.toml")) {
        out.codex_model = toml_top(&s, "model");
        out.codex_sandbox = toml_top(&s, "sandbox_mode");
    }
    out
}

/// config.toml 맨 위(첫 `[표]` 앞)의 `key = "값"` 한 줄 — 화면 표시용(못 읽으면 None)
pub(crate) fn toml_top(s: &str, key: &str) -> Option<String> {
    for line in s.lines().map(str::trim) {
        if line.starts_with('[') {
            break;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() != key {
            continue;
        }
        let v = v.split('#').next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
        return (!v.is_empty() && v.len() <= 80).then(|| v.to_string());
    }
    None
}

#[cfg(test)]
#[path = "cli_prefs_tests.rs"]
mod tests;
