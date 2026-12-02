//! 계정 연결·허가증 — 독립 보안 리뷰 지적의 회귀 시험(번호 = 리뷰 번호). 실제 Ed25519 허가증·가짜 코노티 서버로 확인한다(빌드 기능 `p2p` 켬·끔 모두).
//!
//! 1. 이미 계정에 연결된 PC 는 폰 경유 등록·등록 함수·브라우저 길 모두 거절(`already_linked`) — 계정 전환은 [연결 끊기] 뒤에만
//! 4. 허가증 payload 상한은 하나(768B 통과 · 769B 거절) — 전체 글자 상한은 거기서 도출
//! 5. xid 기억 키에 요청 본문 digest — 같은 `x` 라도 다른 허가증은 새로 검증(쓰레기·낮춘 상한이 검증 없이 성공하지 않는다)
//! 3. 잠자기(Instant 가 멈춤) 뒤 만료된 토큰을 보내지 않는다 · 틱 사이 잠자기 감지 · `env_err=auth` 면 폰 대수와 무관하게 곧바로 다시 묶기(백오프·한도)
//! 6. PC 시계가 앞·뒤로 튀어도 같은 허가증이 다시 통과하지 않는다(jti 는 벽시계·잠자기 포함 시계 둘 다 지나야 잊는다)
//! 7. (a) 자격증명 회전은 잠금 파일(600)로 프로세스 사이에서도 한 쪽만 · 잠금 안에서 디스크를 다시 읽는다 · (e) 연결 주소에 PC 이름을 싣지 않는다
//! M6·M11. 공개키가 없으면 서명이 맞아도 `kid` · 허가증 `p2p` 비트는 기기 행·직접 연결 판정까지 간다

use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::Mutex;

use super::account_tests::{capture, tmpdir, ulid, Fake};
use super::net_tests::{Phone, ACCT};
use super::permit_link_tests::linked;
use super::*;
use crate::relay::account::{self, Loaded};
use crate::relay::approve::{PermitCheck, Purpose};
use crate::relay::clock::{Clock, FakeClock};
use crate::relay::grants::Level;
use crate::relay::p2p::DeviceGate;
use crate::relay::permit::{self, b64url, epk_of, Check, KeyRing, PermitCtx, Reject, TestSigner, Verifier};
use crate::relay::{crypto, remote_text};

const OTHER_ACCT: &str = "fedcba9876543210";

/// 계정 연결 시험용 PC(데이터 폴더 · DB · 시험 신원)
struct Box1 {
    dir: PathBuf,
    db_path: PathBuf,
    conn: Connection,
    shared: Arc<Shared>,
}

fn pc_box(tag: &str) -> Box1 {
    let dir = tmpdir(tag);
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    Box1 { dir, db_path, conn, shared }
}

// ── 1. 이미 연결된 PC 의 계정 바꿔치기 ─────────────────────────────────────────────

