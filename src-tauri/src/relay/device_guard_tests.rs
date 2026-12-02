//! 기기 행·재전송·계정 통로 — 독립 보안 리뷰 지적의 회귀 시험(빌드 기능 `p2p` 켬·끔 모두) — 리뷰의 탐침 A~E 를 정식 시험으로.
//!
//! 1. 같은 계정 클라이언트(cid)의 기기 행은 하나 — 다시 페어링·원격 승인·claim 이 두 번째 행을 만들지 않고, 옛 판이 남긴 중복은
//!    마이그레이션이 지우지 않고 합치며(낮은 권한·보류 유지), 서버 해제는 그 cid 의 모든 행을 멈춘다(탐침 A)
//! 2. 재전송 기억(xid)은 쓰기 메서드의 작은 응답만 — 읽기는 다시 처리한다(탐침 B)
//! 3. 계정 경로(`open{via:"env"}`)로 열린 통로는 기기 출처와 무관하게 텍스트 전용(낮추기 신호로만)
//! 4. env 묶음은 PC 의 로컬 값(환경 id·계정) ∧ 서버 `ready.env` — 서버 값만으로 직접 연결이 켜지지 않는다
//! 5. 직접 연결이 꺼져 있으면 모든 `p2p_*` 가 `p2p_off`(탐침 C)
//! 6. 기기 관리 권한 기기가 스스로 끊어도 그 기기가 들인 기기는 보기만으로(탐침 E)
//! 9. 중계 송신 대기열이 설정값을 넘으면 새 요청은 `busy` · 원격 승인은 계정 기기 접속 끔·멈춤을 다시 본다

use super::net_tests::{add_dev, bind_env, cid_of, hooks, make_account, open, permit_for, png, rpc, runner_fixture, seed_session, std_b64, Pc, Phone, ACCT};
use super::*;
use crate::relay::approve::{test_permit, TestPermits};
use crate::relay::crypto::generate_keypair;
use crate::relay::crypto::tests::TestInitiator;
use crate::relay::grants::{Kind, Level};

const ENV_READY: &str = r#"{"t":"ready","room":"R","env":"01HZZZZZZZZZZZZZZZZZZZZZZZ","now":1790000000,"ping":120,"p2p":1}"#;

pub(super) fn runner<'a>(shared: &'a Shared, conn: &'a Connection, hooks: &'a Hooks, id: &Identity) -> Runner<'a> {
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

/// 새 QR 을 만들고 기기 하나가 페어링 hello 까지 — 곧바로 온 답(허용 창으로 가면 None)
pub(super) fn pair_hello(r: &mut Runner, shared: &Shared, id: &Identity, ch: i64, hello: &str) -> Option<Value> {
    let uri = crate::relay::new_offer(shared, crate::relay::TEST_ENV, id);
    let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap().split('&').next().unwrap()).unwrap().try_into().unwrap();
    let phone = generate_keypair().unwrap();
    r.chans.insert(ch, Chan::Await { since: Instant::now() });
    let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
    let mut first = vec![MODE_PAIR];
    first.extend_from_slice(&[0u8; 16]);
    first.extend_from_slice(&ini.first());
    let m2 = r.on_data(ch, &first).unwrap();
    let mut ps = ini.finish(&m2[0]).unwrap();
    let f = ps.seal(hello.as_bytes()).unwrap();
    let out = r.on_data(ch, &f[0]).unwrap();
    out.first().map(|o| serde_json::from_slice::<Value>(&ps.open(o).unwrap().unwrap()).unwrap())
}

// ── 1. 계정 클라이언트 하나 = 기기 행 하나 ────────────────────────────────────────

