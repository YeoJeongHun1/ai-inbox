//! 폰의 작업 위임 허용·거부(`dlg_requests`·`dlg_decide` — RELAY §4-10)를 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 · xid)로 본다.
//!
//! 못 박는 것: 1) `dlgreq1` 은 알린 클라이언트 ∧ 기기 관리 권한 ∧ PC 설정일 때만 되돌려 알린다(알리지 않은 클라이언트의 hello 응답은 예전 그대로)
//! 2) `dlgreq1` 이 없는 통로의 요청은 `unknown_method` 3) 목록 → 허용은 PC 와 같은 상태 기계 · 재전송(같은 x)은 처음 성공 4) 쓰기 범위는 폰에서 거부만

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::delegate_job::{self, set_flag_in, Job, ON_CLAUDE, ON_CODEX};
use crate::relay::dlg_rpc;

const PHONE_CAPS: [&str; 12] = ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1", "imgreq1", "dlgreq1"];

fn jobs(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-dlgph-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    delegate_job::set_test_dir(Some(d.clone()));
    delegate_job::set_test_gate(None);
    set_flag_in(&d, ON_CLAUDE, true).unwrap();
    set_flag_in(&d, ON_CODEX, true).unwrap();
    d
}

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

fn pending(dir: &std::path::Path, id: &str, from: &str, scope: &str) {
    let j = Job {
        v: 1,
        id: id.into(),
        from: from.into(),
        to: if from == "claude" { "codex" } else { "claude" }.into(),
        session_id: if from == "claude" { "sess-dlgph-00001".into() } else { String::new() },
        session_name: "작업 세션".into(),
        kind: "summary".into(),
        scope: scope.into(),
        task: "세 줄로 요약해 줘".into(),
        effort: "medium".into(),
        limit_min: 10,
        state: "pending".into(),
        created_ms: chrono::Utc::now().timestamp_millis(),
        ..Job::default()
    };
    std::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec(&j).unwrap()).unwrap();
}

#[test]
fn hello_carries_dlgreq1_only_to_announcing_admin_devices_and_keeps_old_answers() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    let reply = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (_, old) = hello(&mut r, 1, &admin, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": true, "can_schedule": true}), "옛 폰 — 응답 그대로");
    // dlgreq1 을 알리지 않은 폰(이미지까지) — 예전 caps 그대로
    let (_, h2) = hello(&mut r, 2, &admin, Some(json!(&PHONE_CAPS[..11])));
    assert_eq!(h2["r"]["caps"], json!(["xid1", "claim1", "admin1", "sess1", "voice1", "usage1", "imgreq1"]));
    let (_, h3) = hello(&mut r, 3, &admin, Some(json!(PHONE_CAPS)));
    assert_eq!(h3["r"]["caps"], json!(["xid1", "claim1", "admin1", "sess1", "voice1", "usage1", "imgreq1", "dlgreq1"]));
    let (_, h4) = hello(&mut r, 4, &reply, Some(json!(PHONE_CAPS)));
    assert_eq!(h4["r"]["caps"], json!(["xid1", "sess1", "voice1", "usage1"]), "답 보내기만 하는 기기");
    crate::db::set_meta(&c, &format!("setting.{}", delegate_job::PHONE_SETTING), "0").unwrap();
    let (_, h5) = hello(&mut r, 5, &admin, Some(json!(PHONE_CAPS)));
    assert!(!h5["r"]["caps"].as_array().unwrap().contains(&json!("dlgreq1")), "PC 에서 끄면 알리지 않는다");
    assert!(h5["r"]["caps"].as_array().unwrap().contains(&json!("imgreq1")), "이미지 설정과 따로");
    assert_eq!(crate::db::get_meta(&c, &format!("dlg.caps.{}", admin.hex())).as_deref(), Some("1"));
}

#[test]
fn delegate_requests_without_dlgreq1_are_unknown_methods() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    grant_admin(&c, &d);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let _dir = jobs("unknown");
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, Some(json!(&PHONE_CAPS[..11])));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "dlg_requests", "p": {}})), unknown(2));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 3, "m": "dlg_decide", "p": {"id": "0000000000000001", "allow": false}})), unknown(3));
    assert_eq!(r.call(&d.hex(), &json!({"id": 4, "m": "dlg_requests", "p": {}})), (unknown(4), false), "옛 폰 재현 입구");
}

#[test]
fn phone_allows_through_the_same_state_machine_with_replay_and_write_is_deny_only() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("allow");
    pending(&dir, "00000000000000e1", "claude", "text");
    pending(&dir, "00000000000000e2", "codex", "write");
    let (mut s, _) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "dlg_requests", "p": {}}));
    assert_eq!(list["ok"], true, "{list}");
    let items = list["r"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let dg = items[0]["digest"].as_str().unwrap().to_string();
    assert_eq!(items[0]["task"], "세 줄로 요약해 줘");
    let allow = json!({"id": 3, "x": "x-allow-1", "m": "dlg_decide", "p": {"id": "00000000000000e1", "allow": true, "digest": dg}});
    let first = rpc(&mut r, 1, &mut s, allow.clone());
    assert_eq!(first["r"], json!({"id": "00000000000000e1", "state": "approved"}), "{first}");
    let again = rpc(&mut r, 1, &mut s, allow);
    assert_eq!(again["r"], first["r"], "재전송은 처음 성공");
    let j = delegate_job::read_job(&dir, "00000000000000e1").unwrap();
    assert_eq!((j.state.as_str(), j.decided_by.as_deref(), j.decided_dev.as_deref()), ("approved", Some("phone"), Some(a.hex().as_str())));
    let wdg = items[1]["digest"].as_str().unwrap().to_string();
    let w = rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "dlg_decide", "p": {"id": "00000000000000e2", "allow": true, "digest": wdg}}));
    assert_eq!((w["err"].as_str(), w["reason_code"].as_str()), (Some("rejected"), Some("dlg_pc_only")), "{w}");
    let d = rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "dlg_decide", "p": {"id": "00000000000000e2", "allow": false}}));
    assert_eq!(d["r"]["state"], "denied");
    let _ = dlg_rpc::METHODS;
}
