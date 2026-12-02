//! 통합 시험 — 보안 리뷰 수정(기기 행·재전송·계정 통로)과 허가증 검증·계정 연결이 만나는 곳을 **실제 Ed25519 허가증·가짜 코노티 서버**로
//! 확인한다(빌드 기능 `p2p` 켬·끔 모두).
//!
//! 1. 허가증으로 접속한 계정 기기 × cid 단일 행 · via=env 텍스트 전용 · xid 재전송 기억(`permit_refresh` 의 jti 재사용 거절과 만남)
//! 2. xid 는 `env_enroll` 응답만 기억(일회 코드 없음 — 재전송이 `busy` 가 되지 않는다) · `offer_bind`(비밀 `s`)는 기억하지 않는다
//! 3. 서버 해제 note(`client_revoked{cid}`)가 허가증 경로(claim·방법 C)로 만든 행도 곧바로 보류
//! 4. 환경 자격증명 회전 중 크래시(새 값 저장 전 종료) → 다시 켬 → 같은 새 값으로 env 묶음·허가증 접속
//! 5. `ready.env` 가 로컬 환경 id 와 다르면 env 묶음 불성립(이유 기록) — `p2p_enabled`·caps·`p2p_*` 와 일관 · v1 host · 계정 연결 바뀜
//! 6. 허가증 16분 닫기와 12분 갱신(중계 통로 · 직접 통로 판정)
//! 7. 계정 PC 판정(caps)은 직접 연결의 env 묶음 PC 쪽 조건(`p2p::local_env_bound`)과 같은 함수

use std::sync::Mutex;

use super::account_tests::{as_account_device, capture, tmpdir, ulid, Fake};
use super::net_tests::{add_dev, bind_env, hooks, open, png, rpc, runner_fixture, seed_session, std_b64, Dev, Pc, Phone, ACCT};
use super::*;
use crate::relay::account::{self, Account, Loaded};
use crate::relay::crypto::generate_keypair;
use crate::relay::grants::{Kind, Level};
use crate::relay::p2p::DeviceGate;
use crate::relay::transport::env_hold_of;

const ENV_A: &str = "01HZZZZZZZZZZZZZZZZZZZZZZZ";
const ENV_B: &str = "01HAAAAAAAAAAAAAAAAAAAAAAA";

fn runner<'a>(shared: &'a Shared, conn: &'a Connection, hooks: &'a Hooks, id: &Identity) -> Runner<'a> {
    Runner { shared, conn, hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() }
}

/// 보낸 것을 버리는 중계(사건 하나를 Runner 에 직접 넣을 때)
struct NullSink;
impl RelaySink for NullSink {
    fn send_text(&mut self, _: String) -> Result<(), String> {
        Ok(())
    }
    fn close(&mut self) {}
}

pub(super) fn ready(env: &str, p2p: u8) -> Value {
    json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp(), "ping": 120, "p2p": p2p})
}

