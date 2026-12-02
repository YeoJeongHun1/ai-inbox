//! 터미널에서 작업 폴더 열기 — 고른 세션의 작업 폴더를 사용자의 터미널 앱으로 연다(앱 안에 터미널을 넣지 않는다).
//!
//! - 폴더는 화면이 넘기지 않는다: 세션 id 로 DB 에서 찾는다(마지막 요청의 `cwd`, 없으면 세션의 `project_dir`).
//!   그래서 화면이 아무 경로나 열게 만들 수 없다.
//! - 절대 경로 · 실제로 있는 폴더인지 확인하고 정규화(심볼릭 링크·`..` 풀기)한 뒤 연다.
//! - 실행은 셸을 거치지 않는다: macOS 는 `/usr/bin/open -a <앱> <폴더>` 를 인자 배열로, Windows 는 `cmd.exe` 를 새 콘솔로
//!   띄우고 작업 폴더만 정한다. 터미널 앱은 정해 둔 목록에서만 고른다(`TerminalApp`).
//! - 폰 RPC 로는 열지 않는다(이 PC 화면 전용 명령 · 시험이 relay 에 이 이름이 없는지 확인).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

/// 고를 수 있는 터미널 앱 — 화면이 넘기는 id 와 macOS 앱 이름
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalApp {
    Terminal,
    ITerm,
    Warp,
    Ghostty,
}

impl TerminalApp {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "terminal" => Some(Self::Terminal),
            "iterm" => Some(Self::ITerm),
            "warp" => Some(Self::Warp),
            "ghostty" => Some(Self::Ghostty),
            _ => None,
        }
    }

    /// `open -a` 에 넘기는 앱 이름
    pub fn mac_name(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::ITerm => "iTerm",
            Self::Warp => "Warp",
            Self::Ghostty => "Ghostty",
        }
    }
}

/// 세션의 작업 폴더(기록 그대로) — 마지막 요청의 cwd, 없으면 세션의 project_dir
pub fn session_dir(conn: &Connection, session_id: &str) -> Option<String> {
    let cwd: Option<String> = conn
        .query_row(
            "SELECT cwd FROM turn WHERE session_id = ?1 AND cwd IS NOT NULL AND cwd <> '' ORDER BY seq DESC LIMIT 1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    cwd.or_else(|| {
        conn.query_row("SELECT project_dir FROM session WHERE id = ?1", params![session_id], |r| r.get::<_, Option<String>>(0))
            .optional()
            .ok()
            .flatten()
            .flatten()
            .filter(|s| !s.is_empty())
    })
}

/// 열 폴더 확인·정규화 — 절대 경로이고 실제로 있는 폴더여야 한다
pub fn check_dir(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("이 세션의 작업 폴더가 기록에 없습니다".into());
    }
    let p = Path::new(raw);
    if !p.is_absolute() {
        return Err(format!("작업 폴더가 절대 경로가 아닙니다: {raw}"));
    }
    let real = std::fs::canonicalize(p).map_err(|_| format!("작업 폴더가 없습니다(옮기거나 지웠을 수 있습니다): {raw}"))?;
    if !real.is_dir() {
        return Err(format!("작업 폴더가 폴더가 아닙니다: {raw}"));
    }
    Ok(strip_verbatim(real))
}

/// Windows 의 정규화 경로 앞 `\\?\`(드라이브 경로일 때만)를 뗀다 — 작업 폴더로 넘길 수 있게. 다른 OS 는 그대로
fn strip_verbatim(p: PathBuf) -> PathBuf {
    if cfg!(windows) {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.as_bytes().get(1) == Some(&b':') {
                return PathBuf::from(rest.to_string());
            }
        }
    }
    p
}

/// macOS 실행 — 프로그램과 인자 배열(셸 문자열이 아니다). 폴더는 정규화한 절대 경로라 `-` 로 시작하지 않는다
pub fn mac_command(app: TerminalApp, dir: &Path) -> (&'static str, Vec<OsString>) {
    ("/usr/bin/open", vec![OsString::from("-a"), OsString::from(app.mac_name()), dir.as_os_str().to_os_string()])
}

/// `open` 이 실패했을 때의 안내 — 앱이 없으면 다른 앱을 고르라고
pub fn open_failure(app: TerminalApp, stderr: &str) -> String {
    if stderr.contains("Unable to find application") {
        return format!("{} 앱을 찾지 못했습니다 — 설정 › 일반 › 터미널 앱에서 설치된 앱을 고르세요", app.mac_name());
    }
    let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("알 수 없는 오류");
    format!("터미널을 열지 못했습니다: {line}")
}

