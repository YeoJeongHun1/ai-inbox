//! 폰의 이미지 위임 허용·거부 — 함수 단위(digest·pc 기준값 · 목록 모양 · 답의 검사 순서 · 푸시 대상·간격). 실제 Codex·모델·네트워크는 부르지 않는다.
//! 실제 요청 경로(Noise 통로 · hello caps · 기기)는 `client::img_phone_tests`.

use super::*;
use crate::image_job::{self, Req, SessionInfo};

const SID: &str = "sess-imgp-000001";

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-imgrpc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn known(_: &str) -> Option<SessionInfo> {
    Some(SessionInfo { name: "세션 가".into(), codex: false })
}

fn pending(dir: &std::path::Path, id: &str, prompt: &str, at: i64) {
    image_job::submit(dir, &Req { v: 1, id: id.into(), session_id: SID.into(), verified: true, prompt: prompt.into(), size: "1024x1024".into(), out_name: "hero".into(), at }).unwrap();
    image_job::drain(dir, at, &known);
}

/// 기기 관리 권한이 살아 있는 QR 기기(답·예약·관리 · 종류 확정 · 기기 관리 권한)
fn admin(c: &Connection, pid: &str, ticket: Option<&str>, acct: Option<&str>, seen: &str) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, ticket, acct, last_seen)
         VALUES (?1, '폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', ?2, ?3, ?4)",
        params![pid, ticket, acct, seen],
    )
    .unwrap();
}

#[test]
fn digest_and_pc_tag_match_independent_vectors() {
    // 기준값은 파이썬 hashlib·base64 로 따로 계산했다(규격 §4-9 · design 문서의 예시와 같다)
    assert_eq!(
        digest("0123456789abcdef", "1024x1024", "hero", "오크색 노트북 일러스트, 글자 없음\n둘째 줄"),
        "070d230c4531d693c77c3db2bf61874cfcfeb568d0b45e91a383039d0d6327f4"
    );
    assert_eq!(pc_tag("01HZZZZZZZZZZZZZZZZZZZZZZZ"), "udcexco3");
    assert_eq!(pc_tag("01hzzzzzzzzzzzzzzzzzzzzzzz"), "udcexco3", "대문자로 바꿔 해시");
    assert_eq!(pc_tag("01J9Y2Q6V0C3X8M4N5P7R9T1W2"), "2rlevvzl");
    // 칸이 하나라도 다르면 다른 값(경계 줄바꿈 — 크기와 이름을 바꿔 붙여도 같아지지 않는다)
    assert_ne!(digest("0123456789abcdef", "auto", "hero", "x"), digest("0123456789abcdef", "auto\nhero", "", "x"));
}

#[test]
fn settings_whitelist_and_default_on() {
    let c = mem();
    assert!(phone_on(&c), "기본 켬");
    assert_eq!(setting_ok(SETTING, 0), Some(true));
    assert_eq!(setting_ok(SETTING, 2), Some(false));
    assert_eq!(setting_ok("image_phone_x", 1), None);
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert!(!phone_on(&c));
}

#[test]
fn eligibility_is_the_device_admin_right_not_reply() {
    let c = mem();
    admin(&c, "a1", None, None, "t");
    assert!(eligible(&c, "a1"));
    // 답 보내기만 · 관리까지지만 기기 관리 권한 없음 · 종류 미확정 · 서버 보류 — 모두 안 됨
    c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('r1', '폰', 'ab', 1, 't')", []).unwrap();
    assert!(!eligible(&c, "r1"));
    admin(&c, "a2", None, None, "t");
    c.execute("UPDATE relay_device SET can_approve = 0 WHERE pid = 'a2'", []).unwrap();
    assert!(!eligible(&c, "a2"));
    admin(&c, "a3", None, None, "t");
    c.execute("UPDATE relay_device SET kind_confirmed = 0 WHERE pid = 'a3'", []).unwrap();
    assert!(!eligible(&c, "a3"));
    admin(&c, "a4", None, None, "t");
    c.execute("UPDATE relay_device SET server_hold = 1 WHERE pid = 'a4'", []).unwrap();
    assert!(!eligible(&c, "a4"));
    assert!(!eligible(&c, "nobody"));
    // PC 설정을 끄면 자격 기기도 안 됨
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert!(!eligible(&c, "a1"));
}

