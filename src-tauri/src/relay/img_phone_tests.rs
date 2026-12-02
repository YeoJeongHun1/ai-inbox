//! 폰의 이미지 위임 허용·거부(`img_requests`·`img_decide` — RELAY §4-9)를 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 · xid)로 본다.
//! 요청은 MCP 쪽 함수(`image_job::submit`)가 쓴 파일을 앱 쪽 함수(`drain`)가 거둔 것 — 폴더는 이 스레드의 임시 폴더다.
//!
//! 못 박는 것: 1) `imgreq1` 은 알린 클라이언트 ∧ 기기 관리 권한 ∧ PC 설정일 때만 되돌려 알린다(옛 폰·알리지 않은 클라이언트의 hello 응답은 그대로)
//! 2) `imgreq1` 이 없는 통로의 요청은 예전과 같은 `unknown_method` 3) 목록은 글 전문·크기·과금 줄 · 허용은 PC 와 같은 상태 기계(먼저 답한 쪽만)
//! 4) 재전송(같은 x)은 처음 성공 · 자격은 요청마다 다시 5) 계정 기기의 텍스트 전용 중계에서도 된다(가장 큰 목록이 예산 안)
//! 6) 격리 왕복: MCP 도구 → 앱 → 폰 허용 → 가짜 `codex` 실행 → 도구 응답(실제 이미지 생성·과금 없음)

use super::device_guard_tests::runner;
use super::net_tests::{add_dev, make_account, open, permit_for, rpc, runner_fixture, Dev, ACCT};
use super::*;
use crate::image_job::{self, Req, SessionInfo};
use crate::relay::img_rpc;

/// 폰이 hello 에 싣는 caps(0.13.0 묶음 + usage1 + imgreq1)
const PHONE_CAPS: [&str; 11] = ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1", "usage1", "imgreq1"];
const SID: &str = "sess-imgph-00001";

fn jobs(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-imgph-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    image_job::set_test_dir(Some(d.clone()));
    image_job::set_test_billing(None);
    d
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn known(_: &str) -> Option<SessionInfo> {
    Some(SessionInfo { name: "작업 세션".into(), codex: false })
}

fn request(dir: &std::path::Path, id: &str, sid: &str, prompt: &str, at: i64) {
    image_job::submit(dir, &Req { v: 1, id: id.into(), session_id: sid.into(), verified: true, prompt: prompt.into(), size: "1536x1024".into(), out_name: "cover".into(), at }).unwrap();
    image_job::drain(dir, at, &known);
}

/// PC 앞의 사람이 기기 관리 권한까지 준 기기(답·예약·관리 · 종류 확정 · 기기 관리 권한)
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

fn reason(v: &Value) -> (String, String) {
    (v["err"].as_str().unwrap_or("").to_string(), v["reason_code"].as_str().unwrap_or("").to_string())
}

#[test]
fn hello_caps_carry_imgreq1_only_to_announcing_admin_devices_while_the_pc_allows_it() {
    let (shared, c, mut id) = runner_fixture();
    let admin = add_dev(&c, &mut id, true);
    grant_admin(&c, &admin);
    let reply = add_dev(&c, &mut id, false);
    let unconfirmed = add_dev(&c, &mut id, true);
    grant_admin(&c, &unconfirmed);
    c.execute("UPDATE relay_device SET kind_confirmed = 0 WHERE pid = ?1", params![unconfirmed.hex()]).unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    // 옛 폰(caps 없음) — 응답 모양 그대로
    let (_, old) = hello(&mut r, 1, &admin, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": true, "can_schedule": true}));
    // imgreq1 을 알리지 않은 새 폰 — 예전 caps 그대로(usage1 까지의 0.13.0 묶음)
    let (_, h2) = hello(&mut r, 2, &admin, Some(json!(["xid1", "sess1", "usage1"])));
    assert_eq!(h2["r"]["caps"], json!(["xid1", "claim1", "admin1", "sess1", "usage1"]));
    // 알리면 되돌려 알린다(기본 켬) — 기기 관리 권한이 있는 기기에만
    let (_, h3) = hello(&mut r, 3, &admin, Some(json!(PHONE_CAPS)));
    assert_eq!(h3["r"]["caps"], json!(["xid1", "claim1", "admin1", "sess1", "voice1", "usage1", "imgreq1"]));
    let (_, h4) = hello(&mut r, 4, &reply, Some(json!(PHONE_CAPS)));
    assert_eq!(h4["r"]["caps"], json!(["xid1", "sess1", "voice1", "usage1"]), "답 보내기만 하는 기기");
    let (_, h5) = hello(&mut r, 5, &unconfirmed, Some(json!(PHONE_CAPS)));
    assert_eq!(h5["r"]["caps"], json!(["xid1", "sess1", "voice1", "usage1"]), "종류 미확정 — 기기 관리 권한을 쓸 수 없다");
    // PC 에서 끄면 알리지 않는다
    crate::db::set_meta(&c, &format!("setting.{}", img_rpc::SETTING), "0").unwrap();
    let (_, h6) = hello(&mut r, 6, &admin, Some(json!(PHONE_CAPS)));
    assert_eq!(h6["r"]["caps"], json!(["xid1", "claim1", "admin1", "sess1", "voice1", "usage1"]));
    // 알린 사실은 푸시 대상 고르기에 남는다(자격·티켓은 보낼 때 다시 본다)
    assert_eq!(crate::db::get_meta(&c, &format!("img.caps.{}", admin.hex())).as_deref(), Some("1"));
    assert_eq!(crate::db::get_meta(&c, &format!("img.caps.{}", reply.hex())).as_deref(), Some("1"));
}

#[test]
fn image_requests_without_imgreq1_on_the_channel_are_unknown_methods_like_before() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    grant_admin(&c, &d);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let _dir = jobs("unknown");
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, None);
    assert_eq!(rpc(&mut r, 1, &mut s1, json!({"id": 2, "m": "img_requests", "p": {}})), unknown(2), "옛 폰");
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(["xid1", "sess1", "usage1"])));
    assert_eq!(rpc(&mut r, 2, &mut s2, json!({"id": 3, "m": "img_decide", "p": {"id": "0000000000000001", "allow": false}})), unknown(3));
    // 호환 시험의 입구(옛 폰 재현 — caps 없음)도 같다 · 통로를 닫지 않는다
    assert_eq!(r.call(&d.hex(), &json!({"id": 4, "m": "img_requests", "p": {}})), (unknown(4), false));
    assert_eq!(rpc(&mut r, 2, &mut s2, json!({"id": 5, "m": "sessions", "p": {}}))["ok"], true);
}