/// 탐침 A: 같은 클라이언트가 방법 A 로 다시 페어링해도 두 번째 행이 생기지 않고, 옛 DB 에 남은 중복 행이 있어도
/// `note client_revoked{cid}` 가 그 cid 의 **모든** 행을 멈춘다(실효 보기만 · 통로 닫기)
#[test]
fn probe_a_one_row_per_client_and_revoke_holds_every_row() {
    let (shared, c, mut id) = runner_fixture();
    bind_env(&c);
    let acc = add_dev(&c, &mut id, true);
    make_account(&c, &acc);
    shared.set_identity_for_test(id.clone());
    shared.set_permit_check(Arc::new(TestPermits));
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let cid = cid_of(&acc);
    // (가) 다시 페어링(방법 A, 같은 cid 의 허가증) → 허용 창 없이 `permit` 거절
    let hello = json!({"id": 1, "m": "hello", "p": {"name": "같은 폰", "permit": permit_for(&acc, "manage", false)}}).to_string();
    let early = pair_hello(&mut r, &shared, &id, 30, &hello).expect("곧바로 거절");
    assert_eq!((early["ok"].clone(), early["err"].clone()), (json!(false), json!("permit")), "{early}");
    assert!(shared.pending.lock().unwrap().is_none(), "허용 창을 띄우지 않는다");
    // (나) DB 도 두 번째 행을 받지 않는다(부분 UNIQUE) — 빈 cid·cid 없음은 여러 행이어도 된다
    let ins = |pid: &str, cid: Option<&str>| {
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, created_at, origin, cid) VALUES (?1, 'x', 'ab', '2026-10-02T00:00:00.000Z', 'account', ?2)", params![pid, cid])
    };
    assert!(ins("dup", Some(&cid)).is_err(), "같은 cid 의 두 번째 행");
    for (p, x) in [("e1", Some("")), ("e2", Some("")), ("n1", None), ("n2", None)] {
        ins(p, x).unwrap();
    }
    assert!(grants::all_by_cid(&c, "").is_empty(), "빈 cid 로 여러 행을 멈추지 않는다");
    // (다) 인덱스 없이 만든 옛 DB 의 중복 행 — 서버 해제가 모든 행에 닿는다
    c.execute_batch("DROP INDEX relay_device_cid;").unwrap();
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, created_at, origin, kind, kind_confirmed, cid, permit_acct,
                                   last_permit_ok_at, last_permit_cap, last_permit_p2p)
         VALUES ('dup2', '같은 폰', 'ab', 1, 1, 1, '2026-10-02T00:00:00.000Z', 'account', 'phone', 1, ?1, ?2, ?3, 'manage', 1)",
        params![cid, ACCT, time::now_iso()],
    )
    .unwrap();
    assert_eq!(grants::effective_level(&c, &grants::load(&c, "dup2").unwrap()), Level::Manage, "해제 전 — 중복 행은 manage");
    assert!(grants::by_cid(&c, &cid).is_some());
    let mut direct = HashMap::new();
    r.on_note(&json!({"t": "note", "k": "client_revoked", "cid": cid}), &mut NullSink, &mut direct).unwrap();
    let now = chrono::Utc::now();
    for pid in [acc.hex(), "dup2".to_string()] {
        let g = grants::load(&c, &pid).unwrap();
        assert!(g.server_hold, "{pid}: 보류");
        assert_eq!(grants::effective_level(&c, &g), Level::View, "{pid}: 실효 보기만");
        assert!(grants::must_close(&c, &g, now), "{pid}: 열린 통로를 닫는다");
        assert!(matches!(grants::fire_gate(&c, &pid, now, &grants::DbPermitClock), grants::FireGate::Hold("server_revoked", _)), "{pid}: 예약은 held");
    }
    let dropped = shared.dropped.lock().unwrap().clone();
    assert!(dropped.contains(&acc.hex()) && dropped.contains(&"dup2".to_string()), "두 행의 통로 모두 닫기: {dropped:?}");
}

