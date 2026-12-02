//! PC → 서버 권한 미러(`mirror.rs`, `POST /remote/envs/{id}/grants`)와 다시 붙기 흔들기. 가짜 코노티 서버(HTTP, 127.0.0.1)·가짜 시계로.
//!
//! 1. 본문 스냅숏 — 계약 필드 8개뿐 · `origin` 은 늘 `account` · QR 기기·cid 없는 기기·다른 계정 기기는 빠짐 · 보류는 `hold` · 경로
//! 2. 지운 기기는 다음 스냅숏에 `revoked` 로 한 번(앱을 다시 켜도) — 서버가 받은 뒤로는 빠진다
//! 3. 디바운스(조용해지면 한 번 · 계속 바뀌어도 15초 안) · 바뀜 없으면 10분(±20%)마다만
//! 4. 401 → 토큰을 새로 받아 한 번만 다시 · 계속 401 이면 백오프
//! 5. 망·5xx 실패 → 백오프(15초부터 두 배, ±20%, Retry-After) · 배경 실패가 계정 단계를 바꾸지 않는다(즉시 다시 묶기 유지)
//! 6. 계정 없음·폰 연결 꺼짐·계정 기기 접속 끔 → 아무것도 보내지 않는다
//! 7. 404·410 → 계정 연결 점검(환경이 없어졌으면 지금 규칙대로 멈춘다)

use super::account_tests::{err, tmpdir, ulid, Fake};
use super::*;
use crate::relay::account::Account;
use crate::relay::clock::{Clock, FakeClock};
use crate::relay::grants::{self, Level};
use crate::relay::mirror::{self, Mirror, Tick};
use crate::relay::crypto;

const ACCT: &str = grants::tests::ACCT;
const SPEC_FIELDS: [&str; 8] = ["cid", "level", "kind", "kind_confirmed", "approve", "origin", "state", "path"];

pub(super) struct T {
    pub(super) fake: Fake,
    dir: PathBuf,
    pub(super) conn: Connection,
    pub(super) shared: Arc<Shared>,
    pub(super) acc: Arc<Account>,
    pub(super) m: Arc<Mirror>,
    pub(super) clock: Arc<FakeClock>,
}

impl T {
    pub(super) fn tick(&self) -> Tick {
        self.m.tick(&self.shared, &self.conn)
    }

    /// 디바운스를 넘겨 보낸다(바뀐 것이 있을 때)
    pub(super) fn settle(&self) -> Tick {
        let t = self.tick();
        if t != Tick::Waiting {
            return t;
        }
        self.clock.run(mirror::DEBOUNCE.as_millis() as i64);
        self.tick()
    }

    pub(super) fn posts(&self) -> usize {
        self.fake.st.lock().unwrap().grants.len()
    }

    pub(super) fn last(&self) -> Value {
        self.fake.st.lock().unwrap().grants.last().cloned().expect("보낸 본문")
    }

    pub(super) fn count(&self, needle: &str) -> usize {
        self.fake.st.lock().unwrap().count(needle)
    }

    pub(super) fn item(&self, cid: &str) -> Value {
        self.last()["items"].as_array().unwrap().iter().find(|i| i["cid"] == cid).cloned().unwrap_or(Value::Null)
    }

