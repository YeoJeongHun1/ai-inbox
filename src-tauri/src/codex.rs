//! OpenAI Codex CLI 연동 — 세션(스레드)이 지금 열려 있는지 보고, 말을 넣고, 새 작업을 띄운다.
//! 대화 기록을 turn 으로 모으는 쪽은 `ingest_codex.rs` 다.
//!
//! 모두 2026-09-28 codex-cli 0.156 으로 실측한 동작이다.
//!   - **열려 있음**: 스레드를 연 프로세스(TUI·데스크톱 앱·exec)가 `thread-writer-locks/<스레드>.lock` 에 쓰기 잠금을 건다.
//!     파일은 닫은 뒤에도 남으므로 "있는가"가 아니라 "잠겼는가"를 본다. macOS 는 `F_GETLK` 로 **잡지 않고** 본다
//!     (flock 잠금이 `F_WRLCK`·pid -1 로 보인다). 잠금을 잠깐이라도 잡으면 그 순간 스레드를 열려던 Codex 가 실패할 수 있다.
//!   - **열린 세션이 쉬는 중** → `codex queue --thread <id> --message <말>` — 대기열(SQLite)에 쓰면 열린 TUI 가 곧바로 가져가
//!     새 턴으로 처리한다(쉬는 중에 넣어도, 열 때 쌓여 있어도). 일하는 중이면 Claude 쪽과 같이 끝날 때까지 기다렸다 넣는다.
//!   - **꺼진 세션** → `codex exec resume <id> <말>` 을 백그라운드로. 같은 기록 파일에 이어 쓰고, 대기열에 남은 말도 같이 처리한다.
//!     resume 은 스레드에 남은 샌드박스가 아니라 **설정(config.toml·프로젝트 설정)의 값**을 쓰므로(보안 점검), 샌드박스와
//!     승인 정책을 **늘 `-c` 로 명시**한다(resume 은 --sandbox 를 받지 않는다): 스레드가 쓰던 read-only·workspace-write(세부값 포함)는 그대로,
//!     전권(danger-full-access)은 workspace-write 로 낮추고, 알 수 없으면 가장 좁은 read-only. 승인 정책은 `never`(물을 사람이 없다).
//!     권한을 넓히는 옵션은 주지 않는다(`resume_overrides`).
//!   - **새 작업** → `codex exec --json <말>` — 첫 줄 `thread.started` 의 `thread_id` 가 세션 ID.
//!   - Git 저장소도 신뢰한 폴더도 아니면 exec 가 거절한다 — 사용자가 고른 폴더·이미 그 폴더에서 돌던 세션이므로 `--skip-git-repo-check` 를 준다.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::paths;

/// 세션 표의 `agent` 값
pub const AGENT: &str = "codex";

// ── 실행 파일 ─────────────────────────────────────────────────────────────────

static FOUND: Mutex<Option<(Option<PathBuf>, Instant)>> = Mutex::new(None);

/// Finder 로 띄운 앱은 PATH 가 짧다 — 흔한 설치 위치를 먼저 보고, 없으면 로그인 셸에 묻는다(1분 캐시).
pub fn find_codex() -> Option<PathBuf> {
    if let Ok(g) = FOUND.lock() {
        if let Some((p, at)) = g.as_ref() {
            if at.elapsed() < Duration::from_secs(60) {
                return p.clone();
            }
        }
    }
    let found = locate();
    if let Ok(mut g) = FOUND.lock() {
        *g = Some((found.clone(), Instant::now()));
    }
    found
}

fn locate() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        // 개발 빌드의 시험용만(앱의 데이터 폴더 환경변수와 같은 규칙 — 진단 명령의 AI_INBOX_DATA_DIR 는 공개 빌드에서도 받는다, paths.rs)
        if let Ok(p) = std::env::var("AI_INBOX_CODEX_BIN") {
            let p = PathBuf::from(p);
            if p.is_absolute() && p.is_file() {
                return Some(p);
            }
        }
    }
    let home = dirs::home_dir().unwrap_or_default();
    let cands: Vec<PathBuf> = if cfg!(windows) {
        // 네이티브 exe 를 먼저 — npm 래퍼(.cmd)로는 여러 줄 인자를 넘길 수 없다(codex_cmd)
        let mut v = vec![home.join(".local/bin/codex.exe"), home.join("AppData/Local/Programs/codex/codex.exe")];
        if let Some(exe) = find_exe_under(&home.join("AppData/Roaming/npm/node_modules/@openai/codex"), 0) {
            v.push(exe);
        }
        v.push(home.join("AppData/Roaming/npm/codex.cmd"));
        v
    } else {
        vec![
            PathBuf::from("/opt/homebrew/bin/codex"),
            PathBuf::from("/usr/local/bin/codex"),
            home.join(".local/bin/codex"),
            home.join(".npm-global/bin/codex"),
            home.join(".bun/bin/codex"),
            home.join(".volta/bin/codex"),
        ]
    };
    if let Some(p) = cands.into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    #[cfg(unix)]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let mut c = Command::new(shell);
        c.args(["-lc", "command -v codex"]).stdin(Stdio::null());
        let out = crate::deliver::output_within(c, Duration::from_secs(8))?;
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if p.is_absolute() && p.is_file() {
            return Some(p);
        }
    }
    None
}

/// npm 패키지 안의 네이티브 Codex 본체(깊이 6까지). 같은 폴더에 보조 실행 파일(`codex-code-mode-host.exe` 등)이 함께 있고
/// 디렉터리 순서상 그쪽이 먼저 나온다(`-` < `.`) — 이름이 정확히 `codex.exe` 인 것을 먼저, 없을 때만 옛 패키지의 대상 이름 본체
/// (`codex-x86_64-pc-windows-msvc.exe`)를 고른다. 보조 실행 파일은 고르지 않는다(0.10.1 Windows 점검 문제 2)
fn find_exe_under(dir: &Path, depth: usize) -> Option<PathBuf> {
    find_exe_for(dir, depth, std::env::consts::ARCH)
}

/// 경로에 이 PC 의 아키텍처가 들어간 것을 먼저 — 옛 통합 패키지는 한 폴더에 `codex-aarch64-….exe`·`codex-x86_64-….exe` 가 함께 있어
/// 이름 순서로는 aarch64 를 골랐다(x64 PC 에서 실행 불가). 그다음 `codex.exe` > 대상 이름 본체, 끝으로 경로 순서(디렉터리 순서와 무관)
fn find_exe_for(dir: &Path, depth: usize, arch: &str) -> Option<PathBuf> {
    let mut found = Vec::new();
    collect_codex_exes(dir, depth, &mut found);
    // 아키텍처는 패키지 안 경로에서만 본다(사용자 이름 같은 위쪽 경로에 "x64" 가 들어 있어도 흔들리지 않게)
    found.into_iter().min_by_key(|(rank, p)| (arch_penalty(p.strip_prefix(dir).unwrap_or(p), arch), *rank, p.clone())).map(|(_, p)| p)
}

