//! web-handoff — 데스크톱 로그인으로 웹뷰 전용 자식 세션을 받는다(`POST /v1/auth/web-handoff`, 계약 §7·5판).
//!
//! - 로그인 코어의 [`Login::with_access`] 로 부른다: 가장 최근 access 로 부르고, 401(`UNAUTHENTICATED` — 회전으로 죽은 access · 폐기된 계열,
//!   또는 계약 밖 `SESSION_REVOKED`)이면 **한 번** 갱신해(단일 비행·`login.lock` 아래 저장소 다시 읽기) 같은 요청을 1회 다시 한다. 로그인을
//!   끝낼지는 갱신 응답이 정한다(`SESSION_REVOKED`·`REFRESH_TOKEN_REUSED`·`UNAUTHENTICATED` → 로그아웃 상태 → [`HandoffErr::SignedOut`]).
//! - 404 는 "아직 열 수 없음"(`UNAVAILABLE` — 서버 스위치 꺼짐·옛 서버·데스크톱이 아닌 세션) · 429 `RATE_LIMITED`(부모당 분당 10회) ·
//!   5xx `SERVER` · 망 오류·갱신 못 함 `NET` · 그 밖 `HTTP`. 어떤 경우도 로그인을 지우지 않는다(그건 갱신 응답만).
//! - 받은 자식 토큰은 [`TokenPair`](값은 `Secret` — 로그·`Debug`·오류에 값이 없다)로 돌려주고, 부른 쪽이 주입 스크립트를 만든 즉시 버린다.
//!   디스크·키체인·로그에 쓰지 않는다.

use crate::account_login::http::{ApiErr, TokenPair};
use crate::account_login::{diag, AccessErr, Login};

use super::policy::Origin;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffErr {
    /// 로그인하지 않았거나 서버가 로그인을 끝냈다
    SignedOut,
    /// 그 밖 — 화면 오류 코드(`super::ERROR_CODES` 안)
    Code(&'static str),
}

impl HandoffErr {
    pub fn code(&self) -> &'static str {
        match self {
            HandoffErr::SignedOut => "SIGNED_OUT",
            HandoffErr::Code(c) => c,
        }
    }
}

fn code_of(e: &ApiErr) -> &'static str {
    match e.status {
        0 if e.is("NET") => "NET",
        404 => "UNAVAILABLE",
        429 => "RATE_LIMITED",
        s if s >= 500 => "SERVER",
        _ => "HTTP",
    }
}

/// 자식 세션 한 쌍과 그 서버의 웹 출처
pub fn request(login: &Login) -> Result<(Origin, TokenPair), HandoffErr> {
    let (server, api) = login.signed_in_api().ok_or(HandoffErr::SignedOut)?;
    let r = login.with_access(|a| api.web_handoff(a));
    let out = match r {
        Ok(pair) => Ok((Origin::for_server(&server), pair)),
        Err(AccessErr::SignedOut) => Err(HandoffErr::SignedOut),
        Err(AccessErr::Offline) => Err(HandoffErr::Code("NET")),
        Err(AccessErr::Unauthorized) => Err(HandoffErr::Code("HTTP")),
        Err(AccessErr::Api(e)) => Err(HandoffErr::Code(code_of(&e))),
    };
    match &out {
        Ok(_) => diag("웹뷰 자식 세션 받음"),
        Err(e) => diag(&format!("웹뷰 자식 세션 못 받음 {}", e.code())),
    }
    out
}
