//! 개명(AI Inbox → Conoti AI) 이행 — 기존 설치본이 새 이름으로 넘어올 때 고치는 것들.
//!
//! - **M1 자동 시작 항목**: 항목 이름이 productName 이라(macOS `~/Library/LaunchAgents/<이름>.plist`, Windows `HKCU\…\Run` 값) 이름이
//!   바뀌면 설정의 켜기/끄기는 새 이름만 보고 옛 항목은 끌 수도 없게 된다. 옛 이름 항목이 **우리 것**(실행 파일 이름 `ai-inbox(.exe)`)이면
//!   새 이름으로 켜고(자동 시작 플러그인 — 지금 실행 파일) 옛 것을 지운다. 새 이름 항목이 사라진 경로를 가리키면 지금 경로로 다시 켠다.
//!   **사용자가 꺼 둔 옛 항목은 새 이름으로 켜지 않고 옛 것만 지운다**(0.12.1 — 0.12.0 Windows 재점검): Windows 는 작업 관리자·설정 앱의
//!   시작 프로그램 승인 값(`StartupApproved\Run` 첫 바이트 홀수 또는 끈 시각 — [`approved`]), macOS 는 plist 의 `Disabled` 또는
//!   시스템 설정 → 로그인 항목에서 백그라운드 허용을 끔(`rename_mac.rs` — [`mac_off`]). 새 이름 항목을 지금 경로로 다시 쓸 때도 꺼 둔
//!   상태는 그대로 둔다(Windows 는 승인 값을 되돌리고, macOS 는 다시 쓰지 않는다). 레지스트리는 [`WinRegistry`] 로 읽고 쓰고(실제는 winreg 로
//!   UTF-16 그대로 — `rename_win.rs`, 한글 경로 · 시험은 가짜) 판정·순서는 [`migrate_autostart_win`] 한 곳. 매 실행(가볍고 멱등).
//! - **M2 훅 경로**: `install::repoint_if_missing` — 우리 훅 가운데 쓸 수 없는 실행 파일(사라짐 · Windows 옛 이름 설치 찌꺼기)을 가리키는
//!   명령만 지금 실행 파일로(표식 없이 지금 설정만 보고 — 매 실행, 쓰지 못하면 몇 초 뒤 다시). Windows 는 설치기도 설치 끝에 같은 함수를
//!   부른다(`ai-inbox repoint-hooks` — `windows/hooks.nsh`, 앱이 다시 뜨지 않는 설치에서도 훅이 바로 새 경로로).
//! - **M3 채널 등록**: `~/.claude.json` 의 `mcpServers["ai-inbox"]` 명령을 쓸 수 없으면(사라진 경로 · Windows 에서 옛 제거기가 실패해 남은
//!   옛 이름 설치 — M2 와 같은 기준 `install::exe_usable`) 설정 화면에 다시 등록할 명령을 보인다.
//!   그 파일은 Claude Code 가 늘 고쳐 쓰는 사용자 설정이라 **고치지 않는다**.
//! - **M7 macOS 앱 폴더 이름**(`macos_bundle_rename`): 업데이터는 번들을 제자리에서 바꾸므로 기존 설치본은 폴더 이름이 `AI Inbox.app` 으로
//!   남는다. 새 판의 첫 실행에서 **한 번** `Conoti AI.app` 으로 바꾸고 새 경로로 다시 띄운다(도우미가 열기 전에 없던 앱 프로세스를 확인하고, 안 뜨면
//!   이름을 되돌려 옛 이름으로 다시 띄운다 — `relaunch_bundle`). 권한이 없거나 조건이 안 맞으면 조용히 그대로 쓰고(동작에는 영향 없음)
//!   업데이트 안내에 한 줄만 남긴다.
//!
//! 개발 빌드(debug)·진단 실행에서는 이행하지 않는다 — 개발 PC 의 실제 설치본 자동 시작·훅을 개발 바이너리로 옮기지 않게.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::brand::{LEGACY_PRODUCT, PRODUCT};
use crate::{install, paths};

/// 매 실행 이행을 건너뛰나(개발 빌드·데이터 폴더를 바꾼 진단 실행)
fn skip_migrations() -> bool {
    cfg!(debug_assertions) || paths::has_data_dir_override()
}

/// 앱 시작 직후(백그라운드) — M2 훅 경로, M1 자동 시작 항목. 실패는 기록만 하고 다음 실행에 다시 본다
pub fn startup_fixes(app: &tauri::AppHandle) {
    if skip_migrations() {
        return;
    }
    // 설정 파일을 쓰지 못했으면(Claude Code 가 마침 고쳐 씀 · Windows 에서 다른 프로세스가 잠깐 쥠) 3초 간격으로 모두 세 번
    match install::repoint_retrying(3, install::repoint_if_missing, || std::thread::sleep(std::time::Duration::from_secs(3))) {
        Ok(true) => {
            eprintln!("[rename] 사라진 경로를 가리키던 훅을 지금 실행 파일로 다시 걸었다");
            // 쓴 직후의 변경은 새 훅을 부르지 않는다 — 수정 시각만 한 번 더(설정 화면의 "다시 설치"와 같다)
            std::thread::sleep(std::time::Duration::from_secs(2));
            install::rearm_after_write();
        }
        Ok(false) => {}
        Err(e) => eprintln!("[rename] 훅 경로 이행 실패: {}", crate::text::clip(&e, 120)),
    }
    let enable = || {
        use tauri_plugin_autostart::ManagerExt;
        app.autolaunch().enable().map_err(|e| e.to_string())
    };
    #[cfg(target_os = "macos")]
    let r = dirs::home_dir()
        .map(|h| migrate_autostart_mac(&h.join("Library").join("LaunchAgents"), |plist, text| mac_off(text, mac::legacy_status(plist)), enable));
    #[cfg(windows)]
    let r = Some(win::migrate_autostart(enable));
    #[cfg(not(any(target_os = "macos", windows)))]
    let r: Option<Result<Autostart, String>> = {
        let _ = enable;
        None
    };
    match r {
        Some(Ok(Autostart::Moved)) => eprintln!("[rename] 자동 시작 항목을 새 이름으로 옮겼다"),
        Some(Ok(Autostart::Repointed)) => eprintln!("[rename] 자동 시작 항목이 사라진 경로를 가리켜 지금 경로로 다시 켰다"),
        Some(Err(e)) => eprintln!("[rename] 자동 시작 항목 이행 실패: {}", crate::text::clip(&e, 120)),
        _ => {}
    }
}

// ── M1 자동 시작 항목 ─────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
pub enum Autostart {
    /// 바꿀 것 없음(꺼져 있거나 이미 새 이름·살아 있는 경로)
    Unchanged,
    /// 옛 이름 항목을 새 이름으로 옮겼다(사용자가 꺼 둔 항목은 새 이름으로 켜지 않고 옛 것만 지웠다)
    Moved,
    /// 새 이름 항목이 사라진 경로를 가리켜 지금 경로로 다시 켰다
    Repointed,
    /// 옛 이름 항목이 있지만 우리 실행 파일이 아니다(남의 "AI Inbox") — 건드리지 않는다
    NotOurs,
}

/// 실행 파일 이름이 우리 것(`ai-inbox`·`ai-inbox.exe`, Windows 는 대소문자 무시)인가
pub fn is_our_program(path: &str) -> bool {
    let name = path.trim().trim_matches('"').rsplit(['/', '\\']).next().unwrap_or("");
    install::BIN_NAMES.iter().any(|b| name == *b || (b.ends_with(".exe") && name.eq_ignore_ascii_case(b)))
}