/// 0 = 경로에 이 아키텍처가 있음 · 1 = 아키텍처 표시 없음 · 2 = 다른 아키텍처만
fn arch_penalty(p: &Path, arch: &str) -> u8 {
    let s = p.to_string_lossy().to_ascii_lowercase();
    let x64 = s.contains("x86_64") || s.contains("x64");
    let arm = s.contains("aarch64") || s.contains("arm64");
    let here = if arch == "aarch64" { arm } else { x64 };
    match (here, x64 || arm) {
        (true, _) => 0,
        (false, false) => 1,
        (false, true) => 2,
    }
}

fn collect_codex_exes(dir: &Path, depth: usize, out: &mut Vec<(u8, PathBuf)>) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_codex_exes(&p, depth + 1, out);
        } else if let Some(rank) = codex_exe_rank(&p) {
            out.push((rank, p));
        }
    }
}

/// 0 = `codex.exe` · 1 = `codex-<아키텍처>-….exe`(옛 npm 패키지의 본체) · None = 그 밖(보조 실행 파일 등)
fn codex_exe_rank(p: &Path) -> Option<u8> {
    let name = p.file_name()?.to_str()?.to_ascii_lowercase();
    let stem = name.strip_suffix(".exe")?;
    if stem == "codex" {
        return Some(0);
    }
    let rest = stem.strip_prefix("codex-")?;
    ["x86_64-", "aarch64-", "arm64-"].iter().any(|a| rest.starts_with(a)).then_some(1)
}

/// `codex --version` → "codex-cli 0.156.0" 의 버전 부분
pub fn version() -> Option<String> {
    let bin = find_codex()?;
    let mut c = Command::new(bin);
    c.arg("--version").stdin(Stdio::null());
    let out = crate::deliver::output_within(c, Duration::from_secs(8))?;
    let s = String::from_utf8_lossy(&out.stdout);
    let v = s.split_whitespace().last()?.trim();
    (!v.is_empty() && v.len() < 40).then(|| v.to_string())
}

/// 이 앱이 Claude Code 나 Codex 안에서 띄워졌으면 그 세션의 환경변수가 따라온다 — 새 Codex 가 자기를 자식으로 착각하거나
/// 그 세션의 통로(메시징 토큰 등)를 물려받지 않게 `CLAUDE*`·`CODEX_*` 를 모두 지운다. 사용자 설정·인증에 쓰는 것만 남긴다
/// (`CODEX_SQLITE_HOME` 을 지우면 대기열이 열린 TUI 와 다른 DB 에 들어간다).
const KEEP_CODEX_ENV: &[&str] = &["CODEX_HOME", "CODEX_SQLITE_HOME", "CODEX_CA_CERTIFICATE", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"];

fn inherited(key: &str) -> bool {
    key.starts_with("CLAUDE") || (key.starts_with("CODEX_") && !KEEP_CODEX_ENV.contains(&key))
}

fn codex_cmd() -> Result<Command, String> {
    codex_cmd_for(false)
}

/// `stdin_prompt` — 말을 인자가 아닌 표준입력으로 넘기는 호출(모델 조회)은 npm 래퍼(.cmd)로도 된다(줄바꿈이 인자에 없다)
pub(crate) fn codex_cmd_for(stdin_prompt: bool) -> Result<Command, String> {
    let bin = find_codex().ok_or("codex 실행 파일을 찾지 못함 — Codex CLI 를 설치했는지 확인하세요")?;
    if cfg!(windows) && !stdin_prompt && bin.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")) {
        // Rust 는 .cmd/.bat 에 줄바꿈이 든 인자를 넘기지 않는다(InvalidInput) — 넣는 말은 항상 여러 줄이다
        return Err("Windows 에서는 npm 래퍼(codex.cmd)로 여러 줄 말을 넘길 수 없습니다 — codex.exe 가 있는 설치가 필요합니다".into());
    }
    let mut c = Command::new(&bin);
    crate::deliver::no_console(&mut c);
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(inherited) {
            c.env_remove(k);
        }
    }
    // Finder 로 띄운 앱은 PATH 가 짧다 — npm 설치(#!/usr/bin/env node)가 node 를 찾게 흔한 위치와 codex 폴더를 앞에 붙인다
    #[cfg(unix)]
    {
        let mut path = std::env::var("PATH").unwrap_or_default();
        for extra in ["/usr/local/bin", "/opt/homebrew/bin"] {
            if !path.split(':').any(|p| p == extra) {
                path = format!("{extra}:{path}");
            }
        }
        if let Some(dir) = bin.parent().and_then(|d| d.to_str()) {
            path = format!("{dir}:{path}");
        }
        c.env("PATH", path);
    }
    c.stdin(Stdio::null());
    Ok(c)
}

// ── 이 세션이 Codex 것인가 ─────────────────────────────────────────────────────

/// 세션 → Codex 여부. 수집기가 Codex 세션을 저장할 때 알려 주고(`remember`), 모르는 세션은 DB 를 한 번 본다.
/// Claude 세션(아니오)은 10초만 기억한다 — 막 시작한 Codex 세션이 아직 DB 에 없을 수 있어서.
fn agents() -> &'static Mutex<HashMap<String, (bool, Instant)>> {
    static A: OnceLock<Mutex<HashMap<String, (bool, Instant)>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn remember(session_id: &str) {
    if let Ok(mut m) = agents().lock() {
        m.insert(session_id.to_string(), (true, Instant::now()));
    }
}

pub fn is_codex(session_id: &str) -> bool {
    if let Ok(m) = agents().lock() {
        if let Some((yes, at)) = m.get(session_id) {
            if *yes || at.elapsed() < Duration::from_secs(10) {
                return *yes;
            }
        }
    }
    let db = paths::db_path();
    // DB 가 없으면(첫 실행) 만들지 않는다 · 시험은 데이터 폴더를 바꿔 둔 경우에만 DB 를 본다(실제 DB 를 열지 않게)
    let usable = db.exists() && (!cfg!(test) || paths::has_data_dir_override());
    let yes = (usable.then(|| crate::db::open(&db).ok()).flatten())
        .and_then(|c| {
            c.query_row("SELECT agent FROM session WHERE id = ?1", [session_id], |r| r.get::<_, Option<String>>(0))
                .ok()
                .flatten()
        })
        .as_deref()
        == Some(AGENT);
    if let Ok(mut m) = agents().lock() {
        if m.len() > 5000 {
            m.retain(|_, (y, _)| *y);
        }
        m.insert(session_id.to_string(), (yes, Instant::now()));
    }
    yes
}

// ── 세션이 열려 있나 ──────────────────────────────────────────────────────────

fn lock_path(thread_id: &str) -> PathBuf {
    paths::codex_locks_dir().join(format!("{thread_id}.lock"))
}

/// 이 스레드를 지금 어떤 Codex 프로세스가 열고 있나. 알 수 없는 플랫폼이면 None.
pub fn thread_live(thread_id: &str) -> Option<bool> {
    if !crate::channel::valid_session_id(thread_id) {
        return Some(false);
    }
    if !paths::codex_locks_dir().is_dir() {
        // 잠금 폴더가 없는 옛 Codex — 열려 있는지 알 수 없다(꺼진 줄 알고 두 번째 작성자로 붙지 않게)
        return None;
    }
    locked(&lock_path(thread_id))
}