    /// 계정 기기 하나(cid · 마지막 허가증 상한). 이름은 pid 와 같다(본문에 새지 않는지 본다)
    pub(super) fn account_dev(&self, pid: &str, cid: &str, flags: (i64, i64, i64), kind: &str, confirmed: i64, cap: Level) {
        grants::tests::put(&self.conn, pid, "account", flags, kind, confirmed);
        self.conn.execute("UPDATE relay_device SET cid = ?2, app = 'conoti 1.6.1 (ios)' WHERE pid = ?1", params![pid, cid]).unwrap();
        grants::record_permit_ok(&self.conn, pid, cap, true, ACCT, chrono::Utc::now()).unwrap();
    }
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 계정에 연결된 PC(폰 연결 켬) + 미러(가짜 시계 — 계정과 같은 시계)
pub(super) fn pc(tag: &str) -> T {
    let fake = Fake::start();
    let dir = tmpdir(tag);
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    db::set_meta(&conn, "relay.enabled", "1").unwrap();
    let acc = fake.account(&dir);
    let clock = FakeClock::new(chrono::Utc::now().timestamp_millis());
    *acc.test_clock.lock().unwrap() = Some(clock.clone() as Arc<dyn Clock>);
    shared.set_account(acc.clone());
    acc.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let m = Mirror::new();
    *m.test_clock.lock().unwrap() = Some(clock.clone() as Arc<dyn Clock>);
    shared.set_mirror(m.clone());
    T { fake, dir, conn, shared, acc, m, clock }
}

// ── 1. 본문 스냅숏 ──────────────────────────────────────────────────────────

/// 계정 기기(cid 있음·이 계정)만, 계약 필드 8개만, origin 은 늘 account. 이름·pid·앱 문자열·계정 표지는 싣지 않는다
#[test]
fn snapshot_has_only_spec_fields_and_only_this_accounts_cid_devices() {
    let t = pc("t11-body");
    let (c1, c2, c3, c4) = (ulid(), ulid(), ulid(), ulid());
    // 답까지 확정한 폰(직접 연결 중)
    t.account_dev("acc-phone", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    // 서버 보류 중인 미확정 기기
    t.account_dev("acc-held", &c2, (1, 1, 1), "unknown", 0, Level::Manage);
    t.conn.execute("UPDATE relay_device SET server_hold = 1, hold_reason = 'client_revoked' WHERE pid = 'acc-held'", []).unwrap();
    // QR 기기 — cid·검증된 같은 계정이 있어도(claim) 출처가 QR 이면 미러하지 않는다
    grants::tests::put(&t.conn, "qr-dev", "qr", (1, 1, 1), "phone", 1);
    t.conn.execute("UPDATE relay_device SET cid = ?1, permit_acct = ?2 WHERE pid = 'qr-dev'", params![&c3, ACCT]).unwrap();
    // cid 없는 계정 기기 · 다른 계정으로 검증된 기기 — 빠진다
    grants::tests::put(&t.conn, "acc-nocid", "account", (1, 0, 0), "phone", 1);
    t.account_dev("acc-other", &c4, (1, 0, 0), "web", 1, Level::Reply);
    t.conn.execute("UPDATE relay_device SET permit_acct = 'fedcba9876543210' WHERE pid = 'acc-other'", []).unwrap();
    t.shared.net.lock().unwrap().paths.set("acc-phone", "direct");

    assert_eq!(t.tick(), Tick::Waiting, "처음 본 바뀜은 디바운스");
    assert_eq!(t.posts(), 0);
    t.clock.run(3000);
    assert_eq!(t.tick(), Tick::Sent { n: 2, ignored: 0 }, "모르는 응답 필드(later_field)는 무시");
    let body = t.last();
    assert_eq!(body.as_object().unwrap().keys().collect::<Vec<_>>(), vec!["items"]);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{body}");
    for it in items {
        assert_eq!(it.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), SPEC_FIELDS.to_vec(), "계약 필드만·계약 순서");
        assert_eq!(it["origin"], "account");
    }
    let p = t.item(&c1);
    assert_eq!(
        (p["level"].as_str(), p["kind"].as_str(), p["kind_confirmed"].as_bool(), p["approve"].as_bool(), p["state"].as_str(), p["path"].as_str()),
        (Some("reply"), Some("phone"), Some(true), Some(false), Some("approved"), Some("direct"))
    );
    let h = t.item(&c2);
    assert_eq!(
        (h["level"].as_str(), h["kind"].as_str(), h["kind_confirmed"].as_bool(), h["state"].as_str(), h["path"].as_str()),
        (Some("view"), Some("unknown"), Some(false), Some("hold"), Some("offline")),
        "보류는 hold · 실효 단계(보기만) · 확정 전 종류는 unknown · 안 붙어 있으면 offline"
    );
    assert!(t.item(&c3).is_null() && t.item(&c4).is_null(), "QR 기기·다른 계정 기기는 싣지 않는다");
    // 개인정보 — 이름·pid·앱 문자열·계정 표지·QR 출처가 본문 어디에도 없다
    let text = body.to_string();
    for leak in ["acc-phone", "acc-held", "qr-dev", "acc-nocid", "conoti 1.6.1", ACCT, "\"qr\"", "qr_claimed", "\"name\"", "\"pid\"", "\"app\""] {
        assert!(!text.contains(leak), "{leak} 가 새면 안 된다: {text}");
    }
    // 환경 토큰으로 이 PC 의 환경 경로에
    let env = t.acc.file().unwrap().env_id;
    assert_eq!(t.count(&format!("POST /v1/remote/envs/{env}/grants")), 1);
}

/// 관리 권한까지 확정한 기기는 approve=1 · 계정 기기 접속을 끄면 미러를 보내지 않는다(계정 기능 꺼짐)
#[test]
fn approve_bit_and_account_switch() {
    let t = pc("t11-approve");
    let c1 = ulid();
    t.account_dev("adm", &c1, (1, 1, 1), "phone", 1, Level::Manage);
    t.conn.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'adm'", []).unwrap();
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!((t.item(&c1)["level"].as_str(), t.item(&c1)["approve"].as_bool()), (Some("manage"), Some(true)));
    db::set_meta(&t.conn, grants::ACCOUNT_SWITCH, "0").unwrap();
    t.clock.run(60 * 60_000);
    assert_eq!(t.tick(), Tick::Off("account_off"));
    assert_eq!(t.posts(), 1, "계정 기기 접속을 끄면 아무것도 보내지 않는다");
}

// ── 2. 지운 기기 ────────────────────────────────────────────────────────────

/// PC 에서 지운 계정 기기는 다음 스냅숏에 revoked 로 **한 번** — 서버가 받은 뒤 스냅숏에서 빠진다. 지운 뒤 보내기 전에 앱을 다시 켜도 남는다
#[test]
fn removed_device_is_reported_revoked_once_even_across_restart() {
    super::net_tests::temp_data(); // remove_device 가 신원 파일을 시험 폴더에 쓰게
    let t = pc("t11-revoke");
    let (c1, c2, c3) = (ulid(), ulid(), ulid());
    t.account_dev("keep", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    t.account_dev("gone", &c2, (1, 1, 0), "web", 1, Level::Schedule);
    t.account_dev("later", &c3, (1, 0, 0), "desktop", 1, Level::Reply);
    assert_eq!(t.settle(), Tick::Sent { n: 3, ignored: 0 });
    // PC 화면에서 기기 해제(실제 길) — 미러를 깨운다
    grants::pc_remove(&t.conn, &t.shared, "gone", false).unwrap();
    assert!(t.m.poked_for_test(), "기기 지우기는 미러를 곧바로 깨운다");
    assert_eq!(t.settle(), Tick::Sent { n: 3, ignored: 0 });
    let g = t.item(&c2);
    assert_eq!(
        (g["state"].as_str(), g["level"].is_null(), g["kind"].as_str(), g["kind_confirmed"].as_bool(), g["approve"].as_bool(), g["path"].as_str(), g["origin"].as_str()),
        (Some("revoked"), true, Some("web"), Some(true), Some(false), Some("offline"), Some("account"))
    );
    assert_eq!(t.item(&c1)["state"], "approved");
    // 한 번만 — 바뀜이 없으니 곧바로 다시 보내지 않고, 10분(±20%) 뒤 다시 보낼 때는 빠진다
    t.clock.run(60_000);
    assert_eq!(t.tick(), Tick::Idle);
    t.clock.run(12 * 60_000);
    assert_eq!(t.tick(), Tick::Sent { n: 2, ignored: 0 });
    assert!(t.item(&c2).is_null(), "서버가 받은 뒤로는 revoked 를 다시 싣지 않는다");
    // 지운 뒤 보내기 전에 앱이 꺼졌다 — 새 미러(다시 켬)도 revoked 를 한 번 싣는다(마지막으로 보낸 목록은 meta 에)
    t.conn.execute("DELETE FROM relay_device WHERE pid = 'later'", []).unwrap();
    let m2 = Mirror::new();
    *m2.test_clock.lock().unwrap() = Some(t.clock.clone() as Arc<dyn Clock>);
    assert_eq!(m2.tick(&t.shared, &t.conn), Tick::Waiting);
    t.clock.run(3000);
    assert_eq!(m2.tick(&t.shared, &t.conn), Tick::Sent { n: 2, ignored: 0 });
    assert_eq!(t.item(&c3)["state"], "revoked");
    assert!(!t.last().to_string().contains("later"), "pid 는 싣지 않는다");
}

// ── 3. 디바운스 · 주기 ───────────────────────────────────────────────────────

/// 바뀜이 몰리면 마지막 바뀜 뒤 3초 조용해질 때 한 번. 계속 바뀌어도 첫 바뀜 뒤 15초 안에는 보낸다. 바뀜이 없으면 10분(±20%)마다만
#[test]
fn bursts_are_debounced_into_one_post_and_resync_is_periodic() {
    let t = pc("t11-debounce");
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "unknown", 0, Level::Manage);
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.posts(), 1);
    // 1초 간격으로 네 가지가 바뀐다: 종류 확정 · 단계 올림 · 경로 · 보류 — 그 사이 보내지 않는다
    grants::pc_confirm_kind(&t.conn, "p", grants::Kind::Phone).unwrap();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1000);
    grants::pc_set_level(&t.conn, "p", Level::Schedule, None).unwrap();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1000);
    t.shared.net.lock().unwrap().paths.set("p", "relay");
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1000);
    grants::hold(&t.conn, &t.shared, "p", grants::HoldCause::ClientRevoked);
    assert!(t.m.poked_for_test(), "서버 보류는 미러를 곧바로 깨운다");
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(2900);
    assert_eq!(t.tick(), Tick::Waiting, "마지막 바뀜 뒤 3초 전");
    assert_eq!(t.posts(), 1);
    t.clock.run(100);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.posts(), 2, "네 바뀜이 한 번으로");
    let p = t.item(&c1);
    assert_eq!((p["kind"].as_str(), p["kind_confirmed"].as_bool(), p["state"].as_str(), p["path"].as_str()), (Some("phone"), Some(true), Some("hold"), Some("relay")));
    // 바뀜 없음 — 깨워도 보내지 않는다
    t.m.poke();
    assert_eq!(t.tick(), Tick::Idle);
    assert_eq!(t.posts(), 2);
    // 2초마다 경로가 바뀌어 조용해지지 않아도 첫 바뀜 뒤 15초 안에 보낸다(보낸 값 relay 와 다른 두 값을 오간다 — 보낸 값으로 돌아오면 보낼 것이 없다)
    let mut sent_at = None;
    for i in 0..10 {
        t.shared.net.lock().unwrap().paths.set("p", if i % 2 == 0 { "direct" } else { "lan" });
        if let Tick::Sent { .. } = t.tick() {
            sent_at = Some(i);
            break;
        }
        t.clock.run(2000);
    }
    assert!(sent_at.is_some_and(|i| i * 2 >= 14 && i * 2 <= 16), "최대 지연 15초: {sent_at:?}");
    assert_eq!(t.posts(), 3);
    // 주기 — 8분(10분 −20%) 전에는 보내지 않고, 12분(+20%) 안에는 보낸다
    t.shared.net.lock().unwrap().paths.set("p", "offline");
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    let n = t.posts();
    t.clock.run(7 * 60_000 + 59_000);
    assert_eq!(t.tick(), Tick::Idle);
    assert_eq!(t.posts(), n);
    t.clock.run(4 * 60_000 + 2000);
    assert!(matches!(t.tick(), Tick::Sent { .. }));
    assert_eq!(t.posts(), n + 1);
}

