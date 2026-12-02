//! 직접 연결(P2P) — 설계 `DESIGN.md`(r4) §0-1 R6·R12·R16·R17 · §6-5 · §7 · §8 의 PC 쪽 규칙(순수 로직).
//! 실제 WebRTC 는 `engine`(빌드 기능 `p2p`, 기본 꺼짐 — 꺼진 빌드에는 webrtc 코드가 들어가지 않는다).
//!
//! 🚨 **켜는 조건**(코드로 우회하지 말 것): 직접 연결은 [`p2p_enabled`] 한 곳에서만 판정한다(§7-8) —
//! 빌드 기능 `p2p` ∧ PC 설정 `remote.p2p`(기본 1, §5-7 — 사용자가 끄는 설정) ∧ **env host 로 묶임**(PC 가 로컬로 가진 환경 id·계정 ∧ `ready.env`) ∧ `ready.p2p != 0`
//! (서버 킬 스위치, 낮추기 전용) ∧ (QR 기기 ∨ 계정 기기의 허가증 `p2p = 1`). 단독 PC(env 묶음 없음)는 **늘 꺼짐**.
//! 릴리스 빌드에 기능 `p2p` 를 켜는 것은 **직접 연결 성공률 측정 통과 + 퍼즈 1시간 무충돌 + 적대적 리뷰 + 출시 승인**
//! 뒤에만 한다. 환경변수·숨은 설정·서버 값으로 켜는 길을 만들지 마라(서버는 끄기만 할 수 있다). 서버 킬 스위치는 출시 게이트가 아니다.
//!
//! 🚨 SDP·후보·IP 는 로그·진단 기록에 남기지 않는다(종류·개수만).

// 규격 상수·검증 함수 일부는 PC 본체가 쓰지 않는다(꺼진 빌드·시험 클라이언트·폰/웹 대조용)
#![allow(dead_code)]

#[cfg(feature = "p2p")]
pub mod engine;
#[cfg(test)]
pub mod fsm;
#[cfg(test)]
pub mod inspect;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;

use rusqlite::Connection;

/// PC 설정 — 직접 연결(§5-7). **0.12.0 은 기본 꺼짐**(값이 "1" 일 때만 켬 — 설계 §5-7 의 기본 1 은 출시 게이트 뒤로 미룸).
/// 사용자가 켜는 설정일 뿐 — 빌드 기능·env 묶음·서버가 함께 참이어야 켜진다. 판정은 `grants::p2p_switch_on` 한 곳
pub const SETTING_P2P: &str = super::grants::P2P_SWITCH;
/// PC 설정 — 같은 네트워크(사설 주소) 후보 허용(기본 꺼짐 — Phase 3, 권한 창 회피 N17)
pub const SETTING_LAN: &str = "remote.p2p_lan";
/// 중계(서버 경유) 텍스트 전용 — 계정 기기가 중계로 보내는 요청 한 개의 최대 크기(설정값). 정상 요청은 몇 KB(답 글 4,000자 한도) —
/// 인코딩한 이미지를 글에 넣어 보내는 우회를 PC 에서 한 번 더 막는 방어선. 서버의 분당 예산(§8-4)이 주 장치다
pub const SETTING_TEXT_IN_MAX: &str = "remote.relay_text_in_max";
/// 같은 — 중계로 돌려주는 응답 한 개의 최대 크기(설정값). 기본은 메시지 한계(4 MiB)라 지금 동작을 바꾸지 않는다
/// (`turn` 문서는 600,000B 까지 — 텍스트 실측 p99 뒤 조정, 리뷰 r3.6 5)
pub const SETTING_TEXT_OUT_MAX: &str = "remote.relay_text_out_max";
pub const TEXT_IN_MAX_DEFAULT: usize = 64 * 1024;
pub const TEXT_OUT_MAX_DEFAULT: usize = super::crypto::MAX_MESSAGE;
/// 텍스트 전용 중계(설계 §8, R16): 계정 기기의 중계 통로에서 첨부·큰 프레임을 거절하는 코드와 고정 문구 — 문구는 영어 고정
/// (§8-2: 화면 문구는 클라이언트가 코드로 고른다). 전송 쪽(`client`)과 rpc 쪽(`rpc::att_via`)이 같은 값을 쓴다
pub const RELAY_ATT_BLOCKED: &str = "relay_attachment_blocked";
pub const RELAY_ATT_MSG: &str = "Attachments need a direct connection; the server relay carries text only.";

pub const SDP_MAX: usize = 16_384;
pub const CAND_PER_MSG: usize = 20;
pub const CAND_MAX_LEN: usize = 512;
pub const CAND_PER_ATTEMPT: usize = 64;
/// 데이터 채널 라벨(미리 정한 id 0, 순서·신뢰)
pub const LABEL: &str = "conoti-ai/1";
pub const WHY: &[&str] = &["timeout", "failed", "replaced", "off", "bye"];
/// 깨우기(클라이언트)·준비 신호(PC) 1바이트 — Noise 프레임(≥ 17B)과 길이로 갈린다
pub const POKE: u8 = 0x00;
/// Noise 프레임 최대(60,000 + 표지 1 + 태그 16)
pub const NOISE_FRAME_MAX: usize = super::crypto::MAX_FRAME;
/// 상대 `max-message-size` 가 Noise 최대보다 작을 때 쓰는 조각(설계 §7-4)
pub const SMALL_CHUNK: usize = 16_000;
/// 조각 모드로도 못 담는 한도 — 이보다 작으면 직접 통로를 쓰지 않는다(offer 거절)
pub const MIN_PEER_MAX: usize = SMALL_CHUNK + 17;
/// PC SCTP `max-message-size` — webrtc-rs 기본 65,536 고정(올려도 PC 송신은 자기 한도로 조용히 버려진다, 폰 PoC F1)
pub const LOCAL_MAX_MESSAGE: usize = 65_536;

