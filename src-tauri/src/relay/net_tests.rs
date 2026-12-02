//! 전송 계층 시험(빌드 기능 `p2p` 켬·끔 두 구성 모두 돈다) — 코어 사건 루프를 가짜 중계로 돌린다(네트워크 없음).
//!
//! - **골든 바이트**: 옛 폰(caps 없음)이 보는 중계 v1 프레임·응답 평문이 0.10.1 과 글자 하나까지 같다(설정·서버 필드와 무관)
//! - 0.5초 폴링 없음: 공유 값을 올리면 곧바로 처리(깨우기)
//! - 텍스트 전용은 **기기 출처(account)** 기준 — caps 와 무관, QR 기기는 첨부 그대로(설계 r4 R16)
//! - caps 는 보낸 클라이언트에게만 · `xid1` 재전송 · 꺼짐이면 `p2p_off` 이고 PeerConnection·UDP 소켓 0(D-6)
//! - 직접 통로 hello 규칙(기능 `p2p`): p2p_sid 1회용·같은 기기·계정 기기는 허가증 16분(R3·R6)

use super::*;
use crate::relay::crypto::{generate_keypair, Initiator, Keypair};
use crate::relay::p2p::inspect::relay_frame_markers;
use crate::relay::transport::{Inbound, RelaySink, ServerInfo};

// ── 가짜 중계 위에서 도는 PC 코어 ─────────────────────────────────────────────────

/// 기록용 중계 — 보낸 글을 그대로 넘긴다. 대기열 크기는 시험이 정한다(`Pc::backlog`)
pub(super) struct RecordSink(pub mpsc::Sender<String>, pub Arc<std::sync::atomic::AtomicUsize>);

impl RelaySink for RecordSink {
    fn send_text(&mut self, t: String) -> Result<(), String> {
        self.0.send(t).map_err(|_| "기록 끊김".to_string())
    }
    fn close(&mut self) {
        let _ = self.0.send("<close>".into());
    }
    fn backlog(&self) -> usize {
        self.1.load(Ordering::SeqCst)
    }
}

/// 시험 데이터 폴더(이미지 첨부가 실제 데이터 폴더에 쓰지 않게)
pub(super) fn temp_data() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-d2-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    crate::paths::set_data_dir_override(d.clone());
    d
}

pub(super) struct Dev {
    pub pid: [u8; 16],
    pub psk: [u8; 32],
    pub key: Keypair,
}

impl Dev {
    pub fn hex(&self) -> String {
        hex(&self.pid)
    }
}

/// 기기 하나를 DB 와 비밀값에 넣는다(QR 페어링을 마친 상태)
pub(super) fn add_dev(conn: &Connection, id: &mut Identity, manage: bool) -> Dev {
    let d = Dev { pid: random(), psk: random(), key: generate_keypair().unwrap() };
    conn.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_manage, created_at, acct) VALUES (?1, '시험 폰', ?2, 1, ?3, '2026-10-01T00:00:00.000Z', '0123456789abcdef')",
        params![d.hex(), hex(&d.key.public), manage as i64],
    )
    .unwrap();
    id.psks.insert(d.hex(), d.psk);
    d
}

/// 시험 계정(허가증 acct · PC 가 묶인 계정)
pub(super) const ACCT: &str = crate::relay::grants::tests::ACCT;

/// 기기를 계정 기기로(설계 r4 §5-1 v15 — 허가증으로 들어온 기기). PC 를 시험 계정에 묶는다. 이 기기의 cid 는 `cid_of`
pub(super) fn make_account(conn: &Connection, dev: &Dev) {
    db::set_meta(conn, crate::relay::grants::BOUND_ACCT_META, ACCT).unwrap();
    conn.execute(
        "UPDATE relay_device SET origin = 'account', cid = ?2, permit_acct = ?3, last_permit_ok_at = ?4, last_permit_cap = 'manage', last_permit_p2p = 1 WHERE pid = ?1",
        params![dev.hex(), cid_of(dev), ACCT, time::now_iso()],
    )
    .unwrap();
}

/// 이 PC 를 계정 환경에 등록한 상태로(계정 연결 쪽이 남기는 `remote.env_id`·`remote.acct`) — 직접 연결의 env 묶음은
/// 서버 `ready.env` 와 이 로컬 값이 함께 있어야 한다
pub(super) fn bind_env(conn: &Connection) {
    db::set_meta(conn, "remote.env_id", "01HZZZZZZZZZZZZZZZZZZZZZZZ").unwrap();
    db::set_meta(conn, crate::relay::grants::BOUND_ACCT_META, ACCT).unwrap();
}

/// 계정 기기의 클라이언트 id(시험값)
pub(super) fn cid_of(dev: &Dev) -> String {
    format!("CID{}", &dev.hex()[..8])
}

/// 그 기기의 시험 허가증(connect) — 검증기는 `approve::TestPermits`(PC 에 `set_permit_check` 로 끼운다)
pub(super) fn permit_for(dev: &Dev, cap: &str, p2p: bool) -> String {
    crate::relay::approve::test_permit(&cid_of(dev), cap, p2p)
}

pub(super) fn seed_session(conn: &Connection) {
    conn.execute("INSERT INTO session (id, project_dir, first_at, last_at, live_name) VALUES ('sess-d2-0001', '/tmp/x', '2026-10-01T00:00:00Z', '2026-10-01T00:00:00Z', 'd2-test')", []).unwrap();
    conn.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status) VALUES ('sess-d2-0001', 'u1', 1, '2026-10-01T00:00:00Z', '안녕', ?1, 'done')",
        params!["긴 답 ".repeat(800)],
    )
    .unwrap();
}

pub(super) struct Pc {
    pub shared: Arc<Shared>,
    pub tx: mpsc::Sender<Inbound>,
    pub out: mpsc::Receiver<String>,
    pub id: Identity,
    /// PC 코어가 쓰는 DB 파일(시험이 다른 연결로 열어 기기 행을 바꾼다 — 화면 명령·전달 스레드처럼)
    #[cfg_attr(not(feature = "p2p"), allow(dead_code))]
    pub db: std::path::PathBuf,
    join: Option<std::thread::JoinHandle<Result<(), String>>>,
    /// PC 가 중계로 보낸 텍스트 전부(순서대로)
    pub sent: Vec<String>,
    /// 클라이언트가 중계로 보낸 텍스트 전부
    pub injected: Vec<String>,
    /// 가짜 중계의 송신 대기열 바이트(느린 업링크 흉내 — 코어가 프레임마다 읽는다)
    pub backlog: Arc<std::sync::atomic::AtomicUsize>,
}

impl Pc {
    /// `setup` 으로 DB 를 꾸미고(기기 추가 등) 코어 루프를 스레드에서 돌린다
    pub fn start(setup: impl FnOnce(&Connection, &mut Identity) + Send + 'static, net: impl FnOnce(&mut crate::relay::transport::Net)) -> Pc {
        Self::start_with(setup, net, |_, _| {})
    }