fn caps_of(v: &Value) -> Vec<String> {
    v["r"]["caps"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn ago(secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn wait_until(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ok()
}

/// 이 통로의 닫기 프레임을 PC 가 보냈나(이미 받은 것 포함, 최대 `wait` 기다림)
pub(super) fn closed(pc: &mut Pc, ch: i64, wait: Duration) -> bool {
    let want = format!(r#"{{"t":"close","ch":{ch}}}"#);
    if pc.sent.contains(&want) {
        return true;
    }
    let until = Instant::now() + wait;
    while let Some(t) = pc.next(until.saturating_duration_since(Instant::now())) {
        if t == want {
            return true;
        }
    }
    false
}

/// 계정에 연결한 PC(폰 길 등록 — PKCE 없음, 실제 검증기) + 계정 기기 하나(cid ULID · 저장 단계 reply) · 직접 연결 설정 켬
pub(super) struct Linked {
    pub pc: Pc,
    pub acct: Arc<Account>,
    pub dev: Dev,
    pub cid: String,
    pub env: String,
    dir: PathBuf,
}

pub(super) fn linked(fake: &Fake, tag: &str, more: impl FnOnce(&Connection, &mut Identity) + Send + 'static) -> Linked {
    let dir = tmpdir(tag);
    let acct = fake.account(&dir);
    let (cid, code) = (ulid(), fake.env_code());
    let (dtx, drx) = mpsc::channel();
    let (a2, cid2) = (acct.clone(), cid.clone());
    let pc = Pc::start_with(
        move |c, id| {
            seed_session(c);
            db::set_meta(c, p2p::SETTING_P2P, "1").unwrap();
            let d = add_dev(c, id, false);
            as_account_device(c, &d, &cid2);
            more(c, id);
            dtx.send(d).unwrap();
        },
        |_| {},
        move |shared, db_path| {
            shared.set_account(a2.clone());
            a2.enroll(shared, db_path, crate::relay::TEST_ENV, &code, None).expect("등록");
            shared.kick.store(false, Ordering::SeqCst); // 시험 하네스는 session() 을 거치지 않는다 — 다시 붙기 신호를 지우고 토큰을 미리 받는다
            a2.prepare_host_auth(shared, &db::open(db_path).unwrap());
        },
    );
    let dev = drx.recv().unwrap();
    let env = acct.file().expect("account.json").env_id;
    Linked { pc, acct, dev, cid, env, dir }
}

impl Linked {
    /// 가짜 서버가 서명한 허가증(이 PC 의 환경·환경 키)
    pub(super) fn permit(&self, fake: &Fake, cid: &str, cpk: &[u8; 32], pur: &str, cap: &str, p2p: u8) -> String {
        fake.permit(&fake.signer, &self.env, &self.pc.id.public, cid, cpk, pur, cap, p2p, 0)
    }
    pub(super) fn conn(&self) -> Connection {
        db::open(&self.pc.db).unwrap()
    }
    /// host 에 env_auth 가 실렸는지 보고 이 PC 의 env 로 묶인 ready 를 넣는다
    pub(super) fn bind(&mut self, p2p: u8) {
        let host: Value = serde_json::from_str(&self.pc.next(Duration::from_secs(5)).unwrap()).unwrap();
        assert!(host["env_auth"].is_string(), "계정 PC 의 host 는 env_auth 를 싣는다: {host}");
        let r = ready(&self.env, p2p).to_string();
        self.pc.inject(&r);
    }
    pub(super) fn finish(mut self) {
        assert_eq!(self.pc.stop(), Ok(()));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ── 1. 허가증 계정 기기 × cid 단일 행 · via=env 텍스트 전용 · xid ────────────────────

/// 실제 허가증(connect)으로 계정 경로 통로(`open{via:"env"}`)에 붙은 계정 기기: 텍스트 전용 · caps(relay_text1·permit1, p2p1 은 기능 켬만) ·
/// 12분 갱신(`permit_refresh`)을 같은 `x` 로 다시 보내면 처음 성공(jti 재사용으로 통로를 닫지 않고 최근성도 늘리지 않는다) ·
/// 같은 계정 클라이언트의 링크 허가증은 허용 창 전에 거절(행 하나) · 같은 허가증을 **다른** `x` 로 = 진짜 재사용 → 거절·통로 닫기
#[test]
fn permit_device_one_row_text_only_env_channel_and_xid_retransmit() {
    let fake = Fake::start();
    let mut l = linked(&fake, "t3-xid", |_, _| {});
    l.bind(1);
    let (pid, cid, dpub) = (l.dev.hex(), l.cid.clone(), l.dev.key.public);
    let p1 = l.permit(&fake, &cid, &dpub, "connect", "reply", 1);
    let mut ph = Phone::connect_via(&mut l.pc, 1, &l.dev, Some("env"));
    let h = ph.call(&mut l.pc, "hello", json!({"name": "폰", "acct": ACCT, "caps": ["xid1", "permit1", "p2p1"], "permit": p1}));
    assert_eq!(h["ok"], true, "{h}");
    let caps = caps_of(&h);
    assert!(caps.contains(&"relay_text1".into()) && caps.contains(&"permit1".into()), "{caps:?}");
    assert_eq!(caps.contains(&"p2p1".into()), cfg!(feature = "p2p"), "로컬 env 묶음 ∧ ready.env ∧ 허가증 p2p=1 — 기능 켠 빌드만: {caps:?}");
    // 텍스트 전용(계정 기기 · via=env) — 첨부는 거절, 글은 된다
    let a = ph.call(&mut l.pc, "att", json!({"rid": "rid-t3-att-0001", "i": 0, "data": std_b64(&png())}));
    assert_eq!(a["err"], p2p::RELAY_ATT_BLOCKED, "{a}");
    assert_eq!(ph.call(&mut l.pc, "sessions", json!({}))["ok"], true);
    // 12분 갱신 → 응답을 잃고 같은 x 로 다시(직접 통로 → 중계 재전송) → 처음 성공. 다시 기록하지 않는다
    let conn = l.conn();
    assert_eq!((l.acct.status(&conn).phase.as_str(), l.pc.shared.net.lock().unwrap().env_hold), ("bound", None), "env 묶음 성립");
    let p2 = l.permit(&fake, &cid, &dpub, "connect", "reply", 1);
    assert_eq!(ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p2}), Some("t3-pr-1"))["ok"], true);
    let at = grants::load(&conn, &pid).unwrap().last_permit_ok_at;
    std::thread::sleep(Duration::from_millis(30));
    let again = ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p2}), Some("t3-pr-1"));
    assert_eq!(again["ok"], true, "같은 x 의 재전송은 jti 재사용이 아니다: {again}");
    assert_eq!(grants::load(&conn, &pid).unwrap().last_permit_ok_at, at, "최근성을 늘리지 않는다");
    assert_eq!(ph.call(&mut l.pc, "sessions", json!({}))["ok"], true, "통로가 살아 있다");
    let cached = l.pc.shared.net.lock().unwrap().xid.get(&pid, "t3-pr-1", "permit_refresh", &crate::relay::transport::XidCache::digest(&json!({"permit": p2}))).expect("기억");
    assert!(!cached.to_string().contains(&p2), "응답만 기억한다(허가증 원문 없음): {cached}");
    // cid 단일 행 — 같은 클라이언트의 링크 허가증(방법 A)은 허용 창 전에 거절, 다른 클라이언트는 통과
    let other = generate_keypair().unwrap();
    let check = l.pc.shared.permit_check();
    let same = approve::pair_origin(&conn, &json!({"permit": l.permit(&fake, &cid, &other.public, "link", "reply", 0)}), &other.public, &*check);
    assert_eq!(same.unwrap_err(), ("permit", grants::CID_TAKEN.to_string()));
    let fresh = approve::pair_origin(&conn, &json!({"permit": l.permit(&fake, &ulid(), &other.public, "link", "reply", 0)}), &other.public, &*check);
    assert!(fresh.unwrap().is_some(), "다른 계정 클라이언트는 허용 창으로");
    assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM relay_device WHERE cid = ?1", [&cid], |r| r.get(0)).unwrap(), 1);
    // 같은 허가증을 다른 x 로 = 진짜 재사용 → permit(replay) + 그 기기의 통로를 닫는다(보류는 아님 — R2)
    let replay = ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p2}), Some("t3-pr-2"));
    assert_eq!(replay["err"], "permit", "{replay}");
    assert!(replay["msg"].as_str().unwrap().starts_with("replay:"), "{replay}");
    assert!(closed(&mut l.pc, 1, Duration::from_secs(3)), "재확인 실패면 통로를 닫는다");
    assert!(!grants::load(&conn, &pid).unwrap().server_hold);
    l.finish();
}

