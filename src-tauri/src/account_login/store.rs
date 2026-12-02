//! 로그인 refresh 토큰 저장소 — **OS 보안 저장소 우선**(macOS 키체인 · Windows 자격 증명 관리자), 쓸 수 없으면 데이터 폴더 파일(600).
//!
//! - access 토큰은 저장하지 않는다(메모리에만 — 1시간 이하라 켤 때마다 refresh 로 새로 받는다).
//! - 서버마다 칸이 따로다(`refresh.prod` · 개발 빌드의 `refresh.dev`) — 개발 서버의 토큰이 운영 서버로 가거나 그 반대가 없게.
//! - 키체인 항목: 서비스 [`SERVICE`] · 계정 `refresh.<서버>`(macOS `security-framework` 의 일반 암호 — 이 앱에 이미 들어 있는 판).
//!   Windows: 대상 이름 `<SERVICE>/refresh.<서버>` 의 일반 자격 증명(이 PC 에만 — 로밍하지 않음, `CRED_PERSIST_LOCAL_MACHINE`).
//!   서명 없는(ad-hoc) macOS 앱은 업데이트마다 서명이 바뀌어, 업데이트 뒤 처음 읽을 때 키체인이 "허용" 창을 띄울 수 있다(항상 허용을 누르면
//!   다음부터 묻지 않는다). 거절·실패하면 다시 로그인하고 그때 쓰기도 막히면 파일로 저장한다.
//! - **후퇴(파일)**: 키체인 쓰기가 실패하면 데이터 폴더 `login-<서버>.json`(본인만 읽기 600, 원자적 쓰기)에 쓰고, **앱이 직접 겪은 실패를
//!   표식 파일 `login-<서버>.marks.json` 에 적은 뒤에만** 그 서버를 파일 모드로 본다(새 값을 저장한 뒤에만 키체인의 옛 값을 지운다).
//!   토큰 파일이 있다는 것만으로는 파일 모드가 아니다 — 표식 없는 토큰 파일은 읽지도 않고, 다음 키체인 저장 때 지운다(같은 사용자의 다른
//!   프로그램이 파일 하나를 놓아 키체인 저장을 파일로 밀어내거나 자기 값을 읽히게 하지 못하게).
//! - **새 로그인 저장은 늘 키체인 먼저**(파일 모드였어도) — 되면 파일·표식을 지운다. 회전 저장만 파일 모드를 이어 간다(거절한 허용 창을
//!   회전마다 다시 띄우지 않게).
//! - 파일(토큰·표식)을 믿기 전에 검사한다: 심볼릭 링크가 아닌 보통 파일 · 이 사용자 소유 · 권한 정확히 600 · 크기 상한 · 형식(모르는 칸 없음).
//!   하나라도 틀리면 쓰지 않는다(권한을 고쳐 주지 않는다). Windows 는 소유·권한 검사 대신 사용자 프로필 폴더의 ACL 에 기댄다.
//! - 표식에는 "로그아웃 진행 중" 도 적는다 — 저장 값 지우기가 실패해도 그 값(지문 — refresh 의 SHA-256 앞 16자, 값을 되돌릴 수 없다)을
//!   다시 쓰지 않고 다음 실행에서 지우기를 다시 한다(`mod.rs`).
//! - 리눅스 등 OS 저장소가 없는 곳은 처음부터 파일(표식과 함께).
//! - **표시 이름 캐시**(비밀 아님 — 토큰과 따로): 서버의 `/me/profile` 은 로그인 때의 이름(`display_name`)을 주지 않는다(새 계정은 닉네임도
//!   비어 있다). 로그인 때 받은 이름을 데이터 폴더 `login-<서버>.profile.json`(600, 원자적 쓰기 — 토큰·이메일 없음)에 계정 표지와 함께 두고,
//!   다시 켰을 때 계정 표지가 같을 때만 쓴다. 로그아웃·끝난 로그인에서 지운다.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::secret::{valid_refresh, Secret};

