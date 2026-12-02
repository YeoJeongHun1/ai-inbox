//! 허용 확인의 "항상 허용"류 선택지(0.14.0) — Claude Code 가 PermissionRequest 훅 입력에 실어 주는 `permission_suggestions`
//! (터미널 확인 창의 "Yes, and don't ask again for …" 줄이 적용하는 갱신 목록)를 앱이 **받은 바이트 그대로** 훅 출력
//! `decision.updatedPermissions` 로 되돌리는 길. 근거(2.1.296 실행 파일 · 격리 실측)는 SECURITY.md "허용 확인 — 항상 허용".
//!
//! - **앱은 규칙을 만들지 않는다**: 응답 파일엔 사람이 본 제안 목록의 digest([`digest`])만 싣고, 훅은 자기가 표준입력으로 받은
//!   그 바이트를 출력한다(digest 가 다르면 내지 않는다 — `prompt_hook::decide`). 폰도 글이 아니라 digest 로만 고른다(`relay::perm_rpc`).
//! - 받는 꼴은 좁게([`parse`]): addRules · addDirectories · setMode 셋, 알려진 칸·값만. 모르는 칸·값 · replaceRules · removeRules ·
//!   removeDirectories · 숨은 글자 · 상한 초과면 통째로 받지 않는다(선택지 없음). 일부만 적용하지 않는다 — 터미널 줄도 목록 전체를 한 번에 적용한다.
//! - 숨김([`for_req`] 가 None): 설정 끔(`setting.prompt_always`, 기본 켬) · 질문 도구 · 인자를 읽을 수 없음 · 숨은 글자 — 앞의 하나는 사용자가 끈 것,
//!   나머지는 무결성(사람이 본 것 = 적용될 것을 보장할 수 없음)이라 범위로 풀지 않는다. 위험 등급 C(MCP 도구 포함)는 숨기지 않고 넓은 단계([`Need::Wide`]) + 경고로 낸다.
//! - 폰(기기마다 meta `perm.always.<pid>` — 0 끔 · 1 이 세션만 · 2 저장까지 · 3 모두(**저장값이 없을 때의 기본**) — [`phone_allows`]): 이 세션 동안만인 규칙·폴더는 범위 1,
//!   설정 파일에 저장(로컬·프로젝트·사용자)과 이 세션의 모드 바꾸기(acceptEdits·plan·default)는 범위 2, 넓은 규칙(도구 전체 · 와일드카드만 · 홈·루트 폴더) ·
//!   auto·bypassPermissions·dontAsk 모드 · 저장되는 모드 바꾸기 · cliArg · 위험 등급 C 는 범위 3([`Need::Wide`] — 계약 값은 예전 이름 `pc` 그대로).
//!   이 세션 동안만이 아닌 것은 폰에서 강한 확인(원문 전체 · 3초) — 넓은 단계는 항목마다 경고 한 줄.
//! - PC 화면: 저장·모드 바꾸기·넓은 규칙·위험 등급 C 면 한 번 더 누르는 확인([`Offer::confirm`]).
//! - "Yes, and switch to auto mode" 줄은 제안 목록이 아니라 터미널 화면만의 선택지라(2.1.296 — 고르면 허용 + 화면이 auto 모드를 켠다) 앱이 내지 않는다.

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::db;
use crate::prompt::{self, Grade, Req};