// ── 후보·SDP 검증(§6-5) — 보내는 쪽·받는 쪽 모두 ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandType {
    Host,
    Srflx,
    Prflx,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CandVerdict {
    Keep(CandType),
    /// 사설 주소(LAN 끔이면 버림)
    Private,
    /// 늘 버림(루프백·`::`·0/8·멀티캐스트·브로드캐스트·포트 < 1024·relay·TCP)
    Drop(&'static str),
    Bad(&'static str),
}

/// `candidate:` 한 줄(앞의 `a=` 는 있어도 됨)을 §6-5 규칙으로 판정.
pub fn judge_candidate(line: &str, lan: bool) -> CandVerdict {
    if line.len() > CAND_MAX_LEN {
        return CandVerdict::Bad("too long");
    }
    let l = line.trim().trim_start_matches("a=");
    let Some(rest) = l.strip_prefix("candidate:") else { return CandVerdict::Bad("prefix") };
    let f: Vec<&str> = rest.split_ascii_whitespace().collect();
    // foundation component transport priority address port typ <type> ...
    if f.len() < 8 || f[6] != "typ" {
        return CandVerdict::Bad("fields");
    }
    if !f[2].eq_ignore_ascii_case("udp") {
        return CandVerdict::Drop("not udp");
    }
    let typ = match f[7] {
        "host" => CandType::Host,
        "srflx" => CandType::Srflx,
        "prflx" => CandType::Prflx,
        "relay" => return CandVerdict::Drop("relay"),
        _ => return CandVerdict::Bad("typ"),
    };
    let Ok(port) = f[5].parse::<u16>() else { return CandVerdict::Bad("port") };
    if port < 1024 {
        return CandVerdict::Drop("port<1024");
    }
    let addr = f[4];
    if addr.to_ascii_lowercase().ends_with(".local") {
        return if lan { CandVerdict::Keep(typ) } else { CandVerdict::Private };
    }
    let Ok(ip) = addr.parse::<IpAddr>() else { return CandVerdict::Bad("addr") };
    match classify_ip(&ip) {
        IpClass::Always(why) => CandVerdict::Drop(why),
        IpClass::Private if lan => CandVerdict::Keep(typ),
        IpClass::Private => CandVerdict::Private,
        IpClass::Public => CandVerdict::Keep(typ),
    }
}

enum IpClass {
    Always(&'static str),
    Private,
    Public,
}

fn classify_ip(ip: &IpAddr) -> IpClass {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            if v.is_loopback() {
                IpClass::Always("loopback")
            } else if o[0] == 0 {
                IpClass::Always("0/8")
            } else if v.is_multicast() {
                IpClass::Always("multicast")
            } else if v.is_broadcast() {
                IpClass::Always("broadcast")
            } else if o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 169 && o[1] == 254)
            {
                IpClass::Private
            } else {
                IpClass::Public
            }
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            if v.is_loopback() {
                IpClass::Always("loopback")
            } else if v.is_unspecified() {
                IpClass::Always("unspecified") // IPv6 없는 기기의 `[::]` 바인드(CP1, N60)
            } else if v.is_multicast() {
                IpClass::Always("multicast")
            } else if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
                IpClass::Public // NAT64 64:ff9b::/96 허용
            } else if (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 {
                IpClass::Private // ULA · 링크 로컬
            } else if let Some(v4) = v.to_ipv4_mapped() {
                classify_ip(&IpAddr::V4(v4))
            } else {
                IpClass::Public
            }
        }
    }
}

/// SDP 검증(§6-5): `m=` 줄은 `m=application … webrtc-datachannel` 하나만, `a=fingerprint` 는 sha-256 하나,
/// 안에 든 후보 줄도 같은 필터. 통과하면 후보 줄을 걸러 낸 SDP 를 돌려준다.
pub fn check_sdp(sdp: &str, lan: bool) -> Result<String, &'static str> {
    if sdp.len() > SDP_MAX {
        return Err("sdp too long");
    }
    if !sdp.starts_with("v=0") {
        return Err("sdp start");
    }
    let mut m_lines = 0;
    let mut fp = 0;
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split("\r\n").flat_map(|l| l.split('\n')) {
        if line.is_empty() {
            continue;
        }
        if let Some(m) = line.strip_prefix("m=") {
            m_lines += 1;
            let f: Vec<&str> = m.split_ascii_whitespace().collect();
            if f.len() < 4 || f[0] != "application" || f[3] != "webrtc-datachannel" {
                return Err("m line");
            }
        }
        if let Some(v) = line.strip_prefix("a=fingerprint:") {
            fp += 1;
            if !v.to_ascii_lowercase().starts_with("sha-256 ") {
                return Err("fingerprint alg");
            }
        }
        if line.starts_with("a=candidate:") && !matches!(judge_candidate(line, lan), CandVerdict::Keep(_)) {
            continue; // 걸러 낸다(오류는 아님)
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    if m_lines != 1 {
        return Err("m line count");
    }
    if fp != 1 {
        return Err("fingerprint count");
    }
    Ok(out)
}

/// SDP 의 `a=max-message-size:N` (없으면 RFC 8841 기본 65,536, 0 = 제한 없음)
pub fn sdp_max_message_size(sdp: &str) -> usize {
    sdp.split(['\r', '\n'])
        .find_map(|l| l.strip_prefix("a=max-message-size:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|n| if n == 0 { usize::MAX } else { n })
        .unwrap_or(65_536)
}

/// 상대 한도로 정하는 (송신 프레임 한도, 조각 크기) — 상대 한도가 Noise 최대보다 작으면 조각 16,000B(§7-4).
/// 조각 모드로도 못 담으면 None(이 상대와는 직접 통로를 쓰지 않는다).
pub fn send_plan(peer_max: usize) -> Option<(usize, usize)> {
    if peer_max >= NOISE_FRAME_MAX {
        Some((NOISE_FRAME_MAX, super::crypto::CHUNK))
    } else if peer_max >= MIN_PEER_MAX {
        Some((peer_max, SMALL_CHUNK))
    } else {
        None
    }
}

/// 후보 판정 사유 이름(집계용 — 주소는 남기지 않는다)
pub fn verdict_label(v: &CandVerdict) -> &'static str {
    match v {
        CandVerdict::Keep(_) => "keep",
        CandVerdict::Private => "private",
        CandVerdict::Drop(w) => w,
        CandVerdict::Bad(_) => "bad",
    }
}

/// sid = b64url 16B(22자, 패딩 없음)
pub fn check_sid(sid: &str) -> bool {
    sid.len() == 22 && super::unb64(sid).map(|b| b.len() == 16).unwrap_or(false) && !sid.contains('=')
}

/// `p2p_cand` 의 `c` 배열 검사 + 필터. (남길 후보, 버린 수)
pub fn filter_cands(c: &[String], lan: bool) -> Result<(Vec<String>, usize), &'static str> {
    filter_cands_with(c, lan, false)
}

/// `loopback_ok` 는 같은 프로세스 안 두 peer 시험에서만 참(운영은 늘 거짓 — 루프백은 늘 버린다)
pub(crate) fn filter_cands_with(c: &[String], lan: bool, loopback_ok: bool) -> Result<(Vec<String>, usize), &'static str> {
    if c.len() > CAND_PER_MSG {
        return Err("too many candidates");
    }
    let mut keep = Vec::new();
    let mut dropped = 0;
    for x in c {
        if x.len() > CAND_MAX_LEN {
            return Err("candidate too long");
        }
        match judge_candidate(x, lan) {
            CandVerdict::Keep(_) => keep.push(x.clone()),
            CandVerdict::Drop("loopback") if loopback_ok => keep.push(x.clone()),
            CandVerdict::Bad(_) => return Err("bad candidate"),
            _ => dropped += 1,
        }
    }
    Ok((keep, dropped))
}