/// 경로 바뀜(중계 스레드)·계정 연결 직후는 미러를 깨운다 — 바뀌지 않은 경로는 깨우지 않는다
#[test]
fn path_changes_and_linking_poke_the_mirror() {
    let mut book = crate::relay::transport::PathBook::default();
    assert!(book.set("d", "relay"), "처음 경로는 바뀜");
    assert!(!book.set("d", "relay"), "같은 경로는 바뀜 아님");
    assert!(book.set("d", "direct"));
    assert!(book.all_offline());
    assert!(!book.all_offline());
    // 계정 연결 직후 — install 이 연결 바뀜을 보고 깨운다
    let fake = Fake::start();
    let dir = tmpdir("t11-poke");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let m = Mirror::new();
    shared.set_mirror(m.clone());
    let acc = fake.account(&dir);
    shared.set_account(acc.clone());
    assert!(!m.poked_for_test());
    acc.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    assert!(m.poked_for_test(), "계정 연결 직후 미러를 깨운다");
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 4. 401 ───────────────────────────────────────────────────────────────────

/// 서버가 토큰을 받지 않으면(로그아웃-전체·키 회전) 토큰을 새로 받아 **한 번만** 다시. 계속 401 이면 그 둘레는 거기까지 — 백오프
#[test]
fn unauthorized_refreshes_the_token_once_then_backs_off() {
    let t = pc("t11-401");
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    let tokens = t.count("/remote/env-token");
    // 서버가 내준 토큰이 모두 무효 — 받아 둔 토큰(8분 안)으로 401 → 새로 받아 다시 → 성공
    t.fake.st.lock().unwrap().expire_tokens();
    grants::pc_set_level(&t.conn, "p", Level::View, None).unwrap();
    let before = t.count("/grants");
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.count("/grants") - before, 2, "401 뒤 한 번만 다시");
    assert_eq!(t.count("/remote/env-token") - tokens, 1, "토큰은 한 번 새로");
    assert_eq!(t.item(&c1)["level"], "view");
    // 계속 401 — 두 번(처음 + 한 번 다시)만 부르고 백오프
    t.fake.st.lock().unwrap().force.insert("grants", err(401, "UNAUTHORIZED", Value::Null));
    grants::pc_set_level(&t.conn, "p", Level::Reply, None).unwrap();
    let before = t.count("/grants");
    assert_eq!(t.settle(), Tick::Failed { status: 401, code: "UNAUTHORIZED".into() });
    assert_eq!(t.count("/grants") - before, 2);
    assert_eq!(t.tick(), Tick::Backoff);
    assert_eq!(t.count("/grants") - before, 2, "백오프 동안 부르지 않는다");
    assert!(t.acc.file().is_some(), "401 로 계정 연결을 지우지 않는다");
}

