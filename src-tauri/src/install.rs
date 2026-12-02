//! ~/.claude/settings.json 에 이 앱의 훅을 넣고 뺀다.
//!
//! - 다른 훅·설정은 건드리지 않는다. 키 순서를 지킨다(preserve_order).
//! - 우리 훅 = 명령어가 정확히 `"<경로>/ai-inbox(.exe)" hook` · `… wake` · `… permit` 인 항목만. 비슷한 이름의 남의 훅은 우리 것이 아니다.
//! - `permit` 은 허용 확인·질문 창을 앱에서 답하게 하는 훅(`prompt_hook.rs`, 0.12.0) — `PermissionRequest` 에 건다. **사용자가 "훅 설치·다시 설치"를
//!   누르거나, "허용 확인 훅 자동으로 맞추기"(설정 `permit_auto`)가 켜져 있을 때만** 더한다(`install` · `install_permit` — 0.14.0). 설정은
//!   없음 = 저장값 없음(**기본 켬** — 0.14.0 부터) · 1 = 켬 · 0 = 끔(설정 화면 체크 칸이나 앱 안 띠의 [앞으로 맞추지 않기] — 끈 값은 덮어쓰지 않는다).
//!   켜진 사람에게만 앱이 켜질 때 빠졌거나 옛 꼴인 permit 한 줄을 지금 실행 파일로 다시 맞춘다(다른 훅·설정은 그대로 · 백업은 처음 한 번 ·
//!   읽은 뒤 바뀌었으면 쓰지 않음 — 아래 규칙 그대로). 저장값 없이(기본으로) 맞췄으면 앱 안 띠가 한 번 알린다(`PERMIT_NOTICE`).
//!   훅 자체를 설치하지 않은 사람(우리 훅 0개)에게는 묻지도 더하지도 않는다. 개명 이행의 경로 바꾸기(`repoint_*`, M2)는 이미 있는 명령의 경로만
//!   바꾼다(없으면 더하지 않는다). 제거 때 함께 뺀다.
//!   앱이 꺼져 있거나 답이 없으면 그 훅은 아무것도 출력하지 않아 기존 확인 창이 그대로 뜬다.
//! - `wake` 는 실행 중인 세션에 말을 넣는 대기 훅(`asyncRewake`, `wake.rs`) — SessionStart · Stop · ConfigChange 에 건다.
//!   PreToolUse 에도 건다 — 폰 말로 시작한 요청처럼 대기자가 없는 채 일하는 동안에도 다음 말을 받게(대기자가 있으면 바로 끝난다).
//! - 첨부 이미지 폴더 **읽기** 허용 규칙 하나(`permissions.allow` 의 `Read(//<데이터 폴더>/attachments/**)`)도 함께 넣고 뺀다 —
//!   세션이 붙여 넣은 이미지를 권한 창 없이 열게(폰에서 보낸 이미지는 PC 앞에 사람이 없을 때 온다). 읽기만, 그 폴더만.
//! - 설치·제거는 Claude Code·Codex 세션 스킬(`skill.rs` — settings.json 밖의 스킬 폴더·Codex 규칙 파일, 표식 있는 우리 것만)도 함께 다룬다.
//! - 처음 바꾸기 전 상태를 settings.json.ai-inbox-backup 에 **한 번만** 남긴다(이후 덮어쓰지 않는다).
//! - 임시 파일(600) → rename. 원래 파일 권한을 따르고, 파일이 없었으면 600 으로 만든다.
//! - 읽은 뒤 쓰기 직전에 파일이 바뀌었으면 쓰지 않는다(Claude Code 가 동시에 고치는 경우).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

use crate::paths;

pub const EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "Notification",
    "Stop",
    "SubagentStop",
    "SessionEnd",
];

/// 실행 중인 세션에 말을 넣는 대기 훅이 걸리는 이벤트(ConfigChange = 앱이 설정 파일 수정 시각을 갱신해 다시 잇는다)
pub const WAKE_EVENTS: &[&str] = &["SessionStart", "Stop", "ConfigChange", "PreToolUse"];
/// 허용 확인·질문 창을 앱에서 답하는 훅이 걸리는 이벤트(도구 이름 거르기 없음 — 모든 확인 창)
pub const PERMIT_EVENT: &str = "PermissionRequest";
/// 그 훅의 제한 시간(초) — 훅이 스스로 정한 대기(manual 최대 12시간)가 먼저 끝나게 조금 더 길게. 문서상 기본 600초·상한은 알려지지 않음
pub const PERMIT_TIMEOUT: u64 = crate::prompt::WAIT_MANUAL_MAX as u64 + 120;
/// 이것만 걸려 있으면 쉬는 세션에 넣을 수 있다 — PreToolUse 는 작업 중 전달용이라 없어도 예전처럼 동작한다(0.6.1 이하 설치)
const WAKE_CORE: &[&str] = &["SessionStart", "Stop", "ConfigChange"];

/// 실행 파일 이름 — 개명(Conoti AI) 뒤에도 바꾸지 않는다(tauri.conf.json `mainBinaryName`). 우리 훅·자동 시작 항목·채널 등록을 알아보는 기준
pub(crate) const BIN_NAMES: &[&str] = &["ai-inbox", "ai-inbox.exe"];

#[derive(Serialize)]
pub struct HookStatus {
    pub settings_path: String,
    pub installed_events: Vec<String>,
    pub missing_events: Vec<String>,
    /// 실행 중인 세션에 말을 넣는 대기 훅이 빠진 이벤트(옛 버전에서 설치했으면 여기가 찬다 — 다시 설치하면 된다)
    pub wake_missing: Vec<String>,
    /// 설치된 훅이 가리키는 실행 파일이 지금 이 앱과 다르면 그 명령어
    pub stale_command: Option<String>,
    /// 훅은 있는데 첨부 이미지 읽기 허용이 빠졌다(0.3.0 이전에 설치)
    pub read_missing: bool,
    /// 훅은 있는데 허용 확인·질문 훅(`permit`)이 지금 실행 파일로 걸려 있지 않다(0.12.0 이하에서 설치) — "다시 설치"로 더한다
    pub permit_missing: bool,
    /// 허용 확인 훅은 지금 실행 파일로 걸려 있는데 꼴이 옛것이다(제한 시간이 지금 판의 `PERMIT_TIMEOUT` 과 다름 · 같은 줄이 여럿) — 앱의 긴 대기가 중간에 끊길 수 있다
    pub permit_outdated: bool,
    pub command: String,
    /// Claude Code·Codex 세션 스킬(`skill.rs`) — 훅 설치·제거가 함께 다룬다. 실제 설정 폴더를 볼 때만 싣는다(옛 화면은 모르는 칸을 무시한다)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill: Option<crate::skill::SkillStatus>,
    /// 이미지 위임(MCP 도구 `conoti-ai` 등록 + Claude Code 스킬 `conoti-delegate-image` — `mcp.rs`). 실제 설정을 볼 때만
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<crate::mcp::ImageInstall>,
}

fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ai-inbox"))
}

/// 지금 실행 파일을 훅 명령에 쓰는 꼴(채널 등록 점검 `rename::channel_check` 도 쓴다)
pub(crate) fn exe_string() -> String {
    exe_string_of(&exe_path())
}

/// 훅 명령에 넣는 실행 파일 경로 글
fn exe_string_of(exe: &Path) -> String {
    exe_string_on(&exe.to_string_lossy(), cfg!(windows))
}

/// Windows 는 슬래시로 적는다 — Git Bash·cmd·PowerShell 모두 받는다. 확장 길이 꼴(`\\?\C:\…`)로 받았으면 머리를 뗀다(그 꼴은 셸마다
/// 다르게 읽혀 훅이 안 돌 수 있다 — 드라이브 문자 경로만, `\\?\UNC\…` 는 그대로). macOS/Linux 의 \ 는 경로 문자라 그대로 둔다.
fn exe_string_on(exe: &str, windows: bool) -> String {
    if !windows {
        return exe.to_string();
    }
    exe.strip_prefix(r"\\?\").filter(|rest| has_drive(rest)).unwrap_or(exe).replace('\\', "/")
}

/// `C:` 로 시작하나(드라이브 문자 경로)
fn has_drive(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// 실행 파일 경로를 비교하는 꼴 — Windows 는 앞뒤 공백·구분자(`\`·`/`)·대소문자·확장 길이 머리(`\\?\C:`)를 가리지 않는다.
/// macOS/Linux 는 글자 그대로(대소문자를 가리는 파일 시스템이 있다). 플랫폼 판정은 인자라 어느 OS 에서든 두 갈래를 시험한다
pub(crate) fn path_key_on(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let p = path.trim().replace('\\', "/");
    let p = match p.strip_prefix("//?/") {
        Some(rest) if has_drive(rest) => rest.to_string(),
        _ => p,
    };
    p.to_lowercase()
}

pub fn hook_command() -> String {
    hook_command_of(&exe_string())
}

pub fn wake_command() -> String {
    wake_command_of(&exe_string())
}

fn hook_command_of(exe: &str) -> String {
    format!("\"{exe}\" hook")
}

fn wake_command_of(exe: &str) -> String {
    format!("\"{exe}\" wake")
}

fn permit_command_of(exe: &str) -> String {
    format!("\"{exe}\" permit")
}

/// 첨부 이미지 폴더 읽기 허용 규칙. Claude Code 규칙에서 절대 경로는 `//` 로 시작한다(실측: 공백 있는 경로도 된다).
pub fn read_rule() -> Option<String> {
    rule_for_dir(&crate::attach::dir().to_string_lossy(), cfg!(windows))
}

/// Windows 는 경로를 POSIX 꼴로 바꿔 맞춘다(Claude Code 권한 문서: `C:\Users\alice` → `/c/Users/alice`, 규칙은 `//c/...`).
/// 드라이브 문자 경로만 — 네트워크 경로(`\\server\share`)는 넣지 않는다(권한 창이 뜬다).
fn rule_for_dir(dir: &str, windows: bool) -> Option<String> {
    let posix = if windows {
        let d = dir.replace('\\', "/");
        let b = d.as_bytes();
        if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/') {
            return None;
        }
        format!("/{}{}", d[..1].to_ascii_lowercase(), &d[2..])
    } else {
        dir.to_string()
    };
    (posix.starts_with('/') && !posix.contains([')', '*', '\n'])).then(|| format!("Read(/{posix}/**)"))
}

/// 우리가 넣은 읽기 규칙(데이터 폴더가 바뀌었어도 알아본다)
fn is_our_rule(rule: &str) -> bool {
    read_rule().as_deref() == Some(rule)
        || (rule.starts_with("Read(//") && rule.ends_with(&format!("/{}/attachments/**)", paths::IDENTIFIER)))
}

/// 우리 읽기 규칙을 뺀다. 우리가 비운 allow·permissions 만 지운다.
fn strip_rule(settings: &mut Value) -> bool {
    let Some(perms) = settings.get_mut("permissions").and_then(Value::as_object_mut) else { return false };
    let Some(allow) = perms.get_mut("allow").and_then(Value::as_array_mut) else { return false };
    let before = allow.len();
    allow.retain(|r| !r.as_str().map(is_our_rule).unwrap_or(false));
    if allow.len() == before {
        return false;
    }
    if allow.is_empty() {
        perms.remove("allow");
        if perms.is_empty() {
            if let Some(root) = settings.as_object_mut() {
                root.remove("permissions");
            }
        }
    }
    true
}

fn add_rule(settings: &mut Value) -> Result<(), String> {
    let Some(rule) = read_rule() else { return Ok(()) };
    add_rule_of(settings, &rule)
}

fn add_rule_of(settings: &mut Value, rule: &str) -> Result<(), String> {
    let root = settings.as_object_mut().ok_or("settings.json 최상위가 객체가 아닙니다")?;
    let perms = root.entry("permissions").or_insert_with(|| json!({}));
    let perms = perms.as_object_mut().ok_or("settings.json 의 permissions 가 객체가 아닙니다")?;
    let allow = perms.entry("allow").or_insert_with(|| json!([]));
    let allow = allow.as_array_mut().ok_or("settings.json 의 permissions.allow 가 배열이 아닙니다")?;
    if !allow.iter().any(|r| r.as_str() == Some(rule)) {
        allow.push(json!(rule));
    }
    Ok(())
}

fn has_rule(settings: &Value) -> bool {
    let Some(rule) = read_rule() else { return true };
    has_rule_of(settings, &rule)
}

fn has_rule_of(settings: &Value, rule: &str) -> bool {
    settings
        .get("permissions")
        .and_then(|p| p.get("allow"))
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|r| r.as_str() == Some(rule)))
}

