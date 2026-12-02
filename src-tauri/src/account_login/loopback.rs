//! 로그인 루프백 수신(RFC 8252 §7.3) — 브라우저가 웹 로그인 화면에서 돌아오는 `GET /cb?code=…&st=…` 하나만 받는다.
//!
//! - **`127.0.0.1` 우선**, 같은 포트로 `[::1]` 도 받아 본다(웹 데스크톱 로그인 화면은 둘 다 받는다). `127.0.0.1` 을 열 수
//!   없으면 `[::1]` 하나로. 포트는 OS 가 고른 임시 포트(1024~65535 — 웹이 그 밖은 거절한다).
//! - 연결 여럿을 한 스레드에서 비차단으로 함께 읽는다(계정 연결 루프백의 완화 방식과 같다): 연결마다 요청 머리 전체를 1초 안에,
//!   함께 여는 연결은 32개까지(넘으면 아직 아무것도 보내지 않은 가장 오래된 것부터 닫는다), 머리는 8 KiB 까지. 이 PC 의 다른 프로그램이
//!   연결을 열어 두거나 쏟아부어 브라우저의 응답을 늦추거나 이미 요청을 보낸 브라우저 연결을 밀어내지 못하게 한다.
//! - 받아들이는 요청: `GET /cb` · 인자는 `code`·`st` 하나씩만 · `code` 는 서버 형식(b64url 43자) · `st` 는 상수 시간 대조 · `Host` 는
//!   `127.0.0.1:<포트>`·`[::1]:<포트>` 만(DNS 다시 묶기로 다른 이름이 이 포트를 부르는 것을 막는다) · `Origin` 이 있으면 웹 출처와 정확히
//!   같아야 하고 · `Sec-Fetch-Mode` 가 있으면 `navigate`(다른 웹 화면의 fetch·이미지 요청이 아님). 하나라도 틀리면 400 을 답하고 그 연결을
//!   곧바로 닫은 뒤 **계속 기다린다**(다른 프로그램이 엉뚱한 요청을 보내 로그인을 끝내 버리지 못하게).
//! - 맞는 요청 하나를 받으면 곧바로 답하고 **수신기를 닫는다**(값을 소비하는 [`Receiver::wait`] 가 끝나면 소켓이 모두 닫힌다).
//! - 코드는 [`Secret`] 으로만 돌려준다. 요청 머리를 로그에 남기지 않는다.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::pkce::is_b64url;
use super::secret::{ct_eq, Secret};

/// 연결 하나가 요청 머리를 다 보내야 하는 시간(계정 연결 루프백과 같다)
pub const CONN_LIMIT: Duration = Duration::from_millis(1000);
/// 함께 읽는 연결 수 상한(계정 연결 루프백과 같다)
pub const MAX_PENDING: usize = 32;
/// 요청 머리 크기 상한
pub const HEAD_MAX: usize = 8192;
/// 서버가 만드는 일회 코드 길이(`secrets.token_urlsafe(32)`)
pub const CODE_LEN: usize = 43;

/// 브라우저에 보이는 마지막 화면 — 바깥 자원을 부르지 않는다(CSP `default-src 'none'`)
pub const DONE_HTML: &str = "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>Conoti AI</title></head><body style=\"font-family:-apple-system,system-ui,sans-serif;margin:3rem;line-height:1.6\"><h1 style=\"font-size:1.3rem\">로그인을 마쳤습니다</h1><p>이 창을 닫고 Conoti AI 로 돌아가세요.</p></body></html>";
pub const BAD_HTML: &str = "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>Conoti AI</title></head><body style=\"font-family:-apple-system,system-ui,sans-serif;margin:3rem;line-height:1.6\"><h1 style=\"font-size:1.3rem\">잘못된 요청입니다</h1><p>Conoti AI 에서 로그인을 다시 시작하세요.</p></body></html>";

#[derive(Debug, PartialEq, Eq)]
pub enum WaitErr {
    Cancelled,
    Timeout,
}

/// 맞는 요청의 조건 — 기다리는 state 와 받아 줄 `Origin` 값들(웹 출처)
pub struct Expect<'a> {
    pub state: &'a str,
    pub origins: &'a [String],
}

pub struct Receiver {
    listeners: Vec<TcpListener>,
    pub port: u16,
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Receiver(port {}, {}개)", self.port, self.listeners.len())
    }
}

fn listen(addr: SocketAddr) -> std::io::Result<TcpListener> {
    let l = TcpListener::bind(addr)?;
    l.set_nonblocking(true)?;
    Ok(l)
}