/// 키체인 서비스 이름(운영 앱). 시험은 `conoti-ai-test-<임의>` 를 쓰고 끝나면 지운다
pub const SERVICE: &str = "conoti-ai-login";

/// 화면에 보이는 저장 위치
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    /// macOS 키체인
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    MacosKeychain,
    /// Windows 자격 증명 관리자
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowsCredential,
    /// 데이터 폴더 파일(본인만 읽기)
    File,
    /// 저장하지 못함 — 앱을 끄면 다시 로그인해야 한다
    Memory,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StoreErr {
    /// 이 OS 에 보안 저장소가 없다
    Unavailable,
    /// 사용자가 허용하지 않음·잠김·접근 거부
    Denied,
    /// 그 밖의 실패(값은 싣지 않는다 — 종류·OS 상태 코드만)
    Fail(String),
    /// 저장된 값의 꼴이 틀림
    Broken,
    /// 파일을 믿을 수 없다(심볼릭 링크·다른 소유자·600 이 아닌 권한·보통 파일 아님)
    Untrusted,
}

pub trait Vault: Send + Sync {
    fn kind(&self) -> StoreKind;
    fn get(&self, key: &str) -> Result<Option<Secret>, StoreErr>;
    fn set(&self, key: &str, value: &Secret) -> Result<(), StoreErr>;
    /// 없으면 Ok
    fn delete(&self, key: &str) -> Result<(), StoreErr>;
}

// ── OS 보안 저장소 ───────────────────────────────────────────────────────────

pub struct OsVault {
    service: String,
}

impl OsVault {
    pub fn new(service: &str) -> OsVault {
        OsVault { service: service.to_string() }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::{Secret, StoreErr, StoreKind};
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    const ITEM_NOT_FOUND: i32 = -25300; // errSecItemNotFound
    const USER_CANCELED: i32 = -128; // errSecUserCanceled
    const AUTH_FAILED: i32 = -25293; // errSecAuthFailed
    const INTERACTION_NOT_ALLOWED: i32 = -25308; // errSecInteractionNotAllowed
    const NOT_AVAILABLE: i32 = -25291; // errSecNotAvailable
    const NO_SUCH_KEYCHAIN: i32 = -25294; // errSecNoSuchKeychain

    pub const KIND: StoreKind = StoreKind::MacosKeychain;

    fn err(code: i32) -> StoreErr {
        match code {
            USER_CANCELED | AUTH_FAILED | INTERACTION_NOT_ALLOWED => StoreErr::Denied,
            NOT_AVAILABLE | NO_SUCH_KEYCHAIN => StoreErr::Unavailable,
            c => StoreErr::Fail(format!("keychain {c}")),
        }
    }

    pub fn get(service: &str, key: &str) -> Result<Option<Secret>, StoreErr> {
        match get_generic_password(service, key) {
            Ok(v) => {
                let v = zeroize::Zeroizing::new(v);
                let s = std::str::from_utf8(&v).map_err(|_| StoreErr::Broken)?;
                Ok(Some(Secret::new(s.to_string())))
            }
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(err(e.code())),
        }
    }

    pub fn set(service: &str, key: &str, value: &Secret) -> Result<(), StoreErr> {
        set_generic_password(service, key, value.expose().as_bytes()).map_err(|e| err(e.code()))
    }

    pub fn delete(service: &str, key: &str) -> Result<(), StoreErr> {
        match delete_generic_password(service, key) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(()),
            Err(e) => Err(err(e.code())),
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{Secret, StoreErr, StoreKind};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_NOT_FOUND, FILETIME};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    pub const KIND: StoreKind = StoreKind::WindowsCredential;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn target(service: &str, key: &str) -> Vec<u16> {
        wide(&format!("{service}/{key}"))
    }

    fn err(code: u32) -> StoreErr {
        if code == ERROR_ACCESS_DENIED {
            StoreErr::Denied
        } else {
            StoreErr::Fail(format!("credential {code}"))
        }
    }

    pub fn get(service: &str, key: &str) -> Result<Option<Secret>, StoreErr> {
        let t = target(service, key);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: 대상 이름은 NUL 로 끝나는 UTF-16, 받은 포인터는 CredFree 로만 놓는다
        let ok = unsafe { CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return if code == ERROR_NOT_FOUND { Ok(None) } else { Err(err(code)) };
        }
        // SAFETY: CredReadW 가 성공하면 p 는 유효한 CREDENTIALW — 블롭은 CredentialBlobSize 바이트
        let out = unsafe {
            let c = &*p;
            let bytes = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(p as *const core::ffi::c_void);
            bytes
        };
        let out = zeroize::Zeroizing::new(out);
        let s = std::str::from_utf8(&out).map_err(|_| StoreErr::Broken)?;
        Ok(Some(Secret::new(s.to_string())))
    }

    pub fn set(service: &str, key: &str, value: &Secret) -> Result<(), StoreErr> {
        let mut t = target(service, key);
        let mut user = wide("conoti-ai");
        let mut blob = zeroize::Zeroizing::new(value.expose().as_bytes().to_vec());
        if blob.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(StoreErr::Fail("too long".into()));
        }
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_mut_ptr(),
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        // SAFETY: 모든 포인터는 이 함수가 끝날 때까지 살아 있는 버퍼를 가리킨다
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            return Err(err(unsafe { GetLastError() }));
        }
        Ok(())
    }

    pub fn delete(service: &str, key: &str) -> Result<(), StoreErr> {
        let t = target(service, key);
        // SAFETY: 대상 이름은 NUL 로 끝나는 UTF-16
        let ok = unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return if code == ERROR_NOT_FOUND { Ok(()) } else { Err(err(code)) };
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::{Secret, StoreErr, StoreKind};

    pub const KIND: StoreKind = StoreKind::File;

    pub fn get(_service: &str, _key: &str) -> Result<Option<Secret>, StoreErr> {
        Err(StoreErr::Unavailable)
    }
    pub fn set(_service: &str, _key: &str, _value: &Secret) -> Result<(), StoreErr> {
        Err(StoreErr::Unavailable)
    }
    pub fn delete(_service: &str, _key: &str) -> Result<(), StoreErr> {
        Ok(())
    }
}