// ── 5. 망·서버 실패 ─────────────────────────────────────────────────────────

/// 5xx 는 15초부터 두 배씩(±20%) 기다렸다 다시 · Retry-After 를 따른다 · 성공하면 셈을 비운다
#[test]
fn server_errors_back_off_with_jitter_and_honor_retry_after() {
    let t = pc("t11-5xx");
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    t.fake.st.lock().unwrap().force.insert("grants", err(503, "UNAVAILABLE", Value::Null));
    assert_eq!(t.settle(), Tick::Failed { status: 503, code: "UNAVAILABLE".into() });
    let calls = || t.count("/grants");
    assert_eq!(calls(), 1);
    // 1번째 실패 뒤 15초 ±20% — 12초 전엔 아님, 18초 뒤엔 다시
    t.clock.run(11_900);
    assert_eq!(t.tick(), Tick::Backoff);
    t.clock.run(6_200);
    assert!(matches!(t.tick(), Tick::Failed { status: 503, .. }));
    assert_eq!(calls(), 2);
    // 2번째 뒤 30초 ±20%
    t.clock.run(23_900);
    assert_eq!(t.tick(), Tick::Backoff);
    t.clock.run(12_200);
    assert!(matches!(t.tick(), Tick::Failed { .. }));
    assert_eq!(calls(), 3);
    // 서버가 Retry-After 120 을 주면 그보다 일찍 다시 하지 않는다
    t.fake.st.lock().unwrap().force.insert("grants", (429, json!({"error": {"code": "RATE_LIMITED", "message": "x"}}), Some(120)));
    t.clock.run(73_000);
    assert!(matches!(t.tick(), Tick::Failed { status: 429, .. }));
    assert_eq!(calls(), 4);
    t.clock.run(119_000);
    assert_eq!(t.tick(), Tick::Backoff, "Retry-After 120초 전");
    // 회복 — 보내고 셈을 비운다(다음 실패는 다시 15초부터)
    t.fake.st.lock().unwrap().force.clear();
    t.clock.run(60_000);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });
    t.fake.st.lock().unwrap().force.insert("grants", err(502, "BAD_GATEWAY", Value::Null));
    grants::pc_set_level(&t.conn, "p", Level::View, None).unwrap();
    assert!(matches!(t.settle(), Tick::Failed { status: 502, .. }));
    t.clock.run(18_100);
    assert!(matches!(t.tick(), Tick::Failed { .. }), "성공 뒤의 실패는 다시 15초(±20%)부터");
    // 상한 — 아무리 실패해도 한 번 기다림은 5분 +20% 를 넘지 않는다
    for n in 1..12 {
        let w = mirror::backoff(n, None);
        assert!(w >= Duration::from_secs(12) && w <= Duration::from_secs(360), "{n}: {w:?}");
    }
    assert!(mirror::backoff(1, Some(100_000)) <= Duration::from_secs(600), "Retry-After 는 10분까지만");
}

