//! 직접 연결 끝에서 끝(빌드 기능 `p2p`) — 같은 프로세스 안에서 PC 코어(실제 사건 루프·엔진)와 시험 클라이언트(webrtc-rs 오퍼 쪽)를
//! 루프백으로 잇는다. 중계는 가짜(텍스트를 그대로 넘김)라 서버가 보는 바이트를 전부 검사할 수 있다.
//! Windows·macOS 공통(유닉스 전용 API 없음). 측정값은 같은 기계 루프백 — NAT 시험이 아니다.

use super::net_tests::{add_dev, seed_session, Dev, Pc, Phone};
use super::*;
use crate::relay::crypto::Initiator;
use crate::relay::p2p::engine::{self, DcEv, EngineCfg};
use crate::relay::transport::{runtime, Timers};
use bytes::BytesMut;
use webrtc::data_channel::DataChannel;
use webrtc::peer_connection::RTCSessionDescription;

/// env host 로 묶인 연결의 `ready`(새 서버) — 직접 연결 조건(§7-8)
const ENV_READY: &str = r#"{"t":"ready","room":"R","env":"01HZZZZZZZZZZZZZZZZZZZZZZZ","now":1790000000,"ping":120,"p2p":1}"#;
const CAPS: [&str; 3] = ["p2p1", "xid1", "relay_text1"];

struct Direct {
    pc: engine::Pc,
    dc: Arc<dyn DataChannel>,
    ev: tokio::sync::mpsc::UnboundedReceiver<DcEv>,
    sess: Session,
    sid: String,
    next_id: i64,
    /// 클라이언트 송신 조각 — 자기가 알린 `max-message-size` 가 작으면 16,000B(webrtc-rs 상대는 그 값으로 수신 버퍼를 잡는다)
    chunk: usize,
    /// 받은 Noise 프레임 크기(조각 모드 확인용)
    frame_sizes: Vec<usize>,
}

impl Direct {
    fn send(&mut self, m: &str, p: Value, x: Option<&str>) -> i64 {
        self.next_id += 1;
        let mut req = json!({"id": 1000 + self.next_id, "m": m, "p": p});
        if let Some(x) = x {
            req["x"] = json!(x);
        }
        for f in self.sess.seal_chunked(req.to_string().as_bytes(), self.chunk).unwrap() {
            runtime().block_on(self.dc.send(BytesMut::from(&f[..]))).unwrap();
        }
        1000 + self.next_id
    }

    fn call_x(&mut self, m: &str, p: Value, x: Option<&str>) -> Result<Value, String> {
        let id = self.send(m, p, x);
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let e = runtime().block_on(async { tokio::time::timeout(left, self.ev.recv()).await }).map_err(|_| format!("{m} 직접 응답 없음"))?;
            match e {
                Some(DcEv::Msg(b)) if b.len() == 1 => continue, // 늦은 준비 신호
                Some(DcEv::Msg(b)) => {
                    self.frame_sizes.push(b.len());
                    if let Some(msg) = self.sess.open(&b).map_err(|e| e.to_string())? {
                        let v: Value = serde_json::from_slice(&msg).unwrap();
                        if v["id"] == id {
                            return Ok(v);
                        }
                    }
                }
                Some(DcEv::Open) => {}
                Some(DcEv::Close) | None => return Err("직접 통로 닫힘".into()),
            }
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        self.call_x(m, p, None).unwrap()
    }
}

fn cfg() -> EngineCfg {
    EngineCfg { lan: false, stun: vec![], timers: Timers::default(), loopback: true }
}

fn ev_of(ph: &mut Phone, pc: &mut Pc, wait: Duration) -> Option<Value> {
    if let Some(v) = ph.events.pop_front() {
        return Some(v);
    }
    let raw = ph.recv_raw(pc, wait)?;
    Some(serde_json::from_slice(&raw).unwrap())
}

