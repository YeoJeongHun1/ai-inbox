//! 모델 호출 — 사용자가 이 컴퓨터에 설치·로그인해 둔 **구독 CLI**(Claude Code `claude -p` · Codex `codex exec`)로 부른다.
//!
//! 이 앱은 API 키를 받지 않는다. 대화 이력 검색(`history.rs`)과 태그 제안(`tags.rs`)이 프롬프트를 만들어 여기로 넘기면,
//! 사용자가 고른(또는 자동 감지한) CLI 를 **임시 빈 작업 폴더**에서, **도구 없이**, **세션을 저장하지 않고** 한 번 돌려 답만 받는다.
//!
//! 지키는 것:
//! - 프롬프트는 표준입력으로만 넘긴다(인자에 대화 내용을 넣지 않는다 — `ps` 로 보인다). 인자에는 모델 이름·고정 옵션·고정 지침만 있다.
//! - 내부 호출 표식: 환경변수 `AI_INBOX_INTERNAL=1` + 작업 폴더 `llm-scratch/`. 훅(`hook`·`wake`·`channel`)은 표식을 보면 바로 끝나고,
//!   수집기는 이 폴더에서 돈 세션(등록부·기록)을 사용자 세션으로 만들지 않는다 — 가짜 세션·태그가 이력 검색 대상이 되는 되먹임을 끊는다.
//! - 격리: Claude 는 `--safe-mode`(훅·MCP·CLAUDE.md·스킬·플러그인 전부 끔 — 구독 로그인은 유지, 실측) + `--tools ""` + `--no-session-persistence`.
//!   Codex 는 `--ephemeral --ignore-user-config --ignore-rules -s read-only`. 전권 우회 옵션은 어디에도 없다.
//! - 오류 문구에 CLI 의 출력(stderr 는 요청 내용을 되풀이한다 — 실측)을 옮기지 않는다. 분류한 고정 문구만.
//! - 하루 호출 상한(기본 100회 — 이 PC 의 설정 화면에서만 바꾸거나 풀 수 있다, `daily_cap`) · 제한 시간 · 한 번에 하나씩.
//!
//! 정본 설명은 docs/CLEAR.md 의 "모델 호출".

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Local;
use rusqlite::Connection;
use serde::Serialize;

use crate::{db, paths};

type R<T> = Result<T, String>;

/// 앱이 띄운 모델 호출임을 알리는 환경변수 — 훅 서브커맨드가 보면 아무것도 하지 않고 끝난다
pub const INTERNAL_ENV: &str = "AI_INBOX_INTERNAL";
pub const DEFAULT_CLAUDE_MODEL: &str = "claude-haiku-4-5-20251001";
pub const DEFAULT_CODEX_MODEL: &str = "gpt-6-luna";
/// 하루 호출 상한의 기본값 — 구독 사용량이 조용히 새지 않게(설정 `CAP_KEY` 로 바꾸거나 풀 수 있다)
pub const DAILY_CAP: i64 = 100;
/// 답 글자 상한(넘으면 자른다)
const MAX_OUT: usize = 256 * 1024;

/// 내부 호출인가(훅 서브커맨드용)
pub fn is_internal_env() -> bool {
    std::env::var_os(INTERNAL_ENV).is_some_and(|v| v == "1")
}

// ── 감지 ─────────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
pub struct CliInfo {
    pub installed: bool,
    pub version: Option<String>,
    /// Some(true) 로그인 · Some(false) 로그인 안 됨 · None 알 수 없음(옛 버전 등 — 시도는 해 본다)
    pub logged_in: Option<bool>,
    /// 로그인 방식(구독인지 API 키인지) — 표시용 짧은 말
    pub login_kind: Option<String>,
    /// Claude 만: `--safe-mode` 를 지원하는 버전인가
    pub safe_mode: bool,
}

impl CliInfo {
    pub fn usable(&self) -> bool {
        self.installed && self.logged_in != Some(false)
    }
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct Detection {
    pub claude: CliInfo,
    pub codex: CliInfo,
    pub at_ms: i64,
}

fn cache() -> &'static Mutex<Option<(Detection, Instant)>> {
    static C: OnceLock<Mutex<Option<(Detection, Instant)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

/// 마지막 감지 결과(없으면 None) — 화면을 그릴 때 기다리지 않게
pub fn last_detection() -> Option<Detection> {
    cache().lock().ok().and_then(|g| g.as_ref().map(|(d, _)| d.clone()))
}

/// 감지 결과. `max_age` 안의 것이 있으면 그대로, 아니면 새로(로그인 확인은 CLI 를 부르므로 1~2초 걸린다)
pub fn detect_cached(max_age: Duration) -> Detection {
    if let Ok(g) = cache().lock() {
        if let Some((d, at)) = g.as_ref() {
            if at.elapsed() < max_age {
                return d.clone();
            }
        }
    }
    detect()
}

pub fn detect() -> Detection {
    let d = Detection { claude: detect_claude(), codex: detect_codex(), at_ms: chrono::Utc::now().timestamp_millis() };
    if let Ok(mut g) = cache().lock() {
        *g = Some((d.clone(), Instant::now()));
    }
    d
}

fn capture_simple(mut c: Command, limit: Duration) -> Option<Captured> {
    c.stdin(Stdio::null());
    exec_cli(c, &[], limit).ok()
}

fn detect_claude() -> CliInfo {
    let mut info = CliInfo::default();
    let Ok(mut c) = crate::deliver::claude_cmd() else { return info };
    info.installed = true;
    c.arg("--version");
    info.version = capture_simple(c, Duration::from_secs(8)).and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().map(str::to_string)).filter(|v| v.len() < 40);
    if let Ok(mut h) = crate::deliver::claude_cmd() {
        h.arg("--help");
        info.safe_mode = capture_simple(h, Duration::from_secs(8)).is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("--safe-mode"));
    }
    if let Ok(mut a) = crate::deliver::claude_cmd() {
        a.args(["auth", "status", "--json"]);
        if let Some(o) = capture_simple(a, Duration::from_secs(10)) {
            (info.logged_in, info.login_kind) = parse_claude_auth(&o.stdout);
        }
    }
    info
}

/// `claude auth status --json` → (로그인 여부, 방식). 이메일·조직은 읽지도 않는다
pub fn parse_claude_auth(stdout: &[u8]) -> (Option<bool>, Option<String>) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(stdout) else { return (None, None) };
    let logged = v.get("loggedIn").and_then(|x| x.as_bool());
    let kind = v.get("authMethod").and_then(|x| x.as_str()).map(|m| match m {
        "claude.ai" => "Claude 구독".to_string(),
        other => other.chars().take(24).collect::<String>(),
    });
    (logged, if logged == Some(true) { kind } else { None })
}

fn detect_codex() -> CliInfo {
    let mut info = CliInfo::default();
    let Ok(mut c) = crate::codex::codex_cmd_for(true) else { return info };
    info.installed = true;
    info.version = crate::codex::version();
    c.args(["login", "status"]);
    if let Some(o) = capture_simple(c, Duration::from_secs(10)) {
        let mut text = crate::text::cli_text(&o.stdout);
        text.push_str(&crate::text::cli_text(&o.stderr));
        (info.logged_in, info.login_kind) = parse_codex_login(&text, o.code == Some(0));
    }
    info
}

/// `codex login status` 의 문구 → (로그인 여부, 방식). "Logged in using ChatGPT" / "Logged in using an API key" / "Not logged in"
pub fn parse_codex_login(text: &str, ok: bool) -> (Option<bool>, Option<String>) {
    let low = text.to_lowercase();
    if low.contains("not logged in") {
        return (Some(false), None);
    }
    if ok && low.contains("logged in") {
        let kind = if low.contains("chatgpt") {
            "ChatGPT 구독"
        } else if low.contains("api key") {
            "API 키(구독 아님)"
        } else {
            "로그인됨"
        };
        return (Some(true), Some(kind.to_string()));
    }
    (None, None)
}

// ── 설정 ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        }
    }
    pub fn default_model(self) -> &'static str {
        match self {
            Provider::Claude => DEFAULT_CLAUDE_MODEL,
            Provider::Codex => DEFAULT_CODEX_MODEL,
        }
    }
}

pub fn valid_model(m: &str) -> bool {
    !m.is_empty() && m.len() <= 64 && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_' || c == '[' || c == ']')
        && !m.starts_with('-')
}

