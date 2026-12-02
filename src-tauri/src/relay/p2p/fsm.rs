//! 경로 상태기계 — 설계 §7-5(**클라이언트** 쪽, 환경 연결 하나당). PC 는 답만 하므로 이 기계를 돌리지 않는다 —
//! Rust 시험 클라이언트·PC↔PC(Phase 3)·폰/웹 구현의 기준표다. **순수 로직**: 시계는 인자(ms), `Event` → `Vec<Action>`.
//! PoC(`fsm.rs`)를 옮기고 설계 r3.6 에 맞춘 곳:
//! - S3 타이머 = **answer 대기 5초 + answer 뒤 채널 8초**(r3.5 — PoC 는 8초 하나)
//! - S4 = 채널 열림 → **깨우기 1바이트**(`Wake`) → **PC 준비 신호**(`PcReady`, 1초 안) → 첫 Noise(`DirectHandshake`) → hello, 전부 3초
//! - **S7 → S6**(30초 대기 뒤 재승격 — r3.6, S2 로 가면 이미 포그라운드인 클라이언트가 다시 승격할 계기가 없다)
//! - **송신 전 길이 검사에 걸림(`SendTooBig`)은 그 요청만 실패, 통로 유지**(부록 B-6 — PoC 는 닫았다)
//! - 상대 한도가 조각 모드(16,017B)로도 모자라면 `DirectUnsupported` → 이 연결에서는 S2 고정(60,017B 미만은 조각 모드로 계속)
//!
//! | 상태 | 뜻 | 타이머 |
//! | S0 끊김 | — | 재연결 1→30초 두 배 + 0~100% 지터 |
//! | S1 중계 연결 중 | join·Noise·hello | hello 30초 |
//! | S2 중계 | 중계가 주 통로(계정 기기는 텍스트만) | — |
//! | S3 탐색 | p2p_offer·ICE | answer 5초 + answer 뒤 8초 |
//! | S4 직접 핸드셰이크 | 깨우기 → 준비 신호 → 0x02 + hello{p2p_sid} | 3초(준비 신호 1초) |
//! | S5 직접 | 새 요청은 직접, 중계는 대기 | 진행 중 2초 무수신 → ping → 1.5초 무응답 → 복귀 · 쉬면 10초마다 ping |
//! | S6 대기 | 중계가 주 통로, 다시 시도 대기 | 30초 → 2분 → 10분 |
//! | S7 복귀 | 미완 요청을 중계로(첨부는 relay_attachment_blocked) | 지나가는 상태 |

use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Ms = u64;

/// 요청의 종류 — 복귀 때 다시 보내는 규칙(설계 §7-6)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// 읽기 — 그대로 다시 보낸다
    Read,
    /// `reply`·`sched_add` — `rid` 멱등
    WriteRid,
    /// `sched_edit`·`sched_cancel`·`sched_act`·`manage`… — `x`(xid) 멱등
    WriteX,
    /// `att`·`att_get` — 직접 통로 전용(중계로는 보내지 않고 relay_attachment_blocked)
    Attachment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Relay,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    Disconnected,
    RelayConnecting,
    Relay,
    Probing,
    DirectHandshake,
    Direct,
    Waiting,
    Fallback,
}