    /// `prep` = 코어 루프가 돌기 전에 공유 상태를 꾸민다(계정 연결 — `Shared::set_account`·허가증 검증기). DB 파일 경로를 받는다
    pub fn start_with(
        setup: impl FnOnce(&Connection, &mut Identity) + Send + 'static,
        net: impl FnOnce(&mut crate::relay::transport::Net),
        prep: impl FnOnce(&Arc<Shared>, &std::path::Path),
    ) -> Pc {
        let dir = temp_data();
        let path = dir.join(format!("d2-{}.db", random::<8>().iter().map(|b| format!("{b:02x}")).collect::<String>()));
        let kp = generate_keypair().unwrap();
        let mut id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
        {
            let c = db::open(&path).unwrap();
            db::migrate(&c).unwrap();
            db::set_meta(&c, "relay.enabled", "1").unwrap();
            db::set_meta(&c, "relay.env", crate::relay::TEST_ENV).unwrap();
            setup(&c, &mut id);
        }
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        net(&mut shared.net.lock().unwrap());
        prep(&shared, &path);
        let (tx, rx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        let backlog = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (s2, tx2, id2, db_path, bl2) = (shared.clone(), tx.clone(), id.clone(), path.clone(), backlog.clone());
        let join = std::thread::spawn(move || {
            let conn = db::open(&path).unwrap();
            let hooks = Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) };
            let mut r = Runner {
                shared: &s2,
                conn: &conn,
                hooks: &hooks,
                host: crate::relay::TEST_HOST,
                env: crate::relay::TEST_ENV.into(),
                name: "PC",
                version: "t",
                id: id2,
                chans: HashMap::new(),
                closing: Vec::new(),
                sent: VecDeque::new(),
                watch: Watch::default(),
            };
            let out = r.session_with(Box::new(RecordSink(otx, bl2)), tx2, rx);
            drop(conn);
            let _ = std::fs::remove_file(&path);
            out
        });
        Pc { shared, tx, out: orx, id, db: db_path, join: Some(join), sent: vec![], injected: vec![], backlog }
    }

    pub fn inject(&mut self, t: &str) {
        self.injected.push(t.to_string());
        self.tx.send(Inbound::RelayText(t.into())).unwrap();
    }

    /// PC 가 보낸 다음 텍스트(기다림)
    pub fn next(&mut self, wait: Duration) -> Option<String> {
        let t = self.out.recv_timeout(wait).ok()?;
        self.sent.push(t.clone());
        Some(t)
    }

    /// 설정이 바뀐 것처럼 끝낸다 → 닫기 프레임 + Ok
    pub fn stop(&mut self) -> Result<(), String> {
        self.shared.kick.store(true, Ordering::SeqCst);
        self.shared.wake();
        let r = self.join.take().unwrap().join().unwrap();
        while let Ok(t) = self.out.try_recv() {
            self.sent.push(t);
        }
        r
    }

    /// 서버·클라이언트 쪽에서 본 중계 프레임 전부에 SDP·후보·p2p 평문이 없다
    pub fn assert_no_plaintext_markers(&self) {
        for t in self.sent.iter().chain(self.injected.iter()) {
            assert!(relay_frame_markers(t).is_empty(), "중계로 평문 신호가 샜다: {:?}", relay_frame_markers(t));
        }
    }
}

/// 중계 위의 시험 클라이언트(폰·웹 역할) — 통로 하나
pub(super) struct Phone {
    pub ch: i64,
    pub sess: Session,
    next_id: i64,
    /// 응답이 아닌 것(`{"ev":…}`)
    pub events: VecDeque<Value>,
}

impl Phone {
    /// 연결 모드(0x02)로 붙는다
    pub fn connect(pc: &mut Pc, ch: i64, dev: &Dev) -> Phone {
        Phone::connect_via(pc, ch, dev, None)
    }

