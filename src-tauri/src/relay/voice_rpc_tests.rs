//! `voice_transcript` 형식 검사·허용 순서·오류 글(`voice_rpc::call` — 연결 스레드 없이). 실제 요청 경로는 `client::voice_tests`.
//! 세션·기기·글은 가짜다.

use super::*;
use crate::db;

const SID: &str = "sess-voice-rpc-01";
const VID: &str = "0f8b1c2d-3e4f-4a5b-8c6d-7e8f9a0b1c2d";
const NOW: i64 = 1_791_400_000_000;

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    c.execute("INSERT INTO session (id, title) VALUES (?1, '세션')", params![SID]).unwrap();
    c
}

fn caller(pid: &str, reply: bool, manage: bool) -> Caller<'_> {
    Caller { pid, can_reply: reply, can_manage: manage, can_schedule: false }
}

fn turn(role: &str, text: &str) -> Value {
    json!({"role": role, "text": text, "ts": "2026-10-08T01:23:45.678901Z"})
}

fn body(from: i64, turns: Vec<Value>, ended: bool) -> Value {
    json!({"sid": SID, "vid": VID, "from": from, "turns": turns, "ended": ended})
}

fn go(c: &Connection, who: &Caller, p: &Value) -> Result<Value, SchedRej> {
    let limit = Mutex::new(Limit::default());
    call(c, p, who, &limit, NOW, Instant::now()).0
}

fn code(r: &Result<Value, SchedRej>) -> (&'static str, Option<&'static str>) {
    match r {
        Ok(_) => ("ok", None),
        Err(e) => (e.0, e.2),
    }
}

#[test]
fn malformed_requests_are_bad_request_naming_only_the_field() {
    let c = mem();
    let who = caller("dev-a", true, false);
    let secret_text = "비밀 프로젝트 이름을 말해 줄게";
    let cases: Vec<(Value, &str)> = vec![
        (json!([]), "p"),
        (json!({"vid": VID, "from": 0}), "sid"),
        (json!({"sid": "짧음", "vid": VID, "from": 0}), "sid"),
        (json!({"sid": SID, "vid": "bad vid!", "from": 0}), "vid"),
        (json!({"sid": SID, "vid": VID}), "from"),
        (json!({"sid": SID, "vid": VID, "from": -1}), "from"),
        (json!({"sid": SID, "vid": VID, "from": 1.5}), "from"),
        (json!({"sid": SID, "vid": VID, "from": 0, "turns": "x"}), "turns"),
        (json!({"sid": SID, "vid": VID, "from": 0, "turns": vec![turn("user", "a"); 51]}), "turns"),
        (json!({"sid": SID, "vid": VID, "from": 0, "turns": [turn("user", "a")], "ended": "yes"}), "ended"),
        (body(0, vec![json!({"text": secret_text, "ts": "2026-10-08T01:23:45Z"})], false), "role"),
        (body(0, vec![turn("user", "")], false), "text"),
        (body(0, vec![turn("user", "   \n ")], false), "text"),
        (body(0, vec![turn("user", &"가".repeat(4001))], false), "text"),
        (body(0, vec![turn("user", &format!("{secret_text}\u{1b}[31m"))], false), "text"),
        (body(0, vec![turn("user", &format!("{secret_text}\r"))], false), "text"),
        (body(0, vec![json!({"role": "user", "text": secret_text, "ts": "어제"})], false), "ts"),
        (body(0, vec![json!({"role": "user", "text": secret_text})], false), "ts"),
    ];
    for (p, field) in cases {
        let r = go(&c, &who, &p);
        let e = r.expect_err(&p.to_string());
        assert_eq!((e.0, e.1.as_str(), e.2), ("bad_request", field, None), "{p}");
    }
    // 경계 안쪽은 받는다 — 4,000자 · 50턴 · 줄바꿈·탭 · 선택 칸·모르는 칸 · 마이크로초 시각
    let mut ok = body(0, vec![turn("user", &"가".repeat(4000)); 50], false);
    ok["turns"][1] = json!({"role": "assistant", "text": "줄\n바꿈\t탭", "ts": "2026-10-08T01:23:46Z", "interrupted": true, "truncated": true, "input": "text", "new_field": 1});
    // 50턴 × 4,000자는 48 KiB 를 넘는다 — 크기는 따로 본다
    assert_eq!(go(&c, &who, &ok).unwrap_err().0, "bad_request");
    let mut ok = body(0, (0..50).map(|i| turn(if i % 2 == 0 { "user" } else { "assistant" }, "짧은 말")).collect(), false);
    ok["turns"][1]["interrupted"] = json!(true);
    ok["extra"] = json!("모르는 칸");
    assert_eq!(go(&c, &who, &ok).unwrap(), json!({"have": 50, "ended": false}));
}

#[test]
fn oversized_body_is_refused_before_parsing() {
    let c = mem();
    let who = caller("dev-a", true, false);
    let p = body(0, vec![turn("user", &"a".repeat(4000)); 13], false);
    assert!(serde_json::to_vec(&p).unwrap().len() > P_MAX);
    let e = go(&c, &who, &p).unwrap_err();
    assert_eq!((e.0, e.1.as_str()), ("bad_request", TOO_BIG));
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM voice_note", [], |r| r.get(0)).unwrap(), 0);
}

