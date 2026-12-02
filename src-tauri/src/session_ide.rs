//! IDE 통합 터미널에 바로 넣기(0.14.0) — VS Code 계열 IDE(VS Code · Cursor · Windsurf · VSCodium …)의 보조 확장 "Conoti AI — 터미널 세션 연결"
//! (원본 `ide/vscode/`)과 이 앱 사이의 **얇은 통로**. 규격 docs/IDE-BRIDGE.md · 보안 SECURITY.md "IDE 확장 연결".
//!
//! - 확장은 IDE 창마다 앱 데이터 폴더의 `ide-bridge/<앱>-<pid>.json`(600 · 폴더 700)에 자기 소켓(본인 전용 유닉스 소켓)과 토큰(무작위 32바이트)을
//!   알린다. 앱은 그 파일을 읽어 요청마다 토큰을 싣는다. 네트워크 포트는 없다.
//! - 확장이 하는 일은 넷뿐이다: `find`(그 PID 의 조상 셸인 터미널) · `screen`(그 터미널 화면 글 — 셸 통합의 명령 출력을 xterm 엔진에 먹여 다시 만든 것) ·
//!   `text`(글자 그대로 — 제어 글자 없음) · `key`(Enter · Shift+Tab · Ctrl+S · Backspace · Escape). **언제 무엇을 넣을지는 tmux 와 똑같이 이 앱이 정한다**
//!   (`session_live` — 쉬는 세션에만 · 확인 창이면 멈춤 · 쓰던 글 보관 · 모드 이름표를 읽으며 Shift+Tab). 그래서 [`IdeTerm`] 은 `session_live::Term` 이다.
//! - 확장이 화면을 읽을 수 있는 건 **확장이 켜진 뒤 셸 통합이 알린 명령**뿐이다(그 전에 시작한 세션 · 셸 통합이 꺼진 터미널은 읽지 못해 넣지 않는다).
//! - 확장 설치는 사용자가 PC 설정에서 누를 때만(`<IDE CLI> --install-extension <vsix>`) — 앱이 확장 파일(vsix)을 원본에서 그 자리에서 묶는다([`vsix`]).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

/// 앱 데이터 폴더 안 알림 폴더 이름(확장 `lib/bridge.js` 의 `DIR_NAME`)
pub const DIR: &str = "ide-bridge";
/// 통로 규격 판(확장 `PROTO`)
pub const PROTO: i64 = 1;
/// 확장 식별자(`<publisher>.<name>`) — 설치 폴더 이름 `conoti.conoti-ide-bridge-<판>`
pub const EXT_ID: &str = "conoti.conoti-ide-bridge";
const FILE_MAX: u64 = 8 * 1024;
const REPLY_MAX: u64 = 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_millis(3000);

pub fn dir() -> PathBuf {
    crate::paths::data_dir().join(DIR)
}

// ── 알림 파일 ────────────────────────────────────────────────────────────────

/// 열려 있는 IDE 창 하나(확장이 알린 것)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bridge {
    /// IDE 이름(`vscode.env.appName` — "Visual Studio Code" · "Cursor" …)
    pub ide: String,
    /// IDE 종류(`vscode.env.uriScheme` — vscode · cursor · windsurf · vscodium …)
    pub app: String,
    /// 확장 판
    pub ext: String,
    pub pid: i64,
    pub sock: PathBuf,
    token: String,
}

fn short(v: &Value, k: &str, max: usize) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| s.chars().count() <= max && !s.chars().any(char::is_control)).map(str::to_string)
}

/// 알림 파일 한 장 — 형식이 맞고 그 창(PID)이 살아 있을 때만
pub fn parse_file(text: &str) -> Option<Bridge> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("v").and_then(Value::as_i64) != Some(PROTO) {
        return None;
    }
    let pid = v.get("pid").and_then(Value::as_i64).filter(|&p| p > 1)?;
    let token = short(&v, "token", 64).filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let sock = PathBuf::from(short(&v, "sock", 300)?);
    if !sock.is_absolute() && !sock.to_string_lossy().starts_with(r"\\.\pipe\") {
        return None;
    }
    let app = short(&v, "app", 24).filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))?;
    Some(Bridge { ide: short(&v, "ide", 64).unwrap_or_default(), app, ext: short(&v, "ext", 16).unwrap_or_default(), pid, sock, token })
}