/// xid(R18): `env_enroll` 은 응답(`{}`)만 기억 — 재전송이 확인 창을 다시 띄우거나 `busy` 가 되지 않고, 일회 코드는 남지 않는다.
/// `offer_bind` 는 응답에 비밀 `s` 가 있어 기억하지 않는다(같은 x 의 재전송은 새로 처리 — 같은 키 제안은 거절)
#[test]
fn xid_keeps_env_enroll_response_without_code_and_never_offer_bind() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    c.execute("UPDATE relay_device SET can_schedule = 1, kind = 'phone', kind_confirmed = 1, can_approve = 1 WHERE pid = ?1", [d.hex()]).unwrap();
    shared.set_identity_for_test(id.clone());
    let ev = capture(&shared);
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut s = open(&mut r, 1, &d);
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["xid1", "admin1"]}}))["ok"], true);
    let code = "ec-0123456789abcdef0123";
    for i in 0..2 {
        let v = rpc(&mut r, 1, &mut s, json!({"id": 2 + i, "m": "env_enroll", "x": "t3-en-1", "p": {"code": code}}));
        assert_eq!(v["ok"], true, "재전송 {i}: {v}");
    }
    assert_eq!(ev.lock().unwrap().iter().filter(|(n, _)| n == "relay-enroll").count(), 1, "확인 창은 한 번");
    let cached = shared.net.lock().unwrap().xid.get(&d.hex(), "t3-en-1", "env_enroll", &crate::relay::transport::XidCache::digest(&json!({"code": code}))).expect("기억");
    assert!(!cached.to_string().contains(code), "{cached}");
    // 다른 x 면 새 요청 — 확인 창이 이미 떠 있어 busy(기억이 아니라 규칙이 막는다)
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 9, "m": "env_enroll", "x": "t3-en-2", "p": {"code": code}}))["err"], "busy");
    let cpk = b64(&[7u8; 32]);
    let o = rpc(&mut r, 1, &mut s, json!({"id": 10, "m": "offer_bind", "x": "t3-ob-1", "p": {"cpk": cpk, "name": "n"}}));
    assert!(o["r"]["s"].is_string(), "{o}");
    assert!(shared.net.lock().unwrap().xid.get(&d.hex(), "t3-ob-1", "offer_bind", &crate::relay::transport::XidCache::digest(&json!({"cpk": cpk, "name": "n"}))).is_none(), "비밀이 든 응답은 기억하지 않는다");
    let o2 = rpc(&mut r, 1, &mut s, json!({"id": 11, "m": "offer_bind", "x": "t3-ob-1", "p": {"cpk": cpk, "name": "n"}}));
    assert_eq!(o2["err"], "rejected", "새로 처리 — 같은 키의 제안은 이미 있다: {o2}");
    assert!(o2["r"].get("s").is_none());
}