impl Vault for OsVault {
    fn kind(&self) -> StoreKind {
        os::KIND
    }
    fn get(&self, key: &str) -> Result<Option<Secret>, StoreErr> {
        os::get(&self.service, key)
    }
    fn set(&self, key: &str, value: &Secret) -> Result<(), StoreErr> {
        os::set(&self.service, key, value)
    }
    fn delete(&self, key: &str) -> Result<(), StoreErr> {
        os::delete(&self.service, key)
    }
}

// ── 데이터 폴더 파일(후퇴) ────────────────────────────────────────────────────

/// 토큰·표식 파일의 크기 상한
const FILE_MAX: u64 = 4096;

/// 이 앱이 쓴 비밀 파일만 읽는다(없으면 None). 링크를 따라가지 않고 열어, **연 파일 자체로** 보통 파일 · 이 사용자 소유 · 권한 정확히 600 ·
/// 크기 상한을 본다. 하나라도 틀리면 [`StoreErr::Untrusted`] — 권한을 고쳐 주지 않는다(고치면 남이 놓은 파일을 믿게 된다)
pub fn read_private(path: &Path) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, StoreErr> {
    read_private_max(path, FILE_MAX)
}

/// [`read_private`] — 크기 상한을 받는다(항상 허용 저장 파일 `allow_store` 가 쓴다)
pub fn read_private_max(path: &Path, max: u64) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, StoreErr> {
    use std::io::Read;
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // 심볼릭 링크를 따라가지 않고 · 이름 있는 파이프를 열다 멈추지 않게
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = match o.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(StoreErr::Untrusted),
        Err(e) => return Err(StoreErr::Fail(format!("{:?}", e.kind()))),
    };
    let m = f.metadata().map_err(|e| StoreErr::Fail(format!("{:?}", e.kind())))?;
    if !m.is_file() {
        return Err(StoreErr::Untrusted);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: getuid 는 실패하지 않는다
        if m.uid() != unsafe { libc::getuid() } || m.mode() & 0o777 != 0o600 {
            return Err(StoreErr::Untrusted);
        }
    }
    #[cfg(not(unix))]
    {
        // Windows: 링크(재분석 지점)인지는 따라가지 않은 메타로 본다. 소유·권한은 사용자 프로필 폴더의 ACL 에 기댄다
        if std::fs::symlink_metadata(path).map(|l| l.file_type().is_symlink()).unwrap_or(true) {
            return Err(StoreErr::Untrusted);
        }
    }
    if m.len() > max {
        return Err(StoreErr::Broken);
    }
    let mut buf = zeroize::Zeroizing::new(Vec::new());
    f.take(max + 1).read_to_end(&mut buf).map_err(|e| StoreErr::Fail(format!("{:?}", e.kind())))?;
    if buf.len() as u64 > max {
        return Err(StoreErr::Broken);
    }
    Ok(Some(buf))
}

