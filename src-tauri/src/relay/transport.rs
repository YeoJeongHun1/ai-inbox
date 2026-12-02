//! 전송 계층 — Noise 프레임을 나르는 통로(중계 WSS · WebRTC 데이터 채널)를 같은 모양으로 다룬다(설계 §7).
//!
//! ```text
//!  [중계 작업(tokio, tokio-tungstenite)]──Inbound──┐
//!  [WebRTC 작업(tokio, webrtc-rs, 기능 p2p)]─Inbound─┼──▶ mpsc ──▶ [코어 스레드: Runner(SQLite·rpc·Noise·상태)]
//!  [UI·수집·예약 스레드(Shared::wake)]───Inbound──┘
//! ```
//! 코어는 채널에서 기다린다(`recv_timeout`) — 0.5초 읽기 제한 폴링이 없다. 다만 다른 스레드가 깨우지 않고 바꾸는 값
//! (페어링 허용 결정·설정 바뀜 등)을 예전과 같은 간격으로 보도록 쉬는 동안 0.5초마다 한 번 둘러본다(프레임 처리 지연과 무관).
//!
//! **중계 v1 은 바이트 그대로**: 같은 tungstenite 0.24·같은 TLS(rustls + webpki 루트)·같은 프레임 한도(2 MiB)·
//! 같은 JSON 문자열을 같은 순서로 보낸다(시험 `golden_v1_bytes_*`).

// 꺼진 빌드(기능 `p2p` 없음)는 직접 통로 쪽 타입을 만들지 않고, 설계 트레이트의 일부 메서드는 시험만 쓴다
#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// 직접 통로 번호 대역 — 서버가 붙이는 중계 `ch`(1부터)와 겹치지 않게(설계 §6-6)
pub const DIRECT_BASE: i64 = 1 << 40;

/// 직접 통로 정상 종료의 상한 — 앞에 넣은 프레임(마지막 응답)이 다 나갈 때까지 기다리는 최대 시간(`DirectTx` 닫기 · [`Net::draining`])
pub const DRAIN_MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChanKey {
    Relay(i64),
    Direct(u32),
}

impl ChanKey {
    pub fn as_i64(self) -> i64 {
        match self {
            ChanKey::Relay(n) => n,
            ChanKey::Direct(n) => DIRECT_BASE + n as i64,
        }
    }
    pub fn of(n: i64) -> ChanKey {
        if n >= DIRECT_BASE {
            ChanKey::Direct((n - DIRECT_BASE) as u32)
        } else {
            ChanKey::Relay(n)
        }
    }
}

pub fn is_direct(ch: i64) -> bool {
    ch >= DIRECT_BASE
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    Relay,
    Direct { lan: bool },
}

impl Path {
    /// 기기 목록 배지 값: `relay`(서버 경유 — 텍스트만) · `direct` · `lan`(같은 네트워크)
    pub fn label(self) -> &'static str {
        match self {
            Path::Relay => "relay",
            Path::Direct { lan: false } => "direct",
            Path::Direct { lan: true } => "lan",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum TxError {
    /// 송신 전 길이 검사에 걸림(보내지 않았다 — 통로는 그대로). `send()` 의 성공을 전달 증거로 쓰지 않는다(폰 PoC F1)
    TooBig { len: usize, max: usize },
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseWhy {
    Timeout,
    Failed,
    Replaced,
    Off,
    Bye,
}

impl CloseWhy {
    /// `p2p_close.why`(설계 §6-5)
    pub fn as_str(self) -> &'static str {
        match self {
            CloseWhy::Timeout => "timeout",
            CloseWhy::Failed => "failed",
            CloseWhy::Replaced => "replaced",
            CloseWhy::Off => "off",
            CloseWhy::Bye => "bye",
        }
    }
    pub fn parse(s: &str) -> Option<CloseWhy> {
        [CloseWhy::Timeout, CloseWhy::Failed, CloseWhy::Replaced, CloseWhy::Off, CloseWhy::Bye].into_iter().find(|w| w.as_str() == s)
    }
}

/// 통로 하나로 나가는 쪽. 프레임 하나 = Noise 메시지 하나(순서·신뢰·메시지 경계가 있는 전송).
pub trait FrameTx: Send + Sync {
    fn key(&self) -> ChanKey;
    fn path(&self) -> Path;
    /// 송신 전 길이 검사 → 넘으면 보내지 않고 `TooBig`(통로 유지)
    fn try_send(&self, frame: Vec<u8>) -> Result<(), TxError>;
    fn backlog(&self) -> usize;
    fn close(&self, why: CloseWhy);
    /// 이 통로의 프레임 한도 = min(60,017, 상대 `max-message-size`)
    fn max_frame(&self) -> usize;
}

/// 직접 통로를 연 시도의 정보 — 중계에서 이미 인증된 같은 기기(pid)의 `p2p_offer` 로 만든 것(인증 승계)
#[derive(Clone, Debug)]
pub struct DirectMeta {
    pub sid: String,
    pub pid: String,
    /// offer 가 온 중계 통로
    pub relay_ch: i64,
    pub lan: bool,
    /// 봉인 조각 크기(상대 한도가 작으면 16,000)
    pub chunk: usize,
}

/// 중계 연결이 끊긴 신호 — 첫 다시 붙기를 흩을지(`client::first_redial_spread`) 정하는 재료. 글(사유)은 사람용, 이것은 판정용
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// 서버의 `bye`(업데이트 필요는 따로)
    Bye,
    /// 서버의 웹소켓 닫기 프레임
    CloseFrame,
    /// 닫기 프레임 없이 상대가 연결을 닫음(EOF)
    PeerClosed,
    /// 붙을 때 서버가 HTTP 오류로 답함(상태 코드)
    Http(u16),
    /// 소켓 오류(붙기·읽기) — io 종류로 가른다
    Io(std::io::ErrorKind),
    /// 이 PC 가 보내다 실패(소켓 쓰기 오류·시간 초과·대기열이 비지 않음)
    SendFailed,
    /// 서버 주소를 찾지 못함(DNS)
    Dns,
    /// 무응답·시간 초과·형식 오류 등 — 어느 쪽 탓인지 모른다
    Unknown,
    /// 서버가 이 PC 가 처리하는 속도보다 빨리 보내 받기 대기열이 상한([`INBOUND_MAX_FRAMES`]·[`INBOUND_MAX_BYTES`])을 넘음 — 이 PC 가 끊었다
    Flood,
}

/// 보내기 실패 사유의 앞머리 — 연결 작업이 남긴 끊김 신호가 없을 때 이것으로 [`Cut::SendFailed`] 를 안다
pub const SEND_FAIL: &str = "보내기 실패";

/// 웹소켓 오류 → 끊김 신호
pub fn cut_of_ws(e: &tokio_tungstenite::tungstenite::Error) -> Cut {
    use tokio_tungstenite::tungstenite::error::ProtocolError;
    use tokio_tungstenite::tungstenite::Error as E;
    match e {
        E::Io(io) => Cut::Io(io.kind()),
        E::Http(r) => Cut::Http(r.status().as_u16()),
        E::Protocol(ProtocolError::ResetWithoutClosingHandshake) | E::ConnectionClosed | E::AlreadyClosed => Cut::PeerClosed,
        _ => Cut::Unknown,
    }
}

/// 중계 → 코어 받기 대기열의 상한(보안 점검: 코어 채널에 끝이 없어 서버가 처리 속도보다 빨리 보내면 메모리가 늘었다).
/// 프레임 한도 2 MiB × 이 수가 아니라 **바이트 합**으로도 막는다. 넘으면 연결 작업이 소켓을 닫고 [`Cut::Flood`] 로 알린다 → 코어는
/// 남은 프레임을 처리한 뒤 다시 붙는다(서버 쪽 원인이라 첫 다시 붙기를 흩는다 — `client::first_redial_spread`). 정상 서버는 폰마다
/// 60초 4 MiB 로 묶여 있어 닿지 않는다
pub const INBOUND_MAX_FRAMES: usize = 4096;
pub const INBOUND_MAX_BYTES: usize = 32 * 1024 * 1024;

/// 받기 대기열에 들어와 아직 코어가 놓지 않은 중계 프레임의 수·바이트(연결마다 하나)
pub struct InboundGauge {
    frames: AtomicUsize,
    bytes: AtomicUsize,
    max_frames: usize,
    max_bytes: usize,
}

impl InboundGauge {
    pub fn new(max_frames: usize, max_bytes: usize) -> Arc<InboundGauge> {
        Arc::new(InboundGauge { frames: AtomicUsize::new(0), bytes: AtomicUsize::new(0), max_frames, max_bytes })
    }