/// 원격 승인(방법 C)·claim 도 같은 cid 의 두 번째 행을 만들지 않는다 — 교체하지 않는다(원격 승인이 기존 기기를 낮추거나 해제하는 길이 된다)
#[test]
fn remote_admit_and_claim_refuse_a_second_row_for_one_client() {
    let c = grants::tests::mem();
    let shared = grants::tests::test_shared();
    let wall = grants::tests::now();
    let t0 = Instant::now();
    db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
    grants::tests::put(&c, "x", "account", (1, 1, 1), "phone", 1);
    c.execute("UPDATE relay_device SET cid = 'CIDX' WHERE pid = 'x'", []).unwrap();
    grants::tests::put(&c, "d", "qr", (1, 1, 1), "phone", 1);
    c.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    // 방법 C — 기기 관리 권한 기기가 같은 클라이언트를 다시 들이려 함 → 거절, 기존 행은 그대로(낮추거나 지우지 않는다)
    approve::offer_bind(&c, &shared, "d", &json!({"cpk": b64(&[9u8; 32]), "name": "n"}), t0, wall).unwrap();
    let o = shared.bound.lock().unwrap()[0].clone();
    let permit = approve::PermitInfo { cid: "CIDX".into(), acct: ACCT.into(), cap: Level::Manage, p2p: false, ck: None, cc: None, nm: None };
    let e = approve::admit_bound(&c, &shared, &o, "newp", &[9u8; 32], &json!({"name": "n"}), Some(&permit), wall).unwrap_err();
    assert_eq!((e.0, e.1.as_str()), ("denied", grants::CID_TAKEN));
    assert!(grants::load(&c, "newp").is_none());
    assert_eq!(Level::floor(grants::load(&c, "x").unwrap().stored), Level::Manage, "기존 기기는 그대로");
    // claim — 이미 있는 cid 로는 요청부터 거절
    grants::tests::put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
    c.execute("UPDATE relay_device SET phone_pub = ?1 WHERE pid = 'q'", params![hex(&[5u8; 32])]).unwrap();
    assert_eq!(approve::claim(&c, &shared, "q", &json!({"permit": test_permit("CIDX", "manage", false)}), &TestPermits, t0).unwrap_err().0, "rejected");
    // 허용 창이 열린 사이 다른 행이 그 cid 를 얻었으면 허용해도 두 행이 되지 않는다
    approve::claim(&c, &shared, "q", &json!({"permit": test_permit("CIDY", "manage", false)}), &TestPermits, t0).unwrap();
    c.execute("UPDATE relay_device SET cid = 'CIDY' WHERE pid = 'x'", []).unwrap();
    assert_eq!(approve::decide_claim(&c, &shared, "q", true, Level::Reply, Some(Kind::Phone), t0, wall).unwrap_err(), grants::CID_TAKEN);
    let q = grants::load(&c, "q").unwrap();
    assert_eq!((q.origin, q.cid), (grants::Origin::Qr, None));
}