/// PC 설정 "권한 창의 '항상 허용' 선택지 보이기"(0 끔 · 1 켬, **저장값이 없으면 켬**)
pub const SETTING: &str = "prompt_always";
pub const DEFAULT_ON: i64 = 1;
/// 폰별 범위(meta `perm.always.<pid>`): 0 끔 · 1 이 세션만 · 2 저장까지 · 3 모두. 저장값이 없으면 [`PHONE_DEFAULT`](가장 넓은 값 —
/// 사용자가 설정 화면에서 고른 저장값은 그대로 따른다)
const PHONE_META: &str = "perm.always.";
pub const PHONE_ALL: i64 = 3;
pub const PHONE_DEFAULT: i64 = PHONE_ALL;
pub const PHONE_SCOPES: [i64; 4] = [0, 1, 2, PHONE_ALL];
/// 제안 목록 원문 상한(바이트) · 항목 수 · 항목 안의 규칙·폴더 수 · 칸 길이(글자)
pub const MAX_BYTES: usize = 16 * 1024;
pub const MAX_ENTRIES: usize = 8;
pub const MAX_ITEMS: usize = 16;
const MAX_FIELD: usize = 4096;
const MAX_TOOL: usize = 256;
/// PC 쪽 digest 머리 — `SHA-256("always1\n" ‖ 원문)`
const DIGEST_TAG: &str = "always1";
/// Claude Code 2.1.296 의 권한 모드 값(`PermissionMode`)
const MODES: [&str; 6] = ["default", "acceptEdits", "bypassPermissions", "plan", "dontAsk", "auto"];
/// 넓은 단계의 모드(넓게 푸는 모드 · 묻지 않고 거부하는 모드) — 폰은 범위 3 에서만
const WIDE_MODES: [&str; 3] = ["auto", "bypassPermissions", "dontAsk"];

/// 넓은 모드인가 — Claude 의 auto · bypassPermissions · dontAsk, Codex 의 전권 샌드박스(`danger-full-access`)
pub fn wide_mode(m: &str) -> bool {
    WIDE_MODES.contains(&m) || m == "danger-full-access"
}

/// 이 폰이 넓은 모드로 바꿀 수 있나 — "항상 허용" 범위가 "모두"(3)일 때만. [허용하고 모드 바꾸기]·세션 설정의 모드가 같은 범위를 따른다
/// (범위를 좁혀 둔 폰이 모드 바꾸기로 같은 효과를 내지 못하게 — 기본 범위는 "모두"라 기본 동작은 그대로)
pub fn phone_wide_ok(conn: &Connection, pid: &str) -> bool {
    phone_scope(conn, pid) >= 3
}

pub const WIDE_SCOPE_MSG: &str = "이 폰의 '항상 허용' 범위로는 이 모드(auto · dontAsk · 전부 허용)로 바꿀 수 없습니다 — PC 에서 바꾸거나 PC 설정에서 이 폰의 범위를 '모두'로 두세요";
const PATH_TOOLS: [&str; 7] = ["Read", "Edit", "Write", "MultiEdit", "NotebookEdit", "NotebookRead", "Glob"];
/// 접두 규칙이면 무엇이든 실행할 수 있는 명령(셸·인터프리터·다른 명령을 띄우는 것) — `broad_rule`
const RUNNERS: [&str; 26] = [
    "bash", "sh", "zsh", "fish", "dash", "ksh", "pwsh", "powershell", "cmd", "python", "node", "deno", "bun", "ruby", "perl", "php", "lua", "osascript",
    "env", "xargs", "sudo", "doas", "nohup", "exec", "eval", "npx",
];

// ── 설정 ─────────────────────────────────────────────────────────────────────

pub fn enabled(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING, DEFAULT_ON) != 0
}

/// PC 화면의 숫자 설정 허용 목록(`api::check_setting`)이 부른다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING).then_some(value == 0 || value == 1)
}

pub fn phone_scope(conn: &Connection, pid: &str) -> i64 {
    db::get_meta(conn, &format!("{PHONE_META}{pid}"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|v| PHONE_SCOPES.contains(v))
        .unwrap_or(PHONE_DEFAULT)
}

pub fn set_phone_scope(conn: &Connection, pid: &str, scope: i64) -> Result<(), String> {
    if !PHONE_SCOPES.contains(&scope) {
        return Err("범위는 0(끔) · 1(이 세션만) · 2(저장까지) · 3(모두)".into());
    }
    if pid.is_empty() || pid.len() > 128 || !pid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("기기 번호 형식 오류".into());
    }
    db::set_meta(conn, &format!("{PHONE_META}{pid}"), &scope.to_string()).map_err(|e| e.to_string())
}

// ── 꼴 ───────────────────────────────────────────────────────────────────────

/// 저장 위치(Claude Code `PermissionUpdateDestination`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dest {
    Session,
    Local,
    Project,
    User,
    CliArg,
}