/// 우리 `hook` 훅이 하나라도 걸려 있나(실행 파일 경로는 따지지 않는다 — `status().installed_events` 가 비어 있지 않은 것과 같다)
fn hooks_installed(settings: &Value) -> bool {
    EVENTS.iter().any(|ev| settings.get("hooks").and_then(|h| h.get(*ev)).is_some_and(|g| !our_commands(g, "hook").is_empty()))
}

/// 0.10.1 한 번만 하는 보정의 표식(meta). 옛 1회용 표식 `install.read_rule_once`(0.3.0)가 이미 있어 0.8.0 → 0.10.x 로 올라온
/// 사용자가 읽기 규칙을 못 받은 문제(`read_missing`)를 풀려고 따로 둔다. 한 번 시도한 뒤에는 사용자가 규칙을 지워도 다시 넣지 않는다.
pub const READ_RULE_FIX_KEY: &str = "install.read_rule_fix_0101";
const READ_RULE_OLD_KEY: &str = "install.read_rule_once";

/// 앱 시작 때 한 번: 훅이 설치돼 있고 읽기 규칙이 빠졌으면 규칙만 더한다(훅·다른 설정은 건드리지 않는다). 더했으면 true.
/// 훅 미설치 사용자는 아무것도 바꾸지 않는다(나중에 "훅 설치"가 규칙을 함께 넣는다).
pub fn read_rule_fix_once(conn: &rusqlite::Connection) -> Result<bool, String> {
    read_rule_fix_at(conn, &paths::settings_path(), read_rule().as_deref())
}

fn read_rule_fix_at(conn: &rusqlite::Connection, path: &Path, rule: Option<&str>) -> Result<bool, String> {
    use crate::db;
    if db::get_meta(conn, READ_RULE_FIX_KEY).is_some() {
        return Ok(false);
    }
    // 표식을 먼저 남긴다 — 표식을 못 남기는 상태(DB 준비 전)면 설정도 건드리지 않고 다음 실행에 다시 본다(두 번 넣는 일이 없게)
    let now = crate::time::now_iso();
    db::set_meta(conn, READ_RULE_FIX_KEY, &now).map_err(|e| e.to_string())?;
    match add_missing_rule_at(path, rule) {
        Ok(added) => {
            // 0.10.0 이하로 되돌아가도 옛 1회용 보정이 다시 돌지 않게
            if db::get_meta(conn, READ_RULE_OLD_KEY).is_none() {
                let _ = db::set_meta(conn, READ_RULE_OLD_KEY, &now);
            }
            Ok(added)
        }
        Err(err) => {
            // 읽기 실패·동시 수정 등으로 못 했으면 다음 실행에 한 번 더 본다
            let _ = conn.execute("DELETE FROM meta WHERE key = ?1", [READ_RULE_FIX_KEY]);
            Err(err)
        }
    }
}

/// 훅이 있고 규칙이 없을 때만 규칙을 더한다(데이터 폴더가 바뀐 옛 규칙은 지금 것으로 바꾼다)
fn add_missing_rule_at(path: &Path, rule: Option<&str>) -> Result<bool, String> {
    let Some(rule) = rule else { return Ok(false) };
    let loaded = read_settings(path)?;
    if !hooks_installed(&loaded.value) || has_rule_of(&loaded.value, rule) {
        return Ok(false);
    }
    let mut settings = loaded.value.clone();
    strip_rule(&mut settings);
    add_rule_of(&mut settings, rule)?;
    write_settings(path, &loaded, &settings)?;
    Ok(true)
}

/// 훅 명령어는 셸이 실행한다. 큰따옴표 안에서도 해석되는 문자가 있거나,
/// 곧 사라질 임시 위치(DMG 마운트·Gatekeeper 격리 복사본)면 설치하지 않는다.
fn check_exe_path() -> Result<(), String> {
    check_exe(&exe_string())
}

fn check_exe(exe: &str) -> Result<(), String> {
    if let Some(bad) = exe.chars().find(|c| c.is_control() || "\"$`%!“”„‟".contains(*c) || (!cfg!(windows) && *c == '\\')) {
        return Err(format!(
            "앱 경로에 셸이 해석하는 문자 '{bad}' 가 있어 훅을 설치하지 않습니다. 앱을 특수문자 없는 폴더로 옮긴 뒤 다시 시도하세요: {exe}"
        ));
    }
    if cfg!(target_os = "macos") && (exe.starts_with("/Volumes/") || exe.contains("/AppTranslocation/")) {
        return Err(
            "앱이 디스크 이미지나 임시 격리 위치에서 실행 중입니다. '응용 프로그램' 폴더로 옮겨 다시 연 뒤 훅을 설치하세요."
                .into(),
        );
    }
    Ok(())
}

/// 우리 훅 명령(`"<경로>" hook|wake|permit`)의 실행 파일 경로
fn command_exe(command: &str) -> Option<&str> {
    our_kind(command)?;
    command.trim().strip_prefix('"')?.split_once('"').map(|(path, _)| path)
}

/// `"…/ai-inbox" hook|wake|permit` 형태이고 파일 이름이 정확히 ai-inbox(.exe) 일 때만 우리 훅. 반환: 하위 명령
fn our_kind(command: &str) -> Option<&'static str> {
    let c = command.trim();
    let rest = c.strip_prefix('"')?;
    let (path, tail) = rest.split_once('"')?;
    let kind = match tail.trim() {
        "hook" => "hook",
        "wake" => "wake",
        "permit" => "permit",
        _ => return None,
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    BIN_NAMES.contains(&name).then_some(kind)
}

/// 설치된 훅 명령어가 지금 실행 파일의 것과 같은가(`windows` = 경로 비교 갈래). Windows 경로는 대소문자·구분자(`\`·`/`)·확장 길이
/// 머리를 가리지 않는다([`path_key_on`]) — 훅 이행(M2)의 "지금 실행 파일" 판정과 같은 기준이라, 이행이 남긴 줄을 상태 점검이 "다른 위치"로 보지 않는다
fn same_command_on(a: &str, b: &str, windows: bool) -> bool {
    if !windows {
        return a == b;
    }
    match ((our_kind(a), command_exe(a)), (our_kind(b), command_exe(b))) {
        ((Some(ka), Some(pa)), (Some(kb), Some(pb))) => ka == kb && path_key_on(pa, true) == path_key_on(pb, true),
        _ => {
            let n = |s: &str| s.trim().replace('\\', "/").to_lowercase();
            n(a) == n(b)
        }
    }
}

fn is_ours(command: &str) -> bool {
    our_kind(command).is_some()
}

pub(crate) struct Loaded {
    pub(crate) value: Value,
    /// 읽은 원문 (없으면 None) — 쓰기 직전 비교용
    raw: Option<String>,
}

pub(crate) fn read_settings(path: &Path) -> Result<Loaded, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Loaded { value: json!({}), raw: Some(text) }),
        Ok(text) => {
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| format!("settings.json 을 읽지 못했습니다(JSON 오류): {e}"))?;
            if !value.is_object() {
                return Err("settings.json 최상위가 객체가 아닙니다".into());
            }
            Ok(Loaded { value, raw: Some(text) })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Loaded { value: json!({}), raw: None }),
        Err(e) => Err(format!("settings.json 을 열지 못했습니다: {e}")),
    }
}

pub(crate) fn write_settings(path: &Path, loaded: &Loaded, value: &Value) -> Result<(), String> {
    // 심볼릭 링크면 실제 파일을 바꾸되(링크 보존), 백업은 링크 옆(~/.claude)에 둔다.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().ok_or("settings.json 위치를 알 수 없습니다")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;

    if let Some(raw) = &loaded.raw {
        let backup = path.with_file_name("settings.json.ai-inbox-backup");
        if !backup.exists() {
            write_private(&backup, raw.as_bytes(), None)?;
        }
    }

    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    let tmp = dir.join(format!("settings.json.ai-inbox-{}.tmp", std::process::id()));
    let perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
    write_private(&tmp, text.as_bytes(), perms)?;

    // 읽은 뒤 누가 바꿨으면 덮지 않는다
    let now = std::fs::read_to_string(&target).ok();
    if now != loaded.raw {
        let _ = std::fs::remove_file(&tmp);
        return Err("settings.json 이 방금 다른 곳에서 바뀌었습니다. 잠시 뒤 다시 시도하세요.".into());
    }
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// 새 파일을 600 으로 만들어 쓴다(원래 권한이 있으면 그걸로 바꾼다).
fn write_private(path: &Path, bytes: &[u8], perms: Option<std::fs::Permissions>) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().ok();
    drop(f);
    if let Some(p) = perms {
        let _ = std::fs::set_permissions(path, p);
    }
    Ok(())
}

/// 이벤트 배열에서 우리 항목(명령어)들을 찾는다. `kind` = hook | wake | permit
fn our_commands(groups: &Value, kind: &str) -> Vec<String> {
    let mut found = Vec::new();
    for group in groups.as_array().into_iter().flatten() {
        for hook in group.get("hooks").and_then(Value::as_array).into_iter().flatten() {
            if let Some(cmd) = hook.get("command").and_then(Value::as_str) {
                if our_kind(cmd) == Some(kind) {
                    found.push(cmd.to_string());
                }
            }
        }
    }
    found
}

pub fn status() -> Result<HookStatus, String> {
    let mut st = status_of(&paths::settings_path(), &exe_string(), cfg!(windows))?;
    st.skill = Some(crate::skill::status());
    st.image = Some(crate::mcp::status());
    Ok(st)
}

/// `exe` = 지금 실행 파일(훅 명령에 쓰는 꼴), `windows` = 경로 비교 갈래(시험이 정한다)
fn status_of(path: &Path, exe: &str, windows: bool) -> Result<HookStatus, String> {
    let settings = read_settings(path)?.value;
    let command = hook_command_of(exe);
    let mut installed = Vec::new();
    let mut missing = Vec::new();
    let mut stale = None;
    for ev in EVENTS {
        let cmds = settings.get("hooks").and_then(|h| h.get(*ev)).map(|g| our_commands(g, "hook")).unwrap_or_default();
        if cmds.is_empty() {
            missing.push(ev.to_string());
        } else {
            installed.push(ev.to_string());
            if let Some(other) = cmds.iter().find(|c| !same_command_on(c, &command, windows)) {
                stale = Some(other.clone());
            }
        }
    }
    let wake = wake_command_of(exe);
    let wake_missing = WAKE_EVENTS
        .iter()
        .filter(|ev| {
            let cmds = settings.get("hooks").and_then(|h| h.get(**ev)).map(|g| our_commands(g, "wake")).unwrap_or_default();
            !cmds.iter().any(|c| same_command_on(c, &wake, windows))
        })
        .map(|ev| ev.to_string())
        .collect();
    let read_missing = !installed.is_empty() && !has_rule(&settings);
    let permit = permit_command_of(exe);
    let permit_missing = !installed.is_empty()
        && !settings
            .get("hooks")
            .and_then(|h| h.get(PERMIT_EVENT))
            .map(|g| our_commands(g, "permit"))
            .unwrap_or_default()
            .iter()
            .any(|c| same_command_on(c, &permit, windows));
    let permit_outdated = !installed.is_empty() && !permit_missing && {
        let timeouts = permit_timeouts(&settings, &permit, windows);
        timeouts.len() != 1 || timeouts[0] != Some(PERMIT_TIMEOUT)
    };
    Ok(HookStatus {
        permit_missing,
        permit_outdated,
        settings_path: path.to_string_lossy().into_owned(),
        read_missing,
        installed_events: installed,
        missing_events: missing,
        wake_missing,
        stale_command: stale,
        command,
        skill: None,
        image: None,
    })
}

/// 지금 실행 파일의 permit 줄들의 제한 시간(없거나 수가 아니면 None)
fn permit_timeouts(settings: &Value, permit: &str, windows: bool) -> Vec<Option<u64>> {
    let mut out = Vec::new();
    for group in settings.get("hooks").and_then(|h| h.get(PERMIT_EVENT)).and_then(Value::as_array).into_iter().flatten() {
        for hook in group.get("hooks").and_then(Value::as_array).into_iter().flatten() {
            if hook.get("command").and_then(Value::as_str).is_some_and(|c| our_kind(c) == Some("permit") && same_command_on(c, permit, windows)) {
                out.push(hook.get("timeout").and_then(Value::as_u64));
            }
        }
    }
    out
}

