//! 단일 실행(0.12.0) — macOS·Linux. Windows 는 그대로 `tauri-plugin-single-instance`(세션 이름공간의 이름 있는 뮤텍스 + 숨은 창).
//!
//! 예전(0.10.1 까지)에는 플러그인이 **모든 사용자가 쓰는 `/tmp` 의 고정 이름** `/tmp/com_yeojeonghun_ai_inbox_si.sock` 을 썼다 —
//! 이 PC 의 다른 사용자가 그 이름을 먼저 잡으면 앱이 그 소켓에 알리고 스스로 끝나거나(실행 방해) 단일 실행이 풀렸고,
//! 받는 쪽은 길이 제한 없이 끝까지 읽었다(보안 점검). 이제는 **이 사용자만 들어가는 폴더**(데이터 폴더, 700)에서:
//!
//! 1. 잠금 파일 `single.lock`(600)에 비차단 `flock` 을 잡으면 이 프로세스가 주인이다 — 남은 소켓 파일을 지우고 `single.sock`(600)을 열어 기다린다.
//! 2. 못 잡으면 주인이 있다 — 소켓에 [`SHOW`] 를 보내고 끝난다. 소켓이 없거나 안 받으면(주인이 끝나는 중 — 업데이트 뒤 다시 시작·개명 이행)
//!    잠금이 풀릴 때까지 [`WAIT`] 동안 다시 해 본다. 끝내 안 되면 그냥 끝난다(둘이 함께 돌지 않게 — 같은 DB·같은 중계 신원을 두고 다툰다).
//! 3. 옛 판(플러그인 — 0.10.x·0.12.0 내부판)이 떠 있으면 **`/tmp` 의 옛 소켓이 이 사용자 소유의 소켓일 때만** 거기에 알리고 끝난다
//!    (이행 중 이중 실행 방지). 남의 것·소켓이 아닌 것이면 건드리지 않는다. 옛 판은 새 판의 소켓을 모르므로, 새 판이 도는 중에
//!    옛 판을 따로 띄우면 둘이 함께 뜰 수 있다(이행 중 임시 공존 — 업데이트는 같은 자리의 앱을 바꾸므로 보통 일어나지 않는다).
//!
//! 받는 쪽은 연결마다 1초·[`MSG_MAX`] 바이트까지만 읽는다. 소켓 경로가 너무 길면(유닉스 소켓 이름 한도) 사용자 전용 임시 폴더
//! (`$TMPDIR` — macOS 는 사용자별 700 · `$XDG_RUNTIME_DIR`)를 쓰고, 그것도 없으면 잠금만 쓴다(알리기 없이 끝남).

#![cfg(unix)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 뒤에 뜬 프로세스가 주인에게 보내는 말
pub const SHOW: &[u8] = b"show\n";
/// 받는 쪽이 한 연결에서 읽는 최대 바이트
pub const MSG_MAX: u64 = 1024;
/// 주인이 끝나는 중일 때 잠금이 풀리길 기다리는 시간
pub const WAIT: Duration = Duration::from_secs(5);
/// 옛 판(tauri-plugin-single-instance 2.x, identifier `com.yeojeonghun.ai-inbox`)의 소켓
pub const LEGACY_SOCK: &str = "/tmp/com_yeojeonghun_ai_inbox_si.sock";

const LOCK_NAME: &str = "single.lock";
const SOCK_NAME: &str = "single.sock";
/// 유닉스 소켓 경로 한도(macOS 104 · Linux 108, 끝의 NUL 포함)보다 넉넉히 작게
const SOCK_PATH_MAX: usize = 100;

/// 시작 판정
pub enum Start {
    /// 이 프로세스가 주인 — [`Primary::serve`] 로 기다리고, 끝날 때 [`Guard::cleanup`]
    Primary(Primary),
    /// 다른 인스턴스(새 판 또는 옛 판)에 알렸다 — 이 프로세스는 끝난다
    Notified,
    /// 주인이 있는데 알리지 못했다(기다려도 잠금이 안 풀림) — 이 프로세스는 끝난다
    Busy,
}

