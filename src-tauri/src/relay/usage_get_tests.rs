//! 폰의 구독 사용량 보기(`usage_get` — RELAY §4-8)를 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기)로 본다. 값·경로는 가짜다.
//!
//! 못 박는 것: 1) `usage1` 은 알린 클라이언트에게만 · PC 설정(표시 ∧ 폰에도)이 켜졌을 때만 되돌려 알린다(옛 폰·알리지 않은 클라이언트의 hello 응답은
//! 그대로) 2) `usage1` 이 없는 통로의 요청은 예전과 같은 `unknown_method` 3) 응답 모양(도구 순서·창·초기화 지남·관측 시각) 4) 연결 뒤 끄면
//! `rejected` + 최상위 `reason_code: usage_off` 5) 형식 · 재전송 기억에 넣지 않음 · 보기만 기기도 받음

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::usage::{self, Win};

/// 폰이 hello 에 싣는 caps(0.13.0 묶음 + usage1)
const PHONE_CAPS: [&str; 10] = ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1"];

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

/// 이 스레드의 가짜 기록 폴더 — Claude 상태줄 기록 하나 · Codex 기록 하나
fn fake_roots(name: &str, now_ms: i64) -> (usage::Roots, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("aiinbox-usage-get-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let roots = usage::Roots { tap: d.join("usage").join("claude.json"), claude_json: d.join(".claude.json"), codex: vec![d.join("sessions")] };
    let past = now_ms / 1000 - 600;
    let future = now_ms / 1000 + 3 * 86_400;
    usage::record_tap(
        &roots.tap,
        Some(Win { used: 41.0, resets_at: Some(past), at: now_ms - 3_600_000, minutes: 300 }),
        Some(Win { used: 77.5, resets_at: Some(future), at: now_ms - 3_600_000, minutes: 10_080 }),
    )
    .unwrap();
    let day = d.join("sessions").join("2026").join("10").join("10");
    std::fs::create_dir_all(&day).unwrap();
    let line = json!({"timestamp": crate::time::iso_from_ms(now_ms - 120_000), "type": "event_msg", "payload": {"type": "token_count", "rate_limits": {
        "limit_id": "codex", "primary": {"used_percent": 12.0, "window_minutes": 300, "resets_at": future - 86_400},
        "secondary": {"used_percent": 3.0, "window_minutes": 10_080, "resets_at": future}, "plan_type": "pro"}}});
    std::fs::write(day.join("rollout-2026-10-10T00-00-00-t.jsonl"), format!("{line}\n")).unwrap();
    usage::set_test_roots(Some(roots.clone()));
    (roots, d)
}

#[test]
fn hello_caps_carry_usage1_only_to_announcing_clients_while_the_pc_shares_it() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    let view = add_dev(&c, &mut id, false);
    c.execute("UPDATE relay_device SET can_reply = 0 WHERE pid = ?1", [view.hex()]).unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    // 옛 폰(caps 없음) — 응답 모양 그대로
    let (_, old) = hello(&mut r, 1, &d, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": false, "can_schedule": false}));
    // usage1 을 알리지 않은 새 폰 — 예전 caps 그대로
    let (_, h2) = hello(&mut r, 2, &d, Some(json!(["xid1", "voice1", "sess1"])));
    assert_eq!(h2["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
    // 알리면 되돌려 알린다(기본 켬)
    let (_, h3) = hello(&mut r, 3, &d, Some(json!(["xid1", "usage1"])));
    assert_eq!(h3["r"]["caps"], json!(["xid1", "usage1"]));
    let (_, h4) = hello(&mut r, 4, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(h4["r"]["caps"], json!(["xid1", "sess1", "voice1", "usage1"]));
    // 기기 권한(답 보내기)과 무관 — 보기만 기기에도
    let (_, h5) = hello(&mut r, 5, &view, Some(json!(PHONE_CAPS)));
    assert_eq!(h5["r"]["caps"], json!(["xid1", "sess1", "usage1"]));
    // PC 에서 "폰에도 보이기"를 끄면 · 표시 자체를 끄면 알리지 않는다
    crate::db::set_meta(&c, &format!("setting.{}", usage::PHONE_SETTING), "0").unwrap();
    let (_, h6) = hello(&mut r, 6, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(h6["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
    crate::db::set_meta(&c, &format!("setting.{}", usage::PHONE_SETTING), "1").unwrap();
    crate::db::set_meta(&c, &format!("setting.{}", usage::SHOW_SETTING), "0").unwrap();
    let (_, h7) = hello(&mut r, 7, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(h7["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
}

#[test]
fn usage_requests_without_usage1_on_the_channel_are_unknown_methods_like_before() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, None);
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "usage_get", "p": {}})), unknown(2), "옛 폰");
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(["xid1", "sess1", "voice1"])));
    assert_eq!(rpc(&mut r, 2, &mut s2, json!({"id": 3, "m": "usage_get", "p": {}})), unknown(3));
    // 호환 시험의 입구(옛 폰 재현 — caps 없음)도 같다 · 통로를 닫지 않는다
    assert_eq!(r.call(&d.hex(), &json!({"id": 4, "m": "usage_get", "p": {}})), (unknown(4), false));
    assert_eq!(rpc(&mut r, 2, &mut s2, json!({"id": 5, "m": "sessions", "p": {}}))["ok"], true);
}

#[test]
fn usage_get_returns_numbers_and_times_only_and_refuses_once_turned_off() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let now = chrono::Utc::now().timestamp_millis();
    let (roots, dir) = fake_roots("shape", now);
    let (mut s, _) = hello(&mut r, 1, &d, Some(json!(PHONE_CAPS)));
    let res = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "usage_get", "p": {}}));
    assert_eq!(res["ok"], true, "{res}");
    let v = &res["r"];
    assert!(crate::time::parse(v["now"].as_str().unwrap()).is_some());
    let past = now / 1000 - 600;
    let future = now / 1000 + 3 * 86_400;
    assert_eq!(
        v["tools"],
        json!([
            {"tool": "claude", "src": "statusline", "plan": null,
             "five_hour": {"used": 41.0, "resets_at": crate::time::iso_from_ms(past * 1000), "at": crate::time::iso_from_ms(now - 3_600_000), "reset": true, "minutes": 300},
             "weekly": {"used": 77.5, "resets_at": crate::time::iso_from_ms(future * 1000), "at": crate::time::iso_from_ms(now - 3_600_000), "reset": false, "minutes": 10_080}},
            {"tool": "codex", "src": "rollout", "plan": "pro",
             "five_hour": {"used": 12.0, "resets_at": crate::time::iso_from_ms((future - 86_400) * 1000), "at": crate::time::iso_from_ms(now - 120_000), "reset": false, "minutes": 300},
             "weekly": {"used": 3.0, "resets_at": crate::time::iso_from_ms(future * 1000), "at": crate::time::iso_from_ms(now - 120_000), "reset": false, "minutes": 10_080}}
        ])
    );
    // 경로·폴더 이름이 응답에 없다
    assert!(!res.to_string().contains(dir.to_string_lossy().as_ref()));
    // p 는 {} · null 만(모르는 칸은 무시) — 배열·글은 bad_request
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "usage_get"}))["ok"], true, "p 없음 = null");
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "usage_get", "p": {"later": 1}}))["ok"], true);
    let bad = rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "usage_get", "p": [1]}));
    assert_eq!((bad["err"].as_str(), bad.get("reason_code")), (Some("bad_request"), None), "{bad}");
    let big = rpc(&mut r, 1, &mut s, json!({"id": 6, "m": "usage_get", "p": {"x": "y".repeat(2_000)}}));
    assert_eq!(big["err"], "bad_request");
    // 연결 뒤 PC 에서 끄면 거절(최상위 reason_code) — 통로는 살아 있다
    crate::db::set_meta(&c, &format!("setting.{}", usage::PHONE_SETTING), "0").unwrap();
    let off = rpc(&mut r, 1, &mut s, json!({"id": 7, "m": "usage_get", "p": {}}));
    assert_eq!((off["ok"].as_bool(), off["err"].as_str(), off["reason_code"].as_str()), (Some(false), Some("rejected"), Some("usage_off")), "{off}");
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 8, "m": "sessions", "p": {}}))["ok"], true);
    // 읽기 전용 — 재전송 기억에 넣지 않는다
    assert!(!super::super::transport::XidCache::cacheable("usage_get"));
    usage::set_test_roots(None);
    drop(roots);
    let _ = std::fs::remove_dir_all(&dir);
}
