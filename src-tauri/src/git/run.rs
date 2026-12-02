//! 외부 `git` 실행 — 인자는 배열로만(셸 문자열 없음) · 안전 옵션 · 시간 제한 · 출력 상한 · 취소 · 홈 안으로 가두기

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 읽기(상태·diff·목록) 시간 제한 — 넘기면 끊고 화면이 "취소·다시"를 보인다
pub const LIMIT_READ: Duration = Duration::from_secs(5);
/// stage(`git add`) 시간 제한
pub const LIMIT_ADD: Duration = Duration::from_secs(30);
/// 커밋 시간 제한 — 훅(검사·시험)이 돌 수 있어 길게 둔다
pub const LIMIT_COMMIT: Duration = Duration::from_secs(180);
/// 워크트리 만들기(파일을 꺼내 놓는다) 시간 제한
pub const LIMIT_WORKTREE: Duration = Duration::from_secs(120);

/// 모든 git 호출 앞에 붙는 옵션.
/// - `--literal-pathspecs`: 경로를 글롭으로 풀지 않는다(`*.txt` 를 고르면 그 이름 하나만 — 고른 파일만 stage)
/// - `core.fsmonitor=false`: 설정에 적힌 감시 프로그램을 띄우지 않는다(읽기만 하려다 남의 프로그램을 돌리지 않게)
/// - `core.quotepath=false` · `color.ui=false` · `core.pager=cat` · `--no-pager`: 사람이 읽는 출력도 날것 그대로
pub const SAFE_ARGS: &[&str] = &[
    "--no-pager",
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.quotepath=false",
    "-c",
    "color.ui=false",
    "-c",
    "core.pager=cat",
];

/// 앱 환경에서 물려받으면 엉뚱한 저장소를 가리키게 하는 변수 — 지운다
const DROP_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_EXTERNAL_DIFF",
    "GIT_PAGER",
];

/// 화면의 "취소" — 값이 바뀌면 그 전에 시작한 취소 가능한 호출이 끊긴다
static CANCEL_GEN: AtomicU64 = AtomicU64::new(0);

pub fn cancel_all() {
    CANCEL_GEN.fetch_add(1, Ordering::SeqCst);
}

pub fn cancel_token() -> u64 {
    CANCEL_GEN.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// 스스로 끝났다(종료 코드는 `code`)
    Exited,
    /// 시간 제한을 넘겨 끊었다
    TimedOut,
    /// 화면이 취소했다
    Canceled,
    /// 출력 상한에 닿아 끊었다(`kill_on_cap`)
    Capped,
}

#[derive(Debug)]
pub struct Out {
    pub end: End,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// 상한을 넘은 출력을 버렸다
    pub out_clipped: bool,
    pub err_clipped: bool,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.end == End::Exited && self.code == Some(0)
    }
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Opts {
    pub limit: Duration,
    /// 취소 가능한 호출이면 시작할 때의 `cancel_token()`
    pub cancel: Option<u64>,
    pub out_cap: usize,
    pub err_cap: usize,
    /// stdout 이 상한에 닿으면 끊는다(목록은 앞부분만 있으면 된다). 거짓이면 넘치는 출력은 읽어 버린다(훅이 끝나게)
    pub kill_on_cap: bool,
    pub input: Option<Vec<u8>>,
    /// 읽기 호출 — `GIT_OPTIONAL_LOCKS=0`(상태를 읽으며 index 를 다시 쓰지 않는다)
    pub read_only: bool,
    /// 오류 문구를 영어로 고정(저장소 아님 판정용)
    pub c_locale: bool,
}

impl Opts {
    pub fn read() -> Self {
        Opts {
            limit: LIMIT_READ,
            cancel: None,
            out_cap: 1 << 20,
            err_cap: 64 << 10,
            kill_on_cap: true,
            input: None,
            read_only: true,
            c_locale: false,
        }
    }
    pub fn write(limit: Duration) -> Self {
        Opts { limit, out_cap: 256 << 10, err_cap: 256 << 10, kill_on_cap: false, read_only: false, ..Opts::read() }
    }
}

/// 출력 읽기 — 상한까지만 모으고, 넘치면 표시만 하고 버리며 계속 읽는다(쓰는 쪽이 막혀 서지 않게).
/// 다 읽으면 채널로 보낸다(기다리는 쪽이 시간 제한을 걸 수 있게)
fn reader(mut r: impl Read + Send + 'static, cap: usize, over: Arc<AtomicBool>) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(buf.len());
                    if n > room {
                        buf.extend_from_slice(&chunk[..room]);
                        over.store(true, Ordering::SeqCst);
                    } else {
                        buf.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        }
        let _ = tx.send(buf);
    });
    rx
}

