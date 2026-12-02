//! 폰의 음성 대화 받아쓰기(`voice_transcript` — RELAY §4-7)를 **실제 요청 경로**(Runner — Noise 통로 · hello · caps · 기기 권한)로 본다.
//! 세션 ID·기기·글은 가짜다.
//!
//! 못 박는 것: 1) `voice1` 은 알린 클라이언트에게만 · 설정 켜짐 · 그 기기의 실효 답 보내기일 때만 되돌려 알린다(옛 폰·알리지 않은 클라이언트의
//! hello 응답은 그대로) 2) `voice1` 이 없는 통로의 요청은 예전과 같은 `unknown_method` 3) 허용 단계별 거절과 최상위 `reason_code`
//! 4) 보내기 → `have` 이어받기 → 재전송·겹침·빈 곳 → 다시 붙어 끝 표지 → 끝난 뒤 거절, PC 화면에만 바뀜 알림 5) 폰 `chat` 응답은 바이트 그대로
//! 6) 크기·횟수 한도(통로는 살아 있다) 7) 폰이 실제로 싣는 caps 묶음으로 세션 목록·정리 미리보기와 같은 통로에서 함께

use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::device_guard_tests::runner;
use super::*;
use std::sync::Mutex as StdMutex;

const SID: &str = "sess-voice-ab1-01";
const VID: &str = "6f1c2a3b-4d5e-4f60-8a71-92b3c4d5e6f7";
/// 폰이 hello 에 싣는 caps(코노티 `relayClientCaps(p2p: false)` 와 같은 묶음)
const PHONE_CAPS: [&str; 9] = ["xid1", "relay_text1", "permit1", "claim1", "admin1", "offer2", "voice1", "focus1", "sess1"];

fn seed(c: &Connection) {
    c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, '/work/secret-proj', '음성 시험')", params![SID]).unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status, ended_at, read_at, origin)
         VALUES (?1, 'u1', 1, '2026-10-08T00:00:00.000Z', '앞 요청', '앞 응답', 'done', '2026-10-08T00:00:01.000Z', '2026-10-08T00:00:02.000Z', 'human')",
        params![SID],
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

fn turn(role: &str, text: &str, sec: u32) -> Value {
    json!({"role": role, "text": text, "ts": format!("2026-10-08T01:23:{sec:02}.123456Z")})
}

fn send(r: &mut Runner, ch: i64, s: &mut Session, id: i64, from: i64, turns: Vec<Value>, ended: bool) -> Value {
    rpc(r, ch, s, json!({"id": id, "m": "voice_transcript", "p": {"sid": SID, "vid": VID, "from": from, "turns": turns, "ended": ended}}))
}

fn stored(c: &Connection) -> Vec<(i64, String, String)> {
    c.prepare("SELECT v.i, v.role, v.text FROM voice_turn v JOIN voice_note n ON n.id = v.note_id WHERE n.vid = ?1 ORDER BY v.i")
        .unwrap()
        .query_map([VID], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .flatten()
        .collect()
}

fn recording_hooks() -> (Hooks, Arc<StdMutex<Vec<Vec<String>>>>) {
    let log = Arc::new(StdMutex::new(Vec::new()));
    let l = log.clone();
    (Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(move |s| l.lock().unwrap().push(s)) }, log)
}