impl State {
    pub fn code(&self) -> &'static str {
        match self {
            State::Disconnected => "S0",
            State::RelayConnecting => "S1",
            State::Relay => "S2",
            State::Probing => "S3",
            State::DirectHandshake => "S4",
            State::Direct => "S5",
            State::Waiting => "S6",
            State::Fallback => "S7",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub relay_hello_ms: Ms,
    /// S3: p2p_offer 뒤 answer 까지
    pub answer_ms: Ms,
    /// S3: answer 뒤 채널 열림까지(PC build 지연이 이 시간을 갉아먹지 않게 나눔 — 폰 PoC F3)
    pub channel_ms: Ms,
    /// S4: 채널 열림 뒤 PC 준비 신호까지
    pub ready_ms: Ms,
    /// S4 전체(준비 신호 포함)
    pub dc_hello_ms: Ms,
    pub inflight_silence_ms: Ms,
    pub ping_timeout_ms: Ms,
    pub idle_ping_ms: Ms,
    pub wait_backoff_ms: [Ms; 3],
    pub reconnect_min_ms: Ms,
    pub reconnect_max_ms: Ms,
    pub switch_wait_ms: Ms,
    pub seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            relay_hello_ms: 30_000,
            answer_ms: 5_000,
            channel_ms: 8_000,
            ready_ms: 1_000,
            dc_hello_ms: 3_000,
            inflight_silence_ms: 2_000,
            ping_timeout_ms: 1_500,
            idle_ping_ms: 10_000,
            wait_backoff_ms: [30_000, 120_000, 600_000],
            reconnect_min_ms: 1_000,
            reconnect_max_ms: 30_000,
            switch_wait_ms: 2_000,
            seed: 0x5eed_1234_abcd_0001,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// 연결 시작(앱 켜짐·포그라운드)
    Start,
    /// 중계 통로 hello 성공. `p2p` = 상대 caps `p2p1` && 서버 `p2p != 0` && 설정 켬
    RelayHelloOk { p2p: bool },
    RelayFailed,
    RelayDown,
    Foreground,
    Background,
    NetChanged,
    UserRetry,
    /// `ready.p2p = 0`·`note p2p_off` 등 — 낮추기 전용
    KillSwitch,
    OfferRejected { sid: u64, off: bool },
    /// PC 의 `p2p_answer` 받음
    Answer { sid: u64 },
    /// 상대 `max-message-size` < 16,017B — 조각 모드로도 직접 통로 불가
    DirectUnsupported { sid: u64 },
    DcOpen { sid: u64 },
    /// PC 준비 신호(1바이트 0x00) 받음
    PcReady { sid: u64 },
    /// ICE failed·채널 닫힘·PC 의 p2p_close
    DirectFailed { sid: u64 },
    DcHelloOk { sid: u64 },
    DcHelloErr { sid: u64 },
    /// 그 통로에서 무엇이든 받음(생존 신호 — ping 응답 포함)
    Rx { via: Via },
    Request { lid: u64, class: Class },
    Response { lid: u64, via: Via },
    /// 송신 래퍼가 길이 검사로 막음(보내지 않았다) — 그 요청만 실패, 통로 유지
    SendTooBig { lid: u64 },
    Tick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    ConnectRelay,
    CloseRelay,
    StartProbe { sid: u64 },
    CloseProbe { sid: u64, why: &'static str },
    /// 채널이 열림 — 깨우기 1바이트 0x00 을 보낸다
    Wake { sid: u64 },
    /// 준비 신호를 받음 — 첫 Noise 메시지 `0x02 ‖ pid ‖ msg1` → hello{p2p_sid}
    DirectHandshake { sid: u64 },
    Ping { via: Via },
    Send { lid: u64, via: Via },
    Resend { lid: u64, via: Via },
    Fail { lid: u64, err: &'static str },
    Deliver { lid: u64, via: Via },
}

#[derive(Debug, Clone)]
struct Req {
    class: Class,
    via: Option<Via>,
    sent_at: Ms,
    sends: u32,
}

pub struct Fsm {
    pub cfg: Config,
    state: State,
    foreground: bool,
    allowed: bool,
    killed: bool,
    unsupported: bool,
    relay_up: bool,
    relay_connecting: bool,
    relay_deadline: Option<Ms>,
    reconnect_at: Option<Ms>,
    reconnect_n: u32,
    sid: u64,
    answered: bool,
    probe_deadline: Option<Ms>,
    ready_deadline: Option<Ms>,
    hello_deadline: Option<Ms>,
    msg1_sent: bool,
    wait_until: Option<Ms>,
    wait_idx: usize,
    last_rx_direct: Ms,
    ping_at: Option<Ms>,
    next_idle_ping: Ms,
    switch_hold_until: Option<Ms>,
    inflight: BTreeMap<u64, Req>,
    queued: VecDeque<u64>,
    delivered: BTreeSet<u64>,
    failed: BTreeSet<u64>,
    rng: u64,
    pub trace: Vec<(Ms, State)>,
    pub dup_responses: u64,
    pub fallbacks: u64,
}

impl Fsm {
    pub fn new(cfg: Config) -> Self {
        let rng = cfg.seed | 1;
        Self {
            cfg,
            state: State::Disconnected,
            foreground: false,
            allowed: false,
            killed: false,
            unsupported: false,
            relay_up: false,
            relay_connecting: false,
            relay_deadline: None,
            reconnect_at: None,
            reconnect_n: 0,
            sid: 0,
            answered: false,
            probe_deadline: None,
            ready_deadline: None,
            hello_deadline: None,
            msg1_sent: false,
            wait_until: None,
            wait_idx: 0,
            last_rx_direct: 0,
            ping_at: None,
            next_idle_ping: 0,
            switch_hold_until: None,
            inflight: BTreeMap::new(),
            queued: VecDeque::new(),
            delivered: BTreeSet::new(),
            failed: BTreeSet::new(),
            rng,
            trace: vec![(0, State::Disconnected)],
            dup_responses: 0,
            fallbacks: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }
    pub fn sid(&self) -> u64 {
        self.sid
    }
    pub fn relay_up(&self) -> bool {
        self.relay_up
    }
    pub fn inflight_len(&self) -> usize {
        self.inflight.len()
    }

    /// 지금 새 요청이 갈 통로(하나뿐 — 불변식).
    pub fn primary(&self) -> Option<Via> {
        match self.state {
            State::Direct if self.switch_hold_until.is_none() || !self.relay_up => Some(Via::Direct),
            State::Direct | State::Relay | State::Probing | State::DirectHandshake | State::Waiting if self.relay_up => Some(Via::Relay),
            _ => None,
        }
    }

    /// 다음에 깨워야 할 시각(런타임의 잠 기한).
    pub fn next_deadline(&self) -> Option<Ms> {
        let mut d: Vec<Ms> = Vec::new();
        let mut push = |x: Option<Ms>| {
            if let Some(v) = x {
                d.push(v)
            }
        };
        match self.state {
            State::RelayConnecting => push(self.relay_deadline),
            State::Disconnected if self.foreground => push(self.reconnect_at),
            State::Probing => push(self.probe_deadline),
            State::DirectHandshake => {
                push(self.ready_deadline);
                push(self.hello_deadline);
            }
            State::Waiting => push(self.wait_until),
            State::Direct => {
                push(self.switch_hold_until);
                match self.ping_at {
                    Some(p) => push(Some(p + self.cfg.ping_timeout_ms)),
                    None => match self.oldest_direct() {
                        Some(t) => push(Some(t.max(self.last_rx_direct) + self.cfg.inflight_silence_ms)),
                        None => push(Some(self.next_idle_ping)),
                    },
                }
            }
            _ => {}
        }
        if matches!(self.state, State::Direct | State::DirectHandshake) && !self.relay_up {
            push(if self.relay_connecting { self.relay_deadline } else { self.reconnect_at });
        }
        d.into_iter().min()
    }

    pub fn step(&mut self, now: Ms, ev: Event) -> Vec<Action> {
        let mut out = Vec::new();
        self.timers(now, &mut out);
        self.event(now, ev, &mut out);
        self.timers(now, &mut out);
        out
    }

    fn set(&mut self, now: Ms, s: State) {
        if self.state != s {
            self.state = s;
            self.trace.push((now, s));
        }
    }

    fn rand01(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }

    fn reconnect_delay(&mut self) -> Ms {
        let base = (self.cfg.reconnect_min_ms.saturating_mul(1u64 << self.reconnect_n.min(16))).min(self.cfg.reconnect_max_ms);
        self.reconnect_n = self.reconnect_n.saturating_add(1);
        base + (base as f64 * self.rand01()) as Ms
    }

    fn oldest_direct(&self) -> Option<Ms> {
        self.inflight.values().filter(|r| r.via == Some(Via::Direct)).map(|r| r.sent_at).min()
    }

    fn relay_writes_inflight(&self) -> bool {
        self.inflight.values().any(|r| r.via == Some(Via::Relay) && matches!(r.class, Class::WriteRid | Class::WriteX))
    }

    // ── 전이 ─────────────────────────────────────────────────────────────

    fn to_relay_connecting(&mut self, now: Ms, out: &mut Vec<Action>) {
        self.set(now, State::RelayConnecting);
        self.relay_connecting = true;
        self.relay_deadline = Some(now + self.cfg.relay_hello_ms);
        self.reconnect_at = None;
        out.push(Action::ConnectRelay);
    }

    fn to_disconnected(&mut self, now: Ms, reconnect: bool) {
        self.set(now, State::Disconnected);
        self.relay_up = false;
        self.relay_connecting = false;
        self.relay_deadline = None;
        self.clear_probe();
        self.requeue_all();
        self.reconnect_at = if reconnect && self.foreground { Some(now + self.reconnect_delay()) } else { None };
    }

    fn requeue_all(&mut self) {
        for (lid, r) in self.inflight.iter_mut() {
            if r.via.is_some() {
                r.via = None;
                self.queued.push_back(*lid);
            }
        }
    }

    fn clear_probe(&mut self) {
        self.probe_deadline = None;
        self.ready_deadline = None;
        self.hello_deadline = None;
        self.answered = false;
        self.msg1_sent = false;
    }

    fn to_relay(&mut self, now: Ms, out: &mut Vec<Action>) {
        self.set(now, State::Relay);
        self.flush(now, out);
        if self.foreground && self.allowed {
            self.to_probing(now, out);
        }
    }

    fn to_probing(&mut self, now: Ms, out: &mut Vec<Action>) {
        if !(self.allowed && self.foreground && self.relay_up) {
            if self.relay_up {
                self.set(now, State::Relay);
            }
            return;
        }
        self.sid += 1;
        self.set(now, State::Probing);
        self.clear_probe();
        self.probe_deadline = Some(now + self.cfg.answer_ms);
        self.wait_until = None;
        out.push(Action::StartProbe { sid: self.sid });
    }

    fn to_waiting(&mut self, now: Ms) {
        self.clear_probe();
        if !self.allowed {
            self.set(now, State::Relay);
            return;
        }
        self.set(now, State::Waiting);
        let i = self.wait_idx.min(self.cfg.wait_backoff_ms.len() - 1);
        self.wait_until = Some(now + self.cfg.wait_backoff_ms[i]);
        self.wait_idx += 1;
    }

    fn to_direct(&mut self, now: Ms, out: &mut Vec<Action>) {
        self.set(now, State::Direct);
        self.clear_probe();
        // (r3.6) 백오프 단계는 S5 에 다시 성공하면 처음(30초)으로
        self.wait_idx = 0;
        self.last_rx_direct = now;
        self.ping_at = None;
        self.next_idle_ping = now + self.cfg.idle_ping_ms;
        // §7-7: 상태를 바꾸는 요청이 중계에서 진행 중이면 끝날 때까지(최대 2초) 주 통로를 바꾸지 않는다
        self.switch_hold_until = if self.relay_up && self.relay_writes_inflight() { Some(now + self.cfg.switch_wait_ms) } else { None };
        self.flush(now, out);
    }

    fn fallback(&mut self, now: Ms, why: &'static str, out: &mut Vec<Action>) {
        self.fallbacks += 1;
        self.set(now, State::Fallback);
        out.push(Action::CloseProbe { sid: self.sid, why });
        self.ping_at = None;
        self.switch_hold_until = None;
        let lids: Vec<u64> = self.inflight.iter().filter(|(_, r)| r.via == Some(Via::Direct)).map(|(l, _)| *l).collect();
        for lid in lids {
            let r = self.inflight.get_mut(&lid).unwrap();
            if r.class == Class::Attachment {
                self.inflight.remove(&lid);
                self.failed.insert(lid);
                out.push(Action::Fail { lid, err: "relay_attachment_blocked" });
            } else if self.relay_up {
                r.via = Some(Via::Relay);
                r.sent_at = now;
                r.sends += 1;
                out.push(Action::Resend { lid, via: Via::Relay });
            } else {
                r.via = None;
                self.queued.push_back(lid);
            }
        }
        if self.relay_up {
            if self.allowed && self.foreground {
                self.to_waiting(now); // S7 → S6(r3.6)
            } else {
                self.set(now, State::Relay);
            }
            self.flush(now, out);
        } else if self.foreground {
            self.to_relay_connecting(now, out);
        } else {
            self.to_disconnected(now, false);
        }
    }

    /// 기다리던 요청을 지금 주 통로로.
    fn flush(&mut self, now: Ms, out: &mut Vec<Action>) {
        let Some(p) = self.primary() else { return };
        let q: Vec<u64> = self.queued.drain(..).collect();
        for lid in q {
            let Some(r) = self.inflight.get_mut(&lid) else { continue };
            if p == Via::Relay && r.class == Class::Attachment {
                self.inflight.remove(&lid);
                self.failed.insert(lid);
                out.push(Action::Fail { lid, err: "relay_attachment_blocked" });
                continue;
            }
            r.via = Some(p);
            r.sent_at = now;
            r.sends += 1;
            out.push(if r.sends == 1 { Action::Send { lid, via: p } } else { Action::Resend { lid, via: p } });
        }
    }

    fn submit(&mut self, now: Ms, lid: u64, class: Class, out: &mut Vec<Action>) {
        if self.inflight.contains_key(&lid) || self.delivered.contains(&lid) || self.failed.contains(&lid) {
            return; // 같은 논리 요청을 두 번 넣지 않는다
        }
        match self.primary() {
            Some(Via::Relay) if class == Class::Attachment => {
                self.failed.insert(lid);
                out.push(Action::Fail { lid, err: "relay_attachment_blocked" });
            }
            Some(p) => {
                self.inflight.insert(lid, Req { class, via: Some(p), sent_at: now, sends: 1 });
                out.push(Action::Send { lid, via: p });
            }
            None => {
                self.inflight.insert(lid, Req { class, via: None, sent_at: now, sends: 0 });
                self.queued.push_back(lid);
            }
        }
    }

    fn close_probe_if_any(&mut self, why: &'static str, out: &mut Vec<Action>) {
        if matches!(self.state, State::Probing | State::DirectHandshake | State::Direct) {
            out.push(Action::CloseProbe { sid: self.sid, why });
        }
        self.clear_probe();
    }

    fn timers(&mut self, now: Ms, out: &mut Vec<Action>) {
        // 같은 시각에 여러 기한이 겹칠 수 있어 몇 바퀴 돈다
        for _ in 0..4 {
            let before = (self.state, out.len());
            match self.state {
                State::RelayConnecting if self.relay_deadline.is_some_and(|d| now >= d) => self.to_disconnected(now, true),
                State::Disconnected if self.foreground && self.reconnect_at.is_some_and(|d| now >= d) => self.to_relay_connecting(now, out),
                State::Probing if self.probe_deadline.is_some_and(|d| now >= d) => {
                    out.push(Action::CloseProbe { sid: self.sid, why: "timeout" });
                    self.to_waiting(now);
                }
                State::DirectHandshake if self.ready_deadline.is_some_and(|d| now >= d) || self.hello_deadline.is_some_and(|d| now >= d) => {
                    out.push(Action::CloseProbe { sid: self.sid, why: "timeout" });
                    self.to_waiting(now);
                }
                State::Waiting if self.wait_until.is_some_and(|d| now >= d) => self.to_probing(now, out),
                State::Direct => {
                    if self.switch_hold_until.is_some_and(|h| now >= h || !self.relay_writes_inflight()) {
                        self.switch_hold_until = None;
                    }
                    if let Some(p) = self.ping_at {
                        if now >= p + self.cfg.ping_timeout_ms {
                            self.fallback(now, "failed", out);
                        }
                    } else if let Some(t) = self.oldest_direct() {
                        if now >= t.max(self.last_rx_direct) + self.cfg.inflight_silence_ms {
                            self.ping_at = Some(now);
                            out.push(Action::Ping { via: Via::Direct });
                        }
                    } else if now >= self.next_idle_ping {
                        self.ping_at = Some(now);
                        self.next_idle_ping = now + self.cfg.idle_ping_ms;
                        out.push(Action::Ping { via: Via::Direct });
                    }
                }
                _ => {}
            }
            // 직접 통로 중 중계 뒤에서 다시 붙이기
            if matches!(self.state, State::Direct | State::DirectHandshake) && !self.relay_up {
                if self.relay_connecting {
                    if self.relay_deadline.is_some_and(|d| now >= d) {
                        self.relay_connecting = false;
                        self.relay_deadline = None;
                        self.reconnect_at = Some(now + self.reconnect_delay());
                    }
                } else if self.reconnect_at.is_some_and(|d| now >= d) {
                    self.reconnect_at = None;
                    self.relay_connecting = true;
                    self.relay_deadline = Some(now + self.cfg.relay_hello_ms);
                    out.push(Action::ConnectRelay);
                }
            }
            if (self.state, out.len()) == before {
                break;
            }
        }
    }

    fn event(&mut self, now: Ms, ev: Event, out: &mut Vec<Action>) {
        match ev {
            Event::Tick => {}
            Event::Start => {
                self.foreground = true;
                if self.state == State::Disconnected {
                    self.to_relay_connecting(now, out);
                }
            }
            Event::RelayHelloOk { p2p } => {
                if !self.relay_connecting {
                    return; // 요청하지 않은 연결 결과
                }
                self.relay_up = true;
                self.relay_connecting = false;
                self.relay_deadline = None;
                self.reconnect_n = 0;
                self.reconnect_at = None;
                self.allowed = p2p && !self.killed && !self.unsupported;
                if self.state == State::RelayConnecting {
                    self.to_relay(now, out); // 이미 포그라운드면 곧바로 S3
                }
            }
            Event::RelayFailed => {
                if self.state == State::RelayConnecting {
                    self.to_disconnected(now, true);
                } else if self.relay_connecting {
                    self.relay_connecting = false;
                    self.relay_deadline = None;
                    self.reconnect_at = Some(now + self.reconnect_delay());
                }
            }
            Event::RelayDown => {
                if !self.relay_up && !self.relay_connecting {
                    return;
                }
                self.relay_up = false;
                match self.state {
                    State::Relay | State::Waiting | State::RelayConnecting => self.to_disconnected(now, true),
                    State::Probing => {
                        out.push(Action::CloseProbe { sid: self.sid, why: "bye" });
                        self.to_disconnected(now, true);
                    }
                    State::DirectHandshake | State::Direct => {
                        self.relay_connecting = false;
                        self.relay_deadline = None;
                        self.switch_hold_until = None;
                        // 중계에서 진행 중이던 것은 직접 통로(있으면)로 다시
                        let lids: Vec<u64> = self.inflight.iter().filter(|(_, r)| r.via == Some(Via::Relay)).map(|(l, _)| *l).collect();
                        for lid in lids {
                            let r = self.inflight.get_mut(&lid).unwrap();
                            r.via = None;
                            self.queued.push_back(lid);
                        }
                        self.flush(now, out);
                        self.reconnect_at = Some(now + self.reconnect_delay());
                    }
                    State::Disconnected | State::Fallback => {}
                }
            }
            Event::Foreground => {
                self.foreground = true;
                match self.state {
                    State::Disconnected => self.to_relay_connecting(now, out),
                    State::Relay => self.to_probing(now, out),
                    _ => {}
                }
            }
            Event::Background => {
                self.foreground = false;
                self.close_probe_if_any("bye", out);
                if self.state != State::Disconnected {
                    out.push(Action::CloseRelay);
                }
                self.wait_until = None;
                self.ping_at = None;
                self.switch_hold_until = None;
                self.to_disconnected(now, false);
            }
            Event::NetChanged => match self.state {
                State::Waiting | State::Relay => self.to_probing(now, out),
                State::Probing | State::DirectHandshake => {
                    out.push(Action::CloseProbe { sid: self.sid, why: "replaced" });
                    self.to_probing(now, out);
                }
                State::Direct => self.fallback(now, "replaced", out),
                _ => {}
            },
            Event::UserRetry => {
                if matches!(self.state, State::Waiting | State::Relay) {
                    self.to_probing(now, out);
                }
            }
            Event::KillSwitch => {
                self.killed = true;
                self.allowed = false;
                match self.state {
                    State::Probing | State::DirectHandshake => {
                        out.push(Action::CloseProbe { sid: self.sid, why: "off" });
                        self.to_waiting(now); // allowed=false → S2
                    }
                    State::Direct => self.fallback(now, "off", out),
                    State::Waiting => {
                        self.wait_until = None;
                        self.set(now, State::Relay);
                    }
                    _ => {}
                }
            }
            Event::OfferRejected { sid, off } => {
                if sid == self.sid && self.state == State::Probing {
                    out.push(Action::CloseProbe { sid, why: "failed" });
                    if off {
                        self.allowed = false;
                    }
                    self.to_waiting(now);
                }
            }
            Event::Answer { sid } => {
                if sid == self.sid && self.state == State::Probing && !self.answered {
                    self.answered = true;
                    self.probe_deadline = Some(now + self.cfg.channel_ms);
                }
            }
            Event::DirectUnsupported { sid } => {
                if sid == self.sid && matches!(self.state, State::Probing | State::DirectHandshake) {
                    out.push(Action::CloseProbe { sid, why: "failed" });
                    self.unsupported = true;
                    self.allowed = false;
                    self.to_waiting(now); // allowed=false → S2 고정
                }
            }
            Event::DcOpen { sid } => {
                if sid == self.sid && self.state == State::Probing {
                    self.set(now, State::DirectHandshake);
                    self.probe_deadline = None;
                    self.ready_deadline = Some(now + self.cfg.ready_ms);
                    self.hello_deadline = Some(now + self.cfg.dc_hello_ms);
                    out.push(Action::Wake { sid });
                }
            }
            Event::PcReady { sid } => {
                // 준비 신호는 200ms 마다 여러 번 온다 — 첫 번째만 쓴다(나머지는 버림)
                if sid == self.sid && self.state == State::DirectHandshake && !self.msg1_sent {
                    self.msg1_sent = true;
                    self.ready_deadline = None;
                    out.push(Action::DirectHandshake { sid });
                }
            }
            Event::DirectFailed { sid } => {
                if sid != self.sid {
                    return;
                }
                match self.state {
                    State::Probing | State::DirectHandshake => {
                        out.push(Action::CloseProbe { sid, why: "failed" });
                        self.to_waiting(now);
                    }
                    State::Direct => self.fallback(now, "failed", out),
                    _ => {}
                }
            }
            Event::DcHelloOk { sid } => {
                if sid == self.sid && self.state == State::DirectHandshake && self.msg1_sent {
                    self.to_direct(now, out);
                }
            }
            Event::DcHelloErr { sid } => {
                if sid == self.sid && self.state == State::DirectHandshake {
                    out.push(Action::CloseProbe { sid, why: "failed" });
                    self.to_waiting(now);
                }
            }
            Event::Rx { via } => {
                if via == Via::Direct && self.state == State::Direct {
                    self.last_rx_direct = now;
                    self.ping_at = None;
                }
            }
            Event::Request { lid, class } => self.submit(now, lid, class, out),
            Event::SendTooBig { lid } => {
                // 설계상 Noise 프레임은 늘 한도 안 — 걸렸으면 버그. 보낸 것이 없으므로 통로는 그대로, 그 요청만 실패
                if self.inflight.remove(&lid).is_some() {
                    self.queued.retain(|x| *x != lid);
                    self.failed.insert(lid);
                    out.push(Action::Fail { lid, err: "too_big" });
                }
            }
            Event::Response { lid, via } => {
                if via == Via::Direct && self.state == State::Direct {
                    self.last_rx_direct = now;
                    self.ping_at = None;
                }
                if self.delivered.contains(&lid) || self.failed.contains(&lid) {
                    self.dup_responses += 1;
                } else if self.inflight.remove(&lid).is_some() {
                    self.queued.retain(|x| *x != lid);
                    self.delivered.insert(lid);
                    out.push(Action::Deliver { lid, via });
                } else {
                    self.dup_responses += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use State::*;

    fn up_relay(f: &mut Fsm, t: Ms) -> Vec<Action> {
        let mut a = f.step(t, Event::Start);
        a.extend(f.step(t + 300, Event::RelayHelloOk { p2p: true }));
        a
    }

    /// S3 → S5 의 정상 순서: answer → 채널 열림(깨우기) → 준비 신호(첫 Noise) → hello
    fn open_direct(f: &mut Fsm, t: Ms, sid: u64) {
        f.step(t, Event::Answer { sid });
        assert_eq!(f.step(t + 100, Event::DcOpen { sid }), vec![Action::Wake { sid }]);
        assert_eq!(f.step(t + 110, Event::PcReady { sid }), vec![Action::DirectHandshake { sid }]);
        f.step(t + 150, Event::DcHelloOk { sid });
    }

    fn to_direct(f: &mut Fsm, t: Ms) -> u64 {
        up_relay(f, t);
        let sid = f.sid();
        assert_eq!(f.state(), Probing);
        open_direct(f, t + 900, sid);
        assert_eq!(f.state(), Direct);
        sid
    }

    fn has(a: &[Action], x: &Action) -> bool {
        a.contains(x)
    }

    #[test]
    fn happy_path_s0_to_s5() {
        let mut f = Fsm::new(Config::default());
        assert_eq!(f.step(0, Event::Start), vec![Action::ConnectRelay]);
        assert_eq!(f.state(), RelayConnecting);
        assert_eq!(f.step(300, Event::RelayHelloOk { p2p: true }), vec![Action::StartProbe { sid: 1 }]);
        assert_eq!(f.state(), Probing);
        assert!(f.step(500, Event::Answer { sid: 1 }).is_empty());
        assert_eq!(f.step(1200, Event::DcOpen { sid: 1 }), vec![Action::Wake { sid: 1 }]);
        // 준비 신호 전에는 첫 Noise 를 보내지 않는다 · hello 성공도 무시
        assert!(f.step(1250, Event::DcHelloOk { sid: 1 }).is_empty());
        assert_eq!(f.state(), DirectHandshake);
        assert_eq!(f.step(1260, Event::PcReady { sid: 1 }), vec![Action::DirectHandshake { sid: 1 }]);
        assert!(f.step(1270, Event::PcReady { sid: 1 }).is_empty(), "준비 신호 중복은 버림");
        f.step(1300, Event::DcHelloOk { sid: 1 });
        assert_eq!(f.state(), Direct);
        assert_eq!(f.primary(), Some(Via::Direct));
        let codes: Vec<&str> = f.trace.iter().map(|(_, s)| s.code()).collect();
        assert_eq!(codes, ["S0", "S1", "S2", "S3", "S4", "S5"]);
    }

    #[test]
    fn no_caps_or_killswitch_stays_relay() {
        let mut f = Fsm::new(Config::default());
        f.step(0, Event::Start);
        assert!(f.step(300, Event::RelayHelloOk { p2p: false }).is_empty());
        assert_eq!(f.state(), Relay);
        assert!(f.step(400, Event::Foreground).is_empty());
        assert!(f.step(500, Event::UserRetry).is_empty());
        assert_eq!(f.state(), Relay);
        let mut g = Fsm::new(Config::default());
        to_direct(&mut g, 0);
        let a = g.step(5000, Event::KillSwitch);
        assert!(has(&a, &Action::CloseProbe { sid: 1, why: "off" }));
        assert_eq!(g.state(), Relay);
        assert!(g.step(100_000, Event::NetChanged).is_empty());
        assert_eq!(g.state(), Relay);
    }

    /// answer 5초 · answer 뒤 8초 → S6 백오프 30초 → 2분 → 10분, 재시도는 즉시
    #[test]
    fn probe_timeout_then_backoff_30s_2m_10m() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        let t0 = 300;
        assert!(f.step(t0 + 4_999, Event::Tick).is_empty());
        assert_eq!(f.step(t0 + 5_000, Event::Tick), vec![Action::CloseProbe { sid: 1, why: "timeout" }], "answer 5초");
        assert_eq!(f.state(), Waiting);
        assert_eq!(f.next_deadline(), Some(t0 + 5_000 + 30_000));
        assert_eq!(f.step(t0 + 35_000, Event::Tick), vec![Action::StartProbe { sid: 2 }]);
        f.step(t0 + 36_000, Event::Answer { sid: 2 });
        assert!(f.step(t0 + 43_999, Event::Tick).is_empty());
        f.step(t0 + 44_000, Event::Tick);
        assert_eq!(f.state(), Waiting, "answer 뒤 8초");
        assert_eq!(f.next_deadline(), Some(t0 + 44_000 + 120_000));
        f.step(t0 + 164_000, Event::Tick);
        f.step(t0 + 169_000, Event::Tick);
        assert_eq!(f.next_deadline(), Some(t0 + 169_000 + 600_000));
        assert_eq!(f.step(t0 + 170_000, Event::UserRetry), vec![Action::StartProbe { sid: 4 }]);
    }

    /// 폰 PoC F3 회귀: answer 를 4.9초에 받으면 승격(이후 8초 새로), 5.1초면 이미 S6(거짓 포기와 구분)
    #[test]
    fn late_answer_split_timers() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        let t0 = 300;
        f.step(t0 + 4_900, Event::Answer { sid: 1 });
        assert_eq!(f.state(), Probing);
        assert_eq!(f.next_deadline(), Some(t0 + 4_900 + 8_000), "answer 뒤 8초는 새로 센다");
        f.step(t0 + 12_000, Event::DcOpen { sid: 1 });
        f.step(t0 + 12_050, Event::PcReady { sid: 1 });
        f.step(t0 + 12_100, Event::DcHelloOk { sid: 1 });
        assert_eq!(f.state(), Direct, "4.9초 answer 는 승격");
        let mut g = Fsm::new(Config::default());
        up_relay(&mut g, 0);
        g.step(t0 + 5_100, Event::Tick);
        assert_eq!(g.state(), Waiting);
        assert!(g.step(t0 + 5_100, Event::Answer { sid: 1 }).is_empty(), "5.1초 answer 는 늦음 — 옛 시도");
        assert_eq!(g.state(), Waiting);
    }

    /// 깨우기 → 준비 신호 1초 없음 → S6 · 3초 전체 · 준비 신호 늦게 와도 1초 안이면 승격
    #[test]
    fn ready_signal_rules() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        f.step(1000, Event::Answer { sid: 1 });
        assert_eq!(f.step(1500, Event::DcOpen { sid: 1 }), vec![Action::Wake { sid: 1 }]);
        assert!(f.step(2499, Event::Tick).is_empty());
        assert_eq!(f.step(2500, Event::Tick), vec![Action::CloseProbe { sid: 1, why: "timeout" }], "준비 신호 1초");
        assert_eq!(f.state(), Waiting);
        // 준비 신호는 받았지만 hello 가 3초를 넘김
        let mut g = Fsm::new(Config::default());
        up_relay(&mut g, 0);
        g.step(1000, Event::Answer { sid: 1 });
        g.step(1500, Event::DcOpen { sid: 1 });
        assert_eq!(g.step(2400, Event::PcReady { sid: 1 }), vec![Action::DirectHandshake { sid: 1 }]);
        assert!(g.step(4499, Event::Tick).is_empty());
        assert_eq!(g.step(4500, Event::Tick), vec![Action::CloseProbe { sid: 1, why: "timeout" }], "S4 3초");
        // 다른 시도의 준비 신호는 무시
        let mut h = Fsm::new(Config::default());
        up_relay(&mut h, 0);
        h.step(600, Event::Answer { sid: 1 });
        h.step(700, Event::DcOpen { sid: 1 });
        assert!(h.step(710, Event::PcReady { sid: 9 }).is_empty());
    }

    /// 승격 중 끊김: S3 에서 중계 끊김 → S0, 시도 닫고 재연결 / S4 에서 채널 닫힘 → S6
    #[test]
    fn disconnect_during_promotion() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        assert_eq!(f.step(1000, Event::RelayDown), vec![Action::CloseProbe { sid: 1, why: "bye" }]);
        assert_eq!(f.state(), Disconnected);
        let d = f.next_deadline().unwrap();
        assert!((2000..=3000).contains(&d), "1초 + 0~100% 지터: {d}");
        assert_eq!(f.step(d, Event::Tick), vec![Action::ConnectRelay]);
        f.step(d + 200, Event::RelayHelloOk { p2p: true });
        assert_eq!(f.state(), Probing);
        let sid = f.sid();
        f.step(d + 300, Event::Answer { sid });
        f.step(d + 500, Event::DcOpen { sid });
        assert_eq!(f.step(d + 600, Event::DirectFailed { sid }), vec![Action::CloseProbe { sid, why: "failed" }]);
        assert_eq!(f.state(), Waiting);
        // 옛 시도의 늦은 사건은 무시
        assert!(f.step(d + 700, Event::DcHelloOk { sid }).is_empty());
        assert!(f.step(d + 700, Event::DcOpen { sid: 1 }).is_empty());
        assert_eq!(f.state(), Waiting);
    }

    /// 양쪽 동시 승격: 탐색 중 재시도는 두 번째 시도를 만들지 않고, 망 바뀜은 시도를 교체한다.
    #[test]
    fn concurrent_promotion_attempts() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        assert!(f.step(500, Event::UserRetry).is_empty());
        assert!(f.step(600, Event::Foreground).is_empty());
        assert_eq!(f.sid(), 1);
        assert_eq!(f.step(700, Event::NetChanged), vec![Action::CloseProbe { sid: 1, why: "replaced" }, Action::StartProbe { sid: 2 }]);
        f.step(750, Event::Answer { sid: 2 });
        assert!(f.step(800, Event::DcOpen { sid: 1 }).is_empty());
        assert_eq!(f.step(900, Event::DcOpen { sid: 2 }), vec![Action::Wake { sid: 2 }]);
        assert!(f.step(950, Event::OfferRejected { sid: 1, off: false }).is_empty());
        f.step(960, Event::PcReady { sid: 2 });
        f.step(1000, Event::DcHelloOk { sid: 2 });
        assert_eq!(f.state(), Direct);
    }

    /// 복귀: 진행 중 요청이 있는데 2초 무수신 → ping → 1.5초 무응답 → 중계로 재전송(5초 안) → **S6**
    #[test]
    fn fallback_within_5s_and_resend_same_lid() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        let t = 10_000;
        assert_eq!(f.step(t, Event::Request { lid: 7, class: Class::WriteRid }), vec![Action::Send { lid: 7, via: Via::Direct }]);
        assert!(f.step(t + 1_999, Event::Tick).is_empty());
        assert_eq!(f.step(t + 2_000, Event::Tick), vec![Action::Ping { via: Via::Direct }]);
        assert!(f.step(t + 3_499, Event::Tick).is_empty());
        let a = f.step(t + 3_500, Event::Tick);
        assert!(has(&a, &Action::Resend { lid: 7, via: Via::Relay }), "{a:?}");
        assert!(has(&a, &Action::CloseProbe { sid: 1, why: "failed" }));
        assert_eq!(f.state(), Waiting, "S7 → S6(r3.6)");
        assert!(f.trace.iter().any(|(_, s)| *s == Fallback));
        assert_eq!(f.step(t + 3_650, Event::Response { lid: 7, via: Via::Relay }), vec![Action::Deliver { lid: 7, via: Via::Relay }]);
        // 늦게 온 직접 응답(경합)은 두 번 전달하지 않는다
        assert!(f.step(t + 3_700, Event::Response { lid: 7, via: Via::Direct }).is_empty());
        assert_eq!(f.dup_responses, 1);
    }

    /// (r3.6) 포그라운드에서 복귀하면 S6 30초 뒤 다시 승격한다 — 중계에 갇히지 않음(PoC 의 S7 → S2 막다른 길 회귀)
    #[test]
    fn fallback_then_s6_then_repromote() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        f.step(5_000, Event::DirectFailed { sid: 1 });
        assert_eq!(f.state(), Waiting);
        assert_eq!(f.next_deadline(), Some(35_000));
        assert_eq!(f.step(35_000, Event::Tick), vec![Action::StartProbe { sid: 2 }]);
        open_direct(&mut f, 35_500, 2);
        assert_eq!(f.state(), Direct);
        // 다시 성공하면 백오프는 처음(30초)부터
        f.step(40_000, Event::DirectFailed { sid: 2 });
        assert_eq!(f.next_deadline(), Some(70_000));
        // 복귀 중 망 바뀜이면 즉시 S3
        assert_eq!(f.step(41_000, Event::NetChanged), vec![Action::StartProbe { sid: 3 }]);
    }

    #[test]
    fn attachment_never_on_relay() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        f.step(1000, Event::Request { lid: 1, class: Class::Attachment });
        f.step(1000, Event::Request { lid: 2, class: Class::Read });
        let a = f.step(1500, Event::DirectFailed { sid: 1 });
        assert!(has(&a, &Action::Fail { lid: 1, err: "relay_attachment_blocked" }));
        assert!(has(&a, &Action::Resend { lid: 2, via: Via::Relay }));
        assert_eq!(f.step(1600, Event::Request { lid: 3, class: Class::Attachment }), vec![Action::Fail { lid: 3, err: "relay_attachment_blocked" }]);
    }