/// 지금 열려 있는 스레드 전부(잠금 파일 폴더를 한 번 훑는다)
pub fn live_threads() -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(rd) = std::fs::read_dir(paths::codex_locks_dir()) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("lock") {
            continue;
        }
        let Some(id) = p.file_stem().and_then(|s| s.to_str()) else { continue };
        if !crate::channel::valid_session_id(id) {
            continue; // .coordination.lock 등
        }
        if locked(&p) == Some(true) {
            out.insert(id.to_string());
        }
    }
    out
}

/// macOS: `F_GETLK` — 잠금을 잡지 않고 누가 잡고 있는지만 묻는다(flock 잠금도 여기 보인다).
#[cfg(target_os = "macos")]
fn locked(path: &Path) -> Option<bool> {
    use std::os::unix::io::AsRawFd;
    let Ok(f) = std::fs::File::open(path) else { return Some(false) };
    // SAFETY: flock 구조체를 0 으로 채운 뒤 전체 범위의 쓰기 잠금을 묻는다. fd 는 f 가 살아 있는 동안 유효하다.
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK as libc::c_short;
    fl.l_whence = libc::SEEK_SET as libc::c_short;
    fl.l_start = 0;
    fl.l_len = 0;
    let r = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETLK, &mut fl) };
    if r != 0 {
        return None;
    }
    Some(fl.l_type != libc::F_UNLCK as libc::c_short)
}

/// Linux: flock 과 fcntl 잠금이 따로라 F_GETLK 로는 안 보인다 — 공유 잠금을 시도해 보고 곧바로 푼다.
#[cfg(all(unix, not(target_os = "macos")))]
fn locked(path: &Path) -> Option<bool> {
    use std::os::unix::io::AsRawFd;
    let Ok(f) = std::fs::File::open(path) else { return Some(false) };
    // SAFETY: 이 파일 설명자에 대한 비차단 공유 잠금 시도와 해제뿐이다.
    let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
    if r == 0 {
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_UN) };
        return Some(false);
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::EWOULDBLOCK) => Some(true),
        _ => None,
    }
}

/// Windows: 잠금 상태를 보지 않는다 — 열려 있는지 모르면 대기열에만 넣는다(`deliver`).
#[cfg(windows)]
fn locked(_path: &Path) -> Option<bool> {
    None
}

// ── 이 앱이 띄운 exec 프로세스 ────────────────────────────────────────────────

/// 세션 → 이 앱이 띄운 `codex exec` 의 pid. 끝나면 거두는 스레드가 지운다.
fn running() -> &'static Mutex<HashMap<String, u32>> {
    static R: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 이 앱이 이어서 실행한 exec 가 아직 그 세션을 붙잡고 있나(끝나기 전에 다음 말을 대기열에 넣지 않게)
pub fn exec_running(thread_id: &str) -> bool {
    let pid = running().lock().ok().and_then(|m| m.get(thread_id).copied());
    pid.is_some_and(|p| crate::ingest::pid_alive(p as i64))
}

/// 넣을 글은 머리말로 시작해야 한다 — 인자로 넘길 때 `-` 로 시작해 옵션으로 읽히는 일이 없게
fn safe_prompt(text: &str) -> Result<(), String> {
    if crate::conoti::has_app_header(text) {
        Ok(())
    } else {
        Err("머리말 없는 글은 넣지 않습니다".into())
    }
}

fn image_args(images: &[PathBuf]) -> Vec<String> {
    images
        .iter()
        .filter(|p| p.is_file())
        .map(|p| format!("--image={}", p.to_string_lossy()))
        .collect()
}

/// 민감 칸이 든 답을 열린 Codex 세션에 넣으려 할 때 — `codex queue` 는 말을 `--message <글>` 인자로만 받는다(`codex queue --help`, 0.159)
const QUEUE_SECRET: &str = "민감 칸이 든 답은 지금 세션 종류로는 보낼 수 없습니다 — 세션을 다시 열거나 값을 빼고 보내세요(열린 Codex 세션의 대기열은 말을 명령줄 인자로만 받아 이 PC 의 다른 프로세스 목록에 보일 수 있습니다. Codex 를 닫은 뒤 답 카드에서 다시 보내면 표준입력으로 넘깁니다)";

/// 열린 세션의 대기열에 넣는다. Codex 가 쉬는 중이면 곧바로 새 턴으로 처리한다.
pub fn queue(thread_id: &str, text: &str, images: &[PathBuf]) -> Result<(), String> {
    let args = queue_args(thread_id, text, images)?;
    let mut c = codex_cmd()?;
    c.args(args);
    let out = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("codex 실행 실패: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(launch_error(&out.stderr, &out.stdout, out.status.code()))
}

/// `codex queue` 인자(검사 포함) — 세션 ID 꼴 · 머리말로 시작 · 민감 칸 없음. 실행 파일과 떼어 시험이 같은 인자로 가짜 `codex` 를 부른다
pub fn queue_args(thread_id: &str, text: &str, images: &[PathBuf]) -> Result<Vec<String>, String> {
    if !crate::channel::valid_session_id(thread_id) {
        return Err("세션 ID 형식 오류".into());
    }
    safe_prompt(text)?;
    if crate::prompt::has_secret_answer(text) {
        return Err(QUEUE_SECRET.into());
    }
    let mut v = vec!["queue".to_string(), format!("--thread={thread_id}"), format!("--message={text}")];
    v.extend(image_args(images));
    Ok(v)
}

fn launch_error(stderr: &[u8], stdout: &[u8], code: Option<i32>) -> String {
    let all = format!("{}\n{}", crate::text::cli_text(stderr), crate::text::cli_text(stdout));
    if all.contains("Not inside a trusted directory") {
        return "Codex 가 이 폴더를 신뢰하지 않습니다 — 터미널에서 그 폴더로 가서 codex 를 한 번 열고 신뢰를 허용하세요".into();
    }
    if all.contains("usage limit") {
        return "Codex 사용 한도에 걸렸습니다 — 한도가 풀린 뒤 다시 보내세요".into();
    }
    if all.to_lowercase().contains("not logged in") || all.contains("codex login") {
        return "Codex 에 로그인되어 있지 않습니다 — 터미널에서 codex login".into();
    }
    // 설정 경고(무시된 설정 등)는 사유가 아니다
    let line = all
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.contains("ignoring") && !l.starts_with("Reading additional input"))
        .unwrap_or("");
    format!("codex 가 종료 코드 {code:?} 로 끝남 {}", crate::text::clip(line, 160))
}