/// 받아들인 `p2p_offer` 하나(진행 중이거나 직접 통로로 열린 것)
pub struct Attempt {
    pub pid: String,
    /// offer 가 온 중계 통로(신호를 돌려보낼 곳)
    pub relay_ch: i64,
    pub lan: bool,
    /// 이 시도의 직접 통로 번호(`1<<40` 대역)
    pub key: i64,
    /// `p2p_sid` 는 1회용 — 직접 통로 `hello` 성공에 소비(R6)
    pub hello_used: bool,
    /// 받은 후보 수(시도당 64개까지)
    pub cands: usize,
    #[cfg(feature = "p2p")]
    pub ctl: engine::AttemptCtl,
}

impl Attempt {
    pub fn kill(&self, why: super::transport::CloseWhy, echo: bool) {
        #[cfg(feature = "p2p")]
        self.ctl.kill(why, echo);
        #[cfg(not(feature = "p2p"))]
        let _ = (why, echo);
    }
    pub fn add_cand(&self, line: String) {
        #[cfg(feature = "p2p")]
        self.ctl.add_cand(line);
        #[cfg(not(feature = "p2p"))]
        let _ = line;
    }
}

// ── PC 받아들이기(§6-5 거절 규칙) — 순수 로직, 시계는 인자 ────────────────────────

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Reject {
    Off,
    Busy,
    Rejected,
}

impl Reject {
    pub fn code(&self) -> &'static str {
        match self {
            Reject::Off => "p2p_off",
            Reject::Busy => "busy",
            Reject::Rejected => "rejected",
        }
    }
}

/// 기기(pid)마다 진행 중 1개 · PC 전체 직접 통로 8개 · 기기마다 분당 6·시간당 30.
pub struct Admission {
    pub per_device: usize,
    pub total: usize,
    pub per_min: usize,
    pub per_hour: usize,
    live: HashMap<String, String>,        // sid → pid
    hist: HashMap<String, VecDeque<u64>>, // pid → 시도 시각(ms)
}

impl Default for Admission {
    fn default() -> Self {
        Self { per_device: 1, total: 8, per_min: 6, per_hour: 30, live: HashMap::new(), hist: HashMap::new() }
    }
}

impl Admission {
    /// 새 시도. 통과하면 등록한다(꺼짐 판정은 [`p2p_enabled`] 가 먼저 한다).
    pub fn admit(&mut self, now_ms: u64, pid: &str, sid: &str) -> Result<(), Reject> {
        let h = self.hist.entry(pid.to_string()).or_default();
        while h.front().is_some_and(|&t| now_ms.saturating_sub(t) >= 3_600_000) {
            h.pop_front();
        }
        let last_min = h.iter().filter(|&&t| now_ms.saturating_sub(t) < 60_000).count();
        if last_min >= self.per_min || h.len() >= self.per_hour {
            return Err(Reject::Rejected);
        }
        if self.live.contains_key(sid) {
            return Err(Reject::Busy);
        }
        let mine = self.live.values().filter(|p| *p == pid).count();
        if mine >= self.per_device || self.live.len() >= self.total {
            return Err(Reject::Busy);
        }
        h.push_back(now_ms);
        self.live.insert(sid.to_string(), pid.to_string());
        Ok(())
    }

    /// 시도가 끝남(직접 통로가 된 뒤에는 그 통로가 닫힐 때 푼다).
    pub fn release(&mut self, sid: &str) {
        self.live.remove(sid);
    }

    pub fn owner(&self, sid: &str) -> Option<&str> {
        self.live.get(sid).map(String::as_str)
    }

    pub fn live(&self) -> usize {
        self.live.len()
    }
}

// ── 능력(caps) ─────────────────────────────────────────────────────────────

/// `hello.p.caps` / `hello.r.caps` (§6-7). 옛 폰은 보내지 않고 받지도 않는다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps(u32);