    /// 크기: 상대 한도가 조각 모드로도 모자라면 S2 고정 · 직접 중 송신 전 길이 검사에 걸리면 그 요청만 실패하고 **통로 유지**(B-6)
    #[test]
    fn size_limit_policies() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        assert_eq!(f.step(500, Event::DirectUnsupported { sid: 1 }), vec![Action::CloseProbe { sid: 1, why: "failed" }]);
        assert_eq!(f.state(), Relay);
        assert!(f.step(600, Event::NetChanged).is_empty());
        assert!(f.step(700, Event::UserRetry).is_empty());
        assert!(f.step(1_000_000, Event::Tick).is_empty());
        f.step(1_000_100, Event::RelayDown);
        let d = f.next_deadline().unwrap();
        f.step(d, Event::Tick);
        let a = f.step(d + 100, Event::RelayHelloOk { p2p: true });
        assert!(!a.iter().any(|x| matches!(x, Action::StartProbe { .. })), "{a:?}");
        // 직접 중 TooBig — 그 요청만 실패, 상태·주 통로 그대로, 다음 요청은 직접으로
        let mut g = Fsm::new(Config::default());
        to_direct(&mut g, 0);
        g.step(2_000, Event::Request { lid: 9, class: Class::WriteX });
        assert_eq!(g.step(2_010, Event::SendTooBig { lid: 9 }), vec![Action::Fail { lid: 9, err: "too_big" }]);
        assert_eq!(g.state(), Direct);
        assert_eq!(g.step(2_020, Event::Request { lid: 10, class: Class::Read }), vec![Action::Send { lid: 10, via: Via::Direct }]);
        assert!(g.step(2_030, Event::Response { lid: 9, via: Via::Direct }).is_empty(), "실패한 요청의 응답은 버림");
    }

    #[test]
    fn idle_ping_every_10s_and_rx_resets() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        let t = 1_050;
        assert_eq!(f.next_deadline(), Some(t + 10_000));
        assert_eq!(f.step(t + 10_000, Event::Tick), vec![Action::Ping { via: Via::Direct }]);
        f.step(t + 10_030, Event::Rx { via: Via::Direct });
        assert_eq!(f.state(), Direct);
        assert_eq!(f.step(t + 20_000, Event::Tick), vec![Action::Ping { via: Via::Direct }]);
        let a = f.step(t + 21_500, Event::Tick);
        assert!(has(&a, &Action::CloseProbe { sid: 1, why: "failed" }));
        assert_eq!(f.state(), Waiting);
    }

    /// §7-7: 승격 순간 중계에서 쓰기가 진행 중이면 최대 2초 주 통로를 유지.
    #[test]
    fn switch_waits_for_inflight_relay_write() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        assert_eq!(f.step(400, Event::Request { lid: 1, class: Class::WriteX }), vec![Action::Send { lid: 1, via: Via::Relay }]);
        open_direct(&mut f, 850, 1);
        assert_eq!(f.state(), Direct);
        assert_eq!(f.primary(), Some(Via::Relay));
        assert_eq!(f.step(1100, Event::Request { lid: 2, class: Class::WriteRid }), vec![Action::Send { lid: 2, via: Via::Relay }]);
        f.step(1200, Event::Response { lid: 1, via: Via::Relay });
        f.step(1300, Event::Response { lid: 2, via: Via::Relay });
        f.step(1300, Event::Tick);
        assert_eq!(f.primary(), Some(Via::Direct));
        let mut g = Fsm::new(Config::default());
        up_relay(&mut g, 0);
        g.step(400, Event::Request { lid: 1, class: Class::WriteRid });
        open_direct(&mut g, 850, 1);
        g.step(2999, Event::Tick);
        assert_eq!(g.primary(), Some(Via::Relay));
        g.step(3000, Event::Tick);
        assert_eq!(g.primary(), Some(Via::Direct), "2초 상한");
    }

    #[test]
    fn background_closes_direct_and_requeues() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        f.step(2000, Event::Request { lid: 1, class: Class::WriteRid });
        let a = f.step(2100, Event::Background);
        assert!(has(&a, &Action::CloseProbe { sid: 1, why: "bye" }) && has(&a, &Action::CloseRelay));
        assert_eq!(f.state(), Disconnected);
        assert_eq!(f.next_deadline(), None, "백그라운드에서는 재연결하지 않는다");
        assert_eq!(f.step(60_000, Event::Foreground), vec![Action::ConnectRelay]);
        let a = f.step(60_300, Event::RelayHelloOk { p2p: true });
        assert!(has(&a, &Action::Resend { lid: 1, via: Via::Relay }), "{a:?}");
    }

    #[test]
    fn relay_down_while_direct_keeps_direct_and_reconnects() {
        let mut f = Fsm::new(Config::default());
        to_direct(&mut f, 0);
        f.step(2000, Event::RelayDown);
        assert_eq!(f.state(), Direct);
        assert_eq!(f.primary(), Some(Via::Direct));
        let d = f.next_deadline().unwrap();
        assert!((3000..=4000).contains(&d), "{d}");
        assert_eq!(f.step(d, Event::Tick), vec![Action::ConnectRelay]);
        f.step(d + 100, Event::RelayHelloOk { p2p: true });
        assert!(f.relay_up());
        f.step(d + 200, Event::Request { lid: 5, class: Class::Read });
        assert!(has(&f.step(d + 300, Event::DirectFailed { sid: 1 }), &Action::Resend { lid: 5, via: Via::Relay }));
    }

    #[test]
    fn dup_request_and_unknown_response() {
        let mut f = Fsm::new(Config::default());
        up_relay(&mut f, 0);
        assert_eq!(f.step(400, Event::Request { lid: 1, class: Class::Read }).len(), 1);
        assert!(f.step(401, Event::Request { lid: 1, class: Class::Read }).is_empty());
        assert!(f.step(500, Event::Response { lid: 99, via: Via::Relay }).is_empty());
        assert_eq!(f.dup_responses, 1);
    }

    // ── 무작위 사건열 시험(가짜 세계) ────────────────────────────────────────

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn chance(&mut self, per_mille: u64) -> bool {
            self.next() % 1000 < per_mille
        }
    }

    /// 중계·직접 통로를 흉내 내는 세계. PC 는 쓰기를 lid(= rid/x) 로 한 번만 적용한다.
    struct World {
        relay_reachable: bool,
        relay_on: bool,
        direct_possible: bool,
        direct_sid: u64,
        direct_alive: bool,
        p2p: bool,
        pending: Vec<(Ms, u64, Event)>,
        relay_gen: u64,
        applied: BTreeMap<u64, u32>,
        class: BTreeMap<u64, Class>,
        delivered: BTreeMap<u64, u32>,
        failed: BTreeMap<u64, u32>,
        direct_blocked_since_bg: bool,
        violations: Vec<String>,
        fault_at: Option<Ms>,
        fallback_ms: Vec<Ms>,
    }

    impl World {
        fn new() -> Self {
            World {
                relay_reachable: true,
                relay_on: false,
                direct_possible: true,
                direct_sid: 0,
                direct_alive: false,
                p2p: true,
                pending: vec![],
                relay_gen: 0,
                applied: BTreeMap::new(),
                class: BTreeMap::new(),
                delivered: BTreeMap::new(),
                failed: BTreeMap::new(),
                direct_blocked_since_bg: false,
                violations: vec![],
                fault_at: None,
                fallback_ms: vec![],
            }
        }

        fn later(&mut self, at: Ms, gen: u64, ev: Event) {
            self.pending.push((at, gen, ev));
        }

        fn act(&mut self, now: Ms, a: &Action, r: &mut Rng) {
            match a {
                Action::ConnectRelay => {
                    self.relay_gen += 1;
                    let g = self.relay_gen;
                    if self.relay_reachable {
                        self.relay_on = true;
                        let p2p = self.p2p;
                        self.later(now + 200 + r.next() % 300, g, Event::RelayHelloOk { p2p });
                    } else {
                        self.later(now + 500, g, Event::RelayFailed);
                    }
                }
                Action::CloseRelay => {
                    self.relay_on = false;
                    self.relay_gen += 1;
                }
                Action::StartProbe { sid } => {
                    self.direct_blocked_since_bg = false;
                    if self.direct_possible {
                        self.direct_sid = *sid;
                        self.direct_alive = true;
                        // PC build 지연(폰 PoC F3)을 흉내: 가끔 answer 가 5초를 넘긴다
                        let ans = if r.chance(50) { 4_000 + r.next() % 2_000 } else { 30 + r.next() % 300 };
                        self.later(now + ans, 0, Event::Answer { sid: *sid });
                        self.later(now + ans + 300 + r.next() % 1500, 0, Event::DcOpen { sid: *sid });
                    }
                }
                Action::Wake { sid } => {
                    // 깨우기 바이트는 가끔 사라진다(목적은 들어오는 패킷) — 준비 신호는 PC 가 200ms 마다 보낸다
                    if self.direct_sid == *sid && self.direct_alive {
                        let d = if r.chance(30) { 1_200 } else { r.next() % 400 };
                        self.later(now + d, 0, Event::PcReady { sid: *sid });
                    }
                }
                Action::DirectHandshake { sid } => {
                    if self.direct_sid == *sid && self.direct_alive {
                        self.later(now + 50, 0, Event::DcHelloOk { sid: *sid });
                    }
                }
                Action::CloseProbe { sid, .. } => {
                    if self.direct_sid == *sid {
                        self.direct_sid = 0;
                        self.direct_alive = false;
                        // 가끔 닫기 전에 떠난 직접 응답이 뒤늦게 도착(경합) — 나머지는 버린다
                        let keep_race = r.chance(300);
                        self.pending.retain(|(_, _, e)| match e {
                            Event::Response { via: Via::Direct, .. } => keep_race,
                            Event::Rx { via: Via::Direct } | Event::DcOpen { .. } | Event::DcHelloOk { .. } | Event::Answer { .. } | Event::PcReady { .. } => false,
                            _ => true,
                        });
                    }
                }
                Action::Ping { via: Via::Direct } => {
                    if self.direct_alive {
                        self.later(now + 30, 0, Event::Rx { via: Via::Direct });
                    }
                }
                Action::Ping { via: Via::Relay } => {}
                Action::Send { lid, via } | Action::Resend { lid, via } => {
                    let c = self.class[lid];
                    if *via == Via::Relay && c == Class::Attachment {
                        self.violations.push(format!("첨부 lid {lid} 를 중계로 보냄"));
                    }
                    if *via == Via::Direct && self.direct_blocked_since_bg {
                        self.violations.push(format!("백그라운드 뒤 직접으로 보냄 lid {lid}"));
                    }
                    let alive = match via {
                        Via::Relay => self.relay_on,
                        Via::Direct => self.direct_alive,
                    };
                    if alive {
                        if matches!(c, Class::WriteRid | Class::WriteX | Class::Attachment) {
                            let n = self.applied.entry(*lid).or_default();
                            if *n == 0 {
                                *n = 1; // rid·x 중복 방지: 처음만 적용
                            }
                        }
                        // 직접 통로는 가끔 "적용한 직후 통로가 죽어 응답 유실"
                        if *via == Via::Direct && r.chance(50) {
                            self.direct_alive = false;
                            return;
                        }
                        let rtt = if *via == Via::Relay { 150 } else { 30 };
                        let g = if *via == Via::Relay { self.relay_gen } else { 0 };
                        self.later(now + rtt, g, Event::Response { lid: *lid, via: *via });
                    }
                }
                Action::Deliver { lid, .. } => {
                    *self.delivered.entry(*lid).or_default() += 1;
                    if let Some(f) = self.fault_at.take() {
                        self.fallback_ms.push(now - f);
                    }
                }
                Action::Fail { lid, err } => {
                    *self.failed.entry(*lid).or_default() += 1;
                    if *err != "relay_attachment_blocked" || self.class[lid] != Class::Attachment {
                        self.violations.push(format!("잘못된 실패 lid {lid} {err}"));
                    }
                }
            }
        }
    }

    fn run_world(seed: u64, steps: u64) -> (World, Fsm) {
        let mut r = Rng(seed | 1);
        let mut f = Fsm::new(Config { seed, ..Config::default() });
        let mut w = World::new();
        let mut now: Ms = 0;
        let mut lid = 0u64;
        let mut acts = f.step(0, Event::Start);
        let classes = [Class::Read, Class::WriteRid, Class::WriteX, Class::Attachment];
        for i in 0..steps {
            for a in acts.drain(..) {
                w.act(now, &a, &mut r);
            }
            now += 50;
            let healing = i >= steps - 4000; // 마지막 200초는 치유(장애 없음)
            if healing {
                w.relay_reachable = true;
                w.direct_possible = true;
            }
            let mut evs: Vec<Event> = vec![];
            if !healing {
                if r.chance(3) && w.relay_on {
                    w.relay_on = false;
                    w.relay_gen += 1;
                    evs.push(Event::RelayDown);
                }
                if r.chance(4) && w.direct_alive {
                    w.direct_alive = false; // 조용한 장애(UDP 차단)
                    if f.state() == State::Direct && f.inflight_len() > 0 && w.fault_at.is_none() {
                        w.fault_at = Some(now);
                    }
                }
                if r.chance(2) {
                    w.relay_reachable = !w.relay_reachable;
                }
                if r.chance(2) {
                    w.direct_possible = !w.direct_possible;
                }
                if r.chance(2) {
                    evs.push(Event::NetChanged);
                }
                if r.chance(1) {
                    evs.push(Event::Background);
                    w.direct_blocked_since_bg = true;
                }
                if r.chance(3) {
                    evs.push(Event::Foreground);
                }
                if r.chance(2) {
                    evs.push(Event::UserRetry);
                }
            } else if i == steps - 4000 {
                evs.push(Event::Foreground);
            }
            if !healing && r.chance(60) {
                lid += 1;
                let c = classes[(r.next() % 4) as usize];
                w.class.insert(lid, c);
                evs.push(Event::Request { lid, class: c });
            }
            let mut due: Vec<(Ms, u64, Event)> = vec![];
            w.pending.retain(|x| {
                if x.0 <= now {
                    due.push(x.clone());
                    false
                } else {
                    true
                }
            });
            due.sort_by_key(|x| x.0);
            for (_, g, e) in due {
                let stale = match &e {
                    Event::RelayHelloOk { .. } | Event::RelayFailed => g != w.relay_gen,
                    Event::Response { via: Via::Relay, .. } => g != w.relay_gen || !w.relay_on,
                    _ => false,
                };
                if !stale {
                    evs.push(e);
                }
            }
            if evs.is_empty() {
                evs.push(Event::Tick);
            }
            for e in evs {
                if let Event::Background = e {
                    w.relay_on = false;
                    w.relay_gen += 1;
                }
                acts.extend(f.step(now, e));
                if f.state() == State::Direct && f.primary().is_none() {
                    w.violations.push("직접 상태인데 주 통로 없음".into());
                }
            }
        }
        for a in acts.drain(..) {
            w.act(now, &a, &mut r);
        }
        (w, f)
    }

    #[test]
    fn random_worlds_no_loss_no_dup_no_relay_attachment() {
        let mut total_lids = 0;
        let mut fallbacks = 0;
        let mut directs = 0;
        for seed in 1..=40u64 {
            let (w, f) = run_world(seed * 7919, 20_000);
            assert!(w.violations.is_empty(), "seed {seed}: {:?}", &w.violations[..w.violations.len().min(5)]);
            for (lid, c) in &w.class {
                let d = w.delivered.get(lid).copied().unwrap_or(0);
                let x = w.failed.get(lid).copied().unwrap_or(0);
                assert!(d + x == 1, "seed {seed} lid {lid} {c:?}: 전달 {d} 실패 {x} (유실 또는 중복)");
                if x == 1 {
                    assert_eq!(*c, Class::Attachment);
                }
                if d == 1 && *c != Class::Read {
                    assert_eq!(w.applied.get(lid).copied().unwrap_or(0), 1, "seed {seed} lid {lid}: 쓰기 적용 횟수");
                }
            }
            // 포그라운드면 멈춘 상태가 없다 — 직접이거나, 다시 승격할 기한이 잡혀 있다(S7 → S6 → S3, r3.6)
            assert!(
                f.state() == State::Direct || (f.state() != State::Relay && f.next_deadline().is_some()),
                "seed {seed}: 치유 200초 뒤 {:?} · 기한 {:?}",
                f.state(),
                f.next_deadline()
            );
            directs += f.trace.iter().filter(|(_, s)| *s == State::Direct).count();
            total_lids += w.class.len();
            fallbacks += f.fallbacks;
        }
        assert!(total_lids > 5_000, "{total_lids}");
        assert!(fallbacks > 50, "복귀가 충분히 일어나야 의미 있음: {fallbacks}");
        assert!(directs > 100, "{directs}");
    }

    /// 장애 주입 → 진행 중 요청의 첫 응답을 중계로 받기까지(가짜 시계) ≤ 5초 — 200회.
    #[test]
    fn fault_to_first_relay_response_le_5s_200_runs() {
        let mut worst = 0;
        for k in 0..200u64 {
            let mut f = Fsm::new(Config { seed: k + 1, ..Config::default() });
            to_direct(&mut f, 0);
            let t = 5_000 + (k * 37) % 9_000;
            f.step(t - 100, Event::Request { lid: 1, class: Class::WriteRid });
            f.step(t - 70, Event::Response { lid: 1, via: Via::Direct });
            f.step(t, Event::Request { lid: 2, class: Class::WriteRid });
            let mut now = t;
            let mut got = None;
            while now < t + 10_000 {
                now += 10;
                for a in f.step(now, Event::Tick) {
                    if let Action::Resend { lid: 2, via: Via::Relay } = a {
                        let back = f.step(now + 150, Event::Response { lid: 2, via: Via::Relay });
                        assert_eq!(back, vec![Action::Deliver { lid: 2, via: Via::Relay }]);
                        got = Some(now + 150 - t);
                    }
                }
                if got.is_some() {
                    break;
                }
            }
            let ms = got.expect("복귀 안 됨");
            worst = worst.max(ms);
            assert!(ms <= 5_000, "run {k}: {ms}ms");
        }
        assert!(worst >= 3_500, "탐지 2초+1.5초 = 3.5초 아래로 나올 수 없음: {worst}");
    }
}