/// 원자적 쓰기 — 임시 파일(600, 새로 만들기) → fsync → rename → 폴더 fsync
fn write_private(dir: &Path, name: &str, body: &[u8]) -> Result<(), StoreErr> {
    crate::paths::ensure_private_dir(dir);
    let tmp = dir.join(format!("{name}.tmp{}-{}", std::process::id(), crate::relay::hex(&crate::relay::random::<4>())));
    let wrote = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(body)?;
        f.sync_all()
    })();
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(StoreErr::Fail(format!("{:?}", e.kind())));
    }
    crate::paths::make_private_file(&tmp);
    if let Err(e) = std::fs::rename(&tmp, dir.join(name)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(StoreErr::Fail(format!("{:?}", e.kind())));
    }
    sync_dir(dir);
    Ok(())
}

/// 데이터 폴더의 `login-<서버>.json`(600). 내용 `{"v":1,"rt":"<refresh>"}` — 원자적 쓰기. 읽을 때 [`read_private`] 검사.
/// 이 파일을 쓸지는 [`TokenStore`] 가 표식으로 정한다(파일이 있다는 것만으로 쓰지 않는다)
pub struct FileVault {
    dir: PathBuf,
}

impl FileVault {
    pub fn new(dir: PathBuf) -> FileVault {
        FileVault { dir }
    }

    pub fn path(&self, key: &str) -> PathBuf {
        self.dir.join(file_name(key))
    }
}

/// 키(`refresh.prod`)의 파일 이름 — 서버 이름만 떼어 쓴다
pub fn file_name(key: &str) -> String {
    let server = key.strip_prefix("refresh.").unwrap_or(key);
    let server: String = server.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    format!("login-{server}.json")
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

impl Vault for FileVault {
    fn kind(&self) -> StoreKind {
        StoreKind::File
    }

    fn get(&self, key: &str) -> Result<Option<Secret>, StoreErr> {
        let Some(raw) = read_private(&self.path(key))? else { return Ok(None) };
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Body {
            v: u32,
            rt: String,
        }
        let b: Body = serde_json::from_slice(&raw).map_err(|_| StoreErr::Broken)?;
        let rt = Secret::new(b.rt);
        if b.v != 1 || !valid_refresh(rt.expose()) {
            return Err(StoreErr::Broken);
        }
        Ok(Some(rt))
    }

    fn set(&self, key: &str, value: &Secret) -> Result<(), StoreErr> {
        #[derive(Serialize)]
        struct Body<'a> {
            v: u32,
            rt: &'a str,
        }
        let body = zeroize::Zeroizing::new(serde_json::to_vec(&Body { v: 1, rt: value.expose() }).map_err(|_| StoreErr::Fail("encode".into()))?);
        write_private(&self.dir, &file_name(key), &body)
    }

    fn delete(&self, key: &str) -> Result<(), StoreErr> {
        let name = file_name(key);
        // 쓰다 남은 임시 파일도 함께
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                if e.file_name().to_str().is_some_and(|n| n.starts_with(&format!("{name}.tmp"))) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let r = match std::fs::remove_file(self.dir.join(&name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StoreErr::Fail(format!("{:?}", e.kind()))),
        };
        sync_dir(&self.dir);
        r
    }
}