/// `codex exec --json … -` 을 띄우고 말(`prompt`)을 **표준입력**으로 넘긴 뒤 첫 `thread.started` 까지 기다린다. 나머지 출력은 거두는 스레드가 흘려보낸다.
/// 말을 인자로 넘기면 이 PC 의 다른 사용자 프로세스도 `ps` 로 볼 수 있다 — `codex exec [resume] … -` 는 표준입력에서 읽는다(`--help`)
fn spawn_exec(mut c: Command, known_thread: Option<&str>, prompt: &str) -> Result<String, String> {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("codex 실행 실패: {e}"))?;
    if let Some(mut si) = child.stdin.take() {
        let body = prompt.as_bytes().to_vec();
        // 파이프가 차도 멈추지 않게 따로 쓰고 닫는다(닫아야 codex 가 말의 끝을 안다)
        let _ = std::thread::Builder::new().name("codex-exec-in".into()).spawn(move || {
            use std::io::Write;
            let _ = si.write_all(&body);
        });
    }
    let stdout = child.stdout.take().ok_or("codex 출력 없음")?;
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    // 출력 읽기: thread.started 를 알리고, 그 뒤로는 끝날 때까지 버린다(파이프가 차서 멈추지 않게)
    std::thread::Builder::new()
        .name("codex-exec-out".into())
        .spawn(move || {
            let mut sent = false;
            let mut last_err = String::new();
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sent {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                match v.get("type").and_then(Value::as_str) {
                    Some("thread.started") => {
                        if let Some(id) = v.get("thread_id").and_then(Value::as_str) {
                            let _ = tx.send(Ok(id.to_string()));
                            sent = true;
                        }
                    }
                    Some("error") | Some("turn.failed") => {
                        last_err = v
                            .get("message")
                            .or_else(|| v.get("error").and_then(|e| e.get("message")))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                    }
                    _ => {}
                }
            }
            if !sent {
                let _ = tx.send(Err(last_err));
            }
        })
        .map_err(|e| e.to_string())?;
    let err_buf = std::sync::Arc::new(Mutex::new(Vec::<u8>::new()));
    if let Some(mut se) = stderr {
        let buf = err_buf.clone();
        let _ = std::thread::Builder::new().name("codex-exec-err".into()).spawn(move || {
            let mut chunk = [0u8; 4096];
            use std::io::Read;
            while let Ok(n) = se.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if let Ok(mut b) = buf.lock() {
                    if b.len() < 64 * 1024 {
                        b.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        });
    }
    let got = rx.recv_timeout(Duration::from_secs(30));
    let thread_id = match got {
        Ok(Ok(id)) if crate::channel::valid_session_id(&id) => id,
        Ok(Ok(_)) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("codex 가 알려 준 세션 ID 형식 오류".into());
        }
        Ok(Err(msg)) => {
            let status = child.wait().ok();
            std::thread::sleep(Duration::from_millis(100));
            let err = err_buf.lock().map(|b| b.clone()).unwrap_or_default();
            let mut e = launch_error(&err, msg.as_bytes(), status.and_then(|s| s.code()));
            if e.ends_with("끝남 ") {
                e = "codex 가 세션을 시작하지 못함".into();
            }
            return Err(e);
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("codex 가 30초 안에 세션을 열지 못함".into());
        }
    };
    if known_thread.is_some_and(|k| k != thread_id) {
        // 이어서 실행했는데 다른 스레드가 열렸다(복사본) — 멈추고 알린다
        let _ = child.kill();
        let _ = child.wait();
        return Err("codex 가 다른 세션을 열어 멈췄습니다".into());
    }
    let pid = child.id();
    if let Ok(mut m) = running().lock() {
        m.insert(thread_id.clone(), pid);
    }
    let tid = thread_id.clone();
    let _ = std::thread::Builder::new().name("codex-exec-wait".into()).spawn(move || {
        let _ = child.wait();
        if let Ok(mut m) = running().lock() {
            if m.get(&tid) == Some(&pid) {
                m.remove(&tid);
            }
        }
    });
    Ok(thread_id)
}

/// 꺼진 세션을 같은 ID 로 이어서 실행한다(백그라운드, 턴이 끝나면 스스로 끝난다).
pub fn resume(thread_id: &str, cwd: &Path, text: &str, images: &[PathBuf]) -> Result<(), String> {
    if !crate::channel::valid_session_id(thread_id) {
        return Err("세션 ID 형식 오류".into());
    }
    safe_prompt(text)?;
    if !cwd.is_dir() {
        return Err("세션 작업 폴더가 없음".into());
    }
    let ts = thread_sandbox_in(&paths::codex_sessions_dir(), thread_id);
    // 세션 제어(`session_ctl`)의 이 스레드 덮어쓰기(샌드박스·모델·effort)가 전역 설정보다 앞선다
    let overrides = resume_overrides_for(&crate::session_ctl::prefs_for(thread_id, crate::session_ctl::Agent::Codex), ts.as_ref(), config_sets_sandbox());
    // 말은 표준입력으로 — 인자에 줄바꿈이 없으니 Windows npm 래퍼(.cmd)로도 된다
    let c = resume_command(codex_cmd_for(true)?, cwd, thread_id, &overrides, images);
    spawn_exec(c, Some(thread_id), text).map(|_| ())
}

/// 이어서 실행 명령 — 셸을 거치지 않고 인자로 직접 넘긴다. `--` 뒤는 옵션으로 읽히지 않는다. 말은 인자가 아니라 표준입력(`-`, `spawn_exec`).
/// 설정 덮어쓰기는 `-c` 로(`resume_overrides_for` — exec resume 에는 --sandbox 가 없다). 승인 정책은 늘 명시한다
fn resume_command(mut c: Command, cwd: &Path, thread_id: &str, overrides: &[String], images: &[PathBuf]) -> Command {
    c.current_dir(cwd).args(["exec", "resume", "--json", "--skip-git-repo-check"]);
    for o in overrides {
        c.arg("-c").arg(o);
    }
    c.args(image_args(images)).arg("--").arg(thread_id).arg("-");
    c
}

/// 사용자가 설정에서 샌드박스를 정해 두었나(맨 위든 프로필이든 — 모르면 넓히지 않는다).
/// 없으면 새 작업은 폴더 안 쓰기 허용으로 띄운다 — exec 기본값 read-only 로는 일을 못 한다.
fn config_sets_sandbox() -> bool {
    match std::fs::read_to_string(paths::codex_dir().join("config.toml")) {
        Ok(s) => s.lines().map(str::trim).any(|l| l.starts_with("sandbox_mode") || l.starts_with("profile")),
        // 설정이 있는데 못 읽으면 모르는 것이다 — 넓히지 않는다
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// 스레드가 마지막 턴에 쓴 샌드박스(`turn_context.sandbox_policy`) — 종류와 workspace-write 세부값(기록에 있는 것만)
#[derive(Debug, Clone, PartialEq, Default)]
struct ThreadSandbox {
    /// `read-only` · `workspace-write` · `danger-full-access` (그 밖의 값은 [`sandbox_of`] 가 None — 모르는 것)
    kind: String,
    network_access: Option<bool>,
    exclude_tmpdir_env_var: Option<bool>,
    exclude_slash_tmp: Option<bool>,
    /// 기록에 없으면 빈 목록이다(Codex 가 빈 목록을 적지 않는다)
    writable_roots: Vec<String>,
}

/// `sandbox_policy` 객체 → [`ThreadSandbox`]. 종류는 `type`(지금 형식)·`mode`(옛 형식). 아는 종류가 아니거나 세부값 형식이 틀리면 None(모름)
fn sandbox_of(policy: &Value) -> Option<ThreadSandbox> {
    let kind = policy.get("type").or_else(|| policy.get("mode"))?.as_str()?;
    if !matches!(kind, "read-only" | "workspace-write" | "danger-full-access") {
        return None;
    }
    let flag = |k: &str| -> Result<Option<bool>, ()> {
        match policy.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(()),
        }
    };
    let roots = match policy.get("writable_roots") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };
    Some(ThreadSandbox {
        kind: kind.to_string(),
        network_access: flag("network_access").ok()?,
        exclude_tmpdir_env_var: flag("exclude_tmpdir_env_var").ok()?,
        exclude_slash_tmp: flag("exclude_slash_tmp").ok()?,
        writable_roots: roots,
    })
}