/// 0.12.0 개발 판이 만든 DB(같은 cid 의 행 여럿·유일하지 않은 인덱스)를 마이그레이션이 **지우지 않고** 합친다:
/// 남길 행 = 가장 최근 행 · 권한은 낮은 쪽 · 보류 유지(처음 사유·시각) · 허가증 시각은 오래된 쪽 · 나머지 행은 cid 를 비우고 보기만 ·
/// 그 행이 들인 기기도 보기만 · 사본 `.bak-dupcid` · 두 번째 실행은 아무것도 안 함 · 그 뒤엔 같은 cid 를 못 넣는다
#[test]
fn migration_merges_duplicate_cid_rows_keeping_lower_rights_and_hold() {
    let dir = std::env::temp_dir().join(format!("aiinbox-dupcid-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inbox.db");
    let c = Connection::open(&path).unwrap();
    db::migrate(&c).unwrap();
    // 그 개발 판의 모양으로 되돌린다: 유일하지 않은 인덱스 + 같은 cid 의 두 행
    c.execute_batch(
        "DROP INDEX relay_device_cid;
         CREATE INDEX relay_device_cid ON relay_device (cid) WHERE cid IS NOT NULL;
         INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, created_at, origin, kind, kind_confirmed, can_approve,
                                   server_hold, hold_reason, hold_at, cid, permit_acct, last_permit_ok_at, last_permit_cap, last_permit_p2p)
           VALUES ('old', '옛 행', 'aa', 1, 1, 1, '2026-09-01T00:00:00.000Z', 'account', 'phone', 1, 1,
                   1, 'client_revoked', '2026-09-20T00:00:00.000Z', 'DUP1', '0123456789abcdef', '2026-09-30T00:00:00.000Z', 'manage', 1),
                  ('new', '새 행', 'bb', 1, 1, 0, '2026-10-01T00:00:00.000Z', 'account', 'phone', 1, 0,
                   0, NULL, NULL, 'DUP1', '0123456789abcdef', '2026-10-01T00:00:00.000Z', 'schedule', 1),
                  ('solo', '혼자', 'cc', 1, 0, 0, '2026-10-01T00:00:00.000Z', 'account', 'web', 1, 0,
                   0, NULL, NULL, 'SOLO', '0123456789abcdef', '2026-10-01T00:00:00.000Z', 'manage', 1);
         INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at, origin, approved_by, cid)
           VALUES ('kid', '들인 기기', 'dd', 1, '2026-10-01T00:00:00.000Z', 'account', 'old', 'KID1');
         INSERT INTO schedule (id, rid, session_id, text, created_by, created_at, updated_at, kind, tz, next_due_at, on_missed, state)
           VALUES ('sc0000000000000009', 'rid-0009', 's-x', '예약', 'old', '2026-09-30T00:00:00.000Z', '2026-09-30T00:00:00.000Z', 'once', 'Asia/Seoul', NULL, 'within', 'active');",
    )
    .unwrap();
    let unique = |c: &Connection| c.query_row("SELECT \"unique\" FROM pragma_index_list('relay_device') WHERE name = 'relay_device_cid'", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(unique(&c), 0, "개발 판 모양");
    db::migrate(&c).unwrap();
    assert_eq!(unique(&c), 1, "부분 UNIQUE 인덱스");
    let row = |pid: &str| {
        c.query_row(
            "SELECT can_reply, can_schedule, can_manage, can_approve, server_hold, hold_reason, hold_at, cid, last_permit_ok_at, last_permit_cap, origin FROM relay_device WHERE pid = ?1",
            [pid],
            |r| {
                Ok((
                    (r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?),
                    (r.get::<_, i64>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?),
                    r.get::<_, Option<String>>(7)?,
                    (r.get::<_, Option<String>>(8)?, r.get::<_, Option<String>>(9)?, r.get::<_, String>(10)?),
                ))
            },
        )
        .unwrap()
    };
    // 남긴 행(가장 최근) — 세 열·기기 관리 권한은 낮은 쪽, 보류는 옛 행의 것(사유·시각), 허가증은 오래된 시각·낮은 상한
    let n = row("new");
    assert_eq!(n.0, (1, 1, 0, 0), "권한은 낮은 쪽");
    assert_eq!(n.1, (1, Some("client_revoked".to_string()), Some("2026-09-20T00:00:00.000Z".to_string())), "보류 유지");
    assert_eq!(n.2.as_deref(), Some("DUP1"));
    assert_eq!(n.3, (Some("2026-09-30T00:00:00.000Z".to_string()), Some("schedule".to_string()), "account".to_string()));
    // 나머지 행 — 지우지 않고 cid 를 비우고 보기만(보류는 그대로)
    let o = row("old");
    assert_eq!((o.0, o.1 .0, o.2), ((0, 0, 0, 0), 1, None));
    // 옛 행이 들인 기기도 보기만 · 상관없는 행은 그대로
    assert_eq!(row("kid").0, (0, 0, 0, 0));
    assert_eq!(row("solo").0, (1, 0, 0, 0));
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM relay_device", [], |r| r.get(0)).unwrap(), 4, "행을 지우지 않는다");
    assert_eq!(c.query_row::<String, _, _>("SELECT state FROM schedule", [], |r| r.get(0)).unwrap(), "active", "예약도 지우지 않는다(발사 때 권한 없음으로 걸린다)");
    assert!(matches!(grants::fire_gate(&c, "old", grants::tests::now(), &grants::DbPermitClock), grants::FireGate::Hold(..) | grants::FireGate::Pass(grants::Flags::NONE)));
    assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
    // 사본(합치기 전 모양)
    let bak = dir.join("inbox.db.bak-dupcid");
    assert!(bak.exists());
    let b = Connection::open(&bak).unwrap();
    assert_eq!(b.query_row::<i64, _, _>("SELECT COUNT(*) FROM relay_device WHERE cid = 'DUP1'", [], |r| r.get(0)).unwrap(), 2);
    drop(b);
    // 두 번째는 아무것도 다시 하지 않는다 · 같은 cid 는 더 못 넣는다
    let len = std::fs::metadata(&bak).unwrap().len();
    db::migrate(&c).unwrap();
    assert_eq!((std::fs::metadata(&bak).unwrap().len(), row("new").0), (len, (1, 1, 0, 0)));
    assert!(c.execute("UPDATE relay_device SET cid = 'DUP1' WHERE pid = 'old'", []).is_err());
    // 중복이 없던 DB 는 사본을 만들지 않는다(새 DB 도 처음부터 UNIQUE)
    let fresh = Connection::open(dir.join("fresh.db")).unwrap();
    db::migrate(&fresh).unwrap();
    assert_eq!(unique(&fresh), 1);
    assert!(!dir.join("fresh.db.bak-dupcid").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 2. 재전송 기억은 쓰기의 작은 응답만 ─────────────────────────────────────────

/// 탐침 B: 같은 x 로 `sessions` 를 다시 부르면 DB 를 바꾼 뒤의 새 응답이 온다(읽기는 기억하지 않는다) · 쓰기는 기억하되
/// 기기당 바이트 상한 안에서만
#[test]
fn probe_b_reads_are_not_replayed_and_memory_is_bounded() {
    let (shared, c, mut id) = runner_fixture();
    seed_session(&c);
    let dev = add_dev(&c, &mut id, true);
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut s = open(&mut r, 1, &dev);
    rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["xid1"]}}));
    let a = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "sessions", "x": "x-read-1", "p": {}}));
    assert_eq!(a["r"]["items"].as_array().map(Vec::len), Some(1), "{a}");
    c.execute("UPDATE session SET hidden = 1, archived_at = '2026-10-02T00:00:00.000Z' WHERE id = 'sess-d2-0001'", []).unwrap();
    let b = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "sessions", "x": "x-read-1", "p": {}}));
    assert_eq!(b["r"]["items"].as_array().map(Vec::len), Some(0), "옛 응답을 돌려주지 않는다: {b}");
    assert_eq!(shared.net.lock().unwrap().xid.bytes(&dev.hex()), 0, "읽기는 기억하지 않는다");
    // 쓰기(manage)는 기억 — 다른 메서드에 같은 x 를 써도 그 응답을 돌려주지 않는다
    let m = rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "manage", "x": "x-w-1", "p": {"op": "unarchive", "sids": ["sess-d2-0001"]}}));
    assert_eq!(m["ok"], true, "{m}");
    let t = rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "tag_list", "x": "x-w-1", "p": {}}));
    assert!(t["r"].get("n").is_none() && t["ok"] == true, "{t}");
    // 많이 보내도 기기당 바이트 상한(설정값 — 여기서는 1 KiB) 안
    db::set_meta(&c, p2p::SETTING_XID_DEVICE_MAX, "1024").unwrap();
    for i in 0..150 {
        let v = rpc(&mut r, 1, &mut s, json!({"id": 10 + i, "m": "manage", "x": format!("x-many-{i}"), "p": {"op": "pin", "sids": ["sess-d2-0001"]}}));
        assert_eq!(v["ok"], true, "{v}");
    }
    let bytes = shared.net.lock().unwrap().xid.bytes(&dev.hex());
    assert!(bytes > 0 && bytes <= 1024, "{bytes}");
}