impl Dest {
    fn of(s: &str) -> Option<Dest> {
        Some(match s {
            "session" => Dest::Session,
            "localSettings" => Dest::Local,
            "projectSettings" => Dest::Project,
            "userSettings" => Dest::User,
            "cliArg" => Dest::CliArg,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Dest::Session => "session",
            Dest::Local => "localSettings",
            Dest::Project => "projectSettings",
            Dest::User => "userSettings",
            Dest::CliArg => "cliArg",
        }
    }

    /// 설정 파일에 남는가
    pub fn persist(self) -> bool {
        matches!(self, Dest::Local | Dest::Project | Dest::User)
    }

    pub fn label(self) -> &'static str {
        match self {
            Dest::Session => "이 세션 동안만",
            Dest::Local => "이 프로젝트의 내 로컬 설정에 저장(.claude/settings.local.json)",
            Dest::Project => "프로젝트 설정에 저장(.claude/settings.json — 저장소로 다른 사람과 공유될 수 있음)",
            Dest::User => "내 사용자 설정에 저장(~/.claude/settings.json — 모든 프로젝트)",
            Dest::CliArg => "이번 실행 동안(명령줄 인자처럼)",
        }
    }
}

/// 제안 한 항목의 내용
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// addRules — (도구 이름, 규칙 내용) · allow · deny · ask
    Rules { behavior: String, rules: Vec<(String, Option<String>)> },
    /// addDirectories
    Dirs(Vec<String>),
    /// setMode
    Mode(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub item: Item,
    pub dest: Dest,
}

fn text_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.chars().count() <= max && !s.chars().any(prompt::hidden_char)
}

fn keys_only(o: &serde_json::Map<String, Value>, allowed: &[&str]) -> bool {
    o.keys().all(|k| allowed.contains(&k.as_str()))
}

fn entry_of(v: &Value) -> Option<Entry> {
    let o = v.as_object()?;
    let dest = Dest::of(o.get("destination")?.as_str()?)?;
    let item = match o.get("type")?.as_str()? {
        "addRules" => {
            if !keys_only(o, &["type", "rules", "behavior", "destination"]) {
                return None;
            }
            let behavior = o.get("behavior")?.as_str().filter(|b| matches!(*b, "allow" | "deny" | "ask"))?.to_string();
            let rs = o.get("rules")?.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_ITEMS)?;
            let mut rules = Vec::with_capacity(rs.len());
            for r in rs {
                let r = r.as_object().filter(|r| keys_only(r, &["toolName", "ruleContent"]))?;
                let tool = r.get("toolName")?.as_str().filter(|t| text_ok(t, MAX_TOOL))?.to_string();
                let content = match r.get("ruleContent") {
                    None => None,
                    Some(Value::String(c)) if text_ok(c, MAX_FIELD) => Some(c.clone()),
                    Some(_) => return None,
                };
                rules.push((tool, content));
            }
            Item::Rules { behavior, rules }
        }
        "addDirectories" => {
            if !keys_only(o, &["type", "directories", "destination"]) {
                return None;
            }
            let ds = o.get("directories")?.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_ITEMS)?;
            let dirs: Option<Vec<String>> = ds.iter().map(|d| d.as_str().filter(|d| text_ok(d, MAX_FIELD)).map(str::to_string)).collect();
            Item::Dirs(dirs?)
        }
        "setMode" => {
            if !keys_only(o, &["type", "mode", "destination"]) {
                return None;
            }
            Item::Mode(o.get("mode")?.as_str().filter(|m| MODES.contains(m))?.to_string())
        }
        // replaceRules · removeRules · removeDirectories · 모르는 꼴 — 무엇을 풀지 앱이 끝까지 보장할 수 없어 받지 않는다
        _ => return None,
    };
    Some(Entry { item, dest })
}

/// 제안 목록 원문(훅 입력 `permission_suggestions` 의 바이트) → 항목들. 꼴이 하나라도 어긋나면 None(선택지 없음)
pub fn parse(raw: &str) -> Option<Vec<Entry>> {
    if raw.len() > MAX_BYTES {
        return None;
    }
    let v = prompt::unique_json(raw.as_bytes())?;
    let a = v.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_ENTRIES)?;
    a.iter().map(entry_of).collect()
}

