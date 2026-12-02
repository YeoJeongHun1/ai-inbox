//! 코노티 계정 연결(환경 등록) — PC 쪽(docs/REMOTE.md §3).
//!
//! - PC 는 사용자 로그인 토큰을 갖지 않는다. 브라우저(구글 계정)나 폰 앱이 계정 로그인·2단계를 하고 **일회 코드**를 PC 에 넘기면,
//!   PC 가 소유 증명(PoP)과 함께 자기 환경 신원(= 폰 연결의 Noise 정적키, `relay-identity.json`)을 등록하고 **환경 자격증명**을 받는다.
//!   브라우저 길은 RFC 8252 루프백(127.0.0.1 임시 포트, 5분) + PKCE(S256)·`state`.
//! - 자격증명은 키체인이 아니라 데이터 폴더 `account.json`(600) — 폰 연결 비밀과 같은 이유(`relay/mod.rs` 머리말).
//!   쓸 때마다 서버가 새 값으로 바꾼다(회전). **새 값을 원자적으로 저장(임시 파일 → fsync → rename)한 뒤에만** 그 응답의 토큰을 쓴다 —
//!   저장 전에 꺼지면 다음에 옛 값을 다시 보내고, 서버는 10분 동안 아직 안 쓴 같은 새 값을 돌려준다(멱등). 한 프로세스 안에서는 잠금 하나로,
//!   **프로세스 사이(다른 빌드·두 번째 인스턴스)는 데이터 폴더의 잠금 파일**(`account.lock`, 600)로 줄 세우고, 잠금 안에서 디스크의 지금 값을
//!   다시 읽어 그 값에서 회전한다(메모리의 옛 값을 보내면 서버가 재사용으로 보고 계열 전체를 폐기한다).
//! - **이미 계정에 연결된 PC 는 다시 등록하지 않는다**(폰 경유·브라우저 길·등록 함수 모두 `already_linked`). 계정을 바꾸려면
//!   PC 화면의 [연결 끊기](서버에 환경 해제를 알리고 이 PC 에서 지움) 뒤에 다시 연결한다.
//! - 시간 판정(토큰 8분 재사용·다시 묶기·상태 조회 기억)은 잠자기를 포함한 시계로(`clock.rs` — `Instant` 는 잠자기 동안 멈춘다).
//! - 서버가 말하는 것(정지·해제·요금제 알림·상태 조회)은 **낮추기·멈춤·안내**에만 쓴다. 권한을 올리지 않는다.
//! - 이 파일 밖에서 쓰는 것: 허가증 검증기 설치(`Shared::set_permit_check`) · meta `remote.env_id`·`remote.acct` ·
//!   중계 host 의 `env_auth`(`prepare_host_auth`/`take_host_auth`) · `ready`/`note` 처리 · 예약 발사·대기 답 전의 상태 조회 ·
//!   권한 미러(`mirror.rs` — `env_call`: 401 이면 토큰을 새로 받아 한 번만 다시, 배경 길이라 계정 단계를 건드리지 않는다).
//! - 다시 붙기·다시 묶기 기다림은 ±20% 흔든다(`clock::jitter`, 여러 PC 가 같은 순간에 토큰·재연결을 열지 않게).
//!   `env_err=auth` 의 첫 다시 묶기는 0~5초 고르게(서버가 몰린 재연결을 감당하기 쉽게). 서버 신호 `env_reactivated` 뒤 다시 붙기도
//!   사람의 다시 붙기와 달리 0~5초 고르게 흩는다. 난수원은 시험이 넣는다(`test_dice`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::clock::{jitter_by, uniform_by, Clock, Dice, OsDice, Stamp, SystemClock, JITTER_PCT};
use super::permit::{b64url, b64url_strict, strict_json, KeyRing, PermitCtx, Verifier};
use super::{approve, grants, remote_text as text, Shared};
use crate::{db, time};

pub const ACCOUNT_FILE: &str = "account.json";
/// 환경 토큰은 10분 — 8분까지는 다시 쓴다(받을 때마다 자격증명이 회전하므로 덜 받는다)
const TOKEN_REUSE: Duration = Duration::from_secs(8 * 60);
pub const LINK_WAIT: Duration = Duration::from_secs(5 * 60);
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(3);
/// 상태 조회 결과 `active` 를 다시 쓰는 시간(대기 답이 같은 기기에서 연달아 와도 매번 묻지 않게). `revoked` 는 곧바로 보류라 기억할 필요가 없다
const LOOKUP_CACHE: Duration = Duration::from_secs(60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// 중계에 붙기 전 토큰 받기 — 서버가 느려도 폰 연결(QR)이 오래 기다리지 않게
const HOST_TOKEN_TIMEOUT: Duration = Duration::from_secs(8);
/// 유예 팝업(`grace`)은 접속할 때마다 — 단 [나중에] 뒤 이만큼은 다시 띄우지 않는다(망이 흔들려 중계가 자주 다시 붙을 때)
const GRACE_REPEAT: Duration = Duration::from_secs(10 * 60);
/// 한 번만 보이는 알림(`grace_ended`·`reactivated`)의 본 적 있는 id — 이 PC 에 기억(기기마다)
const NOTICE_SEEN_META: &str = "remote.notice_seen";
const MAX_BODY: u64 = 64 * 1024;
const POP_TAG: &[u8] = b"conoti-env-pop/1";
/// 이 단계로 env 묶음 없이 붙어 있으면 쉬는 동안(폰 0대) [`REBIND_EVERY`](±20%) 마다 다시 붙어 본다
const UNBOUND: [&str; 5] = ["linked", "offline", "auth", "busy", "unreadable"];
const REBIND_EVERY: Duration = Duration::from_secs(10 * 60);
/// 켤 때 account.json 을 읽지 못했으면(권한·일시 I/O) 틱이 이만큼마다 다시 읽어 본다
const REREAD_EVERY: Duration = Duration::from_secs(30);
/// `ready.env_err=auth`(서버가 토큰을 받지 않음 — 잠자기 뒤 만료된 토큰 등)면 **폰 대수와 무관하게** 곧바로 다시 붙어 새 토큰으로 묶는다.
/// 연달아 실패하면 0초·30초·2분 뒤로 늘리고 3번까지만 — 그 뒤로는 [`REBIND_EVERY`] 규칙(폰 0대일 때 10분마다). 한 시간 조용하면 셈을 비운다.
/// 기다림은 ±20% 흔든다(서버가 한꺼번에 토큰을 거절해도 PC 들이 같은 순간에 다시 붙지 않게, `clock::jitter`).
/// 첫 번째(0초)는 ±20% 로는 흩어지지 않으므로 0~[`AUTH_REBIND_FIRST`] 고르게([`auth_rebind_wait`])
const AUTH_REBIND_WAIT: [Duration; 3] = [Duration::from_secs(0), Duration::from_secs(30), Duration::from_secs(120)];
/// `env_err=auth` 첫 다시 묶기를 흩는 폭(0~5초 고르게). 서버가 재시작·키 회전으로 모든 PC 의 토큰을 한꺼번에 거절하면 PC 들이 같은 순간
/// 다시 붙어 새 토큰을 받는다 — 서버가 몰린 재연결을 감당하기 쉽게 첫 번째도 흩는다
pub const AUTH_REBIND_FIRST: Duration = Duration::from_secs(5);
/// 서버 신호 `note env_reactivated` 뒤 다시 붙기를 흩는 폭(0~5초 고르게) — 서버가 여러 환경을 한꺼번에 다시 켜도 PC 들이 같은 순간 다시
/// 붙지 않게. 사람이 건 다시 붙기(계정 연결·끊기·폰 연결 켜기)는 곧바로다(`kick`)
pub const REACTIVATED_SPREAD: Duration = Duration::from_secs(5);

/// 연달아 `n` 번째(0부터) 받은 `env_err=auth` 뒤 다시 묶기까지 — 첫 번째는 0~5초 고르게, 그다음 30초·2분 ±20%, 그 뒤로는 없음(10분 규칙)
pub(crate) fn auth_rebind_wait(n: u32, dice: &dyn Dice) -> Option<Duration> {
    match n {
        0 => Some(uniform_by(Duration::ZERO, AUTH_REBIND_FIRST, dice)),
        _ => AUTH_REBIND_WAIT.get(n as usize).map(|w| jitter_by(*w, JITTER_PCT, dice)),
    }
}
const AUTH_REBIND_RESET: Duration = Duration::from_secs(3600);
/// 자격증명을 쓰는 일(회전·등록·지우기)을 **프로세스 사이에서도** 줄 세우는 잠금 파일(데이터 폴더, 600)
pub const LOCK_FILE: &str = "account.lock";
/// 다른 인스턴스가 잠금을 쥐고 있을 때 기다리는 시간(서버 호출 두 번의 시간 제한보다 길게)
const LOCK_WAIT: Duration = Duration::from_secs(30);
/// 다른 컴퓨터 고르기 — 코노티 웹의 AI 화면(환경 목록). 경로는 웹이 정한다(REMOTE.md §6 — 서버·웹과 맞출 것)
pub const ENVS_PAGE: &str = "/app/ai/envs";
pub const DESKTOP_LINK_PAGE: &str = "/app/desktop-link";

fn random<const N: usize>() -> [u8; N] {
    super::random()
}

pub fn is_ulid(s: &str) -> bool {
    const A: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    s.len() == 26 && s.bytes().all(|b| A.contains(&b))
}

pub fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 환경 자격증명 `ec1.` + b64url — 그 밖의 꼴은 저장하지 않는다
pub fn valid_cred(s: &str) -> bool {
    s.len() > 4 && s.len() <= 128 && s.starts_with("ec1.") && s[4..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 환경 토큰(JWT) — 인쇄 가능한 ASCII 만, 4 KiB 까지(host 프레임에 그대로 싣는다)
fn valid_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4096 && s.bytes().all(|b| b.is_ascii_graphic())
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

// ── account.json ─────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AccountFile {
    pub v: u32,
    /// prod · dev — 이 자격증명을 준 서버
    pub server: String,
    pub env_id: String,
    pub acct: String,
    pub cred: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cred_expires_at: Option<String>,
    pub linked_at: String,
}

impl AccountFile {
    pub fn valid(&self) -> bool {
        self.v == 1 && matches!(self.server.as_str(), "prod" | "dev") && is_ulid(&self.env_id) && is_hex16(&self.acct) && valid_cred(&self.cred)
    }
}

#[derive(Debug, PartialEq)]
pub enum Loaded {
    None,
    Ok(AccountFile),
    /// 읽었지만 쓸 수 없다(손상 — 형식·중복 키·틀린 자격증명으로 **확정**) — 쓰지 않는다. 다시 연결하면 덮어쓴다
    Broken,
    /// 읽지 못했다(파일 없음이 아닌 읽기 오류 — 권한·일시 I/O). 손상으로 확정하지 않는다: 메모리 값·meta·검증기를 그대로 두고
    /// 다시 읽는다(손상으로 몰아 계정 기기가 전부 끊기고 broken 에 갇혔다)
    Unreadable,
}

fn parse_file(raw: &[u8]) -> Option<AccountFile> {
    let v = strict_json(raw)?;
    let f: AccountFile = serde_json::from_value(v).ok()?;
    f.valid().then_some(f)
}

fn tmp_files(dir: &Path) -> Vec<PathBuf> {
    let prefix = format!("{ACCOUNT_FILE}.tmp");
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix)))
                .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|x| std::cmp::Reverse(x.0)); // 새것부터
    v.into_iter().map(|(_, p)| p).collect()
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// 읽기 + 중간 종료 복구: 본 파일이 있으면 남은 임시 파일(옛 회전 값일 수 있다)은 지운다. 본 파일이 없는데 끝까지 쓰고 fsync 한
/// 임시 파일이 있으면(처음 등록을 저장하다 rename 직전에 꺼짐) 그것을 본 파일로 삼는다. 반쯤 쓴 임시 파일은 버린다
pub fn load_file(dir: &Path) -> Loaded {
    let path = dir.join(ACCOUNT_FILE);
    let tmps = tmp_files(dir);
    match std::fs::read(&path) {
        Ok(raw) => {
            for t in tmps {
                let _ = std::fs::remove_file(t);
            }
            crate::paths::make_private_file(&path);
            match parse_file(&raw) {
                Some(f) => Loaded::Ok(f),
                None => Loaded::Broken,
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // 임시 파일을 읽지 못하면(일시 I/O) 끝까지 쓴 첫 등록일 수 있다 — 지우지 않고 다음에 다시 읽는다
            if tmps.iter().any(|t| std::fs::read(t).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)) {
                super::client::diag("계정 연결 정보 임시 파일을 읽지 못함 — 다음에 다시 읽는다");
                return Loaded::Unreadable;
            }
            let mut found = None;
            for t in tmps {
                if found.is_none() {
                    if let Some(f) = std::fs::read(&t).ok().and_then(|raw| parse_file(&raw)) {
                        crate::paths::make_private_file(&t);
                        if std::fs::rename(&t, &path).is_ok() {
                            sync_dir(dir);
                            found = Some(f);
                            continue;
                        }
                    }
                }
                let _ = std::fs::remove_file(t);
            }
            found.map(Loaded::Ok).unwrap_or(Loaded::None)
        }
        Err(e) => {
            super::client::diag(&format!("계정 연결 정보를 읽지 못함({:?}) — 손상으로 보지 않고 다시 읽는다", e.kind()));
            Loaded::Unreadable
        }
    }
}