#[test]
fn hello_caps_carry_voice1_only_to_announcing_clients_when_on_and_the_device_may_reply() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    let view = add_dev(&c, &mut id, false);
    c.execute("UPDATE relay_device SET can_reply = 0 WHERE pid = ?1", [view.hex()]).unwrap();
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    // 옛 폰(caps 없음) — 응답 모양 그대로(caps 칸 없음)
    let (_, old) = hello(&mut r, 1, &d, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": false, "can_schedule": false}));
    // caps 를 보냈지만 voice1 은 없음 — 예전과 같은 caps
    let (_, h2) = hello(&mut r, 2, &d, Some(json!(["xid1", "sess1"])));
    assert_eq!(h2["r"]["caps"], json!(["xid1", "sess1"]));
    // voice1 을 알리면 되돌려 알린다
    let (_, h3) = hello(&mut r, 3, &d, Some(json!(["xid1", "voice1"])));
    assert_eq!(h3["r"]["caps"], json!(["xid1", "voice1"]));
    // 폰이 실제로 싣는 묶음
    let (_, h4) = hello(&mut r, 4, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(h4["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
    // 보기만 기기에는 알리지 않는다
    let (_, h5) = hello(&mut r, 5, &view, Some(json!(PHONE_CAPS)));
    assert_eq!(h5["r"]["caps"], json!(["xid1", "sess1"]));
    // PC 에서 끄면 알리지 않는다
    crate::db::set_meta(&c, crate::voice::ACCEPT_KEY, "0").unwrap();
    let (_, h6) = hello(&mut r, 6, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(h6["r"]["caps"], json!(["xid1", "sess1"]));
}

#[test]
fn voice_requests_without_voice1_on_the_channel_are_unknown_methods_like_before() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let unknown = |id: i64| json!({"id": id, "ok": false, "err": "unknown_method", "msg": "모르는 요청"});
    let (mut s1, _) = hello(&mut r, 1, &d, None);
    assert_eq!(send(&mut r, 1, &mut s1, 2, 0, vec![turn("user", "옛 폰", 1)], false), unknown(2), "옛 폰");
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(["xid1", "focus1", "sess1"])));
    assert_eq!(send(&mut r, 2, &mut s2, 3, 0, vec![turn("user", "voice1 없는 새 폰", 1)], false), unknown(3));
    // 호환 시험의 입구(옛 폰 재현 — caps 없음)도 같다
    let (old, close) = r.call(&d.hex(), &json!({"id": 4, "m": "voice_transcript", "p": {"sid": SID, "vid": VID, "from": 0, "turns": [turn("user", "x", 1)]}}));
    assert_eq!((old, close), (unknown(4), false), "통로를 닫지 않는다");
    assert!(stored(&c).is_empty(), "아무것도 저장하지 않았다");
    // 통로는 살아 있다
    let next = rpc(&mut r, 2, &mut s2, json!({"id": 5, "m": "sessions", "p": {}}));
    assert_eq!(next["ok"], true);
}

#[test]
fn send_resume_duplicate_reconnect_end_round_trip_and_phone_chat_bytes_stay_the_same() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let (h, changes) = recording_hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, _) = hello(&mut r, 1, &d, Some(json!(PHONE_CAPS)));
    let chat_before = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "chat", "p": {"sid": SID}}));
    let changed0 = shared.changed.load(std::sync::atomic::Ordering::SeqCst);
    // 첫 묶음
    let a = send(&mut r, 1, &mut s, 3, 0, vec![turn("user", "로그인 시험 다시 돌려 줘", 1), turn("assistant", "보낼 지시를 만들게요", 3)], false);
    assert_eq!(a, json!({"id": 3, "ok": true, "r": {"have": 2, "ended": false}}));
    assert_eq!(changes.lock().unwrap().clone(), vec![vec![SID.to_string()]], "PC 화면(그 세션)에만 알린다");
    // 응답을 잃고 같은 묶음을 다시 — 한 번만 저장, 알림 없음
    let b = send(&mut r, 1, &mut s, 4, 0, vec![turn("user", "로그인 시험 다시 돌려 줘", 1), turn("assistant", "보낼 지시를 만들게요", 3)], false);
    assert_eq!(b["r"], json!({"have": 2, "ended": false}));
    assert_eq!(changes.lock().unwrap().len(), 1);
    // 빈 곳(from 4 > have 2) — 저장 없이 have 만(폰은 2 부터 다시)
    let gap = send(&mut r, 1, &mut s, 5, 4, vec![turn("user", "빈 곳 뒤의 말", 9)], false);
    assert_eq!(gap["r"], json!({"have": 2, "ended": false}));
    // 겹친 묶음(1..4) — 새 번호만
    let over = send(&mut r, 1, &mut s, 6, 1, vec![turn("assistant", "보낼 지시를 만들게요", 3), turn("user", "그다음 배포", 5), turn("assistant", "알겠어요", 6)], false);
    assert_eq!(over["r"], json!({"have": 4, "ended": false}));
    // 통로가 끊겼다가 다시 붙는다 — 새 통로에서 have 부터 이어서 끝 표지까지
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(PHONE_CAPS)));
    let end = send(&mut r, 2, &mut s2, 7, 4, vec![turn("user", "고마워", 8)], true);
    assert_eq!(end["r"], json!({"have": 5, "ended": true}));
    // 끝난 뒤의 새 턴은 받지 않는다
    let late = send(&mut r, 2, &mut s2, 8, 5, vec![turn("user", "늦게 온 말", 9)], false);
    assert_eq!(late["r"], json!({"have": 5, "ended": true}));
    let got = stored(&c);
    assert_eq!(
        got.iter().map(|x| (x.0, x.1.as_str(), x.2.as_str())).collect::<Vec<_>>(),
        vec![(0, "user", "로그인 시험 다시 돌려 줘"), (1, "assistant", "보낼 지시를 만들게요"), (2, "user", "그다음 배포"), (3, "assistant", "알겠어요"), (4, "user", "고마워")]
    );
    // PC 화면 목록 — 끝난 노트 하나
    let notes = crate::voice::notes_for(&c, SID, chrono::Utc::now().timestamp_millis()).unwrap();
    assert_eq!((notes.len(), notes[0].n_turns, notes[0].done), (1, 5, true));
    // 폰에는 알리지 않는다(폰 화면에 나오지 않는다) · 폰의 세션 기록 보기는 바이트 그대로(음성 대화가 섞이지 않는다)
    assert_eq!(shared.changed.load(std::sync::atomic::Ordering::SeqCst), changed0);
    let mut chat_after = rpc(&mut r, 2, &mut s2, json!({"id": 2, "m": "chat", "p": {"sid": SID}}));
    chat_after["id"] = chat_before["id"].clone();
    assert_eq!(chat_after.to_string(), chat_before.to_string());
    for w in ["로그인 시험", "고마워", VID] {
        assert!(!chat_after.to_string().contains(w), "{w}");
    }
    let list = rpc(&mut r, 2, &mut s2, json!({"id": 9, "m": "sessions", "p": {}}));
    assert!(!list.to_string().contains("고마워"));
}