/// 클라이언트 쪽 승격(S3 → S5): offer → answer·후보 → 채널 열림 → 깨우기 → PC 준비 신호 → 0x02 → hello{p2p_sid}
fn promote(pc: &mut Pc, ph: &mut Phone, dev: &Dev, max_msg: Option<usize>) -> Result<Direct, String> {
    let rt = runtime();
    let (cpc, mut pcev) = rt.block_on(engine::new_pc(&cfg()))?;
    let dc = rt.block_on(engine::new_dc(&cpc))?;
    let (dtx, mut dev_rx) = tokio::sync::mpsc::unbounded_channel();
    rt.spawn(engine::dc_pump(dc.clone(), dtx));
    let offer = rt.block_on(cpc.create_offer(None)).map_err(|e| e.to_string())?;
    rt.block_on(cpc.set_local_description(offer)).map_err(|e| e.to_string())?;
    let mut sdp = rt.block_on(cpc.local_description()).ok_or("no local")?.sdp;
    if let Some(m) = max_msg {
        sdp = sdp.lines().map(|l| if l.starts_with("a=max-message-size:") { format!("a=max-message-size:{m}") } else { l.to_string() }).collect::<Vec<_>>().join("\r\n") + "\r\n";
    }
    let sid = b64(&random::<16>());
    let r = ph.call(pc, "p2p_offer", json!({"sid": sid, "sdp": sdp, "lan": false, "v": 1}));
    if r["ok"] != true {
        return Err(format!("p2p_offer: {r}"));
    }
    let until = Instant::now() + Duration::from_secs(15);
    let mut answered = false;
    let mut early: Vec<String> = vec![];
    'open: loop {
        if Instant::now() > until {
            return Err("채널 열림 시간 초과".into());
        }
        while let Ok(e) = pcev.try_recv() {
            match e {
                engine::PcEv::Cand(c) => {
                    if let Some(line) = engine::keep_local(&c.candidate, false, true) {
                        ph.send(pc, "p2p_cand", json!({"sid": sid, "c": [line], "end": false}), None);
                    }
                }
                engine::PcEv::GatherDone => {
                    ph.send(pc, "p2p_cand", json!({"sid": sid, "c": [], "end": true}), None);
                }
                engine::PcEv::Conn(_) => {}
            }
        }
        while let Some(v) = ev_of(ph, pc, Duration::from_millis(2)) {
            match v["ev"].as_str() {
                Some("p2p_answer") if v["sid"] == sid.as_str() => {
                    let a = RTCSessionDescription::answer(v["sdp"].as_str().unwrap().to_string()).map_err(|e| e.to_string())?;
                    rt.block_on(cpc.set_remote_description(a)).map_err(|e| e.to_string())?;
                    answered = true;
                    for x in early.drain(..) {
                        rt.block_on(cpc.add_ice_candidate(engine::remote_init(&x))).map_err(|e| e.to_string())?;
                    }
                }
                Some("p2p_cand") if v["sid"] == sid.as_str() => {
                    for x in v["c"].as_array().unwrap() {
                        let x = x.as_str().unwrap().to_string();
                        if answered {
                            rt.block_on(cpc.add_ice_candidate(engine::remote_init(&x))).map_err(|e| e.to_string())?;
                        } else {
                            early.push(x);
                        }
                    }
                }
                Some("p2p_close") => return Err(format!("PC 가 닫음: {v}")),
                _ => {} // p2p_cand 응답 등
            }
        }
        while let Ok(e) = dev_rx.try_recv() {
            if matches!(e, DcEv::Open) {
                break 'open;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    // S4: 깨우기 1바이트 → PC 준비 신호(1초 안) → 첫 Noise
    rt.block_on(dc.send(BytesMut::from(&[0u8][..]))).map_err(|e| e.to_string())?;
    let ready = rt.block_on(async { tokio::time::timeout(Duration::from_secs(1), dev_rx.recv()).await }).map_err(|_| "준비 신호 1초 없음")?;
    if !matches!(ready, Some(DcEv::Msg(ref b)) if b.as_slice() == [0u8]) {
        return Err("준비 신호가 아님".into());
    }
    let mut ini = Initiator::new(&dev.key.private, &pc.id.public, &dev.psk, MODE_CONNECT, &dev.pid)?;
    rt.block_on(dc.send(BytesMut::from(&ini.first_frame()?[..]))).map_err(|e| e.to_string())?;
    let m2 = loop {
        match rt.block_on(async { tokio::time::timeout(Duration::from_secs(3), dev_rx.recv()).await }).map_err(|_| "msg2 3초 없음")? {
            Some(DcEv::Msg(b)) if b.len() == 1 => continue, // 준비 신호 재전송분
            Some(DcEv::Msg(b)) => break b,
            _ => return Err("채널 닫힘".into()),
        }
    };
    let sess = ini.finish(&m2)?;
    let chunk = if max_msg.is_some_and(|m| m < crypto::MAX_FRAME) { crate::relay::p2p::SMALL_CHUNK } else { crypto::CHUNK };
    let mut d = Direct { pc: cpc, dc, ev: dev_rx, sess, sid: sid.clone(), next_id: 0, chunk, frame_sizes: vec![] };
    let h = d.call_x("hello", json!({"p2p_sid": sid, "caps": CAPS}), None)?;
    if h["ok"] != true {
        return Err(format!("direct hello: {h}"));
    }
    Ok(d)
}

fn start(setup_more: impl FnOnce(&Connection) + Send + 'static, net: impl FnOnce(&mut crate::relay::transport::Net)) -> (Pc, Dev) {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(
        move |c, id| {
            seed_session(c);
            db::set_meta(c, "conoti.confirm", "1").unwrap(); // 답은 확인 대기로만(전달 스레드 없음)
            db::set_meta(c, "conoti.bg_resume", "1").unwrap();
            // 직접 연결 설정은 0.12.0 에서 기본 꺼짐 — 이 시험들은 사용자가 켠 PC
            db::set_meta(c, crate::relay::p2p::SETTING_P2P, "1").unwrap();
            super::net_tests::bind_env(c); // 이 PC 는 계정 환경에 등록돼 있다(로컬 env 묶음)
            setup_more(c);
            dtx.send(add_dev(c, id, true)).unwrap();
        },
        |n| {
            n.test_loopback = true;
            net(n);
        },
    );
    let dev = drx.recv().unwrap();
    pc.next(Duration::from_secs(5)).unwrap(); // host
    pc.inject(ENV_READY);
    (pc, dev)
}

fn path_of(pc: &Pc, dev: &Dev) -> String {
    pc.shared.paths().into_iter().find(|p| p.pid == dev.hex()).map(|p| p.path).unwrap_or_default()
}

/// 1MB 남짓한 잡음 JPEG(조각 여럿)
fn big_jpeg() -> Vec<u8> {
    let mut x: u32 = 777;
    let img = image::RgbImage::from_fn(1000, 760, |_, _| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8])
    });
    let mut b = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 75).encode_image(&img).unwrap();
    assert!(b.len() > 700_000 && b.len() < 1_500_000, "{}", b.len());
    b
}