// ── 앱이 쓴 표식(토큰 파일과 따로) ──────────────────────────────────────────

/// 로그아웃 표식에 남기는 지문 수 상한
const MAX_FP: usize = 8;

/// 데이터 폴더 `login-<서버>.marks.json`(600, 원자적 쓰기) — `{"v":1,"file":<파일 모드>,"logout":[<지문>…]}`. 토큰 값은 없다.
/// `file` 은 **앱이 직접 OS 저장소 쓰기 실패를 겪고** 파일에 저장했을 때만 켠다. `logout` 은 로그아웃을 시작했지만 아직 저장 값을 다 지우지
/// 못한 refresh 들의 지문(다시 쓰지 않고, 다음 실행·다시 시도에서 지운다)
pub struct Marks {
    dir: PathBuf,
}

#[derive(Default, Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct MarkBody {
    v: u32,
    #[serde(default)]
    file: bool,
    #[serde(default)]
    logout: Vec<String>,
}

/// 표식 파일 이름 — `login-<서버>.marks.json`
pub fn marks_name(server: &str) -> String {
    format!("{}.marks.json", file_name(&key_of(server)).trim_end_matches(".json"))
}

fn valid_fp(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// refresh 의 지문 — `SHA-256("conoti-ai-login-fp/1" ‖ 값)` 앞 8바이트 hex. 값을 되돌릴 수 없고 로그아웃 표식에만 쓴다
pub fn fingerprint(v: &Secret) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"conoti-ai-login-fp/1");
    h.update(v.expose().as_bytes());
    crate::relay::hex(&h.finalize()[..8])
}

impl Marks {
    pub fn new(dir: PathBuf) -> Marks {
        Marks { dir }
    }

    /// 읽지 못하거나 믿을 수 없으면(소유·권한·형식) 표식이 없는 것으로 — 파일 모드를 켜지 않는다
    fn read(&self, server: &str) -> MarkBody {
        match read_private(&self.dir.join(marks_name(server))) {
            Ok(Some(raw)) => match serde_json::from_slice::<MarkBody>(&raw) {
                Ok(b) if b.v == 1 && b.logout.len() <= MAX_FP && b.logout.iter().all(|f| valid_fp(f)) => b,
                _ => {
                    super::diag("로그인 표식의 꼴이 틀림 — 없는 것으로");
                    MarkBody::default()
                }
            },
            Ok(None) => MarkBody::default(),
            Err(e) => {
                super::diag(&format!("로그인 표식을 믿을 수 없음({}) — 없는 것으로", err_label(&e)));
                MarkBody::default()
            }
        }
    }

    /// 다 비면 파일을 지운다
    fn write(&self, server: &str, b: &MarkBody) -> Result<(), StoreErr> {
        let name = marks_name(server);
        if !b.file && b.logout.is_empty() {
            return match std::fs::remove_file(self.dir.join(&name)) {
                Ok(()) => {
                    sync_dir(&self.dir);
                    Ok(())
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(StoreErr::Fail(format!("{:?}", e.kind()))),
            };
        }
        let body = serde_json::to_vec(&MarkBody { v: 1, ..b.clone() }).map_err(|_| StoreErr::Fail("encode".into()))?;
        write_private(&self.dir, &name, &body)
    }
}

// ── 표시 이름 캐시(비밀 아님 — 토큰과 따로) ─────────────────────────────────

/// 표시 이름 캐시 파일 이름 — `login-<서버>.profile.json`
pub fn profile_name(server: &str) -> String {
    format!("{}.profile.json", file_name(&key_of(server)).trim_end_matches(".json"))
}

/// `{"v":1,"acct":"<계정 표지 16자>","name":"<표시 이름>"}`
#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NameBody {
    v: u32,
    acct: String,
    name: String,
}

// ── 합친 저장소 ──────────────────────────────────────────────────────────────

pub struct TokenStore {
    primary: Box<dyn Vault>,
    file: Box<dyn Vault>,
    marks: Marks,
    /// 표시 이름 캐시를 둘 데이터 폴더(표식과 같은 곳)
    dir: PathBuf,
}