/// 원자적 저장: 처음부터 600 인 임시 파일에 쓰고 fsync → rename → 폴더 fsync. 도중에 꺼지면 본 파일은 앞 내용 그대로다
pub fn save_file(dir: &Path, f: &AccountFile) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
    crate::paths::ensure_private_dir(dir);
    let tmp = dir.join(format!("{ACCOUNT_FILE}.tmp{}-{}", std::process::id(), super::hex(&random::<4>())));
    let wrote = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut file = o.open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()
    })();
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("계정 연결 정보를 저장하지 못함: {e}"));
    }
    crate::paths::make_private_file(&tmp);
    if let Err(e) = std::fs::rename(&tmp, dir.join(ACCOUNT_FILE)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("계정 연결 정보를 저장하지 못함: {e}"));
    }
    sync_dir(dir);
    Ok(())
}

pub fn remove_files(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(ACCOUNT_FILE));
    for t in tmp_files(dir) {
        let _ = std::fs::remove_file(t);
    }
    sync_dir(dir);
}

/// 읽기만(중간 종료 복구 없이) — 잠금 밖에서 "연결돼 있나"만 볼 때(복구는 잠금 안의 [`load_file`] 몫)
fn peek_file(dir: &Path) -> Loaded {
    match std::fs::read(dir.join(ACCOUNT_FILE)) {
        Ok(raw) => parse_file(&raw).map(Loaded::Ok).unwrap_or(Loaded::Broken),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded::None,
        Err(_) => Loaded::Unreadable,
    }
}

/// 데이터 폴더 잠금 파일(`account.lock`)의 배타 잠금 — 놓으면(닫으면) 풀린다. std `File::try_lock`(macOS·Linux flock · Windows LockFileEx)이라
/// 같은 프로세스 안의 다른 파일 핸들·다른 프로세스 모두와 겹치지 않는다
pub struct CredFileLock {
    _f: std::fs::File,
}

/// 이 프로세스에서 "잠금 미지원" 경고를 이미 남겼나(틱마다 되풀이하지 않게)
static LOCK_UNSUPPORTED_WARNED: AtomicBool = AtomicBool::new(false);

/// 파일 시스템이 잠금을 지원하지 않는다(네트워크 드라이브 등) — `Unsupported` 이거나 그 뜻의 OS 오류
fn lock_unsupported(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(unix)]
    {
        matches!(e.raw_os_error(), Some(c) if c == libc::ENOTSUP || c == libc::EOPNOTSUPP || c == libc::ENOLCK || c == libc::ENOSYS)
    }
    #[cfg(windows)]
    {
        // ERROR_INVALID_FUNCTION · ERROR_NOT_SUPPORTED
        matches!(e.raw_os_error(), Some(1) | Some(50))
    }
    #[cfg(not(any(unix, windows)))]
    false
}

impl CredFileLock {
    /// `wait` 동안 기다려 잡는다. 다른 쪽이 쥐고 있어(WouldBlock) 못 잡으면 `LOCKED`, 잠금 파일을 열지 못하거나 잠금 자체가 실패하면
    /// `LOCK_FAIL`(권한·디스크 — "다른 Conoti AI 가 쓰는 중"이 아니다). 파일 시스템이 잠금을 지원하지 않으면 **잠금 없이** 진행하고
    /// 경고를 남긴다(프로세스 안 잠금 `cred_lock` 은 그대로 — 두 인스턴스를 같이 켜지 않는 한 안전)
    pub fn acquire(dir: &Path, wait: Duration) -> Result<CredFileLock, ApiErr> {
        crate::paths::ensure_private_dir(dir);
        Self::acquire_with(&dir.join(LOCK_FILE), wait, |f| f.try_lock())
    }

    /// 잠금의 핵심(시험은 `try_lock` 을 바꿔 끼워 미지원·기타 오류를 낸다)
    pub(crate) fn acquire_with(path: &Path, wait: Duration, mut try_lock: impl FnMut(&std::fs::File) -> Result<(), std::fs::TryLockError>) -> Result<CredFileLock, ApiErr> {
        let mut o = std::fs::OpenOptions::new();
        o.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let f = o.open(path).map_err(|e| {
            super::client::diag(&format!("계정 잠금 파일을 열지 못함({:?})", e.kind()));
            ApiErr::local("LOCK_FAIL")
        })?;
        crate::paths::make_private_file(path);
        let until = Instant::now() + wait;
        loop {
            match try_lock(&f) {
                Ok(()) => return Ok(CredFileLock { _f: f }),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(25)),
                Err(std::fs::TryLockError::WouldBlock) => return Err(ApiErr::local("LOCKED")),
                Err(std::fs::TryLockError::Error(e)) if lock_unsupported(&e) => {
                    if !LOCK_UNSUPPORTED_WARNED.swap(true, Ordering::SeqCst) {
                        super::client::diag(&format!(
                            "경고: 데이터 폴더의 파일 시스템이 파일 잠금을 지원하지 않음({:?}) — 계정 자격증명을 프로세스 사이 잠금 없이 쓴다(Conoti AI 를 둘 켜지 마세요)",
                            e.kind()
                        ));
                    }
                    return Ok(CredFileLock { _f: f });
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    super::client::diag(&format!("계정 잠금 실패({:?})", e.kind()));
                    return Err(ApiErr::local("LOCK_FAIL"));
                }
            }
        }
    }
}

// ── 코노티 HTTP API ──────────────────────────────────────────────────────────

/// 서버 오류 — `status` 0 = 망 오류(`NET`)·응답 형식 오류(`BAD_RESPONSE`). `code` 는 서버 envelope 의 `error.code`
#[derive(Clone, Debug, PartialEq)]
pub struct ApiErr {
    pub status: u16,
    pub code: String,
    pub details: Value,
    pub retry_after: Option<u64>,
}

impl ApiErr {
    pub fn local(code: &str) -> ApiErr {
        ApiErr { status: 0, code: code.into(), details: Value::Null, retry_after: None }
    }
    pub fn is(&self, code: &str) -> bool {
        self.code.eq_ignore_ascii_case(code)
    }
}

/// 코노티 원격 API(`/v1/remote/…`). 시험은 가짜 서버(같은 HTTP)를 쓴다
pub trait RemoteApi: Send + Sync {
    fn call(&self, method: &str, path: &str, body: Option<&Value>, bearer: Option<&str>, timeout: Duration) -> Result<Value, ApiErr>;
    /// 웹 주소(브라우저로 여는 계정 연결·환경 목록 화면)
    fn web_base(&self) -> String;
}

pub struct HttpApi {
    base: String,
    web: String,
}

impl HttpApi {
    /// 그 서버(운영 · 개발 빌드면 개발) — 늘 https. 이 빌드가 붙지 않는 서버는 [`production_api`] 가 여기까지 오지 않게 한다
    pub fn for_server(server: &str) -> HttpApi {
        let h = super::host(server);
        HttpApi { base: format!("https://{h}/v1"), web: format!("https://{h}") }
    }

    /// 시험만 — 로컬 가짜 서버(http)
    #[cfg(test)]
    pub fn with_base(base: &str, web: &str) -> HttpApi {
        HttpApi { base: base.into(), web: web.into() }
    }
}