/// PC 쪽 digest — 응답 파일 `always` 칸 · 훅의 대조 · 감사 기록이 같이 쓴다
pub fn digest(raw: &str) -> String {
    let mut h = Sha256::new();
    h.update(DIGEST_TAG.as_bytes());
    h.update(b"\n");
    h.update(raw.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn rule_text(tool: &str, content: Option<&str>) -> String {
    match content {
        Some(c) => format!("{tool}({c})"),
        None => tool.to_string(),
    }
}

// ── 넓은 규칙 ────────────────────────────────────────────────────────────────

fn segments(p: &str) -> Vec<&str> {
    p.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").collect()
}

/// 절대 경로가 루트 바로 아래(한 칸 이하)이거나 홈 · 홈의 위 폴더인가
fn broad_abs(path: &str, home: &str) -> bool {
    let p = segments(path);
    let h = segments(home);
    p.len() <= 1 || (!h.is_empty() && p.len() <= h.len() && h.starts_with(&p))
}

/// 끝의 와일드카드 조각(`/**` · `/*` · `**` · `*`)을 떼어 낸다
fn strip_wild(s: &str) -> &str {
    let mut t = s.trim();
    loop {
        let n = t.trim_end_matches("/**").trim_end_matches("/*").trim_end_matches("**").trim_end_matches('*');
        if n.len() == t.len() {
            return t;
        }
        t = n;
    }
}

/// 넓은 규칙인가 — Some(까닭)
fn broad_rule(tool: &str, content: Option<&str>, home: &str) -> Option<String> {
    if tool.contains('*') {
        return Some(format!("도구 이름에 와일드카드가 있음({tool})"));
    }
    let Some(c) = content else {
        if let Some(rest) = tool.strip_prefix("mcp__") {
            // mcp__서버__도구 = 도구 하나 · mcp__서버 = 그 서버의 모든 도구
            return (rest.split("__").filter(|s| !s.is_empty()).count() < 2).then(|| format!("MCP 서버의 모든 도구({tool})"));
        }
        return Some(format!("{tool} 도구 전체(내용과 상관없이)"));
    };
    let core: String = c.chars().filter(|ch| !matches!(ch, '*' | ':' | '/' | '\\' | '.' | '~' | ' ')).collect();
    if core.is_empty() {
        return Some(format!("와일드카드만인 규칙({})", rule_text(tool, Some(c))));
    }
    if matches!(tool, "Bash" | "PowerShell") && c.trim_start().starts_with('*') {
        return Some(format!("어떤 명령이든 맞을 수 있는 규칙({})", rule_text(tool, Some(c))));
    }
    // 셸·인터프리터·다른 명령을 실행하는 명령의 접두 규칙(`Bash(python3:*)` · `Bash(env:*)` …) — 뒤에 붙는 글로 무엇이든 실행할 수 있다
    if matches!(tool, "Bash" | "PowerShell") {
        let first = c.trim_start().split([' ', ':']).next().unwrap_or("");
        let name = first.rsplit(['/', '\\']).next().unwrap_or(first).to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        let runner = RUNNERS.contains(&name) || (name.starts_with("python") && name[6..].chars().all(|ch| ch.is_ascii_digit() || ch == '.'));
        if runner && (c.contains('*') || c.trim() == first) {
            return Some(format!("셸·인터프리터로 무엇이든 실행할 수 있는 규칙({})", rule_text(tool, Some(c))));
        }
    }
    if let Some(d) = c.strip_prefix("domain:") {
        if d.trim().is_empty() || d.trim_start().starts_with('*') {
            return Some(format!("여러 도메인에 맞는 규칙({})", rule_text(tool, Some(c))));
        }
    }
    if PATH_TOOLS.contains(&tool) {
        let base = strip_wild(c);
        let wide = if let Some(abs) = base.strip_prefix("//") {
            broad_abs(&format!("/{abs}"), home)
        } else if let Some(rest) = base.strip_prefix('~') {
            broad_abs(&format!("{home}{rest}"), home)
        } else {
            // 설정 파일(프로젝트) 기준 · 작업 폴더 기준 상대 경로 — 와일드카드만이면 프로젝트 전체
            segments(base).is_empty()
        };
        if wide {
            return Some(format!("넓은 폴더 전체에 맞는 규칙({})", rule_text(tool, Some(c))));
        }
    }
    None
}

fn broad_dir(d: &str, home: &str) -> bool {
    let d = strip_wild(d);
    match d.strip_prefix('~') {
        Some(rest) => broad_abs(&format!("{home}{rest}"), home),
        None => broad_abs(d, home),
    }
}

// ── 화면에 보일 것 · 범위 ────────────────────────────────────────────────────

/// 폰 범위로 따진 필요 단계 — 이 세션만 < 저장까지 < 넓은 단계(모두)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    Session,
    Persist,
    /// 넓은 규칙 · 넓은 폴더 · auto·bypassPermissions·dontAsk 모드 · 저장되는 모드 바꾸기 · cliArg · 위험 등급 C
    Wide,
}

impl Need {
    /// 폰 계약 값(RELAY §4-11-1) — 넓은 단계는 예전 이름 `pc` 그대로(옛 폰이 모르는 값으로 통째로 버리지 않게)
    pub fn key(self) -> &'static str {
        match self {
            Need::Session => "session",
            Need::Persist => "persist",
            Need::Wide => "pc",
        }
    }
    /// 이 단계를 받는 데 필요한 폰 범위
    pub fn scope(self) -> i64 {
        match self {
            Need::Session => 1,
            Need::Persist => 2,
            Need::Wide => PHONE_ALL,
        }
    }
}