pub struct Primary {
    pub listener: Option<UnixListener>,
    pub guard: Guard,
}

/// 잠금(프로세스가 살아 있는 동안 쥔다)과 지울 소켓 경로
pub struct Guard {
    _lock: File,
    sock: Option<PathBuf>,
}

impl Guard {
    /// 끝날 때(Tauri `RunEvent::Exit`) — 소켓 파일을 지운다. 잠금은 프로세스가 끝나면 풀린다
    pub fn cleanup(&self) {
        if let Some(s) = &self.sock {
            let _ = std::fs::remove_file(s);
        }
    }
}

impl Primary {
    /// 연결마다 1초·[`MSG_MAX`] 바이트까지 읽고 [`SHOW`] 면 `on_show`. 소켓이 없으면 아무것도 안 한다
    pub fn serve(listener: UnixListener, on_show: impl Fn() + Send + 'static) {
        let _ = std::thread::Builder::new().name("single-instance".into()).spawn(move || {
            for conn in listener.incoming() {
                let Ok(s) = conn else { continue };
                if read_msg(s).as_deref() == Some(SHOW) {
                    on_show();
                }
            }
        });
    }
}

fn read_msg(mut s: UnixStream) -> Option<Vec<u8>> {
    // 보낸 쪽이 이미 닫은 소켓에는 macOS 가 시간 제한 설정을 거절한다(EINVAL) — 그때는 기다리지 않고 남은 것만 읽는다
    if s.set_read_timeout(Some(Duration::from_secs(1))).is_err() {
        s.set_nonblocking(true).ok()?;
    }
    let mut buf = Vec::new();
    // 시간 초과·오류여도 읽은 만큼만 본다 — 상한을 넘는 것은 읽지 않는다
    let _ = (&mut s).take(MSG_MAX).read_to_end(&mut buf);
    Some(buf)
}

/// 이 사용자만 쓰는 폴더인가(내 것 · 심볼릭 링크 아님 · 그룹·다른 사용자 권한 없음)
fn private_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::getuid() } && m.mode() & 0o077 == 0)
}

/// 소켓을 둘 곳 — `dir`(데이터 폴더)이 짧으면 거기, 아니면 사용자 전용 임시 폴더
fn sock_path(dir: &Path) -> Option<PathBuf> {
    let fits = |p: &Path| p.as_os_str().len() <= SOCK_PATH_MAX;
    let main = dir.join(SOCK_NAME);
    if fits(&main) {
        return Some(main);
    }
    for var in ["TMPDIR", "XDG_RUNTIME_DIR"] {
        let Some(base) = std::env::var_os(var).map(PathBuf::from).filter(|b| b.is_absolute() && private_dir(b)) else { continue };
        let p = base.join("com.yeojeonghun.ai-inbox.sock");
        if fits(&p) {
            return Some(p);
        }
    }
    None
}

