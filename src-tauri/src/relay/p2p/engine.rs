//! WebRTC 데이터 채널 위 Noise — PC(answerer) 쪽. 빌드 기능 `p2p` 에서만 컴파일된다.
//! webrtc-rs 0.21(Cargo.lock 고정, 암호 ring — OpenSSL 없음).
//!
//! - **받는 포트를 열지 않는다**: UDP 소켓은 `p2p_offer` 를 받아들인 **뒤에만** 연다(바깥으로 나가는 ICE). TCP 후보 없음,
//!   LAN 끔이면 mDNS 끔. 꺼져 있으면([`super::p2p_enabled`]) 이 모듈은 아무것도 만들지 않는다(시험 `off_means_zero_peer_connections`).
//! - 데이터 채널 `conoti-ai/1`, 미리 정한 id 0, 순서·신뢰. 열리면 **PC 준비 신호** 1바이트 0x00 을 200ms 마다(첫 Noise 를 받을 때까지, 최대 3초).
//!   1바이트 0x00 은 늘 버리고(클라이언트 깨우기·늦은 신호), 0x00 이 아닌 1바이트는 오류로 닫는다(설계 §6-5).
//! - 송신 전 길이 검사: min(60,017, 상대 `max-message-size`) — 넘으면 보내지 않고 `TooBig`(통로 유지, §7-4).
//! - 자기 후보도 같은 규칙으로 거른다(루프백·`::`·사설(LAN 끔)·relay·TCP) — 폰 PoC·CP1 회귀.
//! 🚨 SDP·후보·주소는 로그에 남기지 않는다.

// 설계 트레이트(`FrameTx::key`)의 일부는 시험만 쓴다
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc as smpsc, Arc, Mutex};
use std::time::Duration;

use bytes::BytesMut;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use webrtc::data_channel::{DataChannel, DataChannelEvent, RTCDataChannelInit};
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder, RTCIceCandidateInit, RTCIceGatheringState,
    RTCIceServer, RTCPeerConnectionIceEvent, RTCPeerConnectionState, RTCSessionDescription, RTCStatsReportEntry, SettingEngineBuilder,
    StatsSelector,
};

use super::{check_sdp, judge_candidate, CandVerdict, CAND_PER_ATTEMPT, LABEL, POKE};
use crate::relay::transport::{runtime, ChanKey, CloseWhy, DirectMeta, EngineStats, FrameTx, Inbound, Path, Timers, TxError, DRAIN_MAX};

/// STUN — 서버 `ready`·설정에서 받지 않고 바이너리에 고정(설계 §10-1, 악성 서버가 STUN 을 바꿔 IP 를 엿보는 길 축소).
/// 지금은 공개 STUN, **출시 전 코노티가 직접 운영하는 STUN 으로 바꾼다**(방화벽 규칙은 적용 직전에 확인).
pub const STUN_PROD: &[&str] = &["stun:stun.l.google.com:19302"];
/// 개발 서버용 — 빌드 기능 `dev-server` 에만(기본 빌드는 무엇을 받든 운영 목록)
#[cfg(feature = "dev-server")]
pub const STUN_DEV: &[&str] = &["stun:stun.l.google.com:19302"];

pub fn stun_for(env: &str) -> Vec<String> {
    #[cfg(feature = "dev-server")]
    if env == "dev" {
        return STUN_DEV.iter().map(|s| s.to_string()).collect();
    }
    let _ = env;
    STUN_PROD.iter().map(|s| s.to_string()).collect()
}

#[derive(Clone)]
pub struct EngineCfg {
    pub lan: bool,
    pub stun: Vec<String>,
    pub timers: Timers,
    /// 시험 전용 — 같은 프로세스 안 두 peer 가 루프백으로 잇는다(운영은 늘 false: 루프백 후보는 늘 버린다)
    pub loopback: bool,
}

