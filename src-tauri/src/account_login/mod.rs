//! 코노티 계정 로그인(선택 기능, 0.13.0) — 이 PC 에서 코노티 사용자로 로그인한다(공지·알림 등 코노티 기능의 바탕).
//!
//! **PC 연결(`relay/account.rs`, 환경 자격증명 — AI 작업 원격)과 별개다.** 로그인하지 않아도, 로그인이 실패해도 AI 작업 모으기·폰 연결·
//! 원격은 그대로 동작한다. 이 모듈은 DB·폰 연결·계정 연결 파일을 읽지도 쓰지도 않는다(서버 선택 `relay.env` 를 읽는 개발 빌드만 예외).
//! 계정 일치 안내만 PC 연결이 메모리에 가진 계정 표지(`acct`)를 읽는다(`Deps::link_acct` — 파일·DB 가 아니라 앱 상태, 읽기만).
//!
//! 흐름: 루프백(127.0.0.1 임시 포트)·PKCE(S256)·state → 시스템 브라우저로 웹 `/app/desktop-login` → 웹이 구글 로그인·
//! (새 계정이면 확인)·"이 컴퓨터에서 열었나요?" 확인 뒤 일회 코드(60초)를 루프백으로 → `POST /v1/auth/desktop/exchange {code, verifier}`
//! → refresh 는 OS 보안 저장소(`store.rs`), access 는 메모리. 새 계정 확인(`create_if_missing`)은 웹이 처리하고 PC 는 코드 교환만 한다.
//!
//! - 갱신: 데스크톱 access 는 1시간 이하 — 받은 순간부터 수명을 재서 끝나기 5분 전에 미리, 요청 직전에도 확인. `POST /v1/auth/refresh`
//!   로 회전하고 **새 refresh 를 저장한 뒤에** 메모리를 바꾼다. 한 프로세스 안은 단일 비행(`gate`), 프로세스 사이(두 인스턴스·개발/운영 빌드)는
//!   데이터 폴더 잠금 파일 `login.lock` 아래에서 저장소의 지금 값을 다시 읽어 그 값으로 회전한다(다른 인스턴스가 이미 회전한 옛 값을 내면
//!   서버가 재사용으로 보고 그 로그인을 끊는다). 서버의 회전 유예 창(30초) 안에서는 다시 갱신하지 않는다(서버는 그 창 안의 재사용에 같은
//!   계열의 후속 토큰을 하나 더 주고 먼저 준 후속도 살려 둔다 — 후속이 상한을 넘으면 도난 의심으로 계열 폐기 · PC 는 늘 마지막에 받은 값
//!   하나만 쓰고 저장한다). 회전한 값을 저장하지 못하면
//!   저장소의 옛 값을 지우고(못 지우면 그 값을 "내 이전 세대"로 기억해) 다음 다시 읽기가 그것을 다른 인스턴스의 회전값으로 오인하지 않는다.
//! - 오류(**갱신 응답**의 계약 코드만 로그인을 끝낸다): 401 `SESSION_REVOKED` → 로컬 삭제("다른 곳에서 로그아웃") · 403
//!   `REFRESH_TOKEN_REUSED` → 로컬 삭제("보안 이유로 로그아웃", 다시 시도 안 함) · 401 `UNAUTHENTICATED`(모르는 토큰·만료·쓸 수 없는 계정)
//!   → 로컬 삭제(다시 로그인). 그 밖의 4xx(400 · 코드 없는·모르는 401·403 — 앞단의 HTML 오류 등)·망 오류·5xx·429 → 로그인 유지, 흔든
//!   백오프로 다시. 계약 밖 4xx 가 [`ODD_NOTICE`]번 또는 [`ODD_NOTICE_SECS`] 넘게 이어지면 안내만 한다(지우지 않는다).
//! - **access 는 만료 시각까지 유효하다고 가정하지 않는다**(실서버 확인): 서버는 access 의 `sid` 가 가리키는 세션 행이 살아 있어야 받는데,
//!   갱신은 그 행을 폐기하고 새 행을 만든다 — **갱신하는 순간 이전 access 는 만료 전이어도 401 `UNAUTHENTICATED`**(이 프로세스의 지킴이
//!   갱신이든 다른 인스턴스의 갱신이든). 폐기된 계열의 access 도 `SESSION_REVOKED` 가 아니라 같은 401 `UNAUTHENTICATED` 다(access 오류는
//!   일반 401 하나, `SESSION_REVOKED` 는 갱신 응답에서만). 그래서 access 로 부른 요청의 401 은 로그인을 끝낼 근거가 아니다 — 한 번 갱신해서
//!   (저장소 다시 읽기·단일 비행) **갱신 응답이** 가른다: 서버 호출은 [`Login::with_access`](401 → 갱신 → 같은 요청 1회 재시도).
//! - 로그아웃: "로그아웃 진행 중" 표식(그 refresh 의 지문, `store.rs`) → (access 가 곧 끝나면 먼저 갱신) → `POST /v1/auth/logout`(access +
//!   `Idempotency-Key`, 본문 refresh) → 로컬 삭제 → 표식 지움. 로그아웃이 401 이면(다른 인스턴스가 이미 갱신해 메모리의 access 가 죽었거나
//!   계열이 폐기됨) `login.lock` 아래에서 저장소의 최신 refresh 로 한 번 갱신하고 다시 로그아웃한다 — 갱신이 `SESSION_REVOKED`·
//!   `REFRESH_TOKEN_REUSED` 로 실패할 때만 "서버에서 이미 끝난 로그인"(`logged_out`), 그 밖은 "알리지 못함"(`logged_out_local`). 어느 쪽이든
//!   로컬은 지운다. 로컬 삭제가 실패하면 `STORE_DELETE`(다시 시도 단추) — 표식이 남아 다음 실행·다른 인스턴스가 그 값으로 되살리지 않고,
//!   다시 시도·다음 실행이 서버 폐기(회전해 받은 access 로 로그아웃)와 삭제를 다시 한다.
//! - 화면의 이름: 교환 응답의 `user.display_name`. 다시 켰을 때는 `/me/profile` 의 닉네임이 우선이고(서버가 `display_name` 을 주지 않는다 —
//!   새 계정은 닉네임도 비어 있다), 없으면 로그인 때 남긴 이름(`store.rs` 표시 이름 캐시, 같은 계정 표지일 때만), 그것도 없으면 이름 없이
//!   가린 이메일만 보인다.
//! - 계정 일치: access 의 `sub`(서명 검증 없이 — **표시용**, 신뢰 판단에 쓰지 않는다)로 계정 표지를 만들어 PC 연결의 계정 표지와 다르면
//!   안내만 한다(막지 않는다).
//! - 서버에 기능이 없으면(404 — 스위치 꺼짐·옛 서버) 오류가 아니라 `unavailable`("아직 준비되지 않았습니다").
//! - 토큰·코드·verifier 는 [`secret::Secret`] 으로만 다룬다 — 로그·오류·`Debug`·화면·이벤트에 값이 없다. 이메일은 가린 꼴만 메모리에.

pub mod http;
pub mod loopback;
pub mod pkce;
pub mod secret;
pub mod store;
#[cfg(test)]
pub(crate) mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use self::http::{claims, ApiErr, AuthApi, Claims, HttpAuth};
use self::loopback::{Expect, Receiver, WaitErr};
use self::pkce::{login_url, new_pkce, platform, Pkce};
use self::secret::Secret;
use self::store::{OsVault, StoreKind, TokenStore};
use crate::relay::clock::{jitter_by, Dice, OsDice, JITTER_PCT};

