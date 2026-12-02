//! 비밀 값(로그인 토큰·일회 코드·PKCE verifier) — 값이 화면·로그·`Debug` 출력·오류 문구로 새지 않게 감싼다.
//!
//! - `Debug` 는 값 대신 `<가림>` 만 찍는다. `Display`·`Serialize` 는 없다(실수로 이벤트·응답에 실을 수 없게).
//! - 놓을 때(drop) 메모리를 0 으로 지운다(`zeroize`). 복사본(`clone`)도 각자 지운다.
//! - 값을 꺼내는 길은 [`Secret::expose`] 하나 — 꺼내 쓰는 곳은 HTTP 본문·헤더 조립과 저장소 쓰기뿐이다.

use zeroize::Zeroizing;

pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(s: String) -> Secret {
        Secret(Zeroizing::new(s))
    }

    /// 값 — HTTP 본문·헤더·저장소에 넣을 때만 쓴다(로그·화면 금지)
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// 상수 시간 비교(길이가 다르면 곧바로 거짓 — 길이는 비밀이 아니다)
    pub fn ct_eq(&self, other: &Secret) -> bool {
        ct_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

impl Clone for Secret {
    fn clone(&self) -> Self {
        Secret::new(self.0.as_str().to_owned())
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<가림>)")
    }
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 서버가 준 refresh 토큰 꼴 — 공백·제어 문자 없는 인쇄 가능 ASCII, 16~1024자(Windows 자격 증명 2,560바이트 안)
pub fn valid_refresh(s: &str) -> bool {
    (16..=1024).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}

/// access 토큰(JWT) 꼴 — b64url 세 토막, 4 KiB 까지
pub fn valid_access(s: &str) -> bool {
    s.len() <= 4096
        && s.split('.').count() == 3
        && s.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}