/// 설정한 공급자: auto(기본) | claude | codex
pub fn provider_setting(conn: &Connection) -> String {
    db::get_meta(conn, "setting.llm_provider").filter(|p| matches!(p.as_str(), "auto" | "claude" | "codex")).unwrap_or_else(|| "auto".into())
}

pub fn model_of(conn: &Connection, p: Provider) -> String {
    db::get_meta(conn, &format!("setting.llm_model_{}", p.name())).filter(|m| valid_model(m)).unwrap_or_else(|| p.default_model().to_string())
}

// ── 가벼운 모델(응답 요약용) ─────────────────────────────────────────────────

/// Claude Code 의 별칭 — CLI 가 그때의 최신 Haiku 로 푼다(모델 등급 haiku < sonnet < opus < fable, 2.1.x 실측)
pub const LIGHT_CLAUDE_MODEL: &str = "haiku";
/// Codex 모델 목록에서 가벼운 모델을 알아보는 소개 낱말
const LIGHT_WORDS: &[&str] = &["fast", "affordable", "efficient", "lightweight", "light-weight", "mini", "small", "cheap"];

/// 응답 요약처럼 짧은 일에 쓰는 그 구독의 가장 가볍고 빠른 모델 — Claude 는 별칭 `haiku`,
/// Codex 는 설치된 CLI 가 받아 둔 모델 목록(`~/.codex/models_cache.json`)에서 고른 것(없으면 `DEFAULT_CODEX_MODEL`)
pub fn light_model(p: Provider) -> String {
    match p {
        Provider::Claude => LIGHT_CLAUDE_MODEL.to_string(),
        Provider::Codex => std::fs::read(paths::codex_dir().join("models_cache.json"))
            .ok()
            .filter(|b| b.len() < 4 * 1024 * 1024)
            .and_then(|b| pick_codex_light(&String::from_utf8_lossy(&b)))
            .unwrap_or_else(|| DEFAULT_CODEX_MODEL.to_string()),
    }
}

/// Codex 모델 목록 → 가벼운 모델. 목록에 보이는(visibility "list") 모델 중 소개에 "fast·affordable·efficient·mini…" 가 있는 것,
/// 그중 우선순위(priority — 작을수록 앞, 최신 세대가 앞이다)가 가장 앞선 것. 모르는 꼴이면 None(기본값으로)
pub fn pick_codex_light(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let models = v.get("models").and_then(|m| m.as_array())?;
    models
        .iter()
        .filter(|m| m.get("visibility").and_then(|x| x.as_str()).is_none_or(|x| x == "list"))
        .filter_map(|m| {
            let slug = m.get("slug").and_then(|x| x.as_str()).filter(|s| valid_model(s))?;
            let desc = m.get("description").and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
            LIGHT_WORDS.iter().any(|w| desc.contains(w)).then(|| (m.get("priority").and_then(|x| x.as_i64()).unwrap_or(i64::MAX), slug.to_string()))
        })
        .min_by_key(|(p, _)| *p)
        .map(|(_, s)| s)
}

fn light_gate() -> &'static Mutex<()> {
    static G: OnceLock<Mutex<()>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(()))
}

/// 모델 호출 하나를 지켜보는 쪽(응답 요약). `cancel()` 이 참이 되면 실행 중인 CLI 를 프로세스 묶음째 끝내고
/// (사용자가 요약을 껐을 때 — 남은 시간을 기다리지 않는다), `started()` 는 CLI 프로세스가 **실제로 뜬 순간** 한 번 불린다
/// (하루 횟수는 그때 센다 — 실행조차 못 한 환경 오류는 세지 않는다)
pub struct Watch<'a> {
    pub cancel: &'a dyn Fn() -> bool,
    pub started: &'a mut dyn FnMut(),
}

/// 실패를 어떻게 다룰지 — 고정 문구(`classify`·`exec_msg`·이 파일의 오류)로 가른다
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrKind {
    /// 이 PC 의 환경(로그인·한도·CLI 없음·모델 없음·옛 CLI·여러 줄 인자 불가) — 그 공급자만 한동안 쉰다. 응답은 실패로 남기지 않는다
    Env,
    /// 일시 오류(시간 초과·네트워크·서버·알 수 없는 종료) — 같은 응답을 몇 번까지 다시
    Transient,
    /// 사용자가 요약을 꺼서 멈췄다
    Cancelled,
}

pub const E_CANCELLED: &str = "요약을 꺼서 모델 호출을 멈췄습니다";
pub const E_UNUSABLE: &str = "이 세션의 구독 CLI 를 쓸 수 없습니다 — 이 PC 에 설치·로그인되어 있지 않습니다";

pub fn err_kind(msg: &str) -> ErrKind {
    if msg.starts_with(E_CANCELLED) {
        return ErrKind::Cancelled;
    }
    const ENV: &[&str] = &["로그인", "한도", "쓸 수 없습니다", "실행하지 못했습니다", "넘길 수 없습니다", "내부 오류", "찾지 못함", "업데이트하세요", "형식이 올바르지 않습니다"];
    if ENV.iter().any(|w| msg.contains(w)) { ErrKind::Env } else { ErrKind::Transient }
}

/// 요약 호출의 환경에서 뺄 변수 — 기본 API 가 아닌 곳(Bedrock·Vertex·Foundry·사용자 지정 주소)으로 보내게 하는 것.
/// 요약은 Anthropic·OpenAI 기본 API 로 돈 세션만 하므로 호출도 기본 API 로(설정 파일의 env 까지 막는 것은 CLI 동작에 달렸다)
const NON_FIRST_PARTY_ENV: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "OPENAI_BASE_URL",
];

/// 가벼운 모델로 한 번(응답 요약 — `digest.rs`). 공급자는 부르는 쪽이 정한다(그 세션의 것 — 대화가 다른 회사로 가지 않게).
/// 켜기(동의)·하루 상한은 부르는 쪽이 본다(횟수는 `w.started` 로 프로세스가 뜬 뒤에). 이력 검색과 따로 줄을 서서 사용자가 누른 검색을 기다리게 하지 않는다.
pub fn complete_light(p: Provider, system: &str, prompt: &str, timeout: Duration, w: &mut Watch) -> R<Completion> {
    crate::net_gate::check()?;
    let det = detect_cached(Duration::from_secs(300));
    let usable = match p {
        Provider::Claude => det.claude.usable(),
        Provider::Codex => det.codex.usable(),
    };
    if !usable {
        return Err(E_UNUSABLE.into());
    }
    let model = light_model(p);
    let _g = light_gate().lock().map_err(|_| "내부 오류".to_string())?;
    if (w.cancel)() {
        return Err(E_CANCELLED.into());
    }
    let mut cmd = match p {
        Provider::Claude => crate::deliver::claude_cmd()?,
        Provider::Codex => crate::codex::codex_cmd_for(true)?,
    };
    for k in NON_FIRST_PARTY_ENV {
        cmd.env_remove(k);
    }
    let dir = scratch()?;
    let text = match p {
        Provider::Claude => {
            let via_file = crate::deliver::batch_wrapper(&cmd);
            run_claude_with(&dir, cmd, &model, system, prompt, det.claude.safe_mode, timeout, Some(w), via_file)?
        }
        Provider::Codex => run_codex_with(&dir, cmd, &model, system, prompt, timeout, Some(w))?,
    };
    Ok(Completion { text, model })
}

/// 지금 쓸 공급자. auto 는 로그인된 것 중 Claude 먼저
pub fn resolve(conn: &Connection, det: &Detection) -> Option<Provider> {
    match provider_setting(conn).as_str() {
        "claude" => det.claude.usable().then_some(Provider::Claude),
        "codex" => det.codex.usable().then_some(Provider::Codex),
        _ => {
            if det.claude.usable() && det.claude.logged_in == Some(true) {
                Some(Provider::Claude)
            } else if det.codex.usable() && det.codex.logged_in == Some(true) {
                Some(Provider::Codex)
            } else if det.claude.usable() {
                Some(Provider::Claude)
            } else if det.codex.usable() {
                Some(Provider::Codex)
            } else {
                None
            }
        }
    }
}

