//! 세션 스킬의 화면 옮기기(`{"ev":"focus"}` — RELAY.md §4-5) 시험. 가짜 중계 위의 실제 코어 루프(네트워크 없음).
//!
//! 못 박는 것: 1) 알림은 **그 기기의 `focus1` 통로에만** 간다(다른 기기·옛 폰 0) 2) 바이트 꼴 `{"ev":"focus","sid","rid"}`
//! 3) 연결된 기기 표(`Shared::phones`)는 인사를 마친 통로만·능력 그대로 4) 연결이 끝나면 표가 비고 남은 알림은 버린다.
//! 변이 검사: `send_focus` 의 기기 조건을 빼면 2번 폰이 알림을 받아 빨개지고, caps 조건을 빼면 옛 폰 행이 빨개진다.

use super::net_tests::{add_dev, Pc, Phone};
use super::*;
use crate::relay::FocusEvent;

fn wait_phones(pc: &Pc, want: usize) -> HashMap<String, bool> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let m = pc.shared.phones.lock().unwrap().clone();
        if m.len() == want || Instant::now() > until {
            return m;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `wait` 동안 PC 가 보낸 통로 프레임을 통로별로 풀어 모은다(통로마다 Noise 순서를 지킨다)
fn drain(pc: &mut Pc, phones: &mut [&mut Phone], wait: Duration) -> HashMap<i64, Vec<Vec<u8>>> {
    let until = Instant::now() + wait;
    let mut out: HashMap<i64, Vec<Vec<u8>>> = HashMap::new();
    while let Some(t) = pc.next(until.saturating_duration_since(Instant::now())) {
        let v: Value = serde_json::from_str(&t).unwrap();
        if v["t"] != "d" {
            continue;
        }
        let ch = v["ch"].as_i64().unwrap();
        if let Some(ph) = phones.iter_mut().find(|p| p.ch == ch) {
            if let Some(m) = ph.sess.open(&unb64(v["d"].as_str().unwrap()).unwrap()).unwrap() {
                out.entry(ch).or_default().push(m);
            }
        }
    }
    out
}

#[test]
fn focus_goes_only_to_the_named_phone_that_announced_focus1() {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(
        move |c, id| {
            for _ in 0..3 {
                dtx.send(add_dev(c, id, true)).unwrap();
            }
        },
        |_| {},
    );
    let (new1, new2, old) = (drx.recv().unwrap(), drx.recv().unwrap(), drx.recv().unwrap());
    pc.next(Duration::from_secs(5)).unwrap();
    pc.inject(r#"{"t":"ready","room":"R"}"#);
    let mut p1 = Phone::connect(&mut pc, 1, &new1);
    let mut p2 = Phone::connect(&mut pc, 2, &new2);
    let mut p3 = Phone::connect(&mut pc, 3, &old);
    // 인사 전에는 표에 없다
    assert!(pc.shared.phone_focus(&new1.hex()).is_none());
    assert_eq!(p1.call(&mut pc, "hello", json!({"name": "새 폰", "acct": "0123456789abcdef", "caps": ["xid1", "focus1"]}))["ok"], true);
    assert_eq!(p2.call(&mut pc, "hello", json!({"name": "새 폰 2", "acct": "0123456789abcdef", "caps": ["focus1"]}))["ok"], true);
    // 옛 폰(caps 없음) — hello 응답은 예전 바이트 그대로(PC 는 focus1 을 알리지 않는다)
    let hello = p3.call_text(&mut pc, "hello", json!({"name": "옛 폰", "app": "1.6.0", "acct": "0123456789abcdef"}));
    assert_eq!(hello, r#"{"id":1,"ok":true,"r":{"desktop":"PC","version":"t","can_reply":true,"can_manage":true,"can_schedule":false}}"#);
    let m = wait_phones(&pc, 3);
    assert_eq!(m.get(&new1.hex()), Some(&true));
    assert_eq!(m.get(&new2.hex()), Some(&true));
    assert_eq!(m.get(&old.hex()), Some(&false), "옛 폰은 연결돼 있지만 focus1 이 없다");

    // 1번 폰에 하나, 옛 폰에 하나 — 1번 폰만 받는다(옛 폰에 걸린 것은 보내지 않는다)
    pc.shared.push_focus(FocusEvent { pid: new1.hex(), sid: "sess-focus-0002".into(), rid: "rid-focus-0001".into() });
    pc.shared.push_focus(FocusEvent { pid: old.hex(), sid: "sess-focus-0002".into(), rid: "rid-focus-0003".into() });
    let got = drain(&mut pc, &mut [&mut p1, &mut p2, &mut p3], Duration::from_millis(1200));
    assert_eq!(got.get(&1), Some(&vec![br#"{"ev":"focus","sid":"sess-focus-0002","rid":"rid-focus-0001"}"#.to_vec()]));
    assert!(!got.contains_key(&2), "다른 기기에는 가지 않는다: {:?}", got.get(&2));
    assert!(!got.contains_key(&3), "옛 폰에는 가지 않는다: {:?}", got.get(&3));

    // 연결이 끝나면 표가 비고 남은 알림은 버린다
    pc.shared.push_focus(FocusEvent { pid: new2.hex(), sid: "s".into(), rid: "r".into() });
    pc.stop().unwrap();
    assert!(pc.shared.phones.lock().unwrap().is_empty());
    assert!(pc.shared.focus_out.lock().unwrap().is_empty());
}

#[test]
fn closing_a_channel_drops_the_phone_from_the_table() {
    let (dtx, drx) = mpsc::channel();
    let mut pc = Pc::start(move |c, id| dtx.send(add_dev(c, id, true)).unwrap(), |_| {});
    let dev = drx.recv().unwrap();
    pc.next(Duration::from_secs(5)).unwrap();
    pc.inject(r#"{"t":"ready","room":"R"}"#);
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    ph.call(&mut pc, "hello", json!({"name": "x", "acct": "0123456789abcdef", "caps": ["focus1"]}));
    assert_eq!(wait_phones(&pc, 1).get(&dev.hex()), Some(&true));
    pc.inject(r#"{"t":"close","ch":1}"#);
    assert!(wait_phones(&pc, 0).is_empty(), "닫힌 통로의 기기는 표에서 빠진다");
    pc.stop().unwrap();
}

#[test]
fn focus_frame_has_a_fixed_shape_and_caps_parse_knows_focus1() {
    let ev = FocusEvent { pid: "aa".into(), sid: "sess-x-0001".into(), rid: "rid-1".into() };
    assert_eq!(ev.frame(), r#"{"ev":"focus","sid":"sess-x-0001","rid":"rid-1"}"#);
    let c = super::p2p::Caps::parse(&json!(["focus1", "nope"])).unwrap();
    assert!(c.has(super::p2p::Caps::FOCUS1));
    assert_eq!(c.names(), vec!["focus1"]);
}