impl Caps {
    pub const P2P1: Caps = Caps(1);
    pub const XID1: Caps = Caps(2);
    pub const RELAY_TEXT1: Caps = Caps(4);
    // 계정·승인(설계 §6-7). PC 가 알릴 때만 의미가 있다(클라이언트가 보내도 무해 — 판정은 rpc 가 기기 행으로)
    pub const PERMIT1: Caps = Caps(8);
    pub const CLAIM1: Caps = Caps(16);
    pub const OFFER2: Caps = Caps(32);
    pub const ADMIN1: Caps = Caps(64);
    /// 폰이 `{"ev":"focus"}`(세션 스킬의 화면 옮기기 — RELAY.md §4-5)를 처리한다. **클라이언트만** 알린다 — PC 는 이 값을 응답 caps 에 싣지 않는다
    pub const FOCUS1: Caps = Caps(128);
    /// 폰의 세션 목록·정리·되돌리기(`session_list`·`session_tidy`·`session_undo` — RELAY.md §4-6, 0.13.0). **클라이언트가 알린 통로에서만**
    /// 그 요청을 받고(없으면 예전처럼 `unknown_method`), PC 도 그 클라이언트의 응답 caps 에만 싣는다(알리지 않은 클라이언트의 응답은 바이트 그대로)
    pub const SESS1: Caps = Caps(256);
    /// 폰의 음성 대화 받아쓰기(`voice_transcript` — RELAY.md §4-7, 0.13.0). **클라이언트가 알린 통로에서만** 그 요청을 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "음성 대화 기록 받기" 켜짐 ∧ 그 기기의 실효 답 보내기** 일 때만 싣는다(폰은 이것을 보고서야 보낸다)
    pub const VOICE1: Caps = Caps(512);
    /// 폰의 구독 사용량 보기(`usage_get` — RELAY.md §4-8, 0.13.0). **클라이언트가 알린 통로에서만** 그 요청을 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "사용량 표시" ∧ "폰에도 보이기"** 일 때만 싣는다(폰은 이것을 보고서야 부른다)
    pub const USAGE1: Caps = Caps(1024);
    /// 폰의 이미지 위임 허용·거부(`img_requests`·`img_decide` — RELAY.md §4-9, 0.13.0). **클라이언트가 알린 통로에서만** 그 요청을 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "폰에서도 허용·거부" ∧ 그 기기의 기기 관리 권한(`grants::approve_ok`)** 일 때만 싣는다
    pub const IMGREQ1: Caps = Caps(2048);
    /// 폰의 작업 위임 허용·거부(`dlg_requests`·`dlg_decide` — RELAY.md §4-10, 0.13.0). **클라이언트가 알린 통로에서만** 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "작업 위임 폰에서도 허용·거부" ∧ 그 기기의 기기 관리 권한** 일 때만 싣는다
    pub const DLGREQ1: Caps = Caps(4096);
    /// 폰의 허용 확인·질문 답(`prompt_list`·`prompt_decide` — RELAY.md §4-11, 0.14.0). **클라이언트가 알린 통로에서만** 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "폰에서도 허용 확인 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한** 일 때만 싣는다
    pub const PERM1: Caps = Caps(8192);
    /// 폰의 세션 명령(`cmd_list`·`cmd_run` — 대화 압축·비우기와 `/` 목록, RELAY.md §4-12, 0.14.0). **클라이언트가 알린 통로에서만** 받고(없으면 `unknown_method`),
    /// PC 는 그 클라이언트의 응답 caps 에 **설정 "폰에서 대화 압축·비우기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한** 일 때만 싣는다
    pub const CMD1: Caps = Caps(16384);
    /// 폰의 "항상 허용" 선택지(`prompt_list` 의 `items[].always` · `prompt_decide` 의 `always` — RELAY.md §4-11-1, 0.14.0). `perm1` 위의 가산 —
    /// **클라이언트가 알린 통로에서만** 그 칸을 싣고 받으며, PC 는 그 클라이언트의 응답 caps 에 **perm1 자격 ∧ 설정 "'항상 허용' 선택지 보이기"(기본 켬) ∧
    /// 그 폰의 범위가 끔이 아님**일 때만 싣는다
    pub const PERM2: Caps = Caps(32768);
    /// 폰의 세션 설정 보기·바꾸기(`session_ctl_get`·`session_ctl_set` — 권한 모드·모델·effort, RELAY.md §4-13, 0.14.0) + `prompt_list` 의
    /// `items[].modes` · `prompt_decide` 의 `mode`(허용하고 모드 바꾸기). **클라이언트가 알린 통로에서만** 받고(없으면 `unknown_method` ·
    /// 그 칸은 싣지도 받지도 않음), PC 는 그 클라이언트의 응답 caps 에 **설정 "폰에서 세션 설정 바꾸기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한**일 때만 싣는다.
    /// 0.14.0 에서 형을 u16 → u32 로 넓혔다(이름 목록 · 바이트 규격은 그대로)
    pub const CTL1: Caps = Caps(1 << 16);
    const NAMES: [(&'static str, Caps); 17] = [
        ("p2p1", Caps::P2P1),
        ("xid1", Caps::XID1),
        ("relay_text1", Caps::RELAY_TEXT1),
        ("permit1", Caps::PERMIT1),
        ("claim1", Caps::CLAIM1),
        ("offer2", Caps::OFFER2),
        ("admin1", Caps::ADMIN1),
        ("focus1", Caps::FOCUS1),
        ("sess1", Caps::SESS1),
        ("voice1", Caps::VOICE1),
        ("usage1", Caps::USAGE1),
        ("imgreq1", Caps::IMGREQ1),
        ("dlgreq1", Caps::DLGREQ1),
        ("perm1", Caps::PERM1),
        ("cmd1", Caps::CMD1),
        ("perm2", Caps::PERM2),
        ("ctl1", Caps::CTL1),
    ];
    /// 클라이언트 목록 상한 — 넘으면 통째로 무시한다. 0.13.0 까지의 PC 는 **16** 이다(폰은 옛 PC 를 위해 16개 이하로 보내야 한다 · RELAY §8-1)
    pub const PARSE_MAX: usize = 32;

    pub fn has(self, c: Caps) -> bool {
        self.0 & c.0 == c.0 && c.0 != 0
    }
    pub fn with(self, c: Caps) -> Caps {
        Caps(self.0 | c.0)
    }
    /// 클라이언트가 보낸 목록(모르는 이름은 무시, [`Caps::PARSE_MAX`]개 넘으면 통째로 무시 · 32자 넘는 이름은 무시)
    pub fn parse(v: &serde_json::Value) -> Option<Caps> {
        let a = v.as_array()?;
        if a.len() > Caps::PARSE_MAX {
            return Some(Caps::default());
        }
        let mut c = Caps::default();
        for x in a {
            let Some(s) = x.as_str().filter(|s| s.len() <= 32) else { continue };
            if let Some((_, k)) = Caps::NAMES.iter().find(|(n, _)| *n == s) {
                c = c.with(*k);
            }
        }
        Some(c)
    }
    pub fn names(self) -> Vec<&'static str> {
        Caps::NAMES.iter().filter(|(_, k)| self.has(*k)).map(|(n, _)| *n).collect()
    }
}

// ── 기기 판정 — 권한(DB v15) 규칙에 잇는다 · 허가증은 `approve::PermitCheck` 를 바꿔 끼운다 ──────────

/// 기기 출처 — 권한 쪽(`grants::Origin`)과 같은 값(둘을 따로 두면 어긋난다).
/// QR 기기: 중계에서도 첨부 그대로(옛 동작), 직접 통로는 같은 pid 중계 통로의 sid 로 인증 승계 ·
/// 계정 기기(join v2): 중계에서는 **caps 와 무관하게** 텍스트만, 직접 통로는 허가증 16분 안(R3·R6)
pub use super::grants::Origin;