/// 허용 확인 훅을 맞춰야 하나 — 우리 훅을 설치해 둔 사람에게서 permit 이 빠졌거나 옛 꼴일 때만(훅 미설치면 늘 false)
pub fn permit_needs_update(st: &HookStatus) -> bool {
    !st.installed_events.is_empty() && (st.permit_missing || st.permit_outdated)
}

/// 허용 확인 훅 자동 맞추기(설정 `permit_auto`) — 저장값: None 없음(기본 켬) · Some(true) 켬 · Some(false) 끔(다시 묻지 않는다)
pub const PERMIT_AUTO: &str = "permit_auto";
/// 저장값 없이(기본으로) 앱이 permit 한 줄을 맞췄다는 표시(meta) — 앱 안 띠가 한 번 알리고, 사용자가 답하면 지운다
pub const PERMIT_NOTICE: &str = "permit.auto_notice";
/// 우리 permit 줄이 설정 파일에 있는 것을 한 번이라도 봤다(meta) — 그 뒤에 빠졌으면 사용자가 손으로 지운 것으로 보고 시작 때 다시 넣지 않는다
/// (옛 꼴·옛 경로는 그대로 맞춘다 · 설정 화면의 [훅 설치]나 앱 안 띠의 [맞추기]를 누르면 다시 넣는다)
pub const PERMIT_SEEN: &str = "permit.seen";

/// 자동 맞추기가 켜져 있나 — 저장값이 없으면 **켬**(0.14.0 기본). 사용자가 끈 값(0)은 그대로 존중한다
pub fn permit_auto_on(conn: &rusqlite::Connection) -> bool {
    permit_auto(conn) != Some(false)
}

pub fn permit_auto(conn: &rusqlite::Connection) -> Option<bool> {
    match crate::db::setting_i64(conn, PERMIT_AUTO, -1) {
        1 => Some(true),
        0 => Some(false),
        _ => None,
    }
}

/// 허용 확인 훅(permit) 한 줄만 지금 실행 파일로 맞춘다 — 우리 permit 줄(옛 경로·옛 꼴 포함)을 빼고 지금 판의 꼴로 하나 넣는다.
/// 다른 훅·우리 다른 훅(hook·wake)·읽기 규칙·스킬은 건드리지 않는다. 우리 훅이 하나도 없으면(훅 미설치) 아무것도 하지 않고 Ok(false)
pub fn install_permit() -> Result<bool, String> {
    check_exe_path()?;
    install_permit_at(&paths::settings_path(), &exe_string())
}

fn install_permit_at(path: &Path, exe: &str) -> Result<bool, String> {
    let loaded = read_settings(path)?;
    if !has_ours(&loaded.value) {
        return Ok(false);
    }
    let mut settings = loaded.value.clone();
    strip_where(&mut settings, |c| our_kind(c) == Some("permit"))?;
    let root = settings.as_object_mut().ok_or("settings.json 최상위가 객체가 아닙니다")?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or("settings.json 의 hooks 가 객체가 아닙니다")?;
    let arr = hooks.entry(PERMIT_EVENT.to_string()).or_insert_with(|| json!([]));
    let arr = arr
        .as_array_mut()
        .ok_or_else(|| format!("settings.json 의 hooks.{PERMIT_EVENT} 가 배열이 아닙니다 — 직접 확인해 주세요"))?;
    arr.push(json!({
        "hooks": [{ "type": "command", "command": permit_command_of(exe), "timeout": PERMIT_TIMEOUT }]
    }));
    if settings == loaded.value {
        return Ok(false);
    }
    write_settings(path, &loaded, &settings)?;
    Ok(true)
}

/// 앱이 켜질 때(업데이트 뒤 포함) — 자동 맞추기가 켜진 사람(저장값 없음 = 기본 켬)에게만, 우리 훅을 설치해 둔 경우에 빠졌거나 옛 꼴인
/// 허용 확인 훅을 맞춘다(훅 미설치면 묻지도 더하지도 않는다). 바꿨으면 true(부르는 쪽이 `rearm_after_write`)
pub fn permit_startup(conn: &rusqlite::Connection) -> bool {
    let changed = permit_startup_with(conn, status, install_permit);
    PERMIT_STARTUP_DONE.store(true, std::sync::atomic::Ordering::SeqCst);
    changed
}

/// 이번 실행에서 시작 때 맞추기를 이미 해 봤나 — 화면의 띠가 그 전(배경 스레드가 맞추는 중)에 "맞출까요?"를 묻지 않게
static PERMIT_STARTUP_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn permit_startup_done() -> bool {
    PERMIT_STARTUP_DONE.load(std::sync::atomic::Ordering::SeqCst)
}

fn permit_startup_with(
    conn: &rusqlite::Connection,
    status: impl FnOnce() -> Result<HookStatus, String>,
    install: impl FnOnce() -> Result<bool, String>,
) -> bool {
    if !permit_auto_on(conn) {
        return false;
    }
    let changed = match status() {
        Ok(st) if permit_needs_update(&st) => {
            let seen = crate::db::get_meta(conn, PERMIT_SEEN).as_deref() == Some("1");
            if st.permit_missing && seen {
                false // 있던 줄을 사용자가 지웠다 — 다시 넣지 않는다
            } else {
                install().unwrap_or(false)
            }
        }
        Ok(st) => {
            if !st.installed_events.is_empty() && !st.permit_missing {
                let _ = crate::db::set_meta(conn, PERMIT_SEEN, "1");
            }
            false
        }
        _ => false,
    };
    if changed {
        let _ = crate::db::set_meta(conn, PERMIT_SEEN, "1");
    }
    // 사용자가 직접 켠 것이 아니라 기본으로 맞췄으면 화면이 한 번 알린다(settings.json 을 고치는 동작이라 보이게)
    if changed && permit_auto(conn).is_none() {
        let _ = crate::db::set_meta(conn, PERMIT_NOTICE, "1");
    }
    changed
}

/// 우리 항목을 모두 빼고(옛 경로 포함) 지금 실행 파일로 다시 넣는다. 세션 스킬도 함께(있는 도구에만 · 남의 같은 이름 폴더는 그대로 — `skill.rs`)
pub fn install() -> Result<HookStatus, String> {
    check_exe_path()?;
    let path = paths::settings_path();
    let loaded = read_settings(&path)?;
    write_ours(&path, &loaded, &exe_string())?;
    // 훅을 쓴 뒤라 Claude 설정 폴더가 있다. 스킬 설치가 실패해도 훅 설치는 그대로(상태에 실린다)
    let _ = crate::skill::install();
    // 이미지 위임 MCP 등록·스킬(설정에서 꺼 두었으면 하지 않는다 · `claude` CLI 가 없으면 상태만)
    let _ = crate::mcp::install_all();
    status()
}

/// M2(개명 이행 — `rename.rs`·설치기 `repoint-hooks`): 우리 훅(hook·wake·permit) 가운데 **쓸 수 없는 실행 파일**을 가리키는 명령의
/// **경로 글자만** 지금 실행 파일로 바꾼다 — macOS 앱 폴더 이름이 바뀌었거나(`AI Inbox.app` → `Conoti AI.app`) Windows 설치 폴더가
/// 옮겨졌을 때(`…\AI Inbox\` → `…\Conoti AI\`). 이벤트를 더하거나 읽기 규칙을 넣지 않는다(사용자가 지운 것은 그대로 —
/// `read_rule_fix_once` 와 같은 정책, 리뷰 M2). 다른 훅·설정·키 순서는 그대로, 쓰기는 원자적(임시 파일 → rename)·백업은 처음 한 번만.
///
/// 판정은 **표식 없이 지금 설정 파일만 보고** 한다(몇 번을 돌아도 같다): 명령마다 대상이 [`Target`] 중 무엇인지 보고
/// - 다른 위치의 **살아 있는 사본**(`Other` — macOS 에서 같은 폴더에 둔 옛 앱 포함, 사용자가 직접 둔 앱)이 하나라도 있으면 손대지 않는다
///   (설정 화면의 "다른 위치" 안내 그대로 — 사용자가 고른다)
/// - 그 밖에 쓸 수 없는 대상(`Dead` — 파일이 없거나 Windows 옛 이름 설치 찌꺼기 [`legacy_sibling_on`])이 있으면 그 명령만 지금 실행 파일로.
///   **지금 실행 파일을 가리키는 명령이 섞여 있어도 옮긴다**(0.12.0 Windows 점검 — 전에는 대상 하나라도 살아 있으면 멈춰, 새 경로의
///   `permit` 한 줄이 남은 설정에서 옛 경로 10줄이 그대로 남았다)
///
/// 훅이 없으면 아무것도 안 한다. 바꿨으면 true
pub fn repoint_if_missing() -> Result<bool, String> {
    repoint_at(&paths::settings_path(), &exe_string(), |p| Path::new(p).exists())
}

/// 앱 시작 때의 M2 — 설정 파일을 쓰지 못했으면(Claude Code 가 마침 고쳐 씀 · Windows 에서 다른 프로세스가 잠깐 쥠) `wait` 뒤 다시,
/// 모두 `tries` 번(전에는 다음 실행까지 옛 경로로 남았다). 매번 파일을 새로 읽어 판정하므로 되풀이해도 안전하다. 마지막 결과를 돌려준다
pub fn repoint_retrying(tries: u32, mut attempt: impl FnMut() -> Result<bool, String>, mut wait: impl FnMut()) -> Result<bool, String> {
    let mut last = attempt();
    for _ in 1..tries {
        if last.is_ok() {
            break;
        }
        wait();
        last = attempt();
    }
    last
}

/// macOS 번들 이름을 막 바꾼 직후(`rename::macos_bundle_rename`) — 지금 프로세스의 실행 파일 경로는 옛 이름이라 새 경로를 받는다
pub fn repoint_to(exe: &Path) -> Result<bool, String> {
    repoint_at(&paths::settings_path(), &exe_string_of(exe), |p| Path::new(p).exists())
}

/// Windows: `target` 이 `current` 와 **같은 상위 폴더의 옛 이름(0.11 이하) 설치**의 실행 파일인가(`<폴더>\AI Inbox\ai-inbox.exe` ↔
/// `<폴더>\Conoti AI\ai-inbox.exe`, 대소문자·구분자·확장 길이 머리 무시 — [`path_key_on`]). 설치기가 옛 설치를 정리하다 옛 제거기가 실패하면
/// (실행 중인 프로세스 등) 그 파일이 남는다 — 사용자에게 직접 제거하라고 안내하는 찌꺼기라 훅이 계속 가리킬 까닭이 없다.
/// macOS 는 언제나 false(같은 폴더의 옛 앱은 사용자가 둔 것)
pub(crate) fn legacy_sibling_on(target: &str, current: &str, windows: bool) -> bool {
    use crate::brand::{LEGACY_PRODUCT, PRODUCT};
    if !windows {
        return false;
    }
    let norm = |s: &str| path_key_on(s, true);
    let tail = |name: &str| norm(&format!("/{name}/ai-inbox.exe"));
    let (t, c) = (norm(target), norm(current));
    match (t.strip_suffix(&tail(LEGACY_PRODUCT)), c.strip_suffix(&tail(PRODUCT))) {
        (Some(a), Some(b)) => !a.is_empty() && a == b,
        _ => false,
    }
}

/// 훅·채널 등록이 가리키는 실행 파일 `target` 을 그대로 써도 되나 — 파일이 있고, Windows 에서 지금 실행 파일(`current`)과 같은 상위 폴더의
/// 옛 이름 설치 찌꺼기([`legacy_sibling_on`])가 아닐 때. 훅 이행(M2 — [`repoint_if_missing`])과 채널 등록 점검(M3 — `rename::channel_check_in`)이
/// 같은 기준을 쓴다(둘이 달라 옛 실행 파일이 남은 Windows 에서 채널 재등록 안내가 안 떴다)
pub(crate) fn exe_usable(target: &str, current: &str, windows: bool, exists: impl Fn(&str) -> bool) -> bool {
    exists(target) && !legacy_sibling_on(target, current, windows)
}

/// 우리 훅 명령이 가리키는 실행 파일을 M2 가 어떻게 보나
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// 지금 실행 파일([`path_key_on`] 으로 같음)
    Current,
    /// 쓸 수 없음 — 파일이 없거나 Windows 옛 이름 설치 찌꺼기([`exe_usable`] 의 반대)
    Dead,
    /// 다른 위치의 살아 있는 사본 — 사용자가 둔 것일 수 있어 손대지 않는다
    Other,
}