/// 망 오류(서버가 내려감)도 백오프 — 그리고 **배경 일의 실패는 계정 단계를 바꾸지 않는다**: 화면이 offline 이 되지 않고,
/// `env_err=auth` 의 즉시 다시 묶기(폰 대수와 무관)가 미러의 토큰 받기로 지워지지 않는다
#[test]
fn network_failure_backs_off_without_touching_the_account_phase() {
    let t = pc("t11-net");
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    let env = t.acc.file().unwrap().env_id;
    // 중계가 env_err=auth 를 받았다 — 받아 둔 토큰을 버리고 곧바로 다시 묶기를 잡았다
    t.acc.prepare_host_auth(&t.shared, &t.conn);
    assert!(t.acc.take_host_auth().is_some());
    t.acc.on_ready(&t.shared, &t.conn, &json!({"t": "ready", "room": "R", "env": env, "env_err": "auth", "now": chrono::Utc::now().timestamp()}));
    assert_eq!(t.acc.status(&t.conn).phase, "auth");
    // 미러가 그 사이 새 토큰을 받아 보냈다 — 단계는 auth 그대로, 즉시 다시 묶기도 그대로
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.acc.status(&t.conn).phase, "auth", "배경 토큰 받기는 단계를 바꾸지 않는다");
    // 첫 다시 묶기는 0~5초 고르게 — 범위의 뒤 끝(5초)을 넘기면 반드시 된다
    t.clock.run(crate::relay::account::AUTH_REBIND_FIRST.as_millis() as i64);
    assert!(t.acc.rebind_due(3), "폰이 붙어 있어도 5초 안에 다시 묶기 — 미러가 지우지 않는다");
    // 묶였다가 서버가 내려감 — 미러가 토큰을 새로 받으려다 망 오류: 단계는 bound 그대로, 백오프
    t.acc.prepare_host_auth(&t.shared, &t.conn);
    t.acc.take_host_auth();
    t.acc.on_ready(&t.shared, &t.conn, &json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp()}));
    assert_eq!(t.acc.status(&t.conn).phase, "bound");
    t.acc.clear_token_for_test();
    t.fake.halt();
    grants::pc_set_level(&t.conn, "p", Level::View, None).unwrap();
    assert_eq!(t.settle(), Tick::Failed { status: 0, code: "NET".into() });
    assert_eq!(t.acc.status(&t.conn).phase, "bound", "배경의 망 오류로 화면이 offline 이 되지 않는다");
    assert_eq!(t.tick(), Tick::Backoff);
    assert!(t.acc.file().is_some());
}