#[test]
fn phone_sees_the_full_request_and_its_allow_runs_the_same_state_machine_as_the_pc() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    let b = add_dev(&c, &mut id, true);
    grant_admin(&c, &b);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("allow");
    let t = now();
    let head = "표지 그림 — 오크색 책상 위 노트북\n";
    let prompt = format!("{head}{}", "글".repeat(image_job::PROMPT_MAX - head.chars().count()));
    assert_eq!(prompt.chars().count(), image_job::PROMPT_MAX);
    request(&dir, "00000000000000d1", SID, &prompt, t);
    let (mut s, _) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "img_requests", "p": {}}));
    assert_eq!(list["ok"], true, "{list}");
    let it = &list["r"]["items"][0];
    assert_eq!(it["prompt"].as_str(), Some(prompt.as_str()), "요청 글 전문(2,000자)");
    assert_eq!((it["size"].as_str(), it["out_name"].as_str(), it["session"].as_str()), (Some("1536x1024"), Some("cover"), Some("작업 세션")));
    assert_eq!(it["billing"].as_str(), Some(image_job::BILLING_NOTE), "과금 줄");
    assert!(it["ttl_s"].as_i64().unwrap() > 1790);
    assert!(!list.to_string().contains(SID) && !list.to_string().contains(dir.to_string_lossy().as_ref()));
    // 폰은 자기가 그린 칸으로 digest 를 다시 계산한다
    let dg = img_rpc::digest("00000000000000d1", "1536x1024", "cover", &prompt);
    assert_eq!(it["digest"].as_str(), Some(dg.as_str()));
    let bad = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "img_decide", "x": "x-img-0001", "p": {"id": "00000000000000d1", "allow": true, "digest": "f".repeat(64)}}));
    assert_eq!(reason(&bad), ("rejected".into(), "img_digest".into()), "{bad}");
    assert_eq!(image_job::read_job(&dir, "00000000000000d1").unwrap().state, "pending");
    let req = json!({"id": 4, "m": "img_decide", "x": "x-img-0002", "p": {"id": "00000000000000d1", "allow": true, "digest": dg}});
    let ok = rpc(&mut r, 1, &mut s, req.clone());
    assert_eq!(ok, json!({"id": 4, "ok": true, "r": {"id": "00000000000000d1", "state": "approved"}}));
    let j = image_job::read_job(&dir, "00000000000000d1").unwrap();
    assert_eq!((j.state.as_str(), j.decided_by.as_deref(), j.decided_dev.as_deref()), ("approved", Some("phone"), Some(a.hex().as_str())));
    let audit = std::fs::read_to_string(dir.join("audit.jsonl")).unwrap();
    assert!(audit.contains("\"by\":\"phone\"") && !audit.contains("오크색"), "감사 기록에 답한 곳만 · 요청 글 없음");
    // 응답을 잃고 다시 보낸 같은 요청(같은 x·같은 본문) — 처음 성공 그대로
    let mut again = req.clone();
    again["id"] = json!(5);
    assert_eq!(rpc(&mut r, 1, &mut s, again)["r"]["state"], "approved");
    // 새로 누른 답(다른 x) · 다른 기기 · PC 는 늦었다
    let late = rpc(&mut r, 1, &mut s, json!({"id": 6, "m": "img_decide", "x": "x-img-0003", "p": {"id": "00000000000000d1", "allow": false}}));
    assert_eq!(reason(&late), ("rejected".into(), "img_closed".into()));
    let (mut sb, _) = hello(&mut r, 2, &b, Some(json!(PHONE_CAPS)));
    assert_eq!(reason(&rpc(&mut r, 2, &mut sb, json!({"id": 2, "m": "img_decide", "p": {"id": "00000000000000d1", "allow": false}}))).1, "img_closed");
    assert_eq!(image_job::decide(&dir, "00000000000000d1", false, now(), Ok(())).unwrap_err(), "이미 처리된 요청입니다");
    // 닫힌 카드는 목록 recent 로 — 누가 했는지(내가 했나)
    let after = rpc(&mut r, 1, &mut s, json!({"id": 7, "m": "img_requests", "p": {}}));
    assert_eq!(after["r"]["items"], json!([]));
    assert_eq!((after["r"]["recent"][0]["by"].as_str(), after["r"]["recent"][0]["mine"].as_bool()), (Some("phone"), Some(true)));
    let other = rpc(&mut r, 2, &mut sb, json!({"id": 3, "m": "img_requests", "p": {}}));
    assert_eq!(other["r"]["recent"][0]["mine"], false);
    image_job::set_test_dir(None);
}