/// 화면에 보내는 상태 이벤트
pub const EVENT: &str = "login-state";
/// 브라우저에서 돌아오기를 기다리는 시간(웹 코드 수명은 60초지만 사람이 로그인하는 시간을 준다)
pub const LOGIN_WAIT: Duration = Duration::from_secs(5 * 60);
/// access 가 끝나기 이만큼 전에 미리 갱신(수명이 짧으면 수명의 1/5)
pub const REFRESH_EARLY: i64 = 5 * 60;
/// 서버의 회전 유예 창 — 갱신한 지 이만큼 안이면 다시 갱신하지 않는다(같은 refresh 를 연달아 내지 않게)
pub const GRACE: i64 = 30;
/// 프로세스 사이 갱신 잠금(데이터 폴더, 600 — 계정 연결의 `account.lock` 과 같은 방식, 다른 파일)
pub const LOCK_FILE: &str = "login.lock";
const LOCK_WAIT: Duration = Duration::from_secs(30);
/// 망 오류 뒤 다시 시도 간격(초, ±20%) — 연달아 실패하면 뒤로
const BACKOFF: [i64; 6] = [15, 30, 60, 120, 300, 600];
/// 지킴이 스레드 간격(잠자기에서 깨어나도 이 안에 갱신한다)
pub const TICK: Duration = Duration::from_secs(20);
/// 계약 밖 4xx(갱신)가 이만큼 이어지면 안내한다 — 로그인은 지우지 않는다
pub const ODD_NOTICE: u32 = 5;
/// …또는 첫 실패부터 이만큼(초) 지나도 이어지면
pub const ODD_NOTICE_SECS: i64 = 24 * 3600;

/// 화면이 아는 오류 코드(문구는 `src/loginText.ts` 한 곳 — 시험이 둘을 대조한다)
pub const ERROR_CODES: [&str; 13] = [
    "NET",
    "SERVER",
    "BAD_RESPONSE",
    "HTTP",
    "TIMEOUT",
    "LOOPBACK",
    "BROWSER",
    "BUSY",
    "DESKTOP_CODE_INVALID",
    "ACCOUNT_INACTIVE",
    "RATE_LIMITED",
    "STORE_READ",
    "STORE_DELETE",
];
/// 로그아웃 상태의 이유(문구는 `src/loginText.ts`)
pub const OUT_REASONS: [&str; 5] = ["logged_out", "logged_out_local", "revoked", "reused", "expired"];

/// 화면에 보이는 계정 — 표시 이름과 **가린** 이메일만(원문 이메일은 메모리에도 두지 않는다)
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AccountView {
    pub name: Option<String>,
    pub email: Option<String>,
}

/// 로그인 상태(화면·이벤트). 토큰은 어떤 꼴로도 들어 있지 않다
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LoginState {
    SignedOut {
        reason: Option<String>,
    },
    SigningIn {
        /// 켤 때 저장된 로그인을 확인하는 중(브라우저 없음)
        silent: bool,
        /// 브라우저 기다림이 끝나는 시각(ms)
        until_ms: Option<i64>,
    },
    SignedIn {
        account: AccountView,
        plan: Option<String>,
        /// 지금 access 의 만료 시각(이 PC 시계, ISO) — 자동으로 갱신한다
        expires: Option<String>,
        store_location: StoreKind,
        /// 서버에 닿지 못해 갱신을 미루는 중(로그인은 유지)
        offline: bool,
        /// 서버(또는 앞단)가 갱신에 계약 밖 응답을 계속 준다 — 안내만(로그인은 유지)
        refresh_stuck: bool,
        /// 이 로그인의 계정이 PC 연결(AI 작업 원격)의 계정과 다르다 — 안내만(막지 않는다)
        link_mismatch: bool,
    },
    Error {
        code: String,
    },
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Out(Option<String>),
    Signing { silent: bool, until_ms: Option<i64> },
    In,
    Err(String),
    Unavailable,
}

#[derive(Debug)]
struct Session {
    server: String,
    refresh: Secret,
    access: Option<Secret>,
    /// access 가 끝나는 때(이 PC 시계 — 받은 순간 + 수명. 서버·PC 시계 차이에 흔들리지 않게)
    access_until: i64,
    /// 미리 갱신할 때
    refresh_due: i64,
    plan: Option<String>,
    account: AccountView,
    store: StoreKind,
    refreshed_at: i64,
    profile_tried: bool,
    /// 회전한 값을 저장하지 못해 저장소에 남은 **내 이전 세대**(지우지도 못했을 때) — 다음 다시 읽기에서 이 값이 나오면 메모리의 최신 값을 쓴다
    unsaved_from: Option<Secret>,
    /// access `sub` 로 만든 계정 표지(서명 검증 없이 — 안내 표시용)
    acct: Option<String>,
}

#[derive(Debug)]
struct Inner {
    phase: Phase,
    server: Option<String>,
    session: Option<Session>,
    offline: bool,
    fails: u32,
    next_try: i64,
    /// 계약 밖 4xx 가 이어진 횟수 · 처음 시각(성공하면 0)
    odd_fails: u32,
    odd_since: i64,
    stuck: bool,
    link_mismatch: bool,
    /// 진행 중인 브라우저 로그인의 취소 표지
    cancel: Option<Arc<AtomicBool>>,
}

/// 바깥 의존(시험은 가짜 서버·메모리 저장소·가짜 시계를 넣는다)
pub struct Deps {
    pub api_for: Box<dyn Fn(&str) -> Arc<dyn AuthApi> + Send + Sync>,
    pub store: TokenStore,
    /// 잠금 파일을 둘 데이터 폴더
    pub dir: PathBuf,
    /// 지금 붙을 서버(`prod` · 개발 빌드면 설정의 `dev`)
    pub server_of: Box<dyn Fn() -> String + Send + Sync>,
    /// 벽시계(초)
    pub now: Box<dyn Fn() -> i64 + Send + Sync>,
    pub dice: Arc<dyn Dice>,
    /// 그 서버에 대한 PC 연결의 계정 표지(hex 16자) — 연결하지 않았거나 모르면 None. 안내에만 쓴다
    pub link_acct: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
}

impl Deps {
    pub fn production() -> Deps {
        let dir = crate::paths::data_dir();
        Deps {
            api_for: Box::new(|server: &str| Arc::new(HttpAuth::for_server(server)) as Arc<dyn AuthApi>),
            store: TokenStore::new(Box::new(OsVault::new(store::SERVICE)), Box::new(store::FileVault::new(dir.clone())), dir.clone()),
            dir,
            server_of: Box::new(current_server),
            now: Box::new(|| chrono::Utc::now().timestamp()),
            dice: Arc::new(OsDice),
            // 앱에 걸 때(`spawn`) PC 연결 상태로 바꾼다
            link_acct: Box::new(|_server: &str| None),
        }
    }
}

/// 계정 표지 — `hex(SHA-256("conoti-ai-acct/1" ‖ 사용자 id))[0..16]`(PC 연결 규격 `docs/REMOTE.md` §1 과 같은 식)
pub fn acct_of(user_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"conoti-ai-acct/1");
    h.update(user_id.as_bytes());
    crate::relay::hex(&h.finalize()[..8])
}

/// 운영 빌드는 늘 `prod`(DB 를 열지도 않는다). 개발 빌드는 폰 연결과 같은 서버 설정(`relay.env`)을 따른다
fn current_server() -> String {
    if !crate::relay::DEV_SERVER_BUILD {
        return "prod".into();
    }
    crate::db::open(&crate::paths::db_path()).map(|c| crate::relay::env_of(&c)).unwrap_or_else(|_| "prod".into())
}

/// 브라우저 로그인 한 번(시작 ~ 돌아오기)
pub struct Attempt {
    server: String,
    api: Arc<dyn AuthApi>,
    rx: Receiver,
    pkce: Pkce,
    until: Instant,
    cancel: Arc<AtomicBool>,
    origins: Vec<String>,
}

impl std::fmt::Debug for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Attempt({}, {:?})", self.server, self.rx)
    }
}