/// 본인 것이고 남이 못 읽는가(폴더 700 · 파일 600 — 남이 쓸 수 있는 자리의 알림 파일은 믿지 않는다)
#[cfg(unix)]
fn private(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid 는 실패하지 않는다
    m.uid() == unsafe { libc::getuid() } && m.mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn private(_m: &std::fs::Metadata) -> bool {
    true
}

/// 알림 폴더의 열린 창들(이름 차례) — 살아 있는 PID 만
pub fn bridges_in(dir: &Path) -> Vec<Bridge> {
    let Ok(dm) = std::fs::symlink_metadata(dir) else { return vec![] };
    if !dm.is_dir() || !private(&dm) {
        return vec![];
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json")).collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|p| {
            let m = std::fs::symlink_metadata(&p).ok()?;
            if !m.is_file() || m.len() > FILE_MAX || !private(&m) {
                return None;
            }
            parse_file(&std::fs::read_to_string(&p).ok()?)
        })
        .filter(|b| crate::ingest::pid_alive(b.pid))
        .collect()
}

// ── 요청 ─────────────────────────────────────────────────────────────────────

/// 한 요청 — `ok:true` 면 응답 전체, 아니면 확장이 돌려준 오류 이름(`no_screen` 등)
#[cfg(unix)]
pub fn call(b: &Bridge, mut req: Value) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixStream;
    if let Some(o) = req.as_object_mut() {
        o.insert("v".into(), json!(PROTO));
        o.insert("token".into(), json!(b.token));
    }
    let mut s = UnixStream::connect(&b.sock).map_err(|_| "connect".to_string())?;
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    let mut line = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    line.push(b'\n');
    s.write_all(&line).map_err(|_| "write".to_string())?;
    let mut buf = Vec::new();
    BufReader::new(s.take(REPLY_MAX)).read_until(b'\n', &mut buf).map_err(|_| "read".to_string())?;
    let v: Value = serde_json::from_slice(&buf).map_err(|_| "reply".to_string())?;
    if v.get("ok") == Some(&Value::Bool(true)) {
        Ok(v)
    } else {
        Err(v.get("error").and_then(Value::as_str).unwrap_or("error").chars().take(40).collect())
    }
}

#[cfg(not(unix))]
pub fn call(_b: &Bridge, _req: Value) -> Result<Value, String> {
    Err("unsupported".into())
}

/// 확장이 보여 주는 IDE 터미널 하나 — `session_live` 가 tmux 창과 똑같이 다룬다
#[derive(Clone, Debug)]
pub struct IdeTerm {
    pub bridge: Bridge,
    pub id: String,
}

impl crate::session_live::Term for IdeTerm {
    fn screen(&self) -> Option<String> {
        let v = call(&self.bridge, json!({"op": "screen", "id": self.id})).ok()?;
        v.get("text").and_then(Value::as_str).map(str::to_string)
    }
    fn text(&self, s: &str) -> bool {
        call(&self.bridge, json!({"op": "text", "id": self.id, "data": s})).is_ok()
    }
    fn key(&self, k: &str) -> bool {
        call(&self.bridge, json!({"op": "key", "id": self.id, "key": k})).is_ok()
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn via(&self) -> &'static str {
        "ide"
    }
    fn history(&self) -> Option<String> {
        // 옛 확장(0.1.0 전 규격)은 모르는 칸을 무시하고 화면만 준다
        let v = call(&self.bridge, json!({"op": "screen", "id": self.id, "history": HISTORY})).ok()?;
        v.get("text").and_then(Value::as_str).map(str::to_string)
    }
}

/// 결과 문구를 셀 때 화면 위로 더 받는 줄 수
const HISTORY: u32 = 300;

/// 그 세션이 도는 IDE 터미널
#[derive(Clone, Debug)]
pub struct Found {
    pub term: IdeTerm,
    /// IDE 이름(확장이 알린 것)
    pub ide: String,
    /// 확장이 그 터미널 화면을 읽고 있나(= 넣을 수 있나)
    pub screen: bool,
    /// 못 읽으면 그 까닭(`untracked` · `no_shell_integration` · `no_size` · `starting` …)
    pub why: Option<String>,
}