/// 탐침: 계정 A 에 연결된 PC 에 기기 관리 권한 기기가 계정 B 의 등록 코드를 넘기면 확인 창 하나로 조용히 B 로 바뀌었고
/// (acct 0123…→fedc…) A 의 환경은 서버에서 해제되지 않았다(unlink 0번). 이제: 폰 경유·등록 함수·브라우저 길 모두 `already_linked` 로 거절하고
/// 서버에 등록을 시도하지도 않는다. [연결 끊기](서버에 환경 해제) 뒤에만 다른 계정으로 연결된다
#[test]
fn linked_pc_refuses_account_switch_until_unlinked() {
    let fake = Fake::start();
    let b = pc_box("t4-switch");
    let ev = capture(&b.shared);
    grants::tests::put(&b.conn, "d", "qr", (1, 1, 1), "phone", 1);
    b.conn.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    let a = fake.account(&b.dir);
    b.shared.set_account(a.clone());
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let first = a.file().unwrap();
    assert_eq!(first.acct, ACCT);
    // 이제 서버는 계정 B 로 등록해 준다(B 의 등록 코드)
    fake.st.lock().unwrap().acct = OTHER_ACCT.into();
    let mark = fake.st.lock().unwrap().log.len();
    // (가) 폰 경유(rpc env_enroll) — 확인 창을 띄우지 않고 거절
    let e = approve::env_enroll(&b.conn, &b.shared, "d", &json!({"code": fake.env_code()}), Instant::now()).unwrap_err();
    assert_eq!(e.0, "already_linked", "{e:?}");
    assert!(!ev.lock().unwrap().iter().any(|(n, _)| n == "relay-enroll"), "확인 창을 띄우지 않는다");
    // (나) 연결 전에 떠 있던 확인 창을 연결 뒤에 허용해도 — 등록 함수가 거절
    *b.shared.enroll.lock().unwrap() = Some(approve::PendingEnroll { code: fake.env_code(), by: "d".into(), by_name: "d".into(), requested: Instant::now() });
    assert!(a.decide_enroll(&b.shared, &b.db_path, true).is_err());
    // (다) 등록 함수 직접
    assert!(a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).is_err());
    // (라) 브라우저 길 — 브라우저를 열지도 않는다(열면 곧바로 취소해 시험이 5분 기다리지 않게)
    let opened = AtomicBool::new(false);
    let a2 = a.clone();
    let r = a.link_with_browser(&b.shared, &b.db_path, &|_| {
        opened.store(true, Ordering::SeqCst);
        a2.cancel_link();
        Ok(())
    });
    assert!(r.is_err() && !opened.load(Ordering::SeqCst), "브라우저를 열지 않는다");
    // 계정·환경·파일 그대로 · 서버에 등록 시도 0
    assert_eq!(a.file().unwrap(), first);
    assert_eq!(account::load_file(&b.dir), Loaded::Ok(first.clone()));
    assert_eq!(grants::bound_acct(&b.conn).as_deref(), Some(ACCT));
    assert_eq!(approve::account_env(&b.conn).as_deref(), Some(first.env_id.as_str()));
    let log = fake.st.lock().unwrap().log[mark..].to_vec();
    assert!(!log.iter().any(|l| l.contains("/envs/challenge") || l.contains("/envs/enroll")), "서버에 등록을 시도하지 않는다: {log:?}");
    // (마) [연결 끊기] — 서버에 환경 해제(best-effort) + 로컬 정리 → 그 뒤에만 다른 계정으로
    assert_eq!(a.status(&b.conn).last_error.map(|e| e.code), Some("ALREADY_LINKED".to_string()), "끊기 전엔 거절 사유가 남는다");
    assert_eq!(a.unlink(&b.shared, &b.conn), remote_text::UNLINKED_OK);
    assert!(a.status(&b.conn).last_error.is_none(), "끊기(forget)는 지운 연결의 지난 오류를 남기지 않는다");
    assert!(fake.st.lock().unwrap().log.iter().any(|l| l == &format!("POST /v1/remote/envs/{}/unlink", first.env_id)));
    assert_eq!(fake.st.lock().unwrap().envs[&first.env_id].1, "removed", "옛 환경은 서버에서 해제");
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    assert_eq!(a.file().unwrap().acct, OTHER_ACCT);
    assert_eq!(grants::bound_acct(&b.conn).as_deref(), Some(OTHER_ACCT));
    let _ = std::fs::remove_dir_all(&b.dir);
}

// ── 4. payload 상한 ───────────────────────────────────────────────────────────

const ENV_ID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D";
const CID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4E";
const IAT: i64 = 1_800_000_000;

fn pctx() -> PermitCtx {
    PermitCtx { env_id: ENV_ID.into(), env_pub: [0x11; 32], acct: ACCT.into() }
}

fn base_payload(jti: [u8; 16], pur: &str, p2p: u8) -> serde_json::Map<String, Value> {
    json!({
        "v": 1, "kid": "t1", "jti": b64url(&jti), "iat": IAT, "exp": IAT + 60, "acct": ACCT, "env": ENV_ID,
        "epk": b64url(&epk_of(&[0x11; 32])), "cid": CID, "cpk": b64url(&[0x22; 32]), "pur": pur, "cap": "reply", "p2p": p2p
    })
    .as_object()
    .unwrap()
    .clone()
}

/// 모르는 필드 `pad` 로 payload 를 정확히 `n` 바이트로
fn payload_of_size(n: usize, jti: [u8; 16]) -> Vec<u8> {
    let mut m = base_payload(jti, "connect", 1);
    m.insert("pad".into(), json!(""));
    let empty = Value::Object(m.clone()).to_string().len();
    assert!(n >= empty, "{n} < {empty}");
    m.insert("pad".into(), json!("x".repeat(n - empty)));
    let out = Value::Object(m).to_string().into_bytes();
    assert_eq!(out.len(), n);
    out
}

fn verifier_at(s: &TestSigner, wall: Arc<AtomicI64>) -> Verifier {
    Verifier::new(KeyRing::new(vec![(s.kid.clone(), s.public())]), pctx()).with_clock(move || wall.load(Ordering::SeqCst))
}