    /// 프레임 하나(`n` 바이트)를 들인다 — 들이면 상한을 넘을 때는 들이지 않고 false
    fn admit(&self, n: usize) -> bool {
        let f = self.frames.fetch_add(1, Ordering::SeqCst) + 1;
        let b = self.bytes.fetch_add(n, Ordering::SeqCst) + n;
        if f > self.max_frames || b > self.max_bytes {
            self.release(n);
            return false;
        }
        true
    }

    fn release(&self, n: usize) {
        self.frames.fetch_sub(1, Ordering::SeqCst);
        self.bytes.fetch_sub(n, Ordering::SeqCst);
    }

    /// 지금 대기열에 있는 (프레임 수, 바이트)
    pub fn pending(&self) -> (usize, usize) {
        (self.frames.load(Ordering::SeqCst), self.bytes.load(Ordering::SeqCst))
    }
}

/// 중계 서버가 보낸 텍스트 프레임(바이트 그대로). 코어가 처리하고 놓으면(drop) 받기 대기열 몫을 돌려준다
pub struct RelayFrame {
    text: String,
    gauge: Option<Arc<InboundGauge>>,
}

impl std::ops::Deref for RelayFrame {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

/// 시험·직접 만든 프레임 — 대기열 몫이 없다
impl From<String> for RelayFrame {
    fn from(text: String) -> RelayFrame {
        RelayFrame { text, gauge: None }
    }
}

impl From<&str> for RelayFrame {
    fn from(text: &str) -> RelayFrame {
        RelayFrame { text: text.to_string(), gauge: None }
    }
}

impl Drop for RelayFrame {
    fn drop(&mut self) {
        if let Some(g) = self.gauge.take() {
            g.release(self.text.len());
        }
    }
}

/// 받기 대기열이 넘쳐 끊었을 때의 사유 앞머리
pub const FLOOD: &str = "받기 대기열 넘침";

/// 코어 스레드로 들어오는 사건
pub enum Inbound {
    /// 중계 서버가 보낸 텍스트 프레임(그대로) — 받기 대기열 몫을 붙잡고 있다
    RelayText(RelayFrame),
    /// 중계 연결이 끊김(사유 · 신호)
    RelayDown(String, Cut),
    /// 직접 통로의 데이터 채널이 열림(PC 준비 신호는 엔진이 보낸다)
    Opened { key: i64, tx: Arc<dyn FrameTx>, meta: DirectMeta },
    /// 직접 통로로 받은 Noise 프레임(1바이트 깨우기·준비 신호는 엔진이 버린다)
    Frame { key: i64, bytes: Vec<u8> },
    Closed { key: i64, why: CloseWhy },
    /// 클라이언트에게 보낼 직접 연결 신호(`p2p_answer`·`p2p_cand`·`p2p_close`) — 그 기기의 중계 Noise 통로 안으로
    Signal { relay_ch: i64, pid: String, msg: Value },
    /// 시도가 끝남(열렸든 아니든) — 받아들이기 몫을 푼다
    AttemptEnded { sid: String },
    /// 공유 상태가 바뀜 — 둘러보기
    Kick,
}

// ── 중계로 나가는 쪽 ────────────────────────────────────────────────────────────

/// 코어 → 중계 서버. 운영은 [`RelayConn`], 시험은 기록용 구현.
pub trait RelaySink {
    fn send_text(&mut self, text: String) -> Result<(), String>;
    /// 정상 종료(설정이 바뀌어 다시 붙을 때) — 닫기 프레임을 보낸다. 오류로 끝날 때는 부르지 않는다(예전과 같다)
    fn close(&mut self);
    /// 아직 소켓으로 나가지 않은 바이트(대기열) — 코어가 새 요청을 `busy` 로 돌릴지 정한다. 기록용 구현은 0
    fn backlog(&self) -> usize {
        0
    }
    /// 대기열 상한(바이트, 설정값) — 넘으면 `send_text` 가 빠질 때까지 기다린다(역압)
    fn set_queue_max(&mut self, _bytes: usize) {}
}

/// 중계 송신 대기열의 기본 상한(바이트, 설정 `p2p::SETTING_RELAY_QUEUE_MAX`). 넘으면 보내는 쪽(코어)이 빠질 때까지 기다린다 —
/// 0.10.1 의 블로킹 소켓 쓰기와 같은 역압(프레임을 버리지 않는다: 중계 프레임 하나가 Noise 메시지 하나라 버리면 순서가 깨진다)
pub const RELAY_QUEUE_MAX_DEFAULT: usize = 16 * 1024 * 1024;
/// 대기열에 둘 수 있는 프레임 수(작은 프레임이 쌓여도 끝이 있게)
const RELAY_QUEUE_FRAMES: usize = 4096;

/// 중계·직접 연결이 쓰는 tokio 실행기(쉬는 동안 CPU 0 — 작업자 2개가 잠든다)
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("relay-rt")
            .enable_all()
            .build()
            .expect("relay runtime")
    })
}

enum Out {
    Text(String),
    Close,
}

/// 중계 웹소켓(tokio-tungstenite) — 읽기·쓰기를 한 작업이 맡고, 받은 텍스트는 코어 채널로 바로 넘긴다.
/// 송신 대기열은 상한이 있다(바이트·프레임 수): 넘으면 `send_text` 가 빠질 때까지(최대 `IO_TIMEOUT`) 기다리고,
/// 그래도 안 빠지면 끊긴 것으로 본다(예전 쓰기 제한 시간 15초와 같은 결과 — 다시 붙는다)
pub struct RelayConn {
    out: tokio::sync::mpsc::Sender<Out>,
    /// 대기열에 있는(아직 소켓으로 넘기지 않은) 텍스트 바이트
    queued: Arc<AtomicUsize>,
    max_bytes: usize,
    wait: Duration,
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 예전 블로킹 소켓의 읽기·쓰기 제한(15초)과 같은 값 — 핸드셰이크·한 번의 보내기에 건다
const IO_TIMEOUT: Duration = Duration::from_secs(15);

impl RelayConn {
    /// 실패하면 (사유, 끊김 신호)
    pub fn connect(host: &str, inbound: mpsc::Sender<Inbound>) -> Result<RelayConn, (String, Cut)> {
        // 오프라인 스위치 — 이름 풀기(DNS)도 하지 않는다. 망이 없는 것과 같은 끊김 신호
        crate::net_gate::check().map_err(|e| (e, Cut::Dns))?;
        let addr = (host, 443)
            .to_socket_addrs()
            .map_err(|e| (format!("주소를 찾지 못함: {e}"), Cut::Dns))?
            .next()
            .ok_or_else(|| ("주소 없음".to_string(), Cut::Dns))?;
        Self::connect_to(&format!("wss://{host}/v1/relay/ws"), addr, inbound)
    }