fn found_of(b: &Bridge, v: &Value) -> Option<Found> {
    let t = v.get("term").filter(|t| t.is_object())?;
    let id = t.get("id").and_then(Value::as_str).filter(|s| s.len() <= 32 && s.bytes().all(|c| c.is_ascii_alphanumeric()))?;
    let screen = t.get("screen") == Some(&Value::Bool(true));
    let why = (!screen).then(|| short(t, "why", 32).unwrap_or_else(|| "unknown".into()));
    Some(Found { term: IdeTerm { bridge: b.clone(), id: id.to_string() }, ide: b.ide.clone(), screen, why })
}

/// 열린 IDE 창들에 그 PID 들(대상과 조상) 중 하나가 셸인 터미널을 묻는다 — 처음 찾은 것
pub fn find_in(dir: &Path, pids: &[i64]) -> Option<Found> {
    if pids.is_empty() {
        return None;
    }
    bridges_in(dir).iter().find_map(|b| call(b, json!({"op": "find", "pids": pids})).ok().and_then(|v| found_of(b, &v)))
}

/// 그 PID 와 조상들(가까운 차례 · 최대 16 · PID 1 앞까지)
pub fn ancestors(pid: i64) -> Vec<i64> {
    let mut out = Vec::new();
    let mut p = pid;
    for _ in 0..16 {
        if p <= 1 || out.contains(&p) {
            break;
        }
        out.push(p);
        let Some(pp) = Command::new("/bin/ps")
            .args(["-o", "ppid=", "-p", &p.to_string()])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok())
        else {
            break;
        };
        p = pp;
    }
    out
}

/// 그 프로세스(Claude Code)가 도는 IDE 터미널 — 확장이 연결된 창에서
pub fn find(pid: i64) -> Option<Found> {
    if cfg!(windows) {
        return None;
    }
    find_in(&dir(), &ancestors(pid))
}

/// 보기의 `ide_ext` 값 — 화면을 못 읽는 까닭을 짧은 이름으로(`ok` 는 부르는 쪽이)
pub fn why_code(why: Option<&str>) -> &'static str {
    match why {
        Some("untracked") => "untracked",
        Some("no_shell_integration") => "no_shell_integration",
        _ => "unreadable",
    }
}

/// 확장이 그 터미널을 읽지 못할 때 사람이 읽는 한 줄(바로 넣기의 `reason`)
pub fn why_text(why: Option<&str>, ide: &str) -> String {
    let ide = if ide.is_empty() { "IDE" } else { ide };
    match why {
        Some("untracked") => format!(
            "{ide} 확장이 켜지기 전에 시작한 세션이라 화면을 읽지 못해 넣지 않았습니다 — 그 터미널에서 Claude Code 를 다시 시작하면(이어 실행) 바로 넣습니다 · 지금은 다음 이어 실행 때 붙습니다"
        ),
        Some("no_shell_integration") => format!(
            "{ide} 터미널의 셸 통합이 꺼져 있어 화면을 읽지 못해 넣지 않았습니다(설정 terminal.integrated.shellIntegration.enabled) — 다음 이어 실행 때 붙습니다"
        ),
        Some("no_size") => format!("{ide} 터미널의 크기를 읽지 못해 화면을 다시 만들 수 없어 넣지 않았습니다 — 다음 이어 실행 때 붙습니다"),
        _ => format!("{ide} 터미널 화면을 아직 읽지 못해 넣지 않았습니다 — 다음 이어 실행 때 붙습니다"),
    }
}

// ── IDE 찾기 · 확장 설치 ──────────────────────────────────────────────────────

/// 확장을 넣을 수 있는 VS Code 계열 IDE
#[derive(Clone, Copy, Debug)]
pub struct IdeKind {
    pub id: &'static str,
    pub name: &'static str,
    /// macOS 앱 묶음 이름
    pub bundle: &'static str,
    /// 명령줄 도구 이름(묶음 안 `Contents/Resources/app/bin/<이름>` · PATH)
    pub cli: &'static str,
    /// 사용자 확장 폴더(홈 기준)
    pub ext_dir: &'static str,
    /// `vscode.env.uriScheme` — 알림 파일의 `app`
    pub scheme: &'static str,
}