/// git 이 끝난 뒤에도 출력 파이프가 안 닫히면(훅이 띄운 백그라운드 프로세스가 물고 있으면) 이만큼만 기다린다
const DRAIN_WAIT: Duration = Duration::from_secs(2);

/// 프로세스 묶음째 끊는다(unix: 훅·자식까지). Windows 는 git 프로세스만
fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // SAFETY: 우리가 만든 프로세스 묶음(process_group(0))에만 신호를 보낸다
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        let until = Instant::now() + Duration::from_millis(800);
        while Instant::now() < until {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// 프로그램 하나를 돌린다. Err 는 띄우지도 못했을 때만
pub fn run_prog(prog: &Path, args: &[OsString], cwd: &Path, o: &Opts) -> Result<Out, String> {
    let mut c = Command::new(prog);
    c.args(args).current_dir(cwd);
    for k in DROP_ENV {
        c.env_remove(k);
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    if o.read_only {
        c.env("GIT_OPTIONAL_LOCKS", "0");
    }
    if o.c_locale {
        c.env("LC_ALL", "C");
    }
    #[cfg(test)]
    {
        // 시험은 사용자의 전역·시스템 git 설정을 읽지 않는다(서명·훅 경로 같은 개인 설정에 흔들리지 않게)
        c.env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" }).env("GIT_CONFIG_NOSYSTEM", "1");
    }
    if let Some(p) = extra_path() {
        c.env("PATH", p);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    crate::deliver::no_console(&mut c);
    c.stdin(if o.input.is_some() { Stdio::piped() } else { Stdio::null() });
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let t0 = Instant::now();
    let mut child = c.spawn().map_err(|e| format!("git 을 실행하지 못함: {e}"))?;
    if let (Some(data), Some(mut sin)) = (o.input.clone(), child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = sin.write_all(&data);
        });
    }
    let out_over = Arc::new(AtomicBool::new(false));
    let err_over = Arc::new(AtomicBool::new(false));
    let ho = reader(child.stdout.take().expect("piped"), o.out_cap, out_over.clone());
    let he = reader(child.stderr.take().expect("piped"), o.err_cap, err_over.clone());
    let until = t0 + o.limit;
    let end = loop {
        match child.try_wait() {
            Ok(Some(_)) => break End::Exited,
            Ok(None) => {}
            Err(_) => break End::Exited,
        }
        if o.kill_on_cap && out_over.load(Ordering::SeqCst) {
            stop(&mut child);
            break End::Capped;
        }
        if o.cancel.is_some_and(|g| g != cancel_token()) {
            stop(&mut child);
            break End::Canceled;
        }
        if Instant::now() >= until {
            stop(&mut child);
            break End::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let status = child.wait().ok();
    let mut stdout = ho.recv_timeout(DRAIN_WAIT);
    let mut stderr = he.recv_timeout(DRAIN_WAIT);
    if stdout.is_err() || stderr.is_err() {
        // 남은 자식이 파이프를 물고 있다 — 묶음째 끊고 조금 더 기다린 뒤, 그래도 안 오면 읽은 것 없이 간다(멈추지 않는다)
        #[cfg(unix)]
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        if stdout.is_err() {
            stdout = ho.recv_timeout(Duration::from_millis(500));
        }
        if stderr.is_err() {
            stderr = he.recv_timeout(Duration::from_millis(500));
        }
    }
    let stdout = stdout.unwrap_or_default();
    let stderr = stderr.unwrap_or_default();
    Ok(Out {
        end,
        code: if end == End::Exited { status.and_then(|s| s.code()) } else { None },
        stdout,
        stderr,
        out_clipped: out_over.load(Ordering::SeqCst),
        err_clipped: err_over.load(Ordering::SeqCst),
    })
}

/// GUI 로 띄운 앱의 PATH 는 짧다(macOS) — 훅이 흔한 도구 위치를 찾게 **뒤에** 덧붙인다(앞 순서는 그대로)
fn extra_path() -> Option<OsString> {
    if cfg!(windows) {
        return None;
    }
    let cur = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&cur).collect();
    let mut add = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), PathBuf::from("/usr/bin"), PathBuf::from("/bin")];
    if let Some(h) = dirs::home_dir() {
        add.push(h.join(".local/bin"));
    }
    let before = dirs.len();
    for d in add {
        if !dirs.contains(&d) && d.is_dir() {
            dirs.push(d);
        }
    }
    if dirs.len() == before {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

/// `git` 실행 파일. macOS 의 `/usr/bin/git` 은 개발 도구가 없으면 설치 창을 띄우는 껍데기라 실제 도구가 있을 때만 쓴다
pub fn find_git() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for d in std::env::split_paths(&path) {
            let p = d.join("git.exe");
            if p.is_file() {
                return Some(p);
            }
        }
        for p in [r"C:\Program Files\Git\cmd\git.exe", r"C:\Program Files (x86)\Git\cmd\git.exe"] {
            if Path::new(p).is_file() {
                return Some(PathBuf::from(p));
            }
        }
        None
    }
    #[cfg(unix)]
    {
        for p in ["/opt/homebrew/bin/git", "/usr/local/bin/git"] {
            if Path::new(p).is_file() {
                return Some(PathBuf::from(p));
            }
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        for d in std::env::split_paths(&path) {
            let p = d.join("git");
            if p.is_file() && p != Path::new("/usr/bin/git") {
                return Some(p);
            }
        }
        let shim = Path::new("/usr/bin/git");
        if !shim.is_file() {
            return None;
        }
        if cfg!(target_os = "macos") {
            let real = ["/Library/Developer/CommandLineTools/usr/bin/git", "/Applications/Xcode.app/Contents/Developer/usr/bin/git"];
            if !real.iter().any(|p| Path::new(p).is_file()) {
                return None;
            }
        }
        Some(shim.to_path_buf())
    }
}

/// 작업 폴더를 홈 안으로 가둔다 — 심볼릭 링크를 풀어(정규화) 본 실제 위치가 홈 밖이면 거절
#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    /// 세션에 작업 폴더가 없다
    NoCwd,
    /// 폴더가 없다(지웠거나 옮겼다)
    Missing,
    /// 홈 밖(링크를 따라가 밖으로 나가는 것 포함) · 앱 내부 폴더
    Outside,
}