fn std_b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn unstd_b64(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

/// 승격 → 직접 통로로 rpc(목록·ping·사진 올리기·답·사진 받기) · 경로 배지 · 0.5초 지연 없음 · 중계에 SDP·후보 평문 0
#[test]
fn e2e_promote_then_direct_rpc_and_attachments() {
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    let h = ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    // 계정 PC(로컬 env 묶음)라 계정 능력(허가증 검증 permit1 · QR 기기의 계정 기기 전환 claim1)도 함께 알린다
    assert_eq!(h["r"]["caps"], json!(["p2p1", "xid1", "permit1", "claim1"]), "env 묶임·설정·빌드가 모두 참이면 p2p1 광고(QR 기기는 relay_text1 없음)");
    assert_eq!(path_of(&pc, &dev), "relay");
    let t0 = Instant::now();
    let mut d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    let promote_ms = t0.elapsed().as_millis();
    eprintln!("승격(루프백, peer↔peer) {promote_ms}ms");
    assert!(promote_ms < 10_000);
    assert_eq!(path_of(&pc, &dev), "direct");
    assert_eq!(d.call("sessions", json!({}))["ok"], true);
    // 직접 통로 왕복 — 폴링 지연 없음
    let mut worst = 0u128;
    for _ in 0..10 {
        let t = Instant::now();
        assert_eq!(d.call("ping", json!({}))["ok"], true);
        worst = worst.max(t.elapsed().as_millis());
    }
    eprintln!("직접 ping 최악 {worst}ms");
    assert!(worst < 250, "직접 통로 rpc 왕복 최악 {worst}ms");
    // 사진: 직접 통로로 올리기 → 답에 붙이기 → 받기(조각 여럿)
    let jpg = big_jpeg();
    let up = d.call("att", json!({"rid": "rid-d2-direct-0001", "i": 0, "data": std_b64(&jpg)}));
    assert_eq!(up["ok"], true, "{up}");
    let aid = up["r"]["id"].as_str().unwrap().to_string();
    let rep = d.call("reply", json!({"sid": "sess-d2-0001", "rid": "rid-d2-direct-0001", "text": "사진", "atts": [aid]}));
    assert_eq!(rep["ok"], true, "{rep}");
    let got = d.call("att_get", json!({"id": aid, "size": "view"}));
    assert_eq!(got["ok"], true);
    assert_eq!(unstd_b64(got["r"]["data"].as_str().unwrap()), jpg, "원본 그대로");
    assert!(d.frame_sizes.iter().all(|n| *n <= crypto::MAX_FRAME));
    assert!(d.frame_sizes.iter().filter(|n| **n == crypto::MAX_FRAME).count() >= 15, "60,017B 조각으로");
    // 같은 기기의 중계 통로에서 첨부는 QR 기기라 그대로(옛 동작) — 직접 연결이 열려 있어도
    assert_eq!(ph.call(&mut pc, "att_get", json!({"id": aid, "size": "thumb"}))["ok"], true);
    pc.stop().unwrap();
    pc.assert_no_plaintext_markers();
    let until = Instant::now() + Duration::from_secs(5);
    while pc.shared.net.lock().unwrap().stats.live() > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(pc.shared.net.lock().unwrap().stats.live(), 0, "중계가 끝나면 PeerConnection(UDP 소켓)도 닫힌다");
    let _ = runtime().block_on(d.pc.close());
}

/// 직접 통로에서 `wait` 동안 받은 완결 메시지를 센다 — 살아 있음 알림(`p2p_alive`)·`id` 의 응답(받으면 바로 돌아감)
fn drain_direct(d: &mut Direct, wait: Duration, id: i64, seen: &mut Vec<Instant>, alive: &mut u32, resp: &mut Option<Value>) {
    let until = Instant::now() + wait;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let Ok(e) = runtime().block_on(async { tokio::time::timeout(left, d.ev.recv()).await }) else { return };
        match e {
            Some(DcEv::Msg(b)) if b.len() == 1 => {}
            Some(DcEv::Msg(b)) => {
                if let Some(msg) = d.sess.open(&b).unwrap() {
                    let v: Value = serde_json::from_slice(&msg).unwrap();
                    seen.push(Instant::now());
                    if v["ev"] == "p2p_alive" {
                        assert_eq!(v, json!({"ev": "p2p_alive"}), "알림은 이 모양 하나뿐");
                        *alive += 1;
                    } else if v["id"] == id {
                        *resp = Some(v);
                        return;
                    }
                }
            }
            Some(DcEv::Open) => {}
            Some(DcEv::Close) | None => panic!("직접 통로 닫힘"),
        }
    }
}