/// 설정 한 칸: provider(auto|claude|codex) · model_claude · model_codex
pub fn set(conn: &Connection, key: &str, value: &str) -> R<()> {
    let v = value.trim();
    match key {
        "provider" => {
            if !matches!(v, "auto" | "claude" | "codex") {
                return Err("auto · claude · codex 중 하나".into());
            }
            db::set_meta(conn, "setting.llm_provider", v).map_err(|e| e.to_string())
        }
        "model_claude" | "model_codex" => {
            if !v.is_empty() && !valid_model(v) {
                return Err("모델 이름 형식이 올바르지 않습니다".into());
            }
            // 빈 값 = 기본값으로 되돌림
            db::set_meta(conn, &format!("setting.llm_{key}"), v).map_err(|e| e.to_string())
        }
        _ => Err(format!("알 수 없는 설정: {key}")),
    }
}

// ── 호출 횟수 ────────────────────────────────────────────────────────────────

fn today_key() -> String {
    format!("history.calls.{}", Local::now().format("%Y-%m-%d"))
}

pub fn calls_today(conn: &Connection) -> i64 {
    db::get_meta(conn, &today_key()).and_then(|v| v.parse().ok()).unwrap_or(0)
}

// ── 하루 상한 설정 ──────────────────────────────────────────────────────
//
// 이력 검색·태그 제안(함께 센다)과 응답 요약(`digest::CAP_KEY`, 따로 센다)의 하루 상한을 사용자가 바꾸거나 풀 수 있다.
// 저장값: 없음 = 기본값 · `1`~`CAP_MAX` 정수 = 그 횟수 · `CAP_UNLIMITED` = 제한 없음. 그 밖(0·음수·거대 값·글자)은 저장할 때 거절하고,
// 어쩌다 들어 있어도 읽을 때 기본값으로 본다. **이 PC 의 설정 화면(tauri 명령)에서만 바꾼다** — 폰 rpc 에는 이 설정을 쓰는 길이 없다
// (원격에서 구독 사용량을 늘리지 못하게 — `relay/daily_cap_tests.rs` 가 지킨다). 제한 없음이어도 줄 서기·제한 시간·입력 상한은 그대로다.

/// 하루 상한으로 정할 수 있는 가장 큰 횟수(그보다 많이 쓰려면 "제한 없음")
pub const CAP_MAX: i64 = 5_000;
/// "제한 없음" 저장값(0 이 아니다 — 0 은 잘못된 값으로 거절한다)
pub const CAP_UNLIMITED: &str = "unlimited";
/// 이력 검색·태그 제안의 하루 상한 설정 키
pub const CAP_KEY: &str = "setting.llm_daily_cap";

/// 하루 상한 저장값 해석 — `Some(n)` 하루 n회 · `None` 제한 없음. 값이 없거나 잘못됐으면 기본값
pub fn parse_cap(stored: Option<&str>, default: i64) -> Option<i64> {
    match stored.map(str::trim) {
        Some(CAP_UNLIMITED) => None,
        Some(v) => Some(v.parse::<i64>().ok().filter(|n| (1..=CAP_MAX).contains(n)).unwrap_or(default)),
        None => Some(default),
    }
}

/// 설정 키 `key` 의 하루 상한(없거나 잘못됐으면 `default`)
pub fn cap_at(conn: &Connection, key: &str, default: i64) -> Option<i64> {
    parse_cap(db::get_meta(conn, key).as_deref(), default)
}

/// 이력 검색·태그 제안의 하루 상한 — `None` 제한 없음
pub fn daily_cap(conn: &Connection) -> Option<i64> {
    cap_at(conn, CAP_KEY, DAILY_CAP)
}

/// 하루 상한 저장 — 빈 값 = 기본값으로 되돌림(키를 지운다) · `CAP_UNLIMITED` · `1`~`CAP_MAX` 정수. 그 밖은 거절(저장하지 않는다)
pub fn store_cap(conn: &Connection, key: &str, value: &str) -> R<()> {
    let v = value.trim();
    if v.is_empty() {
        return conn.execute("DELETE FROM meta WHERE key = ?1", [key]).map(|_| ()).map_err(|e| e.to_string());
    }
    let stored = if v == CAP_UNLIMITED {
        Some(v.to_string())
    } else if v.bytes().all(|b| b.is_ascii_digit()) {
        v.parse::<i64>().ok().filter(|n| (1..=CAP_MAX).contains(n)).map(|n| n.to_string())
    } else {
        None
    };
    let Some(stored) = stored else {
        return Err(format!("하루 호출 한도는 1~{CAP_MAX}회 사이의 정수이거나 '제한 없음'이어야 합니다"));
    };
    db::set_meta(conn, key, &stored).map_err(|e| e.to_string())
}

/// 오늘 `calls` 회를 썼을 때 상한 `cap` 에 닿았나(제한 없음이면 늘 아니다)
pub fn cap_reached(calls: i64, cap: Option<i64>) -> bool {
    cap.is_some_and(|c| calls >= c)
}

/// 하루 상한에 닿았을 때의 오류 문구 — 지금 설정한 한도 값을 보인다
pub fn cap_error(cap: i64) -> String {
    format!("오늘 호출 한도({cap}회)에 도달했습니다 — 설정에서 바꿀 수 있습니다")
}

/// 이력 검색·태그 제안이 오늘 하루 상한에 닿았으면 그 오류(부를 때마다 설정을 다시 읽는다 — 낮추면 바로 멈추고 올리면 바로 풀린다)
pub fn over_cap(conn: &Connection) -> Option<String> {
    let cap = daily_cap(conn);
    cap_reached(calls_today(conn), cap).then(|| cap_error(cap.unwrap_or(DAILY_CAP)))
}

// ── 호출 ─────────────────────────────────────────────────────────────────────

pub struct Completion {
    pub text: String,
    pub model: String,
}

fn gate() -> &'static Mutex<()> {
    static G: OnceLock<Mutex<()>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(()))
}

/// 하루 상한을 세면서 모델을 한 번 부른다. `system` 은 고정 지침(사용자 글 금지), `prompt` 는 표준입력으로 간다.
pub fn complete(conn: &Connection, system: &str, prompt: &str, timeout: Duration) -> R<Completion> {
    // 오프라인 스위치 — CLI 를 찾지도 띄우지도 않고, 하루 호출 수도 세지 않는다
    crate::net_gate::check()?;
    if let Some(e) = over_cap(conn) {
        return Err(e);
    }
    let det = detect_cached(Duration::from_secs(300));
    let Some(provider) = resolve(conn, &det) else {
        return Err("사용할 수 있는 구독 CLI 가 없습니다 — Claude Code 또는 Codex CLI 를 설치하고 로그인하세요".into());
    };
    let model = model_of(conn, provider);
    let _g = gate().lock().map_err(|_| "내부 오류".to_string())?;
    // 줄을 서는 동안 한도를 낮췄거나 앞 호출이 마지막 한 번을 썼을 수 있다 — 차례가 와서 다시 본다
    if let Some(e) = over_cap(conn) {
        return Err(e);
    }
    // 세는 것은 부르기 전에(오류로 끝나도 구독 사용량은 썼을 수 있다)
    let n = calls_today(conn) + 1;
    let _ = db::set_meta(conn, &today_key(), &n.to_string());
    let text = match provider {
        Provider::Claude => run_claude(crate::deliver::claude_cmd()?, &model, system, prompt, det.claude.safe_mode, timeout)?,
        Provider::Codex => run_codex(crate::codex::codex_cmd_for(true)?, &model, system, prompt, timeout)?,
    };
    Ok(Completion { text, model })
}

/// Claude Code 인자 — 도구 없음 · 세션 저장 없음 · 모든 사용자 설정·훅·MCP 끔. 대화 내용은 여기 없다(지침을 인자로 넘기는 꼴 — 시험이 본다)
#[cfg(test)]
pub fn claude_args(model: &str, system: &str, safe_mode: bool) -> Vec<String> {
    claude_args_sys(model, Sys::Text(system), safe_mode)
}