fn connect_check(v: &Verifier, raw: &str) -> Result<permit::Permit, Reject> {
    v.verify(raw, &Check { purpose: Purpose::Connect, remote_static: &[0x22; 32], device_cid: Some(CID), device_permit_acct: None })
}

/// 전체 1,024자 상한 때문에 payload 는 699B 까지만 닿았다(768B 상한은 죽은 규칙). 상한은 payload 768B 하나 — 768 통과·769 거절
#[test]
fn payload_limit_is_exactly_768_bytes() {
    let s = TestSigner::labeled("t1", "t4-768");
    let v = verifier_at(&s, Arc::new(AtomicI64::new(IAT + 10)));
    let ok = s.sign_bytes(&payload_of_size(768, [1; 16]));
    assert!(connect_check(&v, &ok).is_ok(), "768B payload 는 통과해야 한다(전체 {}자)", ok.len());
    let over = s.sign_bytes(&payload_of_size(769, [2; 16]));
    assert_eq!(connect_check(&v, &over), Err(Reject::Format), "769B");
    // 699B·700B(옛 실제 경계)도 통과
    for n in [699, 700] {
        let p = s.sign_bytes(&payload_of_size(n, [n as u8; 16]));
        assert!(connect_check(&v, &p).is_ok(), "{n}B");
    }
}

// ── 5. xid 기억 키 = (기기, x, 메서드, 요청 본문 digest) ─────────────────────────────

/// `permit_refresh` 의 xid 기억 키에 요청 내용이 없어, 같은 `x` 면 쓰레기 허가증·상한을 낮춘 허가증도 검증 없이 `{}` 였다
/// (재현: last_permit_cap 이 manage 로 남음). 이제 같은 `x`·**같은 허가증**만 처음 성공을 돌려주고, 다른 허가증은 새로 검증한다
#[test]
fn xid_same_x_different_permit_is_verified_again() {
    let fake = Fake::start();
    let mut l = linked(&fake, "t4-xid", |_, _| {});
    l.bind(1);
    let (pid, cid, dpub) = (l.dev.hex(), l.cid.clone(), l.dev.key.public);
    let conn = l.conn();
    let mut ph = Phone::connect_via(&mut l.pc, 1, &l.dev, Some("env"));
    let p1 = l.permit(&fake, &cid, &dpub, "connect", "reply", 1);
    assert_eq!(ph.call(&mut l.pc, "hello", json!({"acct": ACCT, "caps": ["xid1", "permit1"], "permit": p1}))["ok"], true);
    let cap = || grants::load(&conn, &pid).unwrap().last_permit_cap;
    let p_manage = l.permit(&fake, &cid, &dpub, "connect", "manage", 1);
    assert_eq!(ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p_manage}), Some("t4-x"))["ok"], true);
    assert_eq!(cap(), Some(Level::Manage));
    // 같은 x · 같은 허가증 = 재전송 → 처음 성공(jti 재사용으로 닫지 않는다)
    assert_eq!(ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p_manage}), Some("t4-x"))["ok"], true);
    // 같은 x · 상한을 낮춘 새 허가증 → 새로 검증해 기록(낮추기가 묻히지 않는다)
    let p_view = l.permit(&fake, &cid, &dpub, "connect", "view", 1);
    assert_eq!(ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": p_view}), Some("t4-x"))["ok"], true);
    assert_eq!(cap(), Some(Level::View), "같은 x 라도 다른 허가증은 새로 검증·기록한다");
    // 같은 x · 쓰레기 → 검증 실패(permit) + 그 기기 통로 닫기
    let junk = ph.call_x(&mut l.pc, "permit_refresh", json!({"permit": "junk"}), Some("t4-x"));
    assert_eq!(junk["err"], "permit", "{junk}");
    assert!(super::permit_link_tests::closed(&mut l.pc, 1, Duration::from_secs(3)), "재확인 실패면 통로를 닫는다");
    assert_eq!(cap(), Some(Level::View));
    l.finish();
}

// ── 6. 시계 점프와 jti ──────────────────────────────────────────────────────────