enum Out {
    NoSession,
    Backoff,
    Transient,
    /// 로그인이 끝났다(로컬도 지웠다)
    Gone,
}

enum Fail {
    Revoked,
    Reused,
    Expired,
    /// 계약 밖 4xx — 일시 오류처럼 다시 하고, 이어지면 안내만
    Odd,
    Transient,
}

/// **갱신(`/auth/refresh`) 응답** 실패의 종류 — 갱신 계약의 코드만 로그인을 끝낸다(서버: 명시 폐기 401 `SESSION_REVOKED` · 회전 재사용 403
/// `REFRESH_TOKEN_REUSED` · 모르는 토큰·만료·정지 계정 401 `UNAUTHENTICATED`). 400 · 코드 없는·모르는 401·403(앞단 게이트웨이·방화벽의 HTML
/// 오류 등)은 서버가 로그인을 끝냈다는 뜻이 아니므로 지우지 않는다. **access 로 부른 요청의 오류에는 쓰지 않는다** — 그쪽 401
/// `UNAUTHENTICATED` 는 "회전으로 죽은 access"와 "폐기된 계열"을 가리지 않는다([`stale_access`])
fn classify(e: &ApiErr) -> Fail {
    match e.status {
        401 if e.is("SESSION_REVOKED") => Fail::Revoked,
        403 if e.is("REFRESH_TOKEN_REUSED") => Fail::Reused,
        401 if e.is("UNAUTHENTICATED") => Fail::Expired,
        429 => Fail::Transient,
        400..=499 => Fail::Odd,
        _ => Fail::Transient,
    }
}

/// 로그아웃 길에서 — **갱신이** 그 로그인 계열이 이미 끝났다고 계약의 코드로 답했나(`SESSION_REVOKED` · `REFRESH_TOKEN_REUSED` — 재사용 감지는
/// 그 계열을 폐기한 뒤 답한다). 갱신의 401 `UNAUTHENTICATED`(모르는 토큰·만료)는 계열이 끝났는지 모르므로 아니다
fn ended(e: &ApiErr) -> bool {
    matches!(classify(e), Fail::Revoked | Fail::Reused)
}

/// access 로 부른 요청이 "그 access 는 이제 안 된다"는 401 을 받았나 — 서버는 갱신 즉시 이전 access 를, 폐기된 계열의 access 도 같은 401
/// `UNAUTHENTICATED` 로 답한다. 로그인을 끝낼 근거가 아니라 **한 번 갱신해 볼** 근거다(갱신 응답이 가른다). access 로 부른 요청이 401
/// `SESSION_REVOKED` 를 주는 일은 계약에 없지만(그 코드는 갱신 응답에서만) 오면 같은 길 — 갱신이 `SESSION_REVOKED` 로 답하면 로그아웃 상태,
/// 계열이 살아 있으면 새 access 로 한 번 더(웹뷰 셸의 web-handoff 0.13.0)
fn stale_access(e: &ApiErr) -> bool {
    e.status == 401 && (e.is("UNAUTHENTICATED") || e.is("SESSION_REVOKED"))
}

/// [`Login::with_access`] 의 실패
#[derive(Debug, PartialEq, Eq)]
pub enum AccessErr {
    /// 로그인하지 않았거나 서버가 로그인을 끝냈다(갱신이 계약 코드로 실패 — 상태는 로그아웃)
    SignedOut,
    /// 갱신하지 못했다(망 오류·계약 밖 응답·백오프 중 — 로그인은 유지, 지킴이가 다시 한다)
    Offline,
    /// 갱신한 새 access 로도 401 `UNAUTHENTICATED` — 그 요청의 오류(로그인은 유지 — 갱신은 됐다)
    Unauthorized,
    /// 그 밖의 서버 오류(요청이 돌려준 그대로)
    Api(ApiErr),
}

/// 서버 오류 → 화면 오류 코드(`ERROR_CODES` 안)
fn err_code(e: &ApiErr) -> String {
    let c = match e.status {
        0 if e.is("NET") => "NET",
        0 => "BAD_RESPONSE",
        401 if e.is("DESKTOP_CODE_INVALID") => "DESKTOP_CODE_INVALID",
        403 if e.is("ACCOUNT_INACTIVE") => "ACCOUNT_INACTIVE",
        429 => "RATE_LIMITED",
        s if s >= 500 => "SERVER",
        _ if e.is("REDIRECT") => "BAD_RESPONSE",
        _ => "HTTP",
    };
    debug_assert!(ERROR_CODES.contains(&c));
    c.to_string()
}

/// 받은 access 의 (끝나는 때, 미리 갱신할 때) — 수명은 `exp - iat`(서버 시계끼리)로 재서 이 PC 시계에 얹는다
fn timing(now: i64, c: &Claims) -> (i64, i64) {
    let life = match (c.exp, c.iat) {
        (Some(e), Some(i)) if e > i => e - i,
        (Some(e), None) if e > now => e - now,
        _ => 3600,
    }
    .clamp(60, 31 * 86_400);
    let early = REFRESH_EARLY.min(life / 5);
    (now + life, now + life - early)
}

/// 이메일 가리기 — 앞 1~2자 + `***` + `@도메인`(길이를 드러내지 않게 별표는 늘 셋)
pub fn mask_email(s: &str) -> Option<String> {
    let s = http::clean_text(s, 120)?;
    let (local, domain) = s.rsplit_once('@')?;
    if local.is_empty() || domain.is_empty() || !domain.contains('.') {
        return None;
    }
    let n = local.chars().count();
    let shown: String = local.chars().take(if n <= 2 { 1 } else { 2 }).collect();
    Some(format!("{shown}***@{domain}"))
}

/// 요금제 이름 — 소문자·숫자·`_` 32자까지만(화면이 이름표로 바꾼다)
pub fn clean_plan(p: &str) -> Option<String> {
    let p = p.trim().to_ascii_lowercase();
    (!p.is_empty() && p.len() <= 32 && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')).then_some(p)
}

/// 진단 기록 — 데이터 폴더 `relay.log`(본인만 읽기)에 "로그인 …" 한 줄. **값은 적지 않는다**(상태·오류 코드·저장 위치 종류만)
pub(crate) fn diag(line: &str) {
    #[cfg(test)]
    tests::capture_diag(line);
    #[cfg(not(test))]
    crate::relay::client::diag(&format!("로그인 {line}"));
}

pub struct Login {
    deps: Deps,
    inner: Mutex<Inner>,
    /// 저장소·서버 회전을 줄 세우는 단일 비행
    gate: Mutex<()>,
    emitted: Mutex<Option<LoginState>>,
    emit: RwLock<Option<Box<dyn Fn(&LoginState) + Send + Sync>>>,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Login({:?})", self.lock())
    }
}

impl Login {
    pub fn new(deps: Deps) -> Arc<Login> {
        Arc::new(Login {
            deps,
            inner: Mutex::new(Inner {
                phase: Phase::Out(None),
                server: None,
                session: None,
                offline: false,
                fails: 0,
                next_try: 0,
                odd_fails: 0,
                odd_since: 0,
                stuck: false,
                link_mismatch: false,
                cancel: None,
            }),
            gate: Mutex::new(()),
            emitted: Mutex::new(None),
            emit: RwLock::new(None),
        })
    }