    /// 서버가 `open` 에 `via` 를 실어 연 통로(계정 경로 `join v2` 는 `"env"`)로 붙는다
    pub fn connect_via(pc: &mut Pc, ch: i64, dev: &Dev, via: Option<&str>) -> Phone {
        match via {
            Some(v) => pc.inject(&format!(r#"{{"t":"open","ch":{ch},"via":"{v}"}}"#)),
            None => pc.inject(&format!(r#"{{"t":"open","ch":{ch}}}"#)),
        }
        let mut ini = Initiator::new(&dev.key.private, &pc.id.public, &dev.psk, MODE_CONNECT, &dev.pid).unwrap();
        pc.inject(&format!(r#"{{"t":"d","ch":{ch},"d":"{}"}}"#, b64(&ini.first_frame().unwrap())));
        let m2 = loop {
            let t = pc.next(Duration::from_secs(5)).expect("msg2");
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["t"] == "d" && v["ch"] == ch {
                break unb64(v["d"].as_str().unwrap()).unwrap();
            }
        };
        Phone { ch, sess: ini.finish(&m2).unwrap(), next_id: 0, events: VecDeque::new() }
    }

    pub fn send(&mut self, pc: &mut Pc, m: &str, p: Value, x: Option<&str>) -> i64 {
        self.next_id += 1;
        let mut req = json!({"id": self.next_id, "m": m, "p": p});
        if let Some(x) = x {
            req["x"] = json!(x);
        }
        for f in self.sess.seal(req.to_string().as_bytes()).unwrap() {
            pc.inject(&format!(r#"{{"t":"d","ch":{},"d":"{}"}}"#, self.ch, b64(&f)));
        }
        self.next_id
    }

    /// 평문 메시지 하나(이 통로) — 바이트 그대로
    pub fn recv_raw(&mut self, pc: &mut Pc, wait: Duration) -> Option<Vec<u8>> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let t = pc.next(left)?;
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["t"] == "d" && v["ch"] == self.ch {
                // 0.10.1 과 같은 모양: {"t":"d","ch":n,"d":"…"} — 키 순서·필드까지
                assert_eq!(t, format!(r#"{{"t":"d","ch":{},"d":"{}"}}"#, self.ch, v["d"].as_str().unwrap()));
                if let Some(m) = self.sess.open(&unb64(v["d"].as_str().unwrap()).unwrap()).unwrap() {
                    return Some(m);
                }
            }
        }
    }

    pub fn call(&mut self, pc: &mut Pc, m: &str, p: Value) -> Value {
        self.call_x(pc, m, p, None)
    }

    pub fn call_x(&mut self, pc: &mut Pc, m: &str, p: Value, x: Option<&str>) -> Value {
        let id = self.send(pc, m, p, x);
        loop {
            let raw = self.recv_raw(pc, Duration::from_secs(10)).unwrap_or_else(|| panic!("{m} 응답 없음"));
            let v: Value = serde_json::from_slice(&raw).unwrap();
            if v["id"] == id {
                return v;
            }
            self.events.push_back(v);
        }
    }

    pub fn call_text(&mut self, pc: &mut Pc, m: &str, p: Value) -> String {
        let id = self.send(pc, m, p, None);
        loop {
            let raw = self.recv_raw(pc, Duration::from_secs(10)).expect("응답");
            let v: Value = serde_json::from_slice(&raw).unwrap();
            if v["id"] == id {
                return String::from_utf8(raw).unwrap();
            }
            self.events.push_back(v);
        }
    }
}

pub(super) fn png() -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 20, image::Rgb([9, 120, 7])));
    let mut b = std::io::Cursor::new(Vec::new());
    img.write_to(&mut b, image::ImageFormat::Png).unwrap();
    b.into_inner()
}

pub(super) fn std_b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

// ── 골든 바이트: 옛 폰이 보는 중계 v1 ───────────────────────────────────────────────

/// 옛 폰(1.5.0·1.6.0 — caps 없음)의 한 세션: 0.10.1 이 보내던 프레임·응답 평문과 바이트가 같다.
/// 서버가 env 묶음·`p2p` 를 알려도(새 서버), 설정이 켜져 있어도 옛 폰에게는 아무것도 바뀌지 않는다.
#[test]
fn golden_v1_bytes_old_phone_session() {
    for (ready, p2p_meta) in [(r#"{"t":"ready","room":"R"}"#, None), (r#"{"t":"ready","room":"R","env":"01HZZZZZZZZZZZZZZZZZZZZZZZ","now":1790000000,"ping":120,"p2p":1}"#, Some("1"))] {
        let mut devs = Vec::new();
        let (dtx, drx) = mpsc::channel();
        let mut pc = Pc::start(
            move |c, id| {
                if let Some(v) = p2p_meta {
                    db::set_meta(c, crate::relay::p2p::SETTING_P2P, v).unwrap();
                }
                dtx.send(add_dev(c, id, true)).unwrap();
            },
            |_| {},
        );
        devs.push(drx.recv().unwrap());
        let dev = &devs[0];
        // 1) 방 열기 — 0.10.1 과 같은 문자열
        let host = pc.next(Duration::from_secs(5)).unwrap();
        assert_eq!(host, format!(r#"{{"t":"host","v":1,"secret":"{}","app":"t"}}"#, b64(&pc.id.secret)));
        pc.inject(ready);
        let mut ph = Phone::connect(&mut pc, 1, dev);
        // 2) hello 응답 평문이 글자 그대로(새 필드 없음 — caps 를 보내지 않았다)
        let hello = ph.call_text(&mut pc, "hello", json!({"name": "iPhone", "app": "1.6.0", "acct": "0123456789abcdef"}));
        assert_eq!(hello, r#"{"id":1,"ok":true,"r":{"desktop":"PC","version":"t","can_reply":true,"can_manage":true,"can_schedule":false}}"#);
        // 3) QR 기기는 중계에서도 첨부 그대로(R16)
        let up = ph.call(&mut pc, "att", json!({"rid": "rid-d2-golden-01", "i": 0, "data": std_b64(&png())}));
        assert_eq!(up["ok"], true, "{up}");
        // 4) 옛 폰이 보낼 리 없지만 — 새 메서드 이름도 예전 그대로 unknown_method
        for (i, m) in ["p2p_offer", "ping", "p2p_cand"].iter().enumerate() {
            let t = ph.call_text(&mut pc, m, json!({}));
            assert_eq!(t, format!(r#"{{"id":{},"ok":false,"err":"unknown_method","msg":"모르는 요청"}}"#, i + 3));
        }
        // 5) 바뀜 알림 — 깨우기로 곧바로(0.5초 폴링 없음)
        let t0 = Instant::now();
        pc.shared.bump_changed();
        let ev = ph.recv_raw(&mut pc, Duration::from_secs(5)).unwrap();
        let waited = t0.elapsed();
        assert_eq!(ev, br#"{"ev":"changed"}"#);
        assert!(waited < Duration::from_millis(250), "깨우기 지연 {waited:?}");
        // 6) 폰이 나감 → 아무것도 보내지 않음, 설정 바뀜 → 닫기 프레임
        pc.inject(r#"{"t":"close","ch":1}"#);
        assert_eq!(pc.stop(), Ok(()));
        assert_eq!(pc.sent.last().map(String::as_str), Some("<close>"));
        // 모든 프레임은 v1 의 네 모양 중 하나
        for t in &pc.sent[..pc.sent.len() - 1] {
            let v: Value = serde_json::from_str(t).unwrap();
            let ok = match v["t"].as_str() {
                Some("host") => t.starts_with(r#"{"t":"host","v":1,"secret":"#),
                Some("d") => *t == format!(r#"{{"t":"d","ch":{},"d":"{}"}}"#, v["ch"], v["d"].as_str().unwrap()),
                Some("ping") => t == r#"{"t":"ping"}"#,
                Some("close") => *t == format!(r#"{{"t":"close","ch":{}}}"#, v["ch"]),
                _ => false,
            };
            assert!(ok, "v1 에 없던 프레임: {t}");
        }
        pc.assert_no_plaintext_markers();
        assert!(pc.shared.net.lock().unwrap().stats.built() == 0, "옛 폰 세션에서 PeerConnection 을 만들지 않는다");
    }
}

/// 사건 채널: 중계 프레임이 오면 곧바로 처리 — 받은 뒤 응답까지가 읽기 제한(0.5초)과 무관
#[test]
fn relay_frames_are_handled_without_polling_delay() {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(move |c, id| dtx.send(add_dev(c, id, true)).unwrap(), |_| {});
    let dev = drx.recv().unwrap();
    pc.next(Duration::from_secs(5)).unwrap();
    pc.inject(r#"{"t":"ready","room":"R"}"#);
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "x", "acct": "0123456789abcdef"}));
    let mut worst = Duration::ZERO;
    for _ in 0..20 {
        let t0 = Instant::now();
        assert_eq!(ph.call(&mut pc, "tag_list", json!({}))["ok"], true);
        worst = worst.max(t0.elapsed());
        std::thread::sleep(Duration::from_millis(37)); // 쉬는 틈에 보내도
    }
    assert!(worst < Duration::from_millis(250), "rpc 왕복 최악 {worst:?}");
    pc.stop().unwrap();
}

// ── Runner 단위: 텍스트 전용 · caps · xid · 꺼짐 ────────────────────────────────────

pub(super) fn runner_fixture() -> (Arc<Shared>, Connection, Identity) {
    temp_data();
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    let kp = generate_keypair().unwrap();
    let id = Identity { key: kp.private, public: kp.public, secret: [9u8; 32], psks: HashMap::new() };
    let shared = Shared::new();
    (shared, c, id)
}

pub(super) fn hooks() -> Hooks {
    Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) }
}

/// 통로 하나를 Runner 에 직접 붙인다(핸드셰이크까지)
pub(super) fn open(r: &mut Runner, ch: i64, dev: &Dev) -> Session {
    r.chans.insert(ch, Chan::Await { since: Instant::now() });
    let mut ini = Initiator::new(&dev.key.private, &r.id.public, &dev.psk, MODE_CONNECT, &dev.pid).unwrap();
    let m2 = r.on_data(ch, &ini.first_frame().unwrap()).unwrap();
    ini.finish(&m2[0]).unwrap()
}

pub(super) fn rpc(r: &mut Runner, ch: i64, s: &mut Session, req: Value) -> Value {
    let mut out = Value::Null;
    for f in s.seal(req.to_string().as_bytes()).unwrap() {
        for back in r.on_data(ch, &f).unwrap() {
            if let Some(m) = s.open(&back).unwrap() {
                out = serde_json::from_slice(&m).unwrap();
            }
        }
    }
    out
}

macro_rules! runner {
    ($shared:expr, $conn:expr, $id:expr, $hooks:expr) => {
        Runner { shared: &$shared, conn: &$conn, hooks: &$hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: $id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() }
    };
}

/// R16: 계정 기기(origin=account)는 caps 와 무관하게 중계 첨부를 막는다 · QR 기기는 caps 가 있어도 그대로 ·
/// 텍스트(목록·문서)는 됨 · 요청 예산·응답 예산(설정값) 초과는 같은 코드로
#[test]
fn text_only_relay_follows_device_origin_not_caps() {
    let (shared, c, mut id) = runner_fixture();
    seed_session(&c);
    let acc = add_dev(&c, &mut id, true);
    let qr = add_dev(&c, &mut id, true);
    make_account(&c, &acc);
    shared.set_identity_for_test(id.clone());
    // 계정 기기의 중계 접속은 허가증(connect)이 있어야 한다 — 시험 검증기
    shared.set_permit_check(Arc::new(crate::relay::approve::TestPermits));
    let h = hooks();
    let mut r = runner!(shared, c, id, h);
    let data = std_b64(&png());
    // 계정 기기 — caps 를 빼도 막힌다(클라이언트 신고를 믿지 않는다)
    for (ch, caps) in [(1i64, json!(["relay_text1", "xid1"])), (2, Value::Null)] {
        let mut s = open(&mut r, ch, &acc);
        let mut hello = json!({"name": "x", "acct": "0123456789abcdef", "permit": permit_for(&acc, "manage", false)});
        if !caps.is_null() {
            hello["caps"] = caps.clone();
        }
        let h = rpc(&mut r, ch, &mut s, json!({"id": 1, "m": "hello", "p": hello}));
        assert_eq!(h["ok"], true);
        if caps.is_null() {
            assert!(h["r"].get("caps").is_none(), "caps 를 안 보낸 클라이언트에게는 싣지 않는다");
        } else {
            assert_eq!(h["r"]["caps"], json!(["xid1", "relay_text1"]), "직접 연결이 꺼져 있으면 p2p1 을 광고하지 않는다");
        }
        let a = rpc(&mut r, ch, &mut s, json!({"id": 2, "m": "att", "p": {"rid": format!("rid-acc-{ch}-0001"), "i": 0, "data": data}}));
        assert_eq!((a["ok"].clone(), a["err"].clone(), a["need"].clone()), (json!(false), json!("relay_attachment_blocked"), json!("direct")), "{a}");
        assert!(a["msg"].as_str().unwrap().contains("direct"));
        let g = rpc(&mut r, ch, &mut s, json!({"id": 3, "m": "att_get", "p": {"id": "0".repeat(64), "size": "thumb"}}));
        assert_eq!(g["err"], "relay_attachment_blocked");
        assert_eq!(rpc(&mut r, ch, &mut s, json!({"id": 4, "m": "sessions", "p": {}}))["ok"], true, "텍스트는 된다");
    }
    // 계정 기기의 큰 요청(인코딩한 사진을 글에 실은 우회) — 요청 예산(기본 64 KiB) 초과
    let mut s = open(&mut r, 3, &acc);
    rpc(&mut r, 3, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "permit": permit_for(&acc, "manage", false)}}));
    let big = rpc(&mut r, 3, &mut s, json!({"id": 2, "m": "reply", "p": {"sid": "sess-d2-0001", "rid": "rid-big-000001", "text": "x".repeat(70_000)}}));
    assert_eq!(big["err"], "relay_attachment_blocked", "{big}");
    // 응답 예산(설정값) — 문서가 예산보다 크면 같은 코드로(기본은 4 MiB 라 지금 동작 그대로)
    let tid: i64 = c.query_row("SELECT id FROM turn WHERE session_id = 'sess-d2-0001'", [], |x| x.get(0)).unwrap();
    assert_eq!(rpc(&mut r, 3, &mut s, json!({"id": 3, "m": "turn", "p": {"id": tid}}))["ok"], true);
    db::set_meta(&c, crate::relay::p2p::SETTING_TEXT_OUT_MAX, "2048").unwrap();
    assert_eq!(rpc(&mut r, 3, &mut s, json!({"id": 4, "m": "turn", "p": {"id": tid}}))["err"], "relay_attachment_blocked");
    db::set_meta(&c, crate::relay::p2p::SETTING_TEXT_OUT_MAX, "0").unwrap(); // 1 KiB 미만 값은 무시(기본값)
    // QR 기기 — caps 가 있어도 첨부 그대로(옛 폰·새 앱 QR 기기·단독 PC)
    let mut q = open(&mut r, 4, &qr);
    let h = rpc(&mut r, 4, &mut q, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "caps": ["relay_text1", "p2p1"]}}));
    assert_eq!(h["r"]["caps"], json!(["xid1"]), "QR 기기에는 텍스트 전용을 알리지 않는다");
    let a = rpc(&mut r, 4, &mut q, json!({"id": 2, "m": "att", "p": {"rid": "rid-qr-000001", "i": 0, "data": data}}));
    assert_eq!(a["ok"], true, "{a}");
    let big = rpc(&mut r, 4, &mut q, json!({"id": 3, "m": "reply", "p": {"sid": "sess-d2-0001", "rid": "rid-qr-big-0001", "text": "x".repeat(70_000)}}));
    assert_ne!(big["err"], "relay_attachment_blocked", "QR 기기의 큰 글은 예전 규칙 그대로(텍스트 전용 예산 없음)");
}

/// xid1: 같은 (기기, x) 의 쓰기는 한 번만 적용되고 처음 응답을 돌려준다(통로와 무관) · caps 없는 폰은 x 를 무시(예전 그대로)
#[test]
fn xid_applies_writes_once_per_device() {
    let (shared, c, mut id) = runner_fixture();
    seed_session(&c);
    let dev = add_dev(&c, &mut id, true);
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner!(shared, c, id, h);
    let archived = |c: &Connection| c.query_row("SELECT hidden FROM session WHERE id = 'sess-d2-0001'", [], |x| x.get::<_, i64>(0)).unwrap();
    let mut s = open(&mut r, 1, &dev);
    rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "caps": ["xid1"]}}));
    let a1 = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "manage", "x": "x-archive-1", "p": {"op": "archive", "sids": ["sess-d2-0001"]}}));
    assert_eq!(a1["r"]["n"], 1, "{a1}");
    assert_eq!(archived(&c), 1);
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "manage", "p": {"op": "unarchive", "sids": ["sess-d2-0001"]}}))["r"]["n"], 1);
    // 다른 통로(복귀한 중계)로 같은 x 를 다시 — 처음 응답, 다시 적용하지 않음
    let mut s2 = open(&mut r, 2, &dev);
    rpc(&mut r, 2, &mut s2, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "caps": ["xid1"]}}));
    let again = rpc(&mut r, 2, &mut s2, json!({"id": 9, "m": "manage", "x": "x-archive-1", "p": {"op": "archive", "sids": ["sess-d2-0001"]}}));
    assert_eq!((again["id"].clone(), again["r"]["n"].clone()), (json!(9), json!(1)));
    assert_eq!(archived(&c), 0, "다시 적용하지 않는다");
    // caps 없는 통로는 x 를 모른다 — 예전처럼 매번 처리
    let mut s3 = open(&mut r, 3, &dev);
    rpc(&mut r, 3, &mut s3, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef"}}));
    rpc(&mut r, 3, &mut s3, json!({"id": 2, "m": "manage", "x": "x-archive-1", "p": {"op": "archive", "sids": ["sess-d2-0001"]}}));
    assert_eq!(archived(&c), 1);
}