#[test]
fn pc_answer_first_closes_the_phone_card_and_deny_works_where_allow_is_blocked() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("pcfirst");
    let t = now();
    request(&dir, "00000000000000e1", SID, "첫째", t);
    request(&dir, "00000000000000e2", SID, "둘째", t);
    let (mut s, _) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    // PC 허용 창이 먼저
    image_job::decide(&dir, "00000000000000e1", true, now(), Ok(())).unwrap();
    let d1 = img_rpc::digest("00000000000000e1", "1536x1024", "cover", "첫째");
    let late = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "img_decide", "p": {"id": "00000000000000e1", "allow": true, "digest": d1}}));
    assert_eq!(reason(&late).1, "img_closed");
    let l = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "img_requests", "p": {}}));
    assert_eq!((l["r"]["recent"][0]["by"].as_str(), l["r"]["recent"][0]["mine"].as_bool()), (Some("desktop"), Some(false)));
    // 과금 게이트가 막으면 허용만 막힌다 — 목록에도 까닭(블로킹 없이), 거부는 된다
    image_job::set_test_billing(Some(Err("Codex 가 API 키로 로그인돼 있어 요청마다 API 요금이 나갈 수 있습니다".into())));
    let l2 = rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "img_requests", "p": {}}));
    assert_eq!(l2["r"]["items"][0]["gate"]["code"], "billing");
    let d2 = img_rpc::digest("00000000000000e2", "1536x1024", "cover", "둘째");
    let g = rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "img_decide", "p": {"id": "00000000000000e2", "allow": true, "digest": d2}}));
    assert_eq!(reason(&g).1, "img_gate");
    assert!(g["msg"].as_str().unwrap().contains("API 키"));
    // 멈춤 중에도 거부는 된다
    crate::db::set_meta(&c, "conoti.paused", "1").unwrap();
    let deny = rpc(&mut r, 1, &mut s, json!({"id": 6, "m": "img_decide", "p": {"id": "00000000000000e2", "allow": false}}));
    assert_eq!(deny["r"]["state"], "denied", "{deny}");
    image_job::set_test_billing(None);
    image_job::set_test_dir(None);
}