    /// `url` 은 운영에서 늘 `wss://` — 시험만 로컬 `ws://` 목업 서버를 쓴다.
    pub fn connect_to(url: &str, addr: SocketAddr, inbound: mpsc::Sender<Inbound>) -> Result<RelayConn, (String, Cut)> {
        Self::connect_limited(url, addr, inbound, InboundGauge::new(INBOUND_MAX_FRAMES, INBOUND_MAX_BYTES))
    }

    /// 받기 대기열 상한을 정해 붙는다(시험은 작은 상한으로)
    fn connect_limited(url: &str, addr: SocketAddr, inbound: mpsc::Sender<Inbound>, gauge: Arc<InboundGauge>) -> Result<RelayConn, (String, Cut)> {
        use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
        // 오프라인 스위치 — 소켓을 만들기 전에(주소와 무관하게: 중계 접속은 바깥 연결 용도다)
        crate::net_gate::check().map_err(|e| (e, Cut::Dns))?;
        let url = url.to_string();
        let ws = runtime().block_on(async move {
            let tcp = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect(addr))
                .await
                .map_err(|_| ("연결 실패: 시간 초과".to_string(), Cut::Unknown))?
                .map_err(|e| (format!("연결 실패: {e}"), Cut::Io(e.kind())))?;
            tcp.set_nodelay(true).ok();
            let cfg = WebSocketConfig { max_message_size: Some(2 * 1024 * 1024), max_frame_size: Some(2 * 1024 * 1024), ..Default::default() };
            let (ws, _) = tokio::time::timeout(IO_TIMEOUT * 2, tokio_tungstenite::client_async_tls_with_config(url.as_str(), tcp, Some(cfg), None))
                .await
                .map_err(|_| ("웹소켓 연결 실패: 시간 초과".to_string(), Cut::Unknown))?
                .map_err(|e| (format!("웹소켓 연결 실패: {e}"), cut_of_ws(&e)))?;
            Ok::<_, (String, Cut)>(ws)
        })?;
        let (tx, rx) = tokio::sync::mpsc::channel(RELAY_QUEUE_FRAMES);
        let queued = Arc::new(AtomicUsize::new(0));
        runtime().spawn(relay_io(ws, rx, inbound, queued.clone(), gauge));
        Ok(RelayConn { out: tx, queued, max_bytes: RELAY_QUEUE_MAX_DEFAULT, wait: IO_TIMEOUT })
    }

    /// 대기열에 자리가 날 때까지 기다렸다 넣는다(`deadline` 까지). 넣으면 Ok
    fn enqueue(&self, mut item: Out, deadline: Instant) -> Result<(), String> {
        use tokio::sync::mpsc::error::TrySendError;
        loop {
            match self.out.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Closed(_)) => return Err(format!("{SEND_FAIL}: 연결 끊김")),
                Err(TrySendError::Full(back)) => {
                    if Instant::now() >= deadline {
                        return Err(format!("{SEND_FAIL}: 시간 초과(보내기 대기열이 비지 않음)"));
                    }
                    item = back;
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    #[cfg(test)]
    fn set_wait_for_test(&mut self, wait: Duration) {
        self.wait = wait;
    }
}

async fn relay_io<S>(
    ws: tokio_tungstenite::WebSocketStream<S>,
    mut out: tokio::sync::mpsc::Receiver<Out>,
    inbound: mpsc::Sender<Inbound>,
    queued: Arc<AtomicUsize>,
    gauge: Arc<InboundGauge>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut sink, mut stream) = ws.split();
    loop {
        tokio::select! {
            m = stream.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    // 받기 대기열 상한 — 코어가 따라 읽지 못할 만큼 쌓이면 더 받지 않고 끊는다(작업자 스레드를 막지 않게 기다리지 않는다)
                    if !gauge.admit(t.len()) {
                        let (f, b) = gauge.pending();
                        let _ = inbound.send(Inbound::RelayDown(format!("{FLOOD}: 프레임 {f}개·{b}바이트 — 다시 붙음"), Cut::Flood));
                        let _ = tokio::time::timeout(Duration::from_secs(1), sink.send(Message::Close(None))).await;
                        break;
                    }
                    if inbound.send(Inbound::RelayText(RelayFrame { text: t, gauge: Some(gauge.clone()) })).is_err() {
                        break; // 코어가 끝남
                    }
                }
                Some(Ok(Message::Close(_))) => {
                    let _ = inbound.send(Inbound::RelayDown("중계가 연결을 닫음".into(), Cut::CloseFrame));
                    break;
                }
                Some(Ok(_)) => {} // 웹소켓 ping 의 pong 은 읽기 때 라이브러리가 보낸다(예전과 같다)
                Some(Err(e)) => {
                    let _ = inbound.send(Inbound::RelayDown(format!("연결 끊김: {e}"), cut_of_ws(&e)));
                    break;
                }
                None => {
                    let _ = inbound.send(Inbound::RelayDown("연결 끊김".into(), Cut::PeerClosed));
                    break;
                }
            },
            o = out.recv() => match o {
                Some(Out::Text(t)) => {
                    let n = t.len();
                    let r = tokio::time::timeout(IO_TIMEOUT, sink.send(Message::Text(t))).await;
                    queued.fetch_sub(n, Ordering::SeqCst); // 소켓으로 넘겼다(또는 실패 — 어느 쪽이든 대기열에서 빠졌다)
                    match r {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            let _ = inbound.send(Inbound::RelayDown(format!("{SEND_FAIL}: {e}"), Cut::SendFailed));
                            break;
                        }
                        Err(_) => {
                            let _ = inbound.send(Inbound::RelayDown(format!("{SEND_FAIL}: 시간 초과"), Cut::SendFailed));
                            break;
                        }
                    }
                }
                Some(Out::Close) => {
                    let _ = tokio::time::timeout(Duration::from_secs(2), sink.send(Message::Close(None))).await;
                    break;
                }
                // 코어가 오류로 끝남 — 예전처럼 닫기 프레임 없이 끊는다
                None => break,
            }
        }
    }
}

