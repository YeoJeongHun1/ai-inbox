//! 앱이 읽고 쓰는 경로. 훅 서브커맨드는 Tauri 를 띄우기 전에 돌기 때문에
//! Tauri 의 app_data_dir 과 같은 규칙(= OS 데이터 폴더 / identifier)으로 직접 계산한다.

use std::path::PathBuf;

pub const IDENTIFIER: &str = "com.yeojeonghun.ai-inbox";

static OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 진단 명령(`ingest-once`)이 실제 데이터 폴더 대신 쓸 폴더. 훅·앱 본체는 이 값을 받지 않는다.
pub fn set_data_dir_override(dir: PathBuf) {
    let _ = OVERRIDE.set(dir);
}

/// 데이터 폴더를 바꿔 둔 실행인가(시험·진단)
pub fn has_data_dir_override() -> bool {
    OVERRIDE.get().is_some()
}

/// macOS: ~/Library/Application Support/<id>   Windows: %LOCALAPPDATA%\<id> (로밍 프로필로 복사되지 않게)
pub fn data_dir() -> PathBuf {
    if let Some(dir) = OVERRIDE.get() {
        return dir.clone();
    }
    // 앱(창을 띄우는 실행)은 개발 빌드에서만 환경변수로 바꾼다. 진단 명령 `ingest-once`·`session` 은 공개 빌드에서도 `AI_INBOX_DATA_DIR` 를
    // 받아 `set_data_dir_override` 로 바꾼다(main.rs — 실제 데이터 폴더를 건드리지 않고 사본에서 돌리려고). 같은 사용자의 프로세스가 고른 다른
    // 폴더에서 돌 뿐 실제 데이터 폴더의 권한을 넓히지 않는다
    if cfg!(debug_assertions) {
        if let Ok(dir) = std::env::var("AI_INBOX_DATA_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir);
            }
        }
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".ai-inbox"))
        .join(IDENTIFIER)
}

/// 훅이 이벤트 한 건을 파일 하나로 떨어뜨리는 곳. 앱이 읽고 지운다.
pub fn spool_dir() -> PathBuf {
    data_dir().join("spool")
}

pub fn db_path() -> PathBuf {
    data_dir().join("inbox.db")
}

/// Claude Code 설정 폴더 — CLAUDE_CONFIG_DIR 이 있으면 그걸 따른다.
pub fn claude_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    dirs::home_dir().unwrap_or_default().join(".claude")
}

pub fn projects_dir() -> PathBuf {
    claude_dir().join("projects")
}

/// 살아 있는 세션 등록부: {pid}.json 에 sessionId·name·status(busy/idle)
pub fn registry_dir() -> PathBuf {
    claude_dir().join("sessions")
}

pub fn settings_path() -> PathBuf {
    claude_dir().join("settings.json")
}

/// Codex 설정 폴더 — CODEX_HOME 이 있으면 그걸 따른다.
pub fn codex_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CODEX_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    dirs::home_dir().unwrap_or_default().join(".codex")
}

/// Codex 대화 기록: sessions/YYYY/MM/DD/rollout-<시각>-<스레드 ID>.jsonl
pub fn codex_sessions_dir() -> PathBuf {
    codex_dir().join("sessions")
}

/// 스레드를 여는 프로세스(TUI·데스크톱 앱·exec)가 쓰기 잠금을 잡는 파일: <스레드 ID>.lock
pub fn codex_locks_dir() -> PathBuf {
    codex_dir().join("thread-writer-locks")
}

/// 스레드 이름(`/rename`·자동 제목) 기록 — 줄마다 {id, thread_name, updated_at}
pub fn codex_index_path() -> PathBuf {
    codex_dir().join("session_index.jsonl")
}

/// 폴더를 만들고 본인만 들어갈 수 있게(700). Windows 는 사용자 프로필 ACL 을 따른다.
pub fn ensure_private_dir(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
}

/// 감사 기록 한 파일의 상한 — 넘으면 `<이름>.1` 하나로 옮기고 새로 쓴다(그 앞 것은 버림)
pub const AUDIT_MAX: u64 = 1024 * 1024;

/// 감사 기록 한 줄 덧붙이기 — 링크·파일 아닌 것은 따르지 않고(쓰지 않음), 600 으로 만들고, [`AUDIT_MAX`] 를 넘으면 한 번 돌린다
pub fn append_private_line(path: &std::path::Path, line: &str) {
    use std::io::Write;
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !m.file_type().is_file() {
            return;
        }
        if m.len() > AUDIT_MAX {
            let mut old = path.as_os_str().to_owned();
            old.push(".1");
            let _ = std::fs::rename(path, std::path::PathBuf::from(old));
        }
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if let Ok(mut f) = o.open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// 파일을 본인만 읽고 쓰게(600).
pub fn make_private_file(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// 앱이 구독 CLI(`claude -p`·`codex exec`)로 모델을 부를 때 쓰는 빈 작업 폴더. 이 폴더에서 돈 세션은 사용자의 세션이 아니다 —
/// 수집기·훅이 건너뛴다(`is_internal_cwd`).
pub fn llm_scratch_dir() -> PathBuf {
    data_dir().join("llm-scratch")
}

fn strip_private(p: &str) -> &str {
    // macOS: /var·/tmp 는 /private/... 의 링크다 — 프로세스가 보고하는 경로가 어느 쪽이든 같게
    p.strip_prefix("/private").filter(|r| r.starts_with('/')).unwrap_or(p)
}

/// 이 작업 폴더가 앱 내부 모델 호출용인가(그 안의 하위 폴더 포함)
pub fn is_internal_cwd(cwd: &str) -> bool {
    let dir = llm_scratch_dir();
    let Some(d) = dir.to_str() else { return false };
    // Windows: 구분자가 `\\` 일 수도 `/` 일 수도 있고 대소문자를 가리지 않는다
    let fold = |x: &str| if cfg!(windows) { x.replace('\\', "/").to_lowercase() } else { x.to_string() };
    let (cwd, d) = (fold(cwd), fold(d));
    let (c, d) = (strip_private(cwd.trim_end_matches('/')), strip_private(d.trim_end_matches('/')));
    !d.is_empty() && (c == d || c.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

#[cfg(test)]
mod audit_line_tests {
    use super::*;

    /// 감사 기록 덧붙이기 — 600 · 링크는 따르지 않음 · 상한을 넘으면 `.1` 로 한 번 돌림
    #[test]
    fn append_private_line_refuses_links_and_rotates() {
        let d = std::env::temp_dir().join(format!("aiinbox-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("audit.jsonl");
        append_private_line(&p, "{\"a\":1}");
        append_private_line(&p, "{\"a\":2}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"a\":1}\n{\"a\":2}\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
            // 링크는 따르지 않는다(가리키는 파일이 그대로)
            let target = d.join("victim.txt");
            std::fs::write(&target, "keep").unwrap();
            let link = d.join("linked.jsonl");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            append_private_line(&link, "{\"x\":1}");
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        }
        // 상한을 넘으면 .1 로 옮기고 새로 쓴다
        std::fs::write(&p, vec![b'x'; (AUDIT_MAX + 1) as usize]).unwrap();
        append_private_line(&p, "{\"a\":3}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"a\":3}\n");
        assert_eq!(std::fs::metadata(d.join("audit.jsonl.1")).unwrap().len(), AUDIT_MAX + 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