/// 범위 이름(설정 화면 · 폰 안내와 같은 말)
pub fn scope_label(scope: i64) -> &'static str {
    match scope {
        0 => "끔",
        1 => "이 세션 동안만",
        2 => "설정에 저장·모드 바꾸기까지",
        _ => "모두",
    }
}

/// 규칙 동작마다 그 규칙이 이 뒤로 하는 일(경고 줄의 뒷부분 — 사실만)
fn rule_effect(behavior: &str) -> &'static str {
    match behavior {
        "allow" => "이 규칙에 맞는 호출은 이 뒤로 묻지 않고 실행됩니다",
        "deny" => "이 규칙에 맞는 호출은 이 뒤로 묻지 않고 거부됩니다",
        _ => "이 규칙에 맞는 호출은 이 뒤로 늘 묻습니다",
    }
}

/// 넓게 푸는 모드의 경고(사실만)
fn mode_warn(m: &str) -> Option<String> {
    let after = match m {
        "bypassPermissions" => "이 뒤로는 확인 창 없이 모든 도구를 실행합니다",
        "auto" => "이 뒤로는 검토 모델이 통과시킨 호출을 묻지 않고 실행합니다",
        "dontAsk" => "이 뒤로는 미리 허용한 것 말고는 묻지 않고 거부합니다",
        _ => return None,
    };
    Some(format!("권한 모드를 {m}({})로 바꿉니다 — {after}", mode_label(m)))
}

pub fn mode_label(m: &str) -> &'static str {
    match m {
        "default" => "기본 — 위험할 수 있는 작업마다 물음",
        "acceptEdits" => "편집 자동 허용 — 파일 편집과 흔한 파일 명령을 묻지 않음",
        "plan" => "계획 — 바꾸지 않고 조사·제안만",
        "auto" => "자동 — 검토 모델이 대신 판단",
        "bypassPermissions" => "확인 건너뛰기 — 모든 확인을 묻지 않음",
        "dontAsk" => "묻지 않음 — 확인이 필요한 것은 거부",
        _ => "모르는 모드",
    }
}

/// 제안 한 항목 — 화면 한 줄(PC 는 `text` 를, 폰은 칸으로 자기 언어로 그린다)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Line {
    /// addRules · addDirectories · setMode
    #[serde(rename = "type")]
    pub ty: &'static str,
    pub dest: &'static str,
    pub dest_label: &'static str,
    pub persist: bool,
    /// addRules 의 allow · deny · ask
    pub behavior: Option<String>,
    /// 규칙 글(`도구(내용)` — 원문 그대로) · 폴더 경로 · 모드 이름
    pub items: Vec<String>,
    pub broad: bool,
    /// PC 화면 문구
    pub text: String,
}

