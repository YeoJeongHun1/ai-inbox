//! 폰의 허용 확인·질문 답(`perm_rpc` — RELAY §4-11) — 함수 단위(digest 기준값 · 목록 모양 · 답의 검사 순서 · 푸시 대상)와
//! **훅까지 한 바퀴**(가짜 시계로 도는 실제 훅 함수 `prompt_hook::handle` ↔ 앱 대기열 `prompt::tick` ↔ 폰 답 `decide`):
//! bypass 모드의 위험 삭제 확인에 30초가 지난 뒤 폰이 답해도 훅이 그 답을 내고, 하위 에이전트는 짧은 대기가 지나면 폰 답이 `perm_expired` 다.
//! 실제 요청 경로(Noise 통로 · hello caps · xid)는 `client::perm_phone_tests`.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use super::*;
use crate::prompt::{self, AppBeat, Res};

const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000d1";
const PID: &str = "00112233445566778899aabbccddeeff";
const NOW: i64 = 1_790_000_000_000;
const RM: &str = r#"{"command":"cd /tmp/junk && rm -rf sub/*","description":"정리"}"#;
const ASK: &str = r#"{"questions":[{"question":"어느 색?","header":"색","multiSelect":false,"options":[{"label":"빨강"},{"label":"파랑","description":"차분한 색"}]}]}"#;

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-permrpc-{}-{name}", std::process::id())).join("prompts");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute(
        "INSERT INTO session (id, project_dir, live_name, first_at, last_at) VALUES (?1, '/w/shop', '결제 리팩터링', '2026-10-01T00:00:00Z', '2026-10-01T00:00:00Z')",
        params![SID],
    )
    .unwrap();
    c
}

/// 기기 관리 권한이 살아 있는 QR 기기 + 설정 켬
fn admin(c: &Connection, pid: &str, ticket: Option<&str>, acct: Option<&str>) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, ticket, acct, last_seen)
         VALUES (?1, '내 폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', ?2, ?3, '2026-10-11T00:00:00Z')",
        params![pid, ticket, acct],
    )
    .unwrap();
}

fn phone_setting(c: &Connection, on: bool) {
    db::set_meta(c, &format!("setting.{SETTING}"), if on { "1" } else { "0" }).unwrap();
}

/// 훅이 쓰는 것과 같은 요청 파일(표준 바이트 = 받은 인자 바이트 그대로)
#[allow(clippy::too_many_arguments)]
fn make_req(dir: &Path, kind: &str, tool: &str, input: &str, mode: &str, agent: Option<&str>, created: i64, wait_s: i64) -> Req {
    let id = super::super::hex(&super::super::random::<16>());
    let canonical = prompt::canonical(kind, tool, input, "/w/shop", SID, "");
    let r = Req {
        v: 1,
        digest: prompt::digest_of(&canonical),
        id: id.clone(),
        nonce: super::super::hex(&super::super::random::<32>()),
        canonical,
        kind: kind.into(),
        session_id: SID.into(),
        tool_name: tool.into(),
        tool_use_id: String::new(),
        mode: Some(mode.into()),
        cwd: "/w/shop".into(),
        transcript_path: None,
        transcript_start: None,
        agent_id: agent.map(|_| "a1b2".to_string()),
        agent_type: agent.map(str::to_string),
        agent_shape: None,
        hook_pid: 4242,
        claude_pid: None,
        created_ms: created,
        expires_ms: created + wait_s * 1000,
        suggestions: None,
    };
    prompt::write_atomic(&prompt::file(dir, &id, "req"), &serde_json::to_vec(&r).unwrap()).unwrap();
    r
}

fn alive(_: i64) -> bool {
    true
}

/// 폰이 하는 일: 목록의 칸으로 digest 를 다시 계산한다(PC 가 준 digest 를 되돌리지 않는다)
fn phone_digest(it: &Value) -> String {
    digest(it["id"].as_str().unwrap(), it["kind"].as_str().unwrap(), it["tool"].as_str().unwrap(), it["cwd"].as_str().unwrap(), it["args"].as_str().unwrap())
}

fn reason(r: Result<Value, SchedRej>) -> (&'static str, Option<&'static str>) {
    let e = r.unwrap_err();
    (e.0, e.2)
}