    pub fn set_emit(&self, f: Box<dyn Fn(&LoginState) + Send + Sync>) {
        if let Ok(mut e) = self.emit.write() {
            *e = Some(f);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> i64 {
        (self.deps.now)()
    }

    pub fn state(&self) -> LoginState {
        view(&self.lock())
    }

    /// 바뀌었으면 화면에 알린다
    fn publish(&self) {
        let s = self.state();
        let mut last = self.emitted.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&s) {
            return;
        }
        *last = Some(s.clone());
        drop(last);
        if let Ok(e) = self.emit.read() {
            if let Some(f) = e.as_ref() {
                f(&s);
            }
        }
    }

    fn set_phase(&self, p: Phase) {
        self.lock().phase = p;
        self.publish();
    }

    /// 서버 설정이 바뀌었나(개발 빌드) — 로그인 중이면 바꾸지 않는다
    fn server_changed(&self) -> bool {
        let s = (self.deps.server_of)();
        let i = self.lock();
        i.cancel.is_none() && i.server.as_deref() != Some(s.as_str())
    }

    /// 앱이 켤 때(그리고 서버 설정이 바뀌었을 때) — 저장된 refresh 가 있으면 조용히 갱신해 로그인 상태로. **없으면 아무 데도 연결하지 않는다**
    pub fn restore(&self) {
        let server = (self.deps.server_of)();
        {
            let mut i = self.lock();
            if i.cancel.is_some() {
                return;
            }
            i.server = Some(server.clone());
            i.session = None;
            reset_retry(&mut i);
            i.phase = Phase::Signing { silent: true, until_ms: None };
        }
        self.publish();
        let g = self.gate();
        match self.deps.store.load(&server) {
            Ok(None) => {
                // 로그아웃 표식이 가리키던 값은 이미 없다
                self.deps.store.clear_logout(&server);
                self.set_phase(Phase::Out(None));
            }
            Err(e) => {
                diag(&format!("저장된 로그인을 읽지 못함({})", store::err_label(&e)));
                self.set_phase(Phase::Err("STORE_READ".into()));
            }
            Ok(Some((rt, _))) if self.deps.store.logout_marks(&server).contains(&store::fingerprint(&rt)) => {
                // 지난 실행의 로그아웃이 저장 값을 다 지우지 못했다 — 되살리지 않고 서버 폐기·지우기를 다시 한다
                diag("끝나지 않은 로그아웃 — 되살리지 않고 다시 지움");
                let reason = self.revoke_stored(&server, &rt);
                drop(rt);
                let p = self.finish_delete(&server, reason);
                self.set_phase(p);
            }
            Ok(Some((rt, kind))) => {
                // 표식이 있어도 지금 값을 가리키지 않으면(그 뒤 다시 로그인함) 지난 일이다
                self.deps.store.clear_logout(&server);
                {
                    let mut i = self.lock();
                    i.session = Some(Session {
                        server,
                        refresh: rt,
                        access: None,
                        access_until: 0,
                        refresh_due: 0,
                        plan: None,
                        account: AccountView::default(),
                        store: kind,
                        refreshed_at: 0,
                        profile_tried: false,
                        unsaved_from: None,
                        acct: None,
                    });
                    i.phase = Phase::In;
                }
                if self.refresh_locked(true).is_ok() {
                    self.fill_profile();
                }
                drop(g);
                self.check_link();
                self.publish();
            }
        }
    }

    /// 저장 값 지우기의 끝 — 되면 로그아웃 표식도 지우고 로그아웃 상태, 못 지우면 `STORE_DELETE`(표식은 남는다 — 되살리지 않는다)
    fn finish_delete(&self, server: &str, reason: &str) -> Phase {
        debug_assert!(OUT_REASONS.contains(&reason));
        self.deps.store.forget_name(server);
        match self.deps.store.delete(server) {
            Ok(()) => {
                self.deps.store.clear_logout(server);
                diag(&format!("로그아웃({reason})"));
                Phase::Out(Some(reason.into()))
            }
            Err(e) => {
                diag(&format!("로그아웃 — 저장된 로그인을 지우지 못함({}) — 표식을 남기고 다시 시도", store::err_label(&e)));
                Phase::Err("STORE_DELETE".into())
            }
        }
    }

    /// 메모리에 로그인이 없을 때(지우기 다시 시도 · 다음 실행) 저장된 refresh 의 로그인을 서버에서 끝낸다 — 회전해 받은 access 로 로그아웃을
    /// 부른다(회전한 새 값은 저장하지 않는다). 끝냈거나 갱신이 "이미 끝난 계열"로 답하면 `logged_out`, 알리지 못했으면 `logged_out_local`.
    /// 로그아웃 응답은 성공만 믿는다 — 방금 받은 access 의 401 은 계열이 끝났다는 뜻이 아니다([`stale_access`])
    fn revoke_stored(&self, server: &str, rt: &Secret) -> &'static str {
        let api = (self.deps.api_for)(server);
        match api.refresh(rt) {
            Ok(pair) => {
                let idem = crate::relay::hex(&crate::relay::random::<16>());
                match api.logout(&pair.access, &pair.refresh, &idem) {
                    Ok(()) => "logged_out",
                    Err(e) => {
                        diag(&format!("로그아웃을 서버에 알리지 못함({} {})", e.status, e.code));
                        "logged_out_local"
                    }
                }
            }
            Err(e) if ended(&e) => "logged_out",
            Err(e) => {
                diag(&format!("로그아웃 — 서버 폐기를 다시 하지 못함({} {})", e.status, e.code));
                "logged_out_local"
            }
        }
    }

    /// PC 연결 계정과 다른지 다시 본다(안내만) — 잠금 밖에서 부른다
    fn check_link(&self) {
        let Some((server, acct)) = ({
            let i = self.lock();
            i.session.as_ref().map(|s| (s.server.clone(), s.acct.clone()))
        }) else {
            self.lock().link_mismatch = false;
            return;
        };
        let linked = acct.as_ref().and_then(|_| (self.deps.link_acct)(&server));
        let mismatch = matches!((&acct, &linked), (Some(a), Some(b)) if a != b);
        let mut i = self.lock();
        if i.link_mismatch != mismatch {
            diag(if mismatch { "로그인 계정이 PC 연결 계정과 다름 — 안내" } else { "로그인 계정 안내 지움" });
        }
        i.link_mismatch = mismatch;
    }

    /// 지킴이(켜 있는 동안 [`TICK`] 마다) — 서버 설정이 바뀌었으면 다시 읽고, 갱신할 때가 됐으면 갱신
    pub fn tick(&self) {
        if self.server_changed() {
            self.restore();
            return;
        }
        let now = self.now();
        let due = {
            let i = self.lock();
            match (&i.phase, &i.session) {
                (Phase::In, Some(s)) => (s.access.is_none() || now >= s.refresh_due) && now >= i.next_try,
                _ => false,
            }
        };
        if due {
            let _g = self.gate();
            if self.refresh_locked(false).is_ok() {
                self.fill_profile();
            }
        }
        // PC 연결을 새로 하거나 끊었을 수 있다(메모리 값 하나 읽기)
        self.check_link();
        self.publish();
    }