impl RelaySink for RelayConn {
    /// 보내는 글은 바꾸지 않는다(바이트 그대로) — 대기열이 상한을 넘었으면 빠질 때까지 기다린 뒤 넣는다(역압).
    /// 대기열이 비어 있으면 상한보다 큰 글 하나도 넣는다(중계 프레임 한도 2 MiB 는 그대로)
    fn send_text(&mut self, text: String) -> Result<(), String> {
        let n = text.len();
        let deadline = Instant::now() + self.wait;
        loop {
            let q = self.queued.load(Ordering::SeqCst);
            if q == 0 || q.saturating_add(n) <= self.max_bytes {
                break;
            }
            if self.out.is_closed() {
                return Err("보내기 실패: 연결 끊김".into());
            }
            if Instant::now() >= deadline {
                return Err("보내기 실패: 시간 초과(보내기 대기열이 비지 않음)".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.queued.fetch_add(n, Ordering::SeqCst);
        self.enqueue(Out::Text(text), deadline).inspect_err(|_| {
            self.queued.fetch_sub(n, Ordering::SeqCst);
        })
    }
    fn close(&mut self) {
        let _ = self.enqueue(Out::Close, Instant::now() + Duration::from_secs(2));
    }
    fn backlog(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }
    fn set_queue_max(&mut self, bytes: usize) {
        self.max_bytes = bytes.max(64 * 1024);
    }
}

// ── 중계 v1 프레임(바이트 그대로 — 키 순서까지) ───────────────────────────────────

pub fn frame_host(secret_b64: &str, app: &str) -> String {
    serde_json::json!({"t": "host", "v": 1, "secret": secret_b64, "app": app}).to_string()
}
/// 계정에 등록한 PC 의 host(계약 §4) — v1 host 에 `env_auth`(환경 토큰)·`links`(원격으로 새 기기 들이기 0/1)만 더한다.
/// 계정이 없으면 늘 [`frame_host`](v1 바이트 그대로)
pub fn frame_host_env(secret_b64: &str, app: &str, env_auth: &str, links: bool) -> String {
    serde_json::json!({"t": "host", "v": 1, "secret": secret_b64, "app": app, "env_auth": env_auth, "links": links as u8}).to_string()
}
pub fn frame_d(ch: i64, d_b64: &str) -> String {
    serde_json::json!({"t": "d", "ch": ch, "d": d_b64}).to_string()
}
pub fn frame_close(ch: i64) -> String {
    serde_json::json!({"t": "close", "ch": ch}).to_string()
}
pub fn frame_ping() -> String {
    serde_json::json!({"t": "ping"}).to_string()
}

// ── 재전송 중복 방지(`xid1`, 설계 §7-6) ──────────────────────────────────────────

pub const XID_TTL: Duration = Duration::from_secs(10 * 60);
pub const XID_PER_DEVICE: usize = 256;
/// 기억할 응답 하나의 최대 크기(설정 기본값 — `p2p::xid_limits`). 넘는 응답은 기억하지 않는다(다시 보내면 새로 처리)
pub const XID_ENTRY_MAX: usize = 8 * 1024;
/// 기기 하나가 붙잡을 수 있는 기억 바이트 합(설정 기본값). 넘으면 오래된 것부터 버린다
pub const XID_DEVICE_BYTES: usize = 64 * 1024;
/// 재전송 중복 방지가 **필요한** 쓰기 메서드만 기억한다(설계 §7-6 — `x` 필수·권장). 읽기(`sessions`·`chat`·`turn`·`tag_list`·
/// `sched_list`·`devices`)·`att_get` 은 다시 보내면 새로 처리하고(옛 응답·큰 문서를 붙잡지 않는다), `reply`·`sched_add`·`att` 은
/// `rid` 로, `read`·`sched_warn_off`·`unpair` 는 그대로 다시 보내도 같다. `offer_bind` 는 응답에 비밀(`s`)이 있어 기억하지 않는다.
/// 기억하는 것은 **응답**과 요청 본문의 digest(SHA-256)뿐이다 — `env_enroll` 의 일회 코드·`permit_refresh`·`claim` 의 허가증(요청 쪽 비밀)
/// 원문은 남지 않는다(응답은 `{}`·작은 값).
/// `permit_refresh`(0.12.0, 설계 R18 의 9종에 더한 10번째): 실제 검증기는 같은 허가증(`jti`)을 두 번 받지 않는다 — 직접 통로에서 응답을 잃고
/// 중계로 **같은 요청**(같은 `x`·같은 허가증)을 다시 보낸 것을 `replay` 로 거절해 그 기기의 통로를 모두 닫지 않게, 처음 성공을 돌려준다(다시
/// 기록하지 않으니 최근성은 늘지 않는다). 키에 요청 본문 digest 가 있어 **같은 `x` 라도 다른 허가증(쓰레기·상한을 낮춘 것)은 새로 검증한다**
/// `session_tidy`·`session_undo`(0.13.0, caps `sess1`): 응답을 잃고 다시 보낸 실행이 `conflict`·"되돌릴 것 없음"으로 보이지 않게 처음 성공을 돌려준다.
/// `session_tidy` 는 실행(`plan`)만 — 미리보기(`dry`)는 연결 스레드가 `sess_rpc::read_only` 로 뺀다
/// `img_decide`(0.13.0, caps `imgreq1`): 응답을 잃고 다시 보낸 허용·거부가 `img_closed` 로 보이지 않게 처음 성공을 돌려준다(응답은 `{id, state}`)
/// `dlg_decide`(0.13.0, caps `dlgreq1`): 작업 위임의 허용·거부 — `img_decide` 와 같은 까닭(응답은 `{id, state}`)
/// `prompt_decide`(0.14.0, caps `perm1`): 허용 확인·질문 답 — 응답을 잃고 다시 보낸 답이 `perm_closed` 로 보이지 않게(응답은 `{id, state}`)
/// `cmd_run`(0.14.0, caps `cmd1`): 대화 압축·비우기 시작 — 응답을 잃고 다시 보낸 같은 요청이 두 번 돌거나 `cmd_running` 으로 보이지 않게(응답은 `{sid, cmd, state}`)
pub const XID_METHODS: &[&str] = &[
    "sched_edit",
    "sched_cancel",
    "sched_act",
    "manage",
    "tidy",
    "tag_set",
    "device_set",
    "claim",
    "env_enroll",
    "permit_refresh",
    "session_tidy",
    "session_undo",
    "img_decide",
    "dlg_decide",
    "prompt_decide",
    "cmd_run",
    "session_ctl_set",
];

struct XidEntry {
    x: String,
    m: String,
    /// 요청 본문(`p`)의 digest — 같은 `x` 에 다른 내용이 오면 새 요청으로 본다
    d: [u8; 32],
    at: Instant,
    resp: Value,
    size: usize,
}

/// `(pid, x, 메서드, 요청 본문 digest)` → 처음 성공 응답. 통로와 무관 — 직접 통로에서 보낸 요청의 응답을 잃고 중계로 **같은 요청**을 다시 보내도
/// 한 번만 적용된다. 쓰기 메서드([`XID_METHODS`])의 작은 성공 응답만 · 기기당 개수·바이트 상한 · 10분
#[derive(Default)]
pub struct XidCache {
    by_pid: HashMap<String, VecDeque<XidEntry>>,
}

impl XidCache {
    pub fn valid(x: &Value) -> Option<&str> {
        x.as_str().filter(|s| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)))
    }
    /// 이 메서드의 응답을 기억하나(재전송 보호가 필요한 쓰기만)
    pub fn cacheable(m: &str) -> bool {
        XID_METHODS.contains(&m)
    }
    /// 요청 본문(`p`)의 digest = SHA-256(받은 키 순서 그대로의 JSON 직렬화). 재전송은 같은 바이트를 다시 보낸다
    pub fn digest(p: &Value) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(serde_json::to_vec(p).unwrap_or_default()).into()
    }
    /// 같은 기기·같은 x·**같은 메서드·같은 본문**의 기억(다른 메서드에 같은 x 를 써도, 같은 x 에 다른 내용을 실어도 엉뚱한 응답을 돌려주지 않는다)
    pub fn get(&mut self, pid: &str, x: &str, m: &str, d: &[u8; 32]) -> Option<Value> {
        let q = self.by_pid.get_mut(pid)?;
        while q.front().is_some_and(|e| e.at.elapsed() > XID_TTL) {
            q.pop_front();
        }
        q.iter().find(|e| e.x == x && e.m == m && &e.d == d).map(|e| e.resp.clone())
    }
    /// 기억한다 — 응답이 `entry_max` 보다 크면 기억하지 않는다(거짓). 같은 `x` 의 앞 기억은 바꾼다. 기기당 개수(256)·바이트(`device_max`)를 넘으면
    /// 오래된 것부터 버린다
    #[allow(clippy::too_many_arguments)]
    pub fn put(&mut self, pid: &str, x: &str, m: &str, d: [u8; 32], resp: Value, entry_max: usize, device_max: usize) -> bool {
        let size = serde_json::to_vec(&resp).map(|v| v.len()).unwrap_or(usize::MAX);
        let fits = size <= entry_max && size <= device_max;
        if !fits && !self.by_pid.contains_key(pid) {
            return false;
        }
        let q = self.by_pid.entry(pid.to_string()).or_default();
        q.retain(|e| e.x != x && e.at.elapsed() <= XID_TTL);
        if fits {
            q.push_back(XidEntry { x: x.to_string(), m: m.to_string(), d, at: Instant::now(), resp, size });
        }
        let mut bytes: usize = q.iter().map(|e| e.size).sum();
        while q.len() > XID_PER_DEVICE || bytes > device_max {
            let Some(e) = q.pop_front() else { break };
            bytes -= e.size;
        }
        if q.is_empty() {
            self.by_pid.remove(pid);
        }
        fits
    }
    /// 이 기기가 붙잡은 기억 바이트(시험·관측)
    pub fn bytes(&self, pid: &str) -> usize {
        self.by_pid.get(pid).map(|q| q.iter().map(|e| e.size).sum()).unwrap_or(0)
    }
    pub fn forget(&mut self, pid: &str) {
        self.by_pid.remove(pid);
    }
}