/// 서버의 저장 칸 이름
pub fn key_of(server: &str) -> String {
    format!("refresh.{server}")
}

impl TokenStore {
    /// `marks_dir` = 표식 파일을 둘 데이터 폴더
    pub fn new(primary: Box<dyn Vault>, file: Box<dyn Vault>, marks_dir: PathBuf) -> TokenStore {
        TokenStore { primary, file, marks: Marks::new(marks_dir.clone()), dir: marks_dir }
    }

    /// 로그인 때 받은 표시 이름을 계정 표지와 함께 남긴다(`None` 이면 지난 이름을 지운다 — 다른 계정의 이름이 남지 않게). 실패해도 그만(표시용)
    pub fn cache_name(&self, server: &str, acct: &str, name: Option<&str>) {
        let Some(name) = name.and_then(|n| super::http::clean_text(n, 40)) else {
            self.forget_name(server);
            return;
        };
        if !valid_fp(acct) {
            self.forget_name(server);
            return;
        }
        let body = match serde_json::to_vec(&NameBody { v: 1, acct: acct.into(), name }) {
            Ok(b) => b,
            Err(_) => return,
        };
        if let Err(e) = write_private(&self.dir, &profile_name(server), &body) {
            super::diag(&format!("표시 이름을 남기지 못함({})", err_label(&e)));
        }
    }

    /// 남겨 둔 표시 이름 — 그 계정 표지의 것만(파일 검사를 거친 것만, 아니면 없는 것으로)
    pub fn cached_name(&self, server: &str, acct: &str) -> Option<String> {
        let raw = match read_private(&self.dir.join(profile_name(server))) {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(e) => {
                super::diag(&format!("표시 이름 파일을 믿을 수 없음({}) — 없는 것으로", err_label(&e)));
                return None;
            }
        };
        let b: NameBody = serde_json::from_slice(&raw).ok()?;
        (b.v == 1 && valid_fp(&b.acct) && b.acct == acct).then(|| super::http::clean_text(&b.name, 40)).flatten()
    }

    /// 표시 이름을 지운다(로그아웃·끝난 로그인)
    pub fn forget_name(&self, server: &str) {
        match std::fs::remove_file(self.dir.join(profile_name(server))) {
            Ok(()) => sync_dir(&self.dir),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => super::diag(&format!("표시 이름을 지우지 못함({:?})", e.kind())),
        }
    }

    /// 이 서버가 파일 모드인가 — 앱이 OS 저장소 쓰기 실패를 겪고 남긴 표식이 있을 때만(토큰 파일이 있다는 것만으로는 아니다)
    pub fn file_mode(&self, server: &str) -> bool {
        self.marks.read(server).file
    }