fn target_of(target: &str, current: &str, windows: bool, exists: impl Fn(&str) -> bool) -> Target {
    if path_key_on(target, windows) == path_key_on(current, windows) {
        Target::Current
    } else if exe_usable(target, current, windows, exists) {
        Target::Other
    } else {
        Target::Dead
    }
}

/// 우리 훅 종류(`"<경로>" <종류>`)
const KINDS: [&str; 3] = ["hook", "wake", "permit"];

fn command_of(kind: &str, exe: &str) -> String {
    match kind {
        "wake" => wake_command_of(exe),
        "permit" => permit_command_of(exe),
        _ => hook_command_of(exe),
    }
}

fn repoint_at(path: &Path, exe: &str, exists: impl Fn(&str) -> bool) -> Result<bool, String> {
    repoint_at_on(path, exe, exists, cfg!(windows))
}

fn repoint_at_on(path: &Path, exe: &str, exists: impl Fn(&str) -> bool, windows: bool) -> Result<bool, String> {
    let loaded = read_settings(path)?;
    let state = |t: &str| target_of(t, exe, windows, &exists);
    let mut dead = false;
    if let Some(hooks) = loaded.value.get("hooks").and_then(Value::as_object) {
        for groups in hooks.values() {
            for kind in KINDS {
                for cmd in our_commands(groups, kind) {
                    match command_exe(&cmd).map(state) {
                        Some(Target::Other) => return Ok(false),
                        Some(Target::Dead) => dead = true,
                        _ => {}
                    }
                }
            }
        }
    }
    if !dead {
        return Ok(false);
    }
    check_exe(exe)?;
    let mut settings = loaded.value.clone();
    if !swap_dead(&mut settings, exe, &state) {
        return Ok(false);
    }
    write_settings(path, &loaded, &settings)?;
    Ok(true)
}

/// 쓸 수 없는 대상([`Target::Dead`])을 가리키는 우리 명령의 경로만 `exe` 로 바꾼다 — 항목의 다른 키(timeout·asyncRewake)·위치·다른 훅은 그대로.
/// 같은 이벤트에 지금 실행 파일의 같은 종류 명령이 이미 있으면(섞인 설정) 바꾸는 대신 그 항목만 뺀다 — 같은 훅이 두 번 돌지 않게.
/// 그렇게 빼서 빈 그룹만 지운다(원래 비어 있던 그룹은 그대로 — [`strip_ours`] 와 같은 규칙). 바꿨으면 true
fn swap_dead(settings: &mut Value, exe: &str, state: &dyn Fn(&str) -> Target) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else { return false };
    let mut changed = false;
    for groups in hooks.values_mut() {
        let mut present: Vec<&str> = KINDS
            .into_iter()
            .filter(|k| our_commands(groups, k).iter().any(|c| command_exe(c).map(state) == Some(Target::Current)))
            .collect();
        let Some(list) = groups.as_array_mut() else { continue };
        let mut emptied = vec![false; list.len()];
        for (i, group) in list.iter_mut().enumerate() {
            let Some(hs) = group.get_mut("hooks").and_then(Value::as_array_mut) else { continue };
            let before = hs.len();
            hs.retain_mut(|hook| {
                let Some(cmd) = hook.get("command").and_then(Value::as_str) else { return true };
                let (Some(kind), Some(t)) = (our_kind(cmd), command_exe(cmd)) else { return true };
                if state(t) != Target::Dead {
                    return true;
                }
                changed = true;
                if present.contains(&kind) {
                    return false;
                }
                present.push(kind);
                if let Some(obj) = hook.as_object_mut() {
                    obj.insert("command".into(), json!(command_of(kind, exe)));
                }
                true
            });
            if hs.len() != before {
                emptied[i] = hs.is_empty();
            }
        }
        let mut i = 0;
        list.retain(|_| {
            let keep = !emptied[i];
            i += 1;
            keep
        });
    }
    changed
}

/// 우리 항목을 모두 빼고 `exe` 로 다시 넣어 쓴다(다른 훅·설정은 그대로)
fn write_ours(path: &Path, loaded: &Loaded, exe: &str) -> Result<(), String> {
    let mut settings = loaded.value.clone();
    strip_ours(&mut settings)?;
    strip_rule(&mut settings);
    add_rule(&mut settings)?;
    let command = hook_command_of(exe);
    let root = settings.as_object_mut().ok_or("settings.json 최상위가 객체가 아닙니다")?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or("settings.json 의 hooks 가 객체가 아닙니다")?;
    for ev in EVENTS {
        let arr = hooks.entry(ev.to_string()).or_insert_with(|| json!([]));
        let arr = arr
            .as_array_mut()
            .ok_or_else(|| format!("settings.json 의 hooks.{ev} 가 배열이 아닙니다 — 직접 확인해 주세요"))?;
        arr.push(json!({
            "hooks": [{ "type": "command", "command": command, "timeout": 5 }]
        }));
    }
    let wake = wake_command_of(exe);
    for ev in WAKE_EVENTS {
        let arr = hooks.entry(ev.to_string()).or_insert_with(|| json!([]));
        let arr = arr
            .as_array_mut()
            .ok_or_else(|| format!("settings.json 의 hooks.{ev} 가 배열이 아닙니다 — 직접 확인해 주세요"))?;
        arr.push(json!({
            "hooks": [{ "type": "command", "command": wake, "asyncRewake": true }]
        }));
    }
    // 허용 확인·질문 창을 앱에서 답하는 훅 — 사용자가 설치를 누를 때만 여기서 더한다(자동으로 더하는 길은 없다)
    let arr = hooks.entry(PERMIT_EVENT.to_string()).or_insert_with(|| json!([]));
    let arr = arr
        .as_array_mut()
        .ok_or_else(|| format!("settings.json 의 hooks.{PERMIT_EVENT} 가 배열이 아닙니다 — 직접 확인해 주세요"))?;
    arr.push(json!({
        "hooks": [{ "type": "command", "command": permit_command_of(exe), "timeout": PERMIT_TIMEOUT }]
    }));
    write_settings(path, loaded, &settings)
}

static REARM_LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 실행 중인 세션들이 설정을 다시 읽게(ConfigChange → 대기 훅이 다시 뜬다) settings.json 의 **수정 시각만** 갱신한다.
/// 내용은 바꾸지 않는다. 20초에 한 번까지(전달 재시도가 자주 부른다).
pub fn rearm() -> bool {
    use std::sync::atomic::Ordering;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let last = REARM_LAST.load(Ordering::SeqCst);
    if secs.saturating_sub(last) < 20 || REARM_LAST.compare_exchange(last, secs, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return false;
    }
    touch_settings()
}

/// 설정을 **쓴 뒤**의 한 번 더(설치 · 경로 이행) — 20초 제한을 건너뛴다. Claude Code(2.1.295 실측)는 실행 중에 settings.json 이 한 번
/// 바뀐 것만으로는 새 훅(허용 확인 `PermissionRequest` 포함)을 부르지 않고, 그 뒤 한 번 더 바뀌어야 부른다 — 직전 20초 안에 전달 재시도가
/// [`rearm`] 을 불렀으면 설치 뒤의 갱신이 제한에 걸려 빠지고, 이미 떠 있던 세션은 [다시 설치]를 눌러도 앱으로 확인 창을 보내지 않았다
pub fn rearm_after_write() -> bool {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    REARM_LAST.store(secs, std::sync::atomic::Ordering::SeqCst);
    touch_settings()
}

fn touch_settings() -> bool {
    let path = paths::settings_path();
    let target = std::fs::canonicalize(&path).unwrap_or(path);
    std::fs::OpenOptions::new().write(true).open(&target).and_then(|f| f.set_modified(std::time::SystemTime::now())).is_ok()
}

/// 대기 훅(wake)이 지금 실행 파일로 쉬는 세션용 이벤트에 걸려 있나
pub fn wake_ready() -> bool {
    status().map(|s| s.wake_missing.iter().all(|e| !WAKE_CORE.contains(&e.as_str()))).unwrap_or(false)
}

pub fn uninstall() -> Result<HookStatus, String> {
    let path = paths::settings_path();
    let loaded = read_settings(&path)?;
    let mut settings = loaded.value.clone();
    let hooks = strip_ours(&mut settings)?;
    if strip_rule(&mut settings) || hooks {
        write_settings(&path, &loaded, &settings)?;
    }
    // 세션 스킬도 — 표식이 있는 우리 것만 지운다
    let _ = crate::skill::uninstall();
    // 이미지·작업 위임 MCP 등록(이 앱의 것만 — Claude Code·Codex)·스킬도
    let _ = crate::mcp::uninstall_everything();
    status()
}

/// 앱을 지울 때 — Windows 제거기가 **사용자가 연 제거에서만** 부른다(`ai-inbox uninstall-own-hooks` · `windows/hooks.nsh` 의
/// NSIS_HOOK_PREUNINSTALL: 업데이트(`/UPDATE`)·설치기가 업그레이드·재설치 중 부른 제거기(`_?=` 로 설치 폴더 안에서 돈다)에서는 부르지 않는다).
/// 우리 훅 가운데 **지금 실행 파일**(곧 지워질 이 설치본)이나 이미 쓸 수 없는 실행 파일([`Target::Dead`] — 사라짐 · 옛 이름 설치 찌꺼기)을
/// 가리키는 줄만 뺀다 — 다른 위치의 살아 있는 사본([`Target::Other`])을 가리키는 줄, 다른 도구의 훅·설정은 그대로. 남은 우리 훅이 없으면
/// 첨부 읽기 허용 규칙도 뺀다(남은 사본은 같은 데이터 폴더를 쓰므로 그때는 둔다). 쓰기 규칙(백업 처음 한 번 · 임시 파일 → rename ·
/// 읽은 뒤 바뀌었으면 쓰지 않음)은 [`uninstall`] 과 같고, 다른 곳이 마침 고쳐 써서 못 썼으면 1초 뒤 다시(모두 세 번). 바꿨으면 true
pub fn uninstall_own() -> Result<bool, String> {
    let (path, exe) = (paths::settings_path(), exe_string());
    let r = repoint_retrying(
        3,
        || uninstall_own_at_on(&path, &exe, |p| Path::new(p).exists(), cfg!(windows)),
        || std::thread::sleep(std::time::Duration::from_secs(1)),
    );
    // 세션 스킬은 우리 훅이 하나도 남지 않았을 때만 뺀다 — 다른 위치의 살아 있는 사본이 있으면 그 사본이 쓴다(첨부 읽기 규칙과 같은 정책)
    if r.is_ok() && read_settings(&path).is_ok_and(|l| !has_ours(&l.value)) {
        let _ = crate::skill::uninstall();
        let _ = crate::mcp::uninstall_everything();
        // 스킬 묶음(설정 › 스킬 카드로 넣은 것)도 — 표식 있는 우리 사본만 · 고친 글은 데이터 폴더에 백업 뒤
        let _ = crate::skill_pack::remove_all();
    }
    r
}

fn uninstall_own_at_on(path: &Path, exe: &str, exists: impl Fn(&str) -> bool, windows: bool) -> Result<bool, String> {
    let loaded = read_settings(path)?;
    let mut settings = loaded.value.clone();
    let state = |t: &str| target_of(t, exe, windows, &exists);
    let hooks = strip_where(&mut settings, |cmd| command_exe(cmd).is_some_and(|t| state(t) != Target::Other))?;
    let rule = !has_ours(&settings) && strip_rule(&mut settings);
    if !(hooks || rule) {
        return Ok(false);
    }
    write_settings(path, &loaded, &settings)?;
    Ok(true)
}

/// 우리 훅(hook·wake·permit — 경로 무관)이 어느 이벤트에든 하나라도 남았나
fn has_ours(settings: &Value) -> bool {
    settings.get("hooks").and_then(Value::as_object).is_some_and(|h| h.values().any(|g| KINDS.iter().any(|k| !our_commands(g, k).is_empty())))
}

/// 우리 훅 항목만 제거. **우리가 비운** 그룹·이벤트만 정리하고, 원래 비어 있던 것은 그대로 둔다.
fn strip_ours(settings: &mut Value) -> Result<bool, String> {
    strip_where(settings, is_ours)
}