/// LaunchAgent plist 의 실행 파일(ProgramArguments 첫 값). 자동 시작 플러그인(auto-launch 0.5)이 쓰는 꼴과 손으로 쓴 꼴 모두
pub fn plist_program(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"<key>ProgramArguments</key>\s*<array>\s*<string>([^<]*)</string>").ok()?;
    let raw = re.captures(text)?.get(1)?.as_str();
    Some(raw.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

/// macOS M1 — `dir` = `~/Library/LaunchAgents`. `user_off(plist 경로, 그 글)` = 사용자가 그 항목을 꺼 두었나(실제는 [`mac_off`] +
/// `rename_mac.rs` 의 로그인 항목 상태 — 시험은 가짜). `enable` = 자동 시작 플러그인으로 새 이름 항목을 지금 실행 파일로 켠다.
/// 꺼 둔 옛 항목은 새 이름으로 켜지 않고 옛 것만 지운다 — 새 이름 plist 는 로그인 항목에 **새 항목(허용됨)** 으로 잡혀 꺼 둔 선택이
/// 켜짐으로 바뀌었다(0.12.0 Windows 재점검에서 본 것과 같은 꼴). 꺼 둔 새 이름 항목은 사라진 경로를 가리켜도 다시 쓰지 않는다(다시 쓰면 같은 일)
pub fn migrate_autostart_mac(
    dir: &Path,
    user_off: impl Fn(&Path, &str) -> bool,
    enable: impl FnOnce() -> Result<(), String>,
) -> Result<Autostart, String> {
    let old = dir.join(format!("{LEGACY_PRODUCT}.plist"));
    let new = dir.join(format!("{PRODUCT}.plist"));
    if old.exists() {
        let text = std::fs::read_to_string(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        if !plist_program(&text).is_some_and(|p| is_our_program(&p)) {
            return Ok(Autostart::NotOurs);
        }
        if !user_off(&old, &text) {
            enable()?;
            if !new.exists() {
                return Err("새 이름 자동 시작 항목이 만들어지지 않았다 — 옛 항목을 남긴다".into());
            }
        }
        std::fs::remove_file(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        return Ok(Autostart::Moved);
    }
    if let Ok(text) = std::fs::read_to_string(&new) {
        if let Some(p) = plist_program(&text) {
            if is_our_program(&p) && !Path::new(&p).exists() && !user_off(&new, &text) {
                enable()?;
                return Ok(Autostart::Repointed);
            }
        }
    }
    Ok(Autostart::Unchanged)
}

/// `SMAppService.Status` 의 "승인 필요" — Apple 헤더: 사용자가 시스템 설정에서 허용을 거두면 이 값(레거시 plist 는 `statusForLegacyURL`)
pub const MAC_REQUIRES_APPROVAL: isize = 2;

/// macOS: 사용자가 꺼 둔 자동 시작 항목인가 — plist 의 `Disabled` 가 참(launchd 가 싣지 않는다)이거나, 시스템 설정 → 일반 → 로그인 항목에서
/// 백그라운드 허용을 껐다(`status` = 로그인 항목 상태 [`MAC_REQUIRES_APPROVAL`], macOS 13+). 상태를 모르면(macOS 12 이하 · 조회 실패)
/// plist 만 본다 — 그때 켜진 것으로 보는 것은 예전 그대로
pub fn mac_off(text: &str, status: Option<isize>) -> bool {
    plist_disabled(text) || status == Some(MAC_REQUIRES_APPROVAL)
}

/// plist 에 `<key>Disabled</key><true/>` 가 있나
pub fn plist_disabled(text: &str) -> bool {
    regex::Regex::new(r"<key>\s*Disabled\s*</key>\s*<true\s*/>").map(|re| re.is_match(text)).unwrap_or(false)
}

/// 로그인 항목 상태(ServiceManagement) — 이 PC(macOS)에서만 컴파일
#[cfg(target_os = "macos")]
#[path = "rename_mac.rs"]
pub(crate) mod mac;

/// Windows M1 판정(순수 함수 — 시험) — 레지스트리 `Run` 의 옛·새 값과 작업 관리자 시작 프로그램 승인(`StartupApproved\Run`, REG_BINARY) 값으로
#[derive(Debug, PartialEq, Eq)]
pub enum WinPlan {
    Nothing,
    /// 옛 값을 지운다. `enable_new` 면 새 이름 값을 지금 실행 파일로 켠다(사용자가 작업 관리자로 꺼 두었으면 켜지 않는다)
    Move { enable_new: bool },
    /// 새 이름 값이 사라진 경로를 가리킨다 — 지금 경로로 다시 쓴다. `keep_off` = 사용자가 작업 관리자로 꺼 둔 항목이라 다시 쓴 뒤에도
    /// 꺼 둔다(자동 시작 플러그인의 켜기가 승인 값을 "켬"으로 덮으므로 원래 값을 되돌린다 — 리뷰 M1)
    Repoint { keep_off: bool },
    NotOurs,
}

pub fn plan_win_autostart(
    old_run: Option<&str>,
    old_approved: Option<&[u8]>,
    new_run: Option<&str>,
    new_approved: Option<&[u8]>,
    exists: impl Fn(&str) -> bool,
) -> WinPlan {
    if let Some(old) = old_run {
        let Some(prog) = run_value_program(old) else { return WinPlan::NotOurs };
        if !is_our_program(&prog) {
            return WinPlan::NotOurs;
        }
        return WinPlan::Move { enable_new: approved(old_approved) };
    }
    match new_run.and_then(run_value_program) {
        Some(p) if is_our_program(&p) && !exists(&p) => WinPlan::Repoint { keep_off: !approved(new_approved) },
        _ => WinPlan::Nothing,
    }
}

/// 레지스트리 REG_SZ 값의 바이트(UTF-16LE, 끝 NUL)를 글로 — **엄격하게**: 홀수 길이·짝 없는 서로게이트면 None(판정하지 않는다).
/// reg.exe 출력은 콘솔 코드 페이지라 한글 경로가 깨졌다(리뷰 M1) — 값은 바이트 그대로 읽어 여기서 푼다
pub fn reg_sz(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut words: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    while words.last() == Some(&0) {
        words.pop();
    }
    String::from_utf16(&words).ok()
}

/// `Run` 값에서 실행 파일 경로 — auto-launch 는 따옴표 없이 `<경로> <인자…>` 로 쓴다(경로에 공백이 있을 수 있어 `.exe` 까지 자른다)
pub fn run_value_program(value: &str) -> Option<String> {
    let v = value.trim();
    if let Some(rest) = v.strip_prefix('"') {
        return rest.split_once('"').map(|(p, _)| p.to_string());
    }
    let lower = v.to_ascii_lowercase();
    let end = lower.find(".exe").map(|i| i + 4).unwrap_or(v.len());
    Some(v[..end].trim().to_string()).filter(|p| !p.is_empty())
}

/// 작업 관리자·설정 앱의 시작 프로그램 승인 값(`StartupApproved\Run`, REG_BINARY — 첫 바이트 `02`·`06` 켬 / `03`·`07` 끔, 끈 경우
/// 뒤 8바이트 = 끈 시각)이 "켬"인가. 값이 없으면 켬. **첫 바이트가 홀수이거나** 끈 시각(마지막 8바이트)이 0 이 아니면 끔.
/// auto-launch 0.5(자동 시작 플러그인)는 끈 시각만 보아, 시각 없이 `03 00 …` 으로 꺼진 항목을 켬으로 읽었고 이 판정도 그대로 따랐다 —
/// 0.12.0 Windows 재점검: 그렇게 꺼 둔 사용자가 올리면 첫 실행에 새 이름 값이 켜졌다(`Move { enable_new: true }`)
fn approved(bytes: Option<&[u8]>) -> bool {
    let Some(b) = bytes else { return true };
    if b.first().is_some_and(|x| x & 1 == 1) {
        return false;
    }
    !(b.len() >= 8 && b[b.len() - 8..].iter().any(|x| *x != 0))
}

/// Windows M1 이 레지스트리(HKCU)에서 읽고 쓰는 것 — 실제는 `rename_win.rs`(winreg, UTF-16 그대로), 시험은 메모리 가짜
pub trait WinRegistry {
    /// `Run` 값(REG_SZ) — 없으면 Ok(None). REG_SZ 가 아니거나 UTF-16 으로 풀 수 없으면 Err(그때는 판정하지 않는다)
    #[allow(clippy::result_unit_err)] // 실패의 까닭은 쓰지 않는다(읽지 못함 = 이행 안 함)
    fn run_value(&self, name: &str) -> Result<Option<String>, ()>;
    /// 시작 프로그램 승인 값(`StartupApproved\Run`)의 바이트 그대로 — 없으면 None
    fn approved_value(&self, name: &str) -> Option<Vec<u8>>;
    /// 승인 값을 이 바이트로 쓴다(REG_BINARY)
    fn set_approved(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// `Run` 값을 지운다(없으면 그대로 성공)
    fn delete_run(&mut self, name: &str) -> Result<(), String>;
    /// 승인 값을 지운다 — 실패는 넘긴다(`Run` 값이 없으면 남은 승인 값은 아무것도 시작하지 않는다)
    fn delete_approved(&mut self, name: &str);
}

/// Windows M1 — [`plan_win_autostart`] 대로 옮긴다. `enable` = 자동 시작 플러그인의 켜기(새 이름 `Run` 값 = 지금 실행 파일, 승인 값 "켬"으로 덮음 —
/// 레지스트리를 받는 것은 시험의 가짜가 같은 상태를 고치게). `exists` = 실행 파일이 있나
pub fn migrate_autostart_win<R: WinRegistry>(
    reg: &mut R,
    exists: impl Fn(&str) -> bool,
    enable: impl FnOnce(&mut R) -> Result<(), String>,
) -> Result<Autostart, String> {
    let (Ok(old), Ok(new)) = (reg.run_value(LEGACY_PRODUCT), reg.run_value(PRODUCT)) else {
        return Ok(Autostart::Unchanged);
    };
    let old_ok = reg.approved_value(LEGACY_PRODUCT);
    let new_ok = reg.approved_value(PRODUCT);
    match plan_win_autostart(old.as_deref(), old_ok.as_deref(), new.as_deref(), new_ok.as_deref(), exists) {
        WinPlan::Nothing => Ok(Autostart::Unchanged),
        WinPlan::NotOurs => Ok(Autostart::NotOurs),
        WinPlan::Repoint { keep_off } => {
            enable(reg)?;
            if keep_off {
                if let Some(v) = &new_ok {
                    reg.set_approved(PRODUCT, v).map_err(|e| format!("꺼 둔 시작 프로그램 승인 값을 되돌리지 못했다: {e}"))?;
                }
            }
            Ok(Autostart::Repointed)
        }
        WinPlan::Move { enable_new } => {
            if enable_new {
                enable(reg)?;
            }
            reg.delete_run(LEGACY_PRODUCT).map_err(|e| format!("옛 자동 시작 값을 지우지 못했다: {e}"))?;
            reg.delete_approved(LEGACY_PRODUCT);
            Ok(Autostart::Moved)
        }
    }
}

/// Windows 레지스트리 읽기·쓰기(winreg — reg.exe 를 부르지 않는다). 이 PC(macOS)에서는 컴파일되지 않아 파일을 나눴다 —
/// 판정·순서는 위 [`migrate_autostart_win`](가짜 레지스트리로 시험)이고 이 파일은 값 읽기·쓰기만. Windows 실행 확인은 릴리스 빌드·CI 시나리오
#[cfg(windows)]
#[path = "rename_win.rs"]
mod win;

// ── M3 채널 등록 ─────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ChannelStale {
    /// `~/.claude.json` 에 등록된(지금은 없는) 실행 파일 경로
    pub registered: String,
    /// 다시 등록하는 명령(옛 등록을 지우고 지금 경로로)
    pub fix_command: String,
}

/// Claude Code 의 사용자 범위 MCP 등록 파일 — `CLAUDE_CONFIG_DIR` 가 있으면 그 안, 아니면 홈의 `.claude.json`
pub(crate) fn claude_json_path() -> PathBuf {
    match std::env::var("CLAUDE_CONFIG_DIR") {
        Ok(d) if !d.trim().is_empty() => PathBuf::from(d).join(".claude.json"),
        _ => dirs::home_dir().unwrap_or_default().join(".claude.json"),
    }
}

/// 채널을 등록해 두었는데 그 실행 파일을 쓸 수 없으면(앱 폴더 이름·설치 폴더가 바뀜 · Windows 옛 이름 설치 찌꺼기) 다시 등록할 명령. 읽기만 한다
pub fn channel_check() -> Option<ChannelStale> {
    let (add, _) = crate::deliver::setup_commands();
    channel_check_in(&claude_json_path(), &add, &install::exe_string(), cfg!(windows), |p| Path::new(p).exists())
}

/// 설정 화면이 자주 묻는다(폰 연결 상태) — 그 파일을 30초에 한 번만 읽는다
pub fn channel_check_cached() -> Option<ChannelStale> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Option<ChannelStale>)>> = Mutex::new(None);
    let mut g = CACHE.lock().ok()?;
    if let Some((at, v)) = g.as_ref() {
        if at.elapsed() < Duration::from_secs(30) {
            return v.clone();
        }
    }
    let v = channel_check();
    *g = Some((Instant::now(), v.clone()));
    v
}

/// `current` = 지금 실행 파일(훅 명령에 쓰는 꼴), `windows` = Windows 판정(시험이 정한다). 다시 등록할지는 훅 이행(M2)과 **같은 기준**
/// (`install::exe_usable` — 파일이 없거나, Windows 에서 같은 상위 폴더의 옛 이름 설치 찌꺼기면 쓸 수 없음)
pub fn channel_check_in(path: &Path, add_command: &str, current: &str, windows: bool, exists: impl Fn(&str) -> bool) -> Option<ChannelStale> {
    // 이 파일은 커질 수 있다(대화 기록 일부를 담는다) — 지나치게 크면 보지 않는다
    if std::fs::metadata(path).ok()?.len() > 64 * 1024 * 1024 {
        return None;
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let cmd = v.get("mcpServers")?.get(crate::channel::SERVER_NAME)?.get("command")?.as_str()?;
    if !is_our_program(cmd) || install::exe_usable(cmd, current, windows, exists) {
        return None;
    }
    Some(ChannelStale {
        registered: cmd.to_string(),
        fix_command: format!("claude mcp remove --scope user {} && {add_command}", crate::channel::SERVER_NAME),
    })
}

// ── M7 macOS 앱 폴더 이름(D4) ────────────────────────────────────────────────

/// 다시 띄우기 도우미 하위 명령 — `ai-inbox relaunch-bundle <앞 pid> <새 번들> <옛 번들> <판>`(main.rs, macOS 만). Tauri 를 띄우지 않는다
pub const RELAUNCH_CMD: &str = "relaunch-bundle";
/// 도우미가 준비되면 표준 출력에 한 줄 — 앞 프로세스는 이것을 받아야 끝난다
pub const RELAUNCH_READY: &str = "conoti-relaunch-ready";

/// 훅 경로 이행(M2)만 하는 하위 명령 — Windows 설치기가 설치 끝에 부른다(`windows/hooks.nsh`, 시험이 대조한다). Tauri 를 띄우지 않는다
pub const REPOINT_CMD: &str = "repoint-hooks";

/// 제거 때 이 설치본의 훅 줄만 빼는 하위 명령(`install::uninstall_own`) — Windows 제거기가 **사용자가 연 제거에서만** 부른다
/// (`windows/hooks.nsh` NSIS_HOOK_PREUNINSTALL, 시험이 대조한다). Tauri 를 띄우지 않는다
pub const UNINSTALL_OWN_CMD: &str = "uninstall-own-hooks";

/// 하위 명령(`ai-inbox <명령>`) — 이것으로 뜬 프로세스는 앱 창이 아니다(main.rs 의 분기와 같아야 한다 — 시험이 대조한다)
pub const CLI_SUBCOMMANDS: [&str; 15] = [
    "hook",
    "channel",
    "wake",
    "permit",
    "install-hooks",
    "uninstall-hooks",
    UNINSTALL_OWN_CMD,
    "hook-status",
    REPOINT_CMD,
    RELAUNCH_CMD,
    "ingest-once",
    "session",
    "mcp",
    crate::usage::TAP_CMD,
    "skill-pack",
];

/// 첫 인자가 하위 명령인가 — 인자가 없거나 다른 글이면 앱(창)이다
pub fn is_subcommand(arg1: Option<&str>) -> bool {
    arg1.is_some_and(|a| CLI_SUBCOMMANDS.contains(&a))
}

/// 그 번들의 실행 파일로 도는 프로세스 하나(도우미 자신·앞 프로세스는 이미 뺐다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// 하위 명령으로 떴다(`wake`·`channel`·`hook` … — 앱 창이 아니다). 인자를 읽지 못하면 false(앱일 수도 있다)
    pub sub: bool,
}

/// 새 번들(또는 되돌린 옛 번들)로 앱이 **실제로 새로** 떴나 — `open` **전에** 찍은 pid 집합(`before`)에 없던, 하위 명령이 아닌 프로세스가
/// 있어야 한다. 옛 번들에서 이미 돌던 상주 프로세스(`ai-inbox wake`·`ai-inbox channel` — 폴더 이름이 바뀌면 그 실행 파일 경로도 새 이름으로
/// 보인다)와 그 사이 훅이 새 경로로 띄운 하위 명령은 "떴다"가 아니다
pub fn launched(before: &[u32], now: &[Proc]) -> bool {
    now.iter().any(|p| !p.sub && !before.contains(&p.pid))
}

/// 다시 띄우기 도우미가 쓰는 바깥 일 — 시험은 가짜로 바꾼다([`relaunch_bundle`])
pub trait RelaunchIo {
    /// 앞 프로세스(이름을 바꾼 앱)가 아직 살아 있나
    fn alive(&self, pid: u32) -> bool;
    /// `open <번들>` 이 성공(종료 코드 0)했나
    fn open(&self, bundle: &Path) -> bool;
    /// 그 번들의 실행 파일로 도는 프로세스들(도우미 자신·앞 프로세스는 빼고)
    fn procs(&self, bundle: &Path) -> Vec<Proc>;
    fn rename(&self, from: &Path, to: &Path) -> bool;
    /// 이름을 되돌렸다 — 다시 뜰 옛 이름 앱이 "못 바꿈"을 알도록 표식을 남긴다(옛 이름 앱을 띄우기 **전에**)
    fn restored(&self);
    fn sleep(&self, d: std::time::Duration);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Relaunch {
    /// 새 이름으로 다시 떴다(열기 전에 없던 그 번들 실행 파일의 앱 프로세스를 봤다 — [`launched`])
    New,
    /// 새 이름으로 못 띄워 이름을 되돌리고 옛 이름으로 띄웠다(`opened` = 옛 이름으로 뜬 것까지 봤다)
    Restored { opened: bool },
    /// 되돌리지도 못했다 — 새 이름 그대로(사용자가 앱을 다시 열면 된다)
    Stranded,
}

/// 앞 프로세스를 기다리는 최대 횟수·간격(20초) · 열기 시도 수 · 연 뒤 프로세스를 찾는 횟수·간격(한 번에 10초)
const EXIT_POLLS: u32 = 100;
const EXIT_POLL: std::time::Duration = std::time::Duration::from_millis(200);
const OPEN_TRIES: u32 = 3;
const SEE_POLLS: u32 = 40;
const SEE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// 다시 띄우기(도우미 안에서, 순수 판단 — 시험). 앞 프로세스가 끝나기를 기다렸다가(단일 실행 잠금이 풀린 뒤) 새 번들을 열고, 열기 **전에는 없던**
/// 그 실행 파일의 앱 프로세스가 보여야 성공([`launched`]) — `open` 이 0 으로 끝나도 안 뜬 적이 있다(실측 8번 중 1번, 2026-10-02).
/// 세 번 해도 안 되면 이름을 되돌리고 옛 이름으로 연다
pub fn relaunch_bundle(io: &impl RelaunchIo, pid: u32, new: &Path, old: &Path) -> Relaunch {
    let mut n = 0;
    while io.alive(pid) && n < EXIT_POLLS {
        io.sleep(EXIT_POLL);
        n += 1;
    }
    if open_and_see(io, new) {
        return Relaunch::New;
    }
    if !io.rename(new, old) {
        return Relaunch::Stranded;
    }
    io.restored();
    Relaunch::Restored { opened: open_and_see(io, old) }
}

fn open_and_see(io: &impl RelaunchIo, bundle: &Path) -> bool {
    // 첫 열기 **전에 한 번만** 찍는다 — 다시 열 때마다 새로 찍으면 앞 열기로 늦게 뜬 앱이 "원래 있던 것"이 된다
    let before: Vec<u32> = io.procs(bundle).iter().map(|p| p.pid).collect();
    for attempt in 0..OPEN_TRIES {
        if attempt > 0 {
            io.sleep(std::time::Duration::from_secs(1));
        }
        if !io.open(bundle) {
            continue;
        }
        for _ in 0..SEE_POLLS {
            if launched(&before, &io.procs(bundle)) {
                return true;
            }
            io.sleep(SEE_POLL);
        }
    }
    false
}

/// 도우미 첫 줄이 준비 신호인가
pub fn relaunch_ready(line: &str) -> bool {
    line.trim() == RELAUNCH_READY
}

/// 실행 파일 경로가 `tail` 로 끝나는 프로세스들(`exclude` 의 pid 는 빼고) — libproc(`proc_listallpids` · `proc_pidpath`) + 인자(`KERN_PROCARGS2`)로
/// 하위 명령인지 가른다
#[cfg(target_os = "macos")]
pub fn exe_procs(tail: &Path, exclude: &[u32]) -> Vec<Proc> {
    use std::os::unix::ffi::OsStrExt;
    let mut pids = vec![0 as libc::pid_t; 8192];
    let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    // SAFETY: 버퍼 크기를 바이트로 넘기고, 돌려준 개수만큼만 읽는다
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    if n <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let mut args = Vec::new();
    pids.iter()
        .take((n as usize).min(pids.len()))
        .filter(|p| **p > 0 && !exclude.contains(&(**p as u32)))
        .filter(|pid| {
            // SAFETY: 버퍼 길이를 넘기고, 돌려준 길이만큼만 읽는다
            let len = unsafe { libc::proc_pidpath(**pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
            len > 0 && Path::new(std::ffi::OsStr::from_bytes(&buf[..len as usize])).ends_with(tail)
        })
        .map(|pid| Proc { pid: *pid as u32, sub: proc_args(*pid, &mut args).is_some_and(|a| is_subcommand(a.get(1).map(String::as_str))) })
        .collect()
}

/// 프로세스의 인자(argv) — `sysctl(KERN_PROCARGS2)`. 같은 사용자의 프로세스만 읽힌다(못 읽으면 None). `buf` 는 다시 쓰는 버퍼
#[cfg(target_os = "macos")]
pub fn proc_args(pid: libc::pid_t, buf: &mut Vec<u8>) -> Option<Vec<String>> {
    if buf.is_empty() {
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        let mut argmax: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        // SAFETY: 결과 버퍼(c_int 하나)와 그 크기를 넘긴다
        let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&mut argmax as *mut libc::c_int).cast(), &mut len, std::ptr::null_mut(), 0) };
        if r != 0 || argmax <= 0 {
            return None;
        }
        buf.resize(argmax as usize, 0);
    }
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut len = buf.len();
    // SAFETY: 버퍼와 그 길이를 넘기고, 돌려준 길이만큼만 읽는다
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if r != 0 {
        return None;
    }
    parse_procargs(&buf[..len.min(buf.len())])
}

/// `KERN_PROCARGS2` 버퍼 → 인자들: argc(i32, 이 기계의 바이트 순서) · 실행 파일 경로 · NUL 채움 · argv 각각 NUL 로 끝남(순수 — 시험)
pub fn parse_procargs(buf: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    if argc < 0 {
        return None;
    }
    let mut rest = &buf[4..];
    let path_end = rest.iter().position(|b| *b == 0)?;
    rest = &rest[path_end..];
    let mut out = Vec::new();
    if argc == 0 {
        return Some(out);
    }
    rest = &rest[rest.iter().position(|b| *b != 0)?..];
    for _ in 0..argc {
        let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        out.push(String::from_utf8_lossy(&rest[..end]).into_owned());
        rest = rest.get(end + 1..).unwrap_or(&[]);
    }
    Some(out)
}

/// 실제 macOS — 앞 프로세스 기다리기 · `open` · 프로세스 목록 · 이름 바꾸기 · meta 표식
#[cfg(target_os = "macos")]
struct MacRelaunch {
    me: u32,
    old_pid: u32,
    version: String,
}

#[cfg(target_os = "macos")]
impl RelaunchIo for MacRelaunch {
    fn alive(&self, pid: u32) -> bool {
        crate::ingest::pid_alive(pid as i64)
    }
    fn open(&self, bundle: &Path) -> bool {
        std::process::Command::new("/usr/bin/open")
            .arg(bundle)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    fn procs(&self, bundle: &Path) -> Vec<Proc> {
        let Some(name) = bundle.file_name() else { return Vec::new() };
        exe_procs(&Path::new(name).join("Contents").join("MacOS").join("ai-inbox"), &[self.me, self.old_pid])
    }
    fn rename(&self, from: &Path, to: &Path) -> bool {
        to.symlink_metadata().is_err() && std::fs::rename(from, to).is_ok()
    }
    fn restored(&self) {
        if let Ok(conn) = crate::db::open(&paths::db_path()) {
            let _ = crate::db::set_meta(&conn, BUNDLE_META, &format!("failed:{}:relaunch", self.version));
        }
    }
    fn sleep(&self, d: std::time::Duration) {
        std::thread::sleep(d)
    }
}

/// `ai-inbox relaunch-bundle <앞 pid> <새 번들> <옛 번들> <판>` — [`macos_bundle_rename`] 이 띄우는 도우미. 준비 신호를 한 줄 쓰고
/// (앞 프로세스는 이것을 받아야 끝난다 — 그 뒤로는 표준 출력에 쓰지 않는다, 파이프가 닫힌다) [`relaunch_bundle`] 을 돈다. 종료 코드 0 = 새 이름으로 떴다
#[cfg(target_os = "macos")]
pub fn relaunch_main(args: &[String]) -> i32 {
    use std::io::Write;
    let (Some(pid), Some(new), Some(old), Some(version)) = (args.first().and_then(|s| s.parse::<u32>().ok()), args.get(1), args.get(2), args.get(3)) else {
        return 2;
    };
    let mut out = std::io::stdout();
    if writeln!(out, "{RELAUNCH_READY}").and_then(|_| out.flush()).is_err() {
        return 1;
    }
    let io = MacRelaunch { me: std::process::id(), old_pid: pid, version: version.clone() };
    match relaunch_bundle(&io, pid, Path::new(new), Path::new(old)) {
        Relaunch::New => 0,
        Relaunch::Restored { .. } => 3,
        Relaunch::Stranded => 4,
    }
}

/// meta — `renamed:<판>` · `failed:<판>:<사유>` · `attempt:<판>`(바꾸기 직전). 한 판에 한 번만 시도하고, 한 번이라도 바꾼 적이 있으면
/// 다시는 바꾸지 않는다(사용자가 이름을 되돌렸으면 그 뜻을 따른다)
pub const BUNDLE_META: &str = "rename.bundle";

#[derive(Debug, PartialEq)]
pub enum BundlePlan {
    Skip(&'static str),
    Rename { from: PathBuf, to: PathBuf },
}

fn plist_string(text: &str, key: &str) -> Option<String> {
    let re = regex::Regex::new(&format!(r"<key>{}</key>\s*<string>([^<]*)</string>", regex::escape(key))).ok()?;
    re.captures(text).map(|c| c[1].trim().to_string())
}

/// 바꿀지 정한다(순수 함수 — 시험). `exe` = 시작한 실행 파일(정규화된 경로), `home` = 홈 폴더, `info_plist` = 번들의 Info.plist 글
pub fn plan_bundle(exe: &Path, home: &Path, info_plist: Option<&str>, target_exists: impl Fn(&Path) -> bool) -> BundlePlan {
    let name = |p: Option<&Path>| p.and_then(Path::file_name).and_then(|n| n.to_str()).map(str::to_string);
    let macos = exe.parent();
    let contents = macos.and_then(Path::parent);
    let bundle = contents.and_then(Path::parent);
    if name(Some(exe)).as_deref() != Some("ai-inbox") || name(macos).as_deref() != Some("MacOS") || name(contents).as_deref() != Some("Contents") {
        return BundlePlan::Skip("not_bundle");
    }
    let Some(bundle) = bundle else { return BundlePlan::Skip("not_bundle") };
    if name(Some(bundle)).as_deref() != Some(&format!("{LEGACY_PRODUCT}.app")) {
        return BundlePlan::Skip("name");
    }
    // 응용 프로그램 폴더(시스템·사용자)에 있을 때만 — 디스크 이미지·다운로드 폴더·격리 복사본(AppTranslocation)은 건드리지 않는다
    let Some(parent) = bundle.parent() else { return BundlePlan::Skip("location") };
    if parent != Path::new("/Applications") && parent != home.join("Applications") {
        return BundlePlan::Skip("location");
    }
    // 번들 안이 새 판(Conoti AI · 우리 identifier · 우리 실행 파일)일 때만
    let Some(plist) = info_plist else { return BundlePlan::Skip("plist") };
    if plist_string(plist, "CFBundleIdentifier").as_deref() != Some(paths::IDENTIFIER)
        || plist_string(plist, "CFBundleName").as_deref() != Some(PRODUCT)
        || plist_string(plist, "CFBundleExecutable").as_deref() != Some("ai-inbox")
    {
        return BundlePlan::Skip("plist");
    }
    let to = parent.join(format!("{PRODUCT}.app"));
    if target_exists(&to) {
        return BundlePlan::Skip("target_exists");
    }
    BundlePlan::Rename { from: bundle.to_path_buf(), to }
}

/// 이 판에서 시도해도 되나
pub fn bundle_attempt_allowed(meta: Option<&str>, version: &str) -> bool {
    match meta {
        None => true,
        Some(m) if m.starts_with("renamed:") => false,
        Some(m) => m.split(':').nth(1) != Some(version),
    }
}

/// 업데이트 안내(바뀐 점 창) 첫머리에 붙일 한 단락 — 이 판에서 폴더 이름을 바꿨거나 못 바꿨을 때, 채널을 다시 등록해야 할 때
pub fn whats_new_note(meta: Option<&str>, version: &str, channel: Option<&ChannelStale>) -> Option<String> {
    let mut parts = Vec::new();
    match meta {
        Some(m) if m == format!("renamed:{version}") => parts.push(format!(
            "**앱 폴더 이름도 바꿨습니다** — `{LEGACY_PRODUCT}.app` → `{PRODUCT}.app`. 데이터·설정·훅·폰 연결은 그대로입니다. \
             Dock 에 고정해 둔 아이콘이 열리지 않으면 한 번 빼고 다시 고정하세요."
        )),
        Some(m) if m.starts_with(&format!("failed:{version}:")) => parts.push(format!(
            "앱 폴더 이름은 `{LEGACY_PRODUCT}.app` 그대로입니다(바꾸지 못했습니다). 동작에는 영향이 없습니다 — 바꾸려면 앱을 끈 뒤 Finder 에서 \
             `{PRODUCT}.app` 으로 이름을 바꾸거나 새 설치 파일(DMG)로 설치하세요. 데이터는 그대로입니다."
        )),
        _ => {}
    }
    if channel.is_some() {
        parts.push("Claude Code 채널을 등록해 두었다면 앱 경로가 바뀌어 **다시 등록해야** 합니다 — 설정 → 폰 연결 → '실행 중인 세션에 폰 답 넣기'의 명령을 쓰세요.".into());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// 새 판 첫 실행(Tauri setup 맨 앞, 창·트레이를 만들기 전)에서 한 번: 실행 중인 번들이 `AI Inbox.app` 이면 `Conoti AI.app` 으로 바꾸고
/// 다시 띄우기 도우미가 준비된 것을 확인한 뒤 끝낸다(돌아오지 않는다 — 새 프로세스가 뜨는지 확인·안 뜨면 이름 되돌리기는 도우미가,
/// [`relaunch_bundle`]). 그대로 두면 `None`·실패(도우미 준비 안 됨 포함 — 이름을 되돌린다)면 `Some(사유)` 를 돌려주고 계속 뜬다.
///
/// 다시 띄우는 이유: Tauri 는 시작 때의 실행 파일 경로를 기억해(`tauri_utils::platform::current_exe`) 업데이터·다시 시작·자동 시작이
/// 그 경로를 쓴다 — 이름만 바꾸고 계속 돌면 다음 업데이트·다시 시작이 사라진 경로를 찾는다. 창을 띄우기 전이라 사용자가 하던 일은 없다.
/// 훅(settings.json)은 바꾼 직후 새 경로로 옮기고(실패해도 다시 뜬 앱의 M2 가 옮긴다), 자동 시작 항목은 다시 뜬 앱의 M1 이 옮긴다.
#[cfg(target_os = "macos")]
pub fn macos_bundle_rename(conn: &rusqlite::Connection, version: &str) -> Option<String> {
    if skip_migrations() {
        return None;
    }
    let exe = tauri::utils::platform::current_exe().ok()?;
    let home = dirs::home_dir()?;
    let info = exe.parent().and_then(Path::parent).map(|c| c.join("Info.plist")).and_then(|p| std::fs::read_to_string(p).ok());
    let BundlePlan::Rename { from, to } = plan_bundle(&exe, &home, info.as_deref(), |p| p.symlink_metadata().is_ok()) else { return None };
    if !bundle_attempt_allowed(crate::db::get_meta(conn, BUNDLE_META).as_deref(), version) {
        return None;
    }
    // 표식을 먼저 — 남기지 못하면(DB 문제) 바꾸지 않는다(다음 실행에 다시 본다, 무한 반복 없음)
    crate::db::set_meta(conn, BUNDLE_META, &format!("attempt:{version}")).ok()?;
    if let Err(e) = std::fs::rename(&from, &to) {
        let why = match e.kind() {
            std::io::ErrorKind::PermissionDenied => "permission",
            _ => "io",
        };
        eprintln!("[rename] 앱 폴더 이름을 바꾸지 못했다({why}): {e}");
        let _ = crate::db::set_meta(conn, BUNDLE_META, &format!("failed:{version}:{why}"));
        return Some(why.into());
    }
    if let Err(e) = spawn_relaunch(std::process::id(), &to, &from, version) {
        // 도우미를 못 띄웠거나 준비 신호가 없다 — 되돌리고 이 프로세스가 옛 이름으로 그대로 계속 뜬다
        eprintln!("[rename] 새 경로로 다시 띄울 준비가 안 돼 이름을 되돌린다: {e}");
        let back = std::fs::rename(&to, &from);
        let _ = crate::db::set_meta(conn, BUNDLE_META, &format!("failed:{version}:relaunch"));
        return Some(if back.is_ok() { "relaunch".into() } else { "relaunch_restore".into() });
    }
    let _ = crate::db::set_meta(conn, BUNDLE_META, &format!("renamed:{version}"));
    if let Err(e) = install::repoint_to(&to.join("Contents").join("MacOS").join("ai-inbox")) {
        eprintln!("[rename] 훅 경로는 다시 뜬 뒤 옮긴다: {}", crate::text::clip(&e, 120));
    }
    // 여기서 끝나야 단일 실행 잠금이 풀려 새 프로세스가 뜬다. 뜨는지 확인·실패 시 되돌리기는 도우미가 한다(relaunch_bundle) —
    // 되돌렸으면 표식(failed:<판>:relaunch)을 남기고 옛 이름으로 다시 띄운다(훅·자동 시작은 그 앱의 M2·M1 이 다시 맞춘다)
    std::process::exit(0);
}

/// 다시 띄우기 도우미(새 번들 안의 이 실행 파일 · [`RELAUNCH_CMD`])를 새 프로세스 그룹으로 띄우고 준비 신호를 5초까지 기다린다.
/// 신호가 없으면 도우미를 끝내고 Err — 그때 이 프로세스는 이름을 되돌리고 그대로 뜬다(돌아오지 않는 일이 없게).
/// 실측(2026-10-02, macOS 26 · 임시 서명 프로브 · `open` 으로 띄움): `~/Applications`·`/Applications` 모두 자기 번들 이름 바꾸기 성공,
/// 새 경로로 다시 뜸 7/8 — 첫 1회는 `open` 뒤에도 새 프로세스가 없었다(원인 미상). 그래서 도우미가 프로세스를 직접 확인하고 다시 열거나 되돌린다
#[cfg(target_os = "macos")]
fn spawn_relaunch(pid: u32, to: &Path, from: &Path, version: &str) -> Result<(), String> {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    let exe = to.join("Contents").join("MacOS").join("ai-inbox");
    let mut child = std::process::Command::new(&exe)
        .arg(RELAUNCH_CMD)
        .arg(pid.to_string())
        .arg(to)
        .arg(from)
        .arg(version)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        return Err("도우미 출력 없음".into());
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(line) if relaunch_ready(&line) => Ok(()),
        other => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!("도우미 준비 신호 없음({})", if other.is_ok() { "다른 출력" } else { "시간 초과" }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aiinbox-rename-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// auto-launch 0.5 가 LaunchAgent 로 켤 때 쓰는 꼴(자동 시작 플러그인)
    fn agent_plist(label: &str, exe: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n  <dict>\n  <key>Label</key>\n  <string>{label}</string>\n  <key>ProgramArguments</key>\n  <array><string>{exe}</string></array>\n  <key>RunAtLoad</key>\n  <true/>\n  </dict>\n</plist>"
        )
    }

    #[test]
    fn our_program_is_decided_by_the_executable_name() {
        assert!(is_our_program("/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"));
        assert!(is_our_program("/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"));
        assert!(is_our_program(r"C:\Users\me\AppData\Local\AI Inbox\AI-INBOX.EXE"));
        assert!(!is_our_program("/Applications/AI Inbox.app/Contents/MacOS/AI Inbox"), "남의 'AI Inbox' 앱");
        assert!(!is_our_program("/opt/my-ai-inbox"));
        assert_eq!(plist_program(&agent_plist("AI Inbox", "/Applications/AI Inbox.app/Contents/MacOS/ai-inbox")).as_deref(), Some("/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"));
        assert_eq!(plist_program("<key>ProgramArguments</key>\n<array>\n  <string>/a &amp; b/ai-inbox</string>\n</array>").as_deref(), Some("/a & b/ai-inbox"));
    }

    #[test]
    fn mac_autostart_moves_the_old_name_to_the_new_one() {
        let dir = tmp("agents");
        let old_exe = "/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new_exe = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let new = dir.join("Conoti AI.plist");
        let enable = |exe: &'static str| {
            let new = new.clone();
            move || std::fs::write(&new, agent_plist("Conoti AI", exe)).map_err(|e| e.to_string())
        };
        let on = |_: &Path, _: &str| false;
        // 꺼져 있으면 아무것도 안 한다
        assert_eq!(migrate_autostart_mac(&dir, on, || panic!("켜지 않는다")), Ok(Autostart::Unchanged));
        // 옛 이름 항목(우리 실행 파일) → 새 이름으로 켜고 옛 것은 지운다
        std::fs::write(dir.join("AI Inbox.plist"), agent_plist("AI Inbox", old_exe)).unwrap();
        assert_eq!(migrate_autostart_mac(&dir, on, enable(new_exe)), Ok(Autostart::Moved));
        assert!(!dir.join("AI Inbox.plist").exists() && plist_program(&std::fs::read_to_string(&new).unwrap()).as_deref() == Some(new_exe));
        // 새 이름 항목이 사라진 경로(앱을 옮김)를 가리키면 지금 경로로 다시 켠다 — 시험 경로는 실제로 없다
        assert_eq!(migrate_autostart_mac(&dir, on, enable(new_exe)), Ok(Autostart::Repointed));
        // 새 항목이 살아 있는 경로면 손대지 않는다
        let live = dir.join("ai-inbox");
        std::fs::write(&live, "").unwrap();
        std::fs::write(&new, agent_plist("Conoti AI", live.to_str().unwrap())).unwrap();
        assert_eq!(migrate_autostart_mac(&dir, on, || panic!("살아 있는 경로")), Ok(Autostart::Unchanged));
        // 남의 "AI Inbox" 앱 항목은 건드리지 않는다
        std::fs::write(dir.join("AI Inbox.plist"), agent_plist("AI Inbox", "/Applications/AI Inbox.app/Contents/MacOS/AI Inbox")).unwrap();
        assert_eq!(migrate_autostart_mac(&dir, on, || panic!("남의 항목")), Ok(Autostart::NotOurs));
        assert!(dir.join("AI Inbox.plist").exists());
        // 새 항목을 못 만들면 옛 항목을 남긴다
        std::fs::write(dir.join("AI Inbox.plist"), agent_plist("AI Inbox", old_exe)).unwrap();
        std::fs::remove_file(&new).unwrap();
        assert!(migrate_autostart_mac(&dir, on, || Ok(())).is_err());
        assert!(dir.join("AI Inbox.plist").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.12.1 — macOS 에서도 꺼 둔 선택을 잇는다: 시스템 설정 → 로그인 항목에서 끈 옛 항목(상태 "승인 필요")·`Disabled` 가 참인 옛 항목은
    /// 새 이름 항목을 만들지 않고 옛 것만 지운다(새 plist 는 로그인 항목에 새 항목 — 허용됨 — 으로 잡혀 켜짐으로 바뀌었다).
    /// 켜 둔 항목(상태 켜짐 · 모름)은 예전처럼 새 이름으로 옮긴다. 꺼 둔 새 이름 항목은 사라진 경로를 가리켜도 다시 쓰지 않는다
    #[test]
    fn mac_autostart_keeps_a_switched_off_item_off() {
        let dir = tmp("agents-off");
        let old_exe = "/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox";
        let new_exe = "/Users/me/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let (old, new) = (dir.join("AI Inbox.plist"), dir.join("Conoti AI.plist"));
        let enable = || std::fs::write(dir.join("Conoti AI.plist"), agent_plist("Conoti AI", new_exe)).map_err(|e| e.to_string());
        let disabled = agent_plist("AI Inbox", old_exe).replace("<key>RunAtLoad</key>", "<key>Disabled</key>\n  <true/>\n  <key>RunAtLoad</key>");
        // 로그인 항목 상태로 판정 — 0 등록 안 됨 · 1 켜짐 · 2 승인 필요(사용자가 끔) · 3 찾을 수 없음 · None 모름(macOS 12 이하)
        for (status, off) in [(Some(MAC_REQUIRES_APPROVAL), true), (Some(0), false), (Some(1), false), (Some(3), false), (None, false)] {
            assert_eq!(mac_off(&agent_plist("AI Inbox", old_exe), status), off, "상태 {status:?}");
            assert!(mac_off(&disabled, status), "Disabled 참은 상태와 무관하게 꺼짐");
        }
        assert!(!plist_disabled(&agent_plist("AI Inbox", old_exe)));
        assert!(!plist_disabled("<key>Disabled</key>\n<false/>"));
        // 끈 옛 항목(상태 승인 필요) → 켜지 않고 옛 것만 지운다
        std::fs::write(&old, agent_plist("AI Inbox", old_exe)).unwrap();
        let asked = std::cell::RefCell::new(Vec::new());
        let btm_off = |p: &Path, t: &str| {
            asked.borrow_mut().push(p.to_path_buf());
            mac_off(t, Some(MAC_REQUIRES_APPROVAL))
        };
        assert_eq!(migrate_autostart_mac(&dir, btm_off, || panic!("꺼 둔 항목을 켰다")), Ok(Autostart::Moved));
        assert!(!old.exists() && !new.exists(), "옛 것만 지우고 새 이름 항목은 없다");
        assert_eq!(asked.borrow().as_slice(), std::slice::from_ref(&old), "옛 plist 의 상태를 묻는다");
        // 한 번 더 돌아도 아무것도 안 한다(새 항목이 생기지 않는다)
        assert_eq!(migrate_autostart_mac(&dir, btm_off, || panic!("다시 켰다")), Ok(Autostart::Unchanged));
        // plist 의 Disabled 참 — 상태를 모르는 macOS 12 에서도 꺼짐
        std::fs::write(&old, &disabled).unwrap();
        assert_eq!(migrate_autostart_mac(&dir, |_, t| mac_off(t, None), || panic!("Disabled 항목을 켰다")), Ok(Autostart::Moved));
        assert!(!old.exists() && !new.exists());
        // 켜 둔 항목(상태 켜짐)·모름은 예전처럼 새 이름으로 켠다
        for status in [Some(1), None] {
            std::fs::write(&old, agent_plist("AI Inbox", old_exe)).unwrap();
            assert_eq!(migrate_autostart_mac(&dir, |_, t| mac_off(t, status), enable), Ok(Autostart::Moved), "상태 {status:?}");
            assert!(!old.exists() && plist_program(&std::fs::read_to_string(&new).unwrap()).as_deref() == Some(new_exe));
            std::fs::remove_file(&new).unwrap();
        }
        // 꺼 둔 새 이름 항목이 사라진 경로를 가리켜도 다시 쓰지 않는다(켜 둔 것이면 다시 쓴다)
        std::fs::write(&new, agent_plist("Conoti AI", "/Gone/Conoti AI.app/Contents/MacOS/ai-inbox")).unwrap();
        assert_eq!(migrate_autostart_mac(&dir, |_, t| mac_off(t, Some(MAC_REQUIRES_APPROVAL)), || panic!("다시 썼다")), Ok(Autostart::Unchanged));
        assert_eq!(migrate_autostart_mac(&dir, |_, t| mac_off(t, Some(1)), enable), Ok(Autostart::Repointed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 실제 로그인 항목 상태 조회(ServiceManagement)가 이 macOS 에서 불리고 정해진 값 가운데 하나를 돌려준다 — 읽기만 하는 API 를
    /// 로그인 항목 폴더 밖의 없는 경로로 부른다(사용자의 로그인 항목을 건드리지 않는다)
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_login_item_status_query_runs() {
        let probe = tmp("btm").join("Conoti AI.plist");
        let got = mac::legacy_status(&probe);
        match got {
            Some(s) => assert!((0..=3).contains(&s), "알 수 없는 상태 {s}"),
            None => assert!(objc2::runtime::AnyClass::get(c"SMAppService").is_none(), "클래스가 있는데 조회 실패"),
        }
        // macOS 13 이상이면 값이 나와야 한다 — 프레임워크가 실리지 않으면(링크 빠짐) 클래스가 없어 위가 조용히 통과한다
        let major = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|v| v.trim().split('.').next()?.parse::<u32>().ok());
        if major.is_some_and(|m| m >= 13) {
            assert!(got.is_some(), "macOS {major:?} 인데 로그인 항목 상태를 못 읽었다(ServiceManagement 가 실리지 않음)");
        }
    }

    /// 작업 관리자 시작 프로그램 승인 값(`StartupApproved\Run`, REG_BINARY 12바이트) — 켬 / 사용자가 끔(마지막 8바이트 = 끈 시각)
    const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const APPROVED_OFF: [u8; 12] = [3, 0, 0, 0, 0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6, 7, 8];
    /// 끈 시각 없이 첫 바이트만 "끔"인 값 — 0.12.0 Windows 재점검에서 꺼 둔 상태로 쓴 꼴(auto-launch 판정으로는 "켬"이었다)
    const APPROVED_OFF_NO_TIME: [u8; 12] = [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// 가짜 레지스트리(HKCU 의 `Run` · `StartupApproved\Run`) — 실제 구현(`rename_win.rs`)과 같은 [`WinRegistry`]
    #[derive(Default, Debug, Clone, PartialEq)]
    struct FakeReg {
        run: std::collections::BTreeMap<String, String>,
        approved: std::collections::BTreeMap<String, Vec<u8>>,
        /// 풀 수 없는 `Run` 값(REG_SZ 아님 · 깨진 UTF-16)의 이름
        unreadable: Option<String>,
    }

    impl WinRegistry for FakeReg {
        fn run_value(&self, name: &str) -> Result<Option<String>, ()> {
            if self.unreadable.as_deref() == Some(name) {
                return Err(());
            }
            Ok(self.run.get(name).cloned())
        }
        fn approved_value(&self, name: &str) -> Option<Vec<u8>> {
            self.approved.get(name).cloned()
        }
        fn set_approved(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.approved.insert(name.into(), bytes.to_vec());
            Ok(())
        }
        fn delete_run(&mut self, name: &str) -> Result<(), String> {
            self.run.remove(name);
            Ok(())
        }
        fn delete_approved(&mut self, name: &str) {
            self.approved.remove(name);
        }
    }

    const WIN_OLD: &str = r"C:\Users\me\AppData\Local\AI Inbox\ai-inbox.exe";
    const WIN_NEW: &str = r"C:\Users\me\AppData\Local\Conoti AI\ai-inbox.exe";

    /// 자동 시작 플러그인(auto-launch 0.5)의 켜기 그대로 — 새 이름 `Run` 값 = `<실행 파일> `(따옴표 없음 · 빈 인자), 승인 값을 "켬"으로 덮는다
    fn plugin_enable(reg: &mut FakeReg) -> Result<(), String> {
        reg.run.insert(PRODUCT.into(), format!("{WIN_NEW} "));
        reg.approved.insert(PRODUCT.into(), APPROVED_ON.to_vec());
        Ok(())
    }

    /// 0.10.1 에서 자동 시작을 켠 레지스트리(옛 이름 `Run` 값) + 그 승인 값
    fn win_0101(approved: Option<&[u8]>) -> FakeReg {
        let mut reg = FakeReg::default();
        reg.run.insert(LEGACY_PRODUCT.into(), format!("{WIN_OLD} "));
        if let Some(a) = approved {
            reg.approved.insert(LEGACY_PRODUCT.into(), a.to_vec());
        }
        reg
    }

    /// 0.12.0 Windows 재점검 — 0.10.1 에서 작업 관리자로 **꺼 둔** 자동 시작은 새 판 첫 실행 뒤에도 꺼져 있다: 새 이름 `Run` 값이 생기지 않고
    /// 옛 값(`Run` · 승인 값)만 지워진다. 끈 시각이 없는 `03 00 …`(그 재점검에서 쓴 꼴 — 전에는 켬으로 읽어 새 이름 값이 켜졌다)·작업 관리자의
    /// 끈 시각이 붙은 꼴·`07` 모두. 두 번째 실행도 아무것도 바꾸지 않는다
    #[test]
    fn windows_migration_keeps_a_switched_off_autostart_off() {
        let gone = |_: &str| false;
        for off in [APPROVED_OFF_NO_TIME, APPROVED_OFF, [7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]] {
            let mut reg = win_0101(Some(&off));
            assert_eq!(migrate_autostart_win(&mut reg, gone, |_| panic!("꺼 둔 자동 시작을 켰다 ({off:?})")), Ok(Autostart::Moved));
            assert_eq!(reg, FakeReg::default(), "새 값 없음 · 옛 Run·승인 값 지움 ({off:?})");
            assert_eq!(migrate_autostart_win(&mut reg, gone, |_| panic!("두 번째 실행에서 켰다")), Ok(Autostart::Unchanged));
            assert_eq!(reg, FakeReg::default());
        }
    }

    /// 같은 재점검의 다른 쪽 — **켜 둔** 자동 시작(승인 값 `02` 또는 값 없음)은 예전처럼 새 이름·지금 경로로 켜진 채 이어지고 옛 값은 지워진다
    #[test]
    fn windows_migration_keeps_a_switched_on_autostart_on() {
        let gone = |_: &str| false;
        for value in [Some(&APPROVED_ON[..]), None] {
            let mut reg = win_0101(value);
            assert_eq!(migrate_autostart_win(&mut reg, gone, plugin_enable), Ok(Autostart::Moved));
            assert_eq!(reg.run.get(PRODUCT).map(String::as_str), Some(&*format!("{WIN_NEW} ")), "새 이름 값 = 지금 경로 ({value:?})");
            assert!(!reg.run.contains_key(LEGACY_PRODUCT) && !reg.approved.contains_key(LEGACY_PRODUCT), "옛 값 지움");
            assert!(approved_on(&reg), "켜진 채");
            // 두 번째 실행 — 새 값이 살아 있는 경로면 그대로
            let before = reg.clone();
            assert_eq!(migrate_autostart_win(&mut reg, |p| p == WIN_NEW, |_| panic!("다시 켰다")), Ok(Autostart::Unchanged));
            assert_eq!(reg, before);
        }
        // 남의 "AI Inbox" 값·풀 수 없는 값은 건드리지 않는다
        let mut other = FakeReg::default();
        other.run.insert(LEGACY_PRODUCT.into(), r"C:\Program Files\Other\AI Inbox.exe".into());
        let before = other.clone();
        assert_eq!(migrate_autostart_win(&mut other, gone, |_| panic!("남의 값")), Ok(Autostart::NotOurs));
        assert_eq!(other, before);
        let mut broken = win_0101(None);
        broken.unreadable = Some(LEGACY_PRODUCT.into());
        let before = broken.clone();
        assert_eq!(migrate_autostart_win(&mut broken, gone, |_| panic!("판정하지 않는다")), Ok(Autostart::Unchanged));
        assert_eq!(broken, before);
    }

    fn approved_on(reg: &FakeReg) -> bool {
        approved(reg.approved.get(PRODUCT).map(Vec::as_slice))
    }

    /// 새 이름 값이 사라진 경로를 가리켜 지금 경로로 다시 쓸 때 — 꺼 둔 값(끈 시각 없는 `03` 포함)은 다시 쓴 뒤에도 꺼짐, 켜 둔 값은 켜짐
    #[test]
    fn windows_repoint_keeps_the_switch_through_the_fake_registry() {
        for (approved_bytes, off) in [(Some(APPROVED_OFF_NO_TIME), true), (Some(APPROVED_OFF), true), (Some(APPROVED_ON), false), (None, false)] {
            let mut reg = FakeReg::default();
            reg.run.insert(PRODUCT.into(), r"C:\Gone\Conoti AI\ai-inbox.exe ".into());
            if let Some(a) = approved_bytes {
                reg.approved.insert(PRODUCT.into(), a.to_vec());
            }
            assert_eq!(migrate_autostart_win(&mut reg, |_| false, plugin_enable), Ok(Autostart::Repointed));
            assert_eq!(reg.run.get(PRODUCT).map(String::as_str), Some(&*format!("{WIN_NEW} ")));
            assert_eq!(approved_on(&reg), !off, "{approved_bytes:?}");
            if off {
                assert_eq!(reg.approved.get(PRODUCT), approved_bytes.map(|a| a.to_vec()).as_ref(), "원래 바이트 그대로 되돌림");
            }
        }
    }

    #[test]
    fn windows_autostart_plan() {
        let old = r"C:\Users\me\AppData\Local\AI Inbox\ai-inbox.exe ";
        let new = r"C:\Users\me\AppData\Local\Conoti AI\ai-inbox.exe ";
        assert_eq!(run_value_program(old).as_deref(), Some(r"C:\Users\me\AppData\Local\AI Inbox\ai-inbox.exe"));
        assert_eq!(run_value_program(r#""C:\x y\ai-inbox.exe" --hidden"#).as_deref(), Some(r"C:\x y\ai-inbox.exe"));
        let gone = |_: &str| false;
        assert_eq!(plan_win_autostart(None, None, None, None, gone), WinPlan::Nothing);
        assert_eq!(plan_win_autostart(Some(old), None, None, None, gone), WinPlan::Move { enable_new: true });
        assert_eq!(plan_win_autostart(Some(old), Some(&APPROVED_ON), None, None, gone), WinPlan::Move { enable_new: true });
        // 작업 관리자에서 꺼 둔 항목(마지막 8바이트가 0 이 아님)은 새 이름으로 켜지 않는다
        assert_eq!(plan_win_autostart(Some(old), Some(&APPROVED_OFF), None, None, gone), WinPlan::Move { enable_new: false });
        assert_eq!(plan_win_autostart(Some(r"C:\Program Files\Other\AI Inbox.exe "), None, None, None, gone), WinPlan::NotOurs);
        assert_eq!(plan_win_autostart(None, None, Some(new), None, gone), WinPlan::Repoint { keep_off: false });
        assert_eq!(plan_win_autostart(None, None, Some(new), Some(&APPROVED_ON), gone), WinPlan::Repoint { keep_off: false });
        assert_eq!(plan_win_autostart(None, None, Some(new), None, |_| true), WinPlan::Nothing);
    }

    /// 리뷰 M1: 새 이름 항목이 사라진 경로를 가리켜 다시 쓸 때, 사용자가 작업 관리자로 **꺼 둔** 상태면 다시 쓴 뒤에도 꺼 둔다
    /// (자동 시작 플러그인의 켜기는 승인 값을 "켬"으로 덮는다 — 그 값을 되돌린다)
    #[test]
    fn windows_repoint_keeps_a_task_manager_off_switch() {
        let new = r"C:\Users\me\AppData\Local\Conoti AI\ai-inbox.exe ";
        assert_eq!(plan_win_autostart(None, None, Some(new), Some(&APPROVED_OFF), |_| false), WinPlan::Repoint { keep_off: true });
        assert!(approved(None) && approved(Some(&APPROVED_ON)) && approved(Some(&[2, 0, 0])) && approved(Some(&[])), "값이 없거나 짧고 첫 바이트가 짝수면 켬");
        assert!(!approved(Some(&APPROVED_OFF)));
        // 0.12.1: 첫 바이트가 홀수(03·07)면 끈 시각이 없어도 끔 — auto-launch 0.5 는 끈 시각만 보아 이 값을 켬으로 읽었다
        assert!(!approved(Some(&APPROVED_OFF_NO_TIME)) && !approved(Some(&[7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])) && !approved(Some(&[1, 2, 3])));
        // 끈 시각이 붙어 있으면 첫 바이트와 무관하게 끔(자동 시작 플러그인의 판정 — 설정 화면이 "꺼짐"으로 보는 값)
        assert!(!approved(Some(&[2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])));
        assert_eq!(plan_win_autostart(Some(r"C:\x\AI Inbox\ai-inbox.exe "), Some(&APPROVED_OFF_NO_TIME), None, None, |_| false), WinPlan::Move { enable_new: false });
        assert_eq!(plan_win_autostart(None, None, Some(new), Some(&APPROVED_OFF_NO_TIME), |_| false), WinPlan::Repoint { keep_off: true });
    }

    /// 리뷰 M1: 레지스트리 값을 reg.exe 출력(콘솔 코드 페이지)이 아니라 UTF-16 그대로 읽는다 — 한글 사용자 폴더 경로가 깨져
    /// "사라진 경로"로 잘못 보고 다시 쓰는 일이 없게. 풀 수 없는 값(홀수 길이·짝 없는 서로게이트)은 판정하지 않는다
    #[test]
    fn registry_strings_keep_non_ascii_paths() {
        let path = r"C:\Users\홍길동\AppData\Local\Conoti AI\ai-inbox.exe ";
        let utf16 = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let read = reg_sz(&utf16(path)).expect("UTF-16 그대로 풀린다");
        assert_eq!(read, path);
        let prog = run_value_program(&read).unwrap();
        assert_eq!(prog, r"C:\Users\홍길동\AppData\Local\Conoti AI\ai-inbox.exe");
        // 그 경로가 살아 있으면 손대지 않는다(경로가 깨졌다면 Repoint 로 잘못 갔다)
        assert_eq!(plan_win_autostart(None, None, Some(&read), Some(&APPROVED_OFF), |p| p == prog), WinPlan::Nothing);
        assert_eq!(reg_sz(&[0x41]), None, "홀수 길이");
        let lone: Vec<u8> = [0xD800u16, 0x41, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(reg_sz(&lone), None, "짝 없는 서로게이트");
        assert_eq!(reg_sz(&utf16("")).as_deref(), Some(""));
        // Windows 구현은 reg.exe 를 부르지 않고(콘솔 출력 해석 없음) winreg 로 직접 읽고 쓴다 — 이 PC 에서 컴파일되지 않는 파일이라 글로 본다
        let win = include_str!("rename_win.rs");
        assert!(win.contains("winreg::") && !win.contains("Command::new") && !win.contains("from_utf8_lossy"), "reg.exe 출력 해석이 남았다");
        // 판정·순서(꺼 둔 항목 · 승인 값 되돌리기)는 가짜 레지스트리로 시험하는 한 곳 — Windows 파일은 그 함수에 실제 레지스트리를 넘기기만
        assert!(win.contains("impl WinRegistry for") && win.contains("migrate_autostart_win(") && !win.contains("plan_win_autostart"), "판정이 Windows 파일로 갈라졌다");
    }

    #[test]
    fn channel_registration_pointing_at_a_missing_app_is_reported() {
        let dir = tmp("claudejson");
        let path = dir.join(".claude.json");
        let add = "claude mcp add --scope user ai-inbox -- '/Applications/Conoti AI.app/Contents/MacOS/ai-inbox' channel";
        let cur = "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        assert_eq!(channel_check_in(&path, add, cur, false, |_| false), None, "파일 없음");
        std::fs::write(&path, r#"{"mcpServers":{"ai-inbox":{"type":"stdio","command":"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox","args":["channel"]}},"projects":{}}"#).unwrap();
        let st = channel_check_in(&path, add, cur, false, |_| false).unwrap();
        assert_eq!(st.registered, "/Applications/AI Inbox.app/Contents/MacOS/ai-inbox");
        assert_eq!(st.fix_command, format!("claude mcp remove --scope user ai-inbox && {add}"));
        assert_eq!(channel_check_in(&path, add, cur, false, |_| true), None, "살아 있는 경로(macOS 의 같은 폴더 옛 앱은 사용자가 둔 것 — M2 와 같다)");
        std::fs::write(&path, r#"{"mcpServers":{"ai-inbox":{"command":"/opt/wrap.sh"}}}"#).unwrap();
        assert_eq!(channel_check_in(&path, add, cur, false, |_| false), None, "우리 실행 파일이 아니면 모른다");
        let before = std::fs::read_to_string(&path).unwrap();
        let _ = channel_check_in(&path, add, cur, false, |_| false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "읽기만 한다");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows 에서 옛 제거기가 실패해 옛 이름 설치의 실행 파일이 **남아 있어도**, 채널 등록이 그 파일을 가리키면
    /// 훅 이행(M2)과 같은 기준으로 "쓸 수 없음"으로 보고 다시 등록하라고 안내한다(전에는 파일이 있으니 살아 있다고 봐 안내가 안 떴다)
    #[test]
    fn channel_registration_on_a_leftover_legacy_install_is_reported_like_the_hooks() {
        let dir = tmp("claudejson-leftover");
        let path = dir.join(".claude.json");
        let old = "C:/Users/me/AppData/Local/AI Inbox/ai-inbox.exe";
        let cur = "C:/Users/me/AppData/Local/Conoti AI/ai-inbox.exe";
        let add = format!("claude mcp add --scope user ai-inbox -- \"{cur}\" channel");
        std::fs::write(&path, format!(r#"{{"mcpServers":{{"ai-inbox":{{"type":"stdio","command":"{old}","args":["channel"]}}}}}}"#)).unwrap();
        let leftover = |p: &str| p == old || p == cur; // 옛 실행 파일이 남아 있다
        let st = channel_check_in(&path, &add, cur, true, leftover).expect("남은 옛 이름 설치를 가리키는 채널 등록은 다시 등록 안내");
        assert_eq!(st.registered, old);
        // 같은 판정을 훅 이행이 쓴다 — 둘이 엇갈리지 않는다
        assert!(!install::exe_usable(old, cur, true, leftover));
        assert!(install::exe_usable(cur, cur, true, leftover));
        // 지금 실행 파일을 가리키면 그대로 · 다른 상위 폴더의 살아 있는 사본도 그대로(훅과 같다)
        std::fs::write(&path, format!(r#"{{"mcpServers":{{"ai-inbox":{{"command":"{cur}"}}}}}}"#)).unwrap();
        assert_eq!(channel_check_in(&path, &add, cur, true, leftover), None);
        std::fs::write(&path, r#"{"mcpServers":{"ai-inbox":{"command":"C:/Tools/AI Inbox/ai-inbox.exe"}}}"#).unwrap();
        assert_eq!(channel_check_in(&path, &add, cur, true, |_| true), None, "다른 상위 폴더");
        // macOS 는 같은 폴더의 옛 앱을 사용자가 둔 것으로 본다(훅과 같다)
        std::fs::write(&path, r#"{"mcpServers":{"ai-inbox":{"command":"/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"}}}"#).unwrap();
        assert_eq!(channel_check_in(&path, &add, "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox", false, |_| true), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn info(name: &str) -> String {
        format!("<plist><dict><key>CFBundleExecutable</key>\n<string>ai-inbox</string><key>CFBundleIdentifier</key><string>{}</string><key>CFBundleName</key><string>{name}</string></dict></plist>", paths::IDENTIFIER)
    }

    #[test]
    fn bundle_is_renamed_only_in_an_applications_folder_with_the_new_build_inside() {
        let home = Path::new("/Users/me");
        let new_info = info("Conoti AI");
        let none = |_: &Path| false;
        let ok = |exe: &str| plan_bundle(Path::new(exe), home, Some(&new_info), none);
        assert_eq!(
            ok("/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"),
            BundlePlan::Rename { from: "/Applications/AI Inbox.app".into(), to: "/Applications/Conoti AI.app".into() }
        );
        assert_eq!(
            ok("/Users/me/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"),
            BundlePlan::Rename { from: "/Users/me/Applications/AI Inbox.app".into(), to: "/Users/me/Applications/Conoti AI.app".into() }
        );
        // 이미 새 이름 · 다른 이름 · 다른 위치(디스크 이미지·다운로드·격리 복사본·남의 홈) · 번들 밖 실행은 그대로
        assert_eq!(ok("/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("name"));
        assert_eq!(ok("/Applications/AI Inbox 2.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("name"));
        assert_eq!(ok("/Volumes/AI Inbox/AI Inbox.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("location"));
        assert_eq!(ok("/Users/me/Downloads/AI Inbox.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("location"));
        assert_eq!(ok("/private/var/folders/x/T/AppTranslocation/U/d/AI Inbox.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("location"));
        assert_eq!(ok("/Users/other/Applications/AI Inbox.app/Contents/MacOS/ai-inbox"), BundlePlan::Skip("location"));
        assert_eq!(ok("/Users/me/dev/target/debug/ai-inbox"), BundlePlan::Skip("not_bundle"));
        assert_eq!(ok("/Applications/AI Inbox.app/Contents/MacOS/other"), BundlePlan::Skip("not_bundle"));
        // 번들 안이 옛 판(CFBundleName AI Inbox)·남의 identifier·Info.plist 없음이면 그대로
        let exe = Path::new("/Applications/AI Inbox.app/Contents/MacOS/ai-inbox");
        assert_eq!(plan_bundle(exe, home, Some(&info("AI Inbox")), none), BundlePlan::Skip("plist"));
        assert_eq!(plan_bundle(exe, home, Some(&new_info.replace(paths::IDENTIFIER, "com.example.other")), none), BundlePlan::Skip("plist"));
        assert_eq!(plan_bundle(exe, home, None, none), BundlePlan::Skip("plist"));
        // 같은 폴더에 이미 Conoti AI.app 이 있으면(새 DMG 로 따로 설치) 덮지 않는다
        assert_eq!(plan_bundle(exe, home, Some(&new_info), |_| true), BundlePlan::Skip("target_exists"));
    }

    /// 다시 띄우기 도우미의 바깥 일을 대본대로 흉내 낸다 — `open` 마다 (종료 코드 성공?, 몇 번 들여다본 뒤 앱 프로세스가 보이나 · None = 안 뜸).
    /// 프로세스 표: `resident` = 처음부터 그 번들 경로로 보이는 것(옛 번들에서 돌던 `wake`·`channel` 상주 프로세스 — 폴더 이름이 바뀌면 새 경로로
    /// 보인다), `subs_per_look` = 들여다볼 때마다 훅이 새 경로로 띄운 하위 명령이 하나씩 새로 보인다. 늦게 뜨는 앱은 다시 열어도 사라지지 않는다
    struct Fake {
        alive: std::cell::Cell<u32>,
        opens: std::cell::RefCell<std::collections::VecDeque<(bool, Option<u32>)>>,
        /// 뜨기를 기다리는 앱(남은 들여다보기 수)
        pending: std::cell::RefCell<Vec<u32>>,
        table: std::cell::RefCell<Vec<Proc>>,
        next_pid: std::cell::Cell<u32>,
        subs_per_look: bool,
        rename_ok: bool,
        log: std::cell::RefCell<Vec<String>>,
    }
    impl Fake {
        fn new(alive: u32, opens: &[(bool, Option<u32>)], rename_ok: bool) -> Fake {
            Fake::with(alive, opens, rename_ok, &[], false)
        }
        fn with(alive: u32, opens: &[(bool, Option<u32>)], rename_ok: bool, resident: &[Proc], subs_per_look: bool) -> Fake {
            Fake {
                alive: alive.into(),
                opens: std::cell::RefCell::new(opens.iter().copied().collect()),
                pending: Default::default(),
                table: std::cell::RefCell::new(resident.to_vec()),
                next_pid: 5000.into(),
                subs_per_look,
                rename_ok,
                log: Default::default(),
            }
        }
        fn spawn(&self, sub: bool) {
            let pid = self.next_pid.get();
            self.next_pid.set(pid + 1);
            self.table.borrow_mut().push(Proc { pid, sub });
        }
        fn log(&self) -> Vec<String> {
            self.log.borrow().iter().filter(|l| l.as_str() != "sleep").cloned().collect()
        }
        fn name(p: &Path) -> String {
            p.file_name().unwrap().to_string_lossy().into_owned()
        }
    }
    impl RelaunchIo for Fake {
        fn alive(&self, _pid: u32) -> bool {
            let n = self.alive.get();
            self.alive.set(n.saturating_sub(1));
            self.log.borrow_mut().push(if n > 0 { "alive".into() } else { "gone".into() });
            n > 0
        }
        fn open(&self, bundle: &Path) -> bool {
            let (ok, seen) = self.opens.borrow_mut().pop_front().unwrap_or((true, Some(0)));
            self.log.borrow_mut().push(format!("open {}{}", Fake::name(bundle), if ok { "" } else { " (실패)" }));
            if let (true, Some(n)) = (ok, seen) {
                self.pending.borrow_mut().push(n);
            }
            ok
        }
        fn procs(&self, _bundle: &Path) -> Vec<Proc> {
            if self.subs_per_look {
                self.spawn(true);
            }
            let due = {
                let mut p = self.pending.borrow_mut();
                let due = p.iter().filter(|n| **n == 0).count();
                p.retain(|n| *n > 0);
                p.iter_mut().for_each(|n| *n -= 1);
                due
            };
            for _ in 0..due {
                self.spawn(false);
            }
            self.table.borrow().clone()
        }
        fn rename(&self, from: &Path, to: &Path) -> bool {
            self.log.borrow_mut().push(format!("rename {} -> {}", Fake::name(from), Fake::name(to)));
            self.rename_ok
        }
        fn restored(&self) {
            self.log.borrow_mut().push("restored".into());
        }
        fn sleep(&self, _d: std::time::Duration) {
            self.log.borrow_mut().push("sleep".into());
        }
    }

    const NEW: &str = "/Applications/Conoti AI.app";
    const OLD: &str = "/Applications/AI Inbox.app";

    fn relaunch(f: &Fake) -> Relaunch {
        relaunch_bundle(f, 4242, Path::new(NEW), Path::new(OLD))
    }

    /// 앞 프로세스가 끝난 뒤에야 열고(단일 실행 — 살아 있는 동안 열면 그쪽으로 넘어가 끝난다), 새 번들 실행 파일로 도는 프로세스가
    /// 보여야 성공으로 친다(`open` 종료 코드만 믿지 않는다)
    #[test]
    fn relaunch_waits_for_exit_and_confirms_the_new_process() {
        let f = Fake::new(3, &[(true, Some(2))], true);
        assert_eq!(relaunch(&f), Relaunch::New);
        assert_eq!(f.log(), vec!["alive", "alive", "alive", "gone", "open Conoti AI.app"]);
        // 처음엔 늦게 떠서 못 봤다 → 다시 열기(이미 떠 있으면 앞으로 가져올 뿐)
        let f = Fake::new(0, &[(true, None), (true, Some(1))], true);
        assert_eq!(relaunch(&f), Relaunch::New);
        assert_eq!(f.log(), vec!["gone", "open Conoti AI.app", "open Conoti AI.app"]);
    }

    /// 실측 8번 중 1번: `open` 은 성공했는데 새 프로세스가 뜨지 않았다 — 세 번 시도해도 안 보이면 이름을 되돌리고(표식을 먼저) 옛 이름으로 띄운다
    #[test]
    fn relaunch_falls_back_to_the_old_name_when_the_new_app_never_shows_up() {
        let f = Fake::new(0, &[(true, None), (true, None), (true, None)], true);
        assert_eq!(relaunch(&f), Relaunch::Restored { opened: true });
        assert_eq!(
            f.log(),
            vec!["gone", "open Conoti AI.app", "open Conoti AI.app", "open Conoti AI.app", "rename Conoti AI.app -> AI Inbox.app", "restored", "open AI Inbox.app"]
        );
        // `open` 자체가 실패(종료 코드)해도 같다 — 실패한 열기 뒤에는 프로세스를 기다리지 않는다
        let f = Fake::new(0, &[(false, None), (false, None), (false, None), (true, None), (true, None), (true, None)], true);
        assert_eq!(relaunch(&f), Relaunch::Restored { opened: false }, "옛 이름으로도 안 뜨면 그 사실을 돌려준다");
        assert_eq!(f.log().iter().filter(|l| l.starts_with("open AI Inbox.app")).count(), 3);
        // 되돌리지도 못하면 새 이름 그대로 — 표식도, 옛 이름 열기도 없다
        let f = Fake::new(0, &[(false, None); 3], false);
        assert_eq!(relaunch(&f), Relaunch::Stranded);
        assert!(!f.log().iter().any(|l| l == "restored" || l.starts_with("open AI Inbox.app")));
    }

    /// 옛 번들에서 이미 돌던 상주 프로세스(`ai-inbox wake`·`ai-inbox channel`)는 폴더 이름이 바뀌면 새 경로로 보인다 — 그것을
    /// "새 이름으로 떴다"로 보면 안 된다. 열기 전에 찍은 pid 를 빼고 새 앱 프로세스가 없으면 실패 → 이름을 되돌린다(인자를 못 읽어 하위 명령인지
    /// 모르는 상주 프로세스여도 같다)
    #[test]
    fn relaunch_does_not_mistake_resident_processes_from_the_old_bundle_for_the_new_app() {
        let resident = [Proc { pid: 700, sub: true }, Proc { pid: 701, sub: false }];
        let f = Fake::with(0, &[(true, None), (true, None), (true, None)], true, &resident, false);
        assert_eq!(relaunch(&f), Relaunch::Restored { opened: true }, "상주 프로세스만 있고 새 앱이 없으면 되돌린다");
        assert_eq!(
            f.log(),
            vec!["gone", "open Conoti AI.app", "open Conoti AI.app", "open Conoti AI.app", "rename Conoti AI.app -> AI Inbox.app", "restored", "open AI Inbox.app"]
        );
        // 상주 프로세스가 있어도 새 앱이 뜨면 성공
        let f = Fake::with(0, &[(true, Some(3))], true, &resident, false);
        assert_eq!(relaunch(&f), Relaunch::New);
        // 옛 이름으로 되돌린 뒤에도 같은 기준 — 상주 프로세스만 보이면 "옛 이름으로도 안 떴다"
        let f = Fake::with(0, &[(true, None), (true, None), (true, None), (true, None), (true, None), (true, None)], true, &resident, false);
        assert_eq!(relaunch(&f), Relaunch::Restored { opened: false });
    }

    /// 확인하는 동안 훅이 새 경로로 띄운 하위 명령(`hook`·`wake` — 앱 창이 아니다)도 "떴다"가 아니다
    #[test]
    fn relaunch_does_not_count_hook_processes_spawned_from_the_new_path() {
        let f = Fake::with(0, &[(true, None), (true, None), (true, None)], true, &[], true);
        assert_eq!(relaunch(&f), Relaunch::Restored { opened: true });
        let f = Fake::with(0, &[(true, Some(5))], true, &[], true);
        assert_eq!(relaunch(&f), Relaunch::New, "하위 명령 사이에서도 새 앱은 알아본다");
    }

    /// 열기 전 pid 는 **첫 열기 전에 한 번만** 찍는다 — 첫 열기로 늦게(한 번의 확인 시간 뒤) 뜬 앱을 다시 열기 뒤에 알아본다
    #[test]
    fn relaunch_counts_an_app_from_the_first_open_that_shows_up_after_a_reopen() {
        let f = Fake::new(0, &[(true, Some(SEE_POLLS + 5)), (true, None)], true);
        assert_eq!(relaunch(&f), Relaunch::New);
        assert_eq!(f.log(), vec!["gone", "open Conoti AI.app", "open Conoti AI.app"]);
    }

    #[test]
    fn launched_needs_a_new_non_subcommand_process() {
        let p = |pid, sub| Proc { pid, sub };
        assert!(!launched(&[], &[]));
        assert!(launched(&[], &[p(1, false)]));
        assert!(!launched(&[1], &[p(1, false)]), "열기 전에 있던 것");
        assert!(!launched(&[], &[p(2, true)]), "하위 명령");
        assert!(launched(&[1, 2], &[p(1, false), p(2, true), p(3, false)]));
    }

    /// 하위 명령 목록이 main.rs 의 분기와 같다 — 하나라도 빠지면 그 하위 명령 프로세스를 "앱이 떴다"로 볼 수 있다
    #[test]
    fn subcommand_list_matches_main_dispatch() {
        let main = include_str!("main.rs");
        let re = regex::Regex::new(r#"Some\("([a-z-]+)"\)\s*=>"#).unwrap();
        let mut found: Vec<&str> = re.captures_iter(main).map(|c| c.get(1).unwrap().as_str()).collect();
        assert!(main.contains("Some(ai_inbox_lib::rename::RELAUNCH_CMD) =>"));
        found.push(RELAUNCH_CMD);
        found.sort_unstable();
        let mut list = CLI_SUBCOMMANDS.to_vec();
        list.sort_unstable();
        assert_eq!(found, list);
        assert!(is_subcommand(Some("wake")) && is_subcommand(Some("channel")) && is_subcommand(Some(RELAUNCH_CMD)));
        assert!(!is_subcommand(None) && !is_subcommand(Some("-psn_0_12345")) && !is_subcommand(Some("--minimized")), "인자 없음·그 밖 = 앱");
    }

    /// `KERN_PROCARGS2` 버퍼 풀기 — argc · 실행 파일 경로 · NUL 채움 · argv · (환경 변수는 읽지 않는다)
    #[test]
    fn procargs_buffer_is_parsed_into_argv() {
        let exe = b"/Applications/Conoti AI.app/Contents/MacOS/ai-inbox";
        let buf = |argc: i32, argv: &[&[u8]]| {
            let mut b = argc.to_ne_bytes().to_vec();
            b.extend_from_slice(exe);
            b.extend_from_slice(&[0, 0, 0, 0]);
            for a in argv {
                b.extend_from_slice(a);
                b.push(0);
            }
            b.extend_from_slice(b"HOME=/x\0");
            b
        };
        let argv0: &[u8] = exe;
        assert_eq!(parse_procargs(&buf(2, &[argv0, b"wake"])), Some(vec![String::from_utf8(exe.to_vec()).unwrap(), "wake".into()]));
        assert_eq!(parse_procargs(&buf(1, &[argv0])).map(|a| a.len()), Some(1), "앱(인자 없음)");
        assert_eq!(parse_procargs(&buf(3, &[argv0, b"channel", "공백 있는 인자".as_bytes()])).unwrap()[2], "공백 있는 인자");
        assert_eq!(parse_procargs(&buf(0, &[])), Some(vec![]));
        assert_eq!(parse_procargs(&[1, 0]), None, "짧은 버퍼");
        assert_eq!(parse_procargs(&(-1i32).to_ne_bytes()), None);
        assert_eq!(parse_procargs(&1i32.to_ne_bytes()), None, "경로 끝이 없다");
    }

    /// 앞 프로세스(이름을 바꾼 앱)는 도우미의 준비 신호를 받아야 끝난다 — 못 받으면 이름을 되돌리고 그대로 계속 뜬다
    #[test]
    fn the_old_process_only_exits_after_the_helper_says_ready() {
        assert!(relaunch_ready(&format!("{RELAUNCH_READY}\n")));
        assert!(!relaunch_ready(""), "도우미가 아무 말 없이 끝났다(실행 실패)");
        assert!(!relaunch_ready("error\n"));
    }

    /// 실제 프로세스 목록에서 실행 파일 경로로 찾는다(libproc) — 이 시험 프로세스 자신을 경로 끝으로 찾고, 빼라고 하면 못 찾는다.
    /// 인자(`KERN_PROCARGS2`)는 이 프로세스가 받은 그대로 읽힌다
    #[cfg(target_os = "macos")]
    #[test]
    fn process_scan_finds_a_running_executable_by_path_tail() {
        let exe = std::env::current_exe().unwrap();
        let tail: PathBuf = exe.components().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
        let me = std::process::id();
        let found = exe_procs(&tail, &[]);
        let mine = found.iter().find(|p| p.pid == me).unwrap_or_else(|| panic!("{}", tail.display()));
        let args: Vec<String> = std::env::args().collect();
        assert_eq!(mine.sub, is_subcommand(args.get(1).map(String::as_str)));
        assert_eq!(proc_args(me as libc::pid_t, &mut Vec::new()), Some(args), "인자를 그대로 읽는다");
        assert!(!exe_procs(&tail, &[me]).iter().any(|p| p.pid == me), "뺀 pid");
        assert!(exe_procs(Path::new("없는 앱.app/Contents/MacOS/ai-inbox"), &[]).is_empty());
    }

    #[test]
    fn bundle_rename_is_tried_once_per_version_and_never_after_a_success() {
        assert!(bundle_attempt_allowed(None, "0.12.0"));
        assert!(!bundle_attempt_allowed(Some("attempt:0.12.0"), "0.12.0"), "바꾸던 중 멈췄으면 같은 판에서 다시 하지 않는다");
        assert!(!bundle_attempt_allowed(Some("failed:0.12.0:permission"), "0.12.0"));
        assert!(bundle_attempt_allowed(Some("failed:0.12.0:permission"), "0.12.1"), "다음 판에서 한 번 더");
        assert!(!bundle_attempt_allowed(Some("renamed:0.12.0"), "0.13.0"), "사용자가 되돌렸으면 다시 바꾸지 않는다");
        let ch = ChannelStale { registered: "/x/ai-inbox".into(), fix_command: "c".into() };
        assert!(whats_new_note(Some("renamed:0.12.0"), "0.12.0", None).unwrap().contains("Conoti AI.app"));
        assert!(whats_new_note(Some("failed:0.12.0:permission"), "0.12.0", None).unwrap().contains("그대로입니다"));
        assert_eq!(whats_new_note(Some("renamed:0.12.0"), "0.12.1", None), None, "지난 판의 일은 다시 알리지 않는다");
        assert_eq!(whats_new_note(None, "0.12.0", None), None);
        assert!(whats_new_note(None, "0.12.0", Some(&ch)).unwrap().contains("다시 등록"));
    }
}