#[test]
fn list_shows_open_cards_in_full_and_recent_closures_without_text() {
    let dir = tmp("list");
    let t = now();
    let long = "가".repeat(image_job::PROMPT_MAX);
    pending(&dir, "00000000000000a1", &long, t);
    pending(&dir, "00000000000000a2", "둘째 그림", t);
    // 검사에 걸린 요청(비밀 꼴)은 글 없이 denied — 목록 어디에도 없다
    pending(&dir, "00000000000000a3", "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 를 그려", t);
    image_job::decide_by(&dir, "00000000000000a2", false, t + 1000, Ok(()), image_job::By::Phone("p1")).unwrap();
    let v = list(&dir, "p1", t + 2000);
    assert_eq!(v["enabled"], true);
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it["prompt"].as_str().unwrap().chars().count(), image_job::PROMPT_MAX, "글 전문");
    assert_eq!((it["size"].as_str(), it["out_name"].as_str(), it["verified"].as_bool()), (Some("1024x1024"), Some("hero"), Some(true)));
    assert_eq!((it["billing"].as_str(), it["route"].as_str(), it["privacy"].as_str()), (Some(image_job::BILLING_NOTE), Some(image_job::ROUTE_NOTE), Some(image_job::PRIVACY_NOTE)));
    assert_eq!(it["ttl_s"], (image_job::APPROVE_WAIT_MS - 2000) / 1000);
    assert_eq!(it["digest"].as_str().unwrap(), digest("00000000000000a1", "1024x1024", "hero", &long));
    assert_eq!(it["gate"], Value::Null, "시험의 과금 게이트는 통과");
    assert_eq!(it["session"], "세션 가");
    assert!(it.get("session_id").is_none() && !v.to_string().contains(SID), "세션 ID 를 싣지 않는다");
    assert!(!v.to_string().contains(dir.to_string_lossy().as_ref()), "경로를 싣지 않는다");
    let recent = v["recent"].as_array().unwrap();
    assert_eq!(recent.len(), 1, "{recent:?}");
    assert_eq!((recent[0]["id"].as_str(), recent[0]["state"].as_str(), recent[0]["by"].as_str(), recent[0]["mine"].as_bool()), (Some("00000000000000a2"), Some("denied"), Some("phone"), Some(true)));
    assert!(recent[0].get("prompt").is_none());
    assert_eq!(list(&dir, "p2", t + 2000)["recent"][0]["mine"], false, "다른 기기");
    // 30분 지난 닫힘은 빠지고, 30분이 지난 대기는 목록에 없다(이미지 스레드가 곧 만료로 닫는다)
    let later = list(&dir, "p1", t + image_job::APPROVE_WAIT_MS + 5000);
    assert_eq!(later["items"], json!([]));
    assert_eq!(later["recent"], json!([]), "{later}");
    // 꺼 두면 게이트에 까닭
    image_job::set_enabled_in(&dir, false).unwrap();
    let off = list(&dir, "p1", t + 2000);
    assert_eq!(off["enabled"], false);
    assert_eq!(off["items"][0]["gate"]["code"], "off");
}

#[test]
fn decide_checks_shape_then_card_then_allow_only_gates() {
    let c = mem();
    let dir = tmp("decide");
    let t = now();
    pending(&dir, "00000000000000b1", "그림", t);
    let ok = || Ok(());
    let d = digest("00000000000000b1", "1024x1024", "hero", "그림");
    let code = |r: Result<Value, SchedRej>| match r {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("{}:{}", e.0, e.2.unwrap_or("")),
    };
    // 형식 — 칸 이름만
    assert_eq!(code(decide(&c, &dir, &json!([]), "p1", t, &ok)), "bad_request:");
    assert_eq!(code(decide(&c, &dir, &json!({"id": "../x", "allow": false}), "p1", t, &ok)), "bad_request:");
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": "yes"}), "p1", t, &ok)), "bad_request:");
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true}), "p1", t, &ok)), "bad_request:", "허용은 digest 필수");
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": "ABC"}), "p1", t, &ok)), "bad_request:");
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000ff", "allow": false}), "p1", t, &ok)), "rejected:not_found");
    // 허용만 막는 것: 멈춤 · 세션 막기 · digest · 과금 게이트 — 카드는 그대로
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": d}), "p1", t, &ok)), "rejected:paused");
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": d}), "p1", t, &ok)), "rejected:session_blocked");
    c.execute("UPDATE conoti_session SET mode = 0", []).unwrap();
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": "0".repeat(64)}), "p1", t, &ok)), "rejected:img_digest");
    let gate_fail = || Err("Codex 가 API 키로 로그인돼 있어".to_string());
    let g = decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": d}), "p1", t, &gate_fail).unwrap_err();
    assert_eq!((g.0, g.2), ("rejected", Some("img_gate")));
    assert!(g.1.contains("API 키"), "게이트 까닭은 앱이 지은 글 그대로");
    assert_eq!(image_job::read_job(&dir, "00000000000000b1").unwrap().state, "pending", "허용이 막혀도 카드는 그대로");
    // 허용 — 같은 상태 기계
    let r = decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": true, "digest": d}), "p1", t + 10, &ok).unwrap();
    assert_eq!(r, json!({"id": "00000000000000b1", "state": "approved"}));
    let j = image_job::read_job(&dir, "00000000000000b1").unwrap();
    assert_eq!((j.decided_by.as_deref(), j.decided_dev.as_deref(), j.decided_ms), (Some("phone"), Some("p1"), Some(t + 10)));
    // 늦은 쪽(다른 기기·PC)은 닫힘
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b1", "allow": false}), "p2", t + 20, &ok)), "rejected:img_closed");
    assert_eq!(image_job::decide(&dir, "00000000000000b1", false, t + 20, Ok(())).unwrap_err(), "이미 처리된 요청입니다");
    // 거부는 digest·멈춤·세션 막기·게이트와 무관 · 세션에 가는 거부 문구는 PC 거부와 같다
    pending(&dir, "00000000000000b2", "둘째", t);
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    c.execute("UPDATE conoti_session SET mode = 1", []).unwrap();
    let r2 = decide(&c, &dir, &json!({"id": "00000000000000b2", "allow": false, "digest": "0".repeat(64)}), "p1", t, &gate_fail).unwrap();
    assert_eq!(r2["state"], "denied");
    assert_eq!(image_job::read_job(&dir, "00000000000000b2").unwrap().error.as_deref(), Some("사용자가 거부했습니다"));
    // 30분이 지난 카드는 허용·거부 모두 img_expired(스레드가 아직 닫지 않았어도)
    pending(&dir, "00000000000000b3", "셋째", t);
    let late = t + image_job::APPROVE_WAIT_MS + 1;
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b3", "allow": false}), "p1", late, &ok)), "rejected:img_expired");
    assert_eq!(image_job::decide(&dir, "00000000000000b3", false, late, Ok(())).unwrap_err(), image_job::DecideErr::Expired.to_string(), "PC 의 늦은 답도 같다");
    image_job::expire(&dir, late);
    assert_eq!(code(decide(&c, &dir, &json!({"id": "00000000000000b3", "allow": false}), "p1", late, &ok)), "rejected:img_expired");
}