    /// 브라우저 로그인 시작 — 서버 기능 확인 → 루프백 → PKCE → 브라우저 열기. 그 뒤 기다림은 [`Login::finish`]
    pub fn begin(&self, open: &dyn Fn(&str) -> Result<(), String>) -> Result<Attempt, LoginState> {
        if self.server_changed() {
            self.restore();
        }
        let server = (self.deps.server_of)();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut i = self.lock();
            if matches!(i.phase, Phase::Signing { .. } | Phase::In) {
                return Err(view(&i));
            }
            i.cancel = Some(cancel.clone());
            i.server = Some(server.clone());
            i.phase = Phase::Signing { silent: false, until_ms: None };
        }
        self.publish();
        let api = (self.deps.api_for)(&server);
        if let Err(e) = api.probe() {
            diag(&format!("로그인 기능 확인 실패({} {})", e.status, e.code));
            return Err(self.end_attempt(&cancel, if e.status == 404 { Phase::Unavailable } else { Phase::Err(err_code(&e)) }));
        }
        let rx = match Receiver::bind() {
            Ok(r) => r,
            Err(_) => return Err(self.end_attempt(&cancel, Phase::Err("LOOPBACK".into()))),
        };
        let pkce = new_pkce();
        let web = api.web_base();
        let url = zeroize::Zeroizing::new(login_url(&web, &pkce, rx.port, platform()));
        if cancel.load(Ordering::SeqCst) {
            return Err(self.end_attempt(&cancel, Phase::Out(None)));
        }
        if open(url.as_str()).is_err() {
            return Err(self.end_attempt(&cancel, Phase::Err("BROWSER".into())));
        }
        let until_ms = self.now() * 1000 + LOGIN_WAIT.as_millis() as i64;
        {
            let mut i = self.lock();
            if matches!(i.phase, Phase::Signing { silent: false, .. }) {
                i.phase = Phase::Signing { silent: false, until_ms: Some(until_ms) };
            }
        }
        self.publish();
        Ok(Attempt { server, api, rx, pkce, until: Instant::now() + LOGIN_WAIT, cancel, origins: vec![web] })
    }

    /// 이 시도가 지금 것이면 끝내고 단계를 바꾼다
    fn end_attempt(&self, cancel: &Arc<AtomicBool>, p: Phase) -> LoginState {
        {
            let mut i = self.lock();
            if i.cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, cancel)) {
                i.cancel = None;
                i.phase = p;
            }
        }
        self.publish();
        self.state()
    }

    /// 시작한 시도를 스레드에 넘기지 못했을 때
    pub fn abort(&self, a: Attempt) -> LoginState {
        self.end_attempt(&a.cancel, Phase::Err("BUSY".into()))
    }

    /// 브라우저에서 돌아오기를 기다려 코드를 교환하고, refresh 를 저장한 **뒤에** 로그인 상태로
    pub fn finish(&self, a: Attempt) -> LoginState {
        let Attempt { server, api, rx, pkce, until, cancel, origins } = a;
        let got = rx.wait(&Expect { state: &pkce.state, origins: &origins }, until, &cancel);
        let code = match got {
            Ok(c) => c,
            Err(WaitErr::Cancelled) => return self.end_attempt(&cancel, Phase::Out(None)),
            Err(WaitErr::Timeout) => return self.end_attempt(&cancel, Phase::Err("TIMEOUT".into())),
        };
        let res = api.exchange(&code, &pkce.verifier);
        drop(code);
        drop(pkce);
        let ex = match res {
            Ok(x) => x,
            Err(e) => {
                diag(&format!("코드 교환 실패({} {})", e.status, e.code));
                return self.end_attempt(&cancel, if e.status == 404 { Phase::Unavailable } else { Phase::Err(err_code(&e)) });
            }
        };
        let g = self.gate();
        // 새 로그인은 늘 OS 보안 저장소 먼저(파일 모드였어도)
        let kind = match self.deps.store.save(&server, &ex.tokens.refresh, true) {
            Ok(k) => {
                // 같은 칸을 새 값으로 덮었다 — 지우지 못했던 지난 로그아웃의 표식은 끝난 일
                self.deps.store.clear_logout(&server);
                k
            }
            Err(e) => {
                diag(&format!("로그인을 저장하지 못함({}) — 이번 실행 동안만", store::err_label(&e)));
                StoreKind::Memory
            }
        };
        let now = self.now();
        let c = claims(&ex.tokens.access);
        let (until, due) = timing(now, &c);
        let acct = c.sub.as_deref().map(acct_of);
        // 다시 켰을 때 쓸 이름(서버의 `/me/profile` 은 이 이름을 주지 않는다) — 계정 표지와 함께. 이름·표지가 없거나 로그인을 저장하지
        // 못했으면(다시 켜면 로그아웃 상태) 지난 것을 지운다
        match &acct {
            Some(a) if kind != StoreKind::Memory => self.deps.store.cache_name(&server, a, ex.name.as_deref()),
            _ => self.deps.store.forget_name(&server),
        }
        let session = Session {
            server: server.clone(),
            refresh: ex.tokens.refresh,
            access: Some(ex.tokens.access),
            access_until: until,
            refresh_due: due,
            plan: c.plan.or(ex.plan),
            account: AccountView { name: ex.name, email: ex.email },
            store: kind,
            refreshed_at: now,
            profile_tried: true,
            unsaved_from: None,
            acct,
        };
        {
            let mut i = self.lock();
            if i.cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
                i.cancel = None;
            }
            i.server = Some(server);
            i.session = Some(session);
            i.phase = Phase::In;
            reset_retry(&mut i);
        }
        drop(g);
        diag(&format!("로그인함(저장 {kind:?})"));
        self.check_link();
        self.publish();
        self.state()
    }

    /// 진행 중인 브라우저 로그인 취소(루프백을 곧바로 닫는다)
    pub fn cancel(&self) -> LoginState {
        let c = self.lock().cancel.clone();
        if let Some(c) = c {
            c.store(true, Ordering::SeqCst);
        }
        self.state()
    }

    /// 지금 갱신(사용자가 누름) — 유예 창 안이면 그대로
    pub fn refresh_now(&self) -> LoginState {
        if self.server_changed() {
            self.restore();
            return self.state();
        }
        {
            let _g = self.gate();
            if self.refresh_locked(true).is_ok() {
                self.fill_profile();
            }
        }
        self.check_link();
        self.publish();
        self.state()
    }

    /// 지금 메모리의 가장 최근 access(곧 끝나면 먼저 갱신). 로그인 안 했거나 서버에 닿지 못해 끝났으면 None.
    /// **만료 전이어도 서버가 이미 죽였을 수 있다**(다른 인스턴스의 갱신 — 서버는 갱신 즉시 이전 access 를 401 로) — 서버 호출은 401 을
    /// 받으면 한 번 갱신해 다시 하는 [`Login::with_access`] 로 한다
    pub fn access_token(&self) -> Option<Secret> {
        let _g = self.gate();
        let now = self.now();
        {
            let i = self.lock();
            let s = i.session.as_ref()?;
            if s.access.is_some() && now < s.refresh_due {
                return s.access.clone();
            }
        }
        let _ = self.refresh_locked(false);
        self.publish();
        let i = self.lock();
        let s = i.session.as_ref()?;
        if now < s.access_until {
            s.access.clone()
        } else {
            None
        }
    }

    /// 서버 호출 한 번 — 가장 최근 access 로 `call` 을 부르고, 401 `UNAUTHENTICATED` 를 받으면 **한 번** 갱신해(단일 비행 · `login.lock` 아래
    /// 저장소 다시 읽기) 같은 요청을 1회 다시 한다. 서버는 로그인을 갱신하는 순간 이전 access 를 만료 전이어도 401 로 만든다(이 프로세스의
    /// 지킴이든 다른 인스턴스든). 폐기된 계열의 access 도 같은 401 이라, 로그인을 끝낼지는 갱신 응답이 정한다(`SESSION_REVOKED` → 로그아웃
    /// 상태 · [`AccessErr::SignedOut`]). 다시 한 요청도 401 이면 그 요청의 오류([`AccessErr::Unauthorized`] — 로그인은 유지).
    /// 웹뷰 셸의 web-handoff(`embed::handoff`)가 쓴다(다음: 알림 폴링). `call` 은 잠금 밖에서 불린다(오래 걸려도 된다)
    pub fn with_access<T>(&self, call: impl Fn(&Secret) -> Result<T, ApiErr>) -> Result<T, AccessErr> {
        let token = self.access_token().ok_or_else(|| self.no_access())?;
        match call(&token) {
            Err(e) if stale_access(&e) => {}
            r => return r.map_err(AccessErr::Api),
        }
        let fresh = self.renew_after_401(&token)?;
        match call(&fresh) {
            Err(e) if stale_access(&e) => {
                diag("갱신한 access 로도 401 — 그 요청은 오류(로그인 유지)");
                Err(AccessErr::Unauthorized)
            }
            r => r.map_err(AccessErr::Api),
        }
    }

    /// 지금 로그인한 서버와 그 서버의 API — 로그인 상태가 아니면 None(서버를 부르지 않는다). 웹뷰 셸이 [`Login::with_access`] 와 함께 쓴다
    pub fn signed_in_api(&self) -> Option<(String, Arc<dyn AuthApi>)> {
        let server = {
            let i = self.lock();
            match (&i.phase, &i.session) {
                (Phase::In, Some(s)) => s.server.clone(),
                _ => return None,
            }
        };
        let api = (self.deps.api_for)(&server);
        Some((server, api))
    }

    /// access 를 못 줄 때의 까닭
    fn no_access(&self) -> AccessErr {
        let i = self.lock();
        match (&i.phase, &i.session) {
            (Phase::In, Some(_)) => AccessErr::Offline,
            _ => AccessErr::SignedOut,
        }
    }

    /// `stale` 로 부른 요청이 401 — 새 access 를 받는다. 기다리는 동안 다른 호출이 이미 갱신했으면 그 값을(단일 비행), 아니면 그 access 를
    /// 버리고(서버가 죽인 값 — 유예 창 검사 없이) `login.lock` 아래에서 저장소를 다시 읽어 회전한다(다른 인스턴스가 회전했으면 그 값으로 —
    /// 옛 값을 내 재사용으로 걸리지 않는다). 지킴이의 회전과 같은 길이라 저장소·표식·오류 처리가 같다
    fn renew_after_401(&self, stale: &Secret) -> Result<Secret, AccessErr> {
        let _g = self.gate();
        let now = self.now();
        {
            let mut i = self.lock();
            let Some(s) = i.session.as_mut() else { return Err(AccessErr::SignedOut) };
            match &s.access {
                Some(a) if !a.ct_eq(stale) && now < s.access_until => return Ok(a.clone()),
                _ => s.access = None,
            }
        }
        diag("요청이 401 — 저장소를 다시 읽어 한 번 갱신");
        let r = self.rotate(true, true);
        self.publish();
        match r {
            Ok(()) => {
                let i = self.lock();
                i.session.as_ref().and_then(|s| s.access.clone().filter(|_| self.now() < s.access_until)).ok_or(AccessErr::Offline)
            }
            Err(Out::Gone) | Err(Out::NoSession) => Err(AccessErr::SignedOut),
            Err(Out::Backoff) | Err(Out::Transient) => Err(AccessErr::Offline),
        }
    }

    /// 회전 — `gate` 를 쥔 채로 부른다
    fn refresh_locked(&self, force: bool) -> Result<(), Out> {
        self.rotate(force, true)
    }

    /// 회전 본체. `honor_marks` = 로그아웃 표식이 가리키는 값이면 회전하지 않고 로그아웃으로(다른 인스턴스·지난 실행의 로그아웃).
    /// 이 프로세스가 로그아웃하며 먼저 갱신할 때만 끈다
    fn rotate(&self, force: bool, honor_marks: bool) -> Result<(), Out> {
        let now = self.now();
        let (server, have_access, due, refreshed_at, mem_rt, mem_kind, unsaved) = {
            let i = self.lock();
            let Some(s) = i.session.as_ref() else { return Err(Out::NoSession) };
            if !force && now < i.next_try {
                return Err(Out::Backoff);
            }
            (
                s.server.clone(),
                s.access.is_some() && now < s.access_until,
                s.refresh_due,
                s.refreshed_at,
                s.refresh.clone(),
                s.store,
                s.unsaved_from.clone(),
            )
        };
        if have_access && !force && now < due {
            return Ok(());
        }
        if have_access && now - refreshed_at < GRACE {
            return Ok(()); // 유예 창 안 — 방금 회전한 값을 다시 내지 않는다
        }
        crate::paths::ensure_private_dir(&self.deps.dir);
        let _file_lock = match crate::relay::account::CredFileLock::acquire_with(&self.deps.dir.join(LOCK_FILE), LOCK_WAIT, |f| f.try_lock()) {
            Ok(l) => Some(l),
            Err(e) if e.is("LOCKED") => {
                diag("다른 Conoti AI 가 갱신 잠금을 오래 쥠 — 나중에 다시");
                self.transient(now, None);
                return Err(Out::Transient);
            }
            Err(_) => None, // 잠금 파일을 못 씀 — 프로세스 안 단일 비행만으로
        };
        // 잠금 안에서 저장소의 지금 값을 다시 읽는다 — 다른 인스턴스가 이미 회전했으면 그 값으로
        let loaded = self.deps.store.load(&server);
        if honor_marks {
            let marks = self.deps.store.logout_marks(&server);
            let marked = |v: &Secret| marks.contains(&store::fingerprint(v));
            if !marks.is_empty() && (marked(&mem_rt) || matches!(&loaded, Ok(Some((v, _))) if marked(v))) {
                // 다른 인스턴스(또는 지난 실행)가 이 로그인을 로그아웃하다 저장 값을 다 지우지 못했다 — 되살리지 않는다
                diag("로그아웃 표식이 이 로그인을 가리킴 — 다른 곳에서 로그아웃");
                let mut i = self.lock();
                i.session = None;
                reset_retry(&mut i);
                i.phase = Phase::Out(Some("logged_out".into()));
                return Err(Out::Gone);
            }
        }
        let rt = match loaded {
            Ok(Some((v, _))) if v.ct_eq(&mem_rt) => v,
            Ok(Some((v, _))) if unsaved.as_ref().is_some_and(|u| u.ct_eq(&v)) => {
                // 회전한 값을 저장하지 못해 남은 내 이전 세대 — 다른 인스턴스의 회전값이 아니다. 그 값을 내면 서버가 재사용으로 본다
                diag("저장소에 저장하지 못한 이전 세대가 남아 있음 — 메모리의 최신 값을 씀");
                mem_rt
            }
            Ok(Some((v, kind))) => {
                diag("저장소의 refresh 가 바뀌어 있음 — 다른 인스턴스가 회전한 값을 씀");
                let mut i = self.lock();
                if let Some(s) = i.session.as_mut() {
                    s.refresh = v.clone();
                    s.store = kind;
                    s.unsaved_from = None;
                }
                v
            }
            Ok(None) if mem_kind != StoreKind::Memory => {
                // 저장소가 비었다 — 다른 인스턴스가 로그아웃했다
                diag("저장소에 로그인이 없음 — 다른 곳에서 로그아웃");
                let mut i = self.lock();
                i.session = None;
                i.phase = Phase::Out(Some("logged_out".into()));
                return Err(Out::Gone);
            }
            Ok(None) => mem_rt,
            Err(e) => {
                diag(&format!("저장소를 읽지 못함({}) — 메모리 값으로", store::err_label(&e)));
                mem_rt
            }
        };
        let api = (self.deps.api_for)(&server);
        match api.refresh(&rt) {
            Ok(pair) => {
                // 새 refresh 를 먼저 저장한다 — 실패하면 메모리에만(그래도 이번 실행 동안은 쓴다)
                let (kind, unsaved_from) = match self.deps.store.save(&server, &pair.refresh, false) {
                    Ok(k) => (k, None),
                    Err(e) => {
                        // 저장소에는 방금 낸 옛 값(rt)이 남는다. 다시 켜서 그 값을 내면 30초 유예가 지나 서버가 재사용(보안 로그아웃)으로
                        // 본다 — 지워서 "앱을 끄면 다시 로그인"이 되게 하고, 못 지우면 이 프로세스가 그 값을 내 이전 세대로 기억한다
                        diag(&format!("회전한 refresh 를 저장하지 못함({}) — 저장소의 옛 값을 지우고 이번 실행 동안만", store::err_label(&e)));
                        let left = match self.deps.store.delete(&server) {
                            Ok(()) => None,
                            Err(e) => {
                                diag(&format!("저장소의 옛 refresh 를 지우지 못함({}) — 이전 세대로 기억", store::err_label(&e)));
                                Some(unsaved.unwrap_or_else(|| rt.clone()))
                            }
                        };
                        (StoreKind::Memory, left)
                    }
                };
                let now2 = self.now();
                let c = claims(&pair.access);
                let (until, due) = timing(now2, &c);
                let mut i = self.lock();
                if let Some(s) = i.session.as_mut() {
                    s.refresh = pair.refresh;
                    s.access = Some(pair.access);
                    s.access_until = until;
                    s.refresh_due = due;
                    if c.plan.is_some() {
                        s.plan = c.plan;
                    }
                    if let Some(sub) = c.sub.as_deref() {
                        s.acct = Some(acct_of(sub));
                    }
                    s.store = kind;
                    s.refreshed_at = now2;
                    s.unsaved_from = unsaved_from;
                }
                reset_retry(&mut i);
                if matches!(i.phase, Phase::Signing { silent: true, .. }) {
                    i.phase = Phase::In;
                }
                Ok(())
            }
            Err(e) => {
                diag(&format!("갱신 실패({} {})", e.status, e.code));
                match classify(&e) {
                    Fail::Revoked => self.wipe(&server, "revoked"),
                    Fail::Reused => self.wipe(&server, "reused"),
                    Fail::Expired => self.wipe(&server, "expired"),
                    Fail::Odd => {
                        // 계약 밖 — 서버가 로그인을 끝냈다는 뜻이 아니다. 로그인을 지우지 않고 다시 하고, 이어지면 안내만
                        self.transient(now, e.retry_after);
                        let mut i = self.lock();
                        if i.odd_fails == 0 {
                            i.odd_since = now;
                        }
                        i.odd_fails = i.odd_fails.saturating_add(1);
                        let stuck = i.odd_fails >= ODD_NOTICE || now - i.odd_since >= ODD_NOTICE_SECS;
                        if stuck && !i.stuck {
                            diag("갱신에 계약 밖 응답이 이어짐 — 안내만(로그인 유지)");
                        }
                        i.stuck = stuck;
                        Err(Out::Transient)
                    }
                    Fail::Transient => {
                        self.transient(now, e.retry_after);
                        Err(Out::Transient)
                    }
                }
            }
        }
    }

    /// 망 오류·계약 밖 응답 — 로그인은 유지하고 흔든 백오프 뒤 다시
    fn transient(&self, now: i64, retry_after: Option<u64>) {
        let mut i = self.lock();
        i.fails = i.fails.saturating_add(1);
        let base = retry_after.map(|s| s as i64).unwrap_or(BACKOFF[(i.fails as usize - 1).min(BACKOFF.len() - 1)]).clamp(1, 3600);
        let wait = jitter_by(Duration::from_secs(base as u64), JITTER_PCT, self.deps.dice.as_ref());
        i.next_try = now + wait.as_secs().max(1) as i64;
        i.offline = true;
    }

    /// 서버가 끝낸 로그인 — 로컬 저장소·메모리를 지우고 로그아웃 상태로(다시 시도하지 않는다)
    fn wipe(&self, server: &str, reason: &str) -> Result<(), Out> {
        debug_assert!(OUT_REASONS.contains(&reason));
        self.deps.store.forget_name(server);
        if let Err(e) = self.deps.store.delete(server) {
            diag(&format!("끝난 로그인을 지우지 못함({})", store::err_label(&e)));
        }
        let mut i = self.lock();
        i.session = None;
        reset_retry(&mut i);
        i.phase = Phase::Out(Some(reason.into()));
        Err(Out::Gone)
    }

    /// 다시 켰을 때 화면에 보일 이메일·이름(한 번만, 실패해도 그대로) — `gate` 를 쥔 채로. 이름은 서버의 닉네임이 우선, 없으면(서버는
    /// `display_name` 을 주지 않고 새 계정은 닉네임도 비어 있다) 로그인 때 남긴 이름(같은 계정 표지일 때만), 그것도 없으면 이름 없이 가린
    /// 이메일만(화면이 이메일을 이름 자리에 보인다)
    fn fill_profile(&self) {
        let (server, access, acct) = {
            let mut i = self.lock();
            let Some(s) = i.session.as_mut() else { return };
            if s.profile_tried {
                return;
            }
            let Some(a) = s.access.clone() else { return };
            s.profile_tried = true;
            (s.server.clone(), a, s.acct.clone())
        };
        let cached = || acct.as_deref().and_then(|a| self.deps.store.cached_name(&server, a));
        match (self.deps.api_for)(&server).profile(&access) {
            Ok(p) => {
                let name = p.name.or_else(cached);
                let mut i = self.lock();
                if let Some(s) = i.session.as_mut() {
                    s.account = AccountView { name, email: p.email };
                }
            }
            Err(e) => {
                diag(&format!("계정 표시 정보를 받지 못함({} {})", e.status, e.code));
                let name = cached();
                let mut i = self.lock();
                if let Some(s) = i.session.as_mut() {
                    if s.account.name.is_none() {
                        s.account.name = name;
                    }
                }
            }
        }
    }

    /// 지금 메모리·저장소의 refresh 를 "로그아웃 진행 중"으로 표시한다(지우기가 실패해도 되살리지 않게 — 지우기 전에)
    fn mark_logout(&self, server: &str) -> Option<Secret> {
        let mem = self.lock().session.as_ref().map(|s| s.refresh.clone());
        let stored = match self.deps.store.load(server) {
            Ok(v) => v.map(|(v, _)| v),
            Err(e) => {
                diag(&format!("로그아웃 — 저장된 로그인을 읽지 못함({})", store::err_label(&e)));
                None
            }
        };
        let vals: Vec<&Secret> = [mem.as_ref(), stored.as_ref()].into_iter().flatten().collect();
        if !vals.is_empty() {
            if let Err(e) = self.deps.store.mark_logout(server, &vals) {
                diag(&format!("로그아웃 표식을 남기지 못함({})", store::err_label(&e)));
            }
        }
        stored
    }

    /// 갱신이 로그인을 끝냈을 때(`Out::Gone` — 로컬은 지워졌다) 로그아웃의 이유 — 갱신이 `SESSION_REVOKED`·`REFRESH_TOKEN_REUSED` 로 답했으면
    /// 서버에서 이미 끝난 로그인(`logged_out`). 그 밖(갱신의 401 `UNAUTHENTICATED` · 다른 인스턴스가 저장소를 비움)은 서버의 그 계열이 끝났는지
    /// 모른다(`logged_out_local`)
    fn gone_reason(&self) -> &'static str {
        match &self.lock().phase {
            Phase::Out(Some(r)) if r == "revoked" || r == "reused" => "logged_out",
            _ => "logged_out_local",
        }
    }

    /// 메모리 로그인의 서버 로그아웃(`gate` 를 쥔 채로) — 메모리에 access 가 없으면 None(이유를 바꾸지 않는다). 401 `UNAUTHENTICATED` 면
    /// 메모리의 access 가 이미 죽은 것이다(다른 인스턴스가 회전 — 서버는 회전 즉시 이전 access 를 401 로 — 또는 계열 폐기). 그때는
    /// `login.lock` 아래에서 저장소의 최신 refresh 로 **한 번** 갱신하고 새 access 로 다시 로그아웃한다(갱신 응답이 가른다 — 끝난 계열이면 로컬은
    /// 이미 지워졌다). 401 을 "서버에서 이미 끝남"으로 보면 다른 인스턴스가 회전한 계열이 서버에 그대로 남는다(실서버 재현)
    fn tell_logout(&self, server: &str) -> Option<&'static str> {
        let api = (self.deps.api_for)(server);
        for round in 0..2 {
            let (access, rt) = {
                let i = self.lock();
                i.session.as_ref().and_then(|s| Some((s.access.clone()?, s.refresh.clone())))
            }?;
            let idem = crate::relay::hex(&crate::relay::random::<16>());
            match api.logout(&access, &rt, &idem) {
                Ok(()) => return Some("logged_out"),
                Err(e) if round == 0 && stale_access(&e) => {
                    diag("로그아웃 — access 가 서버에서 이미 무효(401) — 저장소의 최신 refresh 로 갱신해 다시");
                    if let Some(s) = self.lock().session.as_mut() {
                        s.access = None; // 죽은 값 — 유예 창 검사 없이 회전하게
                    }
                    match self.rotate(true, false) {
                        Ok(()) => {
                            // 회전한 새 값도 표식에(지우기 전에 꺼져도 되살리지 않게)
                            self.mark_logout(server);
                        }
                        Err(Out::Gone) => return Some(self.gone_reason()),
                        Err(_) => return Some("logged_out_local"),
                    }
                }
                Err(e) => {
                    // 앞단의 401·403 처럼 계약의 코드가 아닌 답 · 다시 한 로그아웃의 실패 — 서버가 끝냈는지 모른다
                    diag(&format!("로그아웃을 서버에 알리지 못함({} {})", e.status, e.code));
                    return Some("logged_out_local");
                }
            }
        }
        Some("logged_out_local")
    }

    /// 로그아웃 — 표식을 남기고, 서버에 알리고(되면), 이 PC 의 로그인을 지운다. 지우지 못하면 `STORE_DELETE` — 표식이 남아 다음 실행·다른
    /// 인스턴스가 되살리지 않고, 다시 누르면(메모리에 로그인이 없어도) 저장된 값으로 서버 폐기와 지우기를 다시 한다
    pub fn logout(&self) -> LoginState {
        let c = self.lock().cancel.clone();
        if let Some(c) = c {
            c.store(true, Ordering::SeqCst);
        }
        let _g = self.gate();
        let server = self.lock().server.clone().unwrap_or_else(|| (self.deps.server_of)());
        let has = self.lock().session.is_some();
        let stored = self.mark_logout(&server);
        let mut reason = "logged_out";
        if has {
            let now = self.now();
            let need = {
                let i = self.lock();
                i.session.as_ref().is_some_and(|s| s.access.is_none() || now + 60 >= s.access_until)
            };
            if need {
                // 만료된 access 로는 서버가 401 — 먼저 갱신(이 로그아웃의 표식은 보지 않는다). 서버가 이미 끝낸 로그인이면 로컬은 지워졌다
                reason = match self.rotate(true, false) {
                    Ok(()) => {
                        // 회전한 새 값도 표식에(지우기 전에 꺼져도 되살리지 않게)
                        self.mark_logout(&server);
                        "logged_out"
                    }
                    Err(Out::Gone) => self.gone_reason(),
                    Err(Out::NoSession) => "logged_out",
                    Err(_) => "logged_out_local",
                };
            }
            if let Some(r) = self.tell_logout(&server) {
                reason = r;
            }
        } else if let Some(rt) = stored {
            // 지난 로그아웃이 저장 값을 지우지 못했다(다시 시도) — 그 값의 서버 폐기부터 다시
            reason = self.revoke_stored(&server, &rt);
        }
        let p = self.finish_delete(&server, reason);
        {
            let mut i = self.lock();
            i.session = None;
            reset_retry(&mut i);
            i.link_mismatch = false;
            i.phase = p;
        }
        self.publish();
        self.state()
    }
}