/// 직접 통로·텍스트 전용이 묻는 기기 상태. 기본 구현은 [`GrantGate`](설계 §5-1 의 v15 열 → `grants` 의 판정 함수).
/// 시험·다른 판정이 필요하면 이 트레이트를 구현해 [`super::Shared::set_device_gate`] 로 바꿔 끼운다.
pub trait DeviceGate: Send + Sync {
    fn origin(&self, conn: &Connection, pid: &str) -> Origin;
    /// 허가증 `p2p` 비트와 PC 설정(R17 의 기기 쪽) — 계정 기기는 마지막 허가증 p2p=1, QR 기기는 허가증 해당 없음
    fn permit_p2p(&self, conn: &Connection, pid: &str) -> bool;
    /// 직접 통로를 열거나 유지해도 되나(계정 기기: 마지막 허가증 확인이 16분 안 · QR 기기: 보류가 아니면 — 중계 통로 인증 승계)
    fn direct_fresh(&self, conn: &Connection, pid: &str) -> bool;
    /// `server_hold` — 서버 해제 신호로 멈춘 기기(직접 통로를 즉시 닫는다). 기기가 없으면 참(안전 쪽)
    fn hold(&self, conn: &Connection, pid: &str) -> bool;
}

/// 계정 기기의 직접 통로 재확인 경계 — 클라이언트는 12분마다 갱신, PC 는 16분에 닫는다(R3 — `grants::RECHECK_CLOSE` 와 같은 값)
pub const PERMIT_DIRECT_MAX_MS: i64 = 16 * 60 * 1000;

/// v15 기기 행(`grants`)으로 판정한다 — `origin`·`server_hold`·`last_permit_ok_at`·`last_permit_p2p`·실효 계정(R3·R6·R16·R17)
#[derive(Default)]
pub struct GrantGate;

impl DeviceGate for GrantGate {
    fn origin(&self, conn: &Connection, pid: &str) -> Origin {
        super::grants::load(conn, pid).map(|g| g.origin).unwrap_or(Origin::Qr)
    }
    fn permit_p2p(&self, conn: &Connection, pid: &str) -> bool {
        super::grants::load(conn, pid).is_some_and(|g| super::grants::p2p_allowed(conn, &g))
    }
    fn direct_fresh(&self, conn: &Connection, pid: &str) -> bool {
        // sid 가 같은 pid 의 중계 통로에서 왔는지는 전송 쪽이 이미 보았다(1회용 시도) — 여기서는 허가증 16분·보류·계정 일치
        super::grants::load(conn, pid).is_some_and(|g| super::grants::direct_hello_ok(conn, &g, true, chrono::Utc::now()))
    }
    fn hold(&self, conn: &Connection, pid: &str) -> bool {
        super::grants::load(conn, pid).is_none_or(|g| g.server_hold)
    }
}

/// 직접 연결을 쓸 수 있나 — **유일한 판정 함수**(§7-8, R17). 꺼져 있으면 caps 에 `p2p1` 을 싣지 않고,
/// `p2p_offer` 는 소켓·PeerConnection 을 만들기 전에 `p2p_off` 로 거절한다(UDP 소켓 0).
/// `server_ok` = 이 중계 연결의 `ready` 가 env 묶음(`env`)과 `p2p != 0` 을 알렸고 그 뒤 `note p2p_off` 가 없었음.
/// PC 설정은 **기본 꺼짐**(값 "1" 일 때만 — `grants::p2p_switch_on`).
pub fn p2p_enabled(conn: &Connection, server_ok: bool, gate: &dyn DeviceGate, pid: &str) -> bool {
    p2p_on(conn, server_ok) && gate.permit_p2p(conn, pid) && !gate.hold(conn, pid)
}

/// [`p2p_enabled`] 의 기기와 무관한 부분 — 킬 스위치(빌드 기능·오프라인 스위치·PC 설정·env 묶음·서버). 정상 종료 중인 시도(`Net::draining`)도
/// 이것이 거짓이면 곧바로 끊는다
pub fn p2p_on(conn: &Connection, server_ok: bool) -> bool {
    cfg!(feature = "p2p") && crate::net_gate::allowed() && super::grants::p2p_switch_on(conn) && local_env_bound(conn) && server_ok
}

/// env 묶음의 **PC 쪽** 조건 — 이 PC 가 계정에 등록한 환경 id(`remote.env_id`)와 묶인 계정(`remote.acct`)을 스스로 가지고 있다.
/// 서버 `ready.env` 만으로는 env 묶음으로 보지 않는다(서버는 끄기만). 둘 다 계정 연결 쪽이 남긴다
pub fn local_env_bound(conn: &Connection) -> bool {
    super::approve::account_env(conn).is_some() && super::grants::bound_acct(conn).is_some()
}

/// 중계 송신 대기열(설정값) — 새 요청을 `busy` 로 돌리기 시작하는 바이트 · 보내기를 기다리게 하는 상한(역압)
pub const SETTING_RELAY_BUSY_AT: &str = "remote.relay_queue_busy";
pub const SETTING_RELAY_QUEUE_MAX: &str = "remote.relay_queue_max";
pub const RELAY_BUSY_AT_DEFAULT: usize = 8 * 1024 * 1024;

/// (busy 문턱, 대기열 상한) — 1 MiB 미만 값은 무시(기본값). 문턱은 상한을 넘지 않는다
pub fn relay_queue_limits(conn: &Connection) -> (usize, usize) {
    let get = |k: &str, d: usize| crate::db::get_meta(conn, k).and_then(|v| v.parse::<usize>().ok()).filter(|n| *n >= 1024 * 1024).unwrap_or(d);
    let max = get(SETTING_RELAY_QUEUE_MAX, super::transport::RELAY_QUEUE_MAX_DEFAULT);
    (get(SETTING_RELAY_BUSY_AT, RELAY_BUSY_AT_DEFAULT).min(max), max)
}

/// 재전송 중복 방지 기억(설정값) — 응답 하나의 최대 · 기기당 합
pub const SETTING_XID_ENTRY_MAX: &str = "remote.xid_entry_max";
pub const SETTING_XID_DEVICE_MAX: &str = "remote.xid_device_max";

/// (응답 하나 최대, 기기당 합) — 1 KiB 미만·1 MiB 초과 값은 무시(기본값 8 KiB · 64 KiB)
pub fn xid_limits(conn: &Connection) -> (usize, usize) {
    let get = |k: &str, d: usize| crate::db::get_meta(conn, k).and_then(|v| v.parse::<usize>().ok()).filter(|n| (1024..=1024 * 1024).contains(n)).unwrap_or(d);
    (get(SETTING_XID_ENTRY_MAX, super::transport::XID_ENTRY_MAX), get(SETTING_XID_DEVICE_MAX, super::transport::XID_DEVICE_BYTES))
}

pub fn lan_enabled(conn: &Connection) -> bool {
    crate::db::get_meta(conn, SETTING_LAN).as_deref() == Some("1")
}