pub const IDES: [IdeKind; 5] = [
    IdeKind { id: "code", name: "VS Code", bundle: "Visual Studio Code.app", cli: "code", ext_dir: ".vscode/extensions", scheme: "vscode" },
    IdeKind { id: "cursor", name: "Cursor", bundle: "Cursor.app", cli: "cursor", ext_dir: ".cursor/extensions", scheme: "cursor" },
    IdeKind { id: "windsurf", name: "Windsurf", bundle: "Windsurf.app", cli: "windsurf", ext_dir: ".windsurf/extensions", scheme: "windsurf" },
    IdeKind { id: "codium", name: "VSCodium", bundle: "VSCodium.app", cli: "codium", ext_dir: ".vscode-oss/extensions", scheme: "vscodium" },
    IdeKind {
        id: "code-insiders",
        name: "VS Code Insiders",
        bundle: "Visual Studio Code - Insiders.app",
        cli: "code-insiders",
        ext_dir: ".vscode-insiders/extensions",
        scheme: "vscode-insiders",
    },
];

/// 터미널 이름(`session_live::host_name`)이 확장으로 넣을 수 있는 IDE 인가
pub fn vscode_family(host: &str) -> bool {
    matches!(host, "VS Code" | "Cursor" | "Windsurf" | "VSCodium" | "Trae" | "Kiro" | "Positron")
}

/// 그 IDE 의 명령줄 도구 — 앱 묶음 안(/Applications · ~/Applications)을 먼저, 없으면 PATH
pub fn cli_of(k: &IdeKind, home: &Path, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        for root in [PathBuf::from("/Applications"), home.join("Applications")] {
            let p = root.join(k.bundle).join("Contents/Resources/app/bin").join(k.cli);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if cfg!(windows) {
        return None;
    }
    let mut dirs: Vec<PathBuf> = path_env.map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    for d in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/snap/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter().map(|d| d.join(k.cli)).find(|p| p.is_file())
}

/// 그 IDE 에 설치된 이 확장의 판(설치 폴더 `conoti.conoti-ide-bridge-<판>` — 지우기 예약(`.obsolete`)된 것은 뺀다)
pub fn installed_in(ext_dir: &Path) -> Option<String> {
    let obsolete: Value =
        std::fs::read_to_string(ext_dir.join(".obsolete")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let prefix = format!("{EXT_ID}-");
    let mut vers: Vec<(Vec<u64>, String)> = std::fs::read_dir(ext_dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ver = name.strip_prefix(&prefix)?.to_string();
            if obsolete.get(&name).and_then(Value::as_bool) == Some(true) || !e.path().join("package.json").is_file() {
                return None;
            }
            let key: Vec<u64> = ver.split(['.', '-']).map(|x| x.parse().unwrap_or(0)).collect();
            Some((key, ver))
        })
        .collect();
    vers.sort();
    vers.pop().map(|(_, v)| v)
}

/// 이 앱이 묶어 넣는 확장의 판(`ide/vscode/package.json`)
pub fn bundled_version() -> String {
    serde_json::from_slice::<Value>(EXT_PACKAGE_JSON).ok().and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
}

/// PC 설정 "IDE 확장" 한 줄
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct IdeRow {
    pub id: &'static str,
    pub name: &'static str,
    /// 명령줄 도구를 찾았나(설치 단추를 쓸 수 있나)
    pub cli: bool,
    /// 설치된 확장 판(없으면 없음)
    pub installed: Option<String>,
    /// 이 앱이 넣는 판
    pub bundled: String,
    /// 지금 이 앱과 연결된 그 IDE 창 수
    pub connected: usize,
}

pub fn rows(home: &Path, path_env: Option<&std::ffi::OsStr>, bridges: &[Bridge]) -> Vec<IdeRow> {
    let bundled = bundled_version();
    IDES.iter()
        .filter_map(|k| {
            let cli = cli_of(k, home, path_env).is_some();
            let installed = installed_in(&home.join(k.ext_dir));
            let connected = bridges.iter().filter(|b| b.app == k.scheme).count();
            // 이 PC 에 없는 IDE 는 줄을 만들지 않는다(설치된 확장·연결된 창이 있으면 보인다)
            (cli || installed.is_some() || connected > 0).then(|| IdeRow { id: k.id, name: k.name, cli, installed, bundled: bundled.clone(), connected })
        })
        .collect()
}

/// 확장을 그 IDE 에 넣는다 — 사용자가 PC 설정에서 누를 때만. 확장 파일은 임시 폴더에 묶어 두고 끝나면 지운다
pub fn install(id: &str) -> Result<String, String> {
    if cfg!(windows) {
        return Err("Windows 에서는 아직 IDE 확장을 넣지 않습니다(IDE 터미널에 바로 넣기도 아직 macOS·Linux 만)".into());
    }
    let k = IDES.iter().find(|k| k.id == id).ok_or("모르는 IDE 입니다")?;
    let home = dirs::home_dir().unwrap_or_default();
    let cli = cli_of(k, &home, std::env::var_os("PATH").as_deref())
        .ok_or_else(|| format!("{} 명령줄 도구({})를 찾지 못했습니다 — {} 의 명령 팔레트에서 \"Shell Command: Install '{}' command in PATH\" 를 실행한 뒤 다시 누르세요", k.name, k.cli, k.name, k.cli))?;
    let tmp = write_vsix_tmp(&crate::paths::data_dir()).map_err(|e| format!("확장 파일을 쓰지 못했습니다: {e}"))?;
    let out = Command::new(&cli)
        .arg("--install-extension")
        .arg(&tmp)
        .arg("--force")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    let _ = std::fs::remove_file(&tmp);
    let out = out.map_err(|e| format!("{} 를 실행하지 못했습니다: {e}", k.cli))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).lines().map(str::trim).find(|l| !l.is_empty()).map(|l| crate::text::clip(l, 200)).unwrap_or_default();
    if out.status.success() {
        Ok(format!(
            "{}에 확장을 넣었습니다({}) — 열려 있는 창은 확장이 켜지면(필요하면 'Developer: Reload Window') 연결되고, 그 뒤 시작한 Claude Code 세션부터 바로 넣습니다",
            k.name,
            bundled_version()
        ))
    } else {
        let e = text(&out.stderr);
        Err(format!("{} 가 확장을 받지 않았습니다: {}", k.name, if e.is_empty() { text(&out.stdout) } else { e }))
    }
}