pub struct AttemptReq {
    pub meta: DirectMeta,
    pub key: i64,
    pub offer_sdp: String,
    /// 송신 프레임 한도 = min(60,017, 상대 `max-message-size`)
    pub max_send: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Kill {
    pub why: CloseWhy,
    /// 클라이언트에게 `p2p_close` 를 보낼지(클라이언트가 먼저 닫았으면 false)
    pub echo: bool,
}

type KillSlot = Arc<Mutex<Option<oneshot::Sender<Kill>>>>;

fn fire(slot: &KillSlot, k: Kill) {
    if let Some(s) = slot.lock().ok().and_then(|mut g| g.take()) {
        let _ = s.send(k);
    }
}

/// 코어가 시도 하나를 다루는 손잡이
pub struct AttemptCtl {
    cand: mpsc::UnboundedSender<String>,
    kill: KillSlot,
}

impl AttemptCtl {
    /// 시험 — WebRTC 없이 시도 하나를 꾸밀 때
    #[cfg(test)]
    pub fn dummy() -> AttemptCtl {
        let (tx, _rx) = mpsc::unbounded_channel();
        AttemptCtl { cand: tx, kill: Arc::new(Mutex::new(None)) }
    }

    /// 시험 — WebRTC 없이 꾸민 시도가 끊겼는지(코어가 보낸 `kill`) 받아 본다
    #[cfg(test)]
    pub fn probe() -> (AttemptCtl, oneshot::Receiver<Kill>) {
        let (tx, _rx) = mpsc::unbounded_channel();
        let (ktx, krx) = oneshot::channel();
        (AttemptCtl { cand: tx, kill: Arc::new(Mutex::new(Some(ktx))) }, krx)
    }