// ── 3. 계정 경로 통로는 텍스트 전용 ─────────────────────────────────────────────

/// 리뷰 3: QR 기기라도 서버가 `open{via:"env"}`(계정 경로 `join v2`)로 연 통로에서는 첨부가 막힌다(caps 에 relay_text1) —
/// 같은 기기가 QR 경로(via 없음)로 오면 첨부 그대로. 통로 번호를 다시 써도 표식이 남지 않는다
#[test]
fn via_env_channel_is_text_only_even_for_qr_devices() {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(
        move |c, id| {
            seed_session(c);
            dtx.send(add_dev(c, id, true)).unwrap();
        },
        |_| {},
    );
    let dev = drx.recv().unwrap();
    pc.inject(r#"{"t":"ready","room":"R"}"#);
    let data = std_b64(&png());
    let mut env = Phone::connect_via(&mut pc, 1, &dev, Some("env"));
    let h = env.call(&mut pc, "hello", json!({"acct": ACCT, "caps": ["xid1"]}));
    assert_eq!((h["ok"].clone(), h["r"]["caps"].clone()), (json!(true), json!(["xid1", "relay_text1"])), "{h}");
    let a = env.call(&mut pc, "att", json!({"rid": "rid-env-000001", "i": 0, "data": data}));
    assert_eq!(a["err"], p2p::RELAY_ATT_BLOCKED, "{a}");
    let g = env.call(&mut pc, "att_get", json!({"id": "0".repeat(64), "size": "thumb"}));
    assert_eq!(g["err"], p2p::RELAY_ATT_BLOCKED);
    let big = env.call(&mut pc, "reply", json!({"sid": "sess-d2-0001", "rid": "rid-env-big-001", "text": "x".repeat(70_000)}));
    assert_eq!(big["err"], p2p::RELAY_ATT_BLOCKED, "요청 예산(텍스트 전용)");
    assert_eq!(env.call(&mut pc, "sessions", json!({}))["ok"], true, "텍스트는 된다");
    // 같은 QR 기기가 QR 경로로 — 첨부 그대로(옛 동작)
    let mut q = Phone::connect(&mut pc, 2, &dev);
    let h = q.call(&mut pc, "hello", json!({"acct": ACCT, "caps": ["xid1"]}));
    assert_eq!(h["r"]["caps"], json!(["xid1"]));
    assert_eq!(q.call(&mut pc, "att", json!({"rid": "rid-qr-0000001", "i": 0, "data": data}))["ok"], true);
    // 통로 1 이 닫히고 같은 번호가 QR 경로로 다시 열리면 텍스트 전용이 아니다
    pc.inject(r#"{"t":"close","ch":1}"#);
    let mut again = Phone::connect(&mut pc, 1, &dev);
    again.call(&mut pc, "hello", json!({"acct": ACCT}));
    assert_eq!(again.call(&mut pc, "att", json!({"rid": "rid-qr-0000002", "i": 0, "data": data}))["ok"], true);
    pc.stop().unwrap();
}

// ── 4. env 묶음은 로컬 값 ∧ 서버 값 ─────────────────────────────────────────────

/// 리뷰 4: 서버 `ready` 가 env·p2p 를 알려도 PC 가 로컬로 가진 환경 id·계정이 없으면 직접 연결은 꺼짐(caps·p2p_offer)
#[test]
fn server_ready_env_alone_does_not_bind_this_pc() {
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    db::set_meta(&c, p2p::SETTING_P2P, "1").unwrap();
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut direct = HashMap::new();
    r.on_ready(&serde_json::from_str(ENV_READY).unwrap(), &mut NullSink, &mut direct).unwrap();
    assert!(!r.direct_enabled(&dev.hex()), "로컬 환경 id 없음 — 서버 값만으로 켜지지 않는다");
    let mut s = open(&mut r, 1, &dev);
    let hello = rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1", "xid1"]}}));
    assert_eq!(hello["r"]["caps"], json!(["xid1"]));
    // 이 PC 가 계정 환경에 등록돼 있으면(로컬 값) 서버 값과 함께 켜진다 — 기능이 꺼진 빌드는 여전히 꺼짐.
    //  묶음은 `ready` 때 로컬 환경 id 와 대조해 정한다 — 로컬 값이 생긴 뒤의 새 `ready` 가 있어야 묶인다(옛 ready 로는 안 켜짐)
    bind_env(&c);
    assert!(!r.direct_enabled(&dev.hex()), "로컬 값이 없을 때 받은 ready 로는 묶지 않는다");
    r.on_ready(&serde_json::from_str(ENV_READY).unwrap(), &mut NullSink, &mut direct).unwrap();
    assert_eq!(r.direct_enabled(&dev.hex()), cfg!(feature = "p2p"));
}

/// 오프라인 스위치(`net_gate`)는 직접 연결의 킬 스위치 하나다 — 설정·env 묶음·서버가 모두 켜도 caps 에 `p2p1` 이 없고 `p2p_offer` 는
/// PeerConnection·UDP 소켓을 만들기 전에 `p2p_off`(꺼진 빌드와 같은 답 — 폰 계약 그대로). 스위치가 꺼져 있으면 지금 판정 그대로
#[test]
fn offline_switch_turns_direct_off_before_any_socket() {
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    db::set_meta(&c, p2p::SETTING_P2P, "1").unwrap();
    bind_env(&c);
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut direct = HashMap::new();
    r.on_ready(&serde_json::from_str(ENV_READY).unwrap(), &mut NullSink, &mut direct).unwrap();
    {
        let _on = crate::net_gate::force(false);
        assert_eq!(r.direct_enabled(&dev.hex()), cfg!(feature = "p2p"), "스위치가 꺼져 있으면 지금 판정 그대로");
    }
    let _off = crate::net_gate::force(true);
    assert!(!r.direct_enabled(&dev.hex()), "오프라인 — 직접 연결 꺼짐");
    let mut s = open(&mut r, 1, &dev);
    let hello = rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1", "xid1"]}}));
    assert!(!hello["r"]["caps"].as_array().unwrap().contains(&json!("p2p1")), "p2p1 을 싣지 않는다: {}", hello["r"]["caps"]);
    let offer = json!({"sid": "AAAAAAAAAAAAAAAAAAAAAA", "v": 1, "lan": false, "sdp": "v=0\r\na=fingerprint:sha-256 AA\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n"});
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "p2p_offer", "p": offer}))["err"], "p2p_off");
    assert_eq!(shared.net.lock().unwrap().stats.built(), 0, "PeerConnection 0");
}

