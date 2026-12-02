//! 웹뷰 이동·새 창 판정(서버 계약 §10) — 창·네트워크 없는 순수 함수. 표 시험은 `tests.rs`.
//!
//! - **같은 창 이동**: 출처(스킴·호스트·포트)가 [`Origin`] 과 **정확히** 같고(접두·접미 일치 없음 · 사용자 정보 없음) 경로가 `/app` 또는
//!   `/app/…` 일 때만 웹뷰에 남긴다. 끝 화면 `/app/embed-ended?r=logout|ended` 는 남기되 알린다([`Nav::Ended`]). `about:blank`·
//!   `about:srcdoc` 은 남긴다(빈 문서 — 바깥에 닿지 않는다). 그 밖은 **막기만** 한다(시스템 브라우저로 보내지 않는다 — macOS 웹뷰는 하위 프레임
//!   로드도 같은 이동 판정을 거쳐서 그대로 보내면 페이지 안 iframe 이 브라우저를 띄운다. 바깥 링크는 웹이 새 창 요청으로 바꿔 아래 규칙을 탄다).
//! - **새 창**(`window.open`·`target=_blank`): 늘 웹뷰 안에는 안 연다. `https`(공개 도메인 이름만 — IP·`localhost`·점 없는 이름 제외)·
//!   `mailto`·`tel` 만 시스템 브라우저로, 그 밖(`http`·`javascript`·`file`·`data`·`blob`·커스텀 스킴)은 막는다. 사용자 정보가 붙었거나 주소
//!   조각·질의에 코드·토큰이 실린 주소(`#code=` 등 — 퍼센트 인코딩을 끝까지 푼 뒤 본다: `#%63ode=`·`#/cb?id%5Ftoken=`)는 **절대 밖으로
//!   보내지 않는다**. 2,048자를 넘는 주소도 막는다. `mailto:` 는 받는 사람 주소와 질의 `subject`·`body`(길이 상한)만 — `cc`·`bcc`·`attach`
//!   같은 다른 칸과 줄바꿈(`%0d%0a`)·제어 문자는 막는다.
//! - **새 창 횟수**([`Throttle`]): 시스템 브라우저로 넘기는 것은 창마다 [`NEW_WINDOW_GAP`] 간격·분당 [`NEW_WINDOW_PER_MIN`] 번까지 —
//!   넘치면 조용히 버린다(웹이 사용자 동작 없이 브라우저 탭을 쏟아내지 못하게). 판정은 창 배선(`window.rs`)이 창마다 하나씩 들고 있다.
//! - 주소는 Tauri 가 넘긴 [`Url`](WHATWG 파서 — 호스트 소문자·IDN 은 punycode·`..`·`%2e` 정리)을 그대로 본다. 문자열 비교로 고르지 않는다.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tauri::Url;

/// 끝 화면 경로(웹 `EMBED_ENDED_PATH` = `/embed-ended`, 웹 앱 기준 경로 `/app/` 아래)
pub const ENDED_PATH: &str = "/app/embed-ended";
/// 웹뷰를 여는 경로와 임베드 표식(웹 `?embed=desktop`)
pub const START_PATH: &str = "/app/";
pub const EMBED_QUERY: (&str, &str) = ("embed", "desktop");
/// 시스템 브라우저로 넘길 주소의 길이 상한
pub const MAX_URL: usize = 2048;
/// 같은 창에서 시스템 브라우저로 넘기는 최소 간격
pub const NEW_WINDOW_GAP: Duration = Duration::from_millis(1500);
/// 같은 창에서 1분 동안 시스템 브라우저로 넘기는 상한
pub const NEW_WINDOW_PER_MIN: usize = 6;
/// 퍼센트 인코딩을 푸는 최대 횟수 — 이만큼 풀어도 더 풀리면(겹겹이 감춘 주소) 비밀이 실린 것으로 본다
pub const DECODE_ROUNDS: usize = 4;
/// `mailto:` 받는 사람 수·제목·본문 길이 상한(글자)
pub const MAILTO_MAX_TO: usize = 10;
pub const MAILTO_SUBJECT_MAX: usize = 200;
pub const MAILTO_BODY_MAX: usize = 1000;