/// 직접 통로로 큰 첨부를 천천히 올리는 동안 PC 가 0.7초마다 `p2p_alive` 를 보낸다. 폰은 직접 통로에서 요청을 보낸 뒤 2초 동안 아무것도
/// 못 받으면 ping 을 보내고 1.5초 안에 답이 없으면 직접 통로를 버리는데, 그 ping 은 순서 채널에서 업로드 조각 뒤에 줄을 서 늦게 닿는다 —
/// 업로드가 3.5초를 넘으면 사진 첨부가 `relay_attachment_blocked`("Attachments need a direct connection")로 실패하던 원인.
/// 중계 통로에는 보내지 않는다(옛 폰·중계 바이트 그대로)
#[test]
fn e2e_slow_direct_upload_keeps_phone_alive() {
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    assert_eq!(ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}))["ok"], true);
    let mut d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    let jpg = big_jpeg();
    d.next_id += 1;
    let id = 1000 + d.next_id;
    let req = json!({"id": id, "m": "att", "p": {"rid": "rid-slow-direct-0001", "i": 0, "data": std_b64(&jpg)}});
    let frames = d.sess.seal_chunked(req.to_string().as_bytes(), d.chunk).unwrap();
    assert!(frames.len() >= 15, "조각 여럿 {}", frames.len());
    let (t0, mut seen, mut alive, mut resp) = (Instant::now(), Vec::new(), 0u32, None);
    for f in frames {
        runtime().block_on(d.dc.send(BytesMut::from(&f[..]))).unwrap();
        // 느린 업링크 — 조각 하나에 0.15초(전체 2초가 넘게)
        drain_direct(&mut d, Duration::from_millis(150), id, &mut seen, &mut alive, &mut resp);
    }
    let sent = t0.elapsed();
    if resp.is_none() {
        drain_direct(&mut d, Duration::from_secs(10), id, &mut seen, &mut alive, &mut resp);
    }
    let r = resp.expect("att 응답");
    assert_eq!(r["ok"], true, "{r}");
    eprintln!("느린 직접 업로드 {}ms · 살아 있음 알림 {alive}번", sent.as_millis());
    assert!(sent >= Duration::from_secs(2), "폰의 무수신 기준(2초)보다 길게 올렸다 {sent:?}");
    assert!(alive >= 2, "업로드 동안 살아 있음 알림 {alive}번");
    // 업로드 시작부터 응답까지 클라이언트가 아무것도 못 받은 가장 긴 틈 — 폰의 무수신 기준(2초)보다 짧아야 ping 을 보내지 않는다
    let gap = seen.iter().scan(t0, |prev, t| Some(t.duration_since(std::mem::replace(prev, *t)))).max().unwrap();
    assert!(gap < Duration::from_millis(1_500), "가장 긴 무수신 {gap:?}");
    // 작은 요청에는 보내지 않는다
    let (mut seen2, mut alive2, mut resp2) = (Vec::new(), 0u32, None);
    let id2 = d.send("ping", json!({}), None);
    drain_direct(&mut d, Duration::from_secs(5), id2, &mut seen2, &mut alive2, &mut resp2);
    assert_eq!(resp2.expect("ping 응답")["ok"], true);
    assert_eq!(alive2, 0, "조각 하나짜리 요청에는 알림 없음");
    // 중계 통로(같은 기기 — QR 기기라 중계 첨부 허용)로 같은 크기를 올려도 알림은 없다
    let up = ph.call(&mut pc, "att", json!({"rid": "rid-slow-relay-0001", "i": 0, "data": std_b64(&jpg)}));
    assert_eq!(up["ok"], true, "{up}");
    assert!(ph.events.iter().all(|v| v["ev"] != "p2p_alive"), "중계로 알림이 샜다: {:?}", ph.events);
    pc.stop().unwrap();
    pc.assert_no_plaintext_markers();
    let _ = runtime().block_on(d.pc.close());
}