// ── 5. 꺼져 있으면 모든 p2p_* 가 p2p_off ────────────────────────────────────────

/// 탐침 C: 직접 연결이 꺼져 있으면 `p2p_offer`·`p2p_cand`·`p2p_close` 가 모두 `p2p_off`(소켓·PeerConnection 0)
#[test]
fn probe_c_every_p2p_entry_answers_p2p_off_when_disabled() {
    let (shared, c, mut id) = runner_fixture();
    let dev = add_dev(&c, &mut id, true);
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut s = open(&mut r, 1, &dev);
    rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["p2p1", "xid1"]}}));
    let sid = "AAAAAAAAAAAAAAAAAAAAAA";
    let offer = json!({"sid": sid, "v": 1, "lan": false, "sdp": "v=0\r\na=fingerprint:sha-256 AA\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n"});
    for (i, (m, p)) in [("p2p_offer", offer), ("p2p_cand", json!({"sid": sid, "c": ["candidate:1 1 udp 1 203.0.113.5 5000 typ srflx"]})), ("p2p_close", json!({"sid": sid, "why": "bye"}))]
        .into_iter()
        .enumerate()
    {
        let v = rpc(&mut r, 1, &mut s, json!({"id": 10 + i, "m": m, "p": p}));
        assert_eq!(v["err"], "p2p_off", "{m}: {v}");
    }
    assert_eq!(shared.net.lock().unwrap().stats.built(), 0);
    // caps 에 p2p1 이 없는 클라이언트(옛 폰)는 예전 그대로 모르는 요청
    let mut o = open(&mut r, 2, &dev);
    rpc(&mut r, 2, &mut o, json!({"id": 1, "m": "hello", "p": {"acct": ACCT}}));
    assert_eq!(rpc(&mut r, 2, &mut o, json!({"id": 2, "m": "p2p_cand", "p": {"sid": sid}}))["err"], "unknown_method");
}

