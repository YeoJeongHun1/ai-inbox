//! 폰의 세션 설정(`session_ctl_get`·`session_ctl_set` — RELAY §4-13)을 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 · xid)로 본다.
//!
//! 못 박는 것: 1) `ctl1` 은 알린 클라이언트 ∧ 기기 관리 권한 ∧ PC 설정(기본 켬)일 때만 되돌려 알리고, 알리지 않은 폰의 hello 응답은 그대로
//! 2) `ctl1` 이 없는 통로의 요청은 `unknown_method` 3) 바꾸기 → 보기 · 재전송(같은 x)은 처음 성공을 돌려주고 한 번만 적용(감사 한 줄)
//! 4) 지금 폰이 보내는 caps(15개, p2p 빌드 16개) + ctl1 이 옛 PC 상한(16)을 넘지 않는다

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::relay::ctl_rpc;

/// 폰 앱이 지금 hello 에 싣는 목록(p2p 빌드가 아닐 때 — dlgreq1 은 폰이 싣지 않는다) + ctl1
const PHONE_CAPS: [&str; 15] =
    ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1", "imgreq1", "perm1", "perm2", "cmd1", "ctl1"];
const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000c7";

fn grant_admin(c: &Connection, d: &Dev) {
    c.execute(
        "UPDATE relay_device SET can_reply = 1, can_schedule = 1, can_manage = 1, kind = 'phone', kind_confirmed = 1, can_approve = 1 WHERE pid = ?1",
        params![d.hex()],
    )
    .unwrap();
}

fn hello(r: &mut Runner, ch: i64, d: &Dev, caps: Option<Value>) -> (Session, Value) {
    let mut s = open(r, ch, d);
    let mut p = json!({"acct": ACCT});
    if let Some(c) = caps {
        p["caps"] = c;
    }
    let h = rpc(r, ch, &mut s, json!({"id": 1, "m": "hello", "p": p}));
    assert_eq!(h["ok"], true, "{h}");
    (s, h)
}

fn caps_of(h: &Value) -> Vec<String> {
    h["r"]["caps"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn phone_caps_with_ctl1_stay_within_the_old_pc_limit() {
    assert_eq!(PHONE_CAPS.len() + 1, 16, "p2p1 을 더해도 16 — 옛 PC 는 16 개 넘는 목록을 통째로 무시한다(다음 caps 는 개수를 줄인 뒤에)");
    assert_eq!(Caps::PARSE_MAX, 32);
    assert_eq!(Caps::parse(&json!(PHONE_CAPS)).unwrap().names().len(), 15);
}

/// 코노티 1.7.1 이 알리는 15개 그대로 — 기본 설정 · 기기 관리 권한 기기면 폰이 쓰는 새 통로 8개를 모두 되돌려 싣는다(PC 에만 의미가 있는
/// `focus1` 과 폰이 알리지 않은 `dlgreq1` 은 싣지 않는다). caps 를 싣지 않은 옛 폰(1.5.0·1.6.0)의 응답 caps 는 `xid1` 하나 그대로(docs/COMPAT.md §6)
#[test]
fn phone_171_caps_are_all_returned_with_default_settings() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (_, on) = hello(&mut r, 1, &admin, Some(json!(PHONE_CAPS)));
    let got = caps_of(&on);
    for want in ["sess1", "voice1", "usage1", "imgreq1", "perm1", "perm2", "cmd1", "ctl1"] {
        assert!(got.contains(&want.to_string()), "{want} 이 빠졌다: {got:?}");
    }
    assert!(!got.iter().any(|c| c == "focus1" || c == "dlgreq1" || c == "p2p1"), "알리지 않은 것·PC 전용은 싣지 않는다: {got:?}");
    let (_, old) = hello(&mut r, 2, &admin, None);
    assert!(old["r"].get("caps").is_none() || caps_of(&old) == ["xid1"], "caps 없는 옛 폰: {old}");
}

#[test]
fn hello_carries_ctl1_only_for_announcing_admin_devices() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    let reply = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (_, on) = hello(&mut r, 1, &admin, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&on).contains(&"ctl1".to_string()), "기본 켬 — 기기 관리 권한 기기에 알린다");
    let (_, without) = hello(&mut r, 2, &admin, Some(json!(&PHONE_CAPS[..14])));
    let mut want = caps_of(&on);
    want.retain(|c| c != "ctl1");
    assert_eq!(caps_of(&without), want, "ctl1 을 알리지 않으면 예전 caps 그대로");
    let (_, rep) = hello(&mut r, 3, &reply, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&rep).contains(&"ctl1".to_string()), "답 보내기만 하는 기기");
    crate::db::set_meta(&c, &format!("setting.{}", ctl_rpc::SETTING), "0").unwrap();
    let (_, off) = hello(&mut r, 4, &admin, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&off).contains(&"ctl1".to_string()), "PC 에서 끄면 알리지 않는다");
}

#[test]
fn ctl_requests_without_ctl1_are_unknown_and_set_applies_once_with_replay() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    grant_admin(&c, &d);
    c.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, '/w/app', '설정')", params![SID]).unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, Some(json!(&PHONE_CAPS[..14])));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "session_ctl_get", "p": {"sid": SID}})), unknown(2));
    assert_eq!(r.call(&d.hex(), &json!({"id": 3, "m": "session_ctl_set", "p": {"sid": SID, "field": "mode", "value": "plan"}})), (unknown(3), false), "옛 폰 재현 입구");
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(PHONE_CAPS)));
    let g = rpc(&mut r, 2, &mut s2, json!({"id": 4, "m": "session_ctl_get", "p": {"sid": SID}}));
    assert_eq!((g["ok"].as_bool(), g["r"]["agent"].as_str()), (Some(true), Some("claude")), "{g}");
    let set = json!({"id": 5, "x": "x-ctl-1", "m": "session_ctl_set", "p": {"sid": SID, "field": "effort", "value": "high"}});
    let a = rpc(&mut r, 2, &mut s2, set.clone());
    assert_eq!(a["r"]["effort"]["set"].as_str(), Some("high"), "{a}");
    let b = rpc(&mut r, 2, &mut s2, set);
    assert_eq!(a, b, "재전송은 처음 성공 그대로");
    let n: i64 = c.query_row("SELECT COUNT(*) FROM ctl_log WHERE session_id = ?1", params![SID], |x| x.get(0)).unwrap();
    assert_eq!(n, 1, "한 번만 적용");
    let bad = rpc(&mut r, 2, &mut s2, json!({"id": 6, "m": "session_ctl_set", "p": {"sid": SID, "field": "mode", "value": "yolo"}}));
    assert_eq!((bad["err"].as_str(), bad["reason_code"].as_str()), (Some("rejected"), Some("ctl_value")));
}