// ── 3. 서버 해제는 허가증 경로로 만든 행에도 ─────────────────────────────────────

/// claim(QR → 계정 기기, 실제 허가증 claim) · 방법 C(묶인 제안 + 실제 허가증 link)로 만든 행도 `note client_revoked{cid}` 에 곧바로
/// 보류(실효 보기만 · 예약 held · 열린 통로 닫기). 다른 계정 기기는 그대로
#[test]
fn revoke_note_holds_rows_made_through_permit_paths() {
    let fake = Fake::start();
    let (tx, rx) = mpsc::channel();
    let mut l = linked(&fake, "t3-revoke", move |c, id| {
        let q = add_dev(c, id, false);
        let d = add_dev(c, id, true);
        c.execute("UPDATE relay_device SET can_schedule = 1, kind = 'phone', kind_confirmed = 1, can_approve = 1 WHERE pid = ?1", [d.hex()]).unwrap();
        tx.send((q, d)).unwrap();
    });
    let (q, d) = rx.recv().unwrap();
    l.bind(0);
    let conn = l.conn();
    // (가) claim — QR 기기가 실제 허가증(claim)으로 계정 기기 전환을 청하고 PC 사람이 허용
    let cq = ulid();
    let mut qp = Phone::connect(&mut l.pc, 2, &q);
    assert_eq!(qp.call(&mut l.pc, "hello", json!({"acct": ACCT, "caps": ["xid1", "claim1"]}))["ok"], true);
    let pq = l.permit(&fake, &cq, &q.key.public, "claim", "reply", 0);
    let c = qp.call(&mut l.pc, "claim", json!({"permit": pq}));
    assert_eq!(c["ok"], true, "{c}");
    approve::decide_claim(&conn, &l.pc.shared, &q.hex(), true, Level::Reply, Some(Kind::Phone), Instant::now(), chrono::Utc::now()).unwrap();
    let g = grants::load(&conn, &q.hex()).unwrap();
    assert_eq!((g.origin, g.cid.as_deref()), (Origin::Account, Some(cq.as_str())));
    assert_eq!(qp.call(&mut l.pc, "sessions", json!({}))["ok"], true, "전환 뒤에도 통로는 열려 있다");
    // (나) 방법 C — 기기 관리 권한 기기의 묶인 제안 + 실제 허가증(link)
    let newk = generate_keypair().unwrap();
    approve::offer_bind(&conn, &l.pc.shared, &d.hex(), &json!({"cpk": b64(&newk.public), "name": "새 폰"}), Instant::now(), chrono::Utc::now()).unwrap();
    let offer = l.pc.shared.bound.lock().unwrap()[0].clone();
    let cn = ulid();
    let info = l.pc.shared.permit_check().check(&l.permit(&fake, &cn, &newk.public, "link", "reply", 0), approve::Purpose::Link, &newk.public, None).unwrap();
    let newpid = hex(&random::<16>());
    approve::admit_bound(&conn, &l.pc.shared, &offer, &newpid, &newk.public, &json!({"name": "새 폰"}), Some(&info), chrono::Utc::now()).unwrap();
    assert_eq!(grants::load(&conn, &newpid).unwrap().cid.as_deref(), Some(cn.as_str()));
    // (다) 서버 해제 → 곧바로 보류(그 cid 의 행)
    for (cid, pid) in [(cq.clone(), q.hex()), (cn.clone(), newpid.clone())] {
        l.pc.inject(&json!({"t": "note", "k": "client_revoked", "cid": cid}).to_string());
        assert!(wait_until(Duration::from_secs(3), || grants::load(&conn, &pid).is_some_and(|g| g.server_hold)), "{pid}: 보류");
        let g = grants::load(&conn, &pid).unwrap();
        assert_eq!(g.hold_reason.as_deref(), Some("client_revoked"));
        assert_eq!(grants::effective_level(&conn, &g), Level::View);
        assert!(grants::must_close(&conn, &g, chrono::Utc::now()));
        assert!(matches!(grants::fire_gate(&conn, &pid, chrono::Utc::now(), &grants::DbPermitClock), grants::FireGate::Hold("server_revoked", _)));
    }
    assert!(closed(&mut l.pc, 2, Duration::from_secs(3)), "claim 으로 계정 기기가 된 기기의 열린 통로도 닫힌다");
    assert!(!grants::load(&conn, &l.dev.hex()).unwrap().server_hold, "다른 계정 기기는 그대로");
    l.finish();
}