/// 반쪽 열림(클라이언트가 p2p_close 없이 사라짐) → PC 가 정리하고 `p2p_close` 를 중계로 알림 → 중계로 다시 보낸 쓰기는
/// rid·x 로 한 번만 적용(유실·중복 0)
#[test]
fn e2e_half_open_cleanup_and_idempotent_resend() {
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    let mut d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    let r1 = d.call("reply", json!({"sid": "sess-d2-0001", "rid": "rid-d2-half-00001", "text": "직접으로 보낸 답"}));
    assert_eq!(r1["ok"], true, "{r1}");
    let m1 = d.call_x("manage", json!({"op": "pin", "sids": ["sess-d2-0001"]}), Some("x-pin-0001")).unwrap();
    assert_eq!(m1["r"]["n"], 1);
    // 클라이언트 쪽만 닫힘(폰이 채널을 잃음 · p2p_close 를 못 보냄)
    let sid = d.sid.clone();
    runtime().block_on(d.pc.close()).ok();
    let until = Instant::now() + Duration::from_secs(20);
    let closed = loop {
        assert!(Instant::now() < until, "PC 가 반쪽 열림을 정리하지 않음");
        if let Some(v) = ev_of(&mut ph, &mut pc, Duration::from_millis(200)) {
            if v["ev"] == "p2p_close" && v["sid"] == sid.as_str() {
                break v;
            }
        }
    };
    assert_eq!(closed["why"], "failed");
    let until = Instant::now() + Duration::from_secs(5);
    while path_of(&pc, &dev) != "relay" && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(path_of(&pc, &dev), "relay", "직접 통로가 닫히면 경로 배지도 중계로");
    // 복귀: 같은 rid·x 로 중계에 다시 — 처음 결과, 한 번만 적용
    let r2 = ph.call(&mut pc, "reply", json!({"sid": "sess-d2-0001", "rid": "rid-d2-half-00001", "text": "직접으로 보낸 답"}));
    assert_eq!((r2["r"]["rid"].clone(), r2["r"]["state"].clone()), (r1["r"]["rid"].clone(), r1["r"]["state"].clone()));
    let m2 = ph.call_x(&mut pc, "manage", json!({"op": "pin", "sids": ["sess-d2-0001"]}), Some("x-pin-0001"));
    assert_eq!(m2["r"]["n"], 1, "x 로 기억한 처음 응답");
    pc.stop().unwrap();
    pc.assert_no_plaintext_markers();
}