#[test]
fn permission_order_and_reason_codes_store_nothing_when_refused() {
    let c = mem();
    let p = body(0, vec![turn("user", "로그인 시험 다시 돌려 줘")], false);
    // 보기만 기기
    assert_eq!(code(&go(&c, &caller("dev-v", false, false), &p)), ("rejected", Some("no_permission")));
    // 설정 끔이 먼저
    db::set_meta(&c, crate::voice::ACCEPT_KEY, "0").unwrap();
    assert_eq!(code(&go(&c, &caller("dev-v", false, false), &p)), ("rejected", Some("voice_off")));
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &p)), ("rejected", Some("voice_off")));
    db::set_meta(&c, crate::voice::ACCEPT_KEY, "1").unwrap();
    // 전체 멈춤
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &p)), ("rejected", Some("paused")));
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    // 없는 세션 · 기록 관리를 허용하지 않은 기기의 보관 세션 = not_found(사유 코드 없음)
    let mut gone = p.clone();
    gone["sid"] = json!("sess-not-here-01");
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &gone)), ("not_found", None));
    c.execute("UPDATE session SET hidden = 1 WHERE id = ?1", params![SID]).unwrap();
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &p)), ("not_found", None));
    // 기록 관리 기기에는 보관 세션도 보인다
    assert_eq!(code(&go(&c, &caller("dev-m", true, true), &p)), ("ok", None));
    c.execute("UPDATE session SET hidden = 0 WHERE id = ?1", params![SID]).unwrap();
    // 세션의 폰 답 막기
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &p)), ("rejected", Some("session_blocked")));
    c.execute("UPDATE conoti_session SET mode = 0", []).unwrap();
    // 막힌 동안 아무것도 저장하지 않았다(기록 관리 기기 한 건만)
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM voice_note", [], |r| r.get(0)).unwrap(), 1);
    assert_eq!(code(&go(&c, &caller("dev-a", true, false), &p)), ("ok", None));
    // 같은 vid 를 다른 세션으로 — bad_request(vid)
    c.execute("INSERT INTO session (id, title) VALUES ('sess-voice-rpc-02', '둘째')", []).unwrap();
    let mut moved = body(1, vec![turn("user", "옮김")], false);
    moved["sid"] = json!("sess-voice-rpc-02");
    let e = go(&c, &caller("dev-a", true, false), &moved).unwrap_err();
    assert_eq!((e.0, e.1.as_str()), ("bad_request", "vid"));
}

#[test]
fn refusal_messages_are_fixed_text_without_transcript_or_ids() {
    let c = mem();
    let words = "아무도 몰라야 하는 계획";
    let mut p = body(0, vec![turn("user", words)], false);
    let mut seen = Vec::new();
    db::set_meta(&c, crate::voice::ACCEPT_KEY, "0").unwrap();
    seen.push(go(&c, &caller("dev-a", true, false), &p).unwrap_err());
    db::set_meta(&c, crate::voice::ACCEPT_KEY, "1").unwrap();
    seen.push(go(&c, &caller("dev-a", false, false), &p).unwrap_err());
    p["sid"] = json!("sess-not-here-01");
    seen.push(go(&c, &caller("dev-a", true, false), &p).unwrap_err());
    p["turns"][0]["text"] = json!(format!("{words}\u{7}"));
    seen.push(go(&c, &caller("dev-a", true, false), &p).unwrap_err());
    for e in seen {
        assert!(!e.1.contains(words) && !e.1.contains(VID) && !e.1.contains("sess-"), "{e:?}");
    }
    // 진단 기록 한 줄도 이름·수·바이트만
    let line = log_line(&body(0, vec![turn("user", words), turn("assistant", "답")], true));
    assert!(line.starts_with("voice_transcript 2턴 ") && line.ends_with('B'), "{line}");
    assert!(!line.contains(words) && !line.contains(VID) && !line.contains(SID) && !line.contains("user"), "{line}");
}

#[test]
fn per_device_rate_limit_is_busy_and_other_devices_are_unaffected() {
    let c = mem();
    let limit = Mutex::new(Limit::default());
    let t0 = Instant::now();
    let p = body(0, vec![turn("user", "한 번")], false);
    for i in 0..PER_WINDOW {
        assert!(call(&c, &p, &caller("dev-a", true, false), &limit, NOW, t0).0.is_ok(), "{i}");
    }
    let (r, _) = call(&c, &p, &caller("dev-a", true, false), &limit, NOW, t0);
    assert_eq!(code(&r), ("busy", None));
    assert!(call(&c, &p, &caller("dev-b", true, false), &limit, NOW, t0).0.is_ok());
    // 창이 지나면 다시
    assert!(call(&c, &p, &caller("dev-a", true, false), &limit, NOW, t0 + WINDOW).0.is_ok());
}

#[test]
fn change_signal_only_when_something_was_stored_or_closed() {
    let c = mem();
    let limit = Mutex::new(Limit::default());
    let who = caller("dev-a", true, false);
    let first = call(&c, &body(0, vec![turn("user", "첫 말")], false), &who, &limit, NOW, Instant::now());
    assert_eq!(first.1.as_deref(), Some(SID));
    let again = call(&c, &body(0, vec![turn("user", "첫 말")], false), &who, &limit, NOW, Instant::now());
    assert_eq!((again.0.unwrap(), again.1), (json!({"have": 1, "ended": false}), None), "재전송은 바뀐 것이 없다");
    let end = call(&c, &body(1, vec![], true), &who, &limit, NOW, Instant::now());
    assert_eq!((end.0.unwrap(), end.1.as_deref()), (json!({"have": 1, "ended": true}), Some(SID)));
}
