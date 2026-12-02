//! 로그인 PKCE(S256)·state 와 브라우저로 여는 웹 데스크톱 로그인 주소.
//!
//! - verifier = b64url(OS 난수 32바이트) = 43자(RFC 7636 §4.1 의 43~128자 · 문자 집합 안). **PC 메모리에만** 있고, 화면·주소·로그에
//!   싣지 않는다 — 교환 요청 본문으로만 서버에 간다. 루프백을 다른 프로그램이 가로채 코드를 얻어도 verifier 없이는 교환할 수 없다.
//! - challenge(cc) = b64url(SHA-256(verifier)) = 43자 — 웹 `parseDesktopLogin` 의 `^[A-Za-z0-9_-]{43}$` 와 같다.
//! - state(st) = b64url(OS 난수 16바이트) = 22자 — 웹·서버의 `^[A-Za-z0-9_-]{1,128}$` 안. 루프백이 돌아온 요청과 상수 시간으로 대조한다.
//! - 주소 인자 이름·형식은 웹 데스크톱 로그인 화면과 같다: `cc`·`st`·`rp`(루프백 포트 4~5자리, 1024~65535)·`pf`(macos·windows·linux·other)·
//!   `want=session`. **PC 이름은 싣지 않는다**(주소는 브라우저 기록·웹 서버 기록에 남는다).

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::secret::Secret;
use crate::relay::permit::b64url;

/// 웹 데스크톱 로그인 화면(경로는 웹이 정한다)
pub const LOGIN_PAGE: &str = "/app/desktop-login";

pub struct Pkce {
    pub verifier: Secret,
    pub challenge: String,
    pub state: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // state 도 찍지 않는다(로그인 CSRF 방어 값)
        f.write_str("Pkce(<가림>)")
    }
}

pub fn challenge_of(verifier: &Secret) -> String {
    b64url(&Sha256::digest(verifier.expose().as_bytes()))
}

pub fn new_pkce() -> Pkce {
    let raw = Zeroizing::new(crate::relay::random::<32>());
    let verifier = Secret::new(b64url(&raw[..]));
    debug_assert!(valid_verifier(verifier.expose()));
    let challenge = challenge_of(&verifier);
    Pkce { verifier, challenge, state: b64url(&crate::relay::random::<16>()) }
}

/// RFC 7636 §4.1 — 43~128자, `[A-Za-z0-9-._~]`
pub fn valid_verifier(s: &str) -> bool {
    (43..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

pub fn is_b64url(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 이 PC 의 운영체제 — 웹·서버의 `platform` 값
pub fn platform() -> &'static str {
    crate::relay::account::platform()
}

/// 브라우저로 여는 웹 데스크톱 로그인 주소(`web` = `https://<서버>`)
pub fn login_url(web: &str, p: &Pkce, port: u16, platform: &str) -> String {
    format!("{web}{LOGIN_PAGE}?cc={}&st={}&rp={port}&pf={platform}&want=session", p.challenge, p.state)
}