/// 다시 시도 상태를 처음으로(로그인·되살리기·로그아웃·끝난 로그인)
fn reset_retry(i: &mut Inner) {
    i.offline = false;
    i.fails = 0;
    i.next_try = 0;
    i.odd_fails = 0;
    i.odd_since = 0;
    i.stuck = false;
}

fn view(i: &Inner) -> LoginState {
    match &i.phase {
        Phase::Out(r) => LoginState::SignedOut { reason: r.clone() },
        Phase::Signing { silent, until_ms } => LoginState::SigningIn { silent: *silent, until_ms: *until_ms },
        Phase::Err(c) => LoginState::Error { code: c.clone() },
        Phase::Unavailable => LoginState::Unavailable,
        Phase::In => match &i.session {
            Some(s) => LoginState::SignedIn {
                account: s.account.clone(),
                plan: s.plan.clone(),
                expires: s.access.as_ref().map(|_| crate::time::iso_from_ms(s.access_until.saturating_mul(1000))),
                store_location: s.store,
                offline: i.offline,
                refresh_stuck: i.stuck,
                link_mismatch: i.link_mismatch,
            },
            None => LoginState::SignedOut { reason: None },
        },
    }
}

// ── 앱에 걸기 ────────────────────────────────────────────────────────────────

/// 앱이 켤 때 — 상태를 Tauri 에 맡기고, 저장된 로그인을 조용히 되살린 뒤 지킴이를 돌린다(모두 배경 스레드 — 화면을 막지 않는다)
pub fn spawn(app: &tauri::AppHandle) -> Arc<Login> {
    use tauri::{Emitter, Manager};
    let mut deps = Deps::production();
    // 계정 일치 안내 — PC 연결이 메모리에 가진 계정 표지만(같은 서버일 때). 파일·DB 를 읽지 않는다
    let la = app.clone();
    deps.link_acct = Box::new(move |server: &str| {
        let f = la.try_state::<Arc<crate::relay::Shared>>()?.account()?.file()?;
        (f.server == server).then_some(f.acct)
    });
    let login = Login::new(deps);
    let h = app.clone();
    login.set_emit(Box::new(move |s: &LoginState| {
        let _ = h.emit(EVENT, s);
        // 웹뷰 셸 — 로그아웃·끝난 로그인이면 코노티 창을 닫는다(서버는 부모 계열을 끝내며 웹뷰 자식도 함께 끝낸다)
        crate::embed::on_login(&h, s);
    }));
    app.manage(login.clone());
    let l = login.clone();
    let _ = std::thread::Builder::new().name("login".into()).spawn(move || {
        l.restore();
        loop {
            std::thread::sleep(TICK);
            l.tick();
        }
    });
    login
}