#[test]
fn call_checks_size_rate_setting_and_rights_before_anything() {
    let c = mem();
    let dir = tmp("call");
    admin(&c, "a1", None, None, "t");
    let limit = Mutex::new(Limit::default());
    let ok = || Ok(());
    let t0 = Instant::now();
    let run = |m: &str, p: Value, pid: &str, at: Instant| call(&c, m, &p, pid, &limit, &dir, now(), at, &ok);
    assert_eq!(run(LIST, json!({"pad": "x".repeat(2000)}), "a1", t0).0.unwrap_err().0, "bad_request");
    assert_eq!(run(LIST, json!("x"), "a1", t0).0.unwrap_err().0, "bad_request");
    assert!(run(LIST, Value::Null, "a1", t0).0.is_ok(), "p 없음 = {{}}");
    assert!(run(LIST, json!({"later": 1}), "a1", t0).0.is_ok(), "모르는 칸 무시");
    let no = run(LIST, json!({}), "r9", t0).0.unwrap_err();
    assert_eq!((no.0, no.2), ("rejected", Some("no_permission")));
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert_eq!(run(LIST, json!({}), "a1", t0).0.unwrap_err().2, Some("img_off"));
    db::set_meta(&c, &format!("setting.{SETTING}"), "1").unwrap();
    // 기기마다 10초 20건(목록·답 합쳐서) — 창이 지나면 다시
    let fresh = Mutex::new(Limit::default());
    for i in 0..PER_WINDOW {
        assert!(call(&c, LIST, &json!({}), "a1", &fresh, &dir, now(), t0, &ok).0.is_ok(), "{i}");
    }
    assert_eq!(call(&c, LIST, &json!({}), "a1", &fresh, &dir, now(), t0, &ok).0.unwrap_err().0, "busy");
    assert!(call(&c, LIST, &json!({}), "a2", &fresh, &dir, now(), t0, &ok).0.unwrap_err().0 != "busy", "다른 기기는 따로 센다");
    assert!(call(&c, LIST, &json!({}), "a1", &fresh, &dir, now(), t0 + WINDOW, &ok).0.is_ok());
    // 답이 성공하면 바뀜(다른 폰에 알림)
    let t = now();
    pending(&dir, "00000000000000c1", "그림", t);
    let (r, changed) = call(&c, DECIDE, &json!({"id": "00000000000000c1", "allow": false}), "a1", &limit, &dir, t, t0, &ok);
    assert!(r.is_ok() && changed);
    let (r, changed) = call(&c, DECIDE, &json!({"id": "00000000000000c1", "allow": false}), "a1", &limit, &dir, t, t0, &ok);
    assert!(r.is_err() && !changed);
    assert_eq!(log_line(DECIDE, &json!({"id": "00000000000000c1", "allow": true, "digest": "ab"})), "img_decide allow", "ID·digest 는 적지 않는다");
}