/// 명령이 `drop` 에 드는 훅 항목만 제거(그룹·이벤트 정리는 [`strip_ours`] 와 같다)
fn strip_where(settings: &mut Value, drop: impl Fn(&str) -> bool) -> Result<bool, String> {
    let Some(hooks) = settings.get_mut("hooks") else { return Ok(false) };
    if hooks.is_null() {
        return Ok(false);
    }
    let hooks = hooks.as_object_mut().ok_or("settings.json 의 hooks 가 객체가 아닙니다")?;
    let mut changed = false;
    let events: Vec<String> = hooks.keys().cloned().collect();
    for ev in events {
        let Some(groups) = hooks.get_mut(&ev).and_then(Value::as_array_mut) else { continue };
        let mut emptied_by_us = vec![false; groups.len()];
        for (i, group) in groups.iter_mut().enumerate() {
            if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                let before = list.len();
                list.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(&drop));
                if list.len() != before {
                    changed = true;
                    emptied_by_us[i] = list.is_empty();
                }
            }
        }
        let had_groups = !groups.is_empty();
        let mut i = 0;
        groups.retain(|_| {
            let keep = !emptied_by_us[i];
            i += 1;
            keep
        });
        if had_groups && groups.is_empty() {
            hooks.remove(&ev);
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 옛 이름(0.11 이하) 설치 경로의 훅도 우리 것으로 알아봐야 한다 — 실행 파일 이름으로 판별하므로 폴더 이름과 무관
    const OURS_MAC: &str = "\"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox\" hook";
    const OURS_WIN: &str = "\"C:/Program Files/AI Inbox/ai-inbox.exe\" hook";
    const NEW_MAC: &str = "\"/Applications/Conoti AI.app/Contents/MacOS/ai-inbox\" hook";
    const NEW_WIN: &str = "\"C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe\" wake";

    #[test]
    fn strip_keeps_other_hooks() {
        let mut s = json!({
            "hooks": {
                "Stop": [
                    {"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]},
                    {"hooks": [{"type": "command", "command": OURS_MAC}]}
                ],
                "SessionEnd": [ {"hooks": [{"type": "command", "command": OURS_WIN}]} ],
                "PreToolUse": [
                    {"hooks": [{"type": "command", "command": "\"/opt/tools/my-ai-inbox\" hook"}]},
                    {"hooks": [{"type": "command", "command": "echo \"ai-inbox\" hook"}]},
                    {"matcher": "Bash", "hooks": []}
                ]
            },
            "model": "opus"
        });
        assert!(strip_ours(&mut s).unwrap());
        assert_eq!(s["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(s["hooks"].get("SessionEnd").is_none());
        // 이름만 비슷한 남의 훅과, 원래 비어 있던 그룹은 그대로
        assert_eq!(s["hooks"]["PreToolUse"].as_array().unwrap().len(), 3);
        assert_eq!(s["model"], "opus");
    }

    #[test]
    fn ours_is_exact() {
        assert!(is_ours(OURS_MAC));
        assert!(is_ours(OURS_WIN));
        assert!(is_ours(NEW_MAC) && is_ours(NEW_WIN), "새 이름 설치 경로도");
        assert_eq!(command_exe(NEW_MAC), Some("/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"));
        assert_eq!(command_exe("\"/opt/tools/my-ai-inbox\" hook"), None, "남의 훅 경로는 뽑지 않는다");
        assert_eq!(our_kind("\"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox\" wake"), Some("wake"));
        assert_eq!(our_kind("\"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox\" channel"), None);
        assert!(!is_ours("/opt/tools/other-hook.sh"));
        assert!(!is_ours("\"/opt/tools/my-ai-inbox\" hook"));
        assert!(!is_ours("echo \"ai-inbox\" hook"));
        assert!(!is_ours("\"/x/ai-inbox\" hook; rm -rf ~"));
    }

    #[test]
    fn quoted_path_rules() {
        let bad = |p: &str| p.chars().any(|c| c.is_control() || "\"$`%!“”„‟".contains(c));
        assert!(!bad("C:/Program Files (x86)/AI Inbox/ai-inbox.exe"));
        assert!(!bad("/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"));
        assert!(bad("/tmp/$(rm -rf ~)/ai-inbox"));
        assert!(bad("C:/Users/%USERNAME%/ai-inbox.exe"));
        assert!(bad("/tmp/“quoted”/ai-inbox"));
    }

    /// 첨부 폴더 규칙(데이터 폴더 기준)을 쓰는 시험 — 데이터 폴더를 먼저 굳힌다. 다른 시험(`relay::net_tests::temp_data`)이 도중에 같은 값으로
    /// 바꿔 끼워 규칙을 넣을 때와 뺄 때의 기준이 어긋나던 경합을 없앤다(누가 먼저 정해도 같은 경로)
    fn pin_data_dir() {
        crate::paths::set_data_dir_override(std::env::temp_dir().join(format!("aiinbox-d2-{}", std::process::id())));
    }

    #[test]
    fn read_rule_is_added_once_and_removed_cleanly() {
        pin_data_dir();
        let Some(rule) = read_rule() else { return };
        assert!(rule.starts_with("Read(//") && is_our_rule(&rule));
        assert!(!is_our_rule("Read(//Users/x/other/attachments/**)"));
        assert!(!is_our_rule("Bash(rm:*)"));
        // 남의 규칙은 그대로, 우리 것은 한 번만
        let mut s = json!({"permissions": {"allow": ["Bash(git status:*)"], "deny": ["Read(./.env)"]}});
        add_rule(&mut s).unwrap();
        add_rule(&mut s).unwrap();
        assert_eq!(s["permissions"]["allow"].as_array().unwrap().len(), 2);
        assert!(has_rule(&s));
        assert!(strip_rule(&mut s));
        assert_eq!(s["permissions"]["allow"], json!(["Bash(git status:*)"]));
        assert_eq!(s["permissions"]["deny"], json!(["Read(./.env)"]));
        // 우리가 만든 permissions 는 비면 지운다
        let mut s = json!({"model": "opus"});
        add_rule(&mut s).unwrap();
        assert!(strip_rule(&mut s));
        assert_eq!(s, json!({"model": "opus"}));
        // 원래 비어 있던 allow 는 건드리지 않는다
        let mut s = json!({"permissions": {"allow": []}});
        assert!(!strip_rule(&mut s));
        assert_eq!(s, json!({"permissions": {"allow": []}}));
    }

    #[test]
    fn hook_commands_compare_like_windows_paths_on_windows() {
        let now = "\"C:/Program Files/AI Inbox/ai-inbox.exe\" wake";
        assert!(same_command_on(r#""c:\program files\ai inbox\AI-INBOX.EXE" wake"#, now, true));
        assert!(!same_command_on("\"C:/Other/ai-inbox.exe\" wake", now, true));
        assert!(!same_command_on("\"/Applications/AI Inbox.app/Contents/MacOS/AI-INBOX\" wake", "\"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox\" wake", false), "macOS 는 그대로 비교");
    }

    #[test]
    fn read_rule_uses_the_posix_form_on_windows() {
        let win = r"C:\Users\me\AppData\Local\com.yeojeonghun.ai-inbox\attachments";
        let rule = rule_for_dir(win, true).unwrap();
        assert_eq!(rule, "Read(//c/Users/me/AppData/Local/com.yeojeonghun.ai-inbox/attachments/**)");
        assert!(rule.ends_with(&format!("/{}/attachments/**)", paths::IDENTIFIER)), "옛 데이터 폴더 규칙도 알아보는 꼴");
        assert_eq!(rule_for_dir("D:/data/attachments", true).as_deref(), Some("Read(//d/data/attachments/**)"));
        assert_eq!(rule_for_dir(r"\\server\share\attachments", true), None, "네트워크 경로는 넣지 않는다");
        assert_eq!(rule_for_dir("/Users/me/x", false).as_deref(), Some("Read(//Users/me/x/**)"));
        assert_eq!(rule_for_dir("/Users/me/a)b", false), None);
    }

    fn meta_db() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c
    }

    fn temp_settings(name: &str, value: Option<Value>) -> PathBuf {
        pin_data_dir();
        let dir = std::env::temp_dir().join(format!("aiinbox-readfix-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        if let Some(v) = value {
            std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        }
        path
    }

    fn read_json(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn allow_of(path: &Path) -> Vec<String> {
        read_json(path)["permissions"]["allow"].as_array().map(|a| a.iter().filter_map(|r| r.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    fn with_hook(cmd: &str) -> Value {
        json!({
            "model": "opus",
            "hooks": { "Stop": [ {"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]}, {"hooks": [{"type": "command", "command": cmd}]} ] },
            "permissions": { "allow": ["Bash(git status:*)"] }
        })
    }

    #[test]
    fn read_rule_fix_runs_once_for_users_with_hooks_and_missing_rule() {
        // 0.8.0 에서 올라온 사용자: 훅은 있고 규칙이 없으며, 옛 1회용 표식은 이미 있다
        let rule = "Read(//Users/me/Library/Application Support/com.yeojeonghun.ai-inbox/attachments/**)";
        let path = temp_settings("mac", Some(with_hook(OURS_MAC)));
        let c = meta_db();
        crate::db::set_meta(&c, READ_RULE_OLD_KEY, "2026-01-01T00:00:00Z").unwrap();
        assert!(read_rule_fix_at(&c, &path, Some(rule)).unwrap(), "한 번은 넣는다");
        assert_eq!(allow_of(&path), vec!["Bash(git status:*)".to_string(), rule.to_string()]);
        let v = read_json(&path);
        assert_eq!(v["model"], "opus");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2, "훅은 건드리지 않는다");
        assert!(path.with_file_name("settings.json.ai-inbox-backup").exists(), "바꾸기 전 사본");
        assert!(crate::db::get_meta(&c, READ_RULE_FIX_KEY).is_some());
        // 사용자가 그 뒤 규칙을 지우면 다시 넣지 않는다
        let mut v = read_json(&path);
        v["permissions"]["allow"] = json!(["Bash(git status:*)"]);
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        assert!(!read_rule_fix_at(&c, &path, Some(rule)).unwrap());
        assert_eq!(allow_of(&path), vec!["Bash(git status:*)".to_string()]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn read_rule_fix_leaves_users_without_hooks_alone() {
        let rule = "Read(//Users/me/x/com.yeojeonghun.ai-inbox/attachments/**)";
        // 훅 미설치(남의 훅만) · 설정 파일 없음 — 아무것도 쓰지 않는다
        let path = temp_settings("nohook", Some(json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "\"/opt/tools/my-ai-inbox\" hook"}]}]}})));
        let before = std::fs::read_to_string(&path).unwrap();
        let c = meta_db();
        assert!(!read_rule_fix_at(&c, &path, Some(rule)).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(!path.with_file_name("settings.json.ai-inbox-backup").exists());
        let missing = temp_settings("nofile", None);
        let c2 = meta_db();
        assert!(!read_rule_fix_at(&c2, &missing, Some(rule)).unwrap());
        assert!(!missing.exists(), "설정 파일을 새로 만들지 않는다");
        // 한 번 본 뒤에 훅을 설치하면(설치가 규칙을 함께 넣는다) 이 보정은 다시 돌지 않는다
        std::fs::write(&missing, serde_json::to_string(&with_hook(OURS_MAC)).unwrap()).unwrap();
        assert!(!read_rule_fix_at(&c2, &missing, Some(rule)).unwrap());
        assert_eq!(allow_of(&missing), vec!["Bash(git status:*)".to_string()]);
        // 규칙이 이미 있으면 그대로
        let has = temp_settings("has", Some(json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": OURS_MAC}]}]}, "permissions": {"allow": [rule]}})));
        let before = std::fs::read_to_string(&has).unwrap();
        assert!(!read_rule_fix_at(&meta_db(), &has, Some(rule)).unwrap());
        assert_eq!(std::fs::read_to_string(&has).unwrap(), before);
        for p in [&path, &missing, &has] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn read_rule_fix_uses_the_windows_rule_form_and_replaces_an_old_data_folder_rule() {
        let rule = rule_for_dir(r"C:\Users\me\AppData\Local\com.yeojeonghun.ai-inbox\attachments", true).unwrap();
        assert_eq!(rule, "Read(//c/Users/me/AppData/Local/com.yeojeonghun.ai-inbox/attachments/**)");
        let mut s = with_hook(OURS_WIN);
        // 옛 데이터 폴더를 가리키던 우리 규칙은 지금 것으로 바뀐다(남의 규칙은 그대로)
        s["permissions"]["allow"] = json!(["Bash(git status:*)", "Read(//d/old/com.yeojeonghun.ai-inbox/attachments/**)"]);
        let path = temp_settings("win", Some(s));
        let c = meta_db();
        assert!(read_rule_fix_at(&c, &path, Some(&rule)).unwrap());
        assert_eq!(allow_of(&path), vec!["Bash(git status:*)".to_string(), rule.clone()]);
        // 실패(설정 JSON 이 깨짐)면 표식을 남기지 않아 다음 실행에 다시 본다
        let broken = temp_settings("broken", None);
        std::fs::write(&broken, "{ not json").unwrap();
        let c2 = meta_db();
        assert!(read_rule_fix_at(&c2, &broken, Some(&rule)).is_err());
        assert!(crate::db::get_meta(&c2, READ_RULE_FIX_KEY).is_none());
        for p in [&path, &broken] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    /// M2: 앱 폴더 이름이 바뀌어(또는 Windows 설치 폴더가 옮겨져) 훅이 사라진 경로를 가리키면 지금 실행 파일로 다시 건다.
    /// 살아 있는 다른 사본을 가리키거나 훅이 없으면 손대지 않는다. 다른 훅·설정·남의 규칙은 그대로, 백업은 처음 한 번만
    #[test]
    fn repoint_moves_hooks_only_when_every_target_is_gone() {
        let old = "/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let mut v = with_hook(&format!("\"{old}\" hook"));
        v["hooks"]["Stop"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": format!("\"{old}\" wake"), "asyncRewake": true}]}));
        v["hooks"]["Stop"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]}));
        v["model"] = json!("opus");
        let path = temp_settings("repoint", Some(v));
        // 옛 경로가 살아 있으면(다른 사본) 그대로
        assert_eq!(repoint_at(&path, new, |p| p == old), Ok(false));
        // 훅이 가리키는 파일이 모두 사라졌다 → 새 경로로
        assert_eq!(repoint_at(&path, new, |_| false), Ok(true));
        let after = read_json(&path);
        let all = serde_json::to_string(&after["hooks"]).unwrap();
        assert!(!all.contains("AI Inbox.app"), "{all}");
        assert_eq!(our_commands(&after["hooks"]["Stop"], "hook"), vec![format!("\"{new}\" hook")]);
        assert_eq!(our_commands(&after["hooks"]["Stop"], "wake"), vec![format!("\"{new}\" wake")]);
        assert!(all.contains("/opt/tools/other-hook.sh"), "남의 훅은 그대로");
        assert_eq!(after["model"], "opus");
        let backup = path.with_file_name("settings.json.ai-inbox-backup");
        assert!(std::fs::read_to_string(&backup).unwrap().contains("AI Inbox.app"), "처음 바꾸기 전 원본");
        // 이미 지금 경로를 가리키면 다시 쓰지 않는다
        assert_eq!(repoint_at(&path, new, |p| p == new), Ok(false));
        // 훅이 없는 사용자는 건드리지 않는다
        let empty = temp_settings("repoint-none", Some(json!({"model": "opus"})));
        assert_eq!(repoint_at(&empty, new, |_| false), Ok(false));
        assert_eq!(read_json(&empty), json!({"model": "opus"}));
        // 셸이 해석하는 문자가 든 새 경로로는 옮기지 않는다
        assert!(repoint_at(&path, "/tmp/$(x)/ai-inbox", |_| false).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let _ = std::fs::remove_dir_all(empty.parent().unwrap());
    }

    /// 리뷰 M2: 재지정은 **우리 훅 명령의 경로 글자만** 바꾼다 — 사용자가 일부러 지운 첨부 폴더 읽기 규칙·훅 이벤트를 되살리지 않는다
    /// (`read_rule_fix_once` 의 "지웠으면 다시 안 넣음"과 같은 정책). Stop 에만 우리 훅이 남고 읽기 규칙이 없는 설정에서 재지정 뒤
    /// 규칙·이벤트가 하나라도 늘면 실패. 다른 항목(시간 제한·asyncRewake·남의 훅·키 순서)은 그대로, 쓰기는 원자적·백업은 처음 한 번
    #[test]
    fn repoint_only_swaps_the_path_of_our_commands() {
        let old = "/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let before = json!({
            "model": "opus",
            "hooks": {
                "Stop": [
                    {"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]},
                    {"hooks": [{"type": "command", "command": format!("\"{old}\" hook"), "timeout": 7}]},
                    {"matcher": "", "hooks": [{"type": "command", "command": format!("\"{old}\" wake"), "asyncRewake": true}]}
                ]
            },
            "permissions": {"allow": ["Bash(git status:*)"]}
        });
        let path = temp_settings("repoint-minimal", Some(before.clone()));
        let backup = path.with_file_name("settings.json.ai-inbox-backup");
        std::fs::write(&backup, "earlier backup").unwrap();
        assert_eq!(repoint_at(&path, new, |_| false), Ok(true));
        let after = read_json(&path);
        // 기대값 = 원본에서 우리 명령의 경로 글자만 바뀐 것
        let expected: Value = serde_json::from_str(&serde_json::to_string(&before).unwrap().replace(old, new)).unwrap();
        assert_eq!(after, expected, "경로 말고 바뀐 것이 있다");
        assert_eq!(serde_json::to_string(&after).unwrap(), serde_json::to_string(&expected).unwrap(), "키 순서까지 그대로");
        assert!(after["permissions"]["allow"].as_array().unwrap().iter().all(|r| !r.as_str().unwrap().starts_with("Read(")), "지운 읽기 규칙이 되살아났다");
        assert_eq!(after["hooks"].as_object().unwrap().len(), 1, "지운 훅 이벤트가 되살아났다");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "earlier backup", "백업은 처음 한 번만");
        // 남은 임시 파일이 없다(임시 파일 → rename)
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Windows 옛 제거기가 실패해(실행 중 프로세스 등) 옛 설치 폴더의 실행 파일이 남아도, 그 파일은 **같은 상위 폴더의 옛 이름 설치**라
    /// 훅을 지금 실행 파일로 옮긴다(안 그러면 옛 판 실행 파일이 훅을 계속 받는다). 다른 곳의 살아 있는 사본은 여전히 건드리지 않는다
    #[test]
    fn repoint_moves_hooks_off_a_leftover_legacy_install() {
        assert!(legacy_sibling_on("C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe", "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe", true));
        assert!(legacy_sibling_on(r"c:\users\me\appdata\local\ai inbox\AI-INBOX.EXE", "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe", true), "Windows 는 대소문자·구분자 무시");
        assert!(!legacy_sibling_on("C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe", "C:/Program Files/Conoti AI/ai-inbox.exe", true), "다른 상위 폴더");
        assert!(!legacy_sibling_on("/Applications/AI Inbox.app/Contents/MacOS/ai-inbox", "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox", false), "macOS 의 옛 앱은 사용자가 둔 것 — 그대로");
        assert!(!legacy_sibling_on("C:/Tools/ai-inbox.exe", "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe", true), "옛 이름 폴더가 아니다");
        assert!(!legacy_sibling_on("C:/x/AI Inbox/ai-inbox.exe", "C:/x/AI Inbox/ai-inbox.exe", true), "지금 실행 파일이 새 이름 설치가 아니다");
        let old = "C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe";
        let new = "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe";
        let path = temp_settings("repoint-leftover", Some(with_hook(&format!("\"{old}\" hook"))));
        let leftover = |p: &str| p == old;
        assert_eq!(repoint_at_on(&path, new, leftover, true), Ok(true), "남은 옛 설치 실행 파일 때문에 옮기지 않았다");
        assert_eq!(our_commands(&read_json(&path)["hooks"]["Stop"], "hook"), vec![format!("\"{new}\" hook")]);
        // 다른 곳의 살아 있는 사본을 가리키면 그대로
        let other = temp_settings("repoint-other", Some(with_hook("\"C:/Tools/ai-inbox.exe\" hook")));
        assert_eq!(repoint_at_on(&other, new, |_| true, true), Ok(false));
        for p in [&path, &other] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    /// 설치(사용자가 누름)는 허용 확인 훅을 PermissionRequest 에 **한 번만** 더하고(모든 도구 · 제한 시간 12시간+), 남의 PermissionRequest 훅은 그대로.
    /// 제거는 우리 것만 빼고, 우리가 비운 이벤트만 지운다
    #[test]
    fn install_adds_the_permit_hook_once_and_uninstall_removes_only_ours() {
        let exe = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let theirs = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "/opt/tools/approve-ls.sh"}]});
        let path = temp_settings("permit", Some(json!({"model": "opus", "hooks": {"PermissionRequest": [theirs.clone()]}})));
        for _ in 0..2 {
            let loaded = read_settings(&path).unwrap();
            write_ours(&path, &loaded, exe).unwrap();
        }
        let v = read_json(&path);
        let groups = v["hooks"][PERMIT_EVENT].as_array().unwrap();
        assert_eq!(groups.len(), 2, "남의 훅 + 우리 것 하나(두 번 설치해도 하나)");
        assert_eq!(groups[0], theirs);
        assert_eq!(our_commands(&v["hooks"][PERMIT_EVENT], "permit"), vec![format!("\"{exe}\" permit")]);
        assert!(groups[1].get("matcher").is_none(), "모든 확인 창");
        assert_eq!(groups[1]["hooks"][0]["timeout"], json!(PERMIT_TIMEOUT));
        assert!(PERMIT_TIMEOUT > crate::prompt::WAIT_MANUAL_MAX as u64, "훅이 스스로 정한 대기가 먼저 끝난다");
        assert!(v["hooks"][PERMIT_EVENT].to_string().find("updatedPermissions").is_none());
        // 제거 — 남의 것은 남는다
        let mut s = v.clone();
        assert!(strip_ours(&mut s).unwrap());
        assert_eq!(s["hooks"][PERMIT_EVENT], json!([theirs]));
        // 남의 것이 없었으면 우리가 비운 이벤트는 지운다
        let only = temp_settings("permit-only", Some(json!({"model": "opus"})));
        let loaded = read_settings(&only).unwrap();
        write_ours(&only, &loaded, exe).unwrap();
        let mut s = read_json(&only);
        assert!(s["hooks"].get(PERMIT_EVENT).is_some());
        strip_ours(&mut s).unwrap();
        assert!(s["hooks"].get(PERMIT_EVENT).is_none());
        assert_eq!(our_kind(&format!("\"{exe}\" permit")), Some("permit"));
        assert_eq!(our_kind("\"/opt/x/ai-inbox\" permit --all"), None, "꼬리가 붙으면 우리 것이 아니다");
        for p in [&path, &only] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    /// 0.14.0 — 허용 확인 훅 자동 맞추기: permit 한 줄만 지금 꼴로(옛 경로·옛 제한 시간·중복 정리), 남의 훅·우리 다른 훅은 그대로,
    /// 훅 미설치면 아무것도 안 함, 이미 맞으면 쓰지 않음(백업도 처음 한 번만 — 기존 규칙)
    #[test]
    fn install_permit_only_touches_our_permit_line() {
        let exe = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let old = "/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let theirs = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "/opt/tools/approve-ls.sh"}]});
        let path = temp_settings("permit-auto", Some(json!({"model": "opus", "hooks": {"PermissionRequest": [theirs.clone()]}})));
        let loaded = read_settings(&path).unwrap();
        write_ours(&path, &loaded, exe).unwrap();
        let st = status_of(&path, exe, false).unwrap();
        assert!(!st.permit_missing && !st.permit_outdated && !permit_needs_update(&st), "방금 설치 — 맞출 것 없음");
        assert!(!install_permit_at(&path, exe).unwrap(), "이미 맞으면 쓰지 않는다");
        // 옛 꼴: 제한 시간 600 + 옛 경로 permit 한 줄이 더 있음
        let mut v = read_json(&path);
        v["hooks"][PERMIT_EVENT][1]["hooks"][0]["timeout"] = json!(600);
        v["hooks"][PERMIT_EVENT].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": format!("\"{old}\" permit"), "timeout": 600}]}));
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let st = status_of(&path, exe, false).unwrap();
        assert!(st.permit_outdated && !st.permit_missing && permit_needs_update(&st));
        let hooks_before = read_json(&path)["hooks"]["Stop"].clone();
        assert!(install_permit_at(&path, exe).unwrap());
        let after = read_json(&path);
        assert_eq!(after["hooks"][PERMIT_EVENT][0], theirs, "남의 훅은 그대로");
        assert_eq!(our_commands(&after["hooks"][PERMIT_EVENT], "permit"), vec![format!("\"{exe}\" permit")], "우리 permit 은 지금 경로 하나");
        assert_eq!(after["hooks"][PERMIT_EVENT][1]["hooks"][0]["timeout"], json!(PERMIT_TIMEOUT));
        assert_eq!(after["hooks"]["Stop"], hooks_before, "우리 다른 훅은 그대로");
        assert!(!permit_needs_update(&status_of(&path, exe, false).unwrap()));
        // permit 이 아예 빠졌어도(사람이 지움) 동의한 사람에게는 다시 넣는다 — 상태는 missing
        let mut v = read_json(&path);
        v["hooks"].as_object_mut().unwrap().remove(PERMIT_EVENT);
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        assert!(status_of(&path, exe, false).unwrap().permit_missing);
        assert!(install_permit_at(&path, exe).unwrap());
        assert!(!permit_needs_update(&status_of(&path, exe, false).unwrap()));
        // 훅 미설치면 묻지도 더하지도 않는다
        let none = temp_settings("permit-auto-none", Some(json!({"model": "opus"})));
        assert!(!install_permit_at(&none, exe).unwrap());
        assert_eq!(read_json(&none), json!({"model": "opus"}));
        assert!(!permit_needs_update(&status_of(&none, exe, false).unwrap()));
        assert!(!none.with_file_name("settings.json.ai-inbox-backup").exists(), "쓰지 않았으니 백업도 없다");
        for p in [&path, &none] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn permit_auto_consent_is_three_valued() {
        let c = meta_db();
        assert_eq!(permit_auto(&c), None, "저장값 없음");
        assert!(permit_auto_on(&c), "저장값 없음 = 기본 켬(0.14.0)");
        crate::db::set_meta(&c, &format!("setting.{PERMIT_AUTO}"), "1").unwrap();
        assert_eq!(permit_auto(&c), Some(true));
        assert!(permit_auto_on(&c));
        crate::db::set_meta(&c, &format!("setting.{PERMIT_AUTO}"), "0").unwrap();
        assert_eq!(permit_auto(&c), Some(false), "끔 — 다시 묻지 않는다");
        assert!(!permit_auto_on(&c), "사용자가 끈 값은 기본으로 덮어쓰지 않는다");
    }

    /// 앱 시작 때 permit 맞추기 — 저장값 없음(기본 켬)·켬이면 우리 훅이 설치돼 있고 빠졌거나 옛 꼴일 때만 쓴다. 끔이면 상태도 보지 않는다.
    /// 훅 미설치(우리 훅 0개)면 쓰지 않는다. 저장값 없이 맞췄을 때만 알림 표시를 남긴다(사용자가 켠 경우엔 남기지 않는다)
    #[test]
    fn permit_startup_default_on_respects_stored_off_and_marks_notice() {
        use std::cell::Cell;
        let st = |installed: bool, missing: bool| HookStatus {
            settings_path: String::new(),
            installed_events: if installed { vec!["Stop".into()] } else { vec![] },
            missing_events: vec![],
            wake_missing: vec![],
            stale_command: None,
            read_missing: false,
            permit_missing: missing,
            permit_outdated: false,
            command: String::new(),
            skill: None,
            image: None,
        };
        let run = |c: &rusqlite::Connection, installed: bool, missing: bool| {
            let (looked, wrote) = (Cell::new(false), Cell::new(false));
            let changed = permit_startup_with(
                c,
                || {
                    looked.set(true);
                    Ok(st(installed, missing))
                },
                || {
                    wrote.set(true);
                    Ok(true)
                },
            );
            (changed, looked.get(), wrote.get())
        };
        // 저장값 없음 — 기본 켬: 맞추고 알림 표시
        let c = meta_db();
        assert_eq!(run(&c, true, true), (true, true, true));
        assert!(crate::db::get_meta(&c, PERMIT_NOTICE).is_some(), "기본으로 맞췄으면 화면이 한 번 알린다");
        assert_eq!(permit_auto(&c), None, "저장값은 만들지 않는다");
        // 훅 미설치·이미 맞음이면 쓰지 않는다
        let c = meta_db();
        assert_eq!(run(&c, false, true), (false, true, false), "훅 미설치 — 묻지도 더하지도 않는다");
        assert_eq!(run(&c, true, false), (false, true, false), "이미 맞음 — 그대로");
        assert!(crate::db::get_meta(&c, PERMIT_NOTICE).is_none());
        // 있던 줄을 사용자가 손으로 지움(본 적 있음 → 빠짐) — 다시 넣지 않는다 · 옛 꼴은 그대로 맞춘다
        let c = meta_db();
        assert_eq!(run(&c, true, false), (false, true, false), "있음 — 본 것으로 적는다");
        assert_eq!(crate::db::get_meta(&c, PERMIT_SEEN).as_deref(), Some("1"));
        assert_eq!(run(&c, true, true), (false, true, false), "본 뒤에 빠짐 = 사용자가 지움 — 다시 넣지 않는다");
        // 사용자가 켬 — 맞추되 알림 표시는 없다
        let c = meta_db();
        crate::db::set_meta(&c, &format!("setting.{PERMIT_AUTO}"), "1").unwrap();
        assert_eq!(run(&c, true, true), (true, true, true));
        assert!(crate::db::get_meta(&c, PERMIT_NOTICE).is_none());
        // 사용자가 끔 — 상태도 보지 않는다
        let c = meta_db();
        crate::db::set_meta(&c, &format!("setting.{PERMIT_AUTO}"), "0").unwrap();
        assert_eq!(run(&c, true, true), (false, false, false));
    }

    /// 0.12.1 — 앱을 지울 때(사용자가 연 Windows 제거기 → `uninstall-own-hooks`) 훅 설치로 생긴 11줄(hook 6 · wake 4 · permit 1)과
    /// 읽기 허용 규칙을 뺀다. 다른 도구의 훅·설정·키 순서는 그대로, 우리가 비운 그룹·이벤트만 지우고, 백업은 처음 것 그대로.
    /// 두 번째는 아무것도 쓰지 않는다. Windows 경로 꼴(백슬래시·대소문자)로 적힌 지금 실행 파일 줄도 같은 줄이다
    #[test]
    fn uninstall_own_removes_every_line_of_this_install_and_nothing_else() {
        let cases = [
            (true, "C:/Users/홍길동/AppData/Local/Conoti AI/ai-inbox.exe", r"C:\USERS\홍길동\AppData\Local\CONOTI AI\ai-inbox.exe"),
            (false, "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox", "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"),
        ];
        for (n, (windows, exe, written_as)) in cases.into_iter().enumerate() {
            let theirs = json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "/opt/tools/guard.sh"}]});
            let path = temp_settings(&format!("own-{n}"), Some(json!({"model": "opus", "hooks": {"PreToolUse": [theirs.clone()]}})));
            let loaded = read_settings(&path).unwrap();
            write_ours(&path, &loaded, written_as).unwrap();
            let mut v = read_json(&path);
            v["hooks"]["Stop"].as_array_mut().unwrap().insert(0, json!({"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]}));
            // 남의 허용 규칙 하나 + 설치가 넣은 우리 규칙 + 예전 데이터 폴더 꼴의 우리 규칙
            let mut allow = vec![json!("Bash(git status:*)")];
            allow.extend(v["permissions"]["allow"].as_array().cloned().unwrap_or_default());
            allow.push(json!(format!("Read(//x/{}/attachments/**)", paths::IDENTIFIER)));
            v["permissions"]["allow"] = json!(allow);
            std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
            let backup = path.with_file_name("settings.json.ai-inbox-backup");
            let first_backup = std::fs::read(&backup).expect("설치가 남긴 백업");
            assert_eq!(lines_on(&path, exe, windows), 11, "훅 설치 줄 수");
            let keys_before: Vec<String> = read_json(&path).as_object().unwrap().keys().cloned().collect();

            assert_eq!(uninstall_own_at_on(&path, exe, |p| path_key_on(p, windows) == path_key_on(exe, windows), windows), Ok(true));
            let after = read_json(&path);
            assert!(!has_ours(&after), "우리 줄이 남았다: {after}");
            assert_eq!(after["model"], "opus");
            assert_eq!(after["hooks"]["PreToolUse"], json!([theirs]), "남의 PreToolUse 훅 그대로(우리 wake 그룹만 빠짐)");
            assert_eq!(after["hooks"]["Stop"], json!([{"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]}]));
            for ev in EVENTS.iter().chain(WAKE_EVENTS).chain([&PERMIT_EVENT]) {
                if !["Stop", "PreToolUse"].contains(ev) {
                    assert!(after["hooks"].get(*ev).is_none(), "우리가 비운 이벤트 {ev} 는 지운다");
                }
            }
            assert_eq!(allow_of(&path), vec!["Bash(git status:*)".to_string()], "우리 읽기 규칙만 빠짐");
            let keys_after: Vec<String> = after.as_object().unwrap().keys().cloned().collect();
            assert_eq!(keys_after, keys_before, "키 순서 그대로");
            assert_eq!(std::fs::read(&backup).unwrap(), first_backup, "백업은 처음 것 그대로");
            // 두 번째 — 바꿀 것이 없으면 쓰지 않는다
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(uninstall_own_at_on(&path, exe, |_| true, windows), Ok(false));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
        // 설정 파일이 없으면 만들지 않는다
        let none = temp_settings("own-none", None);
        assert_eq!(uninstall_own_at_on(&none, "/x/ai-inbox", |_| true, false), Ok(false));
        assert!(!none.exists());
        let _ = std::fs::remove_dir_all(none.parent().unwrap());
    }

    /// 0.12.1 — 제거 때 빼는 것은 "이 설치본 + 이미 쓸 수 없는 대상"뿐: 사라진 옛 경로·Windows 옛 이름 설치 찌꺼기를 가리키는 줄은 함께 빼고,
    /// 다른 위치의 **살아 있는** 사본을 가리키는 줄은 남긴다(그 사본이 같은 데이터 폴더를 쓰므로 읽기 규칙도 남긴다)
    #[test]
    fn uninstall_own_leaves_lines_of_another_live_copy() {
        let exe = "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe";
        let legacy = "C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe";
        let gone = "C:/Old/ai-inbox.exe";
        let other = "D:/Portable/Conoti AI/ai-inbox.exe";
        let path = temp_settings("own-other", Some(json!({"model": "opus"})));
        let loaded = read_settings(&path).unwrap();
        write_ours(&path, &loaded, exe).unwrap();
        let mut v = read_json(&path);
        v["hooks"]["Notification"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": hook_command_of(legacy)}]}));
        v["hooks"]["SessionEnd"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": hook_command_of(gone)}]}));
        v["hooks"]["Stop"].as_array_mut().unwrap().push(json!({"hooks": [{"type": "command", "command": hook_command_of(other)}]}));
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let rules = allow_of(&path);
        // 옛 이름 설치 찌꺼기는 파일이 있어도 쓸 수 없는 대상(M2 와 같은 기준)
        let live = |p: &str| [exe, legacy, other].iter().any(|x| path_key_on(p, true) == path_key_on(x, true));
        assert_eq!(uninstall_own_at_on(&path, exe, live, true), Ok(true));
        assert_eq!((lines_on(&path, exe, true), lines_on(&path, legacy, true), lines_on(&path, gone, true), lines_on(&path, other, true)), (0, 0, 0, 1));
        assert_eq!(allow_of(&path), rules, "살아 있는 사본이 남아 읽기 규칙도 남긴다");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// M2 규칙 유지: 개명 이행의 경로 바꾸기는 허용 확인 훅을 **더하지 않는다**(설치를 누른 사람만) — 이미 있으면 경로만 바꾼다
    #[test]
    fn repoint_never_adds_the_permit_hook_but_moves_an_existing_one() {
        let old = "/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let path = temp_settings("repoint-permit-none", Some(with_hook(&format!("\"{old}\" hook"))));
        assert_eq!(repoint_at(&path, new, |_| false), Ok(true));
        assert!(read_json(&path)["hooks"].get(PERMIT_EVENT).is_none(), "이행이 허용 확인 훅을 더했다");
        let mut v = with_hook(&format!("\"{old}\" hook"));
        v["hooks"][PERMIT_EVENT] = json!([{"hooks": [{"type": "command", "command": format!("\"{old}\" permit"), "timeout": 99}]}]);
        let path2 = temp_settings("repoint-permit-move", Some(v));
        assert_eq!(repoint_at(&path2, new, |_| false), Ok(true));
        let after = read_json(&path2);
        assert_eq!(our_commands(&after["hooks"][PERMIT_EVENT], "permit"), vec![format!("\"{new}\" permit")]);
        assert_eq!(after["hooks"][PERMIT_EVENT][0]["hooks"][0]["timeout"], json!(99), "다른 칸은 그대로");
        for p in [&path, &path2] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    /// 0.10.1 이 "훅 설치"로 남기는 설정 — hook 6줄 + wake 4줄(허용 확인 훅은 그 판에 없다). 남의 훅·설정 하나씩
    fn settings_0101(path: &Path, old: &str) {
        std::fs::write(path, serde_json::to_string_pretty(&json!({"model": "opus"})).unwrap()).unwrap();
        let loaded = read_settings(path).unwrap();
        write_ours(path, &loaded, old).unwrap();
        let mut v = read_json(path);
        v["hooks"].as_object_mut().unwrap().remove(PERMIT_EVENT);
        v["hooks"]["Stop"].as_array_mut().unwrap().insert(0, json!({"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}]}));
        std::fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }

    /// 설정 안 우리 명령 가운데 `exe` 를 가리키는 줄 수(Windows 는 대소문자·구분자 무시)
    fn lines_on(path: &Path, exe: &str, windows: bool) -> usize {
        let v = read_json(path);
        let hooks = v["hooks"].as_object().unwrap();
        hooks
            .values()
            .flat_map(|g| KINDS.into_iter().flat_map(move |k| our_commands(g, k)))
            .filter(|c| command_exe(c).is_some_and(|t| path_key_on(t, windows) == path_key_on(exe, windows)))
            .count()
    }

    /// Windows 경로 꼴 — 백슬래시·공백·한글 사용자 폴더·확장 길이 머리(`\\?\C:`)·대소문자. 훅에 쓰는 꼴과 비교 꼴이 플랫폼 인자로 갈린다
    #[test]
    fn windows_path_forms_are_written_and_compared_alike() {
        let raw = r"C:\Users\홍길동\AppData\Local\Conoti AI\ai-inbox.exe";
        let written = "C:/Users/홍길동/AppData/Local/Conoti AI/ai-inbox.exe";
        assert_eq!(exe_string_on(raw, true), written);
        assert_eq!(exe_string_on(&format!(r"\\?\{raw}"), true), written, "확장 길이 머리는 뗀다");
        assert_eq!(exe_string_on(r"\\?\UNC\srv\share\ai-inbox.exe", true), "//?/UNC/srv/share/ai-inbox.exe", "드라이브 문자 경로만 뗀다");
        assert_eq!(exe_string_on(r"/Users/me/a\b/ai-inbox", false), r"/Users/me/a\b/ai-inbox", "macOS 의 \\ 는 경로 문자");
        let key = path_key_on(written, true);
        for same in [raw.to_string(), format!(r"\\?\{raw}"), raw.to_uppercase(), format!(" {written} ")] {
            assert_eq!(path_key_on(&same, true), key, "{same}");
        }
        assert_ne!(path_key_on("/Applications/Conoti AI.app/Contents/MacOS/AI-INBOX", false), path_key_on("/Applications/Conoti AI.app/Contents/MacOS/ai-inbox", false));
        let now = format!("\"{written}\" wake");
        assert!(same_command_on(&format!("\"\\\\?\\{raw}\" wake"), &now, true));
        assert!(same_command_on(&format!("\"{}\" wake", raw.to_lowercase()), &now, true));
        assert!(!same_command_on(&format!("\"{raw}\" hook"), &now, true), "종류가 다르면 다른 명령");
        assert!(legacy_sibling_on(r"\\?\C:\Users\홍길동\AppData\Local\AI Inbox\ai-inbox.exe", written, true));
        assert!(legacy_sibling_on(r"C:\USERS\홍길동\APPDATA\LOCAL\AI INBOX\AI-INBOX.EXE", raw, true));
        assert!(!legacy_sibling_on(r"C:\Users\김철수\AppData\Local\AI Inbox\ai-inbox.exe", written, true), "다른 사용자 폴더");
        assert_eq!(target_of(&format!(r"\\?\{raw}"), written, true, |_| false), Target::Current, "지금 실행 파일은 파일 확인 없이 지금 것");
        assert_eq!(target_of("C:/Tools/ai-inbox.exe", written, true, |_| true), Target::Other);
        assert_eq!(target_of("C:/Tools/ai-inbox.exe", written, true, |_| false), Target::Dead);
    }

    /// 0.12.0 Windows 점검(훅 경로 이행) 재현: 0.10.1 훅 10줄(옛 경로) + 0.12.0 에서 한 번 설치해 남은 허용 확인 훅 1줄(새 경로 — 0.10.1 의 "훅 설치"는
    /// `permit` 을 몰라 지우지 않는다). 전에는 새 경로 한 줄이 "살아 있는 대상"이라 옛 경로 10줄을 하나도 안 옮겼다(stale_command·wake_missing).
    /// 이제 옛 경로만 새 경로로 — 11줄이 모두 새 경로, 상태 점검이 깨끗하다. 같은 판정을 macOS 경로 꼴로도 본다
    #[test]
    fn repoint_moves_old_lines_even_when_a_new_path_line_is_already_there() {
        let cases = [
            (true, "C:/Users/홍길동/AppData/Local/AI Inbox/ai-inbox.exe", "C:/Users/홍길동/AppData/Local/Conoti AI/ai-inbox.exe"),
            (false, "/Applications/AI Inbox.app/Contents/MacOS/ai-inbox", "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"),
        ];
        for (n, (windows, old, new)) in cases.into_iter().enumerate() {
            let path = temp_settings(&format!("b5-{n}"), None);
            settings_0101(&path, old);
            let mut v = read_json(&path);
            v["hooks"][PERMIT_EVENT] = json!([{"hooks": [{"type": "command", "command": permit_command_of(new), "timeout": PERMIT_TIMEOUT}]}]);
            std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
            assert_eq!((lines_on(&path, old, windows), lines_on(&path, new, windows)), (10, 1));
            let before = status_of(&path, new, windows).unwrap();
            assert_eq!(before.stale_command.as_deref(), Some(hook_command_of(old).as_str()), "점검에서 본 상태");
            assert_eq!(before.wake_missing.len(), WAKE_EVENTS.len());
            // 옛 설치는 지워졌다(옛 제거기 성공) — 지금 실행 파일만 있다
            let gone = |p: &str| p == new;
            assert_eq!(repoint_at_on(&path, new, gone, windows), Ok(true), "새 경로 한 줄 때문에 옛 경로를 안 옮겼다");
            assert_eq!((lines_on(&path, old, windows), lines_on(&path, new, windows)), (0, 11));
            let after = status_of(&path, new, windows).unwrap();
            assert!(after.stale_command.is_none() && after.wake_missing.is_empty() && after.missing_events.is_empty() && !after.permit_missing);
            let v = read_json(&path);
            assert_eq!(v["model"], "opus");
            assert!(v["hooks"]["Stop"].to_string().contains("/opt/tools/other-hook.sh"), "남의 훅은 그대로");
            // 다시 돌려도 바꿀 것이 없다(파일을 쓰지 않는다)
            let text = std::fs::read_to_string(&path).unwrap();
            assert_eq!(repoint_at_on(&path, new, gone, windows), Ok(false));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            // 1회용 표식에 기대지 않는다 — 한 번 옮긴 뒤 옛 판에서 훅을 다시 설치해 옛 경로로 돌아가도 다음 실행이 또 옮긴다
            settings_0101(&path, old);
            assert_eq!(repoint_at_on(&path, new, gone, windows), Ok(true));
            assert_eq!((lines_on(&path, old, windows), lines_on(&path, new, windows)), (0, 10), "없던 허용 확인 훅을 더하지 않는다");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// 옛 제거기가 실패해 옛 실행 파일이 남은 Windows · 설정에 백슬래시 꼴로 적힌 옛 경로(손으로 고친 설정) — 둘 다 옮긴다
    #[test]
    fn repoint_handles_a_leftover_legacy_exe_and_backslash_paths_on_windows() {
        let old_bs = r"C:\Users\홍길동\AppData\Local\AI Inbox\ai-inbox.exe";
        let old = "C:/Users/홍길동/AppData/Local/AI Inbox/ai-inbox.exe";
        let new = "C:/Users/홍길동/AppData/Local/Conoti AI/ai-inbox.exe";
        let path = temp_settings("b5-leftover", None);
        settings_0101(&path, old_bs);
        let mut v = read_json(&path);
        v["hooks"][PERMIT_EVENT] = json!([{"hooks": [{"type": "command", "command": permit_command_of(new)}]}]);
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        assert_eq!(lines_on(&path, old, true), 10, "백슬래시 꼴도 같은 경로");
        let leftover = |p: &str| p == new || path_key_on(p, true) == path_key_on(old, true);
        assert_eq!(repoint_at_on(&path, new, leftover, true), Ok(true));
        assert_eq!((lines_on(&path, old, true), lines_on(&path, new, true)), (0, 11));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("AI Inbox"), "옛 경로가 남았다");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 다른 위치의 살아 있는 사본(사용자가 둔 앱)을 가리키는 줄이 하나라도 있으면, 사라진 경로가 섞여 있어도 손대지 않는다(설정 화면 안내 그대로)
    #[test]
    fn repoint_leaves_everything_when_another_live_copy_is_in_use() {
        let old = "C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe";
        let other = "D:/Portable/Conoti AI/ai-inbox.exe";
        let new = "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe";
        let path = temp_settings("b5-other", None);
        settings_0101(&path, old);
        let mut v = read_json(&path);
        v["hooks"][PERMIT_EVENT] = json!([{"hooks": [{"type": "command", "command": permit_command_of(other)}]}]);
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(repoint_at_on(&path, new, |p| p == new || p == other, true), Ok(false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 같은 이벤트에 사라진 경로의 줄과 지금 실행 파일의 같은 줄이 함께 있으면(섞인 설정) 옮기는 대신 사라진 쪽만 뺀다 — 같은 훅이 두 번 돌지 않게.
    /// 우리가 비운 그룹만 지우고, 남의 훅이 같이 든 그룹·원래 빈 그룹은 그대로
    #[test]
    fn repoint_drops_a_dead_duplicate_instead_of_doubling_the_hook() {
        let old = "/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new = "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let v = json!({"hooks": {
            "Stop": [
                {"hooks": [{"type": "command", "command": hook_command_of(old), "timeout": 5}]},
                {"hooks": [{"type": "command", "command": hook_command_of(new), "timeout": 5}]},
                {"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}, {"type": "command", "command": wake_command_of(old), "asyncRewake": true}]},
                {"matcher": "Bash", "hooks": []}
            ],
            "SessionEnd": [ {"hooks": [{"type": "command", "command": hook_command_of(old), "timeout": 5}]} ]
        }});
        let path = temp_settings("b5-dup", Some(v));
        assert_eq!(repoint_at_on(&path, new, |p| p == new, false), Ok(true));
        let after = read_json(&path);
        assert_eq!(
            after["hooks"]["Stop"],
            json!([
                {"hooks": [{"type": "command", "command": hook_command_of(new), "timeout": 5}]},
                {"hooks": [{"type": "command", "command": "/opt/tools/other-hook.sh"}, {"type": "command", "command": wake_command_of(new), "asyncRewake": true}]},
                {"matcher": "Bash", "hooks": []}
            ])
        );
        assert_eq!(our_commands(&after["hooks"]["SessionEnd"], "hook"), vec![hook_command_of(new)], "다른 이벤트는 옮긴다");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 앱 시작의 M2 는 쓰지 못했을 때만 기다렸다 다시 — 성공(옮김·할 일 없음)이면 한 번으로 끝, 모두 실패하면 마지막 오류
    #[test]
    fn repoint_retrying_waits_only_after_an_error() {
        let run = |tries: u32, plan: Vec<Result<bool, String>>| {
            let mut plan = plan.into_iter();
            let (mut calls, mut waits) = (0, 0);
            let r = repoint_retrying(
                tries,
                || {
                    calls += 1;
                    plan.next().unwrap()
                },
                || waits += 1,
            );
            (r, calls, waits)
        };
        assert_eq!(run(3, vec![Ok(false)]), (Ok(false), 1, 0));
        assert_eq!(run(3, vec![Ok(true)]), (Ok(true), 1, 0));
        assert_eq!(run(3, vec![Err("바뀜".into()), Err("바뀜".into()), Ok(true)]), (Ok(true), 3, 2));
        assert_eq!(run(2, vec![Err("a".into()), Err("b".into())]), (Err("b".into()), 2, 1));
        assert_eq!(run(1, vec![Err("a".into())]), (Err("a".into()), 1, 0));
    }

    #[test]
    fn non_array_event_is_error() {
        let mut s = json!({"hooks": {"Stop": {"oops": true}}});
        assert!(strip_ours(&mut s).is_ok());
        let mut s2 = json!({"hooks": "x"});
        assert!(strip_ours(&mut s2).is_err());
    }
}