    pub fn add_cand(&self, line: String) {
        let _ = self.cand.send(line);
    }
    pub fn kill(&self, why: CloseWhy, echo: bool) {
        fire(&self.kill, Kill { why, echo });
    }
}

/// 시도를 시작한다(이때 처음으로 PeerConnection·UDP 소켓이 생긴다).
pub fn start(req: AttemptReq, cfg: EngineCfg, inbound: smpsc::Sender<Inbound>, stats: Arc<EngineStats>) -> AttemptCtl {
    let (cand_tx, cand_rx) = mpsc::unbounded_channel();
    let (kill_tx, kill_rx) = oneshot::channel();
    let slot: KillSlot = Arc::new(Mutex::new(Some(kill_tx)));
    stats.built.fetch_add(1, Ordering::SeqCst);
    stats.live.fetch_add(1, Ordering::SeqCst);
    runtime().spawn(attempt(req, cfg, inbound, cand_rx, kill_rx, slot.clone(), stats));
    AttemptCtl { cand: cand_tx, kill: slot }
}

async fn attempt(
    req: AttemptReq,
    cfg: EngineCfg,
    inbound: smpsc::Sender<Inbound>,
    cand_rx: mpsc::UnboundedReceiver<String>,
    kill_rx: oneshot::Receiver<Kill>,
    slot: KillSlot,
    stats: Arc<EngineStats>,
) {
    let m = req.meta.clone();
    let (k, opened) = run(&req, &cfg, &inbound, cand_rx, kill_rx, slot).await;
    if k.echo {
        let _ = inbound.send(Inbound::Signal { relay_ch: m.relay_ch, pid: m.pid.clone(), msg: json!({"ev": "p2p_close", "sid": m.sid, "why": k.why.as_str()}) });
    }
    if opened {
        let _ = inbound.send(Inbound::Closed { key: req.key, why: k.why });
    }
    let _ = inbound.send(Inbound::AttemptEnded { sid: m.sid.clone() });
    stats.live.fetch_sub(1, Ordering::SeqCst);
}

pub(crate) enum DcEv {
    Open,
    Msg(Vec<u8>),
    Close,
}

async fn run(
    req: &AttemptReq,
    cfg: &EngineCfg,
    inbound: &smpsc::Sender<Inbound>,
    mut cand_rx: mpsc::UnboundedReceiver<String>,
    mut kill_rx: oneshot::Receiver<Kill>,
    slot: KillSlot,
) -> (Kill, bool) {
    let m = &req.meta;
    let failed = Kill { why: CloseWhy::Failed, echo: true };
    let signal = |msg: serde_json::Value| {
        let _ = inbound.send(Inbound::Signal { relay_ch: m.relay_ch, pid: m.pid.clone(), msg });
    };
    let Ok((pc, mut pcev)) = new_pc(cfg).await else { return (failed, false) };
    let setup = async {
        let dc = new_dc(&pc).await?;
        pc.set_remote_description(RTCSessionDescription::offer(req.offer_sdp.clone()).map_err(|e| e.to_string())?).await.map_err(|e| format!("srd: {e}"))?;
        let ans = pc.create_answer(None).await.map_err(|e| format!("answer: {e}"))?;
        pc.set_local_description(ans).await.map_err(|e| format!("sld: {e}"))?;
        let local = pc.local_description().await.ok_or("no local")?.sdp;
        // 자기 SDP 도 같은 검증·후보 필터(LAN 끔이면 사설 후보가 SDP 에 실려 나가지 않게)
        let local = check_sdp(&local, m.lan).map_err(|e| format!("own sdp: {e}"))?;
        Ok::<_, String>((dc, local))
    }
    .await;
    let (dc, local) = match setup {
        Ok(x) => x,
        Err(_) => {
            let _ = pc.close().await;
            return (failed, false);
        }
    };
    signal(json!({"ev": "p2p_answer", "sid": m.sid, "sdp": local, "lan": m.lan}));
    let (dev_tx, mut dev_rx) = mpsc::unbounded_channel();
    tokio::spawn(dc_pump(dc.clone(), dev_tx));
    let deadline = tokio::time::Instant::now() + cfg.timers.attempt_open;
    let got_first = Arc::new(AtomicBool::new(false));
    let mut opened = false;
    let mut sent = 0usize;
    let mut cand_open = true;
    let k = loop {
        tokio::select! {
            e = pcev.recv() => match e {
                Some(PcEv::Cand(c)) => {
                    if let Some(line) = keep_local(&c.candidate, m.lan, cfg.loopback) {
                        if sent < CAND_PER_ATTEMPT {
                            sent += 1;
                            signal(json!({"ev": "p2p_cand", "sid": m.sid, "c": [line], "end": false}));
                        }
                    }
                }
                Some(PcEv::GatherDone) => signal(json!({"ev": "p2p_cand", "sid": m.sid, "c": [], "end": true})),
                Some(PcEv::Conn(RTCPeerConnectionState::Failed)) | Some(PcEv::Conn(RTCPeerConnectionState::Closed)) | None => break failed,
                Some(_) => {}
            },
            c = cand_rx.recv(), if cand_open => match c {
                Some(line) => { let _ = pc.add_ice_candidate(remote_init(&line)).await; }
                None => cand_open = false,
            },
            k = &mut kill_rx => break k.unwrap_or(Kill { why: CloseWhy::Bye, echo: false }),
            d = dev_rx.recv() => match d {
                Some(DcEv::Open) if !opened => {
                    opened = true;
                    tokio::spawn(ready_signal(dc.clone(), got_first.clone(), cfg.timers.ready_every, cfg.timers.ready_max));
                    let lan_pair = m.lan && pair_is_host_host(&pc).await;
                    let tx = DirectTx::new(req.key, Path::Direct { lan: lan_pair }, req.max_send, dc.clone(), slot.clone());
                    if inbound.send(Inbound::Opened { key: req.key, tx, meta: m.clone() }).is_err() {
                        break Kill { why: CloseWhy::Bye, echo: true };
                    }
                }
                Some(DcEv::Open) => {}
                Some(DcEv::Msg(b)) => {
                    if b.len() == 1 {
                        if b[0] == POKE {
                            continue; // 깨우기·준비 신호·재전송분 — 늘 버린다
                        }
                        break failed; // 0x00 이 아닌 1바이트 = 오류
                    }
                    got_first.store(true, Ordering::SeqCst);
                    if !opened || inbound.send(Inbound::Frame { key: req.key, bytes: b }).is_err() {
                        break failed;
                    }
                }
                // 클라이언트 쪽 채널이 닫힘(반쪽 열림·망 장애) — 클라이언트가 아직 열린 줄 알 수 있으니 p2p_close 로 알린다
                Some(DcEv::Close) | None => break failed,
            },
            _ = tokio::time::sleep_until(deadline), if !opened => break Kill { why: CloseWhy::Timeout, echo: true },
        }
    };
    let _ = dc.close().await;
    let _ = pc.close().await;
    (k, opened)
}

pub(crate) async fn dc_pump(dc: Arc<dyn DataChannel>, tx: mpsc::UnboundedSender<DcEv>) {
    while let Some(ev) = dc.poll().await {
        let out = match ev {
            DataChannelEvent::OnOpen => DcEv::Open,
            DataChannelEvent::OnMessage(m) => DcEv::Msg(m.data.to_vec()),
            DataChannelEvent::OnClose => {
                let _ = tx.send(DcEv::Close);
                return;
            }
            _ => continue,
        };
        if tx.send(out).is_err() {
            return;
        }
    }
    let _ = tx.send(DcEv::Close);
}

/// PC 준비 신호 — 첫 Noise 프레임을 받을 때까지 `every` 마다, 최대 `max` 번(200ms × 15 = 3초 = S4 예산)
async fn ready_signal(dc: Arc<dyn DataChannel>, got_first: Arc<AtomicBool>, every: Duration, max: u32) {
    for _ in 0..max {
        if got_first.load(Ordering::SeqCst) || dc.send(BytesMut::from(&[POKE][..])).await.is_err() {
            break;
        }
        tokio::time::sleep(every).await;
    }
}

/// 직접 통로 송신 — 송신 전 길이 검사, 순서대로 한 작업이 보낸다.
pub struct DirectTx {
    key: i64,
    path: Path,
    max: usize,
    out: mpsc::UnboundedSender<TxOut>,
    backlog: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
}

enum TxOut {
    Frame(Vec<u8>),
    /// 앞에 넣은 프레임을 다 보내고(상대가 받을 때까지 최대 2초 — `DRAIN_MAX`) 닫는다 — 마지막 응답(해제·거절)이 닫기에 먹히지 않게
    Close(CloseWhy),
}

impl DirectTx {
    fn new(key: i64, path: Path, max: usize, dc: Arc<dyn DataChannel>, kill: KillSlot) -> Arc<DirectTx> {
        let (tx, mut rx) = mpsc::unbounded_channel::<TxOut>();
        let backlog = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let (b2, c2) = (backlog.clone(), closed.clone());
        tokio::spawn(async move {
            while let Some(o) = rx.recv().await {
                match o {
                    TxOut::Frame(f) => {
                        // send() 의 Ok 를 전달 증거로 쓰지 않는다 — 길이는 try_send 에서 이미 막았다
                        if dc.send(BytesMut::from(&f[..])).await.is_err() {
                            c2.store(true, Ordering::SeqCst);
                            fire(&kill, Kill { why: CloseWhy::Failed, echo: true });
                            break;
                        }
                        b2.fetch_sub(1, Ordering::SeqCst);
                    }
                    TxOut::Close(why) => {
                        let until = tokio::time::Instant::now() + DRAIN_MAX;
                        while dc.outstanding_bytes().await.unwrap_or(0) > 0 && tokio::time::Instant::now() < until {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        fire(&kill, Kill { why, echo: true });
                        break;
                    }
                }
            }
        });
        Arc::new(DirectTx { key, path, max, out: tx, backlog, closed })
    }
}

impl FrameTx for DirectTx {
    fn key(&self) -> ChanKey {
        ChanKey::of(self.key)
    }
    fn path(&self) -> Path {
        self.path
    }
    fn try_send(&self, frame: Vec<u8>) -> Result<(), TxError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(TxError::Closed);
        }
        if frame.len() > self.max {
            return Err(TxError::TooBig { len: frame.len(), max: self.max });
        }
        self.backlog.fetch_add(1, Ordering::SeqCst);
        self.out.send(TxOut::Frame(frame)).map_err(|_| TxError::Closed)
    }
    fn backlog(&self) -> usize {
        self.backlog.load(Ordering::SeqCst)
    }
    fn close(&self, why: CloseWhy) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ = self.out.send(TxOut::Close(why));
        }
    }
    fn max_frame(&self) -> usize {
        self.max
    }
}