pub fn confine(cwd: &str, home: &Path) -> Result<PathBuf, Skip> {
    if cwd.trim().is_empty() {
        return Err(Skip::NoCwd);
    }
    let p = Path::new(cwd);
    if !p.is_absolute() {
        return Err(Skip::Outside);
    }
    if crate::paths::is_internal_cwd(cwd) {
        return Err(Skip::Outside);
    }
    let real = std::fs::canonicalize(p).map_err(|_| Skip::Missing)?;
    if !real.is_dir() {
        return Err(Skip::Missing);
    }
    inside(&real, home).then_some(real).ok_or(Skip::Outside)
}

/// `real`(정규화한 경로)이 홈 안인가 — 홈도 정규화해 비교한다
pub fn inside(real: &Path, home: &Path) -> bool {
    let Ok(h) = std::fs::canonicalize(home) else { return false };
    real.starts_with(&h)
}

/// 화면·기록에 보일 명령 줄 — 안전 옵션은 빼고 사람이 다시 칠 수 있는 꼴로(값은 따옴표)
pub fn shown(args: &[&str]) -> String {
    let mut s = String::from("git");
    for a in args {
        s.push(' ');
        if a.is_empty() || a.chars().any(|c| c.is_whitespace() || "\"'$`\\;&|<>(){}*?!#".contains(c)) {
            s.push('\'');
            s.push_str(&a.replace('\'', "'\\''"));
            s.push('\'');
        } else {
            s.push_str(a);
        }
    }
    s
}

/// 저장소 하나에서 git 을 돌리는 손잡이
#[derive(Debug, Clone)]
pub struct Git {
    pub exe: PathBuf,
    /// 저장소 뿌리(작업 트리 맨 위) — 모든 호출의 작업 폴더. 경로는 여기 기준
    pub root: PathBuf,
}

impl Git {
    pub fn run(&self, args: &[&str], o: &Opts) -> Result<Out, String> {
        run_in(&self.exe, &self.root, args, o)
    }
}

pub fn run_in(exe: &Path, cwd: &Path, args: &[&str], o: &Opts) -> Result<Out, String> {
    let mut all: Vec<OsString> = SAFE_ARGS.iter().map(OsString::from).collect();
    all.extend(args.iter().map(OsString::from));
    run_prog(exe, &all, cwd, o)
}

/// NUL 로 끝나는 경로 목록(`--pathspec-from-file=- --pathspec-file-nul` · `--stdin -z` 입력)
pub fn nul_list<S: AsRef<str>>(items: &[S]) -> Vec<u8> {
    let mut v = Vec::new();
    for s in items {
        v.extend_from_slice(s.as_ref().as_bytes());
        v.push(0);
    }
    v
}