/// 이 요청에 낼 수 있는 "항상 허용" 선택지 — 제안 목록 전체 한 묶음(터미널 줄과 같다)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Offer {
    pub digest: String,
    /// 제안 목록 원문(JSON 글 — 훅이 받은 바이트 그대로)
    pub raw: String,
    pub lines: Vec<Line>,
    #[serde(serialize_with = "need_key")]
    pub need: Need,
    /// 설정 파일에 남는 항목이 있다
    pub persist: bool,
    /// 모드를 바꾼다(마지막 setMode)
    pub mode: Option<String>,
    /// 경고(넓은 규칙 · 넓게 푸는 모드 · 저장되는 모드 · cliArg · 위험 등급 C · 공유될 수 있는 설정) — 넓은 단계의 항목마다 한 줄
    pub warn: Vec<String>,
    /// PC 화면: 한 번 더 누르는 확인이 필요(저장 · 모드 바꾸기 · 넓은 단계)
    pub confirm: bool,
    /// 넓은 단계인 까닭(`need == Wide` — 폰은 범위 3(모두)에서만 고른다). 칸 이름은 예전 그대로
    pub pc_why: Vec<String>,
}

fn need_key<S: serde::Serializer>(n: &Need, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(n.key())
}

/// 원문 → 선택지(꼴이 어긋나면 None). `home` = 이 PC 사용자의 홈(넓은 폴더 판정)
pub fn offer_of(raw: &str, home: &str) -> Option<Offer> {
    let entries = parse(raw)?;
    let mut lines = Vec::new();
    let mut need = Need::Session;
    let mut warn: Vec<String> = Vec::new();
    let mut pc_why: Vec<String> = Vec::new();
    let mut mode = None;
    for e in &entries {
        let mut add_need = |n: Need| need = need.max(n);
        if e.dest == Dest::CliArg {
            add_need(Need::Wide);
            pc_why.push("명령줄 인자처럼 적용되는 항목".into());
            warn.push("명령줄 인자처럼 적용되는 항목 — 이번 Claude Code 실행이 끝날 때까지 적용됩니다".into());
        }
        if e.dest == Dest::Project {
            warn.push("프로젝트 설정(.claude/settings.json)에 저장 — 저장소에 올리면 다른 사람에게도 적용될 수 있습니다".into());
        }
        if e.dest == Dest::User {
            warn.push("사용자 설정(~/.claude/settings.json)에 저장 — 모든 프로젝트에 적용됩니다".into());
        }
        let line = match &e.item {
            Item::Rules { behavior, rules } => {
                let mut broad = false;
                for (t, c) in rules {
                    if let Some(why) = broad_rule(t, c.as_deref(), home) {
                        broad = true;
                        warn.push(format!("넓은 규칙 — {why}: {}", rule_effect(behavior)));
                    }
                }
                if broad {
                    add_need(Need::Wide);
                    pc_why.push("넓은 규칙".into());
                } else if e.dest.persist() {
                    add_need(Need::Persist);
                }
                let what = match behavior.as_str() {
                    "allow" => "앞으로 이 규칙에 맞는 호출은 묻지 않고 허용",
                    "deny" => "앞으로 이 규칙에 맞는 호출은 거부",
                    _ => "앞으로 이 규칙에 맞는 호출은 늘 물음",
                };
                Line {
                    ty: "addRules",
                    dest: e.dest.key(),
                    dest_label: e.dest.label(),
                    persist: e.dest.persist(),
                    behavior: Some(behavior.clone()),
                    items: rules.iter().map(|(t, c)| rule_text(t, c.as_deref())).collect(),
                    broad,
                    text: format!("{what} — {}", e.dest.label()),
                }
            }
            Item::Dirs(ds) => {
                let broad = ds.iter().any(|d| broad_dir(d, home));
                if broad {
                    add_need(Need::Wide);
                    pc_why.push("넓은 폴더".into());
                    warn.push("넓은 폴더 — 홈·루트 또는 그 바로 아래 폴더를 작업 폴더로 더합니다: 그 아래 파일에 이 뒤로 접근할 수 있게 됩니다".into());
                } else if e.dest.persist() {
                    add_need(Need::Persist);
                }
                Line {
                    ty: "addDirectories",
                    dest: e.dest.key(),
                    dest_label: e.dest.label(),
                    persist: e.dest.persist(),
                    behavior: None,
                    items: ds.clone(),
                    broad,
                    text: format!("이 폴더를 작업 폴더에 더함(그 안의 파일에 접근할 수 있게 됨) — {}", e.dest.label()),
                }
            }
            Item::Mode(m) => {
                mode = Some(m.clone());
                if WIDE_MODES.contains(&m.as_str()) {
                    add_need(Need::Wide);
                    pc_why.push(format!("{m} 모드로 바꾸기"));
                    warn.extend(mode_warn(m));
                }
                if e.dest != Dest::Session {
                    add_need(Need::Wide);
                    pc_why.push("기본 권한 모드를 설정 파일에 저장".into());
                    warn.push(format!("기본 권한 모드를 설정 파일에 저장 — 다음 세션부터도 {m} 모드로 시작합니다"));
                } else {
                    add_need(Need::Persist);
                }
                Line {
                    ty: "setMode",
                    dest: e.dest.key(),
                    dest_label: e.dest.label(),
                    persist: e.dest.persist(),
                    behavior: None,
                    items: vec![m.clone()],
                    broad: false,
                    text: format!("권한 모드를 {m}({})로 바꿈 — {}", mode_label(m), e.dest.label()),
                }
            }
        };
        lines.push(line);
    }
    warn.dedup();
    pc_why.dedup();
    let persist = lines.iter().any(|l| l.persist);
    let confirm = persist || mode.is_some() || lines.iter().any(|l| l.broad) || need == Need::Wide;
    Some(Offer { digest: digest(raw), raw: raw.to_string(), lines, need, persist, mode, warn, confirm, pc_why })
}