// ── webrtc-rs 접합(PoC `rtc.rs` 와 같은 설정) ────────────────────────────────

#[derive(Debug)]
pub(crate) enum PcEv {
    Cand(RTCIceCandidateInit),
    GatherDone,
    Conn(RTCPeerConnectionState),
}

struct Handler {
    tx: mpsc::UnboundedSender<PcEv>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        if let Ok(c) = event.candidate.to_json() {
            let _ = self.tx.send(PcEv::Cand(c));
        }
    }
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.tx.send(PcEv::GatherDone);
        }
    }
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        let _ = self.tx.send(PcEv::Conn(state));
    }
}

pub(crate) type Pc = Arc<dyn PeerConnection>;

/// ICE 끊김 2초·실패 5초(webrtc-rs 는 끊김 **뒤** 5초 → 실패 판정 약 7초, CP1)·keepalive 0.5초 · UDP 만 · LAN 끔이면 mDNS 끔.
/// SCTP `max-message-size` 는 기본 65,536 그대로(설계 §7-4).
pub(crate) async fn new_pc(cfg: &EngineCfg) -> Result<(Pc, mpsc::UnboundedReceiver<PcEv>), String> {
    use rtc::ice::mdns::MulticastDnsMode;
    use rtc::ice::network_type::NetworkType;
    let se = SettingEngineBuilder::new()
        .with_ice_timeouts(Some(Duration::from_secs(2)), Some(Duration::from_secs(5)), Some(Duration::from_millis(500)))
        .with_network_types(vec![NetworkType::Udp4, NetworkType::Udp6])
        .with_multicast_dns_mode(if cfg.lan { MulticastDnsMode::QueryOnly } else { MulticastDnsMode::Disabled })
        .with_include_loopback_candidate(cfg.loopback)
        .build();
    let servers = if cfg.stun.is_empty() { vec![] } else { vec![RTCIceServer { urls: cfg.stun.clone(), ..Default::default() }] };
    let (tx, rx) = mpsc::unbounded_channel();
    let addrs: Vec<String> = if cfg.loopback { vec!["127.0.0.1:0".into()] } else { vec!["0.0.0.0:0".into(), "[::]:0".into()] };
    let pc = PeerConnectionBuilder::new()
        .with_configuration(RTCConfigurationBuilder::new().with_ice_servers(servers).build())
        .with_setting_engine(se)
        .with_handler(Arc::new(Handler { tx }))
        .with_udp_addrs(addrs)
        .build()
        .await
        .map_err(|e| format!("pc build: {e}"))?;
    Ok((Arc::new(pc), rx))
}

