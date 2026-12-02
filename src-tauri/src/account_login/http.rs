//! 로그인 HTTP — 코노티 서버의 인증 엔드포인트(데스크톱 로그인).
//!
//! - 운영 빌드는 `https://conoti.app/v1` 만(개발 빌드는 설정으로 개발 서버 — `relay::host`). TLS 검증은 기본(rustls + webpki 루트),
//!   **리다이렉트를 따르지 않는다**(3xx 는 오류), 연결 10초·전체 15초 제한, 응답 본문은 64 KiB 까지·UTF-8 JSON 만.
//! - **모든 호출에 같은 User-Agent**(`ConotiAI-Desktop/<버전> (<플랫폼>)`) — 서버가 refresh 때 세션의 `user_agent` 열을 그 요청의 값으로
//!   덮어쓴다(세션 목록 표시). `X-App-Version` 은 보내지 않는다(서버가 옛 폰 앱으로 판정한다) — 대신 `X-Client`(서버는 기록용으로만 쓴다).
//! - 응답 봉투: 성공 `{"data": …}` · 오류 `{"error": {"code", …}}`. 오류 코드는 영숫자·`_` 64자까지만 받아들인다.
//! - 비밀(코드·verifier·토큰)을 담은 요청 본문·응답 본문은 다 쓰면 지운다(`Zeroizing`). 오류·로그에는 상태 코드와 오류 코드만 남긴다.

use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::secret::{valid_access, valid_refresh, Secret};

pub const MAX_BODY: usize = 64 * 1024;
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// 교환 요청의 `client.name`
pub const CLIENT_NAME: &str = "conoti-desktop";

/// 이 앱의 모든 로그인 호출에 붙는 User-Agent(고정 — 서버 세션 목록의 표시가 바뀌지 않게)
pub static USER_AGENT: LazyLock<String> =
    LazyLock::new(|| format!("ConotiAI-Desktop/{} ({})", env!("CARGO_PKG_VERSION"), super::pkce::platform()));
/// `X-Client` — 서버는 기록·집계에만 쓴다(위조할 수 있는 값이라 서버가 보안 판정에 쓰지 않는다)
pub static X_CLIENT: LazyLock<String> =
    LazyLock::new(|| format!("{CLIENT_NAME}/{} ({})", env!("CARGO_PKG_VERSION"), super::pkce::platform()));

/// 서버 오류 — `status` 0 = 망 오류(`NET`)·응답 형식 오류(`BAD_RESPONSE`)·리다이렉트(`REDIRECT`)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiErr {
    pub status: u16,
    pub code: String,
    pub retry_after: Option<u64>,
}

impl ApiErr {
    pub fn local(code: &str) -> ApiErr {
        ApiErr { status: 0, code: code.into(), retry_after: None }
    }
    pub fn is(&self, code: &str) -> bool {
        self.code.eq_ignore_ascii_case(code)
    }
}

#[derive(Clone, Debug)]
pub struct TokenPair {
    pub access: Secret,
    pub refresh: Secret,
}

/// 교환 응답에서 쓰는 것 — 이메일·이름은 화면 표시용(메모리에만, 가린 꼴로 바꿔 쓴다)
#[derive(Debug)]
pub struct Exchanged {
    pub tokens: TokenPair,
    pub name: Option<String>,
    pub email: Option<String>,
    pub plan: Option<String>,
}

#[derive(Debug, Default)]
pub struct Profile {
    pub name: Option<String>,
    pub email: Option<String>,
}