/// 고정 지침을 넘기는 방법 — 인자 그대로, 또는 파일(`--system-prompt-file` — Windows npm 래퍼 `claude.cmd` 는 여러 줄 인자를 못 넘긴다)
pub enum Sys<'a> {
    Text(&'a str),
    File(&'a Path),
}

pub fn claude_args_sys(model: &str, system: Sys, safe_mode: bool) -> Vec<String> {
    let mut a: Vec<String> = vec!["-p".into()];
    if safe_mode {
        a.push("--safe-mode".into());
    } else {
        // 옛 버전 — 가능한 만큼 끈다(훅은 내부 호출 표식을 보고 스스로 끝난다)
        a.extend(["--strict-mcp-config".into(), "--disable-slash-commands".into()]);
    }
    a.extend(["--tools".into(), String::new(), "--no-session-persistence".into(), "--output-format".into(), "text".into()]);
    a.extend(["--model".into(), model.into()]);
    match system {
        Sys::Text(s) => a.extend(["--system-prompt".into(), s.into()]),
        Sys::File(p) => a.extend(["--system-prompt-file".into(), p.to_string_lossy().to_string()]),
    }
    a
}

/// Codex 인자 — 읽기 전용 샌드박스 · 세션 저장 없음 · 사용자 설정·규칙 무시 · 마지막 글만 파일로
pub fn codex_args(model: &str, scratch: &Path, out: &Path) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let mut a: Vec<String> = ["exec", "--ephemeral", "--ignore-user-config", "--ignore-rules", "--skip-git-repo-check", "-s", "read-only", "--color", "never"].map(String::from).to_vec();
    a.extend(["-C".into(), s(scratch), "-m".into(), model.into(), "-c".into(), "model_reasoning_effort=\"low\"".into(), "-o".into(), s(out), "-".into()]);
    a
}

fn scratch() -> R<PathBuf> {
    let dir = paths::llm_scratch_dir();
    if let Some(parent) = dir.parent() {
        paths::ensure_private_dir(parent);
    }
    paths::ensure_private_dir(&dir);
    Ok(dir)
}

pub(crate) fn run_claude(cmd: Command, model: &str, system: &str, prompt: &str, safe_mode: bool, timeout: Duration) -> R<String> {
    let via_file = crate::deliver::batch_wrapper(&cmd);
    run_claude_with(&scratch()?, cmd, model, system, prompt, safe_mode, timeout, None, via_file)
}

#[cfg(test)]
fn run_claude_in(dir: &Path, cmd: Command, model: &str, system: &str, prompt: &str, safe_mode: bool, timeout: Duration) -> R<String> {
    run_claude_with(dir, cmd, model, system, prompt, safe_mode, timeout, None, false)
}

/// `via_file` = 지침을 작업 폴더의 임시 파일로 넘긴다(`--system-prompt-file`) — Windows npm 래퍼(`claude.cmd`)는 여러 줄 인자를 넘기지 못한다.
/// 그 파일은 고정 지침뿐이고(사용자 글 없음) 끝나면 지운다
#[allow(clippy::too_many_arguments)]
fn run_claude_with(dir: &Path, mut cmd: Command, model: &str, system: &str, prompt: &str, safe_mode: bool, timeout: Duration, w: Option<&mut Watch>, via_file: bool) -> R<String> {
    if !valid_model(model) {
        return Err("모델 이름 형식이 올바르지 않습니다".into());
    }
    let sys_file = if via_file {
        let f = dir.join(format!("sys-{}-{}.txt", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));
        std::fs::write(&f, system).map_err(|_| "내부 오류 — 지침 파일을 쓰지 못했습니다".to_string())?;
        Some(f)
    } else {
        None
    };
    let sys = match &sys_file {
        Some(f) => Sys::File(f),
        None => Sys::Text(system),
    };
    cmd.args(claude_args_sys(model, sys, safe_mode)).current_dir(dir).env(INTERNAL_ENV, "1");
    // 지침을 인자로 넘기면 여러 줄이다 — 래퍼에서는 위에서 파일로 돌렸다
    let res = crate::deliver::multiline_ok(&cmd).and_then(|_| exec_cli_watch(cmd, prompt.as_bytes(), timeout, w).map_err(exec_msg)).and_then(|out| finish(out, None));
    if let Some(f) = sys_file {
        let _ = std::fs::remove_file(f);
    }
    res
}

pub(crate) fn run_codex(cmd: Command, model: &str, system: &str, prompt: &str, timeout: Duration) -> R<String> {
    run_codex_with(&scratch()?, cmd, model, system, prompt, timeout, None)
}

#[cfg(test)]
fn run_codex_in(dir: &Path, cmd: Command, model: &str, system: &str, prompt: &str, timeout: Duration) -> R<String> {
    run_codex_with(dir, cmd, model, system, prompt, timeout, None)
}

fn run_codex_with(dir: &Path, mut cmd: Command, model: &str, system: &str, prompt: &str, timeout: Duration, w: Option<&mut Watch>) -> R<String> {
    if !valid_model(model) {
        return Err("모델 이름 형식이 올바르지 않습니다".into());
    }
    let out_file = dir.join(format!("out-{}-{}.txt", std::process::id(), chrono::Utc::now().timestamp_millis()));
    cmd.args(codex_args(model, dir, &out_file)).current_dir(dir).env(INTERNAL_ENV, "1");
    // Codex 에는 지침 칸이 따로 없다 — 한 덩어리로 표준입력에
    let body = format!("{system}\n\n---\n\n{prompt}");
    let res = exec_cli_watch(cmd, body.as_bytes(), timeout, w).map_err(exec_msg);
    let text = std::fs::read_to_string(&out_file).ok();
    let _ = std::fs::remove_file(&out_file);
    finish(res?, text)
}

/// 종료 코드·답을 검사한다. `file_text` 가 있으면 그것이 답(Codex `-o`)
fn finish(out: Captured, file_text: Option<String>) -> R<String> {
    let mut answer = match file_text {
        Some(t) => t,
        None => String::from_utf8_lossy(&out.stdout).to_string(),
    };
    if out.code != Some(0) {
        let mut hay = crate::text::cli_text(&out.stdout).to_lowercase();
        hay.push('\n');
        hay.push_str(&crate::text::cli_text(&out.stderr).to_lowercase());
        return Err(classify(&hay, out.code));
    }
    answer = answer.trim().to_string();
    if answer.is_empty() {
        return Err("모델이 빈 답을 보냈습니다".into());
    }
    if answer.len() > MAX_OUT {
        answer = crate::text::clip(&answer, MAX_OUT);
    }
    Ok(answer)
}

/// 실패 원인을 고정 문구로 — CLI 가 낸 글(요청 내용이 섞일 수 있다)은 옮기지 않는다
pub fn classify(hay_lower: &str, code: Option<i32>) -> String {
    let has = |ws: &[&str]| ws.iter().any(|w| hay_lower.contains(w));
    if has(&["not logged in", "please run /login", "unauthorized", "401", "authentication", "log in", "login required"]) {
        "로그인이 필요합니다 — 터미널에서 다시 로그인하세요(claude · codex login)".into()
    } else if has(&["rate limit", "usage limit", "429", "quota", "limit reached", "too many requests"]) {
        "구독 사용 한도에 걸렸습니다 — 잠시 뒤에 다시 시도하세요".into()
    } else if hay_lower.contains("model") && has(&["not found", "unknown", "invalid", "does not exist", "not supported", "unavailable", "not available"]) {
        "모델을 쓸 수 없습니다 — 설정에서 모델 이름을 바꾸세요".into()
    } else if has(&["unknown option", "unrecognized option", "unexpected argument", "unknown argument"]) {
        // 옛 CLI 가 모르는 옵션(--system-prompt-file 등)
        "CLI 가 이 옵션을 모릅니다 — Claude Code·Codex CLI 를 최신으로 업데이트하세요".into()
    } else if has(&[
        "network", "econnreset", "econnrefused", "etimedout", "enotfound", "eai_again", "socket hang up", "fetch failed", "connection error",
        "timed out", "overloaded", "529", "502", "503", "504", "service unavailable", "bad gateway", "internal server error",
    ]) {
        "네트워크·서버 오류로 답을 받지 못했습니다 — 잠시 뒤에 다시 시도합니다".into()
    } else {
        format!("모델 호출이 실패했습니다(종료 코드 {})", code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()))
    }
}

// ── 프로세스 실행 ────────────────────────────────────────────────────────────

pub struct Captured {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub enum ExecErr {
    Spawn,
    Timeout,
    /// 지켜보는 쪽(`Watch::cancel`)이 멈추라고 했다
    Cancelled,
}

fn exec_msg(e: ExecErr) -> String {
    match e {
        ExecErr::Spawn => "모델 CLI 를 실행하지 못했습니다".into(),
        ExecErr::Timeout => "모델이 제한 시간 안에 답하지 않았습니다".into(),
        ExecErr::Cancelled => E_CANCELLED.into(),
    }
}

/// 출력을 상한까지 모으는 읽기 스레드. 자식이 남긴 손자 프로세스가 파이프를 쥐고 있어도 `collect` 가 오래 기다리지 않게 공유 버퍼를 쓴다
struct Reader {
    buf: std::sync::Arc<Mutex<Vec<u8>>>,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

fn read_capped(mut r: impl Read + Send + 'static, cap: usize) -> Reader {
    let buf = std::sync::Arc::new(Mutex::new(Vec::new()));
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (b2, d2) = (buf.clone(), done.clone());
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut b) = b2.lock() {
                        if b.len() < cap {
                            let take = n.min(cap - b.len());
                            b.extend_from_slice(&chunk[..take]);
                        }
                    }
                    // 넘치는 분은 버리되 계속 읽어 자식이 막히지 않게 한다
                }
            }
        }
        d2.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    Reader { buf, done }
}