/// 위험 등급 C 요청의 선택지 — 숨기지 않고 넓은 단계 + 맨 앞 경고 한 줄 + 한 번 더 확인
fn mark_grade_c(o: &mut Offer, why: &[String]) {
    let allows = o.lines.iter().any(|l| l.ty == "addRules" && l.behavior.as_deref() == Some("allow"));
    let effect = if allows { "허용 규칙에 맞는 호출은 이 뒤로 묻지 않고 실행됩니다" } else { "위 제안이 그대로 적용됩니다" };
    let what = if why.is_empty() { String::new() } else { format!("({})", why.join(" · ")) };
    o.warn.insert(0, format!("위험 등급 C 요청{what} — {effect}"));
    o.need = Need::Wide;
    o.pc_why.push("위험 등급 C 요청".into());
    o.confirm = true;
}

fn hidden_any(v: &Value) -> bool {
    match v {
        Value::String(s) => s.chars().any(prompt::hidden_char),
        Value::Array(a) => a.iter().any(hidden_any),
        Value::Object(o) => o.iter().any(|(k, x)| k.chars().any(prompt::hidden_char) || hidden_any(x)),
        _ => false,
    }
}

pub fn home() -> String {
    dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 이 요청(훅의 요청 파일)에 "항상 허용" 선택지를 낼까 — 설정 켬 · 허용 확인 · 인자 읽힘 · 숨은 글자 없음 · 제안 꼴이 맞음(등급 C 는 넓은 단계로).
/// PC 카드(`prompt::list_with`) · 답(`prompt::answer_core`) · 폰(`relay::perm_rpc`)이 같은 함수로 가른다
pub fn for_req(conn: &Connection, r: &Req) -> Option<Offer> {
    if !enabled(conn) {
        return None;
    }
    offer_for(r, &home())
}

/// [`for_req`] 의 설정 밖 판정(시험이 홈을 바꿔 끼운다). 숨김은 무결성만 — 질문 도구(답이 곧 내용이라 규칙으로 미리 허용할 것이 없다) ·
/// 인자를 읽을 수 없음 · 숨은 글자(사람이 본 것과 실행될 것이 달라 보일 수 있다). 위험 등급 C 는 [`mark_grade_c`]
pub fn offer_for(r: &Req, home: &str) -> Option<Offer> {
    if r.kind != "allow" {
        return None;
    }
    let raw = r.suggestions.as_deref()?;
    let c = prompt::read_canonical(&r.canonical)?;
    let hidden = hidden_any(&c.input)
        || [c.cwd.as_str(), c.tool_name.as_str(), r.agent_type.as_deref().unwrap_or(""), r.agent_id.as_deref().unwrap_or("")]
            .iter()
            .any(|s| s.chars().any(prompt::hidden_char));
    if hidden {
        return None;
    }
    let mut o = offer_of(raw, home)?;
    let (g, why) = prompt::grade(&c.tool_name, &c.input);
    if g == Grade::C {
        mark_grade_c(&mut o, &why);
    }
    Some(o)
}

/// 이 폰이 이 선택지를 고를 수 있나 — Err(사람에게 보일 까닭)
pub fn phone_allows(conn: &Connection, pid: &str, offer: &Offer) -> Result<(), String> {
    let scope = phone_scope(conn, pid);
    if scope <= 0 {
        return Err("PC 설정에서 이 폰의 '항상 허용' 범위를 꺼 두었습니다 — 허용·거부는 됩니다".into());
    }
    if offer.need.scope() <= scope {
        return Ok(());
    }
    let now = scope_label(scope);
    Err(if offer.need == Need::Wide {
        format!("넓은 선택지({}) — 이 폰의 범위('{now}')로는 고를 수 없습니다. PC 에서 고르거나 PC 설정에서 이 폰의 범위를 '모두'로 두면 폰에서도 고를 수 있습니다", offer.pc_why.join(" · "))
    } else {
        format!("설정 파일에 저장하거나 모드를 바꾸는 선택지 — 이 폰의 범위('{now}')로는 고를 수 없습니다. PC 에서 고르거나 PC 설정에서 이 폰의 범위를 넓히면 폰에서도 고를 수 있습니다")
    })
}

/// 감사 기록(DB `prompt.always`) — 무엇을 적용했는지의 꼴만(규칙 글·경로 없음): digest 앞 16자 · 항목 수 · `종류@저장 위치`(모드는 이름까지)
pub fn audit(offer: &Offer) -> String {
    let kinds: Vec<String> = offer
        .lines
        .iter()
        .map(|l| if l.ty == "setMode" { format!("setMode:{}@{}", l.items.first().map(String::as_str).unwrap_or(""), l.dest) } else { format!("{}@{}", l.ty, l.dest) })
        .collect();
    json!({"d": &offer.digest[..16], "n": offer.lines.len(), "kinds": kinds}).to_string()
}

// ── Tauri 명령(PC 설정 화면 — 폰에는 바꾸는 길이 없다) ──────────────────────────

/// 설정 화면의 폰 한 대 — 기기 관리 권한이 지금 살아 있는 기기만 범위를 고를 수 있다
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PhoneScope {
    pub pid: String,
    pub name: String,
    /// 0 끔 · 1 이 세션만 · 2 저장까지 · 3 모두(저장값이 없을 때)
    pub scope: i64,
    /// 지금 허용 확인에 답할 수 있는 기기인가(`relay::perm_rpc::eligible` — 설정 · 기기 관리 권한)
    pub eligible: bool,
}

pub fn phone_scopes(conn: &Connection) -> Vec<PhoneScope> {
    crate::relay::grants::load_all(conn)
        .into_iter()
        .map(|g| PhoneScope { scope: phone_scope(conn, &g.pid), eligible: crate::relay::perm_rpc::eligible(conn, &g.pid), name: g.name.clone(), pid: g.pid })
        .collect()
}

#[tauri::command]
pub fn prompt_always_phones(state: tauri::State<crate::AppState>) -> Result<Vec<PhoneScope>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(phone_scopes(&conn))
}

#[tauri::command]
pub fn prompt_always_phone_set(state: tauri::State<crate::AppState>, pid: String, scope: i64) -> Result<(), String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    if crate::relay::grants::load(&conn, &pid).is_none() {
        return Err("그런 기기가 없습니다".into());
    }
    set_phone_scope(&conn, &pid, scope)
}

#[cfg(test)]
#[path = "prompt_always_tests.rs"]
mod tests;