/// 스레드가 마지막 턴에 쓴 샌드박스 — 기록 끝 4MB 에서 찾고, 없으면 끝 32MB 까지 넓혀 본다(긴 마지막 턴)
fn thread_sandbox_in(sessions: &Path, thread_id: &str) -> Option<ThreadSandbox> {
    use std::io::{Read, Seek, SeekFrom};
    let path = rollout_in(sessions, thread_id)?;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    for window in [4u64 << 20, 32 << 20] {
        let start = len.saturating_sub(window);
        f.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = Vec::new();
        f.by_ref().take(window).read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf);
        let found = text.lines().rev().filter(|l| l.contains("\"turn_context\"")).find_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            if v.get("type").and_then(Value::as_str) != Some("turn_context") {
                return None;
            }
            v.get("payload")?.get("sandbox_policy").map(sandbox_of)
        });
        if let Some(ts) = found {
            // 마지막 turn_context 의 값이 모르는 것이면 더 앞을 보지 않는다(모름 = 가장 좁게)
            return ts;
        }
        if start == 0 {
            break;
        }
    }
    None
}

fn rollout_in(sessions: &Path, thread_id: &str) -> Option<PathBuf> {
    fn walk(d: &Path, suffix: &str, depth: usize) -> Option<PathBuf> {
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 4 {
                    if let Some(x) = walk(&p, suffix, depth + 1) {
                        return Some(x);
                    }
                }
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(suffix)) {
                return Some(p);
            }
        }
        None
    }
    walk(sessions, &format!("{thread_id}.jsonl"), 0)
}

/// 이어서 실행의 승인 정책 — 물을 사람이 없다. exec 기본값에 기대지 않고 늘 명시한다
/// (설정의 `on-request` 등으로 권한 상승 요청이 생기면 자동 검토 같은 다른 길로 새지 않게 — 실패는 모델에게 그대로 돌아간다)
const RESUME_APPROVAL: &str = "never";

/// 이어서 실행의 샌드박스(**늘 명시**). `codex exec resume` 은 스레드에 남은 값이 아니라 **설정**(config.toml·프로젝트 설정)의 값을 쓴다
/// — 옵션을 빼서 "스레드 값 승계"를 기대하면 설정이 더 넓을 때(예: 설정 danger-full-access) 넓어진다(보안 점검 재현).
/// 스레드가 쓰던 값이 read-only·workspace-write 면 그 값, 전권(danger-full-access)이면 workspace-write 로 **낮추고**
/// (폰 답 하나가 샌드박스 없는 실행이 되지 않게 — 0.10.0 부터의 규칙), 알 수 없으면(기록 없음·모르는 종류·형식 오류) **가장 좁은 read-only**.
fn resume_sandbox(ts: Option<&ThreadSandbox>) -> &'static str {
    match ts.map(|t| t.kind.as_str()) {
        Some("read-only") => "read-only",
        Some("workspace-write") | Some("danger-full-access") => "workspace-write",
        _ => "read-only",
    }
}

/// `-c` 로 줄 설정 덮어쓰기(값은 TOML). 샌드박스·승인 정책은 늘, 스레드가 workspace-write 였으면 그 세부값(네트워크·쓰기 루트·임시 폴더 제외)도
/// 기록대로 고정한다 — 설정이 더 넓게 바뀌었어도(쓰기 루트 추가·네트워크 켬) 스레드보다 넓어지지 않게. 전권을 낮춘 경우의 세부값은 설정을 따른다
fn resume_overrides(ts: Option<&ThreadSandbox>) -> Vec<String> {
    let mode = resume_sandbox(ts);
    let mut out = vec![format!("sandbox_mode=\"{mode}\""), format!("approval_policy=\"{RESUME_APPROVAL}\"")];
    if let Some(t) = ts.filter(|t| t.kind == "workspace-write") {
        for (k, v) in [
            ("network_access", t.network_access),
            ("exclude_tmpdir_env_var", t.exclude_tmpdir_env_var),
            ("exclude_slash_tmp", t.exclude_slash_tmp),
        ] {
            if let Some(b) = v {
                out.push(format!("sandbox_workspace_write.{k}={b}"));
            }
        }
        // JSON 문자열 배열은 그대로 TOML 배열이다(같은 이스케이프)
        let roots = serde_json::to_string(&t.writable_roots).unwrap_or_else(|_| "[]".into());
        out.push(format!("sandbox_workspace_write.writable_roots={roots}"));
    }
    out
}

/// 이어서 실행의 `-c` 목록 — 설정 "CLI 설정 따르기"(`cli_prefs`, 기본 켬)와 덮어쓰기를 따른다:
/// - 샌드박스 덮어쓰기가 있으면 그 값(read-only·workspace-write 만 — 전권은 고를 수 없다)
/// - 따르기 켬 ∧ 사용자 설정(config.toml)에 샌드박스가 있으면 **붙이지 않는다**(CLI 설정 그대로 — 설정이 전권이면 전권으로 돈다, SECURITY.md)
/// - 그 밖(따르기 끔 · 설정에 샌드박스 없음)은 이전처럼 스레드가 쓰던 값으로 고정(`resume_overrides` — 전권은 workspace-write 로 낮춤 · 모르면 read-only).
///   설정에 샌드박스가 없으면 CLI 가 그 스레드에 고른 값이 곧 그 스레드의 기록이다
/// - 승인 정책은 늘 `never`(비대화형 실행이라 답할 사람이 없다) · 모델 덮어쓰기가 있으면 `model="…"`
fn resume_overrides_for(prefs: &crate::cli_prefs::CliPrefs, ts: Option<&ThreadSandbox>, config_sandbox: bool) -> Vec<String> {
    let mut out = if let Some(sb) = &prefs.codex_sandbox {
        vec![format!("sandbox_mode=\"{sb}\""), format!("approval_policy=\"{RESUME_APPROVAL}\"")]
    } else if prefs.follow && config_sandbox {
        vec![format!("approval_policy=\"{RESUME_APPROVAL}\"")]
    } else {
        resume_overrides(ts)
    };
    out.extend(crate::cli_prefs::codex_model_override(prefs));
    out.extend(crate::cli_prefs::codex_effort_override(prefs));
    out
}

/// 스레드가 마지막 턴에 쓴 샌드박스 종류(세션 제어 보기 — `session_ctl::observed`). 모르면 None
pub(crate) fn thread_sandbox_kind(thread_id: &str) -> Option<String> {
    if !crate::channel::valid_session_id(thread_id) {
        return None;
    }
    thread_sandbox_in(&paths::codex_sessions_dir(), thread_id).map(|t| t.kind)
}