pub(crate) async fn new_dc(pc: &Pc) -> Result<Arc<dyn DataChannel>, String> {
    pc.create_data_channel(LABEL, Some(RTCDataChannelInit { ordered: true, negotiated: Some(0), ..Default::default() })).await.map_err(|e| format!("dc: {e}"))
}

/// 보낼 자기 후보 하나를 §6-5 로 거른다(시험의 루프백만 예외)
pub(crate) fn keep_local(line: &str, lan: bool, loopback: bool) -> Option<String> {
    match judge_candidate(line, lan) {
        CandVerdict::Keep(_) => Some(line.to_string()),
        CandVerdict::Drop("loopback") if loopback => Some(line.to_string()),
        _ => None,
    }
}

pub(crate) fn remote_init(c: &str) -> RTCIceCandidateInit {
    RTCIceCandidateInit { candidate: c.to_string(), sdp_mid: Some("0".into()), sdp_mline_index: Some(0), username_fragment: None, ..Default::default() }
}

/// 선택된 후보쌍이 양쪽 다 host 후보인가(같은 네트워크 배지) — 주소는 꺼내지 않는다.
/// webrtc-rs 0.21: 후보쌍의 후보 id 와 후보 통계 id 의 접두어가 달라(부록 B-1) 두 형태 모두 찾는다. 못 찾으면 false(배지는 "직접").
async fn pair_is_host_host(pc: &Pc) -> bool {
    let rep = pc.get_stats(std::time::Instant::now(), StatsSelector::None).await;
    let sel = rep.transport().map(|t| t.selected_candidate_pair_id.clone()).unwrap_or_default();
    let pair = match rep.get(&sel) {
        Some(RTCStatsReportEntry::IceCandidatePair(p)) => p,
        _ => match rep.candidate_pairs().filter(|p| p.nominated).max_by_key(|p| p.bytes_received + p.bytes_sent) {
            Some(p) => p,
            None => return false,
        },
    };
    let kind = |id: &str| -> Option<String> {
        let e = rep.get(id).or_else(|| rep.get(&format!("RTCLocalIceCandidate_{id}"))).or_else(|| rep.get(&format!("RTCRemoteIceCandidate_{id}")))?;
        match e {
            RTCStatsReportEntry::LocalCandidate(c) | RTCStatsReportEntry::RemoteCandidate(c) => Some(format!("{}", c.candidate_type).to_lowercase()),
            _ => None,
        }
    };
    kind(&pair.local_candidate_id).as_deref() == Some("host") && kind(&pair.remote_candidate_id).as_deref() == Some("host")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::transport::DIRECT_BASE;

    fn cfg() -> EngineCfg {
        EngineCfg { lan: false, stun: vec![], timers: Timers::default(), loopback: true }
    }

    /// 같은 프로세스 안 두 PeerConnection(오퍼 a · 앤서 b = PC)을 루프백으로 잇는다
    async fn pair() -> (Pc, mpsc::UnboundedReceiver<DcEv>, Pc, Arc<dyn DataChannel>, String) {
        let (a, mut aev) = new_pc(&cfg()).await.unwrap();
        let (b, mut bev) = new_pc(&cfg()).await.unwrap();
        let adc = new_dc(&a).await.unwrap();
        let bdc = new_dc(&b).await.unwrap();
        let (atx, mut arx) = mpsc::unbounded_channel();
        let (btx, mut brx) = mpsc::unbounded_channel();
        tokio::spawn(dc_pump(adc.clone(), atx));
        tokio::spawn(dc_pump(bdc.clone(), btx));
        let offer = a.create_offer(None).await.unwrap();
        a.set_local_description(offer).await.unwrap();
        let osdp = a.local_description().await.unwrap().sdp;
        b.set_remote_description(RTCSessionDescription::offer(osdp).unwrap()).await.unwrap();
        let ans = b.create_answer(None).await.unwrap();
        b.set_local_description(ans).await.unwrap();
        let asdp = b.local_description().await.unwrap().sdp;
        a.set_remote_description(RTCSessionDescription::answer(asdp.clone()).unwrap()).await.unwrap();
        let (a2, b2) = (a.clone(), b.clone());
        tokio::spawn(async move {
            while let Some(e) = aev.recv().await {
                if let PcEv::Cand(c) = e {
                    let _ = b2.add_ice_candidate(remote_init(&c.candidate)).await;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(e) = bev.recv().await {
                if let PcEv::Cand(c) = e {
                    let _ = a2.add_ice_candidate(remote_init(&c.candidate)).await;
                }
            }
        });
        let (mut ao, mut bo) = (false, false);
        let until = tokio::time::Instant::now() + Duration::from_secs(15);
        while !(ao && bo) {
            tokio::select! {
                e = arx.recv() => if matches!(e, Some(DcEv::Open)) { ao = true },
                e = brx.recv() => if matches!(e, Some(DcEv::Open)) { bo = true },
                _ = tokio::time::sleep_until(until) => panic!("채널이 열리지 않음"),
            }
        }
        (a, arx, b, bdc, asdp)
    }

    /// 송신 전 길이 검사: 한도 +1B 는 보내지 않고 `TooBig` — 통로는 그대로라 다음 프레임은 간다(설계 §7-4, 부록 B-6).
    /// PC 의 SCTP `max-message-size` 는 65,536 고정. 닫기는 앞 프레임을 다 보낸 뒤.
    #[test]
    fn direct_tx_checks_length_before_send_and_keeps_channel() {
        runtime().block_on(async {
            let (a, mut arx, b, bdc, answer) = pair().await;
            assert!(answer.contains("a=max-message-size:65536"), "PC SCTP 한도 65,536 고정");
            let slot: KillSlot = Arc::new(Mutex::new(None));
            let tx = DirectTx::new(DIRECT_BASE + 1, Path::Direct { lan: false }, super::super::NOISE_FRAME_MAX, bdc.clone(), slot);
            assert_eq!(tx.try_send(vec![7; 60_018]), Err(TxError::TooBig { len: 60_018, max: 60_017 }));
            assert_eq!(tx.try_send(vec![7; 60_017]), Ok(()));
            assert_eq!(tx.try_send(vec![8; 1_000]), Ok(()));
            tx.close(CloseWhy::Bye);
            assert_eq!(tx.try_send(vec![9; 10]), Err(TxError::Closed));
            let mut got = vec![];
            while got.len() < 2 {
                match tokio::time::timeout(Duration::from_secs(5), arx.recv()).await.expect("받지 못함") {
                    Some(DcEv::Msg(m)) => got.push(m.len()),
                    Some(DcEv::Open) => {}
                    other => panic!("채널이 먼저 닫힘: {}", other.is_none()),
                }
            }
            assert_eq!(got, vec![60_017, 1_000], "한도를 넘은 프레임은 보내지 않았고, 닫기 전에 앞 프레임은 다 갔다");
            let _ = a.close().await;
            let _ = b.close().await;
        });
    }

    #[test]
    fn own_candidates_are_filtered_before_sending() {
        let c = |a: &str| format!("candidate:1 1 udp 2122260223 {a} 50000 typ host");
        assert!(keep_local(&c("127.0.0.1"), true, false).is_none(), "루프백은 LAN 을 켜도 버림");
        assert!(keep_local(&c("::"), true, false).is_none(), "IPv6 없는 기기의 `::`");
        assert!(keep_local(&c("192.168.0.9"), false, false).is_none(), "LAN 끔이면 사설 주소를 보내지 않는다");
        assert!(keep_local(&c("192.168.0.9"), true, false).is_some());
        assert!(keep_local(&c("203.0.113.7"), false, false).is_some());
        assert!(keep_local(&c("127.0.0.1"), false, true).is_some(), "시험의 루프백만 예외");
        assert_eq!(stun_for("dev").len(), 1);
        if !cfg!(feature = "dev-server") {
            assert_eq!(stun_for("dev"), stun_for("prod"), "기본 빌드는 개발 이름을 받아도 운영 목록");
        }
    }
}