impl Reader {
    /// 읽기가 끝나기를 잠깐(최대 `wait`) 기다린 뒤 모인 만큼 가져온다
    fn collect(self, wait: Duration) -> Vec<u8> {
        let until = Instant::now() + wait;
        while !self.done.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.buf.lock().map(|b| b.clone()).unwrap_or_default()
    }
}

/// 명령을 돌린다: 표준입력에 `input` 을 쓰고 닫고, 제한 시간을 넘기면 죽인다. 출력은 상한까지만 모은다
pub fn exec_cli(cmd: Command, input: &[u8], limit: Duration) -> Result<Captured, ExecErr> {
    exec_cli_watch(cmd, input, limit, None)
}

/// `exec_cli` + 지켜보기: 프로세스가 뜬 순간 `w.started()` 를 한 번 부르고, 도는 동안 `w.cancel()` 이 참이 되면 시간 초과와 같이
/// 프로세스 묶음째 끝낸다(`ExecErr::Cancelled`)
pub fn exec_cli_watch(mut cmd: Command, input: &[u8], limit: Duration, mut w: Option<&mut Watch>) -> Result<Captured, ExecErr> {
    crate::deliver::no_console(&mut cmd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // 자기 프로세스 그룹에서 돌려, 시간 초과 때 CLI 가 띄운 하위 프로세스까지 함께 끝낸다
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // Windows: 멈춘 채 만들어(창 없이는 그대로) 작업 개체에 넣은 뒤에 푼다 — `win_job` 참고
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, win_job::CREATE_NO_WINDOW | win_job::CREATE_SUSPENDED);
    let mut child = cmd.spawn().map_err(|_| ExecErr::Spawn)?;
    #[cfg(windows)]
    let job = win_job::Job::adopt(&child);
    #[cfg(windows)]
    if !win_job::resume(child.id()) {
        // 풀지 못한 자식은 영영 멈춰 있다 — 끝내고 실행 실패로
        let _ = child.kill();
        let _ = child.wait();
        return Err(ExecErr::Spawn);
    }
    if let Some(w) = w.as_mut() {
        (w.started)();
    }
    let stdin = child.stdin.take();
    let data = input.to_vec();
    let writer = std::thread::spawn(move || {
        if let Some(mut s) = stdin {
            let _ = s.write_all(&data); // 자식이 먼저 끝나면 실패해도 된다
        }
    });
    let out = child.stdout.take().map(|o| read_capped(o, 4 * MAX_OUT));
    let err = child.stderr.take().map(|e| read_capped(e, 64 * 1024));
    let until = Instant::now() + limit;
    let mut cancelled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                cancelled = w.as_ref().is_some_and(|w| (w.cancel)());
                if Instant::now() < until && !cancelled {
                    std::thread::sleep(Duration::from_millis(40));
                    continue;
                }
            }
            Err(_) => {}
        }
        // 시간 초과·취소(·기다리기 실패) — 프로세스 묶음째 끝낸다
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        // Windows 에는 프로세스 그룹 신호가 없다 — 작업 개체째 끝낸다(`kill` 은 직계 자식만 끝낸다)
        #[cfg(windows)]
        if let Some(j) = &job {
            j.terminate();
        }
        let _ = child.kill();
        let _ = child.wait();
        break None;
    };
    // 손자 프로세스가 파이프를 쥐고 있어도 오래 붙잡히지 않는다
    let stdout = out.map(|r| r.collect(Duration::from_secs(2))).unwrap_or_default();
    let stderr = err.map(|r| r.collect(Duration::from_millis(500))).unwrap_or_default();
    drop(writer);
    match status {
        Some(s) => Ok(Captured { code: s.code(), stdout, stderr }),
        None if cancelled => Err(ExecErr::Cancelled),
        None => Err(ExecErr::Timeout),
    }
}