// ── 기기별 연결 경로(기기 목록 배지) ─────────────────────────────────────────

/// `relay_paths` 명령이 돌려주는 기기 하나의 경로. 기기 목록이 `pid` 로 맞춰 그린다.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct PathInfo {
    pub pid: String,
    /// `direct` · `lan` · `relay`(서버 경유 — 텍스트만) · `offline`
    pub path: String,
    /// 지금 경로가 된 때(ISO)
    pub since: String,
    /// 바로 앞 경로
    pub last_path: Option<String>,
    /// 마지막으로 직접 연결이었던 때
    pub last_direct_at: Option<String>,
    /// 서버 경유 중 첨부(`att` 올리기·`att_get` 보기)를 텍스트 전용으로 거절한 마지막 때·횟수·메서드(앱이 켜진 동안, 화면 안내용)
    pub blocked_at: Option<String>,
    pub blocked_n: u32,
    pub blocked_m: Option<String>,
}

#[derive(Default)]
pub struct PathBook {
    map: HashMap<String, PathInfo>,
}

impl PathBook {
    /// 기기의 지금 경로를 적는다 — 경로가 **바뀌었으면** 참(권한 미러를 깨운다)
    pub fn set(&mut self, pid: &str, path: &str) -> bool {
        let now = crate::time::now_iso();
        let e = self.map.entry(pid.to_string()).or_insert_with(|| PathInfo {
            pid: pid.to_string(),
            path: "offline".into(),
            since: now.clone(),
            last_path: None,
            last_direct_at: None,
            blocked_at: None,
            blocked_n: 0,
            blocked_m: None,
        });
        if matches!(path, "direct" | "lan") {
            e.last_direct_at = Some(now.clone());
        }
        if e.path != path {
            e.last_path = Some(std::mem::replace(&mut e.path, path.to_string()));
            e.since = now;
            return true;
        }
        false
    }
    pub fn get(&self, pid: &str) -> Option<&PathInfo> {
        self.map.get(pid)
    }
    /// 텍스트 전용으로 첨부 요청을 거절했다(기록만 — 판정은 부르는 쪽이 이미 했다). 경로 기록이 없으면 지금 경로(중계)로 만든다
    pub fn note_blocked(&mut self, pid: &str, m: &str) {
        if !self.map.contains_key(pid) {
            let _ = self.set(pid, "relay");
        }
        if let Some(e) = self.map.get_mut(pid) {
            e.blocked_at = Some(crate::time::now_iso());
            e.blocked_n = e.blocked_n.saturating_add(1);
            e.blocked_m = Some(if m == "att" { "att" } else { "att_get" }.to_string());
        }
    }
    /// 모두 끊김으로 — 하나라도 바뀌었으면 참
    pub fn all_offline(&mut self) -> bool {
        let pids: Vec<String> = self.map.keys().cloned().collect();
        let mut changed = false;
        for p in pids {
            changed |= self.set(&p, "offline");
        }
        changed
    }
    pub fn forget(&mut self, pid: &str) {
        self.map.remove(pid);
    }
    pub fn snapshot(&self) -> Vec<PathInfo> {
        let mut v: Vec<PathInfo> = self.map.values().cloned().collect();
        v.sort_by(|a, b| a.pid.cmp(&b.pid));
        v
    }
}

/// 서버 `ready` 가 알려 준 것(새 필드는 `env_auth` 를 보낸 host 에만 온다 — 계약 §4. v1 `ready` 에는 없다)
#[derive(Default, Clone, Debug)]
pub struct ServerInfo {
    /// 서버 시각 − 이 PC 시각(초) — 허가증 시계 보정. `ready.now` 가 있을 때만
    pub offset_s: Option<i64>,
    /// `ready.env` 가 있고 `env_err` 가 없다 — env host 로 묶임(단독 PC 는 false)
    pub env_bound: bool,
    /// `ready.p2p` 가 있고 0 이 아니다. 그 뒤 `note p2p_off` 가 오면 false(낮추기 전용 — 다시 켜는 것은 다음 `ready` 뿐)
    pub p2p_ok: bool,
}

impl ServerInfo {
    /// [`super::p2p::p2p_enabled`] 의 서버 쪽 조건(env 묶음 ∧ 킬 스위치 꺼짐)
    pub fn direct_ok(&self) -> bool {
        self.env_bound && self.p2p_ok
    }
    /// `ready` 프레임을 읽는다(모르는·빠진 필드는 안전 쪽 — 직접 연결 꺼짐)
    pub fn from_ready(v: &Value, local_now_s: i64) -> ServerInfo {
        let env_bound = v["env"].as_str().is_some_and(|s| !s.is_empty()) && v.get("env_err").is_none_or(|e| e.is_null());
        ServerInfo {
            offset_s: v["now"].as_i64().map(|n| n - local_now_s),
            env_bound,
            p2p_ok: env_bound && v["p2p"].as_i64().is_some_and(|p| p != 0),
        }
    }
}

/// 중계 스레드의 전송 계층 상태 — `Shared::net` 에 둔다(기기 목록 화면이 경로를 읽는다)
pub struct Net {
    /// 기기별 지금 경로(`relay_paths`)
    pub paths: PathBook,
    pub server: ServerInfo,
    pub xid: XidCache,
    pub adm: super::p2p::Admission,
    /// 받아들인 `p2p_offer` — sid → 시도
    pub attempts: HashMap<String, super::p2p::Attempt>,
    pub timers: Timers,
    pub stats: Arc<EngineStats>,
    /// 기기 출처·허가증·보류 판정 — 기본 [`super::p2p::GrantGate`](v15 기기 행). 시험이 바꿔 끼울 수 있다
    pub gate: Arc<dyn super::p2p::DeviceGate>,
    pub next_direct: u32,
    /// 받아들이기 몫의 시계 기준
    pub t0: Instant,
    /// 서버가 `open{via:"env"}` 로 알린 중계 통로(계정 경로 `join v2`) — 기기 출처와 무관하게 텍스트 전용(낮추기 신호로만, R16)
    pub env_chans: HashSet<i64>,
    /// 중계 송신 대기열 바이트(코어가 프레임을 받을 때마다 적는다) — 설정값을 넘으면 새 요청을 `busy` 로
    pub relay_backlog: usize,
    /// env 묶음이 **성립하지 않은 이유**(마지막 `ready` 기준, 낮추기 신호 — 진단·시험). None = 묶임(또는 아직 `ready` 전). [`env_hold_of`] ·
    /// `v1_host`(이번 연결의 host 에 `env_auth` 를 싣지 않았는데 서버가 env 를 알림 — 계정 연결) · `env_changed`(이 PC 의 계정 연결이 바뀜)
    pub env_hold: Option<&'static str>,
    /// 정상 종료 중인 직접 통로 — 시도 번호(직접 통로 번호) → 닫기 시작한 때. 기기가 스스로 해제(`unpair`)한 직접 통로가
    /// 그 응답을 다 보내고 스스로 닫히도록([`DRAIN_MAX`] 까지) 기기 닫기(`close_devices`)·기기 조건 점검(`direct_tick`)이 먼저 끊지 않는다.
    /// 킬 스위치(서버 `p2p_off`·PC 설정 끔·env 묶음 풀림)는 그대로 즉시 끊는다. 시도가 끝나면(`AttemptEnded`) 지운다
    pub draining: HashMap<i64, Instant>,
    #[cfg(test)]
    pub test_loopback: bool,
}