/// 확장 파일을 데이터 폴더(본인 전용 700) 아래 새 이름으로 쓴다 — 공유 임시 폴더(`/tmp`)에 짐작할 수 있는 이름으로 쓰면 다른 사용자가 미리 놓은
/// 링크를 따라 엉뚱한 파일을 덮을 수 있다. 무작위 이름 + 새로 만들 때만(`create_new` — 있는 파일·링크는 따르지 않고 실패) + 600
pub fn write_vsix_tmp(data: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let dir = data.join("ide-vsix");
    crate::paths::ensure_private_dir(&dir);
    let p = dir.join(format!("conoti-ide-bridge-{}-{}.vsix", bundled_version(), crate::relay::hex(&crate::relay::random::<8>())));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&p)?;
    f.write_all(&vsix())?;
    Ok(p)
}

// ── 확장 파일(vsix) 묶기 — 원본(`ide/vscode/`)을 그대로 ───────────────────────────

const EXT_PACKAGE_JSON: &[u8] = include_bytes!("../../ide/vscode/package.json");
const LICENSE: &[u8] = include_bytes!("../../LICENSE");

/// vsix 에 넣는 파일(zip 안 경로, 내용) — 시험(`ide/vscode` 원본과 같은지)·설치가 같은 목록을 쓴다
pub const EXT_FILES: [(&str, &[u8]); 11] = [
    ("extension/package.json", EXT_PACKAGE_JSON),
    ("extension/package.nls.json", include_bytes!("../../ide/vscode/package.nls.json")),
    ("extension/package.nls.ko.json", include_bytes!("../../ide/vscode/package.nls.ko.json")),
    ("extension/extension.js", include_bytes!("../../ide/vscode/extension.js")),
    ("extension/lib/bridge.js", include_bytes!("../../ide/vscode/lib/bridge.js")),
    ("extension/lib/keys.js", include_bytes!("../../ide/vscode/lib/keys.js")),
    ("extension/lib/screen.js", include_bytes!("../../ide/vscode/lib/screen.js")),
    ("extension/lib/tty.js", include_bytes!("../../ide/vscode/lib/tty.js")),
    ("extension/vendor/xterm-headless.js", include_bytes!("../../ide/vscode/vendor/xterm-headless.js")),
    ("extension/vendor/addon-unicode11.js", include_bytes!("../../ide/vscode/vendor/addon-unicode11.js")),
    ("extension/vendor/LICENSE-xterm.txt", include_bytes!("../../ide/vscode/vendor/LICENSE-xterm.txt")),
];

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `extension.vsixmanifest` — package.json 의 이름·판·발행자·엔진과 영어 이름·설명(package.nls.json)으로
fn vsix_manifest() -> String {
    let pkg: Value = serde_json::from_slice(EXT_PACKAGE_JSON).unwrap_or(Value::Null);
    let nls: Value = serde_json::from_slice(EXT_FILES[1].1).unwrap_or(Value::Null);
    let s = |v: &Value, k: &str| xml_escape(v.get(k).and_then(Value::as_str).unwrap_or(""));
    let engine = xml_escape(pkg.pointer("/engines/vscode").and_then(Value::as_str).unwrap_or("*"));
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">
  <Metadata>
    <Identity Language="en-US" Id="{name}" Version="{ver}" Publisher="{publisher}" />
    <DisplayName>{display}</DisplayName>
    <Description xml:space="preserve">{desc}</Description>
    <Tags></Tags>
    <Categories>Other</Categories>
    <GalleryFlags>Public</GalleryFlags>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{engine}" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionDependencies" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionPack" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />
      <Property Id="Microsoft.VisualStudio.Code.LocalizedLanguages" Value="" />
    </Properties>
    <License>extension/LICENSE.txt</License>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code"/>
  </Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />
    <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE.txt" Addressable="true" />
  </Assets>
</PackageManifest>
"#,
        name = s(&pkg, "name"),
        ver = s(&pkg, "version"),
        publisher = s(&pkg, "publisher"),
        display = s(&nls, "displayName"),
        desc = s(&nls, "description"),
    )
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension=".json" ContentType="application/json"/><Default Extension=".js" ContentType="application/javascript"/><Default Extension=".txt" ContentType="text/plain"/><Default Extension=".vsixmanifest" ContentType="text/xml"/></Types>
"#;