/// Windows: 시간 초과 때 CLI 가 띄운 하위 프로세스(손자·증손자)까지 끝내는 작업 개체(Job Object).
///
/// 프로세스 목록의 부모 pid 로 나무를 더듬으면, 끝난 부모의 pid 가 재사용됐을 때 무관한 프로세스를 끝낼 수 있고 목록을 뜬 뒤에 뜬 손자·
/// 중간 부모가 먼저 끝난 손자는 놓친다. 작업 소속은 커널이 새 프로세스에 물려주므로 둘 다 없다(pid 로 고르지 않는다).
/// 자식은 멈춘 채(`CREATE_SUSPENDED`) 만들어 작업에 넣은 뒤에 풀어, 넣기 전에 손자를 띄울 틈도 없다.
/// 제한(`KILL_ON_JOB_CLOSE`)은 걸지 않는다 — 정상으로 끝난 뒤 작업을 닫아도 남은 프로세스는 두고(유닉스의 프로세스 그룹처럼 시간 초과 때만
/// 끝낸다, CLI 가 따로 띄운 업데이트 같은 것을 끊지 않게)
#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32};
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    pub use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

    pub struct Job(HANDLE);

    impl Job {
        /// 새 작업을 만들어 (아직 멈춰 있는) 자식을 넣는다. 못 넣으면 None — 그때는 시간 초과 때 직계 자식만 끝난다
        pub fn adopt(child: &std::process::Child) -> Option<Job> {
            // SAFETY: 이름·보안 속성 없는 새 작업. 핸들은 Job 이 닫는다. 자식 핸들은 child 가 살아 있는 동안 유효하다
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let job = Job(h);
                (AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) != 0).then_some(job)
            }
        }

        /// 작업 안의 프로세스를 모두 끝낸다
        pub fn terminate(&self) {
            // SAFETY: 이 Job 이 연 핸들
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: 이 Job 이 연 핸들을 한 번만 닫는다
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// 멈춘 채 만든 프로세스 `pid` 의 스레드를 푼다(std 는 주 스레드 핸들을 안정 API 로 내주지 않는다). 하나도 못 풀면 false.
    /// 호출하는 쪽이 그 프로세스 핸들(`Child`)을 쥐고 있어 pid 가 재사용될 수 없다
    pub fn resume(pid: u32) -> bool {
        let mut resumed = false;
        // SAFETY: 스냅샷·스레드 핸들은 여기서 열고 닫는다. THREADENTRY32 는 dwSize 를 채워 넘긴다
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut e: THREADENTRY32 = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut ok = Thread32First(snap, &mut e) != 0;
            while ok {
                if e.th32OwnerProcessID == pid {
                    let h = OpenThread(THREAD_SUSPEND_RESUME, 0, e.th32ThreadID);
                    if !h.is_null() {
                        resumed |= ResumeThread(h) != u32::MAX;
                        CloseHandle(h);
                    }
                }
                ok = Thread32Next(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        resumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 오프라인 스위치가 켜져 있으면 모델 호출이 CLI 를 찾거나 띄우지 않고(구독 사용량·하루 호출 수 그대로) 고정 문구로 끝난다.
    /// 스위치 확인을 빼면 CLI 감지·실행으로 넘어가 다른 오류가 된다
    #[test]
    fn offline_switch_spawns_no_model_cli() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        // 오늘 한도를 다 쓴 상태 — 스위치 확인이 없으면 한도 오류로 끝나 CLI 감지까지 가지 않는다(변이 점검이 실제 CLI 를 부르지 않게)
        crate::db::set_meta(&c, &today_key(), &DAILY_CAP.to_string()).unwrap();
        let _off = crate::net_gate::force(true);
        assert_eq!(complete(&c, "지침", "발췌", Duration::from_secs(1)).err().as_deref(), Some(crate::net_gate::NOTE));
        assert_eq!(calls_today(&c), DAILY_CAP, "하루 호출 수를 세지 않는다");
        let (cancel, mut started) = (|| false, || panic!("CLI 를 띄우지 않는다"));
        let mut w = Watch { cancel: &cancel, started: &mut started };
        for p in [Provider::Claude, Provider::Codex] {
            assert_eq!(complete_light(p, "지침", "발췌", Duration::from_secs(1), &mut w).err().as_deref(), Some(crate::net_gate::NOTE));
        }
    }

    #[test]
    #[cfg(windows)]
    fn timeout_ends_grandchildren_on_windows() {
        // cmd(자식)가 띄운 ping(손자)이 출력 파일을 쥐고 있다 — 손자가 살아 있으면 그 파일을 지울 수 없다
        let dir = std::env::temp_dir().join(format!("aiinbox-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let held = dir.join("held.txt");
        let mut c = Command::new("cmd");
        // cmd 의 따옴표 규칙은 Rust 의 인자 이스케이프와 다르다 — 그대로 넘긴다
        std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/C ping -n 60 127.0.0.1 > \"{}\"", held.display()));
        let t = Instant::now();
        assert!(matches!(exec_cli(c, b"", Duration::from_secs(2)), Err(ExecErr::Timeout)));
        assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
        let until = Instant::now() + Duration::from_secs(5);
        while std::fs::remove_file(&held).is_err() {
            assert!(Instant::now() < until, "손자 프로세스(ping)가 아직 파일을 쥐고 있다");
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn timeout_ends_orphaned_grandchildren_on_windows() {
        // 가운데 cmd 가 `start /b` 로 ping 을 띄우고 먼저 끝난다 — ping 의 부모 pid 는 이미 없는 프로세스라 부모 pid 로 나무를 더듬으면 놓친다.
        // 바깥 cmd 는 두 번째 ping 으로 버틴다(시간 초과가 나게)
        let dir = std::env::temp_dir().join(format!("aiinbox-orphan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let held = dir.join("held.txt");
        let mut c = Command::new("cmd");
        std::os::windows::process::CommandExt::raw_arg(
            &mut c,
            format!("/C cmd /C start /b ping -n 60 127.0.0.1 > \"{}\" & ping -n 60 127.0.0.1 > nul", held.display()),
        );
        assert!(matches!(exec_cli(c, b"", Duration::from_secs(3)), Err(ExecErr::Timeout)));
        let until = Instant::now() + Duration::from_secs(5);
        while std::fs::remove_file(&held).is_err() {
            assert!(Instant::now() < until, "부모를 잃은 손자 프로세스(ping)가 아직 파일을 쥐고 있다");
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_auth_parsing_hides_identity() {
        let (l, k) = parse_claude_auth(br#"{"loggedIn":true,"authMethod":"claude.ai","email":"a@b.c","orgName":"x"}"#);
        assert_eq!((l, k.as_deref()), (Some(true), Some("Claude 구독")));
        assert_eq!(parse_claude_auth(br#"{"loggedIn":false}"#), (Some(false), None));
        assert_eq!(parse_claude_auth(b"not json"), (None, None));
    }

    #[test]
    fn codex_login_parsing() {
        assert_eq!(parse_codex_login("Logged in using ChatGPT", true), (Some(true), Some("ChatGPT 구독".into())));
        assert_eq!(parse_codex_login("Logged in using an API key - sk-***", true).1.as_deref(), Some("API 키(구독 아님)"));
        assert_eq!(parse_codex_login("Not logged in", false), (Some(false), None));
        assert_eq!(parse_codex_login("???", false), (None, None));
    }

    #[test]
    fn resolve_prefers_logged_in_and_respects_choice() {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        let ok = |l| CliInfo { installed: true, logged_in: l, ..Default::default() };
        let none = CliInfo::default();
        let d = |cl: &CliInfo, cx: &CliInfo| Detection { claude: cl.clone(), codex: cx.clone(), at_ms: 0 };
        assert_eq!(resolve(&c, &d(&ok(Some(true)), &ok(Some(true)))), Some(Provider::Claude));
        assert_eq!(resolve(&c, &d(&ok(Some(false)), &ok(Some(true)))), Some(Provider::Codex), "로그인 안 된 쪽은 건너뛴다");
        assert_eq!(resolve(&c, &d(&none, &none)), None, "둘 다 없으면 모델 없이 찾기만");
        set(&c, "provider", "codex").unwrap();
        assert_eq!(resolve(&c, &d(&ok(Some(true)), &ok(Some(true)))), Some(Provider::Codex));
        assert_eq!(resolve(&c, &d(&ok(Some(true)), &ok(Some(false)))), None, "고른 쪽이 로그인 안 됐으면 다른 쪽으로 몰래 넘어가지 않는다");
        assert!(set(&c, "provider", "openai").is_err());
        assert!(set(&c, "model_claude", "haiku; rm -rf").is_err() && set(&c, "model_claude", "--evil").is_err());
        set(&c, "model_codex", "gpt-6-sol").unwrap();
        assert_eq!(model_of(&c, Provider::Codex), "gpt-6-sol");
        set(&c, "model_codex", "").unwrap();
        assert_eq!(model_of(&c, Provider::Codex), DEFAULT_CODEX_MODEL, "빈 값은 기본으로");
    }

    // ── 하루 상한 설정 ──

    #[test]
    fn cap_parse_falls_back_to_default_on_missing_or_bad_values() {
        assert_eq!(parse_cap(None, 100), Some(100), "값 없음 = 기본");
        assert_eq!(parse_cap(Some(""), 100), Some(100));
        assert_eq!(parse_cap(Some("300"), 100), Some(300));
        assert_eq!(parse_cap(Some(" 1 "), 100), Some(1));
        assert_eq!(parse_cap(Some("5000"), 150), Some(CAP_MAX));
        assert_eq!(parse_cap(Some("unlimited"), 100), None, "제한 없음");
        // 잘못된 값은 기본으로 — 0 은 "제한 없음"이 아니다(0회도 아니다)
        for bad in ["0", "-1", "-100", "5001", "99999999999999999999", "abc", "1e3", "3.5", "UNLIMITED", "none", "∞"] {
            assert_eq!(parse_cap(Some(bad), 150), Some(150), "{bad:?} → 기본");
        }
    }

    #[test]
    fn cap_store_validates_and_resets() {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        assert_eq!(daily_cap(&c), Some(DAILY_CAP), "처음엔 기본 100");
        store_cap(&c, CAP_KEY, "250").unwrap();
        assert_eq!((daily_cap(&c), db::get_meta(&c, CAP_KEY).as_deref()), (Some(250), Some("250")));
        store_cap(&c, CAP_KEY, " 007 ").unwrap();
        assert_eq!(db::get_meta(&c, CAP_KEY).as_deref(), Some("7"), "정수로 고쳐 저장");
        store_cap(&c, CAP_KEY, CAP_UNLIMITED).unwrap();
        assert_eq!(daily_cap(&c), None);
        // 잘못된 값은 거절하고 저장값을 건드리지 않는다
        for bad in ["0", "-5", "5001", "1e3", "+5", "12a", "UNLIMITED", "무제한", "99999999999999999999"] {
            let e = store_cap(&c, CAP_KEY, bad).unwrap_err();
            assert!(e.contains("1~5000회"), "{bad:?}: {e}");
            assert_eq!(daily_cap(&c), None, "{bad:?} 가 저장값을 바꿨다");
        }
        // 빈 값 = 기본값으로 되돌림(키를 지운다)
        store_cap(&c, CAP_KEY, "").unwrap();
        assert_eq!((daily_cap(&c), db::get_meta(&c, CAP_KEY)), (Some(DAILY_CAP), None));
        // 누가 DB 에 직접 이상한 값을 넣어도 기본으로 본다
        db::set_meta(&c, CAP_KEY, "-3").unwrap();
        assert_eq!(daily_cap(&c), Some(DAILY_CAP));
        // 이력 검색 설정 칸으로도 같은 규칙
        crate::history::set(&c, "daily_cap", "40").unwrap();
        assert_eq!(daily_cap(&c), Some(40));
        assert!(crate::history::set(&c, "daily_cap", "0").is_err());
        assert_eq!(crate::history::status(&c).daily_cap, Some(40));
        crate::history::set(&c, "daily_cap", "").unwrap();
        let st = crate::history::status(&c);
        assert_eq!((st.daily_cap, st.cap_default, st.cap_max), (Some(DAILY_CAP), DAILY_CAP, CAP_MAX));
    }

    #[test]
    fn cap_lowering_stops_at_once_and_raising_or_unlimited_frees() {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, &today_key(), "37").unwrap();
        assert_eq!(over_cap(&c), None, "기본 100 — 37회는 아직");
        // 오늘 쓴 횟수 이하로 낮추면 다음 호출부터 바로 멈춘다 — 오류는 지금 한도 값을 보인다
        store_cap(&c, CAP_KEY, "37").unwrap();
        assert_eq!(over_cap(&c).as_deref(), Some("오늘 호출 한도(37회)에 도달했습니다 — 설정에서 바꿀 수 있습니다"));
        store_cap(&c, CAP_KEY, "10").unwrap();
        assert!(over_cap(&c).unwrap().contains("(10회)"));
        // complete 는 CLI 를 찾기 전에 멈춘다(프로세스를 띄우지 않고 횟수도 늘지 않는다)
        let e = complete(&c, "지침", "글", Duration::from_secs(1)).err().unwrap();
        assert!(e.contains("(10회)"), "{e}");
        assert_eq!(calls_today(&c), 37);
        // 올리면 바로 풀린다
        store_cap(&c, CAP_KEY, "38").unwrap();
        assert_eq!(over_cap(&c), None);
        // 제한 없음 — 아무리 많이 썼어도 상한으로 멈추지 않는다(횟수는 계속 센다)
        db::set_meta(&c, &today_key(), "100000").unwrap();
        store_cap(&c, CAP_KEY, CAP_UNLIMITED).unwrap();
        assert_eq!(over_cap(&c), None);
        assert_eq!(calls_today(&c), 100_000);
        // 기본값으로 되돌리면 다시 100 에서 멈춘다
        store_cap(&c, CAP_KEY, "").unwrap();
        assert!(over_cap(&c).unwrap().contains("(100회)"));
        assert!(cap_reached(5, Some(5)) && !cap_reached(4, Some(5)) && !cap_reached(i64::MAX, None));
    }

    #[test]
    fn light_model_is_haiku_alias_and_codex_light_from_installed_list() {
        assert_eq!(light_model(Provider::Claude), "haiku");
        // 설치된 Codex 가 받아 둔 목록 꼴(이름은 지어낸 것) — 목록에 보이는 것 중 '빠른·싼' 소개 + 우선순위가 가장 앞선 것
        let list = r#"{"models":[
            {"slug":"model-pro","description":"Frontier intelligence for demanding work.","visibility":"list","priority":1},
            {"slug":"model-light-old","description":"Older fast and efficient model.","visibility":"list","priority":9},
            {"slug":"model-light","description":"Fast and affordable model for easier tasks.","visibility":"list","priority":4},
            {"slug":"model-hidden","description":"Fast and affordable agentic model.","visibility":"hide","priority":2},
            {"slug":"--evil","description":"fast","visibility":"list","priority":0}
        ]}"#;
        assert_eq!(pick_codex_light(list).as_deref(), Some("model-light"));
        assert_eq!(pick_codex_light(r#"{"models":[{"slug":"big","description":"Frontier"}]}"#), None, "가벼운 모델이 없으면 기본값으로");
        assert_eq!(pick_codex_light("깨진 글"), None);
        // 인자에는 모델 이름·고정 옵션만 — 가벼운 모델도 같은 격리 인자
        let a = claude_args(LIGHT_CLAUDE_MODEL, "고정 지침", true);
        assert!(a.windows(2).any(|w| w[0] == "--model" && w[1] == "haiku"));
        assert!(a.contains(&"--safe-mode".to_string()) && a.contains(&"--no-session-persistence".to_string()));
        assert!(!a.iter().any(|x| x.contains("dangerously") || x.contains("bypass")));
        let c = codex_args("model-light", Path::new("/tmp/s"), Path::new("/tmp/o"));
        assert!(c.windows(2).any(|w| w[0] == "-m" && w[1] == "model-light"));
        assert!(c.contains(&"--ephemeral".to_string()) && c.windows(2).any(|w| w[0] == "-s" && w[1] == "read-only"));
    }

    #[test]
    fn args_hold_no_conversation_and_no_bypass() {
        let a = claude_args("claude-haiku-4-5-20251001", "고정 지침", true);
        assert!(a.contains(&"--safe-mode".to_string()) && a.contains(&"--no-session-persistence".to_string()));
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "", "도구 전부 끔");
        assert!(!a.iter().any(|x| x.contains("dangerously") || x.contains("bypass") || x == "--permission-mode"));
        let b = codex_args("gpt-6-luna", Path::new("/s"), Path::new("/s/o.txt"));
        for must in ["--ephemeral", "--ignore-user-config", "--ignore-rules", "read-only"] {
            assert!(b.iter().any(|x| x == must), "{must}");
        }
        assert_eq!(b.last().map(String::as_str), Some("-"), "프롬프트는 표준입력");
        assert!(!b.iter().any(|x| x.contains("dangerously") || x.contains("bypass") || x.contains("danger-full")));
    }

    #[test]
    fn classify_never_echoes_cli_text() {
        let m = classify("error: secret-question-text not logged in", Some(1));
        assert!(m.contains("로그인") && !m.contains("secret"));
        assert!(classify("http 429 too many requests", Some(1)).contains("한도"));
        assert!(classify("model foo not found", Some(1)).contains("모델"));
        let g = classify("boom with secret-question-text", Some(3));
        assert!(g.contains("종료 코드 3") && !g.contains("secret"));
        // 네트워크·서버 오류는 일시 오류, 옛 CLI 의 모르는 옵션은 환경 오류
        let n = classify("error: fetch failed econnreset secret", Some(1));
        assert!(n.contains("네트워크") && !n.contains("secret"));
        assert_eq!(err_kind(&n), ErrKind::Transient);
        assert_eq!(err_kind(&classify("error: unknown option '--system-prompt-file'", Some(1))), ErrKind::Env);
        assert_eq!(err_kind(&exec_msg(ExecErr::Timeout)), ErrKind::Transient);
        assert_eq!(err_kind(&g), ErrKind::Transient);
        for env in [classify("not logged in", Some(1)), classify("429", Some(1)), classify("model x not found", Some(1)), E_UNUSABLE.to_string(), exec_msg(ExecErr::Spawn)] {
            assert_eq!(err_kind(&env), ErrKind::Env, "{env}");
        }
        assert_eq!(err_kind("Windows 에서는 npm 래퍼(claude.cmd)로 여러 줄 말을 넘길 수 없습니다"), ErrKind::Env);
    }

    #[test]
    fn scratch_cwd_is_recognised() {
        let d = paths::llm_scratch_dir();
        let s = d.to_string_lossy().to_string();
        assert!(paths::is_internal_cwd(&s));
        assert!(paths::is_internal_cwd(&format!("{s}/sub")));
        assert!(!paths::is_internal_cwd(&format!("{s}-other")));
        assert!(!paths::is_internal_cwd("/w/proj"));
    }

    /// 실제 구독 CLI 한 번씩 왕복(아주 짧은 무해한 프롬프트 — 사용량 최소): `cargo test live_llm -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_llm_roundtrip() {
        let d = detect();
        eprintln!("claude={:?}\ncodex={:?}", d.claude, d.codex);
        let dir = std::env::temp_dir().join(format!("aiinbox-live-{}", std::process::id())).join("llm-scratch");
        std::fs::create_dir_all(&dir).unwrap();
        if d.claude.usable() {
            let t = Instant::now();
            let r = run_claude_in(&dir, crate::deliver::claude_cmd().unwrap(), DEFAULT_CLAUDE_MODEL, "짧게 답한다.", "OK 라고만 답해", d.claude.safe_mode, Duration::from_secs(90));
            eprintln!("claude {:?} {} ms", r, t.elapsed().as_millis());
            assert!(r.is_ok());
        }
        if d.codex.usable() {
            let t = Instant::now();
            let r = run_codex_in(&dir, crate::codex::codex_cmd_for(true).unwrap(), DEFAULT_CODEX_MODEL, "짧게 답한다.", "OK 라고만 답해", Duration::from_secs(90));
            eprintln!("codex {:?} {} ms", r, t.elapsed().as_millis());
            assert!(r.is_ok());
        }
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[cfg(unix)]
    mod fake {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn script(name: &str, body: &str) -> (PathBuf, PathBuf) {
            let dir = std::env::temp_dir().join(format!("aiinbox-llm-{}-{}", std::process::id(), name));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("fake-cli");
            std::fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            (exe, dir)
        }

        /// 작업 폴더는 시험 폴더 안의 `llm-scratch` — 실제 데이터 폴더를 건드리지 않는다
        fn with_data<T>(f: impl FnOnce(&Path) -> T) -> T {
            let d = std::env::temp_dir().join(format!("aiinbox-llm-scratch-{}", std::process::id())).join("llm-scratch");
            std::fs::create_dir_all(&d).unwrap();
            f(&d)
        }
        fn claude(sc: &Path, exe: &Path, model: &str, s: &str, p: &str, to: Duration) -> R<String> {
            run_claude_in(sc, Command::new(exe), model, s, p, true, to)
        }

        #[test]
        fn claude_prompt_goes_through_stdin_only_with_marker_env() {
            with_data(|sc| {
                let (exe, dir) = script("claude", &format!("cat > \"{d}/stdin.txt\"\nprintf '%s\\n' \"$@\" > \"{d}/args.txt\"\necho \"$AI_INBOX_INTERNAL:$(pwd)\" > \"{d}/env.txt\"\necho 답입니다", d = "$(dirname \"$0\")"));
                let secret = "SECRET-대화-내용-12345";
                let out = claude(sc, &exe, "claude-haiku-4-5-20251001", "지침", &format!("발췌 {secret}"), Duration::from_secs(10)).unwrap();
                assert_eq!(out, "답입니다");
                let stdin = std::fs::read_to_string(dir.join("stdin.txt")).unwrap();
                assert!(stdin.contains(secret), "본문은 표준입력으로");
                let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
                assert!(!args.contains(secret), "인자(ps 에 보인다)에는 대화 내용이 없다");
                assert!(args.contains("--safe-mode") && args.contains("--no-session-persistence"));
                let env = std::fs::read_to_string(dir.join("env.txt")).unwrap();
                assert!(env.starts_with("1:") && env.contains("llm-scratch"), "{env}");
                let _ = std::fs::remove_dir_all(&dir);
            });
        }

        #[test]
        fn codex_reads_last_message_file_and_cleans_up() {
            with_data(|sc| {
                let (exe, dir) = script(
                    "codex",
                    "cat > \"$(dirname \"$0\")/stdin.txt\"\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-o\" ]; then shift; printf '%s' '마지막 글' > \"$1\"; fi; shift; done\necho '지저분한 로그 SECRET' >&2",
                );
                let out = run_codex_in(sc, Command::new(&exe), "gpt-6-luna", "지침", "발췌", Duration::from_secs(10)).unwrap();
                assert_eq!(out, "마지막 글");
                let stdin = std::fs::read_to_string(dir.join("stdin.txt")).unwrap();
                assert!(stdin.contains("지침") && stdin.contains("발췌"));
                let left: Vec<_> = std::fs::read_dir(sc).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("out-")).collect();
                assert!(left.is_empty(), "임시 출력 파일은 지운다");
                let _ = std::fs::remove_dir_all(&dir);
            });
        }

        #[test]
        fn timeout_kills_the_process_and_errors_are_fixed_phrases() {
            with_data(|sc| {
                let (exe, dir) = script("slow", "sleep 30");
                let t = Instant::now();
                let e = claude(sc, &exe, "haiku", "s", "p", Duration::from_millis(600)).unwrap_err();
                assert!(e.contains("제한 시간") && t.elapsed() < Duration::from_secs(5), "{e}");
                let (exe2, dir2) = script("fail", "cat >/dev/null; echo 'Not logged in · Please run /login SECRET-발췌'; exit 1");
                let e2 = claude(sc, &exe2, "haiku", "s", "p", Duration::from_secs(5)).unwrap_err();
                assert!(e2.contains("로그인") && !e2.contains("SECRET"), "{e2}");
                let (exe3, dir3) = script("empty", "cat >/dev/null; exit 0");
                assert!(claude(sc, &exe3, "haiku", "s", "p", Duration::from_secs(5)).unwrap_err().contains("빈 답"));
                let missing = claude(sc, Path::new("/nonexistent/cli"), "haiku", "s", "p", Duration::from_secs(2)).unwrap_err();
                assert!(missing.contains("실행하지 못"));
                for d in [dir, dir2, dir3] {
                    let _ = std::fs::remove_dir_all(d);
                }
            });
        }

        #[test]
        fn huge_output_is_capped_and_child_does_not_block() {
            with_data(|sc| {
                let (exe, dir) = script("big", "cat >/dev/null; head -c 3000000 /dev/zero | tr '\\0' 'a'");
                let out = claude(sc, &exe, "haiku", "s", "p", Duration::from_secs(20)).unwrap();
                assert!(out.len() <= MAX_OUT + 8);
                let _ = std::fs::remove_dir_all(&dir);
            });
        }

        /// 요약을 끄면 실행 중인 CLI 를 기다리지 않고 묶음째 끝낸다 · 횟수는 프로세스가 뜬 뒤에만 센다
        #[test]
        fn cancel_kills_running_cli_and_start_is_counted_only_after_spawn() {
            with_data(|sc| {
                let (exe, dir) = script("cancel", "cat >/dev/null; sleep 30 & wait");
                let t = Instant::now();
                let off = std::cell::Cell::new(false);
                let cancel = || {
                    // 300ms 뒤에 사용자가 끈다
                    if t.elapsed() > Duration::from_millis(300) {
                        off.set(true);
                    }
                    off.get()
                };
                let mut started = 0;
                let mut on_start = || started += 1;
                let mut w = Watch { cancel: &cancel, started: &mut on_start };
                let e = run_claude_with(sc, Command::new(&exe), "haiku", "s", "p", true, Duration::from_secs(60), Some(&mut w), false).unwrap_err();
                assert_eq!(e, E_CANCELLED);
                assert_eq!(err_kind(&e), ErrKind::Cancelled);
                assert!(t.elapsed() < Duration::from_secs(5), "남은 60초를 기다리지 않는다 — {:?}", t.elapsed());
                assert_eq!(started, 1);
                // 실행조차 못 하면 세지 않는다(환경 오류)
                let mut started2 = 0;
                let mut on_start2 = || started2 += 1;
                let never = || false;
                let mut w2 = Watch { cancel: &never, started: &mut on_start2 };
                let e2 = run_claude_with(sc, Command::new("/nonexistent/cli"), "haiku", "s", "p", true, Duration::from_secs(2), Some(&mut w2), false).unwrap_err();
                assert_eq!(started2, 0);
                assert_eq!(err_kind(&e2), ErrKind::Env);
                let _ = std::fs::remove_dir_all(&dir);
            });
        }

        /// Windows npm 래퍼는 여러 줄 인자를 못 넘긴다 — 지침을 임시 파일(`--system-prompt-file`)로 넘기고 끝나면 지운다
        #[test]
        fn system_prompt_can_go_through_a_file() {
            with_data(|sc| {
                let (exe, dir) = script(
                    "sysfile",
                    &format!(
                        "cat >/dev/null\nprintf '%s\\n' \"$@\" > \"{d}/args.txt\"\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"--system-prompt-file\" ]; then shift; cp \"$1\" \"{d}/sys.txt\"; fi; shift; done\necho 답",
                        d = "$(dirname \"$0\")"
                    ),
                );
                let system = "첫 줄 지침\n둘째 줄 지침";
                let out = run_claude_with(sc, Command::new(&exe), "haiku", system, "p", true, Duration::from_secs(10), None, true).unwrap();
                assert_eq!(out, "답");
                let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
                assert!(args.contains("--system-prompt-file") && !args.contains("--system-prompt\n") && !args.contains("둘째 줄"), "{args}");
                assert_eq!(std::fs::read_to_string(dir.join("sys.txt")).unwrap(), system, "지침은 파일로 그대로");
                let left: Vec<_> = std::fs::read_dir(sc).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("sys-")).collect();
                assert!(left.is_empty(), "지침 파일은 끝나면 지운다");
                let _ = std::fs::remove_dir_all(&dir);
            });
        }

        #[test]
        fn model_name_cannot_smuggle_options() {
            with_data(|sc| {
                let (exe, dir) = script("noop", "cat >/dev/null; echo ok");
                assert!(claude(sc, &exe, "--dangerously-skip-permissions", "s", "p", Duration::from_secs(5)).is_err());
                assert!(run_codex_in(sc, Command::new(&exe), "x y", "s", "p", Duration::from_secs(5)).is_err());
                let _ = std::fs::remove_dir_all(&dir);
            });
        }
    }
}
