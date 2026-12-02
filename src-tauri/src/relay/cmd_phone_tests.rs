//! 폰의 세션 명령(`cmd_list`·`cmd_run` — RELAY §4-12)을 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 · xid)로 본다.
//!
//! 못 박는 것: 1) `cmd1` 은 알린 클라이언트 ∧ 기기 관리 권한 ∧ PC 설정(기본 켬)일 때만 되돌려 알린다(옛 폰·알리지 않은 폰의 hello 응답은 그대로)
//! 2) `cmd1` 이 없는 통로의 요청은 `unknown_method` 3) 목록 → 실행 · 재전송(같은 x)은 처음 성공을 돌려주고 **한 번만 돈다**(가짜 환경 — 실제 claude 를 띄우지 않는다)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::relay::cmd_rpc;
use crate::slash::{Env, Probe};

const PHONE_CAPS: [&str; 14] =
    ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1", "imgreq1", "dlgreq1", "perm1", "cmd1"];
const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000f1";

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

/// 가짜 실행 환경 — 끝난 세션 하나 · 돌린 수만 센다
struct Fake {
    folder: std::path::PathBuf,
    ran: AtomicUsize,
}

impl Env for Fake {
    fn probe(&self, _: &Connection, _: &str) -> Probe {
        Probe { exists: true, folder: Some(self.folder.clone()), last: "3".into(), name: "세션".into(), running: crate::slash::running(SID), ..Default::default() }
    }
    fn stop_bg(&self, _: &str) -> bool {
        true
    }
    fn quiet(&self, _: &str) -> bool {
        true
    }
    fn exec(&self, _: &std::path::Path, args: &[String], _: Duration) -> crate::slash::ExecOut {
        assert_eq!(args.last().map(String::as_str), Some("/compact"));
        self.ran.fetch_add(1, Ordering::SeqCst);
        let line = format!(r#"{{"type":"system","subtype":"compact_boundary","session_id":"{SID}","compact_metadata":{{"pre_tokens":900,"post_tokens":100}}}}"#);
        Ok((Some(0), line.into_bytes()))
    }
}

#[test]
fn hello_carries_cmd1_only_for_announcing_admin_devices() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    let reply = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (_, old) = hello(&mut r, 1, &admin, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": true, "can_schedule": true}), "옛 폰 — 응답 그대로");
    let (_, on) = hello(&mut r, 2, &admin, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&on).contains(&"cmd1".to_string()), "기본 켬 — 기기 관리 권한 기기에 알린다");
    let (_, without) = hello(&mut r, 3, &admin, Some(json!(&PHONE_CAPS[..13])));
    assert!(!caps_of(&without).contains(&"cmd1".to_string()), "알리지 않은 클라이언트");
    let mut want = caps_of(&on);
    want.retain(|c| c != "cmd1");
    assert_eq!(caps_of(&without), want, "cmd1 을 알리지 않으면 예전 caps 그대로");
    let (_, rep) = hello(&mut r, 4, &reply, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&rep).contains(&"cmd1".to_string()), "답 보내기만 하는 기기");
    crate::db::set_meta(&c, &format!("setting.{}", cmd_rpc::SETTING), "0").unwrap();
    let (_, off) = hello(&mut r, 5, &admin, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&off).contains(&"cmd1".to_string()), "PC 에서 끄면 알리지 않는다");
}

#[test]
fn cmd_requests_without_cmd1_are_unknown_methods() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    grant_admin(&c, &d);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, Some(json!(&PHONE_CAPS[..13])));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "cmd_list", "p": {"sid": SID}})), unknown(2));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 3, "m": "cmd_run", "p": {"sid": SID, "cmd": "compact", "digest": "0".repeat(64)}})), unknown(3));
    assert_eq!(r.call(&d.hex(), &json!({"id": 4, "m": "cmd_list", "p": {"sid": SID}})), (unknown(4), false), "옛 폰 재현 입구");
}

#[test]
fn phone_lists_then_runs_once_with_replay() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    c.execute("INSERT OR IGNORE INTO session (id, project_dir, live_name) VALUES (?1, '/w/app', '세션')", params![SID]).unwrap();
    let folder = std::env::temp_dir().join(format!("aiinbox-cmdph-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let fake = Arc::new(Fake { folder: folder.clone(), ran: AtomicUsize::new(0) });
    *shared.slash_env.lock().unwrap() = Some(fake.clone());
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, hh) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&hh).contains(&"cmd1".to_string()));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "cmd_list", "p": {"sid": SID}}));
    assert_eq!(list["ok"], true, "{list}");
    assert_eq!(list["r"]["cmds"][0], json!({"cmd": "compact", "ok": true}));
    assert_eq!(list["r"]["cmds"][1], json!({"cmd": "clear", "ok": true}), "비우기도 기본 켬(저장값 없을 때)");
    // 사용자가 비우기를 끄면 그 값을 따른다
    crate::db::set_meta(&c, &format!("setting.{}", cmd_rpc::SETTING_CLEAR), "0").unwrap();
    let list = rpc(&mut r, 1, &mut s, json!({"id": 20, "m": "cmd_list", "p": {"sid": SID}}));
    assert_eq!(list["r"]["cmds"][1]["why"], "cmd_off", "사용자가 끈 비우기");
    // 폰은 자기가 그린 칸으로 digest 를 계산한다
    let dg = cmd_rpc::digest(SID, "compact", list["r"]["last"].as_str().unwrap());
    let run = json!({"id": 3, "x": "x-cmd-1", "m": "cmd_run", "p": {"sid": SID, "cmd": "compact", "digest": dg}});
    let first = rpc(&mut r, 1, &mut s, run.clone());
    assert_eq!(first["r"], json!({"sid": SID, "cmd": "compact", "state": "running"}), "{first}");
    let again = rpc(&mut r, 1, &mut s, run);
    assert_eq!(again["r"], first["r"], "재전송은 처음 성공");
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while crate::slash::running(SID) {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fake.ran.load(Ordering::SeqCst), 1, "재전송은 다시 돌지 않는다");
    let after = rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "cmd_list", "p": {"sid": SID}}));
    assert_eq!((after["r"]["job"]["phase"].as_str(), after["r"]["job"]["mine"].as_bool(), after["r"]["job"]["post"].as_i64()), (Some("done"), Some(true), Some(100)));
    // 다른 x 로 다시 — 같은 세션 2분 안이라 거절(두 번 누름 방지)
    let late = rpc(&mut r, 1, &mut s, json!({"id": 5, "x": "x-cmd-2", "m": "cmd_run", "p": {"sid": SID, "cmd": "compact", "digest": dg}}));
    assert_eq!((late["err"].as_str(), late["reason_code"].as_str()), (Some("rejected"), Some("cmd_limit")), "{late}");
    *shared.slash_env.lock().unwrap() = None;
    let _ = std::fs::remove_dir_all(&folder);
}
