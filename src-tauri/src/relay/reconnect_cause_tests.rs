//! 몰린 재연결 흩기를 사람의 동작·이 PC 쪽 원인과 가른다(난수원·가짜 시계·실제 끊김 신호).
//!
//! 1. 첫 다시 붙기 흩기(1~10초)는 서버 원인(bye · 닫기 프레임 · 닫기 절차 없는 끊김 · HTTP 오류 · 연결 거부)일 때만 — 이 PC 쪽 원인(잠자기 복귀 ·
//!    망 끊김 · 보내기 실패 · 소켓 리셋 · 주소 찾기 실패)은 1초 ±20%, 어느 쪽인지 모르면(무응답 · 시간 초과) 흩는다
//! 2. 연결 스레드가 끊김 신호를 모은다 — 소켓 끊김 · bye · 무응답 · 보내기 실패(소켓이 먼저 끊겼으면 그 신호)
//! 3. 잠자기에서 깨어난 직후의 끊김은 이 PC 쪽 원인(두 시계가 같은 Windows 는 틱 간격으로)
//! 4. 서버 신호 `env_reactivated` 는 사람의 다시 붙기(`kick` — 곧바로)가 아니다 — 0~5초 고르게 흩어 다시 붙고, 그 연결은 자동이라 첫 미러도 +0~10초

use std::io::ErrorKind as K;

use super::account_tests::ulid;
use super::net_tests::{hooks, runner_fixture};
use super::mirror_tests::pc;
use super::device_guard_tests::runner;
use super::*;
use crate::relay::account::REACTIVATED_SPREAD;
use crate::relay::clock::{Dice, FakeClock, FixedDice, Stamp};
use crate::relay::grants::Level;
use crate::relay::mirror::Tick;

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ── 1. 첫 다시 붙기 — 서버 원인일 때만 흩는다 ─────────────────────────────────

#[test]
fn first_redial_spreads_only_when_the_server_cut_the_connection() {
    let server = [Cut::Bye, Cut::CloseFrame, Cut::PeerClosed, Cut::Http(503), Cut::Http(502), Cut::Http(429), Cut::Io(K::ConnectionRefused), Cut::Flood];
    for c in server {
        assert!(first_redial_spread(Some(c), false).0, "서버 원인 {c:?} — 흩는다");
        assert!(!first_redial_spread(Some(c), true).0, "깨어난 직후의 {c:?} — 잠자기 탓(이 PC)");
    }
    let local = [
        Cut::SendFailed,
        Cut::Dns,
        Cut::Io(K::ConnectionReset),
        Cut::Io(K::ConnectionAborted),
        Cut::Io(K::BrokenPipe),
        Cut::Io(K::NotConnected),
        Cut::Io(K::NetworkUnreachable),
        Cut::Io(K::NetworkDown),
        Cut::Io(K::HostUnreachable),
        Cut::Io(K::AddrNotAvailable),
    ];
    for c in local {
        assert!(!first_redial_spread(Some(c), false).0, "이 PC 쪽 원인 {c:?} — 곧바로");
    }
    // 어느 쪽인지 모르면 흩는다(보수적) — 사유를 남긴다
    for c in [None, Some(Cut::Unknown), Some(Cut::Io(K::TimedOut)), Some(Cut::Io(K::Other))] {
        let (spread, why) = first_redial_spread(c, false);
        assert!(spread, "{c:?}");
        assert!(why.contains("모름"), "{c:?}: {why}");
    }
    assert!(!first_redial_spread(None, true).0, "잠자기 복귀는 모르는 신호보다 앞선다");
    // 실제 기다림 — 서버 원인 1~10초 · 이 PC 원인 0.8~1.2초(노트북을 연 직후 평균 5.5초 늦던 것)
    let (lo, hi) = (FixedDice::new(FixedDice::LOW), FixedDice::new(FixedDice::HIGH));
    let wait = |c: Cut, woke: bool, d: &dyn Dice| redial_wait(1, 0, first_redial_spread(Some(c), woke).0, d);
    assert_eq!(wait(Cut::CloseFrame, false, &*hi), s(10));
    assert_eq!(wait(Cut::Http(503), false, &*lo), s(1));
    assert_eq!(wait(Cut::Io(K::ConnectionReset), false, &*hi), ms(1200));
    assert_eq!(wait(Cut::SendFailed, false, &*lo), ms(800));
    assert_eq!(wait(Cut::PeerClosed, true, &*hi), ms(1200), "깨어난 직후");
    // 둘째부터는 원인과 무관하게 2·4…30초 ±20% 그대로
    assert_eq!(redial_wait(2, 0, first_redial_spread(Some(Cut::Bye), false).0, &*hi), ms(2400));
    assert_eq!(redial_wait(2, 0, first_redial_spread(Some(Cut::SendFailed), false).0, &*hi), ms(2400));
}