/// 새 작업의 옵션(`exec` 뒤) — 샌드박스 덮어쓰기 > 설정에 샌드박스가 없으면 workspace-write(exec 기본 read-only 로는 일을 못 한다) · 모델 덮어쓰기
fn start_flags(prefs: &crate::cli_prefs::CliPrefs, config_sandbox: bool) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(sb) = &prefs.codex_sandbox {
        a.extend(["--sandbox".to_string(), sb.clone()]);
    } else if !config_sandbox {
        a.extend(["--sandbox".to_string(), "workspace-write".to_string()]);
    }
    if let Some(m) = crate::cli_prefs::codex_model_override(prefs) {
        a.extend(["-c".to_string(), m]);
    }
    if let Some(e) = crate::cli_prefs::codex_effort_override(prefs) {
        a.extend(["-c".to_string(), e]);
    }
    a
}

/// 새 작업: 고른 폴더에서 `codex exec`. 반환: 세션(스레드) ID
#[cfg(test)]
pub fn start(cwd: &Path, text: &str, images: &[PathBuf]) -> Result<String, String> {
    start_with(cwd, text, images, &crate::session_ctl::Ov::default())
}

/// 새 작업 — 화면에서 고른 샌드박스·모델·effort(`ov`, 비면 설정 그대로)를 붙인다(`exec` 는 `--sandbox` 를 받는다)
pub fn start_with(cwd: &Path, text: &str, images: &[PathBuf], ov: &crate::session_ctl::Ov) -> Result<String, String> {
    // 오프라인 스위치 — 새 Codex 작업(바깥 서버를 부른다)을 띄우지 않는다
    crate::net_gate::check()?;
    safe_prompt(text)?;
    if !cwd.is_dir() {
        return Err("폴더가 없습니다".into());
    }
    let mut c = codex_cmd_for(true)?;
    c.current_dir(cwd).args(["exec", "--json", "--skip-git-repo-check"]);
    let prefs = crate::session_ctl::layered(crate::cli_prefs::load_or_inherit(), ov, crate::session_ctl::Agent::Codex);
    c.args(start_flags(&prefs, config_sets_sandbox()));
    // 말은 표준입력으로
    c.args(image_args(images)).arg("--").arg("-");
    spawn_exec(c, None, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 오프라인 스위치가 켜져 있으면 새 Codex 작업을 띄우지 않는다 — 확인이 먼저라 폴더·CLI 를 보지도 않는다(확인을 빼면 "폴더가 없습니다")
    #[test]
    fn offline_switch_starts_no_codex_task() {
        let _off = crate::net_gate::force(true);
        let none = std::env::temp_dir().join("ai-inbox-offline-none-7a1d");
        assert_eq!(start_with(&none, "안녕", &[], &crate::session_ctl::Ov::default()).unwrap_err(), crate::net_gate::NOTE);
    }

    #[test]
    fn prompt_must_start_with_header() {
        assert!(safe_prompt("--dangerously-bypass-approvals-and-sandbox").is_err());
        assert!(safe_prompt(&crate::conoti::wrap_desk("안녕")).is_ok());
    }

    /// 열린 Codex 대기열이 민감 칸이 든 답을 거절할 때도 같은 안내(답 카드에서 고쳐 다시 · 입력창으로 우회하지 않음)
    #[test]
    fn queue_refusal_points_back_to_the_answer_card() {
        assert!(QUEUE_SECRET.starts_with("민감 칸이 든 답은 지금 세션 종류로는 보낼 수 없습니다 — 세션을 다시 열거나 값을 빼고 보내세요"), "{QUEUE_SECRET}");
        assert!(!QUEUE_SECRET.contains("입력창"), "{QUEUE_SECRET}");
    }

    fn ts(kind: &str) -> ThreadSandbox {
        ThreadSandbox { kind: kind.into(), ..Default::default() }
    }

    fn has(o: &[String], s: &str) -> bool {
        o.iter().any(|x| x == s)
    }

    /// 보안 점검: `exec resume` 은 스레드 값이 아니라 설정 값을 쓴다 — 샌드박스·승인 정책을 **늘** 명시한다.
    /// 쓰던 값(read-only·workspace-write)은 그대로, 전권은 workspace-write 로 낮추고, 모르면 가장 좁은 read-only
    #[test]
    fn resume_never_runs_without_a_sandbox() {
        for (t, want) in [
            (Some(ts("workspace-write")), "workspace-write"),
            (Some(ts("read-only")), "read-only"),
            (Some(ts("danger-full-access")), "workspace-write"),
            (None, "read-only"),
        ] {
            let o = resume_overrides(t.as_ref());
            assert!(has(&o, &format!("sandbox_mode=\"{want}\"")), "{t:?} → {o:?}");
            assert!(has(&o, "approval_policy=\"never\""), "승인 정책도 늘 명시: {o:?}");
            assert!(o.iter().all(|x| !x.contains("danger-full-access")), "{o:?}");
        }
        // workspace-write 스레드는 세부값도 기록대로 — 설정이 쓰기 루트·네트워크를 넓혀도 따라가지 않는다
        let w = ThreadSandbox {
            kind: "workspace-write".into(),
            network_access: Some(false),
            exclude_tmpdir_env_var: Some(true),
            exclude_slash_tmp: None,
            writable_roots: vec!["/w/extra \"q\"".into()],
        };
        let o = resume_overrides(Some(&w));
        assert!(has(&o, "sandbox_workspace_write.network_access=false"), "{o:?}");
        assert!(has(&o, "sandbox_workspace_write.exclude_tmpdir_env_var=true"), "{o:?}");
        assert!(!o.iter().any(|x| x.contains("exclude_slash_tmp")), "기록에 없는 값은 건드리지 않는다");
        assert!(has(&o, r#"sandbox_workspace_write.writable_roots=["/w/extra \"q\""]"#), "{o:?}");
        assert!(has(&resume_overrides(Some(&ts("workspace-write"))), "sandbox_workspace_write.writable_roots=[]"), "기록에 없으면 빈 목록");
        // 전권을 낮춘 경우의 세부값은 설정을 따른다(스레드엔 세부값이 없다)
        assert!(!resume_overrides(Some(&ts("danger-full-access"))).iter().any(|x| x.starts_with("sandbox_workspace_write.")));
    }

    #[test]
    fn sandbox_policy_is_read_strictly() {
        let p = |s: &str| sandbox_of(&serde_json::from_str::<Value>(s).unwrap());
        assert_eq!(p(r#"{"type":"read-only"}"#), Some(ts("read-only")));
        assert_eq!(p(r#"{"mode":"workspace-write"}"#).map(|t| t.kind), Some("workspace-write".into()), "옛 형식");
        assert_eq!(p(r#"{"type":"external-sandbox"}"#), None, "모르는 종류 = 모름");
        assert_eq!(p(r#"{"type":"workspace-write","writable_roots":[1]}"#), None, "형식 오류 = 모름");
        assert_eq!(p(r#"{"type":"workspace-write","network_access":"yes"}"#), None);
        assert_eq!(p(r#"{}"#), None);
        let w = p(r#"{"type":"workspace-write","network_access":true,"exclude_slash_tmp":false,"writable_roots":["/a"]}"#).unwrap();
        assert_eq!((w.network_access, w.exclude_slash_tmp, w.exclude_tmpdir_env_var, w.writable_roots), (Some(true), Some(false), None, vec!["/a".to_string()]));
    }

    /// 보안 점검 재현을 인자 수준에서: 가짜 Codex 홈(설정 danger-full-access·승인 on-request, 기록의 마지막 턴 workspace-write) →
    /// 이어서 실행 인자에 스레드 값이 명시된다. 실제 codex 대신 받은 인자를 그대로 적는 가짜 실행 파일로 확인한다(모델 호출 없음)
    #[cfg(unix)]
    #[test]
    fn resume_args_pin_the_thread_sandbox_when_config_is_wider() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("aiinbox-codex-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("codex-home");
        let day = home.join("sessions/2026/10/02");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(home.join("config.toml"), "sandbox_mode = \"danger-full-access\"\napproval_policy = \"on-request\"\n").unwrap();
        let tid = "019a0000-0000-7000-8000-0000000000a1";
        let tc = |policy: &str| format!(r#"{{"timestamp":"2026-10-02T00:00:00.000Z","type":"turn_context","payload":{{"cwd":"/w","sandbox_policy":{policy}}}}}"#);
        let mut lines = vec![
            format!(r#"{{"timestamp":"2026-10-02T00:00:00.000Z","type":"session_meta","payload":{{"id":"{tid}","cwd":"/w"}}}}"#),
            tc(r#"{"type":"danger-full-access"}"#),
            tc(r#"{"type":"workspace-write","network_access":false,"exclude_tmpdir_env_var":false,"exclude_slash_tmp":false}"#),
        ];
        // 마지막 턴이 길다(turn_context 뒤로 4MB 넘게) — 더 넓은 창에서 찾는다
        let filler = format!(r#"{{"timestamp":"2026-10-02T00:00:01.000Z","type":"response_item","payload":{{"type":"message","text":"{}"}}}}"#, "x".repeat(64 * 1024));
        lines.extend(std::iter::repeat_n(filler, 80));
        std::fs::write(day.join(format!("rollout-2026-10-02T00-00-00-{tid}.jsonl")), lines.join("\n") + "\n").unwrap();
        let found = thread_sandbox_in(&home.join("sessions"), tid).expect("마지막 턴의 샌드박스");
        assert_eq!(found.kind, "workspace-write");
        assert_eq!(thread_sandbox_in(&home.join("sessions"), "019a0000-0000-7000-8000-0000000000ff"), None, "기록 없음 = 모름");

        let exe = root.join("fake-codex");
        std::fs::write(&exe, "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\000' \"$a\"; done > \"$ARGS_OUT\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = root.join("argv");
        let mut fake = Command::new(&exe);
        fake.env("ARGS_OUT", &out).env("CODEX_HOME", &home);
        let st = resume_command(fake, &root, tid, &resume_overrides(Some(&found)), &[]).status().unwrap();
        assert!(st.success());
        let raw = std::fs::read(&out).unwrap();
        let argv: Vec<String> = raw.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        assert_eq!(&argv[..4], ["exec", "resume", "--json", "--skip-git-repo-check"]);
        let overrides: Vec<String> = argv.windows(2).filter(|w| w[0] == "-c").map(|w| w[1].clone()).collect();
        assert!(has(&overrides, "sandbox_mode=\"workspace-write\""), "{argv:?}");
        assert!(has(&overrides, "approval_policy=\"never\""), "{argv:?}");
        assert!(has(&overrides, "sandbox_workspace_write.network_access=false"), "{argv:?}");
        assert!(argv.iter().all(|a| !a.contains("danger-full-access") && !a.contains("dangerously")), "{argv:?}");
        assert_eq!(argv[argv.len() - 3..], ["--".to_string(), tid.to_string(), "-".to_string()], "말은 표준입력(-) — -- 뒤 맨 끝");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// CLI 설정 따르기(0.14.0 기본): 설정에 샌드박스가 있으면 이어 실행에 샌드박스를 붙이지 않는다(승인 정책 never 만) — 설정이 없으면
    /// 스레드 값(이전 방식). 따르기를 끄면 늘 스레드 값. 덮어쓰기는 앞서고 전권은 고를 수 없다. 모델 덮어쓰기는 `-c model="…"`
    #[test]
    fn resume_overrides_follow_cli_config_and_overrides_win() {
        use crate::cli_prefs::CliPrefs;
        let full = ts("danger-full-access");
        let inherit = CliPrefs::inherit();
        assert_eq!(resume_overrides_for(&inherit, Some(&full), true), ["approval_policy=\"never\""], "설정에 샌드박스가 있으면 CLI 설정 그대로");
        assert_eq!(resume_overrides_for(&inherit, Some(&full), false), resume_overrides(Some(&full)), "설정에 없으면 스레드 값(전권은 낮춤)");
        assert!(has(&resume_overrides_for(&inherit, Some(&full), false), "sandbox_mode=\"workspace-write\""));
        let pinned = CliPrefs { follow: false, ..Default::default() };
        assert_eq!(resume_overrides_for(&pinned, None, true), resume_overrides(None), "따르기 끔: 이전 방식(모르면 read-only)");
        let over = CliPrefs { follow: true, codex_sandbox: Some("read-only".into()), codex_model: Some("gpt-x".into()), ..Default::default() };
        assert_eq!(
            resume_overrides_for(&over, Some(&full), true),
            ["sandbox_mode=\"read-only\"", "approval_policy=\"never\"", "model=\"gpt-x\""]
        );
        for p in [&inherit, &pinned, &over] {
            for cfg in [true, false] {
                let o = resume_overrides_for(p, Some(&full), cfg);
                assert!(has(&o, "approval_policy=\"never\""), "승인 정책은 늘: {o:?}");
                assert!(o.iter().all(|x| !x.contains("danger-full-access")), "앱이 전권을 붙이지 않는다: {o:?}");
            }
        }
        // 새 작업
        assert_eq!(start_flags(&inherit, true), Vec::<String>::new(), "설정에 샌드박스가 있으면 붙이지 않는다");
        assert_eq!(start_flags(&inherit, false), ["--sandbox", "workspace-write"]);
        assert_eq!(start_flags(&over, false), ["--sandbox", "read-only", "-c", "model=\"gpt-x\""]);
    }

    /// 말 본문은 명령줄 인자(다른 사용자 프로세스의 `ps` 에 보임)가 아니라 표준입력으로 — `codex exec resume … -`·`codex exec … -`.
    /// 받은 인자와 표준입력을 그대로 적는 가짜 실행 파일로 확인한다(모델 호출 없음). 열린 세션 대기열(`codex queue`)은 인자로만 받으므로 민감 칸이 든 답은 거절
    #[cfg(unix)]
    #[test]
    fn resume_message_is_not_on_the_command_line() {
        use std::os::unix::fs::PermissionsExt;
        let tid = "019a0000-0000-7000-8000-0000000000b1";
        let text = crate::conoti::wrap_desk("질문에 답합니다.\n1. 접속 비밀번호는? [민감]\n   → abc-4800");
        let c = resume_command(Command::new("codex"), Path::new("/"), tid, &resume_overrides(None), &[]);
        let argv: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(argv.iter().all(|a| !a.contains("abc-4800")), "말 본문이 인자에 있다: {argv:?}");
        // 실제로 띄워 표준입력으로 받는지(spawn_exec) — 가짜 codex 는 인자·표준입력을 적고 thread.started 를 알린다
        let root = std::env::temp_dir().join(format!("aiinbox-codex-stdin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let exe = root.join("fake-codex");
        std::fs::write(
            &exe,
            format!("#!/bin/sh\nfor a in \"$@\"; do printf '%s\\000' \"$a\"; done > \"$ARGS_OUT\"\ncat > \"$STDIN_OUT\"\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"{tid}\"}}'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        for resume in [true, false] {
            let (args_out, stdin_out) = (root.join(format!("argv-{resume}")), root.join(format!("stdin-{resume}")));
            let mut fake = Command::new(&exe);
            fake.env("ARGS_OUT", &args_out).env("STDIN_OUT", &stdin_out);
            let c = if resume {
                resume_command(fake, &root, tid, &resume_overrides(None), &[])
            } else {
                fake.current_dir(&root).args(["exec", "--json", "--", "-"]);
                fake
            };
            assert_eq!(spawn_exec(c, if resume { Some(tid) } else { None }, &text).unwrap(), tid);
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !(stdin_out.exists() && std::fs::read(&stdin_out).unwrap().len() == text.len()) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(std::fs::read_to_string(&stdin_out).unwrap(), text, "말은 표준입력으로 그대로");
            let raw = std::fs::read(&args_out).unwrap();
            assert!(!String::from_utf8_lossy(&raw).contains("abc-4800"), "인자에 말이 없다");
            assert!(raw.ends_with(b"-\0"), "마지막 인자는 - (표준입력에서 읽기)");
        }
        assert!(queue(tid, &text, &[]).unwrap_err().contains("민감"), "열린 세션 대기열엔 넣지 않는다");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Windows npm 설치: 같은 폴더에 `codex.exe` 와 보조 실행 파일(`codex-code-mode-host.exe` 등)이 함께 있다.
    /// 디렉터리 순서상 보조 쪽이 먼저 나와도(`-` 0x2D < `.` 0x2E) 정확히 `codex.exe` 를 고른다(0.10.1 Windows 점검 문제 2)
    #[test]
    fn npm_install_picks_codex_exe_not_a_helper() {
        let root = std::env::temp_dir().join(format!("aiinbox-codex-npm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let touch = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let bin = "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin";
        // 보조 실행 파일만 있으면 고르지 않는다
        touch(&format!("{bin}/codex-code-mode-host.exe"));
        touch(&format!("{bin}/codex-command-runner.exe"));
        touch("a/codex-windows-sandbox-setup.exe");
        assert_eq!(find_exe_under(&root, 0), None);
        // 옛 패키지의 대상 이름 본체(`codex-<triple>.exe`)는 쓴다
        let triple = touch("bin/codex-x86_64-pc-windows-msvc.exe");
        assert_eq!(find_exe_under(&root, 0), Some(triple));
        // 정확히 codex.exe 가 있으면 그것 — 앞 폴더(`a/`)·같은 폴더의 보조 파일보다 먼저
        let exe = touch(&format!("{bin}/codex.exe"));
        assert_eq!(find_exe_under(&root, 0), Some(exe));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 옛 통합 패키지: 한 폴더에 두 아키텍처의 본체가 함께 있다 — 이 PC 의 아키텍처 것을 고른다(이름 순서로는 aarch64 가 먼저였다)
    #[test]
    fn npm_install_picks_the_exe_for_this_cpu() {
        let root = std::env::temp_dir().join(format!("aiinbox-codex-arch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let touch = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let arm = touch("bin/codex-aarch64-pc-windows-msvc.exe");
        let x64 = touch("bin/codex-x86_64-pc-windows-msvc.exe");
        assert_eq!(find_exe_for(&root, 0, "x86_64"), Some(x64.clone()));
        assert_eq!(find_exe_for(&root, 0, "aarch64"), Some(arm.clone()));
        // 아키텍처별 vendor 폴더에 codex.exe 가 둘이면 그 아키텍처 것
        let arm_exe = touch("vendor/aarch64-pc-windows-msvc/codex/codex.exe");
        let x64_exe = touch("vendor/x86_64-pc-windows-msvc/codex/codex.exe");
        assert_eq!(find_exe_for(&root, 0, "x86_64"), Some(x64_exe));
        assert_eq!(find_exe_for(&root, 0, "aarch64"), Some(arm_exe));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn inherited_env_is_dropped_but_config_and_auth_stay() {
        for k in ["CLAUDECODE", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_PID", "CODEX_THREAD_ID", "CODEX_SANDBOX"] {
            assert!(inherited(k), "{k}");
        }
        for k in ["CODEX_HOME", "CODEX_SQLITE_HOME", "PATH", "HOME"] {
            assert!(!inherited(k), "{k}");
        }
    }

    #[test]
    fn errors_are_readable() {
        let e = launch_error(b"Not inside a trusted directory and --skip-git-repo-check was not specified.", b"", Some(1));
        assert!(e.contains("신뢰하지 않습니다"), "{e}");
        let e = launch_error(b"Codex is ignoring 1 unrecognized configuration setting\nboom", b"", Some(2));
        assert!(e.ends_with("boom"), "{e}");
    }

    /// 잠금을 잡은 파일은 열린 것으로, 푼 파일은 닫힌 것으로 본다 — 검사가 잠금을 빼앗지 않는다
    #[cfg(unix)]
    #[test]
    fn lock_detection_does_not_take_the_lock() {
        use std::os::unix::io::AsRawFd;
        let dir = std::env::temp_dir().join(format!("aiinbox-codex-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("0199e000-0000-7000-8000-0000000000a1.lock");
        std::fs::write(&p, b"").unwrap();
        assert_eq!(locked(&p), Some(false));
        // 다른 프로세스가 잡은 것처럼: 자식 프로세스가 flock 을 잡고 기다린다
        let mut child = Command::new("/usr/bin/python3")
            .args([
                "-c",
                "import fcntl,sys,time;f=open(sys.argv[1],'r');fcntl.flock(f,fcntl.LOCK_EX);print('ok',flush=True);time.sleep(30)",
                p.to_str().unwrap(),
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ok");
        assert_eq!(locked(&p), Some(true));
        assert_eq!(locked(&p), Some(true), "검사가 잠금을 빼앗으면 두 번째에 달라진다");
        // 이 프로세스가 배타 잠금을 잡을 수 없어야 한다 = 자식이 여전히 잡고 있다
        let f = std::fs::File::open(&p).unwrap();
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        assert_ne!(r, 0);
        let _ = child.kill();
        let _ = child.wait();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(locked(&p), Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