/// 중계 텍스트 전용 예산(설정값) — (요청 최대, 응답 최대)
pub fn text_budget(conn: &Connection) -> (usize, usize) {
    let get = |k: &str, d: usize| crate::db::get_meta(conn, k).and_then(|v| v.parse::<usize>().ok()).filter(|n| *n >= 1024).unwrap_or(d);
    (get(SETTING_TEXT_IN_MAX, TEXT_IN_MAX_DEFAULT), get(SETTING_TEXT_OUT_MAX, TEXT_OUT_MAX_DEFAULT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn cand(addr: &str, port: u16, typ: &str) -> String {
        format!("candidate:1 1 udp 2122260223 {addr} {port} typ {typ}")
    }

    #[test]
    fn candidate_filter_follows_6_5() {
        use CandVerdict::*;
        assert_eq!(judge_candidate(&cand("203.0.113.5", 50000, "srflx"), false), Keep(CandType::Srflx));
        assert_eq!(judge_candidate(&cand("2001:db8::1", 50000, "host"), false), Keep(CandType::Host));
        for a in ["10.1.2.3", "172.16.0.1", "172.31.9.9", "192.168.0.2", "100.64.0.1", "100.127.255.1", "169.254.1.1", "fd00::1", "fe80::1", "abcd-ef.local"] {
            assert_eq!(judge_candidate(&cand(a, 50000, "host"), false), Private, "{a}");
            assert_eq!(judge_candidate(&cand(a, 50000, "host"), true), Keep(CandType::Host), "{a}");
        }
        assert_eq!(judge_candidate(&cand("172.32.0.1", 50000, "host"), false), Keep(CandType::Host));
        assert_eq!(judge_candidate(&cand("100.128.0.1", 50000, "host"), false), Keep(CandType::Host));
        // 늘 버림 — LAN 을 켜도
        for a in ["127.0.0.1", "::1", "0.1.2.3", "0.0.0.0", "224.0.0.1", "255.255.255.255", "ff02::1", "::"] {
            assert!(matches!(judge_candidate(&cand(a, 50000, "host"), true), Drop(_)), "{a}");
        }
        assert_eq!(verdict_label(&judge_candidate(&cand("::", 50000, "host"), true)), "unspecified");
        assert!(matches!(judge_candidate(&cand("203.0.113.5", 80, "host"), true), Drop(_)));
        assert!(matches!(judge_candidate(&cand("203.0.113.5", 50000, "relay"), true), Drop(_)));
        assert!(matches!(judge_candidate("candidate:1 1 tcp 1 203.0.113.5 50000 typ host tcptype passive", true), Drop(_)));
        assert_eq!(judge_candidate(&cand("64:ff9b::cb00:7105", 50000, "srflx"), false), Keep(CandType::Srflx));
        assert_eq!(judge_candidate(&cand("::ffff:192.168.1.1", 50000, "host"), false), Private);
        assert!(matches!(judge_candidate("candidate:1 1 udp", true), Bad(_)));
        assert!(matches!(judge_candidate(&"x".repeat(600), true), Bad(_)));
        assert_eq!(judge_candidate(&format!("a={}", cand("8.8.8.8", 3478, "prflx")), false), Keep(CandType::Prflx));
    }

    #[test]
    fn sdp_checks() {
        let ok = "v=0\r\no=- 1 2 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\na=fingerprint:sha-256 AB:CD\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=candidate:1 1 udp 2122260223 192.168.0.2 50000 typ host\r\na=candidate:2 1 udp 1686052607 203.0.113.9 50001 typ srflx raddr 0.0.0.0 rport 0\r\na=candidate:3 1 udp 1 127.0.0.1 50002 typ host\r\n";
        let lan_off = check_sdp(ok, false).unwrap();
        assert!(!lan_off.contains("192.168.0.2") && lan_off.contains("203.0.113.9") && !lan_off.contains("127.0.0.1"));
        let lan_on = check_sdp(ok, true).unwrap();
        assert!(lan_on.contains("192.168.0.2") && !lan_on.contains("127.0.0.1"), "루프백은 LAN 을 켜도 버린다");
        let two_m = format!("{ok}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n");
        assert_eq!(check_sdp(&two_m, true), Err("m line count"));
        assert_eq!(check_sdp(&format!("{ok}m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"), true), Err("m line"));
        assert_eq!(check_sdp(&ok.replace("webrtc-datachannel", "x"), true), Err("m line"));
        assert_eq!(check_sdp(&ok.replace("sha-256", "sha-1"), true), Err("fingerprint alg"));
        assert_eq!(check_sdp(&ok.replace("a=fingerprint:sha-256 AB:CD\r\n", ""), true), Err("fingerprint count"));
        assert_eq!(check_sdp(&format!("{ok}a=fingerprint:sha-256 EE\r\n"), true), Err("fingerprint count"));
        assert_eq!(check_sdp(&format!("{ok}{}", "a=x\r\n".repeat(4000)), true), Err("sdp too long"));
        assert_eq!(check_sdp("x", true), Err("sdp start"));
    }

    #[test]
    fn max_message_size_and_send_plan() {
        assert_eq!(sdp_max_message_size("v=0\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n"), 262_144);
        assert_eq!(sdp_max_message_size("v=0\r\na=sctp-port:5000\r\n"), 65_536);
        assert_eq!(sdp_max_message_size("v=0\na=max-message-size:0\n"), usize::MAX);
        // 송신 한도 = min(60,017, 상대) · 상대가 작으면 조각 16,000B · 16,017B 미만은 직접 불가
        assert_eq!(send_plan(65_536), Some((60_017, 60_000)));
        assert_eq!(send_plan(usize::MAX), Some((60_017, 60_000)));
        assert_eq!(send_plan(60_017), Some((60_017, 60_000)));
        assert_eq!(send_plan(60_016), Some((60_016, 16_000)));
        assert_eq!(send_plan(16_384), Some((16_384, 16_000)));
        assert_eq!(send_plan(16_017), Some((16_017, 16_000)));
        assert_eq!(send_plan(16_016), None);
        assert_eq!(NOISE_FRAME_MAX, 60_017);
    }

    #[test]
    fn cand_message_limits() {
        let many: Vec<String> = (0..21).map(|i| cand("203.0.113.1", 50000 + i, "host")).collect();
        assert_eq!(filter_cands(&many, true).unwrap_err(), "too many candidates");
        let (k, d) = filter_cands(&[cand("10.0.0.1", 50000, "host"), cand("203.0.113.1", 50000, "srflx")], false).unwrap();
        assert_eq!((k.len(), d), (1, 1));
        assert_eq!(filter_cands(&["nope".into()], false).unwrap_err(), "bad candidate");
        assert!(check_sid("AAAAAAAAAAAAAAAAAAAAAA"));
        assert!(!check_sid("AAAA"));
        assert!(!check_sid("AAAAAAAAAAAAAAAAAAAAA+"));
        assert!(!check_sid("AAAAAAAAAAAAAAAAAAAA=="));
    }

    #[test]
    fn admission_busy_rate_and_total() {
        let mut a = Admission::default();
        assert_eq!(a.admit(0, "pidA", "s1"), Ok(()));
        assert_eq!(a.admit(10, "pidA", "s2"), Err(Reject::Busy), "같은 기기 진행 중 1개");
        assert_eq!(a.admit(20, "pidB", "s1"), Err(Reject::Busy), "같은 sid 재사용");
        a.release("s1");
        assert_eq!(a.admit(30, "pidA", "s3"), Ok(()));
        a.release("s3");
        for i in 0..4 {
            assert_eq!(a.admit(100 + i, "pidA", &format!("r{i}")), Ok(()));
            a.release(&format!("r{i}"));
        }
        assert_eq!(a.admit(200, "pidA", "r9"), Err(Reject::Rejected), "분당 7번째");
        assert_eq!(a.admit(60_200, "pidA", "r10"), Ok(()));
        a.release("r10");
        let mut b = Admission::default();
        for i in 0..8 {
            assert_eq!(b.admit(0, &format!("d{i}"), &format!("x{i}")), Ok(()));
        }
        assert_eq!(b.admit(0, "d9", "x9"), Err(Reject::Busy), "PC 전체 8개");
        let mut c = Admission::default();
        for i in 0..30u64 {
            assert_eq!(c.admit(i * 61_000, "p", &format!("h{i}")), Ok(()), "{i}");
            c.release(&format!("h{i}"));
        }
        assert_eq!(c.admit(30 * 61_000, "p", "h30"), Err(Reject::Rejected), "시간당 31번째");
        assert_eq!(c.admit(3_600_000 + 61_000, "p", "h31"), Ok(()));
    }

    #[test]
    fn caps_parse_and_names() {
        let c = Caps::parse(&serde_json::json!(["p2p1", "xid1", "nope", 3, "relay_text1"])).unwrap();
        assert!(c.has(Caps::P2P1) && c.has(Caps::XID1) && c.has(Caps::RELAY_TEXT1));
        assert_eq!(c.names(), vec!["p2p1", "xid1", "relay_text1"]);
        assert_eq!(Caps::parse(&serde_json::json!(null)), None, "안 보내면 None — 옛 폰");
        let many: Vec<String> = (0..33).map(|i| format!("c{i}")).collect();
        assert_eq!(Caps::parse(&serde_json::json!(many)), Some(Caps::default()));
        // 0.14.0: 17개(지금 이름 전부)까지 읽는다 — 옛 PC 의 상한 16 을 넘는 폰 목록도 이 PC 는 받는다
        let all: Vec<&str> = Caps::NAMES.iter().map(|(n, _)| *n).collect();
        assert_eq!(all.len(), 17);
        let c = Caps::parse(&serde_json::json!(all)).unwrap();
        assert!(c.has(Caps::CTL1) && c.has(Caps::PERM2) && c.has(Caps::P2P1));
        assert_eq!(c.names().len(), 17);
        assert!(!Caps::default().has(Caps::default()));
    }

    /// 시험 계정에 묶인 PC 의 v15 DB 와 기기 하나(QR)
    /// 시험 환경 id(계정 연결 쪽이 남기는 `remote.env_id` — ULID 꼴)
    pub(crate) const ENV_ID: &str = "01HZZZZZZZZZZZZZZZZZZZZZZZ";

    fn v15_with_device() -> Connection {
        let c = crate::relay::grants::tests::mem();
        crate::db::set_meta(&c, "remote.env_id", ENV_ID).unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('p1', 'x', 'ab', 1, '2026-10-01T00:00:00.000Z')", []).unwrap();
        c
    }

    /// 계정 기기로(허가증 검증을 마친 상태 — 시각·p2p 비트)
    fn as_account(c: &Connection, ok_at: &str, p2p: i64) {
        c.execute(
            "UPDATE relay_device SET origin = 'account', cid = '01HZY0000000000000000000CD', permit_acct = ?1, last_permit_ok_at = ?2, last_permit_cap = 'manage', last_permit_p2p = ?3",
            params![crate::relay::grants::tests::ACCT, ok_at, p2p],
        )
        .unwrap();
    }

    /// 권한 쪽 v15 열과 판정 함수(`grants::p2p_allowed`·`direct_hello_ok`·`must_close`)를 그대로 쓴다
    #[test]
    fn grant_gate_follows_v15_rules() {
        let c = v15_with_device();
        let g = GrantGate;
        crate::db::set_meta(&c, SETTING_P2P, "1").unwrap();
        // QR 기기: 허가증 해당 없음 · 보류가 아니면 직접 통로 유지
        assert_eq!(g.origin(&c, "p1"), Origin::Qr);
        assert!(g.permit_p2p(&c, "p1") && g.direct_fresh(&c, "p1") && !g.hold(&c, "p1"));
        // 계정 기기: 허가증 16분 · p2p 비트 · 보류 · 계정 일치
        as_account(&c, &crate::time::now_iso(), 1);
        assert_eq!(g.origin(&c, "p1"), Origin::Account);
        assert!(g.permit_p2p(&c, "p1") && g.direct_fresh(&c, "p1"));
        let old = crate::time::iso_from_ms(chrono::Utc::now().timestamp_millis() - PERMIT_DIRECT_MAX_MS - 1000);
        c.execute("UPDATE relay_device SET last_permit_ok_at = ?1", [old]).unwrap();
        assert!(!g.direct_fresh(&c, "p1"), "16분 지난 허가증");
        as_account(&c, &crate::time::now_iso(), 0);
        assert!(!g.permit_p2p(&c, "p1"), "허가증 p2p=0");
        as_account(&c, &crate::time::now_iso(), 1);
        crate::db::set_meta(&c, crate::relay::grants::BOUND_ACCT_META, "fedcba9876543210").unwrap();
        assert!(!g.permit_p2p(&c, "p1") && !g.direct_fresh(&c, "p1"), "PC 가 다른 계정에 묶이면 계정 기기는 직접 연결도 없다");
        crate::db::set_meta(&c, crate::relay::grants::BOUND_ACCT_META, crate::relay::grants::tests::ACCT).unwrap();
        c.execute("UPDATE relay_device SET server_hold = 1", []).unwrap();
        assert!(g.hold(&c, "p1") && !g.direct_fresh(&c, "p1") && !g.permit_p2p(&c, "p1"));
        assert_eq!(g.origin(&c, "nope"), Origin::Qr);
        assert!(g.hold(&c, "nope"), "없는 기기는 보류로(안전 쪽 — 직접 통로를 닫는다)");
        assert!(!g.direct_fresh(&c, "nope") && !g.permit_p2p(&c, "nope"));
    }

    /// R17 한 함수 — 빌드 기능 ∧ 설정(**기본 꺼짐**) ∧ env 묶음·킬 스위치 ∧ 허가증 p2p ∧ 보류 아님
    #[test]
    fn p2p_enabled_is_the_single_gate() {
        let c = v15_with_device();
        let g = GrantGate;
        assert!(!p2p_enabled(&c, false, &g, "p1"), "단독 PC(env 묶음·ready.p2p 없음)는 늘 꺼짐");
        assert!(!p2p_enabled(&c, true, &g, "p1"), "설정 기본 꺼짐 — 빌드 기능·서버가 켜져 있어도");
        crate::db::set_meta(&c, SETTING_P2P, "0").unwrap();
        assert!(!p2p_enabled(&c, true, &g, "p1"), "사용자가 끔");
        crate::db::set_meta(&c, SETTING_P2P, "1").unwrap();
        assert_eq!(p2p_enabled(&c, true, &g, "p1"), cfg!(feature = "p2p"), "QR 기기는 허가증 없이 — 빌드 기능이 없으면 꺼짐");
        as_account(&c, &crate::time::now_iso(), 0);
        assert!(!p2p_enabled(&c, true, &g, "p1"), "허가증 p2p=0");
        as_account(&c, &crate::time::now_iso(), 1);
        c.execute("UPDATE relay_device SET server_hold = 1", []).unwrap();
        assert!(!p2p_enabled(&c, true, &g, "p1"), "server_hold");
        c.execute("UPDATE relay_device SET server_hold = 0", []).unwrap();
        assert_eq!(p2p_enabled(&c, true, &g, "p1"), cfg!(feature = "p2p"));
        crate::db::set_meta(&c, crate::relay::grants::P2P_SWITCH, "0").unwrap();
        assert!(!p2p_enabled(&c, true, &g, "p1"), "권한 쪽 스위치와 같은 설정");
    }

    /// 서버 `ready.env` 만으로는 켜지지 않는다 — PC 가 로컬로 가진 환경 id ∧ 묶인 계정이 있어야(서버는 끄기만)
    #[test]
    fn server_ready_env_alone_never_enables_direct() {
        let c = v15_with_device();
        let g = GrantGate;
        crate::db::set_meta(&c, SETTING_P2P, "1").unwrap();
        assert!(local_env_bound(&c));
        assert_eq!(p2p_enabled(&c, true, &g, "p1"), cfg!(feature = "p2p"), "로컬 env 묶음 + 서버 ready.env");
        c.execute("DELETE FROM meta WHERE key = 'remote.env_id'", []).unwrap();
        assert!(!local_env_bound(&c));
        assert!(!p2p_enabled(&c, true, &g, "p1"), "로컬 환경 id 없음(단독 PC) — 악성 서버가 ready.env 를 보내도 꺼짐");
        crate::db::set_meta(&c, "remote.env_id", "not-a-ulid").unwrap();
        assert!(!p2p_enabled(&c, true, &g, "p1"), "형식이 틀린 환경 id");
        crate::db::set_meta(&c, "remote.env_id", ENV_ID).unwrap();
        c.execute("DELETE FROM meta WHERE key = ?1", [crate::relay::grants::BOUND_ACCT_META]).unwrap();
        assert!(!p2p_enabled(&c, true, &g, "p1"), "묶인 계정 없음");
    }

    #[test]
    fn relay_queue_and_xid_limits_are_settings() {
        let c = crate::relay::grants::tests::mem();
        assert_eq!(relay_queue_limits(&c), (RELAY_BUSY_AT_DEFAULT, super::super::transport::RELAY_QUEUE_MAX_DEFAULT));
        assert_eq!(xid_limits(&c), (8 * 1024, 64 * 1024));
        crate::db::set_meta(&c, SETTING_RELAY_QUEUE_MAX, &(4 * 1024 * 1024).to_string()).unwrap();
        assert_eq!(relay_queue_limits(&c), (4 * 1024 * 1024, 4 * 1024 * 1024), "문턱은 상한을 넘지 않는다");
        crate::db::set_meta(&c, SETTING_RELAY_BUSY_AT, "5").unwrap();
        assert_eq!(relay_queue_limits(&c).0, 4 * 1024 * 1024, "너무 작은 값은 무시");
        crate::db::set_meta(&c, SETTING_XID_ENTRY_MAX, "2048").unwrap();
        crate::db::set_meta(&c, SETTING_XID_DEVICE_MAX, "999999999").unwrap();
        assert_eq!(xid_limits(&c), (2048, 64 * 1024));
    }

    /// 0.12.0 고정: 새로 설치한 PC(설정 없음)에서는 빌드 기능이 켜진 빌드라도 직접 연결이 켜지지 않는다 · 꺼진 빌드는 설정을 켜도 꺼짐
    #[test]
    fn direct_connection_stays_off_by_default() {
        let c = v15_with_device();
        assert_eq!(crate::db::get_meta(&c, SETTING_P2P), None);
        assert!(!super::super::grants::p2p_switch_on(&c));
        assert!(!p2p_enabled(&c, true, &GrantGate, "p1"));
        crate::db::set_meta(&c, SETTING_P2P, "1").unwrap();
        assert_eq!(p2p_enabled(&c, true, &GrantGate, "p1"), cfg!(feature = "p2p"));
        // Cargo 기본 기능에 p2p 가 없다(기본 빌드 = 꺼짐) — 매니페스트를 글자로 확인
        let manifest = include_str!("../../../Cargo.toml");
        let default_line = manifest.lines().find(|l| l.trim_start().starts_with("default")).expect("[features] default");
        assert!(!default_line.contains("p2p"), "기본 기능에 p2p 를 넣지 마라: {default_line}");
    }
}