#[test]
fn rights_are_checked_again_on_every_request_after_hello() {
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("rights");
    request(&dir, "00000000000000f1", SID, "그림", now());
    let (mut s, hh) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    assert!(hh["r"]["caps"].as_array().unwrap().contains(&json!("imgreq1")));
    // PC 에서 단계를 예약으로 낮춤 → 기기 관리 권한도 빠진다(grants 규칙) → 목록·거부 모두 no_permission
    crate::relay::grants::pc_set_level(&c, &a.hex(), crate::relay::grants::Level::Schedule, None).unwrap();
    let l = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "img_requests", "p": {}}));
    assert_eq!(reason(&l), ("rejected".into(), "no_permission".into()));
    assert_eq!(reason(&rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "img_decide", "p": {"id": "00000000000000f1", "allow": false}}))).1, "no_permission");
    grant_admin(&c, &a);
    // 서버 보류
    c.execute("UPDATE relay_device SET server_hold = 1 WHERE pid = ?1", params![a.hex()]).unwrap();
    assert_eq!(reason(&rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "img_requests", "p": {}}))).1, "no_permission");
    c.execute("UPDATE relay_device SET server_hold = 0 WHERE pid = ?1", params![a.hex()]).unwrap();
    // PC 설정 끔
    crate::db::set_meta(&c, &format!("setting.{}", img_rpc::SETTING), "0").unwrap();
    assert_eq!(reason(&rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "img_requests", "p": {}}))).1, "img_off");
    crate::db::set_meta(&c, &format!("setting.{}", img_rpc::SETTING), "1").unwrap();
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 6, "m": "img_requests", "p": {}}))["ok"], true);
    assert_eq!(image_job::read_job(&dir, "00000000000000f1").unwrap().state, "pending", "거절된 요청은 아무것도 바꾸지 않았다");
    image_job::set_test_dir(None);
}

/// 계정 기기(중계는 글만 — R16)에서도 목록·허용이 된다 · 열린 요청 상한(10개 × 2,000자)의 목록이 텍스트 예산 안
#[test]
fn account_device_answers_over_the_text_only_relay_and_the_largest_list_fits_the_budget() {
    let (shared, c, mut id) = runner_fixture();
    let acc = add_dev(&c, &mut id, true);
    make_account(&c, &acc);
    grant_admin(&c, &acc);
    shared.set_identity_for_test(id.clone());
    shared.set_permit_check(Arc::new(crate::relay::approve::TestPermits));
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("account");
    let t = now();
    // 세션 4개에서 열린 요청 상한(전체 10개)까지 — 글은 모두 2,000자(한글 3바이트)
    let mut n = 0;
    for sess in 0..4 {
        for _ in 0..image_job::OPEN_PER_SESSION {
            if n == image_job::OPEN_TOTAL {
                break;
            }
            request(&dir, &format!("{:016x}", 0xa000 + n), &format!("sess-imgacc-{sess:04}"), &"한".repeat(image_job::PROMPT_MAX), t);
            n += 1;
        }
    }
    assert_eq!(n, image_job::OPEN_TOTAL);
    let mut s = open(&mut r, 1, &acc);
    let hello = rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "permit": permit_for(&acc, "manage", false), "caps": PHONE_CAPS}}));
    assert_eq!(hello["ok"], true, "{hello}");
    let caps = hello["r"]["caps"].as_array().unwrap();
    assert!(caps.contains(&json!("relay_text1")) && caps.contains(&json!("imgreq1")), "{caps:?}");
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "img_requests", "p": {}}));
    assert_eq!(list["r"]["items"].as_array().map(Vec::len), Some(image_job::OPEN_TOTAL), "{}", list["err"]);
    let bytes = list.to_string().len();
    assert!(bytes < crate::relay::p2p::text_budget(&c).1, "목록 {bytes}B 가 텍스트 예산 안");
    assert!(bytes < 100 * 1024, "목록 {bytes}B");
    let first = &list["r"]["items"][0];
    let dg = img_rpc::digest(first["id"].as_str().unwrap(), "1536x1024", "cover", first["prompt"].as_str().unwrap());
    let ok = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "img_decide", "x": "x-acc-0001", "p": {"id": first["id"], "allow": true, "digest": dg}}));
    assert_eq!(ok["r"]["state"], "approved", "{ok}");
    image_job::set_test_dir(None);
}