/// 이 프로세스의 UDP 소켓 수(lsof 가 있으면) — 꺼진 빌드에서 "UDP 소켓 0"(D-6)
#[cfg(all(unix, not(feature = "p2p")))]
fn udp_sockets() -> Option<usize> {
    let o = std::process::Command::new("lsof").args(["-nP", "-a", "-p", &std::process::id().to_string(), "-iUDP"]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    Some(s.lines().skip(1).filter(|l| !l.trim().is_empty()).count())
}

/// D-6: 직접 연결이 꺼져 있으면(빌드 기능 없음·설정 끔·단독 PC·킬 스위치·허가증 p2p=0) caps 에 p2p1 이 없고,
/// `p2p_offer` 는 PeerConnection·소켓을 만들기 전에 `p2p_off` 다.
#[test]
fn p2p_off_means_no_peer_connection_and_no_udp() {
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    let acc = add_dev(&c, &mut id, true);
    make_account(&c, &acc);
    shared.set_identity_for_test(id.clone());
    shared.set_permit_check(Arc::new(crate::relay::approve::TestPermits));
    let h = hooks();
    let mut r = runner!(shared, c, id, h);
    let offer = json!({"sid": "AAAAAAAAAAAAAAAAAAAAAA", "v": 1, "lan": false, "sdp": "v=0\r\na=fingerprint:sha-256 AA\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n"});
    let caps = json!(["p2p1", "xid1", "relay_text1"]);
    // (가) 단독 PC(ready 에 env 묶음 없음) — 기능이 켜진 빌드라도
    // (나) env 묶임 + 설정 끔 (다) env 묶임 + 킬 스위치 (라) 계정 기기의 허가증 p2p=0
    let cases: Vec<(&str, ServerInfo, Option<&str>, &Dev)> = vec![
        ("단독 PC", ServerInfo::default(), None, &dev),
        ("설정 끔", ServerInfo { env_bound: true, p2p_ok: true, offset_s: None }, Some("0"), &dev),
        ("킬 스위치", ServerInfo { env_bound: true, p2p_ok: false, offset_s: None }, None, &dev),
        ("허가증 p2p=0", ServerInfo { env_bound: true, p2p_ok: true, offset_s: None }, None, &acc),
    ];
    for (i, (name, server, setting, d)) in cases.into_iter().enumerate() {
        shared.net.lock().unwrap().server = server;
        db::set_meta(&c, crate::relay::p2p::SETTING_P2P, setting.unwrap_or("1")).unwrap();
        let ch = i as i64 + 1;
        let mut s = open(&mut r, ch, d);
        // 계정 기기는 허가증 p2p=0 을 가지고 접속한다(QR 기기는 허가증 없음)
        let h = rpc(&mut r, ch, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "caps": caps, "permit": permit_for(d, "manage", false)}}));
        assert!(!h["r"]["caps"].as_array().unwrap().contains(&json!("p2p1")), "{name}: p2p1 광고 없음");
        let o = rpc(&mut r, ch, &mut s, json!({"id": 2, "m": "p2p_offer", "p": offer}));
        assert_eq!(o["err"], "p2p_off", "{name}: {o}");
    }
    // 기능이 꺼진 빌드는 env 묶음·설정이 모두 참이어도 꺼짐
    #[cfg(not(feature = "p2p"))]
    {
        shared.net.lock().unwrap().server = ServerInfo { env_bound: true, p2p_ok: true, offset_s: None };
        db::set_meta(&c, crate::relay::p2p::SETTING_P2P, "1").unwrap();
        let mut s = open(&mut r, 9, &dev);
        let h = rpc(&mut r, 9, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": "0123456789abcdef", "caps": caps}}));
        assert_eq!(h["r"]["caps"], json!(["xid1"]));
        assert_eq!(rpc(&mut r, 9, &mut s, json!({"id": 2, "m": "p2p_offer", "p": offer}))["err"], "p2p_off");
        #[cfg(unix)]
        if let Some(n) = udp_sockets() {
            assert_eq!(n, 0, "꺼진 빌드의 프로세스에 UDP 소켓이 없어야 한다");
        }
    }
    assert_eq!(shared.net.lock().unwrap().stats.built(), 0, "PeerConnection 을 하나도 만들지 않았다");
    assert!(shared.net.lock().unwrap().attempts.is_empty());
}