// ── 2. 연결 스레드가 끊김 신호를 모은다 ─────────────────────────────────────

/// 보내기가 늘 이 오류로 실패하는(또는 성공하는) 중계
struct Sink(Option<String>);
impl RelaySink for Sink {
    fn send_text(&mut self, _: String) -> Result<(), String> {
        match &self.0 {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
    fn close(&mut self) {}
}

/// 사건을 미리 넣어 두고 중계 연결 하나를 돌린다 → (결과, 모은 끊김 신호)
fn run_until_drop(events: Vec<Inbound>, send_err: Option<&str>) -> (Result<(), String>, Option<Cut>) {
    let (shared, c, id) = runner_fixture();
    db::set_meta(&c, "relay.enabled", "1").unwrap();
    db::set_meta(&c, "relay.env", crate::relay::TEST_ENV).unwrap();
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (tx, rx) = mpsc::channel();
    for e in events {
        tx.send(e).unwrap();
    }
    let out = r.session_with(Box::new(Sink(send_err.map(str::to_string))), tx, rx);
    (out, r.watch.cut)
}

#[test]
fn the_connection_thread_collects_the_drop_signal() {
    // 소켓이 리셋됨(잠자기 뒤 서버가 연결을 잊음) — 이 PC 쪽
    let (out, cut) = run_until_drop(vec![Inbound::RelayDown("연결 끊김: reset".into(), Cut::Io(K::ConnectionReset))], None);
    assert!(out.is_err());
    assert_eq!(cut, Some(Cut::Io(K::ConnectionReset)));
    // 서버가 bye 로 끝냄 — 서버 쪽
    let (out, cut) = run_until_drop(vec![Inbound::RelayText(r#"{"t":"bye","code":"restart"}"#.into())], None);
    assert_eq!(out.unwrap_err(), "중계가 연결을 끝냄: restart");
    assert_eq!(cut, Some(Cut::Bye));
    // 보내기가 먼저 실패했는데 소켓 쪽이 끊김 신호(서버 닫기 프레임)를 남겼다 — 그 신호를 쓴다
    let (out, cut) = run_until_drop(vec![Inbound::RelayDown("중계가 연결을 닫음".into(), Cut::CloseFrame)], Some("보내기 실패: 연결 끊김"));
    assert_eq!(out.unwrap_err(), "보내기 실패: 연결 끊김");
    assert_eq!(cut, Some(Cut::CloseFrame));
    // 보내기 대기열이 비지 않아 실패(소켓 신호 없음) — 보내기 실패(이 PC 쪽)
    let (_, cut) = run_until_drop(vec![], Some("보내기 실패: 시간 초과(보내기 대기열이 비지 않음)"));
    assert_eq!(cut, Some(Cut::SendFailed));
    // 그 밖의 오류는 신호 없음 → 모름(흩는다)
    let (_, cut) = run_until_drop(vec![Inbound::RelayText("{not json".into())], None);
    assert_eq!(cut, None);
    assert!(first_redial_spread(cut, false).0);
}

// ── 3. 잠자기 복귀 ──────────────────────────────────────────────────────────

/// 노트북을 덮었다 열면 그 뒤 [`WAKE_WINDOW`](깨어 있는 시간) 안의 끊김은 잠자기 탓 — 루프 틱 사이의 잠자기를 본다
#[test]
fn a_drop_right_after_waking_is_a_local_cause() {
    let c = FakeClock::new(1_800_000_000_000);
    let mut w = Watch::default();
    w.beat(&*c);
    c.run(500);
    w.beat(&*c);
    assert!(!w.woke_recently(&*c), "깨어 있는 동안");
    c.sleep(3_600_000);
    w.beat(&*c);
    assert!(w.woke_recently(&*c), "덮었다 연 직후");
    c.run(WAKE_WINDOW.as_millis() as i64 - 1);
    assert!(w.woke_recently(&*c));
    c.run(1);
    assert!(!w.woke_recently(&*c), "깨어난 지 오래 — 다시 서버 신호로 가른다");
    // 두 단조 시계가 같은 곳(Windows — Instant 가 잠자기도 센다): 틱 사이가 20초 넘게 벌어지면 잠든 것으로
    let t = Stamp::now(&*c);
    c.run(25_000);
    assert!(t.woke_by(&*c, false));
    assert!(!t.woke_by(&*c, true), "두 시계가 따로 있으면 깨어 있던 25초는 잠자기가 아니다");
    let t = Stamp::now(&*c);
    c.run(500);
    assert!(!t.woke_by(&*c, false));
}

// ── 4. 서버 신호 env_reactivated ────────────────────────────────────────────

/// 서버가 정지를 풀면(`note env_reactivated`) 다시 붙어 env 로 묶는데, 사람의 다시 붙기(`kick` — 곧바로)가 아니라 0~5초 고르게 흩는다(폰이 붙어
/// 있어도 — 정지가 풀린 계정 기기가 다시 들어와야 한다). 그 다시 붙기는 자동이라 묶인 직후 첫 미러도 3초 + 0~10초(뒤 끝 13초)
#[test]
fn env_reactivated_spreads_the_reconnect_and_is_not_a_human_kick() {
    let t = pc("t14-react");
    let dice = FixedDice::new(FixedDice::HIGH);
    *t.acc.test_dice.lock().unwrap() = Some(dice.clone() as Arc<dyn Dice>);
    *t.m.test_dice.lock().unwrap() = Some(dice.clone() as Arc<dyn Dice>);
    let env = t.acc.file().unwrap().env_id;
    let bind = || {
        t.acc.prepare_host_auth(&t.shared, &t.conn);
        t.acc.take_host_auth();
        t.acc.on_ready(&t.shared, &t.conn, &json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp()}));
        assert_eq!(t.acc.status(&t.conn).phase, "bound");
    };
    let c1 = ulid();
    t.account_dev("p", &c1, (1, 0, 0), "phone", 1, Level::Reply);
    bind();
    assert_eq!(t.settle(), Tick::Sent { n: 1, ignored: 0 });
    t.shared.kick.store(false, Ordering::SeqCst); // 계정 연결(사람)이 건 kick 은 지난 일
    assert_eq!(REACTIVATED_SPREAD, s(5));

    // (a) 뒤 끝 5초 — 4.999초엔 아니고 5초에, 한 번만
    t.acc.on_note(&t.shared, &t.conn, "env_suspended");
    t.acc.on_note(&t.shared, &t.conn, "env_reactivated");
    assert!(!t.shared.kick.load(Ordering::SeqCst), "서버 신호는 사람의 다시 붙기(곧바로)가 아니다");
    assert_eq!(t.acc.status(&t.conn).phase, "linked");
    t.clock.run(4_999);
    assert!(!t.acc.rebind_due(2), "5초 전에는 아님");
    t.clock.run(1);
    assert!(t.acc.rebind_due(2), "5초에는 다시 붙는다(폰 2대가 붙어 있어도)");
    assert!(!t.acc.rebind_due(2), "한 번만");

    // 연결 스레드: 정상 끝 → kick 이 없으니 다음 연결은 자동 → 묶인 직후 첫 미러는 3초 + 0~10초(뒤 끝 13초)
    t.shared.set_redial_auto(redial_is_auto(&t.shared));
    t.shared.net.lock().unwrap().paths.set("p", "relay");
    bind();
    assert_eq!(t.tick(), Tick::Waiting);
    t.clock.run(12_999);
    assert_eq!(t.tick(), Tick::Waiting, "자동 다시 붙기 — 보통 디바운스(3초)만으로는 보내지 않는다");
    t.clock.run(1);
    assert_eq!(t.tick(), Tick::Sent { n: 1, ignored: 0 });

    // (b) 앞 끝 0초 — 곧바로(다음 틱)
    dice.set(FixedDice::LOW);
    t.acc.on_note(&t.shared, &t.conn, "env_reactivated");
    assert!(t.acc.rebind_due(2));

    // (c) 그 사이 다른 까닭으로 새 연결이 시작되면(새 host 가 env 를 다시 싣는다) 걸어 둔 다시 붙기는 버린다
    bind();
    dice.set(FixedDice::HIGH);
    t.acc.on_note(&t.shared, &t.conn, "env_reactivated");
    t.acc.prepare_host_auth(&t.shared, &t.conn);
    t.acc.take_host_auth();
    t.clock.run(10_000);
    assert!(!t.acc.rebind_due(2), "새 연결이 이미 다시 붙었다");
}