fn try_lock(f: &File) -> bool {
    // SAFETY: 이 파일 설명자에 대한 비차단 배타 잠금 시도뿐이다
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn notify(sock: &Path) -> bool {
    let Ok(mut s) = UnixStream::connect(sock) else { return false };
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    s.write_all(SHOW).is_ok() && s.shutdown(std::net::Shutdown::Write).is_ok()
}

/// 옛 판(플러그인)의 소켓 — 이 사용자 소유의 소켓일 때만 연결해 알린다(남의 것은 건드리지 않는다)
fn notify_legacy(legacy: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let Ok(m) = std::fs::symlink_metadata(legacy) else { return false };
    if !m.file_type().is_socket() || m.uid() != unsafe { libc::getuid() } {
        return false;
    }
    let Ok(mut s) = UnixStream::connect(legacy) else { return false };
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    // 옛 플러그인 형식: 작업 폴더 \0\0 인자들(\0 로 이음) — 옛 판은 이것을 받으면 창을 보여 준다
    s.write_all(b"\0\0ai-inbox").is_ok()
}

/// 단일 실행 판정. `dir` = 이 사용자의 데이터 폴더(없으면 700 으로 만든다), `legacy` = 옛 판 소켓(시험은 가짜 경로)
pub fn acquire(dir: &Path, legacy: Option<&Path>, wait: Duration) -> Result<Start, String> {
    crate::paths::ensure_private_dir(dir);
    if !private_dir(dir) {
        return Err("데이터 폴더가 이 사용자 전용이 아님".into());
    }
    if legacy.is_some_and(notify_legacy) {
        return Ok(Start::Notified);
    }
    let lock_path = dir.join(LOCK_NAME);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&lock_path)
        .map_err(|e| format!("잠금 파일: {e}"))?;
    let _ = std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o600));
    let sock = sock_path(dir);
    let until = Instant::now() + wait;
    loop {
        if try_lock(&lock) {
            let listener = sock.as_deref().and_then(|s| {
                let _ = std::fs::remove_file(s);
                let l = UnixListener::bind(s).ok()?;
                let _ = std::fs::set_permissions(s, std::fs::Permissions::from_mode(0o600));
                Some(l)
            });
            let sock = listener.as_ref().and(sock);
            return Ok(Start::Primary(Primary { listener, guard: Guard { _lock: lock, sock } }));
        }
        if sock.as_deref().is_some_and(notify) {
            return Ok(Start::Notified);
        }
        if Instant::now() >= until {
            return Ok(Start::Busy);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn tmp(name: &str) -> PathBuf {
        // 소켓 경로 한도 안에 들도록 짧게
        let d = PathBuf::from(format!("/tmp/aiib-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().mode() & 0o777
    }

    /// 첫 프로세스가 주인(폴더 700·잠금 600·소켓 600), 두 번째는 주인에게 알리고 끝난다 — 주인은 창을 보여 준다
    #[test]
    fn second_start_notifies_the_first_and_ends() {
        let dir = tmp("two");
        let Start::Primary(p) = acquire(&dir, None, Duration::from_millis(300)).unwrap() else { panic!("첫 실행은 주인") };
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(LOCK_NAME)), 0o600);
        assert_eq!(mode(&dir.join(SOCK_NAME)), 0o600);
        let shown = Arc::new(AtomicUsize::new(0));
        let s2 = shown.clone();
        Primary::serve(p.listener.unwrap(), move || {
            s2.fetch_add(1, Ordering::SeqCst);
        });
        // 같은 프로세스에서 다시 열어도 flock 은 설명자마다라 잠금을 못 잡는다 = 다른 프로세스와 같다
        assert!(matches!(acquire(&dir, None, Duration::from_millis(300)).unwrap(), Start::Notified));
        let until = Instant::now() + Duration::from_secs(3);
        while shown.load(Ordering::SeqCst) == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        p.guard.cleanup();
        assert!(!dir.join(SOCK_NAME).exists());
        drop(p.guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 받는 쪽은 한 연결에서 1 KiB 까지만 읽는다 — 큰 글을 보내도 메모리가 늘지 않고, 형식이 다르면 창을 띄우지 않는다
    #[test]
    fn receiver_reads_at_most_a_little() {
        let dir = tmp("big");
        let Start::Primary(p) = acquire(&dir, None, Duration::from_millis(300)).unwrap() else { panic!() };
        let shown = Arc::new(AtomicUsize::new(0));
        let s2 = shown.clone();
        Primary::serve(p.listener.unwrap(), move || {
            s2.fetch_add(1, Ordering::SeqCst);
        });
        let sock = dir.join(SOCK_NAME);
        let w = std::thread::spawn(move || {
            let mut s = UnixStream::connect(&sock).unwrap();
            let chunk = vec![b'x'; 64 * 1024];
            let mut sent = 0usize;
            // 받는 쪽이 1 KiB 뒤에 닫으면 쓰기가 실패한다(끝까지 읽지 않는다)
            for _ in 0..(64 * 1024 / 64) {
                match s.write(&chunk) {
                    Ok(n) => sent += n,
                    Err(_) => return sent,
                }
            }
            sent
        });
        let sent = w.join().unwrap();
        assert!(sent < 64 * 1024 * 1024, "받는 쪽이 끊었다: {sent}B");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(shown.load(Ordering::SeqCst), 0, "형식이 다르면 창을 띄우지 않는다");
        assert!(notify(&dir.join(SOCK_NAME)), "그 뒤에도 받는다");
        let until = Instant::now() + Duration::from_secs(3);
        while shown.load(Ordering::SeqCst) == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        p.guard.cleanup();
        drop(p.guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 주인이 끝나는 중(소켓은 이미 지움·잠금은 아직) — 뒤에 뜬 것은 잠금이 풀리길 기다렸다가 주인이 된다(업데이트 뒤 다시 시작).
    /// 남은 소켓 파일(앞 프로세스가 비정상 종료)은 지우고 새로 연다
    #[test]
    fn waits_for_an_exiting_owner_then_takes_over() {
        let dir = tmp("exit");
        let Start::Primary(p) = acquire(&dir, None, Duration::from_millis(300)).unwrap() else { panic!() };
        p.guard.cleanup();
        drop(p.listener);
        let guard = p.guard;
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(guard);
        });
        let t0 = Instant::now();
        let Start::Primary(q) = acquire(&dir, None, Duration::from_secs(3)).unwrap() else { panic!("잠금이 풀리면 주인") };
        assert!(t0.elapsed() >= Duration::from_millis(300));
        release.join().unwrap();
        assert!(q.listener.is_some());
        // 기다려도 안 풀리면(살아 있는데 소켓이 없다) 끝난다 — 둘이 함께 돌지 않는다
        q.guard.cleanup();
        assert!(matches!(acquire(&dir, None, Duration::from_millis(200)).unwrap(), Start::Busy));
        drop(q);
        // 남은 소켓 파일(받는 이 없음) + 잠금 없음 → 주인
        std::fs::write(dir.join(SOCK_NAME), b"").unwrap();
        assert!(matches!(acquire(&dir, None, Duration::from_millis(200)).unwrap(), Start::Primary(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 옛 판 소켓: 이 사용자 소유의 살아 있는 소켓이면 거기에 알리고 끝난다(옛 형식). 소켓이 아니거나 아무도 안 받으면 무시
    #[test]
    fn legacy_socket_is_used_only_when_it_is_ours_and_alive() {
        let dir = tmp("leg");
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("legacy.sock");
        // 일반 파일 — 무시하고 주인이 된다
        std::fs::write(&legacy, b"x").unwrap();
        let data = dir.join("data");
        let Start::Primary(p) = acquire(&data, Some(&legacy), Duration::from_millis(200)).unwrap() else { panic!("소켓이 아니면 무시") };
        drop(p);
        // 받는 이 없는 소켓 파일 — 무시
        std::fs::remove_file(&legacy).unwrap();
        drop(UnixListener::bind(&legacy).unwrap());
        assert!(matches!(acquire(&data, Some(&legacy), Duration::from_millis(200)).unwrap(), Start::Primary(_)));
        // 옛 판이 떠 있음 — 알리고 끝난다
        std::fs::remove_file(&legacy).unwrap();
        let l = UnixListener::bind(&legacy).unwrap();
        let got = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            read_msg(s).unwrap()
        });
        assert!(matches!(acquire(&data, Some(&legacy), Duration::from_millis(200)).unwrap(), Start::Notified));
        let msg = got.join().unwrap();
        assert!(msg.starts_with(b"\0\0"), "옛 플러그인이 읽는 형식(작업 폴더 \\0\\0 인자)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn socket_path_falls_back_only_to_private_dirs() {
        let short = Path::new("/tmp/x");
        assert_eq!(sock_path(short), Some(short.join(SOCK_NAME)));
        let long = PathBuf::from(format!("/tmp/{}", "a".repeat(120)));
        // 긴 데이터 폴더 — 사용자 전용 임시 폴더가 있으면 그쪽, 없으면 None(잠금만)
        if let Some(p) = sock_path(&long) {
            assert!(p.as_os_str().len() <= SOCK_PATH_MAX);
            assert!(private_dir(p.parent().unwrap()), "{p:?}");
        }
        assert!(!private_dir(Path::new("/tmp")), "/tmp 는 모두의 폴더");
    }
}