impl Receiver {
    /// `127.0.0.1` 의 임시 포트(+ 같은 포트의 `[::1]` 은 되면) — `127.0.0.1` 이 안 되면 `[::1]` 하나
    pub fn bind() -> Result<Receiver, String> {
        for _ in 0..8 {
            match listen(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))) {
                Ok(v4) => {
                    let port = v4.local_addr().map_err(|e| e.kind().to_string())?.port();
                    if port < 1024 {
                        continue; // 웹이 받지 않는 포트 — 다시 고른다(일반 사용자 프로세스에선 생기지 않는다)
                    }
                    let mut listeners = vec![v4];
                    if let Ok(v6) = listen(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
                        listeners.push(v6);
                    }
                    return Ok(Receiver { listeners, port });
                }
                Err(_) => {
                    let v6 = listen(SocketAddr::from((Ipv6Addr::LOCALHOST, 0))).map_err(|e| e.kind().to_string())?;
                    let port = v6.local_addr().map_err(|e| e.kind().to_string())?.port();
                    if port < 1024 {
                        continue;
                    }
                    return Ok(Receiver { listeners: vec![v6], port });
                }
            }
        }
        Err("no port".into())
    }

    /// 맞는 요청의 코드. 값을 소비한다 — 돌아오면(성공·취소·시간 초과 모두) 소켓이 닫힌다
    pub fn wait(self, expect: &Expect, until: Instant, cancel: &AtomicBool) -> Result<Secret, WaitErr> {
        let mut pending: std::collections::VecDeque<Pending> = std::collections::VecDeque::new();
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(WaitErr::Cancelled);
            }
            if Instant::now() > until {
                return Err(WaitErr::Timeout);
            }
            let mut busy = false;
            for l in &self.listeners {
                for _ in 0..64 {
                    match l.accept() {
                        Ok((s, addr)) => {
                            busy = true;
                            if !addr.ip().is_loopback() || s.set_nonblocking(true).is_err() {
                                continue;
                            }
                            if pending.len() >= MAX_PENDING {
                                evict(&mut pending);
                            }
                            pending.push_back(Pending { s, buf: Vec::new(), until: Instant::now() + CONN_LIMIT });
                        }
                        Err(_) => break,
                    }
                }
            }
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
                        if let Some(mut p) = pending.remove(i) {
                            let verdict = judge(&p.buf, self.port, expect);
                            reply(&mut p.s, verdict.is_some());
                            // 답한 연결은 여기서 닫힌다(p 를 놓으며 — 머리 버퍼도 지운다)
                            if let Some(code) = verdict {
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

/// 함께 읽는 연결이 상한에 닿았을 때 하나를 닫는다 — **아직 한 바이트도 보내지 않은** 연결 중 가장 오래된 것(닫기 전에 한 번 더 읽어
/// 본다). 모두 무언가 보내는 중이면 가장 오래된 것. 연결만 열어 두는 다른 프로그램이 이미 요청을 보낸 브라우저 연결을 밀어내지 못하게
fn evict(pending: &mut std::collections::VecDeque<Pending>) {
    let mut i = 0;
    while i < pending.len() {
        match pending[i].step() {
            Step::Drop => {
                pending.remove(i);
                return;
            }
            Step::More(_) if pending[i].buf.is_empty() => {
                pending.remove(i);
                return;
            }
            _ => i += 1,
        }
    }
    pending.pop_front();
}

struct Pending {
    s: TcpStream,
    buf: Vec<u8>,
    until: Instant,
}

enum Step {
    More(bool),
    Head,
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
            if self.buf.len() >= HEAD_MAX || Instant::now() > self.until {
                return Step::Drop;
            }
            match self.s.read(&mut chunk) {
                Ok(0) => return Step::Drop,
                Ok(n) => {
                    progress = true;
                    let take = n.min(HEAD_MAX - self.buf.len());
                    self.buf.extend_from_slice(&chunk[..take]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Step::More(progress),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Step::Drop,
            }
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // 요청 머리에는 코드가 들어 있다 — 버퍼를 지우고 놓는다
        zeroize::Zeroize::zeroize(&mut self.buf);
    }
}

fn reply(s: &mut TcpStream, ok: bool) {
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    let (status, body) = if ok { ("200 OK", DONE_HTML) } else { ("400 Bad Request", BAD_HTML) };
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Both);
}

/// 다 받은 요청 머리를 판정한다 — 맞으면 코드
pub(crate) fn judge(buf: &[u8], port: u16, expect: &Expect) -> Option<Secret> {
    let head = std::str::from_utf8(buf).ok()?;
    let mut lines = head.split("\r\n");
    let line = lines.next()?;
    let mut it = line.split(' ');
    let (method, target, version) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || method != "GET" || !version.starts_with("HTTP/1.") {
        return None;
    }
    let (path, query) = target.split_once('?')?;
    if path != "/cb" || query.contains('#') {
        return None;
    }
    let mut code: Option<&str> = None;
    let mut st: Option<&str> = None;
    for kv in query.split('&') {
        let (k, v) = kv.split_once('=')?;
        let slot = match k {
            "code" => &mut code,
            "st" => &mut st,
            _ => return None, // 다른 인자가 붙은 주소는 받지 않는다(웹 desktopLoginRedirect 와 같은 규칙)
        };
        if slot.replace(v).is_some() {
            return None; // 같은 이름 두 번 — 덮어쓰기 시도
        }
    }
    let code = code.filter(|c| is_b64url(c, CODE_LEN))?;
    let st = st?;
    if !ct_eq(st.as_bytes(), expect.state.as_bytes()) {
        return None;
    }
    // 머리 — 이름은 대소문자 무시, 같은 이름이 두 번이면 거절
    let mut host: Option<&str> = None;
    let mut origin: Option<&str> = None;
    let mut mode: Option<&str> = None;
    for l in lines {
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':')?;
        let v = v.trim();
        let slot = if k.eq_ignore_ascii_case("host") {
            &mut host
        } else if k.eq_ignore_ascii_case("origin") {
            &mut origin
        } else if k.eq_ignore_ascii_case("sec-fetch-mode") {
            &mut mode
        } else {
            continue;
        };
        if slot.replace(v).is_some() {
            return None;
        }
    }
    let host = host?;
    let ok_host = [format!("127.0.0.1:{port}"), format!("[::1]:{port}")];
    if !ok_host.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return None;
    }
    if let Some(o) = origin {
        if !expect.origins.iter().any(|x| x == o) {
            return None;
        }
    }
    if mode.is_some_and(|m| !m.eq_ignore_ascii_case("navigate")) {
        return None;
    }
    Some(Secret::new(code.to_string()))
}