// ── 6. 스스로 끊어도 연쇄 규칙 ──────────────────────────────────────────────────

/// 탐침 E: 기기 관리 권한 기기 D 가 스스로 `unpair` 하면 D 가 들인 기기(PC 가 답까지 올려 둔 것 포함)는 보기만으로 낮아지고
/// 직접 통로는 닫힌다(원격 해제·만료·보류와 같은 규칙)
#[test]
fn probe_e_self_unpair_lowers_devices_it_brought_in() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    c.execute("UPDATE relay_device SET can_schedule = 1, kind = 'phone', kind_confirmed = 1, can_approve = 1 WHERE pid = ?1", [d.hex()]).unwrap();
    let kid = add_dev(&c, &mut id, false);
    let grand = add_dev(&c, &mut id, false);
    c.execute("UPDATE relay_device SET approved_by = ?2, kind = 'phone', kind_confirmed = 1 WHERE pid = ?1", [kid.hex(), d.hex()]).unwrap();
    c.execute("UPDATE relay_device SET approved_by = ?2 WHERE pid = ?1", [grand.hex(), kid.hex()]).unwrap();
    assert_eq!(Level::floor(grants::load(&c, &kid.hex()).unwrap().stored), Level::Reply, "PC 가 답까지 올려 둔 들인 기기");
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut s = open(&mut r, 1, &d);
    rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT}}));
    let u = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "unpair", "p": {}}));
    assert_eq!(u["ok"], true, "{u}");
    assert!(grants::load(&c, &d.hex()).is_none(), "D 는 지워졌다");
    for k in [&kid, &grand] {
        let g = grants::load(&c, &k.hex()).unwrap();
        assert_eq!((g.stored, g.can_approve), (grants::Flags::NONE, false), "들인 기기(그 아래까지)는 보기만");
        assert_eq!(grants::approver_state(&grants::load_all(&c), &g).is_some(), k.hex() == kid.hex(), "PC 확인 대기 표시");
    }
    assert!(shared.demoted.lock().unwrap().contains(&kid.hex()), "직접 통로를 닫게 한다(R6)");
}