type St<'a> = tauri::State<'a, Arc<Login>>;

#[tauri::command]
pub fn login_state(login: St) -> LoginState {
    login.state()
}

/// 브라우저 로그인 시작 — 곧바로 돌아오고(브라우저를 연 상태), 끝나면 `login-state` 이벤트
#[tauri::command]
pub async fn login_start(app: tauri::AppHandle) -> Result<LoginState, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let login = app.state::<Arc<Login>>().inner().clone();
        let open = |url: &str| -> Result<(), String> {
            if !url.starts_with("https://") {
                return Err("scheme".into());
            }
            use tauri_plugin_opener::OpenerExt;
            app.opener().open_url(url, None::<&str>).map_err(|_| "open".to_string())
        };
        match login.begin(&open) {
            Ok(attempt) => {
                let slot = Arc::new(Mutex::new(Some(attempt)));
                let (l2, s2) = (login.clone(), slot.clone());
                let spawned = std::thread::Builder::new().name("login-wait".into()).spawn(move || {
                    if let Some(a) = s2.lock().ok().and_then(|mut g| g.take()) {
                        l2.finish(a);
                    }
                });
                if spawned.is_err() {
                    if let Some(a) = slot.lock().ok().and_then(|mut g| g.take()) {
                        return Ok(login.abort(a));
                    }
                }
                Ok(login.state())
            }
            Err(s) => Ok(s),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn login_cancel(login: St) -> LoginState {
    login.cancel()
}

#[tauri::command]
pub async fn logout(app: tauri::AppHandle) -> Result<LoginState, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Arc<Login>>().inner().clone().logout()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn login_refresh_now(app: tauri::AppHandle) -> Result<LoginState, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || app.state::<Arc<Login>>().inner().clone().refresh_now()).await.map_err(|e| e.to_string())
}