/// 격리 왕복 — MCP 도구(`delegate`)가 요청을 쓰고 기다리는 동안: 앱이 거두고 → 폰이 목록을 받아 허용 → 가짜 `codex` 가 그림을 남기고 →
/// 도구 응답에 파일이 온다. 실제 Codex·이미지 생성·과금 없음(가짜 실행 파일 · 임시 `CODEX_HOME`)
#[cfg(unix)]
#[test]
fn isolated_round_trip_mcp_tool_to_phone_allow_to_fake_codex_and_back() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicBool;
    let (shared, c, mut id) = runner_fixture();
    let a = add_dev(&c, &mut id, true);
    grant_admin(&c, &a);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let dir = jobs("roundtrip");
    let root = dir.parent().unwrap().join(format!("aiinbox-imgph-{}-roundtrip-root", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("codex");
    std::fs::create_dir_all(&home).unwrap();
    let bin = root.join("codex-fake");
    let tid = "01a1fake-0000-7000-8000-00000000ph01";
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\ncat > /dev/null\nmkdir -p \"$CODEX_HOME/generated_images/{tid}\"\nprintf '\\211PNG\\r\\n\\032\\n0000' > \"$CODEX_HOME/generated_images/{tid}/exec-1.png\"\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"{tid}\"}}'\necho '{{\"type\":\"turn.completed\"}}'\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    // MCP 서버 쪽(다른 스레드 — Claude Code 세션이 부른 도구가 기다린다)
    let ctx = crate::mcp::Ctx { dir: dir.clone(), caller: Some((SID.into(), true)), app_alive: true };
    let tool = std::thread::spawn(move || crate::mcp::delegate(&ctx, &json!({"prompt": "흰 배경의 줄무늬 고양이 아이콘", "size": "1024x1024", "out_name": "cat", "wait_sec": 60}), &AtomicBool::new(false)));
    // 앱: 요청을 거둔다
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let job = loop {
        let got = image_job::drain(&dir, now(), &known);
        if let Some(j) = got.into_iter().next() {
            break j;
        }
        assert!(std::time::Instant::now() < deadline, "요청 파일이 오지 않음");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(job.state, "pending");
    // 폰: 목록 → 자기가 그린 칸으로 digest → 허용
    let (mut s, _) = hello(&mut r, 1, &a, Some(json!(PHONE_CAPS)));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "img_requests", "p": {}}));
    let it = &list["r"]["items"][0];
    assert_eq!(it["prompt"], "흰 배경의 줄무늬 고양이 아이콘");
    let dg = img_rpc::digest(it["id"].as_str().unwrap(), it["size"].as_str().unwrap(), it["out_name"].as_str().unwrap(), it["prompt"].as_str().unwrap());
    let ok = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "img_decide", "x": "x-rt-0001", "p": {"id": it["id"], "allow": true, "digest": dg}}));
    assert_eq!(ok["r"]["state"], "approved", "{ok}");
    // 앱: 실행(가짜 codex — 격리 인자·빈 작업 폴더는 image_job 시험이 따로 본다)
    let runner_c = image_job::CodexRunner { bin: Some(bin), home: Some(home), pre_env: vec![] };
    let roots = image_job::Roots { scratch: root.join("data/llm-scratch"), images: root.join("data/attachments/images") };
    let done = image_job::run_next(&dir, &now, &runner_c, &|| Ok(()), &roots).unwrap();
    assert_eq!(done.state, "done", "{:?}", done.error);
    // 도구 응답 — 기다리던 세션에 파일 경로가 온다(배타 claim = tool)
    let out = tool.join().unwrap();
    assert_eq!(out["isError"], false, "{out}");
    let body: Value = serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["state"], "done");
    let file = body["files"][0].as_str().unwrap();
    assert!(file.ends_with(&format!("{}/cat.png", job.id)), "{file}");
    assert_eq!(std::fs::read(file).unwrap()[..8], *b"\x89PNG\r\n\x1a\n");
    assert_eq!(image_job::claimed_by(&dir, &job.id).as_deref(), Some("tool"));
    // 폰 목록: 닫힘 — 내가 허용
    let after = rpc(&mut r, 1, &mut s, json!({"id": 4, "m": "img_requests", "p": {}}));
    assert_eq!((after["r"]["recent"][0]["state"].as_str(), after["r"]["recent"][0]["mine"].as_bool()), (Some("done"), Some(true)));
    image_job::set_test_dir(None);
    let _ = std::fs::remove_dir_all(&root);
}