// ── 9. 중계 송신 대기열 · 원격 승인 겹 ──────────────────────────────────────────

/// 리뷰 9: 중계 송신 대기열이 설정값(기본 8 MiB)을 넘으면 새 요청은 처리하지 않고 `busy`(큰 응답을 더 쌓지 않는다) —
/// 인사·허가증 재확인·끊기는 받는다. 대기열이 빠지면 다시 처리한다. 보내는 바이트는 그대로(v1)
#[test]
fn relay_backlog_makes_new_requests_busy() {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(
        move |c, id| {
            seed_session(c);
            dtx.send(add_dev(c, id, true)).unwrap();
        },
        |_| {},
    );
    let dev = drx.recv().unwrap();
    pc.inject(r#"{"t":"ready","room":"R"}"#);
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    assert_eq!(ph.call(&mut pc, "hello", json!({"acct": ACCT}))["ok"], true);
    pc.backlog.store(9 * 1024 * 1024, Ordering::SeqCst);
    let b = ph.call(&mut pc, "sessions", json!({}));
    assert_eq!((b["ok"].clone(), b["err"].clone()), (json!(false), json!("busy")), "{b}");
    assert_eq!(ph.call(&mut pc, "hello", json!({"acct": ACCT}))["ok"], true, "인사는 받는다");
    pc.backlog.store(7 * 1024 * 1024, Ordering::SeqCst);
    assert_eq!(ph.call(&mut pc, "sessions", json!({}))["ok"], true, "문턱 아래면 처리");
    // 문턱은 설정값
    let conn = db::open(&pc.db).unwrap();
    db::set_meta(&conn, p2p::SETTING_RELAY_BUSY_AT, &(2 * 1024 * 1024).to_string()).unwrap();
    drop(conn);
    pc.backlog.store(3 * 1024 * 1024, Ordering::SeqCst);
    assert_eq!(ph.call(&mut pc, "sessions", json!({}))["err"], "busy");
    pc.backlog.store(0, Ordering::SeqCst);
    assert_eq!(ph.call(&mut pc, "sessions", json!({}))["ok"], true);
    pc.stop().unwrap();
}

/// 리뷰 9: 원격 승인(방법 C)은 제안 뒤(최대 120초)에 PC 가 계정 기기 접속을 끄거나 폰 답 받기를 멈췄으면 들이지 않는다
#[test]
fn admit_bound_rechecks_account_switch_and_pause() {
    let c = grants::tests::mem();
    let shared = grants::tests::test_shared();
    let wall = grants::tests::now();
    let t0 = Instant::now();
    grants::tests::put(&c, "d", "qr", (1, 1, 1), "phone", 1);
    c.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    approve::offer_bind(&c, &shared, "d", &json!({"cpk": b64(&[3u8; 32]), "name": "n"}), t0, wall).unwrap();
    let o = shared.bound.lock().unwrap()[0].clone();
    let permit = approve::PermitInfo { cid: "CIDN".into(), acct: ACCT.into(), cap: Level::Manage, p2p: false, ck: None, cc: None, nm: None };
    let admit = |pid: &str| approve::admit_bound(&c, &shared, &o, pid, &[3u8; 32], &json!({"name": "n"}), Some(&permit), wall);
    db::set_meta(&c, grants::ACCOUNT_SWITCH, "0").unwrap();
    assert_eq!(admit("p1").unwrap_err().0, "denied", "계정 기기 접속 끔");
    db::set_meta(&c, grants::ACCOUNT_SWITCH, "1").unwrap();
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(admit("p1").unwrap_err().0, "denied", "폰 답 받기 멈춤");
    assert!(grants::load(&c, "p1").is_none());
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    assert_eq!(Level::floor(admit("p1").unwrap().stored), Level::View);
}