/// 로그인 서버 API. 시험은 같은 HTTP 의 가짜 서버(127.0.0.1)를 쓴다
pub trait AuthApi: Send + Sync {
    /// 웹 주소(`https://<서버>`) — 브라우저로 여는 로그인 화면·루프백 `Origin` 대조
    fn web_base(&self) -> String;
    /// 이 서버에 데스크톱 로그인이 켜져 있나 — `GET /auth/sessions`(인증 없이): 401 = 있음, 404 = 없음(스위치 꺼짐·옛 서버)
    fn probe(&self) -> Result<(), ApiErr>;
    /// `POST /auth/desktop/exchange` — 코드 + verifier → 데스크톱 세션
    fn exchange(&self, code: &Secret, verifier: &Secret) -> Result<Exchanged, ApiErr>;
    /// `POST /auth/refresh` — 회전(새 access + 새 refresh)
    fn refresh(&self, refresh: &Secret) -> Result<TokenPair, ApiErr>;
    /// `POST /auth/logout` — access + `Idempotency-Key` 필수, 본문 refresh(그 로그인 계열 폐기 — 회전된 옛 refresh 여도 같은 계열을 찾는다).
    /// access 가 죽었으면(회전 즉시 · 폐기된 계열) 401 `UNAUTHENTICATED`
    fn logout(&self, access: &Secret, refresh: &Secret, idem: &str) -> Result<(), ApiErr>;
    /// `GET /me/profile` — 다시 켰을 때 화면에 보일 이메일·이름. 이름은 닉네임(`default_nickname` — 새 계정은 비어 있다)뿐이고 교환 응답의
    /// `display_name` 은 이 응답에 없다(실서버 확인 — 로그인 때 받은 이름은 `store.rs` 의 표시 이름 캐시가 잇는다)
    fn profile(&self, access: &Secret) -> Result<Profile, ApiErr>;
    /// `POST /auth/web-handoff`(본문 없음) — 데스크톱 access 로 **웹뷰 전용 자식 세션**(kind webview · refresh 24시간 절대 상한 · 부모당 1개 —
    /// 새로 받으면 이전 자식은 서버가 폐기 · 부모 계열이 끝나면 함께 끝남)을 받는다. 응답이 곧 자식 토큰(웹 로그인 응답 모양 — access·refresh 둘만
    /// 쓴다). 기능이 없는 서버·데스크톱이 아닌 세션(자식 포함)은 404, 부모당 분당 10회를 넘으면 429. 웹뷰 셸(`embed/`)이 부른다
    fn web_handoff(&self, access: &Secret) -> Result<TokenPair, ApiErr>;
}

pub struct HttpAuth {
    base: String,
    web: String,
    agent: ureq::Agent,
}

#[derive(Serialize)]
struct ExchangeBody<'a> {
    code: &'a str,
    verifier: &'a str,
    platform: &'a str,
    client: ClientInfo<'a>,
}

#[derive(Serialize)]
struct ClientInfo<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Serialize)]
struct RefreshBody<'a> {
    refresh_token: &'a str,
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize)]
struct PairData {
    access_token: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct ExchangeData {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    user: Option<UserData>,
    #[serde(default)]
    entitlements: Option<EntData>,
}

#[derive(Deserialize)]
struct UserData {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct EntData {
    #[serde(default)]
    plan: Option<String>,
}

#[derive(Deserialize)]
struct ProfileData {
    #[serde(default)]
    default_nickname: Option<String>,
    #[serde(default)]
    account_email: Option<String>,
}

struct Resp {
    status: u16,
    body: Zeroizing<Vec<u8>>,
}

impl HttpAuth {
    /// 그 서버(운영 · 개발 빌드면 개발) — 늘 https
    pub fn for_server(server: &str) -> HttpAuth {
        let h = crate::relay::host(server);
        HttpAuth::new(format!("https://{h}/v1"), format!("https://{h}"))
    }

    /// 시험만 — 로컬 가짜 서버(http)
    #[cfg(test)]
    pub fn with_base(base: &str, web: &str) -> HttpAuth {
        HttpAuth::new(base.into(), web.into())
    }

    fn new(base: String, web: String) -> HttpAuth {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout(CALL_TIMEOUT)
            .redirects(0)
            .user_agent(&USER_AGENT)
            .build();
        HttpAuth { base, web, agent }
    }