/// vsix 에 들어가는 파일 전부(차례 그대로)
pub fn vsix_entries() -> Vec<(String, Vec<u8>)> {
    let mut v = vec![
        ("extension.vsixmanifest".to_string(), vsix_manifest().into_bytes()),
        ("[Content_Types].xml".to_string(), CONTENT_TYPES.as_bytes().to_vec()),
    ];
    v.extend(EXT_FILES.iter().map(|(n, b)| (n.to_string(), b.to_vec())));
    v.push(("extension/LICENSE.txt".to_string(), LICENSE.to_vec()));
    v
}

/// 확장 파일(vsix = zip · 압축 없음 · 시각 고정 — 같은 원본이면 같은 바이트)
pub fn vsix() -> Vec<u8> {
    zip_stored(&vsix_entries())
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut c: u32 = 0xFFFF_FFFF;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// 압축 없는 zip(이름은 UTF-8 표시 · 시각 1980-01-01)
pub fn zip_stored(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    const DOS_DATE: u16 = (1 << 5) | 1; // 1980-01-01
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let off = out.len() as u32;
        let crc = crc32(data);
        let (n, len) = (name.as_bytes(), data.len() as u32);
        let mut local = Vec::with_capacity(30 + n.len());
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes()); // 필요 판
        local.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 이름
        local.extend_from_slice(&0u16.to_le_bytes()); // 압축 없음
        local.extend_from_slice(&0u16.to_le_bytes()); // 시각
        local.extend_from_slice(&DOS_DATE.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&(n.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(n);
        out.extend_from_slice(&local);
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // 만든 판
        central.extend_from_slice(&local[4..30]);
        central.extend_from_slice(&0u16.to_le_bytes()); // 설명 길이
        central.extend_from_slice(&0u16.to_le_bytes()); // 디스크
        central.extend_from_slice(&0u16.to_le_bytes()); // 내부 속성
        central.extend_from_slice(&0u32.to_le_bytes()); // 외부 속성
        central.extend_from_slice(&off.to_le_bytes());
        central.extend_from_slice(n);
    }
    let cd_off = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

// ── Tauri 명령(PC 설정 "IDE 확장") ───────────────────────────────────────────

#[tauri::command]
pub fn ide_ext_list() -> Vec<IdeRow> {
    if cfg!(windows) {
        return vec![];
    }
    rows(&dirs::home_dir().unwrap_or_default(), std::env::var_os("PATH").as_deref(), &bridges_in(&dir()))
}

/// 사용자가 누른 IDE 에 확장을 넣는다(수십 초 걸릴 수 있어 화면 스레드 밖에서)
#[tauri::command]
pub async fn ide_ext_install(id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || install(&id)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
#[path = "session_ide_tests.rs"]
mod tests;