/// 서버 `ready` 의 새 필드는 있을 때만 읽는다(v1 `ready` 는 아무것도 바꾸지 않는다) · 시계 오프셋
#[test]
fn ready_fields_are_optional_and_safe() {
    let v1 = ServerInfo::from_ready(&json!({"t": "ready", "room": "R"}), 1000);
    assert!(!v1.env_bound && !v1.p2p_ok && v1.offset_s.is_none());
    let env = ServerInfo::from_ready(&json!({"t": "ready", "room": "R", "env": "E", "now": 1100, "p2p": 1}), 1000);
    assert!(env.direct_ok() && env.offset_s == Some(100));
    assert!(!ServerInfo::from_ready(&json!({"t": "ready", "env": "E", "p2p": 0}), 0).direct_ok(), "킬 스위치");
    assert!(!ServerInfo::from_ready(&json!({"t": "ready", "env": "E"}), 0).direct_ok(), "p2p 필드 없음 = 꺼짐(안전 쪽)");
    assert!(!ServerInfo::from_ready(&json!({"t": "ready", "env": "E", "env_err": "suspended", "p2p": 1}), 0).direct_ok());
    assert!(!ServerInfo::from_ready(&json!({"t": "ready", "p2p": 1}), 0).direct_ok(), "단독 PC");
}

