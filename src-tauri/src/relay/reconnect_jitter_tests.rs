//! 몰린 재연결 흩기(서버가 재시작하면 모든 PC 가 한꺼번에 다시 붙는다). 난수원(`clock::Dice`)을 넣어 범위의 앞·뒤 끝을 정확히 본다(가짜 시계·가짜 코노티 서버).
//!
//! 1. 서버 원인 첫 다시 붙기 기다림은 1~10초 고르게 — 그다음은 2·4…30초 ±20%, 정상 끝(자동 다시 묶기·설정 바뀜)은 1초 ±20%, 업데이트 필요는 10분 ±20% 그대로
//! 2. `env_err=auth` 첫 다시 묶기는 0~5초 고르게 — 둘째·셋째는 30초·2분 ±20% 그대로
//! 3. 자동 다시 붙기로 묶인 직후 첫 미러는 묶인 때부터 3초 + 0~10초 · 앱 시작·사람이 건 다시 붙기는 3초 그대로
//! 4. 흩기 동안 사람이 기기 권한을 바꾸면 보통 디바운스로 · 백오프가 더 늦으면 백오프 · 주기 다시 보내기도 흩기를 지킨다

use super::account_tests::{err, ulid};
use super::mirror_tests::pc;
use super::*;
use crate::relay::account::{auth_rebind_wait, AUTH_REBIND_FIRST};
use crate::relay::clock::{Dice, FixedDice};
use crate::relay::grants::{self, Level};
use crate::relay::mirror::Tick;

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ── 1. 중계 다시 붙기 ───────────────────────────────────────────────────────

/// 서버가 재시작해 모든 PC 가 한꺼번에 끊겨도 첫 다시 붙기가 1~10초에 고르게 흩어진다. 그 밖의 기다림은 예전 그대로
#[test]
fn server_drop_first_redial_waits_one_to_ten_seconds_uniformly() {
    let (lo, hi) = (FixedDice::new(FixedDice::LOW), FixedDice::new(FixedDice::HIGH));
    assert_eq!(REDIAL_FIRST, (s(1), s(10)));
    // 서버 원인 첫 번째 — 앞·뒤 끝
    assert_eq!(redial_wait(1, 0, true, &*lo), s(1));
    assert_eq!(redial_wait(1, 0, true, &*hi), s(10));
    // 연달아 실패(짧게 붙었다 끊김) — 2초부터 두 배씩 30초까지 ±20%
    assert_eq!(redial_wait(2, 0, true, &*lo), ms(1600));
    assert_eq!(redial_wait(2, 0, true, &*hi), ms(2400));
    assert_eq!(redial_wait(30, 0, true, &*hi), s(36));
    // 정상 끝(자동 다시 묶기·설정 바뀜) — 1초 ±20% 그대로. 사람이 건 다시 붙기는 연결 스레드가 kick 으로 이 기다림을 곧바로 끊는다
    assert_eq!(redial_wait(1, 0, false, &*lo), ms(800));
    assert_eq!(redial_wait(1, 0, false, &*hi), ms(1200));
    // 업데이트 필요 — 10분 ±20% 그대로
    assert_eq!(redial_wait(1, 600, false, &*lo), s(480));
    assert_eq!(redial_wait(1, 600, false, &*hi), s(720));
    // OS 난수 — 1~10초 안에서 실제로 흩어진다
    let got: Vec<Duration> = (0..300).map(|_| redial_wait(1, 0, true, &crate::relay::clock::OsDice)).collect();
    assert!(got.iter().all(|d| *d >= s(1) && *d <= s(10)), "{got:?}");
    let (a, b) = (got.iter().min().unwrap(), got.iter().max().unwrap());
    assert!(*a < s(2) && *b > s(9), "고르게 흩어진다: {a:?}~{b:?}");
}

// ── 2. env_err=auth ─────────────────────────────────────────────────────────

/// 첫 다시 묶기는 0~5초 고르게(예전 0초) — 폰이 붙어 있어도. 둘째·셋째는 30초·2분 ±20%, 넷째부터 없음
#[test]
fn auth_first_rebind_spreads_zero_to_five_seconds() {
    let (lo, hi) = (FixedDice::new(FixedDice::LOW), FixedDice::new(FixedDice::HIGH));
    assert_eq!(AUTH_REBIND_FIRST, s(5));
    assert_eq!(auth_rebind_wait(0, &*lo), Some(Duration::ZERO));
    assert_eq!(auth_rebind_wait(0, &*hi), Some(s(5)));
    assert_eq!(auth_rebind_wait(1, &*lo), Some(s(24)));
    assert_eq!(auth_rebind_wait(1, &*hi), Some(s(36)));
    assert_eq!(auth_rebind_wait(2, &*hi), Some(s(144)));
    assert_eq!(auth_rebind_wait(3, &*hi), None, "3번 넘으면 10분 규칙");

    let t = pc("t13-auth");
    let dice = FixedDice::new(FixedDice::HIGH);
    *t.acc.test_dice.lock().unwrap() = Some(dice.clone() as Arc<dyn Dice>);
    let env = t.acc.file().unwrap().env_id;
    let ready = |e: Option<&str>| {
        t.acc.prepare_host_auth(&t.shared, &t.conn);
        assert!(t.acc.take_host_auth().is_some());
        let mut r = json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp()});
        if let Some(e) = e {
            r["env_err"] = json!(e);
        }
        t.acc.on_ready(&t.shared, &t.conn, &r);
    };
    // 뒤 끝(5초) — 4.999초엔 아니고 5초에
    ready(Some("auth"));
    t.clock.run(4_999);
    assert!(!t.acc.rebind_due(3), "5초 전에는 아님");
    t.clock.run(1);
    assert!(t.acc.rebind_due(3), "5초에는 됨(폰 3대가 붙어 있어도)");
    // 묶이면 셈을 비운다 — 앞 끝(0초)이면 곧바로
    ready(None);
    dice.set(FixedDice::LOW);
    ready(Some("auth"));
    assert!(t.acc.rebind_due(3), "0초면 곧바로");
    // 둘째 — 30초 ±20% 그대로(뒤 끝 36초)
    dice.set(FixedDice::HIGH);
    ready(Some("auth"));
    t.clock.run(35_999);
    assert!(!t.acc.rebind_due(3));
    t.clock.run(1);
    assert!(t.acc.rebind_due(3));
}