impl Net {
    /// 그 시도가 정상 종료 유예 중인가([`DRAIN_MAX`] 안 — 넘으면 다시 평소처럼 끊는다)
    pub fn draining(&self, key: i64) -> bool {
        self.draining.get(&key).is_some_and(|t| t.elapsed() < DRAIN_MAX)
    }

    /// env 묶음을 내린다(낮추기만 — 다시 묶는 것은 다음 `ready` 뿐). 직접 연결의 서버 쪽 조건([`ServerInfo::direct_ok`])이 함께 꺼진다
    pub fn lower_env(&mut self, why: &'static str) {
        self.server.env_bound = false;
        self.server.p2p_ok = false;
        self.env_hold = Some(why);
    }
}

/// `ready` 의 env 묶음을 **이 PC 의 로컬 값**과 대조한다(R17 — 서버 `ready.env` 만으로는 묶이지 않는다, 서버는 끄기만).
/// `local_env` = 이 PC 가 계정에 등록한 환경 id(묶인 계정까지 있을 때만 — `p2p::local_env_bound`). 묶이면 None, 아니면 이유:
/// `server_err`(`env_err`) · `standalone`(`env` 없음 — v1 `ready`·단독 PC) · `no_local_env`(서버는 env 를 말했지만 이 PC 엔 없음) ·
/// `env_mismatch`(이 PC 의 환경 id 와 다름 — 악의적·잘못된 서버, 다른 PC 의 환경)
pub fn env_hold_of(v: &Value, local_env: Option<&str>) -> Option<&'static str> {
    if v.get("env_err").is_some_and(|e| !e.is_null()) {
        return Some("server_err");
    }
    match (v["env"].as_str().filter(|s| !s.is_empty()), local_env) {
        (None, _) => Some("standalone"),
        (Some(_), None) => Some("no_local_env"),
        (Some(e), Some(l)) if e != l => Some("env_mismatch"),
        _ => None,
    }
}

impl Default for Net {
    fn default() -> Self {
        Net {
            paths: PathBook::default(),
            server: ServerInfo::default(),
            xid: XidCache::default(),
            adm: super::p2p::Admission::default(),
            attempts: HashMap::new(),
            timers: Timers::default(),
            stats: Arc::new(EngineStats::default()),
            gate: Arc::new(super::p2p::GrantGate),
            next_direct: 1,
            t0: Instant::now(),
            env_chans: HashSet::new(),
            relay_backlog: 0,
            env_hold: None,
            draining: HashMap::new(),
            #[cfg(test)]
            test_loopback: false,
        }
    }
}

impl Net {
    /// 같은 프로세스 안 두 peer 시험만 루프백 후보를 쓴다(운영은 늘 거짓)
    pub fn loopback_ok(&self) -> bool {
        #[cfg(test)]
        {
            self.test_loopback
        }
        #[cfg(not(test))]
        {
            false
        }
    }
}

/// 직접 연결 타이머(설계 §2-1·§7-5 — PC 쪽 값). 시험은 짧게 바꾼다.
#[derive(Clone, Debug)]
pub struct Timers {
    /// 직접 통로 무수신(쉬는 중 `ping` 10초 × 3) → 닫음. ping 도 받은 것으로 센다(리뷰 r3.6)
    pub direct_idle: Duration,
    /// offer 를 받고 채널이 열리기까지(answer 대기 5초 + answer 뒤 8초 + 여유) — 넘으면 시도를 닫는다
    pub attempt_open: Duration,
    /// PC 준비 신호 간격·횟수(200ms × 15 = 3초)
    pub ready_every: Duration,
    pub ready_max: u32,
}

impl Default for Timers {
    fn default() -> Self {
        Timers { direct_idle: Duration::from_secs(30), attempt_open: Duration::from_secs(15), ready_every: Duration::from_millis(200), ready_max: 15 }
    }
}

/// 시험·관측용 카운터 — 꺼짐이면 PeerConnection(=UDP 소켓)을 하나도 만들지 않는다는 것을 시험이 본다
#[derive(Default, Debug)]
pub struct EngineStats {
    pub built: AtomicUsize,
    pub live: AtomicUsize,
}

impl EngineStats {
    pub fn built(&self) -> usize {
        self.built.load(Ordering::SeqCst)
    }
    pub fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chan_key_bands_do_not_overlap() {
        assert_eq!(ChanKey::Relay(7).as_i64(), 7);
        assert_eq!(ChanKey::Direct(3).as_i64(), (1 << 40) + 3);
        assert_eq!(ChanKey::of((1 << 40) + 3), ChanKey::Direct(3));
        assert_eq!(ChanKey::of(1), ChanKey::Relay(1));
        assert!(is_direct(DIRECT_BASE) && !is_direct(DIRECT_BASE - 1));
        assert_eq!(Path::Direct { lan: true }.label(), "lan");
        assert_eq!(CloseWhy::parse("off"), Some(CloseWhy::Off));
        assert_eq!(CloseWhy::parse("x"), None);
    }