// ── 4. 자격증명 회전 중 크래시 → 다시 켬 ─────────────────────────────────────────

/// 첫 토큰을 받는 중 서버가 자격증명을 O→N 으로 바꿨는데 N 을 저장하기 직전에 꺼짐(토큰을 쓰지 않음 → v1 host) → 다시 켬(파일엔 O) →
/// 서버가 아직 안 쓴 같은 N 을 돌려줌(계열 폐기 없음) → 저장 → host env_auth → ready 로 env 묶음 → 실제 허가증으로 계정 기기 접속
#[test]
fn rotation_crash_then_restart_binds_env_and_accepts_permits() {
    let fake = Fake::start();
    let dir = tmpdir("t3-crash");
    let code = fake.env_code();
    let cid = ulid();
    let (dtx, drx) = mpsc::channel();
    let cid2 = cid.clone();
    let slot: Mutex<Option<(Arc<Account>, String)>> = Mutex::new(None);
    let mut pc = Pc::start_with(
        move |c, id| {
            seed_session(c);
            db::set_meta(c, p2p::SETTING_P2P, "1").unwrap();
            let d = add_dev(c, id, false);
            as_account_device(c, &d, &cid2);
            dtx.send(d).unwrap();
        },
        |_| {},
        |shared, db_path| {
            let conn = db::open(db_path).unwrap();
            let first = fake.account(&dir);
            shared.set_account(first.clone());
            first.enroll(shared, db_path, crate::relay::TEST_ENV, &code, None).expect("등록");
            let old = first.file().unwrap().cred;
            first.fail_next_save.store(true, Ordering::SeqCst);
            first.prepare_host_auth(shared, &conn);
            assert!(first.take_host_auth().is_none(), "새 값을 남기지 못하면 토큰을 쓰지 않는다(v1 host)");
            assert_eq!(account::load_file(&dir), Loaded::Ok(first.file().unwrap()), "파일은 옛 값 그대로");
            // 다시 켬(새 프로세스) — 파일의 옛 값으로
            let second = fake.account(&dir);
            assert_eq!(second.file().unwrap().cred, old);
            shared.set_account(second.clone());
            second.install(shared, &conn);
            second.prepare_host_auth(shared, &conn);
            shared.kick.store(false, Ordering::SeqCst);
            *slot.lock().unwrap() = Some((second, old));
        },
    );
    let dev = drx.recv().unwrap();
    let (acct, old) = slot.lock().unwrap().clone().unwrap();
    let file = acct.file().unwrap();
    assert_ne!(file.cred, old, "회전한 새 값");
    assert_eq!(fake.st.lock().unwrap().live_creds(), vec![file.cred.clone()], "저장한 값 = 서버의 지금 값(같은 N — 재사용 감지 없음)");
    assert_eq!(fake.st.lock().unwrap().log.iter().filter(|l| *l == "POST /v1/remote/env-token").count(), 2);
    let host: Value = serde_json::from_str(&pc.next(Duration::from_secs(5)).unwrap()).unwrap();
    assert!(host["env_auth"].is_string(), "{host}");
    pc.inject(&ready(&file.env_id, 1).to_string());
    let mut ph = Phone::connect_via(&mut pc, 1, &dev, Some("env"));
    let p = fake.permit(&fake.signer, &file.env_id, &pc.id.public, &cid, &dev.key.public, "connect", "reply", 1, 0);
    let h = ph.call(&mut pc, "hello", json!({"name": "폰", "acct": ACCT, "caps": ["xid1", "permit1", "p2p1"], "permit": p}));
    assert_eq!(h["ok"], true, "{h}");
    assert_eq!(caps_of(&h).contains(&"p2p1".into()), cfg!(feature = "p2p"));
    assert_eq!(pc.shared.net.lock().unwrap().env_hold, None, "env 묶음 성립");
    assert_eq!(acct.status(&db::open(&pc.db).unwrap()).phase, "bound");
    assert_eq!(pc.stop(), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 5. ready.env 대조 ─────────────────────────────────────────────────────────

/// 서버 `ready.env` 는 이 PC 의 로컬 환경 id(묶인 계정까지)와 **같을 때만** env 묶음 — 다르면·로컬 값이 없으면 묶이지 않고 이유를 남기며,
/// 직접 연결(caps p2p1·`p2p_*`)도 같은 판정으로 꺼진다
#[test]
fn ready_env_must_equal_local_env_and_records_reason() {
    let ok = Some(ENV_A);
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ENV_A, "p2p": 1}), ok), None);
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ENV_A, "env_err": null}), ok), None);
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ENV_B, "p2p": 1}), ok), Some("env_mismatch"));
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ENV_A}), None), Some("no_local_env"));
    assert_eq!(env_hold_of(&json!({"t": "ready", "room": "R"}), ok), Some("standalone"));
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ""}), ok), Some("standalone"));
    assert_eq!(env_hold_of(&json!({"t": "ready", "env": ENV_A, "env_err": "busy"}), ok), Some("server_err"));
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    bind_env(&c);
    db::set_meta(&c, p2p::SETTING_P2P, "1").unwrap();
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut direct = HashMap::new();
    let hold = || shared.net.lock().unwrap().env_hold;
    // 다른 env — 묶음 불성립(이유 기록) · caps 에 p2p1 없음 · p2p_* 는 p2p_off
    r.on_ready(&ready(ENV_B, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("env_mismatch"));
    assert!(!shared.net.lock().unwrap().server.direct_ok());
    assert!(!r.direct_enabled(&dev.hex()));
    let mut s = open(&mut r, 1, &dev);
    let hello = rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1", "xid1"]}}));
    assert!(!caps_of(&hello).contains(&"p2p1".into()), "{hello}");
    let offer = json!({"sid": "AAAAAAAAAAAAAAAAAAAAAA", "v": 1, "lan": false, "sdp": "v=0\r\na=fingerprint:sha-256 AA\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n"});
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "p2p_offer", "p": offer}))["err"], "p2p_off");
    // 같은 env — 묶임(직접 연결은 기능을 켠 빌드만)
    r.on_ready(&ready(ENV_A, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), None);
    assert_eq!(r.direct_enabled(&dev.hex()), cfg!(feature = "p2p"));
    // 로컬 환경 id 가 없으면(계정 연결을 지움) 서버가 env 를 말해도 묶지 않는다
    c.execute("DELETE FROM meta WHERE key = 'remote.env_id'", []).unwrap();
    r.on_ready(&ready(ENV_A, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("no_local_env"));
    assert!(!r.direct_enabled(&dev.hex()));
    // 환경 id 는 있는데 묶인 계정이 없음 — 같은 판정(로컬 env 묶음 = 환경 id ∧ 계정)
    bind_env(&c);
    c.execute("DELETE FROM meta WHERE key = ?1", [grants::BOUND_ACCT_META]).unwrap();
    r.on_ready(&ready(ENV_A, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("no_local_env"));
    // 서버 env_err · v1 ready
    bind_env(&c);
    r.on_ready(&json!({"t": "ready", "room": "R", "env": ENV_A, "env_err": "suspended", "p2p": 1}), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("server_err"));
    r.on_ready(&json!({"t": "ready", "room": "R"}), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("standalone"));
    assert_eq!(shared.net.lock().unwrap().stats.built(), 0, "PeerConnection 0");
}

/// 계정 PC(실제 계정 연결): host 에 env_auth 를 싣지 못한 연결(v1 host)에 서버가 env 를 알려도 묶지 않는다 · env host 인데 다른 env 면
/// 계정 단계 auth · 맞으면 bound · 계정 연결이 바뀌면(다른 환경으로 다시 등록) 다시 붙기 전에도 옛 묶음을 내린다
#[test]
fn account_pc_lowers_binding_for_v1_host_mismatch_and_relink() {
    let fake = Fake::start();
    let dir = tmpdir("t3-v1host");
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    db::set_meta(&conn, p2p::SETTING_P2P, "1").unwrap();
    let kp = generate_keypair().unwrap();
    let mut id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
    let dev = add_dev(&conn, &mut id, true);
    let shared = Shared::new();
    shared.set_identity_for_test(id.clone());
    let a = fake.account(&dir);
    shared.set_account(a.clone());
    a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = a.file().unwrap().env_id;
    let h = hooks();
    let mut r = runner(&shared, &conn, &h, &id);
    let mut direct = HashMap::new();
    let hold = || shared.net.lock().unwrap().env_hold;
    // (가) 토큰을 못 받아 v1 host 로 붙음 — 서버가 이 PC 의 env 를 알려도 묶지 않는다
    fake.st.lock().unwrap().force.insert("env-token", (503, json!({"error": {"code": "UNAVAILABLE"}}), None));
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_none());
    r.on_ready(&ready(&env, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("v1_host"));
    assert!(!shared.net.lock().unwrap().server.env_bound && !r.direct_enabled(&dev.hex()));
    // (나) env host 인데 다른 env — 묶지 않음 · 계정 단계 auth
    fake.st.lock().unwrap().force.clear();
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_some());
    r.on_ready(&ready(ENV_B, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), Some("env_mismatch"));
    assert_eq!(a.status(&conn).phase, "auth");
    // (다) 맞는 env — 묶임
    r.on_ready(&ready(&env, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), None);
    assert_eq!(a.status(&conn).phase, "bound");
    assert!(shared.net.lock().unwrap().server.env_bound);
    assert_eq!(r.direct_enabled(&dev.hex()), cfg!(feature = "p2p"));
    // (라) 같은 PC 를 다른 환경으로 다시 등록 — 연결된 채로는 거절, [연결 끊기] 뒤에만. 끊는 순간 옛 env 묶음을 내리고
    // 새 등록 뒤에도 새 ready 전까지 직접 연결이 켜지지 않는다
    assert!(a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).is_err(), "연결된 채로 다시 등록하지 않는다");
    assert_eq!(a.file().unwrap().env_id, env);
    a.unlink(&shared, &conn);
    assert_eq!(hold(), Some("env_changed"));
    a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env2 = a.file().unwrap().env_id;
    assert_ne!(env2, env);
    assert_eq!(hold(), Some("env_changed"));
    assert!(!shared.net.lock().unwrap().server.env_bound && !r.direct_enabled(&dev.hex()));
    // 다시 붙어 새 env 로 묶임
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_some());
    r.on_ready(&ready(&env2, 1), &mut NullSink, &mut direct).unwrap();
    assert_eq!(hold(), None);
    assert_eq!(r.direct_enabled(&dev.hex()), cfg!(feature = "p2p"));
    // (마) 끊기 — 로컬 값이 사라지고 묶음도 내린다
    a.unlink(&shared, &conn);
    assert_eq!(hold(), Some("env_changed"));
    assert!(!p2p::local_env_bound(&conn) && !r.direct_enabled(&dev.hex()));
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 6. 허가증 16분 닫기 · 12분 갱신 ──────────────────────────────────────────────

