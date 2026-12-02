//! 오프라인 스위치 — 환경변수 `AI_INBOX_OFFLINE` 이 `1` 또는 `true`(대소문자·앞뒤 공백 무시)면 앱이 **바깥으로 나가는 연결을 시작하지 않는다**.
//! 시험·화면 점검·네트워크 없이 쓰는 PC 에서 설정을 하나하나 끄지 않아도 되게 한다. 그 밖의 값(없음·`0`·`false`·`yes` 등)은 꺼짐 — 지금 동작 그대로.
//!
//! 막는 것 — 진입점마다 [`allowed`]/[`check`] 를 본다(전체 표는 `docs/OFFLINE.md`):
//! - 새 버전 확인·받기(GitHub 릴리스 — `update.rs` 의 자동 확인 · [지금 확인] · [업데이트])
//! - 폰 연결: 중계 연결 스레드(`relay::client` — `relay.enabled` 가 켜져 있어도 붙지 않는다) · 중계 웹소켓 접속(`relay::transport`) ·
//!   푸시 요청 · 직접 연결(`relay::p2p::p2p_on` — caps 에 `p2p1` 없음, `p2p_offer` 는 `p2p_off`) · 페어링 QR 만들기(폰 연결을 켜지 않는다)
//! - 코노티 서버 API: PC 계정 연결(`relay::account::HttpApi`) · 코노티 계정 로그인(`account_login::http`) — 망이 끊긴 것과 같은 `NET` 오류.
//!   브라우저로 계정 연결을 시작하지 않는다(브라우저 로그인은 서버 확인이 먼저라 같은 `NET` 으로 브라우저를 열지 않는다 · 웹뷰 셸도 같은 HTTP 를 거친다)
//! - 구독 CLI 로 모델 부르기(`llm::complete`·`complete_light` — 이력 검색·태그 제안·응답 요약, 요약 스레드는 그 회차를 건너뛴다)
//! - 이미지·작업 위임 실행(`image_job`·`delegate_job` 의 `run_next` — 허용된 요청은 그대로 기다린다)
//! - AI 세션 띄우기(`deliver` — 꺼진/쉬는 세션 이어서 실행 `claude --bg --resume`·`codex exec resume` · 새 작업 `claude --bg`)
//!
//! 막지 않는 것(바깥 연결이 아니다): 루프백 리스너(로그인 콜백 대기)·유닉스 소켓(단일 실행·세션 IPC)·표준입출력 MCP·채널·
//! 로컬 CLI 확인(`--version`·로그인 상태)·git·실행 중인 세션에 글 넣기(대기 훅·채널)·파일 감시.
//!
//! 보안 성질(이 스위치가 새 공격면을 만들지 않는 까닭):
//! - **끄는 쪽으로만**: 거짓이면 모든 판정이 지금 그대로고, 참이면 "시작한다"를 "시작하지 않는다"로만 바꾼다. 어떤 설정·권한·경로도 켜거나 넓히지 않는다.
//! - **시작 때 한 번 읽고 고정**([`OnceLock`]): 실행 중에 바꾸는 명령·설정·IPC·폰 요청이 없다. 화면은 읽기만 한다(`net_offline`).
//! - **새 입력 경로 없음**: 읽는 것은 이 프로세스의 환경변수 하나뿐 — 앱을 띄운 사람(같은 사용자 권한)만 정할 수 있고, 값은 참/거짓 판정에만 쓴다.
//! - 켜져 있으면 설정 화면·[폰] 창에 띠로 보이고 진단에 한 줄 남는다 — 몰래 업데이트 확인이 꺼진 채로 남지 않게. 기록에는 켬/끔만(값 원문을 옮기지 않는다).

use std::sync::OnceLock;

/// 환경변수 이름(문서화된 이름 — 바꾸지 않는다)
pub const ENV: &str = "AI_INBOX_OFFLINE";

/// 막힌 진입점이 돌려주는 고정 문구(화면에 그대로 보인다)
pub const NOTE: &str = "오프라인 모드(환경변수) — 바깥 연결을 시작하지 않습니다";

/// 환경변수 값 → 켜짐인가. `1` · `true`(대소문자·앞뒤 공백 무시)만 켜짐
pub fn parse(v: Option<&str>) -> bool {
    match v.map(str::trim) {
        Some("1") => true,
        Some(t) => t.eq_ignore_ascii_case("true"),
        None => false,
    }
}