// ── 6. 보내지 않는 PC ───────────────────────────────────────────────────────

/// 계정에 묶이지 않은 PC · 폰 연결 꺼짐 · 끊은 뒤 — 서버에 아무것도 보내지 않는다(토큰도 받지 않는다)
#[test]
fn nothing_is_sent_without_a_bound_account_or_when_off() {
    // 단독 PC(계정 연결 없음) — 계정 기기 행이 남아 있어도
    let fake = Fake::start();
    let dir = tmpdir("t11-none");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let conn = db::open(&dir.join("t.db")).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    db::set_meta(&conn, "relay.enabled", "1").unwrap();
    grants::tests::put(&conn, "a", "account", (1, 0, 0), "phone", 1);
    conn.execute("UPDATE relay_device SET cid = ?1 WHERE pid = 'a'", [ulid()]).unwrap();
    let m = Mirror::new();
    assert_eq!(m.tick(&shared, &conn), Tick::Off("no_account"), "계정 연결 기능이 없는 실행(시험·단독)");
    let acc = fake.account(&dir);
    shared.set_account(acc.clone());
    acc.install(&shared, &conn);
    assert_eq!(m.tick(&shared, &conn), Tick::Off("not_linked"));
    assert!(fake.st.lock().unwrap().log.is_empty(), "토큰도 받지 않는다: {:?}", fake.st.lock().unwrap().log);
    let _ = std::fs::remove_dir_all(&dir);

    // 연결된 PC — 폰 연결을 끄면 보내지 않고, 다시 켜면 곧바로(디바운스 뒤) 한 번
    let t = pc("t11-off");
    t.account_dev("p", &ulid(), (1, 0, 0), "phone", 1, Level::Reply);
    db::set_meta(&t.conn, "relay.enabled", "0").unwrap();
    for _ in 0..3 {
        assert_eq!(t.tick(), Tick::Off("relay_off"));
        t.clock.run(20 * 60_000);
    }
    assert_eq!(t.posts(), 0);
    db::set_meta(&t.conn, "relay.enabled", "1").unwrap();
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    // 끊으면(서버에 해제 알림 뒤 이 PC 에서 지움) 더는 보내지 않는다
    let n = t.posts();
    t.acc.unlink(&t.shared, &t.conn);
    t.clock.run(20 * 60_000);
    assert_eq!(t.tick(), Tick::Off("not_linked"));
    assert_eq!(t.posts(), n);
    // 탈퇴·정지 계정(inactive)도 보내지 않는다
    let t2 = pc("t11-inactive");
    t2.account_dev("p", &ulid(), (1, 0, 0), "phone", 1, Level::Reply);
    t2.acc.set_phase_for_test("inactive");
    assert_eq!(t2.tick(), Tick::Off("not_linked"));
    assert_eq!(t2.posts(), 0);
}