    /// v1 프레임 문자열 — 0.10.1 이 보내던 것과 글자 하나까지 같아야 한다(키 순서 포함)
    #[test]
    fn v1_frames_are_byte_identical() {
        assert_eq!(frame_host("c2VjcmV0", "0.10.1"), r#"{"t":"host","v":1,"secret":"c2VjcmV0","app":"0.10.1"}"#);
        assert_eq!(frame_d(12, "AAAA"), r#"{"t":"d","ch":12,"d":"AAAA"}"#);
        assert_eq!(frame_close(3), r#"{"t":"close","ch":3}"#);
        assert_eq!(frame_ping(), r#"{"t":"ping"}"#);
    }

    #[test]
    fn xid_cache_ttl_cap_and_validation() {
        let mut c = XidCache::default();
        let (em, dm) = (XID_ENTRY_MAX, XID_DEVICE_BYTES);
        let d = XidCache::digest(&serde_json::json!({"sid": "s1"}));
        assert!(c.get("p", "x1", "manage", &d).is_none());
        assert!(c.put("p", "x1", "manage", d, serde_json::json!({"ok": true}), em, dm));
        assert_eq!(c.get("p", "x1", "manage", &d).unwrap()["ok"], true);
        assert!(c.get("p", "x1", "tidy", &d).is_none(), "같은 x 라도 다른 메서드에는 돌려주지 않는다");
        assert!(c.get("q", "x1", "manage", &d).is_none(), "기기마다 따로");
        // 같은 x·같은 메서드라도 요청 본문이 다르면 새 요청(다른 허가증은 새로 검증)
        let other = XidCache::digest(&serde_json::json!({"sid": "s2"}));
        assert!(c.get("p", "x1", "manage", &other).is_none(), "본문 digest 가 다르면 돌려주지 않는다");
        assert_ne!(d, other);
        assert_eq!(XidCache::digest(&serde_json::json!({"sid": "s1"})), d, "같은 본문은 같은 digest");
        for i in 0..300 {
            c.put("p", &format!("k{i}"), "manage", d, serde_json::json!(i), em, dm);
        }
        assert!(c.get("p", "x1", "manage", &d).is_none(), "기기당 256개");
        assert_eq!(c.get("p", "k299", "manage", &d).unwrap(), 299);
        // 쓰기 메서드만 — 읽기·첨부 받기는 기억하지 않는다
        // permit_refresh: 실제 검증기의 jti 재사용 거절과 만나 재전송이 통로를 닫지 않게 기억한다(응답 `{}` — 비밀 없음)
        for m in ["manage", "tidy", "tag_set", "sched_edit", "sched_cancel", "sched_act", "device_set", "claim", "env_enroll", "permit_refresh"] {
            assert!(XidCache::cacheable(m), "{m}");
        }
        for m in ["sessions", "chat", "turn", "tag_list", "sched_list", "devices", "att_get", "att", "hello", "offer_bind", "unpair"] {
            assert!(!XidCache::cacheable(m), "{m}");
        }
        // 큰 응답은 기억하지 않는다 · 기기당 바이트 상한
        let mut c = XidCache::default();
        assert!(!c.put("p", "big", "manage", d, serde_json::json!("x".repeat(9000)), em, dm), "8 KiB 넘는 응답");
        assert_eq!(c.bytes("p"), 0);
        for i in 0..40 {
            assert!(c.put("p", &format!("m{i}"), "manage", d, serde_json::json!("y".repeat(7000)), em, dm));
        }
        assert!(c.bytes("p") <= dm, "기기당 64 KiB: {}", c.bytes("p"));
        assert!(c.get("p", "m0", "manage", &d).is_none() && c.get("p", "m39", "manage", &d).is_some(), "오래된 것부터 버린다");
        // 같은 x 로 큰 응답이 오면 옛 기억도 지운다(다른 응답을 돌려주지 않게)
        assert!(!c.put("p", "m39", "manage", d, serde_json::json!("z".repeat(9000)), em, dm));
        assert!(c.get("p", "m39", "manage", &d).is_none());
        assert!(XidCache::valid(&serde_json::json!("a-b_c.1:2")).is_some());
        assert!(XidCache::valid(&serde_json::json!("")).is_none());
        assert!(XidCache::valid(&serde_json::json!("x".repeat(65))).is_none());
        assert!(XidCache::valid(&serde_json::json!("a b")).is_none());
        assert!(XidCache::valid(&serde_json::json!(5)).is_none());
    }

    #[test]
    fn path_book_tracks_last_and_direct() {
        let mut b = PathBook::default();
        b.set("p", "relay");
        assert_eq!(b.get("p").unwrap().path, "relay");
        assert_eq!(b.get("p").unwrap().last_path.as_deref(), Some("offline"));
        b.set("p", "direct");
        let e = b.get("p").unwrap().clone();
        assert_eq!((e.path.as_str(), e.last_path.as_deref()), ("direct", Some("relay")));
        assert!(e.last_direct_at.is_some());
        b.all_offline();
        assert_eq!(b.get("p").unwrap().path, "offline");
        assert_eq!(b.get("p").unwrap().last_path.as_deref(), Some("direct"));
        assert_eq!(b.snapshot().len(), 1);
        b.forget("p");
        assert!(b.snapshot().is_empty());
    }

    /// 텍스트 전용 첨부 거절 기록(화면 안내용) — 경로는 바꾸지 않고 횟수·종류만 남긴다
    #[test]
    fn path_book_notes_blocked_attachments() {
        let mut b = PathBook::default();
        b.note_blocked("q", "att_get");
        let e = b.get("q").unwrap().clone();
        assert_eq!((e.path.as_str(), e.blocked_n, e.blocked_m.as_deref()), ("relay", 1, Some("att_get")));
        assert!(e.blocked_at.is_some());
        b.set("q", "direct");
        b.note_blocked("q", "att");
        let e = b.get("q").unwrap().clone();
        assert_eq!((e.path.as_str(), e.blocked_n, e.blocked_m.as_deref()), ("direct", 2, Some("att")));
        // 모르는 값은 보기(att_get)로 적는다(메서드 이름을 그대로 옮기지 않는다)
        b.note_blocked("q", "x");
        assert_eq!(b.get("q").unwrap().blocked_m.as_deref(), Some("att_get"));
    }

    /// 실제 웹소켓(로컬 목업 서버, ws://)으로: 연결·보내기·받기·닫기 프레임·끊김 알림.
    #[test]
    fn relay_conn_roundtrip_with_local_server() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let rt = runtime();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        let (got_tx, got_rx) = mpsc::channel::<String>();
        rt.spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(Message::Text(r#"{"t":"ready","room":"R"}"#.into())).await.unwrap();
            while let Some(Ok(m)) = ws.next().await {
                match m {
                    Message::Text(t) => {
                        let _ = got_tx.send(t);
                    }
                    Message::Close(_) => {
                        let _ = got_tx.send("<close>".into());
                        break;
                    }
                    _ => {}
                }
            }
        });
        let (tx, rx) = mpsc::channel();
        let mut c = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx).unwrap();
        c.send_text(frame_host("AA", "t")).unwrap();
        c.send_text(frame_ping()).unwrap();
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Inbound::RelayText(t) => assert_eq!(&*t, r#"{"t":"ready","room":"R"}"#),
            _ => panic!("ready 가 와야 한다"),
        }
        assert_eq!(got_rx.recv_timeout(Duration::from_secs(5)).unwrap(), r#"{"t":"host","v":1,"secret":"AA","app":"t"}"#);
        assert_eq!(got_rx.recv_timeout(Duration::from_secs(5)).unwrap(), r#"{"t":"ping"}"#);
        c.close();
        assert_eq!(got_rx.recv_timeout(Duration::from_secs(5)).unwrap(), "<close>");
    }

    /// 송신 대기열에 상한 — 받는 쪽이 읽지 않으면(느린 업링크) 대기열이 상한에서 멈추고 `send_text` 가 기다리다
    /// (설정 시간) 실패한다(예전 블로킹 쓰기 제한 시간과 같은 결과 — 다시 붙는다). 무한히 쌓이지도, 프레임을 버리지도 않는다
    #[test]
    fn relay_queue_is_bounded_and_applies_backpressure() {
        let rt = runtime();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        rt.spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let _ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await; // 읽지 않는다
        });
        let (tx, _rx) = mpsc::channel();
        let mut c = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx).unwrap();
        const MAX: usize = 1024 * 1024;
        c.set_queue_max(MAX);
        c.set_wait_for_test(Duration::from_millis(300));
        let chunk = "x".repeat(256 * 1024);
        let mut failed = None;
        for i in 0..400 {
            match c.send_text(chunk.clone()) {
                Ok(()) => assert!(c.backlog() <= MAX, "대기열 {}B > 상한", c.backlog()),
                Err(e) => {
                    failed = Some((i, e));
                    break;
                }
            }
        }
        let (i, e) = failed.expect("읽지 않는 상대에게 끝없이 쌓이면 안 된다");
        assert!(e.contains("시간 초과"), "{e}");
        assert!(i > 0, "처음 몇 개는 바로 나간다");
        assert!(c.backlog() <= MAX);
    }

    /// 서버가 끊으면 코어 채널로 곧바로 알린다(폴링 없이)
    #[test]
    fn relay_conn_reports_server_close() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;
        let rt = runtime();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        rt.spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(Message::Close(None)).await.unwrap();
        });
        let (tx, rx) = mpsc::channel();
        let _c = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx).unwrap();
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Inbound::RelayDown(w, cut) => {
                assert_eq!(w, "중계가 연결을 닫음");
                assert_eq!(cut, Cut::CloseFrame, "서버가 닫았다");
            }
            _ => panic!("끊김 알림"),
        }
    }

    /// 끊김 신호를 실제 소켓으로 — 닫기 프레임 없이 서버가 TCP 를 닫음(`PeerClosed`) · 붙을 때 HTTP 503(`Http(503)`) ·
    /// 받는 서버 없음(`Io(ConnectionRefused)`). 이 신호로 첫 다시 붙기를 흩을지 정한다(`client::first_redial_spread`)
    #[test]
    fn relay_drop_signals_come_from_the_socket() {
        use std::io::{Read, Write};
        let rt = runtime();
        // (1) 업그레이드 뒤 서버가 닫기 절차 없이 TCP 를 닫는다
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        rt.spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            drop(ws);
        });
        let (tx, rx) = mpsc::channel();
        let _c = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx).unwrap();
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Inbound::RelayDown(_, cut) => assert_eq!(cut, Cut::PeerClosed),
            _ => panic!("끊김 알림"),
        }
        // (2) 붙을 때 서버가 503 으로 답한다(서버 재시작 중의 앞단)
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = tcp.read(&mut buf);
            let _ = tcp.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        });
        let (tx, _rx) = mpsc::channel();
        let Err((msg, cut)) = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx) else { panic!("503 이면 실패") };
        assert_eq!(cut, Cut::Http(503), "{msg}");
        // (3) 받는 서버가 없다(포트 닫힘)
        let addr = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let (tx, _rx) = mpsc::channel();
        let Err((_, cut)) = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx) else { panic!("닫힌 포트") };
        assert_eq!(cut, Cut::Io(std::io::ErrorKind::ConnectionRefused));
    }

    /// 오프라인 스위치가 켜져 있으면 중계 접속이 소켓도 이름 풀기도 시작하지 않는다 — 로컬 목업 서버의 접속 수가 0.
    /// 스위치 확인을 빼면 목업 서버에 붙어(접속 1) 핸드셰이크 오류로 끝난다
    #[test]
    fn offline_switch_opens_no_relay_socket() {
        let server = crate::net_gate::Counter::start();
        let addr = server.addr;
        let (tx, _rx) = mpsc::channel();
        {
            let _off = crate::net_gate::force(true);
            let Err((msg, cut)) = RelayConn::connect_to(&format!("ws://{addr}/v1/relay/ws"), addr, tx.clone()) else { panic!("오프라인이면 붙지 않는다") };
            assert_eq!((msg.as_str(), cut), (crate::net_gate::NOTE, Cut::Dns));
            let Err((msg, _)) = RelayConn::connect(crate::relay::TEST_HOST, tx.clone()) else { panic!("오프라인이면 붙지 않는다") };
            assert_eq!(msg, crate::net_gate::NOTE, "이름 풀기 전에 멈춘다");
        }
        assert_eq!(server.finish(), 0, "오프라인 — 중계 접속 0");
        // 스위치가 꺼져 있으면 지금처럼 붙으러 간다(닫힌 포트 → 소켓 오류)
        let _on = crate::net_gate::force(false);
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let Err((_, cut)) = RelayConn::connect_to(&format!("ws://{closed}/v1/relay/ws"), closed, tx) else { panic!("닫힌 포트") };
        assert_eq!(cut, Cut::Io(std::io::ErrorKind::ConnectionRefused));
    }

    /// 목업 서버: 붙으면 `n` 개의 텍스트 프레임(`size` 바이트)을 `batch` 개씩 `gap` 간격으로 보낸 뒤, 이 PC 가 연결을 닫을 때까지 읽는다.
    /// 닫힘을 보면 (보낸 수, true) 를 알린다
    fn flood_server(n: usize, size: usize, batch: usize, gap: Duration) -> (SocketAddr, mpsc::Receiver<(usize, bool)>) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let rt = runtime();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        rt.spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let (mut sink, mut stream) = ws.split();
            let body = "x".repeat(size);
            let mut sent = 0;
            for i in 0..n {
                if sink.send(Message::Text(body.clone())).await.is_err() {
                    break;
                }
                sent += 1;
                if (i + 1) % batch == 0 {
                    tokio::time::sleep(gap).await;
                }
            }
            let closed = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match stream.next().await {
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return true,
                        Some(Ok(_)) => {}
                    }
                }
            })
            .await
            .unwrap_or(false);
            let _ = done_tx.send((sent, closed));
        });
        (addr, done_rx)
    }

    /// 보안 점검: 코어가 읽지 못하는 동안 서버가 계속 보내도 받기 대기열은 상한에서 멈춘다 — 넘으면 이 PC 가 소켓을 닫고
    /// `Cut::Flood` 로 알린다(코어는 남은 프레임을 처리한 뒤 다시 붙는다). 수 상한·바이트 상한 둘 다
    #[test]
    fn relay_inbound_queue_is_bounded() {
        for (max_frames, max_bytes, n, size) in [(64usize, usize::MAX, 400usize, 100usize), (usize::MAX, 64 * 1024, 400, 4096)] {
            let (addr, done) = flood_server(n, size, n, Duration::ZERO);
            let (tx, rx) = mpsc::channel();
            let gauge = InboundGauge::new(max_frames, max_bytes);
            let _c = RelayConn::connect_limited(&format!("ws://{addr}/v1/relay/ws"), addr, tx, gauge.clone()).unwrap();
            // 코어가 멈춘 것처럼 읽지 않는다 — 서버가 닫힘을 볼 때까지
            let (sent, closed) = done.recv_timeout(Duration::from_secs(15)).expect("서버 쪽 결과");
            assert!(closed, "넘치면 이 PC 가 연결을 닫는다");
            let (f, b) = gauge.pending();
            assert!(f <= max_frames && b <= max_bytes, "대기열은 상한 안: {f}개·{b}B");
            // 이제 읽는다: 상한 안의 프레임들 → 끊김(Flood)
            let mut texts = 0;
            let cut = loop {
                match rx.recv_timeout(Duration::from_secs(5)).expect("끊김 알림이 와야 한다") {
                    Inbound::RelayText(t) => {
                        assert_eq!(t.len(), size);
                        texts += 1;
                    }
                    Inbound::RelayDown(why, cut) => {
                        assert!(why.starts_with(FLOOD), "{why}");
                        break cut;
                    }
                    _ => panic!("다른 사건"),
                }
            };
            assert_eq!(cut, Cut::Flood);
            assert!(texts <= max_frames && texts * size <= max_bytes, "받아 둔 프레임 {texts}개(보낸 {sent}개)");
            assert!(texts > 0 && texts < n, "상한까지는 받는다");
            assert_eq!(gauge.pending(), (0, 0), "처리한(놓은) 프레임은 몫을 돌려준다");
        }
    }

    /// 코어가 따라 읽으면(프레임을 놓으면) 몫이 돌아온다 — 상한보다 훨씬 많이 보내도 끊지 않는다(정상 서버의 몰림)
    #[test]
    fn relay_inbound_budget_returns_as_the_core_reads() {
        let (addr, done) = flood_server(2000, 200, 16, Duration::from_millis(2));
        let (tx, rx) = mpsc::channel();
        let gauge = InboundGauge::new(64, usize::MAX);
        let mut c = RelayConn::connect_limited(&format!("ws://{addr}/v1/relay/ws"), addr, tx, gauge.clone()).unwrap();
        let mut texts = 0;
        while texts < 2000 {
            match rx.recv_timeout(Duration::from_secs(10)).expect("다 받아야 한다") {
                Inbound::RelayText(t) => {
                    assert_eq!(t.len(), 200);
                    texts += 1;
                }
                Inbound::RelayDown(why, _) => panic!("따라 읽는데 끊으면 안 된다: {why}"),
                _ => {}
            }
        }
        assert_eq!(gauge.pending(), (0, 0));
        c.close();
        let (sent, closed) = done.recv_timeout(Duration::from_secs(15)).unwrap();
        assert_eq!((sent, closed), (2000, true));
    }
}