/// jti 를 잊는 때를 벽시계로만 재서, PC 시계가 앞으로 튀고 다음 `ready.now` 가 오프셋을 다시 맞추면 같은 허가증이
/// 다시 통과했다. 이제 벽시계와 잠자기 포함 단조 시계가 **둘 다** 지났을 때만 잊는다
#[test]
fn same_permit_does_not_pass_again_after_forward_clock_jump() {
    let s = TestSigner::labeled("t1", "t4-jump");
    let wall = Arc::new(AtomicI64::new(IAT + 10));
    let v = verifier_at(&s, wall.clone());
    v.observe_server_time(Some(0));
    let mut m = base_payload([9; 16], "connect", 1);
    m.insert("x".into(), json!(1));
    let p = s.sign_bytes(Value::Object(m).to_string().as_bytes());
    assert!(connect_check(&v, &p).is_ok());
    assert_eq!(connect_check(&v, &p), Err(Reject::Replay));
    // PC 시계가 한 시간 앞으로 — 다음 ready 가 오프셋 −3600 을 알려 서버 시각으로는 아직 창 안
    wall.fetch_add(3600, Ordering::SeqCst);
    v.observe_server_time(Some(-3600));
    assert_eq!(connect_check(&v, &p), Err(Reject::Replay), "시계가 튀어도 같은 허가증은 다시 통과하지 않는다");
}

// ── 7(a). 다른 인스턴스의 회전 ──────────────────────────────────────────────────

/// 자격증명 회전 잠금이 프로세스 안에만 있어, 같은 데이터 폴더를 쓰는 다른 인스턴스(다른 빌드)가 메모리의 옛 값을 보내면
/// 서버가 재사용으로 보고 계열 전체를 폐기했다. 이제 파일 잠금 안에서 디스크의 지금 값을 다시 읽고 회전한다
#[test]
fn second_instance_rotates_from_the_value_on_disk() {
    let fake = Fake::start();
    let b = pc_box("t4-two");
    let a1 = fake.account(&b.dir);
    a1.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    // 같은 데이터 폴더의 두 번째 인스턴스(메모리엔 등록 때 값 O)
    let a2 = fake.account(&b.dir);
    let shared2 = Shared::new();
    shared2.set_identity_for_test(b.shared.identity().unwrap());
    a1.env_token(&b.shared, &b.conn).unwrap(); // O → N
    a1.clear_token_for_test();
    a1.env_token(&b.shared, &b.conn).unwrap(); // N → N2 (N 사용됨)
    let t = a2.env_token(&shared2, &b.conn);
    assert!(t.is_ok(), "두 번째 인스턴스는 디스크의 N2 로 회전해야 한다: {:?}", t.err());
    a1.clear_token_for_test();
    assert!(a1.env_token(&b.shared, &b.conn).is_ok(), "첫 인스턴스도 계속 — 계열 폐기 없음");
    let disk = match account::load_file(&b.dir) {
        Loaded::Ok(f) => f.cred,
        other => panic!("{other:?}"),
    };
    assert_eq!(fake.st.lock().unwrap().live_creds(), vec![disk]);
    let _ = std::fs::remove_dir_all(&b.dir);
}

// ── 7(e). 연결 주소 ─────────────────────────────────────────────────────────────