fn read_json(r: ureq::Response) -> Option<Value> {
    let mut s = String::new();
    r.into_reader().take(MAX_BODY).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

impl RemoteApi for HttpApi {
    fn call(&self, method: &str, path: &str, body: Option<&Value>, bearer: Option<&str>, timeout: Duration) -> Result<Value, ApiErr> {
        // 오프라인 스위치 — 망이 끊긴 것과 같은 오류(부르는 쪽의 지금 처리 그대로: 저장된 연결·토큰을 지우지 않는다)
        if !crate::net_gate::allowed() {
            return Err(ApiErr::local("NET"));
        }
        let agent = ureq::AgentBuilder::new().timeout(timeout).redirects(0).build();
        let mut req = agent.request(method, &format!("{}{}", self.base, path)).set("Accept", "application/json");
        if let Some(t) = bearer {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        let res = match body {
            Some(b) => req.send_json(b.clone()),
            None => req.call(),
        };
        match res {
            // 코노티 envelope: 성공 `{"data": …, "meta": …}` · 오류 `{"error": {"code", "message", "details"?}}`
            Ok(r) => {
                let v = read_json(r).ok_or_else(|| ApiErr::local("BAD_RESPONSE"))?;
                Ok(match v.get("data") {
                    Some(d) => d.clone(),
                    None => v,
                })
            }
            Err(ureq::Error::Status(status, r)) => {
                let retry_after = r.header("Retry-After").and_then(|s| s.trim().parse().ok());
                let v = read_json(r).unwrap_or(Value::Null);
                let code = v["error"]["code"].as_str().filter(|c| !c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).unwrap_or("HTTP");
                Err(ApiErr { status, code: code.to_string(), details: v["error"]["details"].clone(), retry_after })
            }
            Err(_) => Err(ApiErr::local("NET")),
        }
    }

    fn web_base(&self) -> String {
        self.web.clone()
    }
}

/// 이 빌드가 붙지 않는 서버(운영 빌드가 연 개발 빌드의 `account.json` — `server: "dev"`)의 API — 아무 데도 보내지 않는다.
/// 그 계정의 자격증명이 운영 서버로든 어디로든 나가지 않게 하는 자리다(끊기는 이 PC 에서만 지우고 `UNLINKED_SERVER_FAIL`)
struct NoServer;

impl RemoteApi for NoServer {
    fn call(&self, _method: &str, _path: &str, _body: Option<&Value>, _bearer: Option<&str>, _timeout: Duration) -> Result<Value, ApiErr> {
        Err(ApiErr::local("SERVER"))
    }

    fn web_base(&self) -> String {
        format!("https://{}", super::PROD_HOST)
    }
}

/// 운영 앱의 원격 API — 이 빌드가 붙는 서버(`relay::env_allowed`)만 https 로, 그 밖은 [`NoServer`]
pub fn production_api(server: &str) -> Arc<dyn RemoteApi> {
    if super::env_allowed(server) {
        Arc::new(HttpApi::for_server(server))
    } else {
        Arc::new(NoServer)
    }
}

/// 운영 서버에 계정 연결 API(웹 경로 [`DESKTOP_LINK_PAGE`] · `POST /v1/remote/envs/challenge`·`enroll`)가 열렸나. **아직 아니다** — 지금 켜면
/// 브라우저 길이 막다른 길이 된다(웹 기본 화면이 열리고 5분 기다린 뒤 `TIMEOUT`). 운영 서버가 갖추는 날 운영 허가증 공개키
/// (`permit::PROD_PINNED`)와 함께 참으로 바꾼다 — 키 없이 켜면 시험이 실패한다(`account_tests::account_connect_gate_is_one_place`)
pub const PROD_ACCOUNT_API: bool = false;

/// 이 빌드가 그 서버(`prod`·`dev`)에 **새 계정 연결**(브라우저 길 · 폰 경유 등록)을 할 수 있나 — 판정은 이 한 곳이다.
/// 운영 서버는 [`PROD_ACCOUNT_API`], 개발 서버는 기능 `dev-server` 빌드에서만 참. 거짓이면 연결 시작·등록은 서버를 부르기 전에
/// (브라우저·루프백도 열지 않고) 안내 `remote_text::LINK_SOON` 으로 끝나고, 화면은 `StatusView.can_link` 를 보고
/// [브라우저로 계정 연결]을 막는다. 이미 연결된 계정의 토큰·끊기·알림은 이 판정과 무관하다(다른 서버의 계정은 [`production_api`] 가 막는다)
pub fn account_connect_available(server: &str) -> bool {
    (server == "prod" && PROD_ACCOUNT_API) || (super::DEV_SERVER_BUILD && server == "dev")
}

// ── PKCE · 소유 증명(PoP) · 루프백 ────────────────────────────────────────────

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

pub fn pkce_challenge(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

pub fn new_pkce() -> Pkce {
    let verifier = b64url(&random::<32>());
    Pkce { challenge: pkce_challenge(&verifier), verifier, state: b64url(&random::<16>()) }
}

/// X25519(개인키, 상대 공개키) — 결과가 0 이면(저차 점) None
pub fn x25519(sk: &[u8; 32], pk: &[u8; 32]) -> Option<[u8; 32]> {
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut dh = DefaultResolver.resolve_dh(&snow::params::DHChoice::Curve25519)?;
    dh.set(sk);
    let mut out = [0u8; 32];
    dh.dh(pk, &mut out).ok()?;
    (out != [0u8; 32]).then_some(out)
}

/// PoP = HMAC-SHA256(키 = X25519(env_sk, srv_eph_pub), "conoti-env-pop/1" ‖ challenge(32B) ‖ env_pub(32B) ‖ acct(hex16 ASCII 16B))
pub fn pop(env_sk: &[u8; 32], env_pub: &[u8; 32], srv_eph_pub: &[u8; 32], challenge: &[u8; 32], acct: &str) -> Option<[u8; 32]> {
    let k = x25519(env_sk, srv_eph_pub)?;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &k);
    let mut ctx = ring::hmac::Context::with_key(&key);
    for part in [POP_TAG, &challenge[..], &env_pub[..], acct.as_bytes()] {
        ctx.update(part);
    }
    ctx.sign().as_ref().try_into().ok()
}

fn unpct(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// 브라우저로 여는 계정 연결 화면(AI 화면 범위 — 광고 없는 새 문서). **PC 이름은 싣지 않는다** — 주소(쿼리)는 브라우저 기록·웹 서버 접근
/// 기록에 남고, 누구나 만들 수 있는 값이라 확인 화면의 근거도 못 된다. 이름은 등록 요청 본문(`enroll.name`, 표준화)으로만 보낸다
pub fn link_url(web: &str, p: &Pkce, port: u16, platform: &str) -> String {
    format!("{web}{DESKTOP_LINK_PAGE}?cc={}&st={}&rp={port}&pf={platform}", p.challenge, p.state)
}

/// 루프백 수신(127.0.0.1 임시 포트) — `GET /cb?code=…&st=…` 하나를 기다린다
pub struct Loopback {
    listener: TcpListener,
    pub port: u16,
}

impl Loopback {
    pub fn bind() -> Result<Loopback, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok(Loopback { listener, port })
    }

    /// `state` 가 맞는 첫 요청의 `code`. 맞지 않는 요청(다른 프로그램·새로 고침)은 거절 응답만 하고 계속 기다린다.
    ///
    /// 연결 여럿을 **한 스레드에서 비차단으로 함께** 읽는다(보안 점검: 예전엔 한 번에 하나씩, 읽기마다 2초를 다시 기다려
    /// 이 PC 의 다른 프로그램이 연결을 열어 두기만 해도 브라우저 콜백이 줄 서서 늦었다). 연결마다 머리 전체를 [`LOOPBACK_CONN_LIMIT`]
    /// 안에 보내야 하고, 열린 연결은 [`LOOPBACK_MAX_PENDING`] 개까지 — 넘으면 가장 오래된 것부터 닫는다(새로 온 브라우저 요청이 밀려나지 않게).
    /// 코드를 빼낼 수는 없다(`state` 대조) — 여기서 막는 것은 지연(DoS)뿐이다
    pub fn wait(&self, state: &str, until: Instant, cancel: &AtomicBool) -> Result<String, &'static str> {
        let mut pending: std::collections::VecDeque<Pending> = std::collections::VecDeque::new();
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("CANCELLED");
            }
            if Instant::now() > until {
                return Err("TIMEOUT");
            }
            let mut busy = false;
            // 들어온 연결을 모두 받는다(한 바퀴에 64개까지)
            for _ in 0..64 {
                match self.listener.accept() {
                    Ok((s, addr)) => {
                        busy = true;
                        if !addr.ip().is_loopback() || s.set_nonblocking(true).is_err() {
                            continue;
                        }
                        if pending.len() >= LOOPBACK_MAX_PENDING {
                            pending.pop_front();
                        }
                        pending.push_back(Pending { s, buf: Vec::new(), until: Instant::now() + LOOPBACK_CONN_LIMIT });
                    }
                    Err(_) => break,
                }
            }
            // 열린 연결마다 읽을 수 있는 만큼 — 머리가 다 오면 답하고 닫는다, 시간이 지나거나 너무 크면 닫는다
            let mut i = 0;
            while i < pending.len() {
                match pending[i].step() {
                    Step::More(progress) => {
                        busy |= progress;
                        i += 1;
                    }
                    Step::Drop => {
                        pending.remove(i);
                    }
                    Step::Head => {
                        if let Some(p) = pending.remove(i) {
                            if let Some(code) = answer(p.s, &p.buf, state) {
                                return Ok(code);
                            }
                        }
                        busy = true;
                    }
                }
            }
            if !busy {
                std::thread::sleep(Duration::from_millis(if pending.is_empty() { 50 } else { 10 }));
            }
        }
    }
}

/// 루프백 연결 하나가 요청 머리를 다 보내야 하는 시간
pub const LOOPBACK_CONN_LIMIT: Duration = Duration::from_millis(1000);
/// 함께 읽는 루프백 연결 수 상한 — 넘으면 가장 오래된 것부터 닫는다
pub const LOOPBACK_MAX_PENDING: usize = 32;
/// 요청 머리 크기 상한
const LOOPBACK_HEAD_MAX: usize = 8192;

struct Pending {
    s: TcpStream,
    buf: Vec<u8>,
    until: Instant,
}

enum Step {
    /// 아직 덜 왔다(이번에 읽은 것이 있으면 true)
    More(bool),
    /// 머리가 다 왔다
    Head,
    /// 닫는다(시간 초과·너무 큼·상대가 닫음·오류)
    Drop,
}

impl Pending {
    fn step(&mut self) -> Step {
        let mut chunk = [0u8; 1024];
        let mut progress = false;
        loop {
            if self.buf.windows(4).any(|w| w == b"\r\n\r\n") {
                return Step::Head;
            }
            if self.buf.len() >= LOOPBACK_HEAD_MAX || Instant::now() > self.until {
                return Step::Drop;
            }
            match self.s.read(&mut chunk) {
                Ok(0) => return Step::Drop,
                Ok(n) => {
                    progress = true;
                    let take = n.min(LOOPBACK_HEAD_MAX - self.buf.len());
                    self.buf.extend_from_slice(&chunk[..take]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Step::More(progress),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Step::Drop,
            }
        }
    }
}

/// 다 받은 요청 머리를 판정하고 답한다(쓰기는 차단, 1초까지 — 답은 1KB 안팎이라 소켓 버퍼에 들어간다)
fn answer(mut s: TcpStream, buf: &[u8], state: &str) -> Option<String> {
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    let head = String::from_utf8_lossy(buf);
    let line = head.lines().next().unwrap_or("");
    let mut it = line.split(' ');
    let (method, target) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut code = None;
    let mut st = None;
    for kv in query.split('&') {
        match kv.split_once('=') {
            Some(("code", v)) => code = unpct(v),
            Some(("st", v)) => st = unpct(v),
            _ => {}
        }
    }
    let code = code.filter(|c| (1..=256).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b)));
    let ok = method == "GET" && path == "/cb" && st.as_deref().is_some_and(|x| ct_eq(x.as_bytes(), state.as_bytes())) && code.is_some();
    let (status, body) = if ok { ("200 OK", text::LOOPBACK_DONE_HTML) } else { ("400 Bad Request", text::LOOPBACK_BAD_HTML) };
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.flush();
    if ok {
        code
    } else {
        None
    }
}

// ── 상태 ─────────────────────────────────────────────────────────────────────

