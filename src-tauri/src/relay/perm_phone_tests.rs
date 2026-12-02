//! 폰의 허용 확인·질문 답(`prompt_list`·`prompt_decide` — RELAY §4-11)을 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 · xid)로 본다.
//!
//! 못 박는 것: 1) `perm1` 은 알린 클라이언트 ∧ 기기 관리 권한 ∧ PC 설정(기본 꺼짐)일 때만 되돌려 알린다(옛 폰의 hello 응답은 그대로)
//! 2) `perm1` 이 없는 통로의 요청은 `unknown_method` 3) 목록 → 허용은 PC 화면과 같은 상태 기계 · 재전송(같은 x)은 처음 성공 · 늦은 쪽은 `perm_closed`

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::prompt::{self, Req};
use crate::relay::perm_rpc;

const PHONE_CAPS: [&str; 13] = ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1", "imgreq1", "dlgreq1", "perm1"];
const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000e1";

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

fn prompts(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-permph-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    perm_rpc::set_test_dir(Some(d.clone()));
    d
}

/// 훅이 쓰는 것과 같은 요청 파일 → 앱 대기열
fn waiting(c: &Connection, dir: &std::path::Path, input: &str) -> Req {
    let now = chrono::Utc::now().timestamp_millis();
    let id = super::hex(&super::random::<16>());
    let canonical = prompt::canonical("allow", "Bash", input, "/w/shop", SID, "");
    let r = Req {
        v: 1,
        digest: prompt::digest_of(&canonical),
        id: id.clone(),
        nonce: super::hex(&super::random::<32>()),
        canonical,
        kind: "allow".into(),
        session_id: SID.into(),
        tool_name: "Bash".into(),
        tool_use_id: String::new(),
        mode: Some("bypassPermissions".into()),
        cwd: "/w/shop".into(),
        transcript_path: None,
        transcript_start: None,
        agent_id: None,
        agent_type: None,
        agent_shape: None,
        hook_pid: std::process::id(),
        claude_pid: None,
        created_ms: now,
        expires_ms: now + 3_600_000,
        suggestions: None,
    };
    prompt::write_atomic(&prompt::file(dir, &id, "req"), &serde_json::to_vec(&r).unwrap()).unwrap();
    prompt::tick(c, dir, now, &|_| true);
    r
}

fn caps_of(h: &Value) -> Vec<String> {
    h["r"]["caps"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

#[test]
fn hello_carries_perm1_only_when_the_pc_setting_is_on_for_admin_devices() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    let reply = add_dev(&c, &mut id, false);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (_, old) = hello(&mut r, 1, &admin, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": true, "can_schedule": true}), "옛 폰 — 응답 그대로");
    let (_, dflt) = hello(&mut r, 2, &admin, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&dflt).contains(&"perm1".to_string()), "저장값 없음 = 기본 켬 — 기기 관리 권한 기기에 알린다");
    crate::db::set_meta(&c, &format!("setting.{}", perm_rpc::SETTING), "0").unwrap();
    let (_, off) = hello(&mut r, 3, &admin, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&off).contains(&"perm1".to_string()), "사용자가 끔 — 알리지 않는다");
    assert!(caps_of(&off).contains(&"dlgreq1".to_string()), "다른 caps 는 그대로");
    crate::db::set_meta(&c, &format!("setting.{}", perm_rpc::SETTING), "1").unwrap();
    let (_, on) = hello(&mut r, 4, &admin, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&on).contains(&"perm1".to_string()));
    let (_, without) = hello(&mut r, 5, &admin, Some(json!(&PHONE_CAPS[..12])));
    assert!(!caps_of(&without).contains(&"perm1".to_string()), "알리지 않은 클라이언트");
    assert_eq!(caps_of(&without), caps_of(&off), "perm1 을 알리지 않으면 예전 caps 그대로");
    let (_, rep) = hello(&mut r, 6, &reply, Some(json!(PHONE_CAPS)));
    assert!(!caps_of(&rep).contains(&"perm1".to_string()), "답 보내기만 하는 기기");
    assert_eq!(crate::db::get_meta(&c, &format!("perm.caps.{}", admin.hex())).as_deref(), Some("0"), "마지막 인사가 perm1 없음");
}

#[test]
fn prompt_requests_without_perm1_are_unknown_methods() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    grant_admin(&c, &d);
    crate::db::set_meta(&c, &format!("setting.{}", perm_rpc::SETTING), "1").unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let _dir = prompts("unknown");
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, Some(json!(&PHONE_CAPS[..12])));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "prompt_list", "p": {}})), unknown(2));
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 3, "m": "prompt_decide", "p": {"id": "0".repeat(32), "decision": "deny"}})), unknown(3));
    assert_eq!(r.call(&d.hex(), &json!({"id": 4, "m": "prompt_list", "p": {}})), (unknown(4), false), "옛 폰 재현 입구");
    perm_rpc::set_test_dir(None);
}

#[test]
fn phone_allows_through_the_same_state_machine_with_replay() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    crate::db::set_meta(&c, &format!("setting.{}", perm_rpc::SETTING), "1").unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = prompts("allow");
    let req = waiting(&c, &dir, r#"{"command":"cd /tmp/junk && rm -rf sub/*"}"#);
    let (mut s, hh) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    assert!(caps_of(&hh).contains(&"perm1".to_string()));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "prompt_list", "p": {}}));
    assert_eq!(list["ok"], true, "{list}");
    let it = &list["r"]["items"][0];
    assert_eq!((it["id"].as_str(), it["grade"].as_str(), it["phone_ok"].as_bool()), (Some(req.id.as_str()), Some("C"), Some(true)));
    // 폰은 자기가 그린 칸으로 digest 를 다시 계산한다
    let dg = perm_rpc::digest(&req.id, "allow", it["tool"].as_str().unwrap(), it["cwd"].as_str().unwrap(), it["args"].as_str().unwrap());
    assert_eq!(it["digest"].as_str(), Some(dg.as_str()));
    let allow = json!({"id": 3, "x": "x-perm-1", "m": "prompt_decide", "p": {"id": req.id, "decision": "allow", "digest": dg}});
    let first = rpc(&mut r, 1, &mut s, allow.clone());
    assert_eq!(first["r"], json!({"id": req.id, "state": "answered"}), "{first}");
    let again = rpc(&mut r, 1, &mut s, allow);
    assert_eq!(again["r"], first["r"], "재전송은 처음 성공");
    let res: prompt::Res = serde_json::from_slice(&std::fs::read(prompt::file(&dir, &req.id, "res")).unwrap()).unwrap();
    assert_eq!((res.decision.as_str(), res.nonce.as_str()), ("allow", req.nonce.as_str()), "훅이 읽는 응답 파일 — PC 화면과 같은 규격");
    let late = rpc(&mut r, 1, &mut s, json!({"id": 4, "x": "x-perm-2", "m": "prompt_decide", "p": {"id": req.id, "decision": "deny"}}));
    assert_eq!((late["err"].as_str(), late["reason_code"].as_str()), (Some("rejected"), Some("perm_closed")), "{late}");
    assert!(shared.perm_decided.load(std::sync::atomic::Ordering::SeqCst) >= 1, "PC 화면을 다시 그리게 알린다");
    perm_rpc::set_test_dir(None);
    let _ = std::fs::remove_dir_all(&dir);
}