/// 웹뷰에 남겨도 되는 출처 — 운영 `https://conoti.app` 하나(개발 서버 기능 빌드의 `dev` 면 개발 서버)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// 로그인한 서버의 웹 출처 — 운영 빌드는 무엇을 받든 운영(`relay::host` — 개발 서버 주소는 운영 빌드에 컴파일되지 않는다)
    pub fn for_server(server: &str) -> Origin {
        Origin { scheme: "https".into(), host: crate::relay::host(server).into(), port: None }
    }

    /// 자체 시험·시험 전용 — 이 컴퓨터의 루프백(`http://127.0.0.1:<포트>`)만
    #[cfg(any(test, feature = "dev-server"))]
    pub fn loopback(port: u16) -> Origin {
        Origin { scheme: "http".into(), host: "127.0.0.1".into(), port: Some(port) }
    }

    /// `location.origin` 과 같은 꼴(`https://conoti.app` · `http://127.0.0.1:5000`)
    pub fn serialize(&self) -> String {
        match self.port {
            Some(p) => format!("{}://{}:{p}", self.scheme, self.host),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }

    /// 이 출처의 주소인가 — 스킴·호스트·포트가 정확히 같고 사용자 정보가 없다
    pub fn owns(&self, u: &Url) -> bool {
        u.scheme() == self.scheme && u.host_str() == Some(self.host.as_str()) && u.port() == self.port && u.username().is_empty() && u.password().is_none()
    }

    /// 웹뷰를 여는 주소 — `<출처>/app/?embed=desktop`
    pub fn start_url(&self) -> Url {
        let mut u = Url::parse(&format!("{}{START_PATH}", self.serialize())).expect("출처 주소");
        u.query_pairs_mut().append_pair(EMBED_QUERY.0, EMBED_QUERY.1);
        u
    }
}

/// 끝 화면의 이유(웹 `leaveEmbedSession`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// 사용자가 웹뷰 안에서 로그아웃했다 — 저절로 다시 받지 않는다(PC 로그인은 그대로 — 서버는 자식 계열만 끝냈다)
    Logout,
    /// 서버가 끝냈다(24시간 상한·폐기)·토큰이 없다 — PC 로그인이 살아 있으면 새로 받을 수 있다
    Ended,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::Logout => "logout",
            EndReason::Ended => "ended",
        }
    }
}

/// 같은 창 이동 판정
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Stay,
    /// 끝 화면 — 남기되(웹이 "Conoti AI 에서 다시 열기" 안내를 보인다) PC 가 상태를 정리한다
    Ended(EndReason),
    Block,
}

pub fn nav(u: &Url, o: &Origin) -> Nav {
    if u.scheme() == "about" {
        return if matches!(u.path(), "blank" | "srcdoc") { Nav::Stay } else { Nav::Block };
    }
    if !o.owns(u) {
        return Nav::Block;
    }
    let p = u.path();
    if p == ENDED_PATH {
        let logout = u.query_pairs().any(|(k, v)| k == "r" && v == "logout");
        return Nav::Ended(if logout { EndReason::Logout } else { EndReason::Ended });
    }
    if p == "/app" || p.starts_with("/app/") {
        Nav::Stay
    } else {
        Nav::Block
    }
}

/// 새 창 요청 판정 — 웹뷰 안에는 늘 안 연다
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewWin {
    /// 시스템 브라우저(메일·전화 앱)로 넘길 주소
    External(String),
    Block,
    /// 허용 주소지만 횟수 제한([`Throttle`])에 걸려 버렸다 — 창 배선이 정한다([`new_window`] 는 내지 않는다)
    Throttled,
}

/// 창 하나의 새 창 횟수 제한 — [`NEW_WINDOW_GAP`] 간격·1분에 [`NEW_WINDOW_PER_MIN`] 번. 시계는 인자(시험이 정한다)
#[derive(Debug, Default)]
pub struct Throttle {
    recent: VecDeque<Instant>,
}

impl Throttle {
    /// 지금 하나 넘겨도 되나 — 되면 센다
    pub fn allow(&mut self, now: Instant) -> bool {
        const MINUTE: Duration = Duration::from_secs(60);
        while self.recent.front().is_some_and(|t| now.saturating_duration_since(*t) >= MINUTE) {
            self.recent.pop_front();
        }
        if self.recent.back().is_some_and(|t| now.saturating_duration_since(*t) < NEW_WINDOW_GAP) || self.recent.len() >= NEW_WINDOW_PER_MIN {
            return false;
        }
        self.recent.push_back(now);
        true
    }
}

pub fn new_window(u: &Url) -> NewWin {
    let s = u.as_str();
    if s.len() > MAX_URL || !u.username().is_empty() || u.password().is_some() || carries_secret(u) {
        return NewWin::Block;
    }
    let ok = match u.scheme() {
        "https" => u.host_str().is_some_and(public_domain),
        "mailto" => mailto_ok(u),
        "tel" => tel_ok(u),
        _ => false,
    };
    if ok {
        NewWin::External(s.to_string())
    } else {
        NewWin::Block
    }
}