/// 무수신(ping 도 없음) → PC 가 닫음(반쪽 열림 마지막 방어 — 운영 30초, 시험 1.5초). ping 은 활동으로 센다(R12)
#[test]
fn e2e_idle_close_counts_ping_as_activity() {
    let (mut pc, dev) = start(|_| {}, |n| n.timers.direct_idle = Duration::from_millis(1500));
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    let mut d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(d.call("ping", json!({}))["ok"], true, "ping 이 오가는 동안은 열려 있다");
    }
    assert_eq!(path_of(&pc, &dev), "direct");
    let t0 = Instant::now();
    let closed = loop {
        assert!(t0.elapsed() < Duration::from_secs(10), "무수신인데 닫지 않음");
        if let Some(v) = ev_of(&mut ph, &mut pc, Duration::from_millis(200)) {
            if v["ev"] == "p2p_close" {
                break v;
            }
        }
    };
    assert_eq!(closed["why"], "timeout");
    assert!(t0.elapsed() >= Duration::from_millis(1000));
    pc.stop().unwrap();
}

/// 상대 `max-message-size` 가 Noise 최대(60,017B)보다 작으면 PC 는 조각 16,000B 로 보낸다(§7-4) — 큰 사진도 그대로
#[test]
fn e2e_small_peer_limit_uses_16k_chunks() {
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    let mut d = promote(&mut pc, &mut ph, &dev, Some(20_000)).expect("승격");
    let jpg = big_jpeg();
    // 올리기 — 클라이언트도 자기가 알린 한도(20,000)에 맞춰 16,000B 조각으로 보낸다: webrtc-rs PC 는 상대가 알린
    // max-message-size 로 수신 버퍼까지 잡으므로(rtc 0.21 `SctpTransport::start`) 더 큰 프레임은 PC 가 받지 못한다
    let up = d.call("att", json!({"rid": "rid-d2-chunk-0001", "i": 0, "data": std_b64(&jpg)}));
    let aid = up["r"]["id"].as_str().unwrap().to_string();
    assert_eq!(d.call("reply", json!({"sid": "sess-d2-0001", "rid": "rid-d2-chunk-0001", "text": "", "atts": [aid]}))["ok"], true);
    d.frame_sizes.clear();
    let got = d.call("att_get", json!({"id": aid, "size": "view"}));
    assert_eq!(unstd_b64(got["r"]["data"].as_str().unwrap()), jpg);
    let max = *d.frame_sizes.iter().max().unwrap();
    assert_eq!(max, 16_017, "조각 16,000B + 17");
    assert!(d.frame_sizes.len() > 60);
    // 상대 한도가 조각 모드로도 모자라면(16,017B 미만) 시도 자체를 거절 — 소켓을 열지 않는다
    let built = pc.shared.net.lock().unwrap().stats.built();
    match promote(&mut pc, &mut ph, &dev, Some(16_000)) {
        Err(e) => assert!(e.contains("bad_request"), "{e}"),
        Ok(_) => panic!("16,017B 미만 상대 한도는 거절해야 한다"),
    }
    assert_eq!(pc.shared.net.lock().unwrap().stats.built(), built);
    pc.stop().unwrap();
}