fn from_env() -> bool {
    *ON.get_or_init(|| parse(std::env::var(ENV).ok().as_deref()))
}

static ON: OnceLock<bool> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// 시험만 — 이 스레드에서 스위치를 강제로(다른 시험 스레드에 새지 않게 스레드마다)
    static FORCE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// 오프라인 스위치가 켜져 있나
pub fn offline() -> bool {
    #[cfg(test)]
    if let Some(v) = FORCE.with(|f| f.get()) {
        return v;
    }
    from_env()
}

/// 바깥 연결을 시작해도 되나(스위치가 꺼져 있으면 참)
pub fn allowed() -> bool {
    !offline()
}

/// 진입점의 한 줄 관문 — 켜져 있으면 [`NOTE`]
pub fn check() -> Result<(), String> {
    if offline() {
        Err(NOTE.to_string())
    } else {
        Ok(())
    }
}

/// 기록·진단 한 줄 — 켬/끔만
pub fn status_line() -> &'static str {
    if offline() {
        "오프라인 스위치: 켬"
    } else {
        "오프라인 스위치: 끔"
    }
}

/// 화면 — 설정·[폰] 창의 안내 띠와 자동 켜짐(폰 연결 QR) 판단에 쓴다. 읽기만(바꾸는 명령은 없다)
#[tauri::command]
pub fn net_offline() -> bool {
    offline()
}

/// 시험만 — 이 스레드의 스위치를 정하고, 떨어지면 되돌린다
#[cfg(test)]
pub struct Force(Option<bool>);

#[cfg(test)]
pub fn force(on: bool) -> Force {
    Force(FORCE.with(|f| f.replace(Some(on))))
}

#[cfg(test)]
impl Drop for Force {
    fn drop(&mut self) {
        FORCE.with(|f| f.set(self.0));
    }
}

/// 시험만 — 접속 수를 세는 로컬 가짜 서버(127.0.0.1 임시 포트). 받으면 요청을 조금 읽고 404 로 닫는다(스위치 확인을 뺀 변이에서도 곧 끝나게)
#[cfg(test)]
pub struct Counter {
    pub addr: std::net::SocketAddr,
    hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl Counter {
    pub fn start() -> Counter {
        use std::io::{Read, Write};
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (h2, s2) = (hits.clone(), stop.clone());
        let join = std::thread::spawn(move || {
            while !s2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        h2.fetch_add(1, Ordering::SeqCst);
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
                        let _ = s.read(&mut [0u8; 4096]);
                        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        });
        Counter { addr, hits, stop, join: Some(join) }
    }

    /// `http://127.0.0.1:<포트>`
    pub fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// 잠깐 기다렸다 멈추고 그동안의 접속 수
    pub fn finish(mut self) -> usize {
        std::thread::sleep(std::time::Duration::from_millis(100));
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.hits.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_and_true_turn_it_on() {
        for v in ["1", "true", "TRUE", "True", " 1 ", "true\n"] {
            assert!(parse(Some(v)), "{v:?}");
        }
        for v in ["", "0", "false", "yes", "on", "2", "11", "truee", "t"] {
            assert!(!parse(Some(v)), "{v:?}");
        }
        assert!(!parse(None), "없으면 꺼짐(지금 동작 그대로)");
    }

    #[test]
    fn force_is_per_thread_and_restores() {
        let before = offline();
        {
            let _g = force(true);
            assert!(offline() && !allowed());
            assert_eq!(check().unwrap_err(), NOTE);
            assert_eq!(status_line(), "오프라인 스위치: 켬");
            // 다른 스레드에는 새지 않는다
            let other = std::thread::spawn(offline).join().unwrap();
            assert_eq!(other, from_env());
            {
                let _h = force(false);
                assert!(allowed() && check().is_ok());
                assert_eq!(status_line(), "오프라인 스위치: 끔");
            }
            assert!(offline(), "안쪽 강제가 끝나면 바깥 값으로");
        }
        assert_eq!(offline(), before);
    }

    #[test]
    fn status_line_carries_no_value() {
        let _g = force(true);
        let s = status_line();
        assert!(!s.contains(ENV) && !s.contains("true") && !s.contains('1'));
    }
}