// ── 3·4. 묶인 직후 첫 미러 ──────────────────────────────────────────────────

/// 서버 재시작 뒤 자동으로 다시 붙어 묶이면 첫 미러는 묶인 때부터 3초 + 0~10초(뒤 끝 13초) — 앱 시작·사람이 건 다시 붙기는 3초 그대로.
/// 흩기 동안 사람이 기기 권한을 바꾸면 기다리지 않고 보통 디바운스, 백오프가 더 늦으면 백오프, 주기 다시 보내기도 흩기를 지킨다
#[test]
fn first_mirror_after_auto_rebind_waits_debounce_plus_up_to_ten_seconds() {
    let t = pc("t13-mirror");
    let dice = FixedDice::new(FixedDice::HIGH);
    *t.m.test_dice.lock().unwrap() = Some(dice.clone() as Arc<dyn Dice>);
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    // 앱 시작 — 3초 디바운스 그대로
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(3_000);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });
    let env = t.acc.file().unwrap().env_id;
    let bind = || {
        t.acc.prepare_host_auth(&t.shared, &t.conn);
        t.acc.take_host_auth();
        t.acc.on_ready(&t.shared, &t.conn, &json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp()}));
        assert_eq!(t.acc.status(&t.conn).phase, "bound");
    };
    let path = |p: &str| {
        t.shared.net.lock().unwrap().paths.set("p", p);
    };

    // (a) 서버 원인으로 끊겼다가 자동으로 다시 붙어 묶임 + 폰도 다시 붙음 — 뒤 끝: 12.9초엔 아니고 13초에
    t.shared.set_redial_auto(true);
    path("relay");
    bind();
    assert!(t.m.poked_for_test(), "묶이면 깨운다");
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(3_000);
    assert_eq!(t.tick(), Tick::Waiting, "보통 디바운스(3초)만으로는 보내지 않는다");
    t.clock.run(9_900);
    assert_eq!(t.tick(), Tick::Waiting);
    assert_eq!(t.posts(), 1);
    t.clock.run(100);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.posts(), 2);
    assert_eq!(t.item(&c1)["path"], "relay");

    // (b) 앞 끝(0초) — 3초 디바운스와 같다
    dice.set(FixedDice::LOW);
    path("direct");
    bind();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(2_999);
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });

    // (c) 앱 시작·사람이 건 다시 붙기(켜기·계정 연결·서버 바꾸기)로 묶임 — 흩지 않는다(3초)
    dice.set(FixedDice::HIGH);
    t.shared.set_redial_auto(false);
    path("lan");
    bind();
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 }, "사람의 동작에는 지연을 넣지 않는다");

    // (d) 흩기 동안 PC 사람이 단계를 바꿈 — 흩기를 그만두고 그 바뀜 뒤 3초에(13초까지 기다리지 않는다)
    t.shared.set_redial_auto(true);
    path("relay");
    bind();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1_000);
    grants::pc_set_level(&t.conn, "p", Level::View, None).unwrap();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(2_999);
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(1);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 }, "묶인 뒤 4초 — 사람의 바뀜은 보통 디바운스");
    assert_eq!(t.item(&c1)["level"], "view");

    // (e) 주기 다시 보내기(10분 +20% = 12분)도 묶인 직후면 흩기를 지킨다
    let n = t.posts();
    t.clock.run(12 * 60_000);
    bind();
    assert_eq!(t.tick(), Tick::Waiting, "다시 보낼 때지만 묶인 직후");
    t.clock.run(12_999);
    assert_eq!(t.tick(), Tick::Waiting);
    assert_eq!(t.posts(), n);
    t.clock.run(1);
    assert!(matches!(t.tick(), Tick::Sent { .. }));
    assert_eq!(t.posts(), n + 1);

    // (f) 백오프(1번째 실패 뒤 15초 +20% = 18초)가 흩기(13초)보다 늦으면 백오프를 지킨다
    t.fake.st.lock().unwrap().force.insert("grants", err(503, "UNAVAILABLE", Value::Null));
    grants::pc_set_level(&t.conn, "p", Level::Reply, None).unwrap();
    assert!(matches!(t.settle(), Tick::Failed { status: 503, .. }));
    t.fake.st.lock().unwrap().force.clear();
    bind();
    assert_eq!(t.tick(), Tick::Backoff);
    t.clock.run(17_999);
    assert_eq!(t.tick(), Tick::Backoff);
    t.clock.run(1);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });
    assert_eq!(t.item(&c1)["level"], "reply");
}

/// 미러가 없는 실행(시험·단독)에서 묶여도 아무 일 없다 — 자동 다시 붙기 표시는 연결 스레드가 연결마다 다시 적는다
#[test]
fn mirror_bound_without_mirror_is_a_no_op() {
    let shared = Shared::new();
    shared.set_redial_auto(true);
    shared.mirror_bound();
    shared.set_redial_auto(false);
    shared.mirror_bound();
    assert!(shared.mirror().is_none());
}