/// 서버 킬 스위치(`note p2p_off`) → 직접 통로 즉시 닫고 클라이언트에 알림, 그 연결에서는 다시 열지 않음(낮추기 전용) ·
/// 기기 해제(R6) → 직접 통로도 즉시 닫음
#[test]
fn e2e_kill_switch_and_device_removal_close_direct() {
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    let d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    pc.inject(r#"{"t":"note","k":"p2p_off"}"#);
    let t0 = Instant::now();
    let closed = loop {
        assert!(t0.elapsed() < Duration::from_secs(5));
        if let Some(v) = ev_of(&mut ph, &mut pc, Duration::from_millis(100)) {
            if v["ev"] == "p2p_close" {
                break v;
            }
        }
    };
    assert_eq!(closed["why"], "off");
    let built = pc.shared.net.lock().unwrap().stats.built();
    let r = ph.call(&mut pc, "p2p_offer", json!({"sid": b64(&random::<16>()), "sdp": "v=0", "lan": false, "v": 1}));
    assert_eq!(r["err"], "p2p_off");
    assert_eq!(pc.shared.net.lock().unwrap().stats.built(), built, "꺼진 뒤에는 PeerConnection 을 만들지 않는다");
    let mut ph2 = Phone::connect(&mut pc, 2, &dev);
    let h = ph2.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    assert_eq!(h["r"]["caps"], json!(["xid1", "permit1", "claim1"]), "킬 스위치 뒤 p2p1 광고 없음(계정 능력은 그대로)");
    let _ = runtime().block_on(d.pc.close());
    pc.stop().unwrap();

    // 기기 해제 → 직접 통로도 닫힘
    let (mut pc, dev) = start(|_| {}, |_| {});
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "web", "acct": "0123456789abcdef", "caps": CAPS}));
    let mut d = promote(&mut pc, &mut ph, &dev, None).expect("승격");
    assert_eq!(d.call("unpair", json!({}))["ok"], true);
    let t0 = Instant::now();
    loop {
        assert!(t0.elapsed() < Duration::from_secs(5), "해제한 기기의 직접 통로가 남음");
        if d.call_x("ping", json!({}), None).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = runtime().block_on(d.pc.close());
    pc.stop().unwrap();
}