#[test]
fn refusals_carry_top_level_reason_codes_and_store_nothing() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, hh) = hello(&mut r, 1, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(hh["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
    let words = "숨겨야 할 말";
    let ask = |r: &mut Runner, s: &mut Session, id: i64| send(r, 1, s, id, 0, vec![turn("user", words, 1)], false);
    // 인사 뒤에 PC 에서 끔 · 답 보내기 끔 · 멈춤 · 세션 막기 · 보관(관리 아님) — 통로의 caps 는 그대로여도 요청마다 다시 본다
    crate::db::set_meta(&c, crate::voice::ACCEPT_KEY, "0").unwrap();
    let f = ask(&mut r, &mut s, 2);
    assert_eq!((f["err"].as_str(), f["reason_code"].as_str()), (Some("rejected"), Some("voice_off")), "{f}");
    crate::db::set_meta(&c, crate::voice::ACCEPT_KEY, "1").unwrap();
    c.execute("UPDATE relay_device SET can_reply = 0 WHERE pid = ?1", [d.hex()]).unwrap();
    let f = ask(&mut r, &mut s, 3);
    assert_eq!((f["err"].as_str(), f["reason_code"].as_str()), (Some("rejected"), Some("no_permission")), "{f}");
    c.execute("UPDATE relay_device SET can_reply = 1 WHERE pid = ?1", [d.hex()]).unwrap();
    crate::db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(ask(&mut r, &mut s, 4)["reason_code"], "paused");
    crate::db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    assert_eq!(ask(&mut r, &mut s, 5)["reason_code"], "session_blocked");
    c.execute("DELETE FROM conoti_session", []).unwrap();
    c.execute("UPDATE session SET hidden = 1 WHERE id = ?1", params![SID]).unwrap();
    let f = ask(&mut r, &mut s, 6);
    assert_eq!(f, json!({"id": 6, "ok": false, "err": "not_found", "msg": "세션이 없습니다"}), "not_found 에는 사유 코드가 없다");
    c.execute("UPDATE session SET hidden = 0 WHERE id = ?1", params![SID]).unwrap();
    assert!(stored(&c).is_empty(), "거절한 동안 아무것도 저장하지 않았다");
    // 형식 오류 프레임에도 사유 코드가 없다(예전 오류 프레임 모양)
    let bad = rpc(&mut r, 1, &mut s, json!({"id": 7, "m": "voice_transcript", "p": {"sid": SID, "vid": VID, "from": -3}}));
    assert_eq!(bad, json!({"id": 7, "ok": false, "err": "bad_request", "msg": "from"}));
    // 다시 받으면 저장한다
    assert_eq!(ask(&mut r, &mut s, 8)["r"], json!({"have": 1, "ended": false}));
}

#[test]
fn oversized_and_flooded_voice_requests_are_refused_and_the_channel_lives_on() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, false);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, _) = hello(&mut r, 1, &d, Some(json!(PHONE_CAPS)));
    let big = send(&mut r, 1, &mut s, 2, 0, vec![turn("user", &"가".repeat(4000), 1); 5], false);
    assert_eq!((big["err"].as_str(), big["msg"].as_str()), (Some("bad_request"), Some("요청이 너무 큽니다")), "{big}");
    let mut busy = None;
    for i in 0..(crate::relay::voice_rpc::PER_WINDOW + 1) {
        let f = send(&mut r, 1, &mut s, 10 + i as i64, 0, vec![turn("user", "같은 말", 1)], false);
        if f["ok"] == false {
            busy = Some((i, f));
            break;
        }
    }
    let (i, f) = busy.expect("한도가 걸려야 한다");
    assert_eq!((i, f["err"].as_str()), (crate::relay::voice_rpc::PER_WINDOW, Some("busy")));
    // 통로는 살아 있다 — 다른 요청은 그대로
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 99, "m": "sessions", "p": {}}))["ok"], true);
    assert_eq!(stored(&c).len(), 1);
}

#[test]
fn the_phones_caps_bundle_serves_session_control_and_voice_on_one_channel() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, hh) = hello(&mut r, 1, &d, Some(json!(PHONE_CAPS)));
    assert_eq!(hh["r"]["caps"], json!(["xid1", "sess1", "voice1"]));
    let list = rpc(&mut r, 1, &mut s, json!({"id": 2, "m": "session_list", "p": {}}));
    assert_eq!(list["ok"], true, "{list}");
    let dry = rpc(&mut r, 1, &mut s, json!({"id": 3, "m": "session_tidy", "p": {"dry": true}, "x": "dry-voice-1"}));
    assert_eq!(dry["ok"], true, "{dry}");
    let v = send(&mut r, 1, &mut s, 4, 0, vec![turn("user", "정리해 줘", 1)], true);
    assert_eq!(v["r"], json!({"have": 1, "ended": true}));
    let undo = rpc(&mut r, 1, &mut s, json!({"id": 5, "m": "session_undo", "p": {}, "x": "undo-voice-1"}));
    assert_eq!((undo["ok"].as_bool(), undo["r"]["result"].as_str()), (Some(true), Some("nothing")), "{undo}");
}