    /// 요청 하나 — 상태 코드와 (상한 안의) 본문. 망 오류·너무 큰 본문은 오류
    fn send(&self, method: &str, path: &str, body: Option<&str>, bearer: Option<&Secret>, idem: Option<&str>) -> Result<Resp, ApiErr> {
        // 오프라인 스위치 — 망 오류와 같은 `NET`(저장된 로그인은 그대로 · 브라우저 로그인은 서버 확인이 먼저라 브라우저도 열지 않는다)
        if !crate::net_gate::allowed() {
            return Err(ApiErr::local("NET"));
        }
        let mut req = self
            .agent
            .request(method, &format!("{}{}", self.base, path))
            .set("Accept", "application/json")
            .set("X-Client", &X_CLIENT);
        if let Some(t) = bearer {
            let h = Zeroizing::new(format!("Bearer {}", t.expose()));
            req = req.set("Authorization", &h);
        }
        if let Some(k) = idem {
            req = req.set("Idempotency-Key", k);
        }
        let res = match body {
            Some(b) => req.set("Content-Type", "application/json").send_string(b),
            None => req.call(),
        };
        let r = match res {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(_)) => return Err(ApiErr::local("NET")),
        };
        let status = r.status();
        let json = r.content_type().trim().eq_ignore_ascii_case("application/json")
            && r.charset().trim().eq_ignore_ascii_case("utf-8");
        let retry_after = r.header("Retry-After").and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s.min(3600));
        let mut buf = Zeroizing::new(Vec::new());
        if r.into_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut buf).is_err() {
            return Err(ApiErr::local("NET"));
        }
        if buf.len() > MAX_BODY {
            return Err(ApiErr::local("BAD_RESPONSE"));
        }
        if (300..400).contains(&status) {
            return Err(ApiErr { status, code: "REDIRECT".into(), retry_after: None });
        }
        if status >= 400 {
            let code = if json { error_code(&buf) } else { None }.unwrap_or_else(|| "HTTP".into());
            return Err(ApiErr { status, code, retry_after });
        }
        if status != 204 && !json {
            return Err(ApiErr::local("BAD_RESPONSE"));
        }
        Ok(Resp { status, body: buf })
    }

    fn data<T: for<'de> Deserialize<'de>>(r: &Resp) -> Result<T, ApiErr> {
        if r.status != 200 {
            return Err(ApiErr::local("BAD_RESPONSE"));
        }
        serde_json::from_slice::<Envelope<T>>(&r.body).map(|e| e.data).map_err(|_| ApiErr::local("BAD_RESPONSE"))
    }
}

/// 오류 봉투의 코드 — 영숫자·`_` 64자까지만(그 밖은 버린다)
fn error_code(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct ErrEnv {
        error: ErrBody,
    }
    #[derive(Deserialize)]
    struct ErrBody {
        code: String,
    }
    let e: ErrEnv = serde_json::from_slice(body).ok()?;
    let c = e.error.code;
    (!c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(c)
}

/// 서버 글(이름·이메일)을 화면에 싣기 전 — 제어·서식 문자 제거, 길이 제한
pub fn clean_text(s: &str, max: usize) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_control() && !is_format_char(*c)).take(max).collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