fn state_of(c: &Connection, id: &str) -> (String, Option<String>, Option<String>) {
    c.query_row("SELECT state, decision, answered_by FROM prompt WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

#[test]
fn digest_matches_independent_vectors() {
    // 기준값은 파이썬 hashlib 로 따로 계산했다(규격 §4-11 · 폰 시험과 같은 값)
    assert_eq!(
        digest("0123456789abcdef0123456789abcdef", "allow", "Bash", "/Users/me/proj", r#"{"command":"rm -rf build","description":"빌드 폴더 정리"}"#),
        "d489f90a56801aeed0ee2ba3749805a123e8992deb53ed90479e7aa6dccc03f3"
    );
    assert_eq!(
        digest(
            "fedcba9876543210fedcba9876543210",
            "choice",
            "AskUserQuestion",
            "/tmp/작업",
            r#"{"questions":[{"question":"어느 색?","header":"색","multiSelect":false,"options":[{"label":"빨강"},{"label":"파랑","description":"차분한 색"}]}]}"#
        ),
        "5735e7911b9ac99ac3d5cf14845a1abb67973e41e9dfbe7d95e2bfdeef808891"
    );
    // 칸 경계가 섞이지 않는다(길이를 앞에 붙임)
    assert_ne!(digest("a", "allow", "Bash", "/w", "{}"), digest("a", "allow", "Bash/w", "", "{}"));
}

#[test]
fn setting_is_on_by_default_respects_stored_off_and_whitelisted() {
    let c = mem();
    assert!(phone_on(&c), "저장값 없음 = 기본 켬(0.14.0)");
    assert_eq!((setting_ok(SETTING, 1), setting_ok(SETTING, 2), setting_ok("prompt_phone_x", 1)), (Some(true), Some(false), None));
    // 기본 켬이어도 기기 관리 권한이 없는 기기는 자격 없음
    assert!(!eligible(&c, PID), "기기 없음");
    admin(&c, PID, None, None);
    assert!(eligible(&c, PID), "기본 켬 ∧ 기기 관리 권한");
    phone_setting(&c, false);
    assert!(!phone_on(&c) && !eligible(&c, PID), "사용자가 끈 값(0)은 기본으로 덮어쓰지 않는다");
    phone_setting(&c, true);
    assert!(eligible(&c, PID));
    c.execute("UPDATE relay_device SET can_approve = 0 WHERE pid = ?1", params![PID]).unwrap();
    assert!(!eligible(&c, PID), "기기 관리 권한이 없으면 자격 없음");
}

#[test]
fn call_checks_size_rate_setting_and_device_in_order() {
    let c = mem();
    let d = tmp("gate");
    let limit = Mutex::new(Limit::default());
    let t = Instant::now();
    let ready = || true;
    let run = |m: &str, p: &Value, i: u64| call(&c, m, p, PID, &limit, &d, NOW, t + Duration::from_millis(i), &ready).0;
    // 크기가 먼저
    let big = json!({"id": "x".repeat(P_MAX)});
    assert_eq!(run(DECIDE, &big, 0).unwrap_err().0, "bad_request");
    // 설정 꺼짐(사용자가 끈 값)
    phone_setting(&c, false);
    assert_eq!(reason(run(LIST, &json!({}), 1)), ("rejected", Some("perm_off")));
    phone_setting(&c, true);
    // 기기 없음 · 기기 관리 권한 없음
    assert_eq!(reason(run(LIST, &json!({}), 2)), ("rejected", Some("no_permission")));
    admin(&c, PID, None, None);
    let l = run(LIST, &json!({}), 3).unwrap();
    assert_eq!((l["hook"].as_bool(), l["items"].as_array().map(Vec::len)), (Some(true), Some(0)));
    // 10초 20건
    for i in 4..=20 {
        assert!(run(LIST, &json!({}), i).is_ok());
    }
    assert_eq!(run(LIST, &json!({}), 21).unwrap_err().0, "busy");
    assert_eq!(log_line(DECIDE, &json!({"id": "abc", "decision": "allow", "digest": "d"})), "prompt_decide allow", "요청 ID·digest 를 적지 않는다");
    assert_eq!(log_line(DECIDE, &json!({"decision": "rm -rf"})), "prompt_decide ?");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn list_shows_the_raw_arguments_and_a_digest_the_phone_can_recompute() {
    let c = mem();
    let d = tmp("list");
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    let r = make_req(&d, "allow", "Bash", RM, "bypassPermissions", None, NOW, 3600);
    let q = make_req(&d, "choice", "AskUserQuestion", ASK, "auto", Some("general-purpose"), NOW + 1, 30);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let l = list(&c, &d, PID, NOW + 20, true);
    let items = l["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let a = &items[0];
    assert_eq!((a["id"].as_str(), a["sid"].as_str(), a["session"].as_str(), a["kind"].as_str()), (Some(r.id.as_str()), Some(SID), Some("결제 리팩터링"), Some("allow")));
    assert_eq!(a["args"].as_str(), Some(RM), "인자 원문 바이트 그대로");
    assert_eq!((a["tool"].as_str(), a["cwd"].as_str(), a["mode"].as_str(), a["grade"].as_str()), (Some("Bash"), Some("/w/shop"), Some("bypassPermissions"), Some("C")));
    assert!(a["warn"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("rm")));
    assert_eq!(a["phone_ok"], json!(true), "위험 등급 C 도 폰에서 허용할 수 있다(경고 · 한 번 더 확인은 폰 화면)");
    assert_eq!(a["digest"].as_str().unwrap(), phone_digest(a));
    assert!(a.get("args_cut").is_none() && a.get("agent_type").is_none());
    assert_eq!(a["ttl_s"], json!(3599));
    let b = &items[1];
    assert_eq!((b["kind"].as_str(), b["grade"].as_str(), b["agent_type"].as_str(), b["args"].as_str()), (Some("choice"), Some("A"), Some("general-purpose"), Some(ASK)));
    // 응답에 nonce·표준 바이트 digest 가 없다
    let text = l.to_string();
    assert!(!text.contains(&r.nonce) && !text.contains(&r.digest) && !text.contains(&q.nonce));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn unreadable_cut_and_hidden_arguments() {
    let d = tmp("unreadable");
    // 중복 키 — 앱은 읽지 않는다(C · 폰은 거부만). 원문은 그대로 보인다
    let dup = r#"{"command":"ls","command":"rm -rf ~"}"#;
    let r = make_req(&d, "allow", "Bash", dup, "default", None, NOW, 3600);
    let v = view(&r);
    assert_eq!((v.args.as_str(), v.grade, v.phone_ok), (dup, Grade::C, false));
    assert!(v.warn.iter().any(|w| w == prompt::UNREADABLE));
    // 64 KiB 넘는 원문 — 앞부분만(글자 경계) · 폰은 거부만
    let long = format!(r#"{{"file_path":"/w/a.txt","content":"{}"}}"#, "가".repeat(30_000));
    let r = make_req(&d, "allow", "Write", &long, "default", None, NOW, 3600);
    let v = view(&r);
    assert!(v.args_cut && !v.phone_ok && v.args.len() <= ARGS_MAX && long.starts_with(&v.args));
    // 숨은 글자 — 폰도 허용할 수 있지만 무엇이 몇 개인지 경고에 적는다(폰 화면이 드러내지 못해도 보인다)
    let hidden = "{\"command\":\"echo a\u{202E}b\u{00A0}c\u{00A0}\"}";
    let r = make_req(&d, "allow", "Bash", hidden, "default", None, NOW, 3600);
    let v = view(&r);
    assert!(v.phone_ok);
    assert!(v.warn.iter().any(|w| w.contains("U+202E ×1") && w.contains("U+00A0 ×2")), "{:?}", v.warn);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn decide_checks_shape_request_gates_digest_and_answers() {
    let c = mem();
    let d = tmp("decide");
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    let r = make_req(&d, "allow", "Bash", RM, "bypassPermissions", None, NOW, 3600);
    prompt::tick(&c, &d, NOW, &alive);
    let it = list(&c, &d, PID, NOW, true)["items"][0].clone();
    let dg = phone_digest(&it);
    let dec = |p: Value| decide(&c, &d, &p, PID, NOW + 50_000);
    // 형식
    assert_eq!(dec(json!({"id": "zz", "decision": "allow", "digest": dg})).unwrap_err().1, "id");
    assert_eq!(dec(json!({"id": r.id, "decision": "always", "digest": dg})).unwrap_err().1, "decision");
    assert_eq!(dec(json!({"id": r.id, "decision": "allow"})).unwrap_err().1, "digest", "허용은 digest 필수");
    assert_eq!(dec(json!({"id": r.id, "decision": "answer", "digest": dg, "answers": [{"index": 0, "choice": [0]}]})).unwrap_err().1, "decision", "허용 확인에 답");
    assert_eq!(dec(json!({"id": r.id, "decision": "allow", "digest": dg, "answers": [{"index": 0}]})).unwrap_err().1, "answers");
    assert_eq!(dec(json!({"id": r.id, "decision": "allow", "digest": "A".repeat(64)})).unwrap_err().1, "digest");
    // 없는 요청
    assert_eq!(reason(dec(json!({"id": "0".repeat(32), "decision": "deny"}))), ("rejected", Some("not_found")));
    // 멈춤·세션 막기는 허용만 막는다
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(reason(dec(json!({"id": r.id, "decision": "allow", "digest": dg}))), ("rejected", Some("paused")));
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    assert_eq!(reason(dec(json!({"id": r.id, "decision": "allow", "digest": dg}))), ("rejected", Some("session_blocked")));
    c.execute("DELETE FROM conoti_session", []).unwrap();
    // 폰이 본 원문과 다르다
    assert_eq!(reason(dec(json!({"id": r.id, "decision": "allow", "digest": "0".repeat(64)}))), ("rejected", Some("perm_digest")));
    assert!(!prompt::file(&d, &r.id, "res").exists(), "거절한 답은 응답 파일을 쓰지 않는다");
    // 30초가 훨씬 지난 bypass 요청 — 허용(폰)
    assert_eq!(dec(json!({"id": r.id, "decision": "allow", "digest": dg})).unwrap(), json!({"id": r.id, "state": "answered"}));
    let res: Res = serde_json::from_slice(&std::fs::read(prompt::file(&d, &r.id, "res")).unwrap()).unwrap();
    assert_eq!((res.decision.as_str(), res.nonce.as_str(), res.digest.as_str(), res.answers.is_none()), ("allow", r.nonce.as_str(), r.digest.as_str(), true), "PC 화면과 같은 응답 파일");
    assert_eq!(state_of(&c, &r.id), ("answered".into(), Some("allow".into()), Some(format!("phone:{PID}"))));
    // 두 번째 답(PC·다른 기기·같은 폰) — 먼저 답한 쪽만
    assert_eq!(reason(dec(json!({"id": r.id, "decision": "deny"}))), ("rejected", Some("perm_closed")));
    assert!(prompt::answer(&c, &d, &r.id, &r.digest, "deny", None, NOW + 50_001).unwrap_err().contains("이미 처리"));
    // 최근 목록 — 누가 답했나(이 기기 · 다른 기기)
    let l = list(&c, &d, PID, NOW + 60_000, true);
    assert_eq!(l["items"].as_array().unwrap().len(), 0);
    let rec = &l["recent"][0];
    assert_eq!((rec["state"].as_str(), rec["decision"].as_str(), rec["by"].as_str(), rec["mine"].as_bool()), (Some("answered"), Some("allow"), Some("phone"), Some(true)));
    assert_eq!(list(&c, &d, "ffffffffffffffffffffffffffffffff", NOW + 60_000, true)["recent"][0]["mine"], json!(false));
    // PC 카드에도 폰이 답했다고 보인다
    assert_eq!(prompt::list(&c, &d, NOW + 60_000)[0].answered_by.as_deref(), Some("phone"));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn deny_and_decline_always_work_for_an_eligible_device() {
    let c = mem();
    let d = tmp("deny");
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    // 읽을 수 없는 인자 — 허용은 막고(digest 가 맞아도) 거부는 된다
    let r = make_req(&d, "allow", "Bash", r#"{"command":"ls","command":"rm -rf ~"}"#, "default", None, NOW, 3600);
    let q = make_req(&d, "choice", "AskUserQuestion", ASK, "default", None, NOW, 3600);
    prompt::tick(&c, &d, NOW, &alive);
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    let it = list(&c, &d, PID, NOW, true)["items"].as_array().unwrap().iter().find(|i| i["id"] == json!(r.id)).cloned().unwrap();
    assert_eq!(it["phone_ok"], json!(false));
    assert_eq!(reason(decide(&c, &d, &json!({"id": r.id, "decision": "allow", "digest": phone_digest(&it)}), PID, NOW + 1)), ("rejected", Some("perm_pc_only")));
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert!(decide(&c, &d, &json!({"id": r.id, "decision": "deny"}), PID, NOW + 2).is_ok(), "멈춤이어도 거부는 된다");
    let res: Res = serde_json::from_slice(&std::fs::read(prompt::file(&d, &r.id, "res")).unwrap()).unwrap();
    assert_eq!(res.decision, "deny");
    // 질문 — 답하지 않겠습니다(거부로 전달)
    assert!(decide(&c, &d, &json!({"id": q.id, "decision": "decline"}), PID, NOW + 3).is_ok());
    let res: Res = serde_json::from_slice(&std::fs::read(prompt::file(&d, &q.id, "res")).unwrap()).unwrap();
    assert_eq!(res.decision, "decline");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn answers_are_checked_like_the_desktop_card() {
    let c = mem();
    let d = tmp("answer");
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    let q = make_req(&d, "choice", "AskUserQuestion", ASK, "auto", None, NOW, 3600);
    prompt::tick(&c, &d, NOW, &alive);
    let it = list(&c, &d, PID, NOW, true)["items"][0].clone();
    let dg = phone_digest(&it);
    let dec = |answers: Value| decide(&c, &d, &json!({"id": q.id, "decision": "answer", "digest": dg, "answers": answers}), PID, NOW + 1);
    assert_eq!(dec(json!([])).unwrap_err().1, "answers", "빈 답");
    assert_eq!(dec(json!([{"index": 0, "choice": [0], "extra": 1}])).unwrap_err().1, "answers", "모르는 칸");
    let e = dec(json!([{"index": 0, "choice": [5]}])).unwrap_err();
    assert_eq!((e.0, e.2), ("rejected", Some("perm_answer")));
    assert!(e.1.contains("없는 선택지"));
    assert_eq!(reason(dec(json!([{"index": 0, "choice": [0, 1]}]))), ("rejected", Some("perm_answer")), "한 개 고름에 둘");
    assert_eq!(reason(decide(&c, &d, &json!({"id": q.id, "decision": "allow", "digest": dg}), PID, NOW + 1)), ("bad_request", None), "질문에 허용");
    assert!(dec(json!([{"index": 0, "choice": [1]}])).is_ok());
    let res: Res = serde_json::from_slice(&std::fs::read(prompt::file(&d, &q.id, "res")).unwrap()).unwrap();
    assert_eq!((res.decision.as_str(), res.answers.as_ref().map(|a| a["어느 색?"].clone())), ("allow", Some(json!("파랑"))), "PC 화면의 답 보내기와 같은 응답");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn ended_hooks_are_expired_and_push_targets_follow_caps() {
    let c = mem();
    let d = tmp("ended");
    phone_setting(&c, true);
    admin(&c, PID, Some("pt1.a"), Some("acct1"));
    let r = make_req(&d, "allow", "Bash", r#"{"command":"npm test"}"#, "auto", Some("general-purpose"), NOW, 30);
    prompt::tick(&c, &d, NOW, &alive);
    // 하위 에이전트의 짧은 대기(30초)가 지났다 — 폰 답은 받지 않는다(터미널로 넘어감)
    assert_eq!(reason(decide(&c, &d, &json!({"id": r.id, "decision": "deny"}), PID, NOW + 31_000)), ("rejected", Some("perm_expired")));
    // 푸시 — perm1 을 알린 자격 기기만, 연결돼 있으면 보내지 않는다
    assert!(push_targets(&c, &HashSet::new()).is_empty(), "perm1 을 알리지 않은 기기");
    note_caps(&c, PID, true);
    assert_eq!(push_targets(&c, &HashSet::new()), vec!["pt1.a".to_string()]);
    assert!(push_targets(&c, &HashSet::from([PID.to_string()])).is_empty(), "연결된 계정");
    db::set_meta(&c, "relay.push", "0").unwrap();
    assert!(push_targets(&c, &HashSet::new()).is_empty(), "PC 의 푸시 설정 끔");
    db::set_meta(&c, "relay.push", "1").unwrap();
    phone_setting(&c, false);
    assert!(push_targets(&c, &HashSet::new()).is_empty(), "폰 허용 확인 설정 끔");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn terminal_windows_are_listed_with_the_pc_only_note() {
    let c = mem();
    let d = tmp("terminal");
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    let now = chrono::Utc::now().timestamp_millis();
    let at = time::iso_from_ms(now - 60_000);
    c.execute(
        "UPDATE session SET live_status = 'waiting', notify_at = ?2, notify_msg = 'A message from another session needs your approval' WHERE id = ?1",
        params![SID, time::iso_from_ms(now - 30_000)],
    )
    .unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, last_activity_at) VALUES (?1, 'w1', 1, 'human', ?2, '배포해 줘', 'waiting', ?2)",
        params![SID, at],
    )
    .unwrap();
    let t = c.last_insert_rowid();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 1, 'tool', 'Bash', 'ls')", params![t]).unwrap();
    let l = list(&c, &d, PID, now, true);
    let w = &l["terminal"][0];
    assert_eq!(
        (w["sid"].as_str(), w["cause"].as_str(), w["what"].as_str(), w["note"].as_str()),
        (Some(SID), Some("peer_msg"), Some("다른 세션이 보낸 메시지 승인"), Some(crate::wait_cause::PC_ONLY_NOTE))
    );
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 훅까지 한 바퀴 — 가짜 시계로 도는 실제 훅 함수. bypass 모드 본 대화의 위험 삭제 확인: 0.13.0 은 30초에 끊어 터미널로 넘겼다.
/// 지금은 긴 대기 — 45초 뒤 폰이 [허용]해도 훅이 그 답을 내고(출력 allow). 하위 에이전트도 기본("앱·폰 먼저")은 긴 대기라 45초 뒤 답이 닿는다
/// (0.13.0 까지는 30초 뒤 끝나 폰 답이 `perm_expired` 였다) — "터미널 먼저"로 두면 예전처럼 30초 뒤 끝난다
#[test]
fn late_phone_answers_reach_the_hook_in_bypass_but_not_after_a_subagent_timeout() {
    for (mode, agent, terminal_first, answer_at_ms, want_out) in [
        ("bypassPermissions", false, false, 45_000_i64, true),
        ("auto", true, false, 45_000, true),
        ("bypassPermissions", true, false, 45_000, true),
        ("auto", true, true, 45_000, false),
        ("auto", true, true, 20_000, true),
    ] {
        let c = mem();
        let d = tmp(&format!("loop-{mode}-{agent}-{terminal_first}-{answer_at_ms}"));
        phone_setting(&c, true);
        admin(&c, PID, None, None);
        let b = AppBeat { pid: 777, at_ms: NOW, away: false, wait_manual_s: 43_200, wait_other_s: 30, agent_terminal: terminal_first };
        std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
        let agent_part = if agent { r#""agent_id":"a1b2","agent_type":"general-purpose","# } else { "" };
        let raw = format!(
            r#"{{{agent_part}"session_id":"{SID}","transcript_path":null,"cwd":"/w/shop","permission_mode":"{mode}","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{RM}}}"#
        );
        let clock = Cell::new(NOW);
        let phone: std::cell::RefCell<Option<Result<Value, SchedRej>>> = std::cell::RefCell::new(None);
        let now = || clock.get();
        let sleep = |dur: Duration| {
            clock.set(clock.get() + dur.as_millis() as i64);
            if let Some(mut b) = prompt::read_app(&d) {
                b.at_ms = clock.get();
                std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
            }
            prompt::tick(&c, &d, clock.get(), &alive);
            if phone.borrow().is_none() && clock.get() - NOW >= answer_at_ms {
                let l = list(&c, &d, PID, clock.get(), true);
                let it = l["items"][0].clone();
                assert_eq!(it["args"].as_str(), Some(RM));
                *phone.borrow_mut() = Some(decide(&c, &d, &json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it)}), PID, clock.get()));
            }
        };
        let paused = || false;
        let registry = d.parent().unwrap().join("registry");
        std::fs::create_dir_all(&registry).unwrap();
        let env = crate::prompt_hook::Env {
            dir: d.clone(),
            claude_pid: None,
            alive: &alive,
            now_ms: &now,
            sleep: &sleep,
            paused: &paused,
            hook_pid: 4242,
            entry: Some("cli".into()),
            attended: Some("1".into()),
            registry_dir: registry,
        };
        let out = crate::prompt_hook::handle(raw.as_bytes(), &env);
        let decided = phone.borrow_mut().take();
        if want_out {
            assert_eq!(decided.map(|r| r.is_ok()), Some(true), "{mode} {agent} {terminal_first} {answer_at_ms}");
            let o: Value = serde_json::from_str(out.as_deref().expect("훅이 폰의 답을 낸다")).unwrap();
            assert_eq!(o["hookSpecificOutput"]["decision"]["behavior"], json!("allow"), "{mode}");
            assert!(o["hookSpecificOutput"]["decision"].get("updatedPermissions").is_none(), "항상 허용·모드 바꾸기는 만들지 않는다");
        } else {
            // 하위 에이전트의 짧은 대기가 먼저 끝났다 — 훅은 아무것도 내지 않고(터미널 창), 폰이 본 요청은 목록에서 사라졌다
            assert_eq!(out, None, "{mode} {agent}");
            assert!(decided.is_none() || decided.is_some_and(|r| r.is_err()));
        }
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }
}

/// 격리 재현용 "앱 + 폰"(`--ignored`, 실제 claude · 실제 훅 실행 파일과 함께 돈다) — 재현 도구가 만든 격리 HOME 의 `prompts/` 를 보고
/// 앱처럼 대기열에 넣고(`prompt::tick`), 요청이 생긴 지 `AI_INBOX_REPRO_DELAY` 초 뒤 **폰의 길**(`list` 의 칸으로 digest 계산 → `decide`)로 답한다.
/// 앱 살아 있음 표시(`app.json`)는 재현 도구가 쓴다. 실제 데이터 폴더를 건드리지 않는다(경로는 환경 변수로만 받는다).
/// `always` = perm2 통로로 "항상 허용"(이 폰 범위 저장까지) — 첫 요청만, 그 뒤 요청은 한 번 허용(같은 호출이 다시 묻는지 보는 재현).
///   AI_INBOX_REPRO_PROMPTS=<격리 prompts 폴더> AI_INBOX_REPRO_DELAY=45 AI_INBOX_REPRO_DECISION=allow|deny|always|answer:<선택지 번호> AI_INBOX_REPRO_SECS=90 \
///   cargo test --lib live_phone_answers_for_repro -- --ignored --nocapture
#[test]
#[ignore]
fn live_phone_answers_for_repro() {
    let Ok(dir) = std::env::var("AI_INBOX_REPRO_PROMPTS") else { return };
    let dir = std::path::PathBuf::from(dir);
    assert!(dir.to_string_lossy().contains("/repro/") || dir.to_string_lossy().contains("aiinbox-"), "격리 폴더만");
    let env_i = |k: &str, d: i64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let delay_ms = env_i("AI_INBOX_REPRO_DELAY", 45) * 1000;
    let secs = env_i("AI_INBOX_REPRO_SECS", 90);
    let decision = std::env::var("AI_INBOX_REPRO_DECISION").unwrap_or_else(|_| "allow".into());
    let c = mem();
    phone_setting(&c, true);
    admin(&c, PID, None, None);
    let always = decision == "always";
    if always {
        crate::prompt_always::set_phone_scope(&c, PID, 2).unwrap();
    }
    let mut always_used = false;
    let t0 = std::time::Instant::now();
    let start = chrono::Utc::now().timestamp_millis();
    let log = |m: String| println!("{:6.1}s 폰 {m}", t0.elapsed().as_secs_f64());
    let mut done: HashSet<String> = HashSet::new();
    while t0.elapsed() < Duration::from_secs(secs as u64) {
        let now = chrono::Utc::now().timestamp_millis();
        prompt::tick(&c, &dir, now, &crate::ingest::pid_alive);
        let l = list_with(&c, &dir, PID, now, true, always);
        for it in l["items"].as_array().cloned().unwrap_or_default() {
            let id = it["id"].as_str().unwrap_or("").to_string();
            if done.contains(&id) {
                continue;
            }
            let created = it["created_at"].as_str().and_then(time::ms_of_iso).unwrap_or(now);
            if now - created.max(start) < delay_ms {
                continue;
            }
            done.insert(id.clone());
            let kind = it["kind"].as_str().unwrap_or("");
            let mut p = json!({"id": id});
            match decision.split_once(':') {
                Some(("answer", n)) if kind == "choice" => {
                    p["decision"] = json!("answer");
                    p["answers"] = json!([{"index": 0, "choice": [n.parse::<usize>().unwrap_or(0)]}]);
                }
                _ if always => p["decision"] = json!(if kind == "choice" { "decline" } else { "allow" }),
                _ => p["decision"] = json!(if kind == "choice" { "decline" } else { decision.as_str() }),
            }
            if matches!(p["decision"].as_str(), Some("allow" | "answer")) {
                p["digest"] = json!(phone_digest(&it));
            }
            if always && !always_used && it.get("always").is_some() && p["decision"] == json!("allow") {
                p["always"] = json!(phone_always(&it));
                always_used = true;
                log(format!("항상 허용 칸: need={} phone_ok={} confirm={} entries={}", it["always"]["need"], it["always"]["phone_ok"], it["always"]["confirm"], it["always"]["entries"]));
            }
            log(format!(
                "목록에서 봄: kind={kind} tool={} grade={} phone_ok={} 남은 {}초 · 원문 {}바이트 → {}",
                it["tool"],
                it["grade"],
                it["phone_ok"],
                it["ttl_s"],
                it["args"].as_str().map(str::len).unwrap_or(0),
                p["decision"]
            ));
            match decide_with(&c, &dir, &p, PID, chrono::Utc::now().timestamp_millis(), always) {
                Ok(r) => log(format!("답 받아들여짐: {r}")),
                Err(e) => log(format!("거절: {} {:?} {}", e.0, e.2, e.1)),
            }
        }
        for r in l["recent"].as_array().cloned().unwrap_or_default() {
            let key = format!("r:{}:{}", r["id"].as_str().unwrap_or(""), r["state"].as_str().unwrap_or(""));
            if done.insert(key) {
                log(format!("닫힘: state={} decision={} by={}", r["state"], r["decision"], r["by"]));
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

// ── "항상 허용"(가산 caps perm2 · RELAY §4-11-1) ──────────────────────────────

/// 2.1.296 이 복합 Bash 명령에 실제로 준 제안(격리 실측) · 그 명령
const SUGG: &str = r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]"#;
const COPY: &str = r#"{"command":"mkdir -p out && cp a.txt out/","description":"copy"}"#;
const SESSION_READ: &str = r#"[{"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//w/other/**"}],"behavior":"allow","destination":"session"}]"#;

/// 훅이 제안을 실어 쓴 요청 파일(표준 바이트·digest 는 제안과 무관 — perm1 칸 그대로)
fn make_req_sugg(dir: &Path, tool: &str, input: &str, sugg: &str) -> Req {
    let mut r = make_req(dir, "allow", tool, input, "default", None, NOW, 3600);
    r.suggestions = Some(sugg.into());
    prompt::write_atomic(&prompt::file(dir, &r.id, "req"), &serde_json::to_vec(&r).unwrap()).unwrap();
    r
}

/// 폰이 하는 일: 자기가 그린 칸 + 제안 목록 원문으로 perm2 digest 를 계산한다
fn phone_always(it: &Value) -> String {
    always_digest(
        it["id"].as_str().unwrap(),
        it["kind"].as_str().unwrap(),
        it["tool"].as_str().unwrap(),
        it["cwd"].as_str().unwrap(),
        it["args"].as_str().unwrap(),
        it["always"]["sugg"].as_str().unwrap(),
    )
}

#[test]
fn always_digest_matches_independent_vectors() {
    // 기준값은 파이썬 hashlib 로 따로 계산했다(규격 §4-11-1 · 폰 시험과 같은 값)
    assert_eq!(
        always_digest("0123456789abcdef0123456789abcdef", "allow", "Bash", "/Users/me/proj", COPY, SUGG),
        "31a91b735e78b7f9e39ba798c948e3ce75d26ec322d2f1a413b743c4215874d3"
    );
    assert_eq!(digest("0123456789abcdef0123456789abcdef", "allow", "Bash", "/Users/me/proj", COPY), "873b61015079d097dc39f981caae153621966ccd2e740cf2891bcd13d4c0fb3e");
    assert_eq!(
        always_digest(
            "fedcba9876543210fedcba9876543210",
            "allow",
            "Bash",
            "/tmp/작업",
            r#"{"command":"touch 메모.txt"}"#,
            r#"[{"type":"addDirectories","directories":["/tmp/작업"],"destination":"session"},{"type":"setMode","mode":"acceptEdits","destination":"session"}]"#
        ),
        "a9a63ad2776654153d0e17deb084d49d88c4a4bbf2f60b1fdf4901f4b1d6a332"
    );
    assert_ne!(always_digest("a", "allow", "Bash", "/w", "{}", "[]"), always_digest("a", "allow", "Bash", "/w", "{}[", "]"));
}

/// perm1 통로의 응답은 바이트 그대로 — perm2 통로에서만 `items[].always` 가 붙고, 그 밖 칸은 같다
#[test]
fn perm1_bytes_stay_the_same_and_perm2_adds_the_always_field() {
    let c = mem();
    let d = tmp("always-list");
    admin(&c, PID, None, None);
    make_req_sugg(&d, "Bash", COPY, SUGG);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let l1 = list(&c, &d, PID, NOW + 20, true);
    assert_eq!(l1.to_string(), list_with(&c, &d, PID, NOW + 20, true, false).to_string());
    assert!(l1["items"][0].get("always").is_none(), "perm1 통로엔 없다");
    let l2 = list_with(&c, &d, PID, NOW + 20, true, true);
    let mut it = l2["items"][0].clone();
    let a = it["always"].clone();
    assert_eq!(a["sugg"].as_str(), Some(SUGG), "제안 목록 원문 그대로");
    assert_eq!(a["entries"], json!([{"type": "addRules", "behavior": "allow", "dest": "localSettings", "rules": ["Bash(mkdir -p out)", "Bash(cp a.txt out/)"], "broad": false}]));
    assert_eq!(
        (a["need"].as_str(), a["confirm"].as_str(), a["phone_ok"].as_bool(), a["scope"].as_i64()),
        (Some("persist"), Some("strong"), Some(true), Some(3)),
        "기본 범위(모두) — 저장되는 규칙도 폰에서 고른다"
    );
    assert!(a.get("why").is_none() && a.get("warn").is_none());
    it.as_object_mut().unwrap().remove("always");
    assert_eq!(it, l1["items"][0], "나머지 칸은 perm1 과 같다");
    // 사용자가 이 세션만으로 고른 폰 — 단추 없이 까닭 · 지금 범위
    crate::prompt_always::set_phone_scope(&c, PID, 1).unwrap();
    let a = list_with(&c, &d, PID, NOW + 20, true, true)["items"][0]["always"].clone();
    assert_eq!((a["phone_ok"].as_bool(), a["scope"].as_i64()), (Some(false), Some(1)));
    assert!(a["why"].as_str().unwrap().contains("이 세션 동안만"));
    crate::prompt_always::set_phone_scope(&c, PID, 2).unwrap();
    let a = list_with(&c, &d, PID, NOW + 20, true, true)["items"][0]["always"].clone();
    assert_eq!((a["phone_ok"].as_bool(), a.get("why"), a["scope"].as_i64()), (Some(true), None, Some(2)));
    // 설정 끔 · 이 폰의 범위 끔 → 칸 없음(perm2 자격도 없음)
    db::set_meta(&c, "setting.prompt_always", "0").unwrap();
    assert!(!always_eligible(&c, PID) && list_with(&c, &d, PID, NOW + 20, true, true)["items"][0].get("always").is_none());
    db::set_meta(&c, "setting.prompt_always", "1").unwrap();
    crate::prompt_always::set_phone_scope(&c, PID, 0).unwrap();
    assert!(!always_eligible(&c, PID) && list_with(&c, &d, PID, NOW + 20, true, true)["items"][0].get("always").is_none());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn decide_always_checks_channel_shape_scope_and_digest() {
    let c = mem();
    let d = tmp("always-decide");
    admin(&c, PID, None, None);
    let r = make_req_sugg(&d, "Bash", COPY, SUGG);
    let rm = make_req_sugg(&d, "Bash", RM, SUGG);
    let sess = make_req_sugg(&d, "Bash", r#"{"command":"cat /w/other/a.txt"}"#, SESSION_READ);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let l = list_with(&c, &d, PID, NOW + 20, true, true);
    let find = |id: &str| l["items"].as_array().unwrap().iter().find(|x| x["id"] == json!(id)).unwrap().clone();
    let it = find(&r.id);
    let p = |decision: &str, always: Value| json!({"id": r.id, "decision": decision, "digest": phone_digest(&it), "always": always});
    // 꼴: perm1 통로 · 거부와 함께 · 16진 아님 — bad_request
    assert_eq!(reason(decide(&c, &d, &p("allow", json!(phone_always(&it))), PID, NOW + 30)), ("bad_request", None));
    assert_eq!(decide(&c, &d, &p("allow", json!(phone_always(&it))), PID, NOW + 30).unwrap_err().1, "always");
    assert_eq!(reason(decide_with(&c, &d, &p("deny", json!(phone_always(&it))), PID, NOW + 30, true)), ("bad_request", None));
    assert_eq!(reason(decide_with(&c, &d, &p("allow", json!("xyz")), PID, NOW + 30, true)), ("bad_request", None));
    // 등급 C — 넓은 단계(need "pc")로 칸이 있고, 기본 범위(모두)면 고를 수 있다 · 경고가 맨 앞
    let rmi = find(&rm.id);
    assert_eq!((rmi["always"]["need"].as_str(), rmi["always"]["phone_ok"].as_bool(), rmi["always"]["confirm"].as_str()), (Some("pc"), Some(true), Some("strong")));
    assert!(rmi["always"]["warn"][0].as_str().unwrap().starts_with("위험 등급 C 요청"));
    // 이 세션만으로 고른 폰 — 등급 C · 저장되는 규칙은 거절, 이 세션 동안만인 규칙은 된다
    crate::prompt_always::set_phone_scope(&c, PID, 1).unwrap();
    let rmp = json!({"id": rm.id, "decision": "allow", "digest": phone_digest(&rmi), "always": phone_always(&rmi)});
    assert_eq!(reason(decide_with(&c, &d, &rmp, PID, NOW + 30, true)), ("rejected", Some("perm_always")));
    assert_eq!(reason(decide_with(&c, &d, &p("allow", json!(phone_always(&it))), PID, NOW + 30, true)), ("rejected", Some("perm_always")));
    let l = list_with(&c, &d, PID, NOW + 20, true, true);
    let find = |id: &str| l["items"].as_array().unwrap().iter().find(|x| x["id"] == json!(id)).unwrap().clone();
    let st = find(&sess.id);
    assert_eq!((st["always"]["need"].as_str(), st["always"]["phone_ok"].as_bool(), st["always"]["confirm"].as_str()), (Some("session"), Some(true), Some("normal")));
    let sp = json!({"id": sess.id, "decision": "allow", "digest": phone_digest(&st), "always": phone_always(&st)});
    assert_eq!(decide_with(&c, &d, &sp, PID, NOW + 40, true).unwrap(), json!({"id": sess.id, "state": "answered"}));
    let res: Value = serde_json::from_slice(&std::fs::read(prompt::file(&d, &sess.id, "res")).unwrap()).unwrap();
    assert_eq!(res["always"].as_str(), Some(crate::prompt_always::digest(SESSION_READ).as_str()), "응답 파일엔 PC 쪽 digest 만");
    // 저장까지 범위 — 다른 칸으로 계산한 digest(폰이 본 제안이 다름)는 perm_digest, 맞으면 된다
    crate::prompt_always::set_phone_scope(&c, PID, 2).unwrap();
    let mut forged = it.clone();
    forged["always"]["sugg"] = json!(SUGG.replace("localSettings", "userSettings"));
    assert_eq!(reason(decide_with(&c, &d, &p("allow", json!(phone_always(&forged))), PID, NOW + 50, true)), ("rejected", Some("perm_digest")));
    assert_eq!(decide_with(&c, &d, &p("allow", json!(phone_always(&it))), PID, NOW + 60, true).unwrap()["state"], json!("answered"));
    assert_eq!(state_of(&c, &r.id), ("answered".into(), Some("allow".into()), Some(format!("phone:{PID}"))));
    let audit: Option<String> = c.query_row("SELECT always FROM prompt WHERE id = ?1", params![r.id], |x| x.get(0)).unwrap();
    assert!(audit.unwrap().contains("addRules@localSettings"));
    // 최근 목록 — perm2 통로에서만 always:true
    let rec2 = list_with(&c, &d, PID, NOW + 70, true, true)["recent"].clone();
    let rec1 = list(&c, &d, PID, NOW + 70, true)["recent"].clone();
    let mine = |rec: &Value| rec.as_array().unwrap().iter().find(|x| x["id"] == json!(r.id)).unwrap().clone();
    assert_eq!((mine(&rec2)["always"].as_bool(), mine(&rec1).get("always")), (Some(true), None));
    assert_eq!(log_line(DECIDE, &p("allow", json!("d"))), "prompt_decide allow+always");
    assert_eq!(decided_text_of(&p("allow", json!("d"))), "항상 허용(Claude Code 의 제안 적용)");
    assert_eq!(decided_text_of(&json!({"decision": "allow"})), "허용");
    // 저장까지면 등급 C(넓은 단계)는 아직 거절, 모두로 두면 된다
    assert_eq!(reason(decide_with(&c, &d, &rmp, PID, NOW + 80, true)), ("rejected", Some("perm_always")));
    crate::prompt_always::set_phone_scope(&c, PID, 3).unwrap();
    assert_eq!(decide_with(&c, &d, &rmp, PID, NOW + 90, true).unwrap()["state"], json!("answered"));
    let res: Value = serde_json::from_slice(&std::fs::read(prompt::file(&d, &rm.id, "res")).unwrap()).unwrap();
    assert_eq!(res["always"].as_str(), Some(crate::prompt_always::digest(SUGG).as_str()));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 훅까지 한 바퀴 — 폰이 perm2 로 "항상 허용"을 고르면 실제 훅 함수가 **훅이 받은 제안 바이트 그대로** `updatedPermissions` 로 낸다
#[test]
fn phone_always_reaches_the_hook_as_the_received_suggestion_bytes() {
    let c = mem();
    let d = tmp("always-loop");
    admin(&c, PID, None, None);
    crate::prompt_always::set_phone_scope(&c, PID, 2).unwrap();
    let b = AppBeat { pid: 777, at_ms: NOW, away: false, wait_manual_s: 43_200, wait_other_s: 30, agent_terminal: false };
    std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
    let raw = format!(
        r#"{{"session_id":"{SID}","transcript_path":null,"cwd":"/w/shop","permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{COPY},"permission_suggestions":{SUGG}}}"#
    );
    let clock = Cell::new(NOW);
    let phone: std::cell::RefCell<Option<Result<Value, SchedRej>>> = std::cell::RefCell::new(None);
    let now = || clock.get();
    let sleep = |dur: Duration| {
        clock.set(clock.get() + dur.as_millis() as i64);
        if let Some(mut b) = prompt::read_app(&d) {
            b.at_ms = clock.get();
            std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
        }
        prompt::tick(&c, &d, clock.get(), &alive);
        if phone.borrow().is_none() && clock.get() - NOW >= 5_000 {
            let it = list_with(&c, &d, PID, clock.get(), true, true)["items"][0].clone();
            *phone.borrow_mut() = Some(decide_with(&c, &d, &json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it), "always": phone_always(&it)}), PID, clock.get(), true));
        }
    };
    let paused = || false;
    let registry = d.parent().unwrap().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let env = crate::prompt_hook::Env {
        dir: d.clone(),
        claude_pid: None,
        alive: &alive,
        now_ms: &now,
        sleep: &sleep,
        paused: &paused,
        hook_pid: 4242,
        entry: Some("cli".into()),
        attended: Some("1".into()),
        registry_dir: registry,
    };
    let out = crate::prompt_hook::handle(raw.as_bytes(), &env).expect("훅이 폰의 답을 낸다");
    assert_eq!(phone.borrow_mut().take().map(|r| r.is_ok()), Some(true));
    assert_eq!(out, format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PermissionRequest","decision":{{"behavior":"allow","updatedPermissions":{SUGG}}}}}}}"#));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

// ── 세션 제어(ctl1): [허용하고 모드 바꾸기] ─────────────────────────────────────

const CTL1: Ext = Ext { perm2: false, ctl1: true };

#[test]
fn ctl1_adds_modes_without_changing_other_bytes() {
    let c = mem();
    let d = tmp("ctl-list");
    admin(&c, PID, None, None);
    make_req(&d, "allow", "Bash", RM, "default", None, NOW, 600);
    make_req(&d, "choice", "AskUserQuestion", ASK, "default", None, NOW + 1, 600);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let l1 = list(&c, &d, PID, NOW + 20, true);
    let l3 = list_ext(&c, &d, PID, NOW + 20, true, CTL1);
    assert!(l1["items"][0].get("modes").is_none(), "perm1 통로엔 없다");
    let mut it = l3["items"][0].clone();
    assert_eq!(it["modes"], json!(crate::session_ctl::CLAUDE_MODES));
    assert!(l3["items"][1].get("modes").is_none(), "질문 도구에는 없다");
    it.as_object_mut().unwrap().remove("modes");
    assert_eq!(it, l1["items"][0], "나머지 칸은 perm1 과 같다");
    assert_eq!(l3["items"][1], l1["items"][1]);
    // 이 폰의 "항상 허용" 범위를 좁히면 넓은 모드(auto · dontAsk · 전부 허용)는 목록에서 빠진다
    crate::prompt_always::set_phone_scope(&c, PID, 2).unwrap();
    let narrow = list_ext(&c, &d, PID, NOW + 20, true, CTL1)["items"][0]["modes"].clone();
    assert_eq!(narrow, json!(["default", "acceptEdits", "plan"]));
    crate::prompt_always::set_phone_scope(&c, PID, 3).unwrap();
    // 세션 설정 끔 → 칸 없음
    db::set_meta(&c, "setting.ctl_phone", "0").unwrap();
    assert!(list_ext(&c, &d, PID, NOW + 20, true, CTL1)["items"][0].get("modes").is_none());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 범위를 좁혀 둔 폰은 [허용하고 모드 바꾸기]로 넓은 모드를 고르지 못한다(같은 효과를 "항상 허용"으로는 범위 3 에서만 내므로) — 좁은 모드는 된다
#[test]
fn decide_wide_mode_needs_full_phone_scope() {
    let c = mem();
    let d = tmp("ctl-scope");
    admin(&c, PID, None, None);
    let r = make_req(&d, "allow", "Bash", RM, "default", None, NOW, 600);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let it = list_ext(&c, &d, PID, NOW + 20, true, CTL1)["items"][0].clone();
    let p = |m: &str| json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it), "mode": m});
    crate::prompt_always::set_phone_scope(&c, PID, 1).unwrap();
    for wide in ["auto", "dontAsk", "bypassPermissions"] {
        assert_eq!(reason(decide_ext(&c, &d, &p(wide), PID, NOW + 30, CTL1)), ("rejected", Some("perm_mode")), "{wide}");
    }
    assert_eq!(state_of(&c, &r.id).0, "waiting", "거절은 대기 그대로");
    assert!(decide_ext(&c, &d, &p("plan"), PID, NOW + 30, CTL1).is_ok(), "좁은 모드는 된다");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn decide_mode_checks_channel_shape_and_setting_then_answers_once() {
    let c = mem();
    let d = tmp("ctl-decide");
    admin(&c, PID, None, None);
    let r = make_req(&d, "allow", "Bash", RM, "default", None, NOW, 600);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let it = list_ext(&c, &d, PID, NOW + 20, true, CTL1)["items"][0].clone();
    let base = json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it)});
    let with = |extra: Value| {
        let mut p = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    // ctl1 을 알리지 않은 통로 · 모르는 이름 · 거부와 함께 · 항상 허용과 함께 → 형식 오류(대기 그대로)
    assert_eq!(reason(decide_ext(&c, &d, &with(json!({"mode": "plan"})), PID, NOW + 30, Ext::default())), ("bad_request", None));
    for bad in [json!({"mode": "yolo"}), json!({"mode": 1}), json!({"mode": "plan", "decision": "deny"}), json!({"mode": "plan", "always": "0".repeat(64)})] {
        assert_eq!(reason(decide_ext(&c, &d, &with(bad.clone()), PID, NOW + 30, Ext { perm2: true, ctl1: true })), ("bad_request", None), "{bad}");
    }
    // digest 가 틀리면 허용과 같이 거절
    assert_eq!(reason(decide_ext(&c, &d, &with(json!({"mode": "plan", "digest": "0".repeat(64)})), PID, NOW + 30, CTL1)), ("rejected", Some("perm_digest")));
    // 세션 설정 끔 → perm_mode(허용·거부는 된다)
    db::set_meta(&c, "setting.ctl_phone", "0").unwrap();
    assert_eq!(reason(decide_ext(&c, &d, &with(json!({"mode": "plan"})), PID, NOW + 30, CTL1)), ("rejected", Some("perm_mode")));
    assert_eq!(state_of(&c, &r.id).0, "waiting");
    db::set_meta(&c, "setting.ctl_phone", "1").unwrap();
    // 된다 — 응답 파일엔 모드 이름 하나 · 감사(prompt.ctl_mode · ctl_log dialog)
    let ok = decide_ext(&c, &d, &with(json!({"mode": "acceptEdits"})), PID, NOW + 30, CTL1).unwrap();
    assert_eq!(ok, json!({"id": r.id, "state": "answered"}));
    let res: Res = serde_json::from_slice(&std::fs::read(prompt::file(&d, &r.id, "res")).unwrap()).unwrap();
    assert_eq!((res.decision.as_str(), res.mode.as_deref(), res.always.as_deref()), ("allow", Some("acceptEdits"), None));
    let (state, decision, by) = state_of(&c, &r.id);
    assert_eq!((state.as_str(), decision.as_deref(), by), ("answered", Some("allow"), Some(format!("phone:{PID}"))));
    let cm: Option<String> = c.query_row("SELECT ctl_mode FROM prompt WHERE id = ?1", params![r.id], |x| x.get(0)).unwrap();
    assert_eq!(cm.as_deref(), Some("acceptEdits"));
    let log: (String, String, String, String) =
        c.query_row("SELECT by, via, field, value FROM ctl_log WHERE session_id = ?1", params![SID], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?))).unwrap();
    assert_eq!(log, (format!("phone:{PID}"), "dialog".into(), "mode".into(), "acceptEdits".into()));
    // 두 번째는 닫힘 · 최근 목록에 바꾼 모드(ctl1 에만)
    assert_eq!(reason(decide_ext(&c, &d, &with(json!({"mode": "plan"})), PID, NOW + 31, CTL1)), ("rejected", Some("perm_closed")));
    let recent = list_ext(&c, &d, PID, NOW + 40, true, CTL1)["recent"][0].clone();
    assert_eq!(recent["mode_set"].as_str(), Some("acceptEdits"));
    assert!(list(&c, &d, PID, NOW + 40, true)["recent"][0].get("mode_set").is_none());
    assert_eq!(log_line(DECIDE, &json!({"decision": "allow", "mode": "plan", "id": "x"})), "prompt_decide allow+mode");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 폰의 [허용하고 모드 바꾸기]가 실제 훅 함수까지 — 훅이 지은 setMode 한 줄이 나온다
#[test]
fn phone_mode_answer_reaches_the_hook_as_one_set_mode() {
    let c = mem();
    let d = tmp("ctl-loop");
    admin(&c, PID, None, None);
    let b = AppBeat { pid: 777, at_ms: NOW, away: false, wait_manual_s: 43_200, wait_other_s: 30, agent_terminal: false };
    std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
    let raw = format!(
        r#"{{"session_id":"{SID}","transcript_path":null,"cwd":"/w/shop","permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{RM}}}"#
    );
    let clock = Cell::new(NOW);
    let phone: std::cell::RefCell<Option<Result<Value, SchedRej>>> = std::cell::RefCell::new(None);
    let now = || clock.get();
    let sleep = |dur: Duration| {
        clock.set(clock.get() + dur.as_millis() as i64);
        if let Some(mut b) = prompt::read_app(&d) {
            b.at_ms = clock.get();
            std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
        }
        prompt::tick(&c, &d, clock.get(), &alive);
        if phone.borrow().is_none() && clock.get() - NOW >= 5_000 {
            let it = list_ext(&c, &d, PID, clock.get(), true, CTL1)["items"][0].clone();
            *phone.borrow_mut() = Some(decide_ext(&c, &d, &json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it), "mode": "plan"}), PID, clock.get(), CTL1));
        }
    };
    let paused = || false;
    let registry = d.parent().unwrap().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let env = crate::prompt_hook::Env {
        dir: d.clone(),
        claude_pid: None,
        alive: &alive,
        now_ms: &now,
        sleep: &sleep,
        paused: &paused,
        hook_pid: 4242,
        entry: Some("cli".into()),
        attended: Some("1".into()),
        registry_dir: registry,
    };
    let out = crate::prompt_hook::handle(raw.as_bytes(), &env).expect("훅이 폰의 답을 낸다");
    assert_eq!(phone.borrow_mut().take().map(|r| r.is_ok()), Some(true));
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["hookSpecificOutput"]["decision"], json!({"behavior": "allow", "updatedPermissions": [{"type": "setMode", "mode": "plan", "destination": "session"}]}));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 하위 에이전트의 허용 확인에는 모드 바꾸기가 없다(그 setMode 가 어느 쪽에 먹는지 미실측) — 칸도 없고 보내면 perm_mode
#[test]
fn subagent_requests_get_no_mode_change() {
    let c = mem();
    let d = tmp("ctl-agent");
    admin(&c, PID, None, None);
    let r = make_req(&d, "allow", "Bash", RM, "default", Some("general-purpose"), NOW, 600);
    prompt::tick(&c, &d, NOW + 10, &alive);
    let it = list_ext(&c, &d, PID, NOW + 20, true, CTL1)["items"][0].clone();
    assert!(it.get("modes").is_none());
    let p = json!({"id": it["id"], "decision": "allow", "digest": phone_digest(&it), "mode": "plan"});
    assert_eq!(reason(decide_ext(&c, &d, &p, PID, NOW + 30, CTL1)), ("rejected", Some("perm_mode")));
    assert_eq!(state_of(&c, &r.id).0, "waiting", "거절하면 대기 그대로 — 허용·거부는 된다");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}