#[test]
fn push_goes_only_to_announcing_admin_devices_not_connected_latest_per_account() {
    let c = mem();
    admin(&c, "a1", Some("pt1.old"), Some("acct-1"), "2026-10-01T00:00:00.000Z");
    admin(&c, "a2", Some("pt1.new"), Some("acct-1"), "2026-10-02T00:00:00.000Z");
    admin(&c, "b1", Some("pt1.b"), Some("acct-2"), "2026-10-02T00:00:00.000Z");
    // 답 보내기만 하는 기기 · 티켓 없는 자격 기기
    c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at, ticket, acct) VALUES ('r1', '폰', 'ab', 1, 't', 'pt1.r', 'acct-3')", []).unwrap();
    admin(&c, "n1", None, Some("acct-4"), "t");
    let none: HashSet<String> = HashSet::new();
    assert!(push_targets(&c, &none).is_empty(), "imgreq1 을 알린 기기가 없으면 아무에게도(옛 폰 앱)");
    for p in ["a1", "a2", "b1", "r1", "n1"] {
        note_caps(&c, p, true);
    }
    assert_eq!(push_targets(&c, &none), vec!["pt1.new".to_string(), "pt1.b".to_string()], "계정마다 최근 기기 하나 · 자격 기기만");
    // 그 계정의 자격 기기가 연결돼 있으면 그 계정은 건너뛴다(열린 앱은 changed 로 안다)
    let live: HashSet<String> = ["a1".to_string()].into();
    assert_eq!(push_targets(&c, &live), vec!["pt1.b".to_string()]);
    // 알림을 빼고 다시 붙은 기기(옛 앱으로 되돌림)
    note_caps(&c, "b1", false);
    assert_eq!(push_targets(&c, &none), vec!["pt1.new".to_string()]);
    // PC 푸시 끔 · 폰 허용 끔
    db::set_meta(&c, "relay.push", "0").unwrap();
    assert!(push_targets(&c, &none).is_empty());
    db::set_meta(&c, "relay.push", "1").unwrap();
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert!(push_targets(&c, &none).is_empty());
}

#[test]
fn push_gate_spaces_pushes_caps_a_day_and_prefers_new_requests() {
    let mut g = PushGate::default();
    let t0 = Instant::now();
    assert!(g.ready(t0));
    assert_eq!(g.take(&[], t0, "2026-10-10"), None);
    assert_eq!(g.take(&[PUSH_REMIND, PUSH_NEW], t0, "2026-10-10"), Some(PUSH_NEW));
    assert!(!g.ready(t0 + Duration::from_secs(19)));
    assert!(g.ready(t0 + PUSH_GAP));
    assert_eq!(g.take(&[PUSH_REMIND], t0 + PUSH_GAP, "2026-10-10"), Some(PUSH_REMIND));
    for _ in 2..PUSH_DAILY {
        assert!(g.take(&[PUSH_NEW], t0, "2026-10-10").is_some());
    }
    assert_eq!(g.take(&[PUSH_NEW], t0, "2026-10-10"), None, "하루 상한");
    assert_eq!(g.take(&[PUSH_NEW], t0, "2026-10-11"), Some(PUSH_NEW), "다음 날 다시");
}

#[test]
fn job_file_bytes_stay_the_same_until_someone_answers_and_pc_notice_has_no_request_text() {
    let j = Job { id: "00000000000000d9".into(), session_name: "작업 세션".into(), prompt: "비밀 아닌 요청 글".into(), state: "pending".into(), ..Job::default() };
    let v = serde_json::to_value(&j).unwrap();
    assert!(v.get("decided_by").is_none() && v.get("decided_dev").is_none(), "답이 없으면 예전 상태 파일과 같은 칸");
    // 예전 상태 파일(칸 없음)도 읽힌다
    let old: Job = serde_json::from_value(v).unwrap();
    assert_eq!(old.decided_by, None);
    let denied = Job { state: "denied".into(), decided_by: Some("phone".into()), ..j.clone() };
    let (title, body) = image_job::phone_decided_text(&denied, Some("내 폰"));
    assert_eq!(title, "🖼 이미지 요청을 폰에서 거부했습니다");
    assert_eq!(body, "내 폰 · 작업 세션 세션");
    let (t2, b2) = image_job::phone_decided_text(&Job { state: "approved".into(), ..j }, None);
    assert!(t2.contains("허용") && b2.starts_with("연결된 기기"));
    assert!(!body.contains("요청 글") && !b2.contains("요청 글"), "PC 알림에 요청 글을 싣지 않는다");
}