fn is_format_char(c: char) -> bool {
    // 글 방향 바꾸기·보이지 않는 이음 문자(이름을 다른 것처럼 꾸미는 데 쓰인다)
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

fn pair_of(access: String, refresh: String) -> Result<TokenPair, ApiErr> {
    let (access, refresh) = (Secret::new(access), Secret::new(refresh));
    if !valid_access(access.expose()) || !valid_refresh(refresh.expose()) {
        return Err(ApiErr::local("BAD_RESPONSE"));
    }
    Ok(TokenPair { access, refresh })
}

impl AuthApi for HttpAuth {
    fn web_base(&self) -> String {
        self.web.clone()
    }

    fn probe(&self) -> Result<(), ApiErr> {
        match self.send("GET", "/auth/sessions", None, None, None) {
            Ok(_) => Ok(()),
            Err(e) if e.status == 401 => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn exchange(&self, code: &Secret, verifier: &Secret) -> Result<Exchanged, ApiErr> {
        let body = ExchangeBody {
            code: code.expose(),
            verifier: verifier.expose(),
            platform: super::pkce::platform(),
            client: ClientInfo { name: CLIENT_NAME, version: env!("CARGO_PKG_VERSION") },
        };
        let s = Zeroizing::new(serde_json::to_string(&body).map_err(|_| ApiErr::local("BAD_REQUEST"))?);
        let r = self.send("POST", "/auth/desktop/exchange", Some(&s), None, None)?;
        let d: ExchangeData = Self::data(&r)?;
        let tokens = pair_of(d.access_token, d.refresh_token)?;
        let user = d.user;
        Ok(Exchanged {
            tokens,
            name: user.as_ref().and_then(|u| u.display_name.as_deref()).and_then(|n| clean_text(n, 40)),
            email: user.as_ref().and_then(|u| u.email.as_deref()).and_then(super::mask_email),
            plan: d.entitlements.and_then(|e| e.plan).and_then(|p| super::clean_plan(&p)),
        })
    }

    fn refresh(&self, refresh: &Secret) -> Result<TokenPair, ApiErr> {
        let s = Zeroizing::new(serde_json::to_string(&RefreshBody { refresh_token: refresh.expose() }).map_err(|_| ApiErr::local("BAD_REQUEST"))?);
        let r = self.send("POST", "/auth/refresh", Some(&s), None, None)?;
        let d: PairData = Self::data(&r)?;
        pair_of(d.access_token, d.refresh_token)
    }

    fn logout(&self, access: &Secret, refresh: &Secret, idem: &str) -> Result<(), ApiErr> {
        let s = Zeroizing::new(serde_json::to_string(&RefreshBody { refresh_token: refresh.expose() }).map_err(|_| ApiErr::local("BAD_REQUEST"))?);
        self.send("POST", "/auth/logout", Some(&s), Some(access), Some(idem)).map(|_| ())
    }

    fn profile(&self, access: &Secret) -> Result<Profile, ApiErr> {
        let r = self.send("GET", "/me/profile", None, Some(access), None)?;
        let d: ProfileData = Self::data(&r)?;
        Ok(Profile {
            name: d.default_nickname.as_deref().and_then(|n| clean_text(n, 40)),
            email: d.account_email.as_deref().and_then(super::mask_email),
        })
    }

    fn web_handoff(&self, access: &Secret) -> Result<TokenPair, ApiErr> {
        let r = self.send("POST", "/auth/web-handoff", None, Some(access), None)?;
        let d: PairData = Self::data(&r)?;
        pair_of(d.access_token, d.refresh_token)
    }
}

/// access JWT 의 쓸 만한 주장(서명은 보지 않는다 — 갱신 시각·요금제·계정 일치 **표시**에만 쓴다. 권한·신뢰 판정은 서버가 요청마다 한다)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Claims {
    pub exp: Option<i64>,
    pub iat: Option<i64>,
    pub plan: Option<String>,
    /// 사용자 id — PC 연결 계정과 같은지 안내하는 데만(서명 검증 없음)
    pub sub: Option<String>,
}

pub fn claims(access: &Secret) -> Claims {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        exp: Option<i64>,
        #[serde(default)]
        iat: Option<i64>,
        #[serde(default)]
        plan: Option<String>,
        #[serde(default)]
        sub: Option<String>,
    }
    let Some(p) = access.expose().split('.').nth(1) else { return Claims::default() };
    let Some(raw) = crate::relay::permit::b64url_strict(p).or_else(|| crate::relay::unb64(p)) else { return Claims::default() };
    let raw = Zeroizing::new(raw);
    match serde_json::from_slice::<Raw>(&raw) {
        Ok(r) => Claims {
            exp: r.exp,
            iat: r.iat,
            plan: r.plan.and_then(|p| super::clean_plan(&p)),
            sub: r.sub.filter(|s| (1..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())),
        },
        Err(_) => Claims::default(),
    }
}