/// 주소 조각(`#…`)이나 질의에 코드·토큰이 실렸나(웹 `carriesSecret` 과 같은 이름 — PC 가 마지막 관문). 퍼센트 인코딩을 끝까지
/// 풀고(겹 인코딩 포함 · [`DECODE_ROUNDS`] 번에 다 안 풀리면 실린 것으로) 소문자로 바꾼 뒤 `& ; ? / #` 로 나눈 조각의 이름을 본다.
/// 조각: `code`·`access_token`·`refresh_token`·`id_token`·`token` · 질의: `access_token`·`refresh_token`·`id_token`(질의의 `code`·`token`
/// 은 흔한 이름이라 웹과 같이 두고, 조각의 `#code` 만 — 계약 §10)
pub fn carries_secret(u: &Url) -> bool {
    const FRAG_KEYS: [&str; 5] = ["code", "access_token", "refresh_token", "id_token", "token"];
    const QUERY_KEYS: [&str; 3] = ["access_token", "refresh_token", "id_token"];
    let hit = |raw: &str, keys: &[&str]| -> bool {
        let Some(s) = decode_all(raw) else { return true };
        let s = s.to_ascii_lowercase();
        s.split(['&', ';', '?', '/', '#']).any(|piece| keys.contains(&piece.split('=').next().unwrap_or("").trim()))
    };
    u.fragment().is_some_and(|f| hit(f, &FRAG_KEYS)) || u.query().is_some_and(|q| hit(q, &QUERY_KEYS))
}

/// 퍼센트 인코딩을 더 바뀌지 않을 때까지 푼다(`%2563` → `%63` → `c`). [`DECODE_ROUNDS`] 번 풀어도 바뀌면 `None`(의심 — 막는다).
/// 올바른 UTF-8 이 아닌 바이트는 U+FFFD 로
pub fn decode_all(s: &str) -> Option<String> {
    let mut cur = s.to_string();
    for _ in 0..DECODE_ROUNDS {
        let next = pct_decode(&cur);
        if next == cur {
            return Some(cur);
        }
        cur = next;
    }
    (pct_decode(&cur) == cur).then_some(cur)
}

fn pct_decode(s: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 공개 도메인 이름 — 점이 있고, 끝 점 없음, IP·`localhost`(와 그 아래) 아님, 이름표는 `a-z0-9-`(punycode 포함)만, 맨 끝 이름표는 숫자만이 아님
fn public_domain(h: &str) -> bool {
    if h.starts_with('[') || h.parse::<std::net::IpAddr>().is_ok() || !h.contains('.') || h.ends_with('.') {
        return false;
    }
    if h == "localhost" || h.ends_with(".localhost") {
        return false;
    }
    let labels: Vec<&str> = h.split('.').collect();
    let label_ok = |l: &&str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    labels.iter().all(label_ok) && !labels.last().is_some_and(|t| t.bytes().all(|b| b.is_ascii_digit()))
}

/// `mailto:` — 받는 사람 주소(쉼표로 [`MAILTO_MAX_TO`] 개까지, 공개 도메인)만 · 질의는 `subject`·`body` 한 번씩만(길이 상한) ·
/// 조각 없음 · 풀어 본 어디에도 줄바꿈(`%0d%0a` — 머리 끼워 넣기)·제어 문자 없음. `cc`·`bcc`·`attach`·`to` 등 다른 칸은 막는다
fn mailto_ok(u: &Url) -> bool {
    let p = u.path();
    if p.is_empty() || p.starts_with("//") || u.host_str().is_some() || u.fragment().is_some() {
        return false;
    }
    let clean = |s: &str| decode_all(s).filter(|d| !d.chars().any(char::is_control));
    let Some(to) = clean(p) else { return false };
    let addrs: Vec<&str> = to.split(',').map(str::trim).collect();
    if addrs.len() > MAILTO_MAX_TO || !addrs.iter().all(|a| email_ok(a)) {
        return false;
    }
    let Some(q) = u.query() else { return true };
    let mut seen: Vec<String> = Vec::new();
    for piece in q.split('&').filter(|x| !x.is_empty()) {
        let (k, v) = piece.split_once('=').unwrap_or((piece, ""));
        let (Some(k), Some(v)) = (clean(k), clean(v)) else { return false };
        let k = k.to_ascii_lowercase();
        let max = match k.as_str() {
            "subject" => MAILTO_SUBJECT_MAX,
            "body" => MAILTO_BODY_MAX,
            _ => return false,
        };
        if seen.contains(&k) || v.chars().count() > max {
            return false;
        }
        seen.push(k);
    }
    true
}

/// 메일 주소 한 개 — `이름@공개 도메인`, 이름은 영숫자와 `._+-`(앞뒤 점 없음) 64자까지
fn email_ok(a: &str) -> bool {
    let Some((local, domain)) = a.rsplit_once('@') else { return false };
    !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        && public_domain(&domain.to_ascii_lowercase())
}

/// `tel:` — 전화번호 꼴만(숫자·`+-().;=,*`·`%` 인코딩 — 풀어도 같은 글자들만), 64자까지
fn tel_ok(u: &Url) -> bool {
    let p = u.path();
    let chars_ok = |s: &str, extra: &[u8]| s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-().;=,*".contains(&b) || extra.contains(&b));
    !p.is_empty()
        && p.len() <= 64
        && u.host_str().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && chars_ok(p, b"%")
        && decode_all(p).is_some_and(|d| chars_ok(&d, b""))
}