/// 직접 통로 hello 규칙(R6·R3) — 실제 WebRTC 없이 시도 하나를 꾸며 확인(기능 `p2p`).
/// sid 는 그 기기의 **열린(인사를 마친) 중계 통로**에서 온 것이어야 하고 1회용 · 계정 기기는 허가증 16분 안
#[cfg(feature = "p2p")]
#[test]
fn direct_hello_rules_sid_once_same_device_permit_16min() {
    use crate::relay::p2p::{engine::AttemptCtl, Attempt};
    use crate::relay::transport::DIRECT_BASE;
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    let other = add_dev(&c, &mut id, true);
    let acc = add_dev(&c, &mut id, true);
    make_account(&c, &acc);
    bind_env(&c);
    db::set_meta(&c, crate::relay::p2p::SETTING_P2P, "1").unwrap();
    shared.set_identity_for_test(id.clone());
    shared.set_permit_check(Arc::new(crate::relay::approve::TestPermits));
    shared.net.lock().unwrap().server = ServerInfo { env_bound: true, p2p_ok: true, offset_s: None };
    let h = hooks();
    let mut r = runner!(shared, c, id, h);
    fn attempt(shared: &Shared, sid: &str, pid: &str, relay_ch: i64, key: i64) {
        shared.net.lock().unwrap().attempts.insert(sid.into(), Attempt { pid: pid.into(), relay_ch, lan: false, key, hello_used: false, cands: 0, ctl: AttemptCtl::dummy() });
    }
    fn direct(r: &mut Runner, key: i64, sid: &str, d: &Dev, relay_ch: i64) -> Session {
        let meta = DirectMeta { sid: sid.into(), pid: hex(&d.pid), relay_ch, lan: false, chunk: crypto::CHUNK };
        r.chans.insert(key, Chan::DirectAwait { since: Instant::now(), meta, lan_pair: false });
        let mut ini = Initiator::new(&d.key.private, &r.id.public, &d.psk, MODE_CONNECT, &d.pid).unwrap();
        let m2 = r.on_data(key, &ini.first_frame().unwrap()).unwrap();
        ini.finish(&m2[0]).unwrap()
    }
    // 중계 통로(인사까지): 1 = dev, 2 = acc(허가증)
    let mut rs1 = open(&mut r, 1, &dev);
    assert_eq!(rpc(&mut r, 1, &mut rs1, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1", "xid1"]}}))["ok"], true);
    let mut rs2 = open(&mut r, 2, &acc);
    assert_eq!(rpc(&mut r, 2, &mut rs2, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1"], "permit": permit_for(&acc, "manage", true)}}))["ok"], true);
    let (k1, k2, k3, k4, k5, k6) = (DIRECT_BASE + 1, DIRECT_BASE + 2, DIRECT_BASE + 3, DIRECT_BASE + 4, DIRECT_BASE + 5, DIRECT_BASE + 6);
    let sid = "BBBBBBBBBBBBBBBBBBBBBB";
    attempt(&shared, sid, &dev.hex(), 1, k1);
    // 페어링(0x01)·다른 기기의 첫 메시지는 직접 통로에서 거절
    r.chans.insert(k5, Chan::DirectAwait { since: Instant::now(), meta: DirectMeta { sid: sid.into(), pid: dev.hex(), relay_ch: 1, lan: false, chunk: crypto::CHUNK }, lan_pair: false });
    let mut wrong = Initiator::new(&other.key.private, &r.id.public, &other.psk, MODE_CONNECT, &other.pid).unwrap();
    assert!(r.on_data(k5, &wrong.first_frame().unwrap()).is_err(), "시도를 연 기기가 아님");
    r.chans.insert(k5, Chan::DirectAwait { since: Instant::now(), meta: DirectMeta { sid: sid.into(), pid: dev.hex(), relay_ch: 1, lan: false, chunk: crypto::CHUNK }, lan_pair: false });
    let mut pair = Initiator::new(&dev.key.private, &r.id.public, &dev.psk, MODE_PAIR, &[0u8; 16]).unwrap();
    assert!(r.on_data(k5, &pair.first_frame().unwrap()).is_err(), "직접 통로는 연결 모드만");
    // hello 전에는 아무것도 안 받는다 · 틀린 sid 는 permit + 닫음
    let mut s = direct(&mut r, k1, sid, &dev, 1);
    assert_eq!(rpc(&mut r, k1, &mut s, json!({"id": 1, "m": "sessions", "p": {}}))["err"], "hello_required");
    let bad = rpc(&mut r, k1, &mut s, json!({"id": 2, "m": "hello", "p": {"p2p_sid": "CCCCCCCCCCCCCCCCCCCCCC"}}));
    assert_eq!(bad["err"], "permit");
    assert!(r.closing.contains(&k1));
    r.closing.clear();
    // 맞는 sid → 통과(QR 기기는 허가증 없이 — 중계 통로 인증 승계) · 응답은 중계 hello 와 같은 모양 + caps + 실효 단계
    let mut s = direct(&mut r, k2, sid, &dev, 1);
    let ok = rpc(&mut r, k2, &mut s, json!({"id": 1, "m": "hello", "p": {"p2p_sid": sid, "caps": ["p2p1", "xid1"]}}));
    assert_eq!(ok["ok"], true, "{ok}");
    // 계정 PC(bind_env)라 계정 능력도 함께(QR 기기 — permit1·claim1)
    assert_eq!(ok["r"]["caps"], json!(["p2p1", "xid1", "permit1", "claim1"]));
    assert_eq!((ok["r"]["desktop"].as_str(), ok["r"]["level"].as_str()), (Some("PC"), Some("reply")));
    assert_eq!(rpc(&mut r, k2, &mut s, json!({"id": 2, "m": "ping", "p": {}}))["ok"], true, "ping 은 직접 통로에서만");
    assert_eq!(shared.paths().iter().find(|p| p.pid == dev.hex()).unwrap().path, "direct");
    assert_eq!(grants_path(&r, &dev), Some("direct".into()), "접속 기록(경로만)");
    // 같은 sid 두 번째 hello → 1회용
    let mut s = direct(&mut r, k3, sid, &dev, 1);
    assert_eq!(rpc(&mut r, k3, &mut s, json!({"id": 1, "m": "hello", "p": {"p2p_sid": sid}}))["err"], "permit");
    // 중계 통로가 이미 닫힌 시도의 sid 는 쓸 수 없다(인증 승계의 근거가 사라졌다)
    let sid_gone = "FFFFFFFFFFFFFFFFFFFFFF";
    attempt(&shared, sid_gone, &dev.hex(), 9, k6);
    let mut s = direct(&mut r, k6, sid_gone, &dev, 9);
    assert_eq!(rpc(&mut r, k6, &mut s, json!({"id": 1, "m": "hello", "p": {"p2p_sid": sid_gone}}))["err"], "permit");
    // 계정 기기: 허가증 확인 16분 안이면 통과, 넘으면 permit
    let sid_a = "DDDDDDDDDDDDDDDDDDDDDD";
    attempt(&shared, sid_a, &acc.hex(), 2, k4);
    let stale = crate::time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 17 * 60 * 1000);
    c.execute("UPDATE relay_device SET last_permit_ok_at = ?2 WHERE pid = ?1", params![acc.hex(), stale]).unwrap();
    let mut s = direct(&mut r, k4, sid_a, &acc, 2);
    assert_eq!(rpc(&mut r, k4, &mut s, json!({"id": 1, "m": "hello", "p": {"p2p_sid": sid_a}}))["err"], "permit", "16분 지난 허가증");
    let sid_b = "EEEEEEEEEEEEEEEEEEEEEE";
    attempt(&shared, sid_b, &acc.hex(), 2, k4);
    c.execute("UPDATE relay_device SET last_permit_ok_at = ?2 WHERE pid = ?1", params![acc.hex(), time::now_iso()]).unwrap();
    let mut s = direct(&mut r, k4, sid_b, &acc, 2);
    assert_eq!(rpc(&mut r, k4, &mut s, json!({"id": 1, "m": "hello", "p": {"p2p_sid": sid_b}}))["ok"], true);
    // 계정 기기의 직접 통로에서는 첨부가 된다(텍스트 전용은 중계 통로만 — `att_via(.., direct)`)
    let a = rpc(&mut r, k4, &mut s, json!({"id": 2, "m": "att", "p": {"rid": "rid-acc-direct-01", "i": 0, "data": std_b64(&png())}}));
    assert_eq!(a["ok"], true, "{a}");
    // 같은 기기의 중계 통로에서는 막힌다
    assert_eq!(rpc(&mut r, 2, &mut rs2, json!({"id": 3, "m": "att_get", "p": {"id": a["r"]["id"], "size": "thumb"}}))["err"], "relay_attachment_blocked");
}

#[cfg(feature = "p2p")]
fn grants_path(r: &Runner, d: &Dev) -> Option<String> {
    crate::relay::grants::load(r.conn, &d.hex()).and_then(|g| g.path)
}

// ── 통합(권한 × 전송): 열린 직접 통로와 기기 상태 바뀜 — 가짜 데이터 채널로 실제 사건 루프를 돌린다(WebRTC 없음, 기능 `p2p`) ──

#[cfg(feature = "p2p")]
mod direct_integration {
    use super::*;
    use crate::relay::grants;
    use crate::relay::p2p::{engine::AttemptCtl, Attempt};
    use crate::relay::transport::{ChanKey, CloseWhy, TxError, DIRECT_BASE};
    use std::sync::Mutex;

    const ENV_READY: &str = r#"{"t":"ready","room":"R","env":"01HZZZZZZZZZZZZZZZZZZZZZZZ","now":1790000000,"ping":120,"p2p":1}"#;

    /// 데이터 채널 대신 — 보낸 프레임은 시험 클라이언트로, 닫힘은 사유를 남긴다
    struct FakeTx {
        key: i64,
        out: mpsc::Sender<Vec<u8>>,
        closed: Arc<Mutex<Option<CloseWhy>>>,
    }

    impl FrameTx for FakeTx {
        fn key(&self) -> ChanKey {
            ChanKey::of(self.key)
        }
        fn path(&self) -> Path {
            Path::Direct { lan: false }
        }
        fn try_send(&self, frame: Vec<u8>) -> Result<(), TxError> {
            if self.closed.lock().unwrap().is_some() {
                return Err(TxError::Closed);
            }
            self.out.send(frame).map_err(|_| TxError::Closed)
        }
        fn backlog(&self) -> usize {
            0
        }
        fn close(&self, why: CloseWhy) {
            self.closed.lock().unwrap().get_or_insert(why);
        }
        fn max_frame(&self) -> usize {
            crypto::MAX_FRAME
        }
    }

    /// 열린 직접 통로 하나(클라이언트 쪽)
    struct Dc {
        key: i64,
        sess: Session,
        rx: mpsc::Receiver<Vec<u8>>,
        closed: Arc<Mutex<Option<CloseWhy>>>,
        next: i64,
    }

    impl Dc {
        /// 요청 하나 → 응답(통로가 닫혀 답이 없으면 None)
        fn call(&mut self, pc: &Pc, m: &str, p: Value) -> Option<Value> {
            self.next += 1;
            let id = 500 + self.next;
            for f in self.sess.seal(json!({"id": id, "m": m, "p": p}).to_string().as_bytes()).unwrap() {
                pc.tx.send(Inbound::Frame { key: self.key, bytes: f }).unwrap();
            }
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                let left = until.checked_duration_since(Instant::now())?;
                let f = self.rx.recv_timeout(left).ok()?;
                if let Some(msg) = self.sess.open(&f).unwrap() {
                    let v: Value = serde_json::from_slice(&msg).unwrap();
                    if v["id"] == id {
                        return Some(v);
                    }
                }
            }
        }

        fn closed_within(&self, wait: Duration) -> Option<CloseWhy> {
            let until = Instant::now() + wait;
            while Instant::now() < until {
                if let Some(w) = *self.closed.lock().unwrap() {
                    return Some(w);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            *self.closed.lock().unwrap()
        }
    }

    /// PC(env 묶임·직접 연결 설정 켬·시험 허가증 검증기)와 인사를 마친 중계 통로 1번
    fn start_with(account: bool) -> (Pc, Dev, Phone) {
        let (dtx, drx) = mpsc::channel();
        let mut pc = Pc::start(
            move |c, id| {
                seed_session(c);
                db::set_meta(c, "conoti.confirm", "1").unwrap(); // 답은 확인 대기로만(전달 스레드 없음)
                db::set_meta(c, crate::relay::p2p::SETTING_P2P, "1").unwrap();
                bind_env(c);
                let d = add_dev(c, id, true);
                if account {
                    make_account(c, &d);
                }
                dtx.send(d).unwrap();
            },
            |_| {},
        );
        let dev = drx.recv().unwrap();
        pc.shared.set_permit_check(Arc::new(crate::relay::approve::TestPermits));
        pc.next(Duration::from_secs(5)).unwrap(); // host
        pc.inject(ENV_READY);
        let mut ph = Phone::connect(&mut pc, 1, &dev);
        let h = ph.call(&mut pc, "hello", json!({"acct": ACCT, "caps": ["p2p1", "xid1", "relay_text1"], "permit": permit_for(&dev, "manage", true)}));
        assert_eq!(h["ok"], true, "{h}");
        assert!(h["r"]["caps"].as_array().unwrap().contains(&json!("p2p1")), "{h}");
        (pc, dev, ph)
    }

    /// 중계 통로(relay_ch)에서 인사를 마친 기기에 직접 통로를 연다 — 시도 등록 → 채널 열림 → Noise → hello{p2p_sid}
    fn open_direct(pc: &mut Pc, dev: &Dev, relay_ch: i64, n: u8) -> Dc {
        let key = DIRECT_BASE + n as i64;
        let sid = b64(&[n; 16]);
        pc.shared.net.lock().unwrap().attempts.insert(sid.clone(), Attempt { pid: dev.hex(), relay_ch, lan: false, key, hello_used: false, cands: 0, ctl: AttemptCtl::dummy() });
        let (otx, orx) = mpsc::channel();
        let closed = Arc::new(Mutex::new(None));
        let tx = Arc::new(FakeTx { key, out: otx, closed: closed.clone() });
        let meta = DirectMeta { sid: sid.clone(), pid: dev.hex(), relay_ch, lan: false, chunk: crypto::CHUNK };
        pc.tx.send(Inbound::Opened { key, tx, meta }).unwrap();
        let mut ini = Initiator::new(&dev.key.private, &pc.id.public, &dev.psk, MODE_CONNECT, &dev.pid).unwrap();
        pc.tx.send(Inbound::Frame { key, bytes: ini.first_frame().unwrap() }).unwrap();
        let m2 = orx.recv_timeout(Duration::from_secs(5)).expect("msg2");
        let sess = ini.finish(&m2).unwrap();
        let mut dc = Dc { key, sess, rx: orx, closed, next: 0 };
        let h = dc.call(pc, "hello", json!({"p2p_sid": sid, "caps": ["p2p1", "xid1"]})).expect("직접 hello 응답");
        assert_eq!(h["ok"], true, "{h}");
        assert_eq!(dc.call(pc, "ping", json!({})).unwrap()["ok"], true);
        dc
    }

    /// PC 가 중계로 그 통로의 닫기 프레임을 보냈나(기다림)
    fn relay_closed(pc: &mut Pc, ch: i64, wait: Duration) -> bool {
        let want = format!(r#"{{"t":"close","ch":{ch}}}"#);
        if pc.sent.contains(&want) {
            return true;
        }
        let until = Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match pc.next(left) {
                Some(t) if t == want => return true,
                Some(_) => {}
                None => return false,
            }
        }
        false
    }

    /// 서버 보류(`note client_revoked` → `server_hold`, R2) → 그 기기의 직접 통로·중계 통로를 **곧바로** 닫는다(R6) ·
    /// 다시 붙어도 유효한 허가증으로도 거절(보류는 PC 사람만 푼다)
    #[test]
    fn server_hold_closes_direct_and_relay_at_once() {
        let (mut pc, dev, _ph) = start_with(true);
        let dc = open_direct(&mut pc, &dev, 1, 1);
        let t0 = Instant::now();
        pc.inject(&format!(r#"{{"t":"note","k":"client_revoked","cid":"{}"}}"#, cid_of(&dev)));
        assert_eq!(dc.closed_within(Duration::from_secs(2)), Some(CloseWhy::Off));
        assert!(t0.elapsed() < Duration::from_millis(400), "깨우기로 곧바로 — {:?}", t0.elapsed());
        assert!(relay_closed(&mut pc, 1, Duration::from_secs(2)), "중계 통로도 닫는다");
        let c = db::open(&pc.db).unwrap();
        let g = grants::load(&c, &dev.hex()).unwrap();
        assert!(g.server_hold && g.hold_reason.as_deref() == Some("client_revoked"));
        let mut ph2 = Phone::connect(&mut pc, 2, &dev);
        assert_eq!(ph2.call(&mut pc, "hello", json!({"acct": ACCT, "permit": permit_for(&dev, "manage", true)}))["err"], "permit");
        assert!(grants::load(&c, &dev.hex()).unwrap().server_hold, "허가증이 통과해도 보류는 그대로");
        pc.stop().unwrap();
        pc.assert_no_plaintext_markers();
    }

    /// 권한 낮춤(R6): 직접 통로의 다음 요청은 실효 권한을 다시 계산해 거절되고, 점검이 직접 통로를 닫는다 ·
    /// 화면·원격 기기 관리가 낮추면(`note_demoted`) 곧바로 닫는다 · 중계 통로는 그대로(요청마다 다시 계산 — 보기만)
    #[test]
    fn lowered_level_refuses_direct_requests_and_closes_direct_only() {
        let (mut pc, dev, mut ph) = start_with(false);
        let mut dc = open_direct(&mut pc, &dev, 1, 2);
        let c = db::open(&pc.db).unwrap();
        // (가) 행만 낮춤(알림 없음) — 다음 요청은 거절되거나(요청마다 재계산) 그새 점검(0.5초)이 통로를 닫는다
        c.execute("UPDATE relay_device SET can_reply = 0, can_manage = 0 WHERE pid = ?1", [dev.hex()]).unwrap();
        // (답 규격: 꺼진 기기의 답은 받되 state "rejected" 로 남고 세션에 넣지 않는다 — RELAY.md §4)
        let r = dc.call(&pc, "reply", json!({"sid": "sess-d2-0001", "rid": "rid-integ-low-0001", "text": "낮춘 뒤"}));
        assert!(r.as_ref().is_none_or(|v| v["ok"] == false || v["r"]["state"] == "rejected"), "{r:?}");
        let live: i64 = c
            .query_row("SELECT COUNT(*) FROM conoti_reply WHERE reply_id = 'rid-integ-low-0001' AND state <> 'rejected'", [], |x| x.get(0))
            .unwrap();
        assert_eq!(live, 0, "낮춘 뒤의 답은 세션으로 가지 않는다");
        assert_eq!(dc.closed_within(Duration::from_secs(2)), Some(CloseWhy::Off));
        // 중계 통로는 열려 있고 보기만
        assert_eq!(ph.call(&mut pc, "sessions", json!({}))["ok"], true);
        assert_eq!(ph.call(&mut pc, "reply", json!({"sid": "sess-d2-0001", "rid": "rid-integ-low-0002", "text": "x"}))["r"]["state"], "rejected");
        assert!(!relay_closed(&mut pc, 1, Duration::from_millis(50)));
        // (나) 다시 올리고 연 직접 통로 — 화면 명령처럼 낮춤 + `note_demoted` → 곧바로 닫힘
        grants::pc_confirm_kind(&c, &dev.hex(), grants::Kind::Phone).unwrap();
        grants::pc_set_level(&c, &dev.hex(), grants::Level::Reply, None).unwrap();
        let dc = open_direct(&mut pc, &dev, 1, 3);
        let t0 = Instant::now();
        grants::pc_set_level(&c, &dev.hex(), grants::Level::View, None).unwrap();
        pc.shared.note_demoted(&[dev.hex()]);
        assert_eq!(dc.closed_within(Duration::from_secs(2)), Some(CloseWhy::Off));
        assert!(t0.elapsed() < Duration::from_millis(400), "깨우기로 곧바로 — {:?}", t0.elapsed());
        assert_eq!(ph.call(&mut pc, "sessions", json!({}))["ok"], true, "중계 통로는 그대로");
        pc.stop().unwrap();
    }

    /// R3: 계정 기기의 마지막 허가증 확인이 16분을 넘으면 중계·직접 통로를 모두 닫는다(15분은 둔다)
    #[test]
    fn permit_older_than_16_minutes_closes_relay_and_direct() {
        let (mut pc, dev, _ph) = start_with(true);
        let dc = open_direct(&mut pc, &dev, 1, 4);
        let c = db::open(&pc.db).unwrap();
        let ago = |min: i64| crate::time::iso_from_ms(chrono::Utc::now().timestamp_millis() - min * 60 * 1000);
        c.execute("UPDATE relay_device SET last_permit_ok_at = ?2 WHERE pid = ?1", params![dev.hex(), ago(15)]).unwrap();
        assert_eq!(dc.closed_within(Duration::from_millis(1600)), None, "15분은 아직");
        c.execute("UPDATE relay_device SET last_permit_ok_at = ?2 WHERE pid = ?1", params![dev.hex(), ago(17)]).unwrap();
        assert_eq!(dc.closed_within(Duration::from_secs(3)), Some(CloseWhy::Off));
        assert!(relay_closed(&mut pc, 1, Duration::from_secs(3)), "중계 통로도(1초 점검)");
        assert!(!grants::load(&c, &dev.hex()).unwrap().server_hold, "로컬 재확인 실패로는 보류하지 않는다(R2)");
        pc.stop().unwrap();
    }

    /// 직접 통로가 열린 채 PC 에서 기기 해제(`remove_device`) → 직접·중계 통로 곧바로 닫힘, 그 통로로는 더 못 부른다
    #[test]
    fn remove_device_while_direct_is_open() {
        let (mut pc, dev, _ph) = start_with(false);
        let mut dc = open_direct(&mut pc, &dev, 1, 5);
        let c = db::open(&pc.db).unwrap();
        let t0 = Instant::now();
        crate::relay::remove_device(&c, &pc.shared, &dev.hex()).unwrap();
        assert_eq!(dc.closed_within(Duration::from_secs(2)), Some(CloseWhy::Off));
        assert!(t0.elapsed() < Duration::from_millis(400), "깨우기로 곧바로 — {:?}", t0.elapsed());
        assert!(relay_closed(&mut pc, 1, Duration::from_secs(2)));
        assert!(dc.call(&pc, "ping", json!({})).is_none());
        assert!(pc.shared.paths().iter().all(|p| p.pid != dev.hex()), "경로 표시도 버린다");
        pc.stop().unwrap();
    }

    /// 기기가 **직접 통로로** 스스로 해제(`unpair`) — 해제 응답은 정상 종료(`DirectTx` 닫기)가 다 보내고 닫는다. 같은 루프의 기기
    /// 닫기(`dropped` → `close_devices`)·0.5초 점검(`direct_tick`)이 그 시도를 먼저 끊으면 응답이 사라진다(송신 지연으로 재현).
    /// 유예는 2초 상한(`DRAIN_MAX`)이고, 킬 스위치(PC 설정 끔·서버 `p2p_off`)는 유예 중에도 곧바로 끊는다
    #[test]
    fn unpair_on_direct_drains_reply_but_kill_switch_still_cuts() {
        use crate::relay::p2p::engine::Kill;
        use crate::relay::transport::DRAIN_MAX;
        use tokio::sync::oneshot;
        // 꾸민 시도의 끊김(코어가 보낸 kill)을 받아 본다
        fn arm(pc: &Pc, n: u8) -> oneshot::Receiver<Kill> {
            let (ctl, rx) = AttemptCtl::probe();
            pc.shared.net.lock().unwrap().attempts.get_mut(&b64(&[n; 16])).unwrap().ctl = ctl;
            rx
        }
        fn killed_within(rx: &mut oneshot::Receiver<Kill>, wait: Duration) -> Option<CloseWhy> {
            let until = Instant::now() + wait;
            loop {
                if let Ok(k) = rx.try_recv() {
                    return Some(k.why);
                }
                if Instant::now() >= until {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        fn unpair(pc: &mut Pc, dev: &Dev, n: u8) -> (Dc, oneshot::Receiver<Kill>, Instant) {
            let mut dc = open_direct(pc, dev, 1, n);
            let kill = arm(pc, n);
            assert_eq!(dc.call(pc, "unpair", json!({})).expect("해제 응답")["ok"], true);
            let since = *pc.shared.net.lock().unwrap().draining.get(&(DIRECT_BASE + n as i64)).expect("정상 종료 기록");
            (dc, kill, since)
        }

        // (가) 유예: 정상 종료(Bye)로 닫고, 기기 닫기·점검은 2초 동안 그 시도를 끊지 않는다 — 2초가 지나면 점검이 끊는다(상한)
        let (mut pc, dev, _ph) = start_with(false);
        let (dc, mut kill, since) = unpair(&mut pc, &dev, 6);
        assert_eq!(dc.closed_within(Duration::from_secs(1)), Some(CloseWhy::Bye), "정상 종료");
        assert!(relay_closed(&mut pc, 1, Duration::from_secs(2)), "중계 통로는 곧바로 닫는다");
        let quiet = (since + DRAIN_MAX).saturating_duration_since(Instant::now()).saturating_sub(Duration::from_millis(150));
        assert_eq!(killed_within(&mut kill, quiet), None, "유예 중엔 기기 닫기·점검이 끊지 않는다");
        assert_eq!(killed_within(&mut kill, Duration::from_secs(2)), Some(CloseWhy::Off), "2초 상한 뒤엔 점검이 끊는다");
        assert!(since.elapsed() < DRAIN_MAX + Duration::from_millis(1500), "{:?}", since.elapsed());
        pc.stop().unwrap();

        // (나) 유예 중 PC 설정 끔 — 다음 점검(0.5초)이 곧바로 끊는다
        let (mut pc, dev, _ph) = start_with(false);
        let (_dc, mut kill, _) = unpair(&mut pc, &dev, 7);
        assert_eq!(killed_within(&mut kill, Duration::from_millis(600)), None, "기기 닫기는 건너뛴다");
        let c = db::open(&pc.db).unwrap();
        db::set_meta(&c, crate::relay::p2p::SETTING_P2P, "0").unwrap();
        let t0 = Instant::now();
        assert_eq!(killed_within(&mut kill, Duration::from_secs(1)), Some(CloseWhy::Off), "PC 설정 끔은 유예 중에도 끊는다");
        assert!(t0.elapsed() < Duration::from_millis(900), "{:?}", t0.elapsed());
        pc.stop().unwrap();

        // (다) 유예 중 서버 `p2p_off` — 곧바로 끊는다
        let (mut pc, dev, _ph) = start_with(false);
        let (_dc, mut kill, _) = unpair(&mut pc, &dev, 8);
        assert_eq!(killed_within(&mut kill, Duration::from_millis(600)), None, "기기 닫기는 건너뛴다");
        let t0 = Instant::now();
        pc.inject(r#"{"t":"note","k":"p2p_off"}"#);
        assert_eq!(killed_within(&mut kill, Duration::from_secs(1)), Some(CloseWhy::Off), "서버 킬 스위치는 유예 중에도 끊는다");
        assert!(t0.elapsed() < Duration::from_millis(400), "{:?}", t0.elapsed());
        pc.stop().unwrap();
    }
}