// ── 7. 404 · 410 ────────────────────────────────────────────────────────────

/// 404(환경 없음)는 계정 연결 점검 — 새 토큰을 받아 본다. 환경이 정말 없어졌으면 토큰 받기의 410 으로 지금 규칙대로 멈추고(계정 기기 보류) 더 보내지 않는다
#[test]
fn not_found_triggers_an_account_check_and_removed_env_stops_mirroring() {
    let t = pc("t11-404");
    t.account_dev("p", &ulid(), (1, 0, 0), "phone", 1, Level::Reply);
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    // 일시적 404 — 점검(토큰 새로) 뒤 연결은 그대로, 백오프
    t.fake.st.lock().unwrap().force_seq.entry("grants").or_default().push_back(err(404, "NOT_FOUND", Value::Null));
    grants::pc_set_level(&t.conn, "p", Level::View, None).unwrap();
    let tokens = t.count("/remote/env-token");
    assert_eq!(t.settle(), Tick::Failed { status: 404, code: "NOT_FOUND".into() });
    assert_eq!(t.count("/remote/env-token") - tokens, 1, "계정 연결 점검 — 토큰을 새로 받아 본다");
    assert!(t.acc.file().is_some());
    t.clock.run(20_000);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 }, "백오프 뒤 다시");
    // 서버가 환경을 뺐다 — 미러는 410, 점검의 토큰 받기도 410 → 계정 연결을 지우고 계정 기기를 멈춘다
    let env = t.acc.file().unwrap().env_id;
    t.fake.st.lock().unwrap().envs.get_mut(&env).unwrap().1 = "removed".into();
    t.fake.st.lock().unwrap().force.insert("grants", err(410, "ENV_REMOVED", Value::Null));
    grants::pc_set_level(&t.conn, "p", Level::Reply, None).unwrap();
    assert_eq!(t.settle(), Tick::Failed { status: 410, code: "ENV_REMOVED".into() });
    assert!(t.acc.file().is_none(), "환경이 없어졌다 — 이 PC 에서 계정 연결을 지운다");
    assert_eq!(t.acc.status(&t.conn).phase, "removed");
    assert!(grants::load(&t.conn, "p").unwrap().server_hold, "계정 기기는 보류(지금 규칙)");
    let n = t.posts();
    t.clock.run(60 * 60_000);
    assert_eq!(t.tick(), Tick::Off("not_linked"));
    assert_eq!(t.posts(), n);
}