/// 계정 기기 통로(실제 허가증): 마지막 확인 13분·15분 40초 전이면 열려 있고 직접 통로도 유지 가능 · 12분 갱신(`permit_refresh`)으로
/// 최근성이 지금으로 · 16분을 넘기면 PC 가 그 기기의 통로를 닫고(1초마다 재확인) 직접 통로도 열 수 없다 · 다시 붙으려면 새 허가증
#[test]
fn permit_16min_close_and_12min_refresh_with_real_permits() {
    let fake = Fake::start();
    let mut l = linked(&fake, "t3-16min", |_, _| {});
    l.bind(1);
    let (pid, cid, dpub) = (l.dev.hex(), l.cid.clone(), l.dev.key.public);
    let conn = l.conn();
    let (pa, pb, pc3) = (l.permit(&fake, &cid, &dpub, "connect", "reply", 1), l.permit(&fake, &cid, &dpub, "connect", "reply", 1), l.permit(&fake, &cid, &dpub, "connect", "reply", 1));
    let mut ph = Phone::connect_via(&mut l.pc, 1, &l.dev, Some("env"));
    let h = ph.call(&mut l.pc, "hello", json!({"name": "폰", "acct": ACCT, "caps": ["xid1", "permit1"], "permit": pa}));
    assert_eq!(h["ok"], true, "{h}");
    let set_age = |secs: i64| {
        conn.execute("UPDATE relay_device SET last_permit_ok_at = ?2 WHERE pid = ?1", params![pid, ago(secs)]).unwrap();
    };
    let gate = p2p::GrantGate;
    set_age(13 * 60);
    std::thread::sleep(Duration::from_millis(1300));
    assert_eq!(ph.call(&mut l.pc, "sessions", json!({}))["ok"], true, "13분 — 열려 있다");
    assert!(gate.direct_fresh(&conn, &pid));
    // 12분 갱신 — 새 허가증으로 최근성이 지금으로
    let r = ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": pb}), Some("t3-16-1"));
    assert_eq!(r["ok"], true, "{r}");
    let at = time::parse(&grants::load(&conn, &pid).unwrap().last_permit_ok_at.unwrap()).unwrap();
    assert!((chrono::Utc::now() - at).num_seconds() < 5, "갱신으로 최근성이 지금");
    set_age(16 * 60 - 20);
    std::thread::sleep(Duration::from_millis(1300));
    assert_eq!(ph.call(&mut l.pc, "sessions", json!({}))["ok"], true, "16분 직전 — 아직 열려 있다");
    assert!(gate.direct_fresh(&conn, &pid));
    // 16분을 넘김 — PC 가 닫는다
    set_age(16 * 60 + 5);
    assert!(closed(&mut l.pc, 1, Duration::from_secs(4)), "16분 초과면 통로를 닫는다");
    assert!(!gate.direct_fresh(&conn, &pid), "직접 통로도 열 수 없다");
    assert!(!grants::load(&conn, &pid).unwrap().server_hold, "보류는 아니다(새 허가증이면 다시 붙는다)");
    // 다시 붙으려면 새 허가증 — 없으면 거절, 있으면 통과
    let mut p2 = Phone::connect_via(&mut l.pc, 2, &l.dev, Some("env"));
    assert_eq!(p2.call(&mut l.pc, "hello", json!({"acct": ACCT, "caps": ["xid1"]}))["err"], "permit");
    let mut p3 = Phone::connect_via(&mut l.pc, 3, &l.dev, Some("env"));
    let h3 = p3.call(&mut l.pc, "hello", json!({"acct": ACCT, "caps": ["xid1"], "permit": pc3}));
    assert_eq!(h3["ok"], true, "{h3}");
    l.finish();
}

// ── 7. 계정 PC 판정 한 곳 ───────────────────────────────────────────────────────

/// caps 의 계정 PC 판정(permit1·claim1·offer2)은 직접 연결의 env 묶음 PC 쪽 조건(`p2p::local_env_bound` — 환경 id ∧ 묶인 계정)과 같다
#[test]
fn account_caps_use_the_local_env_binding() {
    let c = grants::tests::mem();
    grants::tests::put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
    let names = |c: &Connection| account_caps(c, "q").names();
    db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
    assert!(p2p::local_env_bound(&c));
    assert_eq!(names(&c), vec!["permit1", "claim1"]);
    c.execute("DELETE FROM meta WHERE key = ?1", [grants::BOUND_ACCT_META]).unwrap();
    assert!(!p2p::local_env_bound(&c));
    assert!(names(&c).is_empty(), "환경 id 만 있고 묶인 계정이 없으면 계정 PC 가 아니다");
    db::set_meta(&c, grants::BOUND_ACCT_META, ACCT).unwrap();
    db::set_meta(&c, "remote.env_id", "not-a-ulid").unwrap();
    assert!(!p2p::local_env_bound(&c) && names(&c).is_empty(), "형식이 틀린 환경 id");
}