/// 중계 host 에 실을 계정 인증(토큰 1회용)
#[derive(Clone, Debug, PartialEq)]
pub struct HostAuth {
    pub token: String,
    /// 원격으로 새 기기 들이기(`remote.link`)
    pub links: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NoticeView {
    pub id: String,
    pub kind: String,
    pub grace_until: Option<String>,
    #[serde(flatten)]
    pub text: text::NoticeText,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ErrView {
    pub code: String,
    pub text: String,
    pub details: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct StatusView {
    pub linked: bool,
    pub server: Option<String>,
    pub env_id: Option<String>,
    /// none · linked · bound · grace · suspended · busy · auth · taken · removed · reused · invalid · inactive · broken · other_server · offline ·
    /// unreadable(account.json 을 읽지 못함 — 손상 아님, 다시 읽는다)
    pub phase: String,
    pub text: String,
    pub linking: bool,
    pub last_error: Option<ErrView>,
    pub notice: Option<NoticeView>,
    /// 서버 시각 − 이 PC 시각(초) — 1시간 넘으면 화면이 경고
    pub clock_offset_s: Option<i64>,
    /// 이 서버의 허가증 공개키가 바이너리에 있나(없으면 계정 기기는 모두 거절)
    pub keys_pinned: bool,
    /// 이 컴퓨터 이름(등록할 때 서버에 보내는 값 — 표준화됨). 계정 목록의 이름은 앱·웹에서 바꾼다(PC 는 사용자 로그인이 없다)
    pub name: String,
    /// 지금 서버에 새 계정 연결을 시작할 수 있나([`account_connect_available`]) — 거짓이면 화면은 연결 단추를 막고 안내만 보인다
    pub can_link: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ActionView {
    pub ok: bool,
    pub text: String,
    /// 브라우저로 열 주소(다른 컴퓨터 고르기)
    pub open_url: Option<String>,
}

#[derive(Default)]
struct State {
    file: Option<AccountFile>,
    broken: bool,
    /// 마지막으로 디스크를 읽다 읽기 오류(손상 아님)를 만났다 — 메모리에 계정이 없으면 다시 읽는다
    unreadable: bool,
    /// 틱이 다시 읽어 본 때(`REREAD_EVERY`)
    reread_at: Option<Instant>,
    phase: Option<&'static str>,
    /// 환경 토큰과 받은 때(잠자기 포함 — `clock.rs`)
    token: Option<(String, Stamp)>,
    pending_host: Option<HostAuth>,
    /// 이번 중계 연결의 host 에 env_auth 를 실었나(새 ready 필드는 그때만 쓴다)
    host_sent: bool,
    installed: Option<PermitCtx>,
    notice: Option<NoticeView>,
    grace_shown: HashMap<String, Instant>,
    lookup: HashMap<String, Stamp>,
    last_error: Option<ErrView>,
    clock_warned: bool,
    offset: Option<i64>,
    security_sent: HashMap<&'static str, Instant>,
    /// 이번 중계 연결이 env 로 묶이지 않은 채 시작한 때(묶이면 None) — 쉬는 동안 다시 붙기
    unbound_since: Option<Stamp>,
    /// 그때 정한 다시 붙기까지의 기다림([`REBIND_EVERY`] ±20% — 0 이면 아직 안 정함 = 그 값 그대로)
    rebind_wait: Duration,
    /// `env_err=auth` 연달아 받은 수 · 마지막으로 받은 때 · 예정된 즉시 다시 묶기(언제부터, 얼마 뒤)
    auth_fails: u32,
    auth_fail_at: Option<Stamp>,
    auth_rebind: Option<(Stamp, Duration)>,
    /// 서버 신호 `env_reactivated` 뒤 예정된 다시 붙기(언제부터, 얼마 뒤 — 0~[`REACTIVATED_SPREAD`] 고르게)
    react_rebind: Option<(Stamp, Duration)>,
    /// 지난 틱(`rebind_due`) — 그 사이 잠잤나 본다
    last_tick: Option<Stamp>,
}

impl State {
    /// 이번 연결이 env 묶음 없이 시작한 때를 적고, 다시 붙기까지의 기다림을 새로 흔든다(±20%)
    fn arm_unbound(&mut self, now: Stamp, dice: &dyn Dice) {
        self.unbound_since = Some(now);
        self.rebind_wait = jitter_by(REBIND_EVERY, JITTER_PCT, dice);
    }

    fn rebind_wait(&self) -> Duration {
        if self.rebind_wait.is_zero() { REBIND_EVERY } else { self.rebind_wait }
    }
}

/// 잠금 안에서 디스크를 다시 읽은 결과(`adopt_disk`)
#[derive(Debug, PartialEq)]
enum Disk {
    /// 같은 연결(자격증명만 바뀌었으면 그 값으로) — 이어 간다
    Same,
    /// 다른 인스턴스가 끊기·다른 계정·손상 확정 — 상태를 맞췄다. 부르는 쪽이 `install`
    Changed,
    /// 읽지 못함 — 아무것도 바꾸지 않았다. 이번 일은 그만두고 다음에 다시
    Unreadable,
}

type ApiFor = Box<dyn Fn(&str) -> Arc<dyn RemoteApi> + Send + Sync>;

/// 계정 연결 하나(앱에 하나 — `Shared::set_account`)
pub struct Account {
    dir: PathBuf,
    api_for: ApiFor,
    st: Mutex<State>,
    /// 자격증명을 쓰는 일(토큰 받기)은 한 번에 하나 — 같은 옛 값을 두 번 보내 재사용으로 몰리지 않게
    cred_lock: Mutex<()>,
    linking: Mutex<Option<Arc<AtomicBool>>>,
    #[cfg(test)]
    pub(crate) fail_next_save: AtomicBool,
    /// 시험만 — 고정 공개키 대신 시험 키(가짜 서버의 서명키)
    #[cfg(test)]
    pub(crate) test_keys: Mutex<Option<KeyRing>>,
    /// 시험만 — 가짜 시계(잠자기·시계 점프)
    #[cfg(test)]
    pub(crate) test_clock: Mutex<Option<Arc<dyn Clock>>>,
    /// 시험만 — 흔들기 난수원(범위의 앞·뒤 끝)
    #[cfg(test)]
    pub(crate) test_dice: Mutex<Option<Arc<dyn Dice>>>,
    /// 시험만 — 파일 잠금 기다림(짧게)
    #[cfg(test)]
    pub(crate) test_lock_wait: Mutex<Option<Duration>>,
    /// 시험만 — 계정 연결 판정을 덮는다(가짜 서버는 계정 연결 API 를 갖췄다 — `Fake::account` 가 참으로). None 이면 실제 판정
    #[cfg(test)]
    pub(crate) test_connect: Mutex<Option<bool>>,
}

impl Account {
    /// `dir` = account.json 이 있는 폴더(데이터 폴더). 파일을 읽는다(중간 종료 복구 포함)
    pub fn new(dir: PathBuf, api_for: ApiFor) -> Arc<Account> {
        let mut st = State::default();
        match load_file(&dir) {
            Loaded::Ok(f) => st.file = Some(f),
            Loaded::Broken => st.broken = true,
            Loaded::Unreadable => st.unreadable = true,
            Loaded::None => {}
        }
        Arc::new(Account {
            dir,
            api_for,
            st: Mutex::new(st),
            cred_lock: Mutex::new(()),
            linking: Mutex::new(None),
            #[cfg(test)]
            fail_next_save: AtomicBool::new(false),
            #[cfg(test)]
            test_keys: Mutex::new(None),
            #[cfg(test)]
            test_clock: Mutex::new(None),
            #[cfg(test)]
            test_dice: Mutex::new(None),
            #[cfg(test)]
            test_lock_wait: Mutex::new(None),
            #[cfg(test)]
            test_connect: Mutex::new(None),
        })
    }

    /// 그 서버에 새 계정 연결을 할 수 있나([`account_connect_available`] — 시험은 가짜 서버로 덮을 수 있다)
    fn connect_ok(&self, server: &str) -> bool {
        #[cfg(test)]
        if let Some(v) = self.test_connect.lock().ok().and_then(|g| *g) {
            return v;
        }
        account_connect_available(server)
    }

    /// 시간 판정에 쓰는 시계(잠자기 포함 — 시험은 가짜 시계)
    fn clock(&self) -> Arc<dyn Clock> {
        #[cfg(test)]
        if let Some(c) = self.test_clock.lock().ok().and_then(|g| g.clone()) {
            return c;
        }
        Arc::new(SystemClock)
    }

    /// 흔들기 난수원(시험은 고정값)
    fn dice(&self) -> Arc<dyn Dice> {
        #[cfg(test)]
        if let Some(d) = self.test_dice.lock().ok().and_then(|g| g.clone()) {
            return d;
        }
        Arc::new(OsDice)
    }

    /// 프로세스 사이 잠금(데이터 폴더 `account.lock`)
    fn file_lock(&self) -> Result<CredFileLock, ApiErr> {
        #[cfg(test)]
        if let Some(w) = self.test_lock_wait.lock().ok().and_then(|g| *g) {
            return CredFileLock::acquire(&self.dir, w);
        }
        CredFileLock::acquire(&self.dir, LOCK_WAIT)
    }

    /// 이 PC 가 계정에 연결돼 있나 — 어느 서버(운영·개발)든, 이 인스턴스의 상태든 디스크의 account.json 이든.
    /// 연결돼 있으면 새 등록(폰 경유·브라우저 길)을 받지 않는다. 디스크를 읽지 못하면 연결돼 있다고 본다(확신할 수 없다 — 덮어쓰지 않게)
    pub fn is_linked(&self) -> bool {
        self.link_block().is_some()
    }

    /// 새 등록을 막는 사유(오류 코드) — `ALREADY_LINKED`(메모리·디스크에 계정) · `FILE_READ`(디스크를 읽지 못함 — 연결돼 있지 않다고 확신할 수 없다)
    fn link_block(&self) -> Option<&'static str> {
        if self.lock().file.is_some() {
            return Some("ALREADY_LINKED");
        }
        match peek_file(&self.dir) {
            Loaded::Ok(_) => Some("ALREADY_LINKED"),
            Loaded::Unreadable => Some("FILE_READ"),
            Loaded::None | Loaded::Broken => None,
        }
    }

    /// 파일 잠금 안에서 — 디스크의 account.json 이 메모리와 다르면(다른 인스턴스가 회전·끊기·다시 연결) 디스크를 따른다(파일이 정본).
    /// 같은 서버·계정·환경에서 자격증명만 바뀌었으면 그 값으로 이어 간다(`Same`). 계정·환경이 바뀌었거나 지워졌거나 손상이 확정됐으면
    /// 상태만 맞추고 `Changed` — 부르는 쪽이 `install` 로 meta·검증기를 맞춘다. 바뀐 연결의 지난 오류(ALREADY_LINKED 등)는 지운다.
    /// **읽지 못하면**(`Unreadable` — 권한·일시 I/O) 아무것도 바꾸지 않는다: 메모리 값·meta·검증기를 지키고, 디스크의 지금 값을 모르니
    /// 회전도 하지 않는다(옛 값을 보내면 서버가 재사용으로 보고 계열을 폐기한다)
    fn adopt_disk(&self) -> Disk {
        let disk = load_file(&self.dir);
        let mut st = self.lock();
        if disk == Loaded::Unreadable {
            st.unreadable = true;
            return Disk::Unreadable;
        }
        st.unreadable = false;
        match (disk, st.file.clone()) {
            (Loaded::Ok(d), Some(m)) if d.server == m.server && d.env_id == m.env_id && d.acct == m.acct => {
                if d != m {
                    st.file = Some(d);
                }
                return Disk::Same;
            }
            (Loaded::Ok(d), _) => {
                st.file = Some(d);
                st.broken = false;
            }
            (Loaded::None, _) => {
                st.file = None;
                st.phase = Some("none");
            }
            (Loaded::Broken | Loaded::Unreadable, _) => {
                st.file = None;
                st.broken = true;
            }
        }
        st.token = None;
        st.last_error = None;
        Disk::Changed
    }

    /// 켤 때(또는 앞서) account.json 을 읽지 못해 메모리에 계정이 없으면 다시 읽는다 — 상태가 바뀌었으면(계정이 돌아옴·없음·손상 확정) 참.
    /// 막지 않는다: 자격증명 잠금·파일 잠금을 곧바로 못 잡으면 다음에(복구 rename 이 다른 쪽의 쓰기와 겹치지 않게)
    fn reread(&self) -> bool {
        {
            let st = self.lock();
            if st.file.is_some() || !st.unreadable {
                return false;
            }
        }
        let _g = match self.cred_lock.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        // 다른 쪽이 쥐고 있으면(LOCKED) 다음 틱에. 잠금 파일 자체가 안 되면(LOCK_FAIL) 기다릴 상대가 없다 — 읽기는 그대로 한다
        let _fl = match CredFileLock::acquire(&self.dir, Duration::ZERO) {
            Ok(l) => Some(l),
            Err(e) if e.is("LOCKED") => return false,
            Err(_) => None,
        };
        let disk = load_file(&self.dir);
        let mut st = self.lock();
        if st.file.is_some() || disk == Loaded::Unreadable {
            return false;
        }
        st.unreadable = false;
        st.token = None;
        st.last_error = None; // 읽지 못하던 때의 오류(FILE_READ 등)는 이제 맞지 않다
        st.phase = None; // install 이 파일에 맞춰 다시 정한다(linked · none · broken)
        match disk {
            Loaded::Ok(f) => {
                st.file = Some(f);
                st.broken = false;
            }
            Loaded::Broken => st.broken = true,
            Loaded::None | Loaded::Unreadable => {}
        }
        drop(st);
        super::client::diag("계정 연결 정보를 다시 읽음");
        true
    }

    /// 이 서버(prod·dev)의 허가증 공개키 — 바이너리 고정값(시험은 가짜 서버 키)
    fn keys_for(&self, env: &str) -> KeyRing {
        #[cfg(test)]
        if let Some(k) = self.test_keys.lock().ok().and_then(|g| g.clone()) {
            return k;
        }
        KeyRing::for_server(env)
    }

    /// 운영 앱 — 데이터 폴더 · https 코노티(이 빌드가 붙는 서버만 — [`production_api`])
    pub fn production() -> Arc<Account> {
        Account::new(crate::paths::data_dir(), Box::new(production_api))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn file(&self) -> Option<AccountFile> {
        self.lock().file.clone()
    }

    /// 이 DB(=지금 중계 서버)에서 쓰는 계정 — 다른 서버(운영·개발)에 연결된 계정이면 None
    fn file_for(&self, conn: &Connection) -> Option<AccountFile> {
        let env = super::env_of(conn);
        self.file().filter(|f| f.server == env)
    }

    fn persist(&self, f: &AccountFile) -> Result<(), String> {
        #[cfg(test)]
        if self.fail_next_save.swap(false, Ordering::SeqCst) {
            return Err("시험: 저장 직전 종료".into());
        }
        save_file(&self.dir, f)
    }

    /// 파일 ↔ DB meta ↔ 허가증 검증기를 맞춘다(앱 시작·연결·끊기·서버 바뀜). 파일이 정본이다
    pub fn install(&self, shared: &Shared, conn: &Connection) {
        // 켤 때 읽지 못한 계정이면 한 번 더 읽어 본다(읽기 오류는 손상이 아니다)
        self.reread();
        let env = super::env_of(conn);
        let file = self.file().filter(|f| f.server == env);
        // 디스크를 읽지 못해 계정이 있는지 모른다 — meta 를 지우지 않는다(지우면 계정 기기가 곧바로 전부 끊긴다). 검증기는 계정 없음(낮추기)
        let unknown = {
            let st = self.lock();
            st.file.is_none() && st.unreadable
        };
        let ctx = match &file {
            Some(f) => {
                if db::get_meta(conn, "remote.env_id").as_deref() != Some(f.env_id.as_str()) {
                    let _ = db::set_meta(conn, "remote.env_id", &f.env_id);
                }
                if db::get_meta(conn, grants::BOUND_ACCT_META).as_deref() != Some(f.acct.as_str()) {
                    let _ = db::set_meta(conn, grants::BOUND_ACCT_META, &f.acct);
                }
                shared.identity().ok().map(|id| PermitCtx { env_id: f.env_id.clone(), env_pub: id.public, acct: f.acct.clone() })
            }
            None => {
                // 계정이 없거나 다른 서버의 계정 — 계정 기기는 이 PC 에서 아무것도 못 한다(QR 기기는 그대로)
                if !unknown {
                    let _ = conn.execute("DELETE FROM meta WHERE key IN ('remote.env_id', ?1)", params![grants::BOUND_ACCT_META]);
                }
                None
            }
        };
        let mut st = self.lock();
        let changed = st.installed != ctx;
        if changed || ctx.is_none() {
            match &ctx {
                Some(c) => shared.set_permit_check(Arc::new(Verifier::new(self.keys_for(&env), c.clone()))),
                None => shared.set_permit_check(Arc::new(approve::NoAccount)),
            }
            st.installed = ctx;
        }
        // 계정이 있으면 지금 단계(bound·grace·suspended …)를 그대로, 없으면 왜 없는지(끊음·서버 해제·재사용 감지)만 남긴다
        const GONE: [&str; 3] = ["removed", "reused", "invalid"];
        st.phase = Some(if st.broken {
            "broken"
        } else if file.is_some() {
            st.phase.filter(|p| !GONE.contains(p) && !matches!(*p, "none" | "other_server" | "broken")).unwrap_or("linked")
        } else if st.file.is_some() {
            "other_server"
        } else if unknown {
            "unreadable"
        } else {
            st.phase.filter(|p| GONE.contains(p)).unwrap_or("none")
        });
        drop(st);
        // 이 PC 의 계정 연결(환경 id·계정·환경 키)이 바뀌었다 — 지금 연결의 env 묶음은 옛 값의 것이다. 다시 붙어 새 ready 가 묶을 때까지
        // 내린다(끊기·해제·다른 계정으로 다시 연결 사이에 옛 묶음으로 직접 연결이 켜지지 않게 — `p2p_enabled` 와 일관)
        if changed {
            if let Ok(mut n) = shared.net.lock() {
                if n.server.env_bound {
                    n.lower_env("env_changed");
                }
            }
            // 계정 연결 직후(·끊김) — 권한 미러가 곧바로 다시 본다
            shared.poke_mirror();
        }
    }

    fn set_phase(&self, p: &'static str) {
        self.lock().phase = Some(p);
    }

    /// 연결 스레드가 틱(1초)마다 부른다. 참이면 중계에 다시 붙는다(새 토큰으로 host 를 다시 보내 env 로 묶는다).
    /// - **잠자기 감지**: 지난 틱 뒤 잠잤으면(잠자기 포함 시계가 깨어 있는 시계보다 많이 감) 받아 둔 토큰을 버린다 — 쓰기 전에 새로 받는다
    /// - `env_err=auth` 를 받았으면 **폰 대수와 무관하게** 0~5초 안에 한 번(연달아 실패하면 30초·2분 뒤, 3번까지)
    /// - 서버 신호 `env_reactivated` 를 받았으면 **폰 대수와 무관하게** 0~5초 고르게 흩은 뒤 한 번(사람의 다시 붙기처럼 곧바로가 아니다)
    /// - 그 밖에 env 묶음 없이 붙어 있으면(토큰을 못 받음·`busy`) **폰이 하나도 붙어 있지 않을 때만** 10분마다(열린 폰 통로를 끊지 않게)
    pub fn rebind_due(&self, phones: usize) -> bool {
        let c = self.clock();
        let dice = self.dice();
        let now = Stamp::now(&*c);
        let mut st = self.lock();
        if st.last_tick.is_some_and(|t| t.slept(&*c)) && st.token.take().is_some() {
            super::client::diag("잠자기 감지 — 환경 토큰을 다시 받는다");
        }
        st.last_tick = Some(now);
        if st.file.is_none() {
            // 켤 때 읽지 못한 계정 — 30초마다 다시 읽어 보고, 상태가 바뀌면 다시 붙는다(prepare_host_auth → install 이 meta·검증기를 맞추고 env 로 묶는다)
            if st.unreadable && st.reread_at.is_none_or(|t| t.elapsed() >= REREAD_EVERY) {
                st.reread_at = Some(Instant::now());
                drop(st);
                return self.reread();
            }
            return false;
        }
        if let Some((at, wait)) = st.react_rebind {
            if at.elapsed(&*c) >= wait {
                st.react_rebind = None;
                st.arm_unbound(now, &*dice);
                return true;
            }
        }
        if st.phase == Some("auth") {
            if let Some((at, wait)) = st.auth_rebind {
                if at.elapsed(&*c) >= wait {
                    st.auth_rebind = None;
                    st.arm_unbound(now, &*dice);
                    return true;
                }
            }
        }
        // 정지·해제·복제본·탈퇴는 다시 붙어도 묶이지 않는다(정지가 풀리면 서버가 note env_reactivated 로 알린다)
        if phones > 0 || !st.phase.is_some_and(|p| UNBOUND.contains(&p)) {
            return false;
        }
        match st.unbound_since {
            Some(t) if t.elapsed(&*c) >= st.rebind_wait() => {
                st.arm_unbound(now, &*dice);
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub fn age_unbound_for_test(&self, by: Duration) {
        let mut st = self.lock();
        st.unbound_since = st.unbound_since.map(|t| t.back(by));
    }

    fn note_error(&self, e: &ApiErr) -> String {
        let t = text::enroll_error(&e.code, e.details["limit"].as_i64(), e.details["active"].as_i64());
        self.lock().last_error = Some(ErrView { code: e.code.clone(), text: t.clone(), details: e.details.clone() });
        t
    }

    fn security(&self, shared: &Shared, kind: &'static str) {
        // 같은 알림은 10분에 한 번(서버가 같은 신호를 되풀이해도)
        {
            let mut st = self.lock();
            if st.security_sent.get(kind).is_some_and(|t| t.elapsed() < GRACE_REPEAT) {
                return;
            }
            st.security_sent.insert(kind, Instant::now());
        }
        if let Some(n) = text::security(kind) {
            shared.notify_ui("remote-security", json!({"kind": kind, "title": n.title, "body": n.body, "actions": n.actions}));
        }
    }

    /// 계정 연결을 이 PC 에서 지운다(파일·meta·검증기) — 끊기·서버 해제·재사용 감지. 계정 기기 행은 남는다(접속은 못 함)
    fn forget(&self, shared: &Shared, conn: &Connection, phase: &'static str) {
        {
            // 자격증명 잠금 안에서 — 다른 스레드의 회전이 지운 파일을 되살리지 않게(env_token 은 같은 잠금 안에서만 저장한다).
            // 다른 인스턴스의 회전이 끝난 뒤에 지운다(파일 잠금 — 못 잡아도 지운다: 지우기는 안전 쪽)
            let _g = self.cred_lock.lock().unwrap_or_else(|p| p.into_inner());
            let _fl = self.file_lock().ok();
            remove_files(&self.dir);
            let mut st = self.lock();
            st.file = None;
            st.broken = false;
            st.unreadable = false; // 지우기로 정했다 — 읽지 못한 값을 기다리지 않는다
            st.token = None;
            st.pending_host = None;
            st.notice = None;
            st.last_error = None; // 지운 연결의 지난 오류(ALREADY_LINKED 등)를 새 단계에 남기지 않는다
            st.phase = Some(phase);
            st.unbound_since = None;
            st.auth_fails = 0;
            st.auth_fail_at = None;
            st.auth_rebind = None;
            st.react_rebind = None;
        }
        self.install(shared, conn);
        // 계정에 묶인 승인 대기는 버린다(묶인 제안·claim·폰 경유 등록)
        if let Ok(mut b) = shared.bound.lock() {
            b.clear();
        }
        if let Ok(mut c) = shared.claim.lock() {
            *c = None;
        }
        if let Ok(mut e) = shared.enroll.lock() {
            *e = None;
        }
        shared.bump_changed();
        shared.notify_ui("remote-account", json!({"phase": phase}));
    }

    /// 서버가 이 환경을 계정에서 뺐다(`note env_removed` · `ready.env_err=removed` · env-token 410). 계정 기기는 지우지 않고 멈춘다
    pub fn removed(&self, shared: &Shared, conn: &Connection, hold: bool) {
        if hold {
            grants::hold_all_account(conn, shared);
        }
        self.forget(shared, conn, "removed");
        self.security(shared, "env_removed");
    }

    fn on_token_error(&self, shared: &Shared, conn: &Connection, e: &ApiErr) {
        if e.status == 410 || e.is("ENV_REMOVED") {
            self.removed(shared, conn, true);
        } else if e.is("CRED_REUSED") {
            self.forget(shared, conn, "reused");
            self.security(shared, "cred_reused");
        } else if e.is("CRED_INVALID") {
            self.forget(shared, conn, "invalid");
        } else if e.is("ACCOUNT_INACTIVE") {
            self.set_phase("inactive");
            self.security(shared, "inactive");
        } else if e.is("NET") || e.status >= 500 || e.status == 429 {
            self.set_phase("offline");
        }
    }

    /// 환경 토큰(10분). 새 자격증명은 **저장한 뒤에만** 토큰을 돌려준다(설계 §4-2). 실패하면 토큰을 쓰지 않는다
    pub fn env_token(&self, shared: &Shared, conn: &Connection) -> Result<String, ApiErr> {
        self.env_token_as(shared, conn, true)
    }

    /// `foreground` = 중계·화면·상태 조회가 부르는 길(지금까지와 같다 — 일시 오류면 `offline`, 받으면 `linked`).
    /// 거짓 = 권한 미러 같은 **배경 일**: 계정 단계를 건드리지 않는다 — 배경의 일시 오류(망·5xx·429·디스크 읽기)로 화면이 `offline` 이 되거나,
    /// 받은 토큰으로 `auth` 단계가 `linked` 로 바뀌어 예약된 즉시 다시 묶기(즉시 다시 묶기 규칙)가 지워지지 않게. 확정 신호(410 해제·재사용·무효·탈퇴·
    /// 다른 인스턴스의 연결 바꿈)는 같게 처리한다. 8분 재사용·잠자기 시계·회전 저장 규칙은 같은 `token_locked` 한 곳
    fn env_token_as(&self, shared: &Shared, conn: &Connection, foreground: bool) -> Result<String, ApiErr> {
        let r = self.token_locked(&super::env_of(conn), foreground);
        if let Err(e) = &r {
            let transient = e.is("NET") || e.status >= 500 || e.status == 429;
            if e.is("RELOAD") {
                // 다른 인스턴스가 계정 연결을 바꿨다(끊기·다른 계정) — meta·검증기를 파일에 맞춘다
                self.install(shared, conn);
            } else if e.is("FILE_READ") {
                // 디스크를 읽지 못했다 — 연결은 그대로(메모리 값·meta·검증기), 토큰만 못 받았다. 다음 연결·틱에 다시
                if foreground {
                    self.set_phase("unreadable");
                }
            } else if (e.status != 0 || e.is("NET")) && (foreground || !transient) {
                self.on_token_error(shared, conn, e);
            }
        }
        r
    }

    /// 그 서버(prod·dev)의 계정 파일로 토큰을 받는다 — 자격증명 잠금(프로세스 안) → 파일 잠금(프로세스 사이) 순서.
    /// `touch_phase` 가 거짓이면(배경 일) 받아도 단계를 바꾸지 않는다
    fn token_locked(&self, server: &str, touch_phase: bool) -> Result<String, ApiErr> {
        let _g = self.cred_lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.file().filter(|f| f.server == server).is_none() {
            return Err(ApiErr::local("STATE"));
        }
        let c = self.clock();
        // 8분까지 다시 쓴다 — 잠자기를 포함한 시간으로 재고(Instant 는 잠자기 동안 멈춘다), 그 사이 잠잤으면 쓰기 전에 새로 받는다
        if let Some((t, at)) = self.lock().token.clone() {
            if at.elapsed(&*c) < TOKEN_REUSE && !at.slept(&*c) {
                return Ok(t);
            }
        }
        if self.lock().phase == Some("inactive") {
            return Err(ApiErr::local("ACCOUNT_INACTIVE"));
        }
        // 다른 인스턴스(같은 데이터 폴더)와 줄 세우고, 잠금 안에서 디스크의 지금 값으로 — 그쪽이 회전했으면 그 값에서 이어 간다
        let _fl = self.file_lock()?;
        match self.adopt_disk() {
            Disk::Same => {}
            Disk::Changed => return Err(ApiErr::local("RELOAD")),
            Disk::Unreadable => return Err(ApiErr::local("FILE_READ")),
        }
        let f = self.file().filter(|f| f.server == server).ok_or_else(|| ApiErr::local("STATE"))?;
        let api = (self.api_for)(&f.server);
        let r = api.call("POST", "/remote/env-token", Some(&json!({"cred": f.cred})), None, HOST_TOKEN_TIMEOUT)?;
        let token = r["token"].as_str().filter(|t| valid_token(t)).ok_or_else(|| ApiErr::local("BAD_RESPONSE"))?.to_string();
        if let Some(n) = r["cred"].as_str().filter(|c| *c != f.cred) {
            if !valid_cred(n) {
                return Err(ApiErr::local("BAD_RESPONSE"));
            }
            let mut nf = f.clone();
            nf.cred = n.to_string();
            nf.cred_expires_at = r["cred_expires_at"].as_str().filter(|s| s.len() <= 40).map(str::to_string);
            if let Err(e) = self.persist(&nf) {
                // 새 값을 못 남겼다 — 토큰을 쓰지 않는다. 다음에 옛 값을 다시 보내면 서버가 같은 새 값을 돌려준다(10분 안)
                super::client::diag(&format!("계정 자격증명 저장 실패: {e}"));
                return Err(ApiErr::local("SAVE"));
            }
            self.lock().file = Some(nf);
        }
        let fresh = touch_phase && matches!(self.lock().phase, Some("offline") | Some("auth") | Some("unreadable") | None);
        self.lock().token = Some((token.clone(), Stamp::now(&*c)));
        if fresh {
            self.set_phase("linked");
        }
        Ok(token)
    }

    // ── 중계(host · ready · note) ──

    /// 중계에 붙기 **전에**(연결 뒤 10초 안에 host 를 보내야 하므로) 토큰을 받아 둔다. 계정이 없거나 받지 못하면 v1 host(바이트 그대로)
    pub fn prepare_host_auth(&self, shared: &Shared, conn: &Connection) {
        self.lock().pending_host = None;
        self.install(shared, conn);
        if self.file_for(conn).is_none() || matches!(self.lock().phase, Some("inactive")) {
            return;
        }
        if let Ok(token) = self.env_token(shared, conn) {
            self.lock().pending_host = Some(HostAuth { token, links: grants::switch_on(conn, grants::LINK_SWITCH) });
        }
    }

    /// 이번 연결의 host 에 실을 것(1회용)
    pub fn take_host_auth(&self) -> Option<HostAuth> {
        let now = Stamp::now(&*self.clock());
        let dice = self.dice();
        let mut st = self.lock();
        let a = st.pending_host.take();
        st.host_sent = a.is_some();
        // 새 연결이 시작됐다 — `env_reactivated` 로 걸어 둔 다시 붙기는 이 연결이 대신했다
        st.react_rebind = None;
        // 새 연결은 ready 가 이 PC 의 env 로 묶었다고 할 때까지 묶이지 않은 것으로 센다
        if st.file.is_some() {
            st.arm_unbound(now, &*dice);
        } else {
            st.unbound_since = None;
        }
        a
    }

    #[cfg(test)]
    pub fn clear_token_for_test(&self) {
        self.lock().token = None;
    }

    #[cfg(test)]
    pub fn token_for_test(&self) -> Option<String> {
        self.lock().token.as_ref().map(|(t, _)| t.clone())
    }

    #[cfg(test)]
    pub fn set_phase_for_test(&self, p: &'static str) {
        self.set_phase(p);
    }

    /// `ready` — env host 에만 새 필드가 온다(계약 §4). 낮추기·안내에만 쓴다
    pub fn on_ready(&self, shared: &Shared, conn: &Connection, v: &Value) {
        if !self.lock().host_sent {
            // 이번 연결의 host 에 env_auth 를 싣지 않았다(토큰 못 받음·정지 등) — 서버가 env 를 말해도 묶이지 않은 것으로(낮추기만, 계약 §4)
            if v["env"].as_str().is_some_and(|e| !e.is_empty()) {
                if let Ok(mut n) = shared.net.lock() {
                    n.lower_env("v1_host");
                }
            }
            return;
        }
        if let Some(now) = v["now"].as_i64() {
            let off = now - chrono::Utc::now().timestamp();
            let warn = {
                let mut st = self.lock();
                st.offset = Some(off);
                let w = off.abs() > super::permit::WRONG_CLOCK_S && !st.clock_warned;
                st.clock_warned |= w;
                w
            };
            if warn {
                self.security(shared, "clock");
            }
        }
        let file = self.file_for(conn);
        match v["env_err"].as_str() {
            None if file.as_ref().is_some_and(|f| v["env"].as_str() == Some(f.env_id.as_str())) => {
                {
                    let mut st = self.lock();
                    st.unbound_since = None;
                    st.auth_fails = 0;
                    st.auth_fail_at = None;
                    st.auth_rebind = None;
                    st.phase = Some("bound");
                }
                // 묶였다 — 밀려 있던 권한 미러가 있으면 곧바로(백오프 중이면 그 시각을 지킨다). 자동 다시 붙기(끊긴 뒤 다시 붙기·자동 다시 묶기·`env_reactivated`)로
                // 묶였으면 첫 보내기를 디바운스 + 0~10초 뒤로 흩는다(서버 재시작 뒤 모든 PC 의 미러가 한꺼번에 몰리지 않게)
                shared.mirror_bound();
            }
            None => {
                // 묶였다는데 이 PC 의 환경이 아니다(또는 env 가 없다) — 직접 연결 판정에서 env 묶음을 내린다(낮추기만).
                // 이유는 연결 스레드가 로컬 값과 대조해 먼저 남겼다(`transport::env_hold_of`) — 없을 때만 채운다
                self.set_phase("auth");
                if let Ok(mut n) = shared.net.lock() {
                    let why = n.env_hold.unwrap_or("env_mismatch");
                    n.lower_env(why);
                }
            }
            Some("auth") => {
                // 서버가 이 토큰을 받지 않았다(잠자기 뒤 만료 등) — 토큰을 버리고, 폰 대수와 무관하게 0~5초 안에 다시 묶기를 잡는다
                // (연달아 실패하면 30초·2분 뒤, 3번까지 — 그 뒤로는 10분 규칙. 한 시간 조용하면 셈을 비운다)
                let c = self.clock();
                let dice = self.dice();
                let now = Stamp::now(&*c);
                let mut st = self.lock();
                st.token = None;
                if st.auth_fail_at.is_some_and(|t| t.elapsed(&*c) >= AUTH_REBIND_RESET) {
                    st.auth_fails = 0;
                }
                st.auth_fail_at = Some(now);
                st.auth_rebind = auth_rebind_wait(st.auth_fails, &*dice).map(|w| (now, w));
                st.auth_fails = st.auth_fails.saturating_add(1);
                st.phase = Some("auth");
            }
            Some("removed") => self.removed(shared, conn, true),
            Some("taken") => {
                self.set_phase("taken");
                self.security(shared, "taken");
            }
            Some("suspended") => self.set_phase("suspended"),
            Some("busy") => self.set_phase("busy"),
            Some(_) => self.set_phase("auth"),
        }
        if let Some(p) = v.get("plan").filter(|p| p.is_object()) {
            self.on_plan(shared, conn, p);
        }
    }

    /// `note` — `client_revoked`·`env_removed` 의 보류는 연결 스레드가 이미 했다(R2). 여기서는 상태·안내만
    pub fn on_note(&self, shared: &Shared, conn: &Connection, kind: &str) {
        match kind {
            "env_removed" => self.removed(shared, conn, false),
            "env_suspended" => {
                self.set_phase("suspended");
                self.security(shared, "env_suspended");
            }
            "env_reactivated" => {
                // 다시 붙어 인증 몫으로 옮길 뿐 — 권한은 올리지 않는다(다음 허가증이 정한다). 서버 신호라 사람의 다시 붙기(`kick` — 곧바로)가
                // 아니다: 서버가 여러 환경을 한꺼번에 다시 켜도 몰리지 않게 0~5초 고르게 흩은 뒤 연결 스레드의 틱(`rebind_due`)이 다시 붙는다.
                // 그 연결은 자동 다시 붙기라 묶인 직후 첫 권한 미러도 흩는다(`Shared::mirror_bound`)
                self.set_phase("linked");
                self.security(shared, "env_reactivated");
                let c = self.clock();
                let wait = uniform_by(Duration::ZERO, REACTIVATED_SPREAD, &*self.dice());
                let mut st = self.lock();
                if st.react_rebind.is_none() {
                    st.react_rebind = Some((Stamp::now(&*c), wait));
                }
            }
            _ => {}
        }
    }

    /// 같은 환경의 다른 host 가 붙어 이 PC 가 밀려났다(`bye replaced`)
    pub fn on_replaced(&self, shared: &Shared) {
        if self.lock().host_sent {
            self.set_phase("taken");
            self.security(shared, "taken");
        }
    }

    fn on_plan(&self, shared: &Shared, conn: &Connection, p: &Value) {
        let Some(id) = p["notice_id"].as_str().filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))) else { return };
        let Some(kind) = p["kind"].as_str().filter(|k| matches!(*k, "grace" | "grace_ended" | "reactivated")) else { return };
        let until = p["grace_until"].as_str().filter(|s| s.len() <= 40).and_then(time::parse);
        let until_local = until.map(|t| t.with_timezone(&chrono::Local).format(text::NOTICE_TIME_FMT).to_string());
        let Some(t) = text::plan_notice(kind, until_local.as_deref()) else { return };
        let view = NoticeView { id: id.to_string(), kind: kind.to_string(), grace_until: until.map(|t| t.to_rfc3339()), text: t };
        let show = {
            let mut st = self.lock();
            st.notice = Some(view.clone());
            if kind == "grace" {
                if st.phase == Some("bound") {
                    st.phase = Some("grace");
                }
                st.grace_shown.get(id).is_none_or(|t| t.elapsed() >= GRACE_REPEAT)
            } else {
                let mut seen: Vec<String> = db::get_meta(conn, NOTICE_SEEN_META).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                if seen.iter().any(|x| x == id) {
                    false
                } else {
                    seen.push(id.to_string());
                    let keep = seen.len().saturating_sub(20);
                    let _ = db::set_meta(conn, NOTICE_SEEN_META, &serde_json::to_string(&seen[keep..]).unwrap_or_default());
                    true
                }
            }
        };
        if show {
            if kind == "grace" {
                self.lock().grace_shown.insert(id.to_string(), Instant::now());
            }
            shared.notify_ui("remote-notice", serde_json::to_value(&view).unwrap_or(Value::Null));
        }
    }

    // ── 연결 · 끊기 · 남기기 ──

    /// 브라우저 길: 루프백 + PKCE → 일회 코드 → 등록. 막는 함수(최대 5분) — 화면 명령이 스레드에서 부른다
    pub fn link_with_browser(&self, shared: &Shared, db_path: &Path, open: &dyn Fn(&str) -> Result<(), String>) -> Result<(), String> {
        // 오프라인 스위치 — 브라우저·루프백을 열지도, 서버를 부르지도 않는다(지난 오류로 남기지 않는다)
        crate::net_gate::check()?;
        let server = super::env_of(&db::open(db_path).map_err(|e| e.to_string())?);
        // 그 서버에 계정 연결 API 가 없으면(운영 서버 준비 전) 브라우저·루프백을 열지도, 서버를 부르지도 않고 안내로 끝낸다.
        // 실패가 아니므로 지난 오류(`last_error`)로 남기지 않는다 — 화면은 `can_link` 로 같은 안내를 늘 보인다
        if !self.connect_ok(&server) {
            return Err(text::LINK_SOON.into());
        }
        // 이미 연결돼 있으면 브라우저를 열지도 않는다 — 계정을 바꾸려면 먼저 [연결 끊기]. 디스크를 읽지 못해도(연결돼 있는지 모름)
        // 열지 않는다(`FILE_READ`). 최종 판정은 `enroll` 이 잠금 안에서 한 번 더
        if let Some(code) = self.link_block() {
            return Err(self.note_error(&ApiErr::local(code)));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut l = self.linking.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(old) = l.replace(cancel.clone()) {
                old.store(true, Ordering::SeqCst); // 앞 시도는 그만둔다
            }
        }
        let r = (|| {
            let pkce = new_pkce();
            let lb = Loopback::bind()?;
            let web = (self.api_for)(&server).web_base();
            open(&link_url(&web, &pkce, lb.port, platform()))?;
            let code = lb.wait(&pkce.state, Instant::now() + LINK_WAIT, &cancel).map_err(|c| self.note_error(&ApiErr::local(c)))?;
            self.enroll(shared, db_path, &server, &code, Some(&pkce.verifier))
        })();
        let mut l = self.linking.lock().unwrap_or_else(|p| p.into_inner());
        if l.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
            *l = None;
        }
        r
    }

    pub fn cancel_link(&self) {
        if let Some(c) = self.linking.lock().unwrap_or_else(|p| p.into_inner()).take() {
            c.store(true, Ordering::SeqCst);
        }
    }

    /// 일회 코드로 등록(브라우저 길은 PKCE `verifier` 와 함께, 폰 길 `env_enroll` 은 없이) → account.json → 검증기·meta → 중계 다시 붙기.
    /// **이미 계정에 연결돼 있으면 거절**(`ALREADY_LINKED` — 어느 서버의 계정이든, 이 인스턴스든 디스크든). 확인부터 저장까지 자격증명 잠금·
    /// 파일 잠금 안에서 해 그 사이에 다른 등록·회전이 끼지 않는다(확인 창 하나로 조용히 다른 계정으로 바뀌던 일)
    pub fn enroll(&self, shared: &Shared, db_path: &Path, server: &str, code: &str, verifier: Option<&str>) -> Result<(), String> {
        // 계정 연결 API 가 없는 서버면(운영 서버 준비 전) 부르지 않는다 — 폰 경유 등록(`decide_enroll`)도 여기서 같은 안내로 끝난다
        if !self.connect_ok(server) {
            return Err(text::LINK_SOON.into());
        }
        let _g = self.cred_lock.lock().unwrap_or_else(|p| p.into_inner());
        let _fl = self.file_lock().map_err(|e| self.note_error(&e))?;
        if self.lock().file.is_some() {
            return Err(self.note_error(&ApiErr::local("ALREADY_LINKED")));
        }
        match load_file(&self.dir) {
            Loaded::Ok(_) => return Err(self.note_error(&ApiErr::local("ALREADY_LINKED"))),
            // 읽지 못한 파일은 덮지 않는다 — 연결된 계정의 자격증명일 수 있다(덮으면 서버엔 환경이 남고 이 PC 는 그 열쇠를 잃는다)
            Loaded::Unreadable => return Err(self.note_error(&ApiErr::local("FILE_READ"))),
            Loaded::None | Loaded::Broken => {}
        }
        let api = (self.api_for)(server);
        let bad = || self.note_error(&ApiErr::local("BAD_RESPONSE"));
        let ch = api.call("POST", "/remote/envs/challenge", Some(&json!({"code": code})), None, HTTP_TIMEOUT).map_err(|e| self.note_error(&e))?;
        let challenge_id = ch["challenge_id"].as_str().filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_graphic())).ok_or_else(bad)?;
        let challenge: [u8; 32] = ch["challenge"].as_str().and_then(b64url_strict).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
        let srv: [u8; 32] = ch["srv_eph_pub"].as_str().and_then(b64url_strict).and_then(|v| v.try_into().ok()).ok_or_else(bad)?;
        let acct = ch["acct"].as_str().filter(|a| is_hex16(a)).ok_or_else(bad)?.to_string();
        let id = shared.identity()?;
        let proof = pop(&id.key, &id.public, &srv, &challenge, &acct).ok_or_else(bad)?;
        let mut body = json!({
            "code": code, "challenge_id": challenge_id, "env_pub": b64url(&id.public), "pop": b64url(&proof),
            "name": super::client::desktop_name(), "platform": platform(), "app": env!("CARGO_PKG_VERSION"),
        });
        if let Some(v) = verifier {
            body["verifier"] = json!(v);
        }
        let r = api.call("POST", "/remote/envs/enroll", Some(&body), None, HTTP_TIMEOUT).map_err(|e| self.note_error(&e))?;
        let env_id = r["env_id"].as_str().filter(|e| is_ulid(e)).ok_or_else(bad)?;
        // 코드를 받은 계정과 등록한 계정이 같아야 한다(서버가 섞으면 저장하지 않는다)
        if r["acct"].as_str() != Some(acct.as_str()) {
            return Err(bad());
        }
        let cred = r["cred"].as_str().filter(|c| valid_cred(c)).ok_or_else(bad)?;
        let f = AccountFile {
            v: 1,
            server: server.to_string(),
            env_id: env_id.to_string(),
            acct,
            cred: cred.to_string(),
            cred_expires_at: r["cred_expires_at"].as_str().filter(|s| s.len() <= 40).map(str::to_string),
            linked_at: time::now_iso(),
        };
        self.persist(&f).map_err(|_| self.note_error(&ApiErr::local("SAVE")))?;
        {
            let mut st = self.lock();
            st.file = Some(f);
            st.broken = false;
            st.unreadable = false;
            st.token = None;
            st.phase = Some("linked");
            st.last_error = None;
            st.notice = None;
            st.unbound_since = None;
            st.auth_fails = 0;
            st.auth_fail_at = None;
            st.auth_rebind = None;
            st.react_rebind = None;
        }
        drop(_fl);
        drop(_g);
        let conn = db::open(db_path).map_err(|e| e.to_string())?;
        self.install(shared, &conn);
        shared.kick.store(true, Ordering::SeqCst); // 다시 붙어 host 에 env_auth 를 싣는다
        shared.wake();
        shared.notify_ui("remote-account", json!({"phase": "linked", "text": text::LINKED_OK}));
        Ok(())
    }

    /// 폰 경유 등록(rpc `env_enroll`) — PC 확인 창의 결정. 허용이면 그 코드로 등록한다
    pub fn decide_enroll(&self, shared: &Shared, db_path: &Path, approve: bool) -> Result<String, String> {
        let Some(p) = approve::take_enroll(shared, approve, Instant::now()) else {
            return if approve { Err(text::ENROLL_NO_PENDING.into()) } else { Ok(text::ENROLL_CONFIRM_DENIED.into()) };
        };
        let server = super::env_of(&db::open(db_path).map_err(|e| e.to_string())?);
        self.enroll(shared, db_path, &server, &p.code, None).map(|_| text::LINKED_OK.to_string())
    }

    /// 계정 연결 끊기 — 서버에 환경 해제를 알리고(best-effort, 실패해도) 이 PC 에서 지운다. 계정을 바꾸는 유일한 길.
    /// 다른 서버(운영·개발)에 연결된 계정이면 그 서버에 알린다(토큰도 그 서버에서) — 단 이 빌드가 붙지 않는 서버(운영 빌드의 개발 계정)면
    /// 아무 데도 보내지 않고 이 PC 에서만 지운다([`production_api`]). 메모리에 계정이 없어도 디스크에 있으면(다른 인스턴스가
    /// 연결 · 이 인스턴스가 켤 때 읽지 못함) 그 값으로 알린다. 알리지 못하면(읽기 실패·손상 파일·서버 오류) `UNLINKED_SERVER_FAIL`
    pub fn unlink(&self, shared: &Shared, conn: &Connection) -> String {
        let told = match self.file().ok_or(()).or_else(|_| self.disk_for_unlink()) {
            Err(nothing_on_disk) => nothing_on_disk,
            Ok(f) => {
                let t = if f.server == super::env_of(conn) { self.env_token(shared, conn) } else { self.token_locked(&f.server, true) };
                match t {
                    Ok(t) => (self.api_for)(&f.server).call("POST", &format!("/remote/envs/{}/unlink", f.env_id), Some(&json!({})), Some(&t), HTTP_TIMEOUT).is_ok(),
                    Err(_) => false,
                }
            }
        };
        self.forget(shared, conn, "none");
        shared.kick.store(true, Ordering::SeqCst); // v1 host 로 다시 붙는다
        shared.wake();
        if told { text::UNLINKED_OK } else { text::UNLINKED_SERVER_FAIL }.to_string()
    }

    /// 끊기 — 메모리에 계정이 없을 때 디스크(잠금 안)를 본다. 쓸 수 있는 값이면 메모리에 들여(토큰 받기가 그 값을 쓴다) 돌려주고,
    /// 없으면 `Err(true)`(알릴 것이 없다), 읽지 못하거나 손상이면 `Err(false)`(서버에 환경이 남았을 수 있는데 알릴 값이 없다)
    fn disk_for_unlink(&self) -> Result<AccountFile, bool> {
        let _g = self.cred_lock.lock().unwrap_or_else(|p| p.into_inner());
        let _fl = self.file_lock().ok();
        match load_file(&self.dir) {
            Loaded::Ok(d) => {
                let mut st = self.lock();
                st.file = Some(d.clone());
                st.broken = false;
                st.unreadable = false;
                st.token = None;
                Ok(d)
            }
            Loaded::None => Err(true),
            Loaded::Broken | Loaded::Unreadable => Err(false),
        }
    }

    /// [이 컴퓨터를 남기기] — 환경 토큰으로 자기 자신만(한도 1 이면 교체, 한도 > 1 이면 `ENV_KEEP_CHOOSE`)
    pub fn keep(&self, shared: &Shared, conn: &Connection) -> ActionView {
        let Some(f) = self.file_for(conn) else { return ActionView { ok: false, text: text::state_line("none").into(), open_url: None } };
        let r = self
            .env_token(shared, conn)
            .and_then(|t| (self.api_for)(&f.server).call("POST", &format!("/remote/envs/{}/keep", f.env_id), Some(&json!({})), Some(&t), HTTP_TIMEOUT));
        match r {
            Ok(_) => ActionView { ok: true, text: text::keep_result(None, None), open_url: None },
            Err(e) => ActionView {
                ok: false,
                text: text::keep_result(Some(&e.code), e.retry_after),
                open_url: e.is("ENV_KEEP_CHOOSE").then(|| format!("{}{ENVS_PAGE}", (self.api_for)(&f.server).web_base())),
            },
        }
    }

    /// 알림 단추 — keep · choose(브라우저 주소를 돌려준다) · later
    pub fn notice_action(&self, shared: &Shared, conn: &Connection, action: &str) -> ActionView {
        match action {
            "keep" => self.keep(shared, conn),
            "choose" => {
                let server = self.file_for(conn).map(|f| f.server).unwrap_or_else(|| super::env_of(conn));
                ActionView { ok: true, text: String::new(), open_url: Some(format!("{}{ENVS_PAGE}", (self.api_for)(&server).web_base())) }
            }
            _ => {
                let mut st = self.lock();
                if let Some(n) = st.notice.clone() {
                    st.grace_shown.insert(n.id, Instant::now());
                }
                ActionView { ok: true, text: String::new(), open_url: None }
            }
        }
    }

    // ── 상태 조회(예약 발사·대기 답 전 — 설계 §5-3) ──

    /// 계정 기기가 만든 줄을 세션에 넣기 직전: (온라인이면) 서버에 그 클라이언트 상태를 묻고 `revoked` 면 보류(R2 의 "상태 조회").
    /// 서버 답은 **낮추기에만** — `active` 라고 보류를 풀거나 권한을 올리지 않는다. 묻지 못하면 아무것도 하지 않는다(7일 규칙이 남는다)
    pub fn lookup_hold(&self, shared: &Shared, conn: &Connection, pid: &str) -> bool {
        let Some(g) = grants::load(conn, pid) else { return false };
        if g.origin != grants::Origin::Account || g.server_hold {
            return false;
        }
        let Some(cid) = g.cid.clone().filter(|c| is_ulid(c)) else { return false };
        let Some(f) = self.file_for(conn) else { return false };
        if !matches!(self.lock().phase, Some("bound" | "grace" | "linked")) || shared.status.lock().map(|s| s.state != "online").unwrap_or(true) {
            return false;
        }
        let c = self.clock();
        if self.lock().lookup.get(&cid).is_some_and(|t| t.elapsed(&*c) < LOOKUP_CACHE) {
            return false;
        }
        let Ok(token) = self.env_token(shared, conn) else { return false };
        let r = (self.api_for)(&f.server).call("GET", &format!("/remote/envs/{}/clients/{cid}", f.env_id), None, Some(&token), LOOKUP_TIMEOUT);
        match r {
            Ok(v) if v["status"] == "revoked" => grants::hold_by_cid(conn, shared, &cid, grants::HoldCause::LookupRevoked).is_some(),
            Ok(v) if v["status"] == "active" => {
                self.lock().lookup.insert(cid, Stamp::now(&*c));
                false
            }
            _ => false,
        }
    }

    // ── 권한 미러(PC → 서버, `mirror.rs`) ──

    /// 미러를 보낼 계정 — 이 DB(지금 중계 서버)의 계정이고, 단계가 탈퇴·밀려남(복제본일 수 있다)·해제·손상·읽기 실패가 아닐 때만
    pub(crate) fn mirror_file(&self, conn: &Connection) -> Option<AccountFile> {
        const SKIP: [&str; 9] = ["inactive", "taken", "removed", "reused", "invalid", "broken", "unreadable", "none", "other_server"];
        let f = self.file_for(conn)?;
        (!self.lock().phase.is_some_and(|p| SKIP.contains(&p))).then_some(f)
    }

    /// 환경 토큰으로 `/remote/envs/{이 PC 의 환경}/{tail}` 을 부른다(배경 일 — 계정 단계를 건드리지 않는 토큰 길).
    /// **401 이면 그 토큰을 버리고 새로 받아 한 번만 다시**(만료·로그아웃-전체·키 회전 — 새로 받는 길에서 탈퇴 401 은 지금 규칙대로 처리된다).
    /// 두 번째도 실패하면 그대로 돌려준다(부르는 쪽이 백오프). 토큰은 로그·오류에 싣지 않는다
    pub(crate) fn env_call(&self, shared: &Shared, conn: &Connection, method: &str, tail: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, ApiErr> {
        let f = self.file_for(conn).ok_or_else(|| ApiErr::local("STATE"))?;
        let api = (self.api_for)(&f.server);
        let path = format!("/remote/envs/{}/{tail}", f.env_id);
        let t = self.env_token_as(shared, conn, false)?;
        match api.call(method, &path, body, Some(&t), timeout) {
            Err(e) if e.status == 401 => {
                self.drop_token(&t);
                let t2 = self.env_token_as(shared, conn, false)?;
                // 새로 받는 사이 다른 인스턴스가 계정 연결을 바꿨으면 옛 환경 경로로 보내지 않는다
                if self.file_for(conn).map(|g| g.env_id) != Some(f.env_id) {
                    return Err(ApiErr::local("RELOAD"));
                }
                api.call(method, &path, body, Some(&t2), timeout)
            }
            r => r,
        }
    }

    /// 받아 둔 토큰이 서버가 거절한 그 토큰이면 버린다(그 사이 다른 스레드가 새로 받았으면 그대로 — 쓸데없는 회전을 하지 않게)
    fn drop_token(&self, t: &str) {
        let mut st = self.lock();
        if st.token.as_ref().is_some_and(|(x, _)| x == t) {
            st.token = None;
        }
    }

    /// 서버가 이 PC 의 환경을 모른다고 했다(미러 404·410) — 계정 연결 점검: 받아 둔 토큰을 버리고 새로 받아 본다. 환경이 정말 없어졌으면
    /// 토큰 받기가 `410 env_removed`·`cred_invalid` 를 받아 지금 규칙대로 멈추거나 지운다(`on_token_error` — 판정은 그 한 곳). 받았으면 연결은 그대로
    pub(crate) fn recheck_env(&self, shared: &Shared, conn: &Connection) -> bool {
        self.lock().token = None;
        self.env_token_as(shared, conn, false).is_ok()
    }

    // ── 화면 ──

    pub fn status(&self, conn: &Connection) -> StatusView {
        let env = super::env_of(conn);
        // 잠금 밖에서(이름은 OS 에 묻는다)
        let name = super::client::desktop_name();
        let file = self.file();
        let st = self.lock();
        let phase = st.phase.unwrap_or(if st.broken {
            "broken"
        } else if file.as_ref().is_some_and(|f| f.server == env) {
            "linked"
        } else if file.is_some() {
            "other_server"
        } else if st.unreadable {
            "unreadable"
        } else {
            "none"
        });
        StatusView {
            linked: file.as_ref().is_some_and(|f| f.server == env),
            server: file.as_ref().map(|f| f.server.clone()),
            env_id: file.as_ref().map(|f| f.env_id.clone()),
            phase: phase.to_string(),
            text: text::state_line(phase).to_string(),
            linking: self.linking.lock().map(|l| l.is_some()).unwrap_or(false),
            last_error: st.last_error.clone(),
            notice: st.notice.clone(),
            clock_offset_s: st.offset,
            keys_pinned: !self.keys_for(&env).is_empty(),
            name,
            can_link: self.connect_ok(&env),
        }
    }
}

// ── 예약·전달 스레드가 부르는 곳(앱이 켤 때 건다 — 시험은 걸지 않는다) ─────────────────

type Global = (Weak<Account>, Weak<Shared>);
static GLOBAL: RwLock<Option<Global>> = RwLock::new(None);

pub fn set_global(a: &Arc<Account>, s: &Arc<Shared>) {
    if let Ok(mut g) = GLOBAL.write() {
        *g = Some((Arc::downgrade(a), Arc::downgrade(s)));
    }
}

#[cfg(test)]
pub(crate) fn clear_global() {
    if let Ok(mut g) = GLOBAL.write() {
        *g = None;
    }
}

/// 예약 발사·대기 답을 세션에 넣기 직전 — 계정 기기면 서버 상태 조회(설계 §5-3). 계정 연결이 없으면 아무 일도 없다
pub fn before_device_line(conn: &Connection, pid: &str) {
    let pair = GLOBAL.read().ok().and_then(|g| g.as_ref().and_then(|(a, s)| Some((a.upgrade()?, s.upgrade()?))));
    if let Some((a, s)) = pair {
        a.lookup_hold(&s, conn, pid);
    }
}

// ── 화면 명령 ────────────────────────────────────────────────────────────────

type Sh<'a> = tauri::State<'a, Arc<Shared>>;

fn account_of(shared: &Shared) -> Result<Arc<Account>, String> {
    shared.account().ok_or_else(|| text::ACCOUNT_UNAVAILABLE.to_string())
}

fn open_db() -> Result<Connection, String> {
    db::open(&crate::paths::db_path()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remote_account_status(shared: Sh) -> Result<StatusView, String> {
    Ok(account_of(&shared)?.status(&open_db()?))
}

/// 브라우저로 계정 연결(최대 5분 기다린다)
#[tauri::command]
pub async fn remote_link_start(app: tauri::AppHandle) -> Result<StatusView, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Arc<Shared>>().inner().clone();
        let a = account_of(&shared)?;
        let open = |url: &str| {
            use tauri_plugin_opener::OpenerExt;
            app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
        };
        a.link_with_browser(&shared, &crate::paths::db_path(), &open)?;
        Ok(a.status(&open_db()?))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn remote_link_cancel(shared: Sh) -> Result<(), String> {
    account_of(&shared)?.cancel_link();
    Ok(())
}

#[tauri::command]
pub async fn remote_unlink(app: tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Arc<Shared>>().inner().clone();
        Ok(account_of(&shared)?.unlink(&shared, &open_db()?))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 요금제·보안 알림의 단추(keep · choose · later). choose 는 브라우저를 연다
#[tauri::command]
pub async fn remote_notice_action(app: tauri::AppHandle, action: String) -> Result<ActionView, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Arc<Shared>>().inner().clone();
        let v = account_of(&shared)?.notice_action(&shared, &open_db()?, &action);
        if let Some(u) = v.open_url.as_deref().filter(|u| u.starts_with("https://")) {
            use tauri_plugin_opener::OpenerExt;
            let _ = app.opener().open_url(u, None::<&str>);
        }
        Ok(v)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 폰이 보낸 계정 등록 요청(rpc `env_enroll`)의 PC 확인
#[tauri::command]
pub async fn remote_enroll_decide(app: tauri::AppHandle, approve: bool) -> Result<String, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Arc<Shared>>().inner().clone();
        account_of(&shared)?.decide_enroll(&shared, &crate::paths::db_path(), approve)
    })
    .await
    .map_err(|e| e.to_string())?
}