/// 브라우저로 여는 연결 주소(쿼리 — 브라우저 기록·웹 서버 접근 기록에 남는다)에 PC 이름(`nm`)이 실렸다.
/// 이름은 등록 요청 본문(POST)으로만 보낸다
#[test]
fn link_url_carries_no_pc_name() {
    let fake = Fake::start();
    let b = pc_box("t4-url");
    let a = fake.account(&b.dir);
    let seen = Mutex::new(String::new());
    let a2 = a.clone();
    let _ = a.link_with_browser(&b.shared, &b.db_path, &|u| {
        *seen.lock().unwrap() = u.to_string();
        a2.cancel_link();
        Ok(())
    });
    let url = seen.lock().unwrap().clone();
    assert!(url.contains("/app/desktop-link?") && url.contains("&pf="), "주소를 열었다");
    assert!(!url.contains("nm="), "연결 주소에 이름 인자가 없다");
    let name = crate::relay::client::desktop_name();
    let enc: String = name.bytes().map(|c| if c.is_ascii_alphanumeric() { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
    assert!(!url.contains(&enc) || name.len() < 3, "연결 주소에 PC 이름이 없다");
    let _ = std::fs::remove_dir_all(&b.dir);
}

// ── M6·M11 — 변이 시험이 놓친 것 ────────────────────────────────────────────────

/// M6: 공개키가 비면(고정 키 없는 판·빈 키 항목·다른 kid 만) 서명이 맞아도 `kid` 로 거절 — "키가 없으면 검사를 건너뛰는" 변이를 잡는다
#[test]
fn missing_public_key_always_rejects_with_kid() {
    let s = TestSigner::labeled("t1", "t4-m6");
    let p = s.sign_bytes(Value::Object(base_payload([6; 16], "connect", 1)).to_string().as_bytes());
    let wall = Arc::new(AtomicI64::new(IAT + 10));
    let w = wall.clone();
    let empty = Verifier::new(KeyRing::new(vec![]), pctx()).with_clock(move || w.load(Ordering::SeqCst));
    assert_eq!(connect_check(&empty, &p), Err(Reject::Kid), "고정 키 없음");
    for purpose in [Purpose::Link, Purpose::Claim] {
        assert_eq!(empty.check(&p, purpose, &[0x22; 32], None).unwrap_err().split(':').next(), Some("kid"), "{purpose:?}");
    }
    let w = wall.clone();
    let other = Verifier::new(KeyRing::new(vec![("t2".into(), s.public())]), pctx()).with_clock(move || w.load(Ordering::SeqCst));
    assert_eq!(connect_check(&other, &p), Err(Reject::Kid), "같은 공개키라도 다른 kid 자리");
    // 빈 키·짧은 키 항목은 키가 아니다(빌드 목록·개발 서버 파일)
    for list in ["t1:", "t1: ", "t1:AA", ":", ""] {
        assert!(KeyRing::parse_list(list).is_empty(), "{list:?}");
    }
    let dir = tmpdir("t4-m6");
    let f = dir.join(permit::DEV_KEY_FILE);
    std::fs::write(&f, json!({"dev": [{"kid": "t1", "key": ""}, {"kid": "", "key": b64url(&s.public())}]}).to_string()).unwrap();
    assert!(KeyRing::dev_file_keys(&f).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    // 이 시험 빌드의 운영 자리는 비어 있다 — 그 고리로 만든 실제 검증기도 kid
    if option_env!("AI_INBOX_PERMIT_KEYS_PROD").is_none() {
        let w = wall.clone();
        let prod = Verifier::new(KeyRing::for_server("prod"), pctx()).with_clock(move || w.load(Ordering::SeqCst));
        assert_eq!(connect_check(&prod, &p), Err(Reject::Kid));
    }
}

/// M11: 허가증 `p2p` 비트를 무시하는 변이를 잡는다 — 검증 결과 → 기기 행(`last_permit_p2p`) → 직접 연결 판정까지, 접속·갱신·새 기기(link) 모두
#[test]
fn permit_p2p_bit_reaches_device_row_and_direct_gate() {
    let fake = Fake::start();
    let mut l = linked(&fake, "t4-m11", |_, _| {});
    l.bind(1);
    let (pid, cid, dpub) = (l.dev.hex(), l.cid.clone(), l.dev.key.public);
    let conn = l.conn();
    let p2p_of = || grants::load(&conn, &pid).unwrap().last_permit_p2p;
    let gate = p2p::GrantGate;
    let mut ph = Phone::connect_via(&mut l.pc, 1, &l.dev, Some("env"));
    // 접속 허가증 p2p=0 → 기기 행 0 · 직접 연결 꺼짐
    let (q0, q1, q2) = (l.permit(&fake, &cid, &dpub, "connect", "reply", 0), l.permit(&fake, &cid, &dpub, "connect", "reply", 1), l.permit(&fake, &cid, &dpub, "connect", "reply", 0));
    let h = ph.call(&mut l.pc, "hello", json!({"acct": ACCT, "caps": ["xid1", "permit1", "p2p1"], "permit": q0}));
    assert_eq!(h["ok"], true, "{h}");
    assert_eq!(p2p_of(), Some(false));
    assert!(!gate.permit_p2p(&conn, &pid));
    assert!(!h["r"]["caps"].as_array().unwrap().iter().any(|c| c == "p2p1"), "p2p=0 이면 p2p1 을 알리지 않는다: {h}");
    // 갱신 p2p=1 → 1 · 다시 0 → 0
    assert_eq!(ph.call(&mut l.pc, "permit_refresh", json!({"permit": q1}))["ok"], true);
    assert_eq!(p2p_of(), Some(true));
    assert!(gate.permit_p2p(&conn, &pid));
    assert_eq!(ph.call(&mut l.pc, "permit_refresh", json!({"permit": q2}))["ok"], true);
    assert_eq!(p2p_of(), Some(false), "갱신 허가증의 p2p=0 이 기기 행에 남는다");
    assert!(!gate.permit_p2p(&conn, &pid) && !p2p::p2p_enabled(&conn, true, &gate, &pid));
    // 새 기기(link) 허가증 — 검증 결과에 p2p 비트가 그대로
    let other = crypto::generate_keypair().unwrap();
    let check = l.pc.shared.permit_check();
    for bit in [0u8, 1] {
        let info = approve::pair_origin(&conn, &json!({"permit": l.permit(&fake, &ulid(), &other.public, "link", "reply", bit)}), &other.public, &*check).unwrap().unwrap();
        assert_eq!(info.p2p, bit == 1);
    }
    l.finish();
}

// ── 3. 잠자기 · env_err=auth ───────────────────────────────────────────────────

fn token_calls(fake: &Fake) -> usize {
    fake.st.lock().unwrap().log.iter().filter(|l| *l == "POST /v1/remote/env-token").count()
}

/// 토큰 재사용 판정이 `Instant`(macOS 는 잠자기 동안 멈춤)라 노트북을 덮었다 열면 서버에서 이미 만료된 토큰을 보냈다.
/// 이제 잠자기를 포함한 시계로 재고, 잠잤으면(짧아도) 쓰기 전에 새로 받는다 · 벽시계가 뒤로 가도 8분이면 새로 · 틱 사이 잠자기 감지 ·
/// 상태 조회 기억(60초)도 잠자기를 센다
#[test]
fn token_is_refreshed_after_sleep_measured_with_sleep_inclusive_clock() {
    let fake = Fake::start();
    let b = pc_box("t4-sleep");
    let a = fake.account(&b.dir);
    let clock = FakeClock::new(chrono::Utc::now().timestamp_millis());
    *a.test_clock.lock().unwrap() = Some(clock.clone() as Arc<dyn Clock>);
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let tok = || a.env_token(&b.shared, &b.conn).unwrap();
    let t1 = tok();
    assert_eq!(token_calls(&fake), 1);
    // 깨어 있는 7분 — 다시 쓴다(회전 없음)
    clock.run(7 * 60_000);
    assert_eq!(tok(), t1);
    assert_eq!(token_calls(&fake), 1);
    // 노트북을 2시간 덮음 — Instant 로는 아직 7분이지만 서버에선 이미 만료
    clock.sleep(2 * 3_600_000);
    let t2 = tok();
    assert_ne!(t2, t1, "잠자기 뒤에는 만료된 토큰을 보내지 않는다");
    assert_eq!(token_calls(&fake), 2);
    // 짧은 잠자기(1분) — 합쳐 2분이라 8분 안이지만, 잠잤으면 쓰기 전에 새로 받는다
    clock.run(60_000);
    clock.sleep(60_000);
    let t3 = tok();
    assert_ne!(t3, t2);
    assert_eq!(token_calls(&fake), 3);
    // 벽시계가 한 시간 뒤로 가도 단조 시계로 8분이 지나면 새로
    clock.jump_wall(-3_600_000);
    clock.run(8 * 60_000 + 1000);
    let t4 = tok();
    assert_ne!(t4, t3);
    assert_eq!(token_calls(&fake), 4);
    // 틱 사이 잠자기 감지 — 받아 둔 토큰을 버린다(다음에 쓰기 전에 새로)
    assert!(!a.rebind_due(0));
    assert_eq!(a.token_for_test(), Some(t4.clone()));
    clock.sleep(5 * 60_000);
    a.rebind_due(0);
    assert_eq!(a.token_for_test(), None, "잠자기를 감지하면 토큰을 버린다");
    // 상태 조회의 active 기억(60초)도 잠자기를 센다 — 잠잔 뒤에는 다시 묻는다
    let cid = ulid();
    grants::tests::put(&b.conn, "p1", "account", (1, 0, 0), "phone", 1);
    b.conn.execute("UPDATE relay_device SET cid = ?1 WHERE pid = 'p1'", [&cid]).unwrap();
    fake.st.lock().unwrap().clients.insert(cid.clone(), "active".into());
    b.shared.status.lock().unwrap().state = "online".into();
    a.set_phase_for_test("bound");
    let lookups = || fake.st.lock().unwrap().log.iter().filter(|l| l.contains("/clients/")).count();
    assert!(!a.lookup_hold(&b.shared, &b.conn, "p1"));
    assert_eq!(lookups(), 1);
    clock.run(30_000);
    a.lookup_hold(&b.shared, &b.conn, "p1");
    assert_eq!(lookups(), 1, "60초 안 — 다시 묻지 않는다");
    clock.sleep(3_600_000);
    a.lookup_hold(&b.shared, &b.conn, "p1");
    assert_eq!(lookups(), 2, "잠잔 뒤 — 깨어 있는 시간이 30초여도 다시 묻는다");
    let _ = std::fs::remove_dir_all(&b.dir);
}

/// `env_err=auth` 를 받으면 예전엔 폰이 0대일 때만 10분 뒤 다시 묶었다. 이제 폰 대수와 무관하게 곧바로 한 번,
/// 연달아 실패하면 30초·2분 뒤, 3번까지 — 그 뒤로는 10분 규칙(폰 0대). 묶이거나 한 시간 조용하면 셈을 비운다.
/// 30초·2분·10분은 ±20% 흔든다(여러 PC 가 같은 순간 서버에 몰리지 않게) — 시각 단정은 그 범위의 앞(−20% 전 아님)·뒤(+20% 뒤 됨)로.
/// 첫 번째("곧바로")도 0~5초 고르게 — 범위의 뒤(5초 뒤 됨)로 단정한다(앞·뒤 끝은 고정 난수로 `reconnect_jitter_tests`)
#[test]
fn env_err_auth_rebinds_at_once_regardless_of_phones_with_backoff() {
    let first = account::AUTH_REBIND_FIRST.as_millis() as i64;
    let fake = Fake::start();
    let b = pc_box("t4-auth");
    let a = fake.account(&b.dir);
    let clock = FakeClock::new(chrono::Utc::now().timestamp_millis());
    *a.test_clock.lock().unwrap() = Some(clock.clone() as Arc<dyn Clock>);
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = a.file().unwrap().env_id;
    let connect_with = |err: Option<&str>| {
        a.prepare_host_auth(&b.shared, &b.conn);
        assert!(a.take_host_auth().is_some());
        let mut r = json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp(), "p2p": 1});
        if let Some(e) = err {
            r["env_err"] = json!(e);
        }
        a.on_ready(&b.shared, &b.conn, &r);
    };
    // 1번째 auth — 폰 3대가 붙어 있어도 0~5초 안에 한 번
    connect_with(Some("auth"));
    assert_eq!(a.status(&b.conn).phase, "auth");
    assert_eq!(a.token_for_test(), None, "받지 않은 토큰은 버린다");
    clock.run(first);
    assert!(a.rebind_due(3), "폰 대수와 무관하게 5초 안에");
    assert!(!a.rebind_due(3), "한 번만");
    // 2번째 — 30초(±20%) 뒤
    connect_with(Some("auth"));
    assert!(!a.rebind_due(3));
    clock.run(23_900);
    assert!(!a.rebind_due(3), "24초 전에는 아님");
    clock.run(12_100);
    assert!(a.rebind_due(3), "36초 안에는 됨(30초 ±20%)");
    // 3번째 — 2분(±20%) 뒤
    connect_with(Some("auth"));
    clock.run(95_900);
    assert!(!a.rebind_due(3), "96초 전에는 아님");
    clock.run(48_100);
    assert!(a.rebind_due(3), "144초 안에는 됨(2분 ±20%)");
    // 4번째 — 더는 즉시 없음: 폰이 있으면 끊지 않고, 폰 0대면 10분(±20%) 규칙
    connect_with(Some("auth"));
    clock.run(12 * 60_000 + 1000);
    assert!(!a.rebind_due(3), "3번 넘게 실패하면 폰 통로를 끊지 않는다");
    assert!(a.rebind_due(0), "폰 0대 10분 규칙은 그대로");
    // 묶이면 셈을 비운다 — 다음 auth 는 다시 곧바로
    connect_with(None);
    assert_eq!(a.status(&b.conn).phase, "bound");
    connect_with(Some("auth"));
    clock.run(first);
    assert!(a.rebind_due(2), "묶인 뒤의 auth 는 다시 첫 번째(5초 안)");
    // 한 시간 조용하면 셈을 비운다(묶이지 않았어도)
    for _ in 0..3 {
        connect_with(Some("auth"));
    }
    clock.run(3_600_000 + 1000);
    connect_with(Some("auth"));
    clock.run(first);
    assert!(a.rebind_due(2), "한 시간 뒤의 auth 는 다시 첫 번째(5초 안)");
    // 다른 env_err(정지·붐빔)는 즉시 다시 묶지 않는다
    connect_with(Some("suspended"));
    assert!(!a.rebind_due(2));
    let _ = std::fs::remove_dir_all(&b.dir);
}

// ── 6. 시계 점프(뒤로) ─────────────────────────────────────────────────────────

/// jti 는 벽시계와 잠자기 포함 단조 시계가 **둘 다** 지나야 잊는다 — 벽시계가 뒤로 가 아직 창 안이면(오프셋은 옛 값)
/// 단조 시계가 지났어도 잊지 않는다. 둘 다 지나면 잊고, 그때 그 허가증은 시계 창에서 걸린다
#[test]
fn jti_is_forgotten_only_when_both_clocks_pass() {
    let s = TestSigner::labeled("t1", "t4-jti-back");
    let c = FakeClock::new((IAT + 10) * 1000);
    let v = Verifier::new(KeyRing::new(vec![(s.kid.clone(), s.public())]), pctx()).with_clock_source(c.clone());
    v.observe_server_time(Some(0));
    let p = s.sign_bytes(Value::Object(base_payload([5; 16], "connect", 1)).to_string().as_bytes());
    assert!(connect_check(&v, &p).is_ok());
    assert_eq!(connect_check(&v, &p), Err(Reject::Replay));
    // 벽시계가 200초 뒤로 가고 실제로 200초 지남 — 벽시계로는 아직 창 안, 단조 시계로는 잊을 때(80초)가 지났다
    c.jump_wall(-200_000);
    c.run(200_000);
    assert_eq!(connect_check(&v, &p), Err(Reject::Replay), "단조 시계만 지나서는 잊지 않는다");
    // 둘 다 지남 — 잊었고, 허가증은 시계 창에서 걸린다(만료)
    c.run(100_000);
    assert_eq!(connect_check(&v, &p), Err(Reject::Expired));
}

// ── 7(a). 파일 잠금 ────────────────────────────────────────────────────────────

/// 자격증명 회전은 데이터 폴더의 잠금 파일(600)로 프로세스 사이에서도 한 쪽만 — 다른 쪽이 잠금을 쥐고 있으면 서버에 묻지 않고
/// 기다리다(못 잡으면 `LOCKED`), 놓이면 이어 간다. 같은 프로세스의 다른 파일 핸들도 못 잡는다(flock 은 열린 파일마다)
#[test]
fn credential_rotation_is_serialized_by_a_private_lock_file() {
    let fake = Fake::start();
    let b = pc_box("t4-lock");
    let a = fake.account(&b.dir);
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let held = account::CredFileLock::acquire(&b.dir, Duration::from_secs(1)).expect("다른 인스턴스 흉내");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(b.dir.join(account::LOCK_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    *a.test_lock_wait.lock().unwrap() = Some(Duration::from_millis(200));
    let before = token_calls(&fake);
    assert_eq!(a.env_token(&b.shared, &b.conn).unwrap_err().code, "LOCKED");
    assert_eq!(token_calls(&fake), before, "잠금을 못 잡으면 서버에 묻지 않는다");
    assert!(account::CredFileLock::acquire(&b.dir, Duration::from_millis(50)).is_err(), "같은 프로세스의 다른 핸들도");
    assert!(a.is_linked(), "잠금 실패로 연결을 지우지 않는다");
    // 다른 쪽이 기다리는 동안 놓으면 이어 간다
    *a.test_lock_wait.lock().unwrap() = Some(Duration::from_secs(5));
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    assert!(a.env_token(&b.shared, &b.conn).is_ok());
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&b.dir);
}

/// 두 인스턴스(같은 데이터 폴더·각자 메모리)가 동시에 회전해도 계열이 폐기되지 않는다 — 잠금 + 잠금 안 디스크 다시 읽기
#[test]
fn two_instances_rotating_concurrently_never_trip_reuse_detection() {
    let fake = Fake::start();
    let b = pc_box("t4-race");
    let first = fake.account(&b.dir);
    first.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let acct = fake.account(&b.dir);
            let db_path = b.db_path.clone();
            let id = b.shared.identity().unwrap();
            std::thread::spawn(move || {
                let shared = Shared::new();
                shared.set_identity_for_test(id);
                let conn = db::open(&db_path).unwrap();
                for _ in 0..12 {
                    acct.clear_token_for_test();
                    if let Err(e) = acct.env_token(&shared, &conn) {
                        return Err(e.code);
                    }
                }
                Ok(())
            })
        })
        .collect();
    for w in workers {
        assert_eq!(w.join().unwrap(), Ok(()), "재사용 감지(계열 폐기)가 없어야 한다");
    }
    let disk = match account::load_file(&b.dir) {
        Loaded::Ok(f) => f.cred,
        other => panic!("{other:?}"),
    };
    assert_eq!(fake.st.lock().unwrap().live_creds(), vec![disk], "디스크의 값 = 서버의 지금 값");
    assert_eq!(token_calls(&fake), 24);
    let _ = std::fs::remove_dir_all(&b.dir);
}