    /// 저장된 refresh 와 그 위치. 파일 모드면 파일이 먼저(검사를 거친 것만), 아니면 OS 저장소만 — 표식 없는 토큰 파일은 읽지 않는다
    pub fn load(&self, server: &str) -> Result<Option<(Secret, StoreKind)>, StoreErr> {
        let key = key_of(server);
        if self.file_mode(server) {
            if let Some(v) = self.file.get(&key)? {
                return Ok(Some((v, StoreKind::File)));
            }
        }
        match self.primary.get(&key) {
            Ok(Some(v)) if valid_refresh(v.expose()) => Ok(Some((v, self.primary.kind()))),
            Ok(Some(_)) => Err(StoreErr::Broken),
            Ok(None) | Err(StoreErr::Unavailable) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// 새 refresh 저장 — 성공한 위치를 돌려준다. `fresh`(새 로그인)는 **늘 OS 저장소 먼저**, 회전은 파일 모드면 파일에(거절한 허용 창을
    /// 회전마다 다시 띄우지 않게). OS 저장소에 쓰면 남은 토큰 파일·파일 모드 표식을 지운다. 못 쓰면 파일에 쓰고 표식을 남긴 **뒤에** OS
    /// 저장소의 옛 값을 지운다(허용 창 거절이면 같은 창을 다시 띄우므로 건너뛴다 — 파일 모드가 먼저 읽히므로 쓰이지 않고 로그아웃 때 지운다)
    pub fn save(&self, server: &str, value: &Secret, fresh: bool) -> Result<StoreKind, StoreErr> {
        let key = key_of(server);
        let mut marks = self.marks.read(server);
        let was_file = marks.file;
        let mut denied = false;
        if fresh || !was_file {
            match self.primary.set(&key, value) {
                Ok(()) => {
                    // 파일 모드가 아니다 — 남은 토큰 파일(옛 후퇴 값·표식 없이 놓인 것)과 파일 모드 표식을 지운다
                    let _ = self.file.delete(&key);
                    if was_file {
                        marks.file = false;
                        if let Err(e) = self.marks.write(server, &marks) {
                            super::diag(&format!("파일 모드 표식을 지우지 못함({})", err_label(&e)));
                        }
                    }
                    return Ok(self.primary.kind());
                }
                Err(e) => {
                    denied = e == StoreErr::Denied;
                    super::diag(&format!("보안 저장소에 쓰지 못함({}) — 데이터 폴더 파일로", err_label(&e)));
                }
            }
        }
        self.file.set(&key, value)?;
        if !was_file {
            marks.file = true;
            if let Err(e) = self.marks.write(server, &marks) {
                // 표식이 없으면 다음 읽기가 이 파일을 믿지 않는다 — 저장하지 못한 것으로(값을 남기지 않는다)
                let _ = self.file.delete(&key);
                return Err(e);
            }
        }
        if !was_file && !denied {
            if let Err(e) = self.primary.delete(&key) {
                super::diag(&format!("보안 저장소의 옛 값을 지우지 못함({})", err_label(&e)));
            }
        }
        Ok(StoreKind::File)
    }

    /// 그 서버의 저장 값을 모두 지운다(파일·OS 저장소 둘 다 — 되면 파일 모드 표식도). 하나라도 못 지우면 오류
    pub fn delete(&self, server: &str) -> Result<(), StoreErr> {
        let key = key_of(server);
        let a = self.file.delete(&key);
        let b = match self.primary.delete(&key) {
            Err(StoreErr::Unavailable) => Ok(()),
            r => r,
        };
        let r = a.and(b);
        if r.is_ok() {
            let mut m = self.marks.read(server);
            if m.file {
                m.file = false;
                let _ = self.marks.write(server, &m);
            }
        }
        r
    }

    /// 로그아웃 중인 refresh 의 지문들
    pub fn logout_marks(&self, server: &str) -> Vec<String> {
        self.marks.read(server).logout
    }

    /// 이 값들을 "로그아웃 진행 중"으로 — 저장 값을 지우기 전에 남긴다
    pub fn mark_logout(&self, server: &str, values: &[&Secret]) -> Result<(), StoreErr> {
        let mut m = self.marks.read(server);
        for v in values {
            let fp = fingerprint(v);
            if !m.logout.contains(&fp) {
                m.logout.push(fp);
            }
        }
        while m.logout.len() > MAX_FP {
            m.logout.remove(0);
        }
        self.marks.write(server, &m)
    }

    /// 로그아웃이 끝났다(저장 값을 다 지움) · 표식이 가리키는 값이 저장소에 없다
    pub fn clear_logout(&self, server: &str) {
        let mut m = self.marks.read(server);
        if !m.logout.is_empty() {
            m.logout.clear();
            if let Err(e) = self.marks.write(server, &m) {
                super::diag(&format!("로그아웃 표식을 지우지 못함({})", err_label(&e)));
            }
        }
    }
}

pub fn err_label(e: &StoreErr) -> String {
    match e {
        StoreErr::Unavailable => "없음".into(),
        StoreErr::Denied => "허용 안 됨".into(),
        StoreErr::Fail(s) => s.clone(),
        StoreErr::Broken => "형식 틀림".into(),
        StoreErr::Untrusted => "믿을 수 없음(소유·권한)".into(),
    }
}