#[cfg(target_os = "macos")]
fn launch(app: TerminalApp, dir: &Path) -> Result<(), String> {
    let (prog, args) = mac_command(app, dir);
    let out = std::process::Command::new(prog).args(&args).output().map_err(|e| format!("터미널을 열지 못했습니다: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(open_failure(app, &String::from_utf8_lossy(&out.stderr)))
    }
}

/// Windows — 새 콘솔의 cmd.exe(기본 터미널 앱이 Windows Terminal 이면 그 안에 뜬다). 앱 고르기는 macOS 만
#[cfg(windows)]
fn launch(_app: TerminalApp, dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    std::process::Command::new("cmd.exe")
        .current_dir(dir)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("터미널을 열지 못했습니다: {e}"))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn launch(_app: TerminalApp, _dir: &Path) -> Result<(), String> {
    Err("이 운영체제에서는 아직 터미널 열기를 지원하지 않습니다".into())
}

/// 고른 세션의 작업 폴더를 터미널 앱으로 연다 — 연 폴더(정규화한 경로)를 돌려준다
#[tauri::command]
pub async fn open_in_terminal(state: State<'_, crate::AppState>, session_id: String, app: String) -> Result<String, String> {
    let app = TerminalApp::parse(&app).ok_or_else(|| format!("모르는 터미널 앱입니다: {app}"))?;
    let raw = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        session_dir(&conn, &session_id)
    };
    let dir = check_dir(raw.as_deref().unwrap_or(""))?;
    tauri::async_runtime::spawn_blocking(move || launch(app, &dir).map(|_| dir.display().to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at) VALUES ('s1', '/proj/one', '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z'),
                                                                        ('s2', NULL, '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
            [],
        )
        .unwrap();
        c
    }

    fn turn(c: &Connection, sid: &str, seq: i64, cwd: Option<&str>) {
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status, cwd) VALUES (?1, ?2, ?3, '2026-11-01T00:00:00Z', 'done', ?4)",
            params![sid, format!("{sid}-{seq}"), seq, cwd],
        )
        .unwrap();
    }

    #[test]
    fn session_dir_prefers_latest_turn_cwd_then_project_dir() {
        let c = mem();
        assert_eq!(session_dir(&c, "s1").as_deref(), Some("/proj/one"), "요청이 없으면 세션 폴더");
        turn(&c, "s1", 1, Some("/proj/one/a"));
        turn(&c, "s1", 2, Some("/proj/one/b"));
        turn(&c, "s1", 3, None);
        turn(&c, "s1", 4, Some(""));
        assert_eq!(session_dir(&c, "s1").as_deref(), Some("/proj/one/b"), "비지 않은 마지막 cwd");
        assert_eq!(session_dir(&c, "s2"), None, "어디에도 없음");
        assert_eq!(session_dir(&c, "없음"), None);
    }

    #[test]
    fn check_dir_requires_absolute_existing_directory() {
        let base = std::env::temp_dir().join(format!("aiinbox-term-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a b/c")).unwrap();
        std::fs::write(base.join("file.txt"), b"x").unwrap();
        let real = std::fs::canonicalize(base.join("a b")).unwrap();
        // .. 를 풀고 정규화한다(공백 경로도 그대로)
        let dotted = base.join("a b/c/..");
        assert_eq!(check_dir(dotted.to_str().unwrap()).unwrap(), real);
        assert!(check_dir("").unwrap_err().contains("기록에 없습니다"));
        assert!(check_dir("relative/dir").unwrap_err().contains("절대 경로가 아닙니다"));
        assert!(check_dir(base.join("없는 폴더").to_str().unwrap()).unwrap_err().contains("작업 폴더가 없습니다"));
        assert!(check_dir(base.join("file.txt").to_str().unwrap()).unwrap_err().contains("폴더가 아닙니다"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mac_command_is_an_argument_array_with_allowlisted_app() {
        // 따옴표·세미콜론·$ 가 든 폴더도 한 인자로 그대로 간다(셸을 거치지 않음)
        let dir = Path::new("/tmp/x; rm -rf ~ $(echo hi) 'q'");
        let (prog, args) = mac_command(TerminalApp::ITerm, dir);
        assert_eq!(prog, "/usr/bin/open", "PATH 에 기대지 않는다");
        assert_eq!(args, vec![OsString::from("-a"), OsString::from("iTerm"), OsString::from("/tmp/x; rm -rf ~ $(echo hi) 'q'")]);
        assert_eq!(args.len(), 3);
        assert_eq!(TerminalApp::parse("terminal"), Some(TerminalApp::Terminal));
        assert_eq!(TerminalApp::parse("Terminal"), None, "정해 둔 id 만");
        assert_eq!(TerminalApp::parse("/Applications/Calculator.app"), None);
        assert_eq!(TerminalApp::parse(""), None);
        for (id, name) in [("terminal", "Terminal"), ("iterm", "iTerm"), ("warp", "Warp"), ("ghostty", "Ghostty")] {
            assert_eq!(TerminalApp::parse(id).unwrap().mac_name(), name);
        }
    }

    #[test]
    fn failure_text_points_to_settings_when_app_missing() {
        let t = open_failure(TerminalApp::Warp, "Unable to find application named 'Warp'\n");
        assert!(t.contains("Warp 앱을 찾지 못했습니다") && t.contains("설정 › 일반 › 터미널 앱"), "{t}");
        assert_eq!(open_failure(TerminalApp::Terminal, "\n  The file /x does not exist.\n"), "터미널을 열지 못했습니다: The file /x does not exist.");
        assert_eq!(open_failure(TerminalApp::Terminal, ""), "터미널을 열지 못했습니다: 알 수 없는 오류");
    }

    /// 폰 RPC 로 열지 않는다 — relay 어디에도 이 명령·모듈 이름이 없다
    #[test]
    fn not_exposed_to_phone_rpc() {
        let mut todo = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src/relay")];
        let mut seen = 0;
        while let Some(dir) = todo.pop() {
            for f in std::fs::read_dir(&dir).unwrap() {
                let p = f.unwrap().path();
                if p.is_dir() {
                    todo.push(p);
                    continue;
                }
                if p.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                seen += 1;
                let s = std::fs::read_to_string(&p).unwrap();
                assert!(!s.contains("open_in_terminal") && !s.contains("terminal::"), "{} 에 터미널 열기가 있으면 안 된다", p.display());
            }
        }
        assert!(seen > 1, "relay 소스(하위 폴더 포함)를 읽었다");
    }
}
