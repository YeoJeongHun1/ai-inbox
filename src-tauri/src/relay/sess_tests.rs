//! 폰의 세션 목록·정리·되돌리기(`session_list`·`session_tidy`·`session_undo` — RELAY §4-6)를 **실제 요청 경로**(Runner — Noise 통로 ·
//! hello · caps · 기기 권한 · xid 재전송 기억)로 본다. 세션 ID·이름은 가짜다. 살아 있음은 실제 `World::now`(시험 세션 ID 는 등록부에 없어 모두 끝남).
//!
//! 못 박는 것: 1) `sess1` 은 알린 클라이언트에게만 되돌려 알린다(옛 폰·알리지 않은 클라이언트의 hello 응답은 그대로)
//! 2) `sess1` 이 없는 통로의 세션 요청은 예전과 같은 `unknown_method` 3) 허용 단계별 허용·거절 4) 미리보기 → 실행 → 되돌리기 왕복과
//! 바뀜 알림 5) 실행·되돌리기의 재전송은 처음 성공을 돌려주고, 미리보기는 기억하지 않는다 6) 크기·횟수 한도(통로는 살아 있다).

use super::net_tests::{add_dev, open, rpc, runner_fixture, Dev, ACCT};
use super::device_guard_tests::runner;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering as AO};

const DAY: i64 = 86_400_000;

/// 오래전에 끝난 세션 셋(같은 이름 둘 + 다른 이름 하나) — 모두 정리 후보
fn seed(c: &Connection) {
    let now = chrono::Utc::now().timestamp_millis();
    for (id, name, ago) in [("sess-ph1-a0001", "alpha", 2 * DAY), ("sess-ph1-a0002", "alpha", 3 * DAY), ("sess-ph1-b0001", "beta", 4 * DAY)] {
        c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, '/work/secret-proj', ?2)", params![id, name]).unwrap();
        let at = time::iso_from_ms(now - ago);
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status, ended_at, read_at, origin)
             VALUES (?1, 'u1', 1, ?2, '비밀 요청 글', '응답 본문 글', 'done', ?2, ?2, 'human')",
            params![id, at],
        )
        .unwrap();
    }
}

fn hidden(c: &Connection, id: &str) -> i64 {
    c.query_row("SELECT hidden FROM session WHERE id = ?1", [id], |r| r.get(0)).unwrap()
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

fn ask(r: &mut Runner, ch: i64, s: &mut Session, id: i64, m: &str, p: Value) -> Value {
    rpc(r, ch, s, json!({"id": id, "m": m, "p": p}))
}

fn ask_x(r: &mut Runner, ch: i64, s: &mut Session, id: i64, m: &str, p: Value, x: &str) -> Value {
    rpc(r, ch, s, json!({"id": id, "m": m, "p": p, "x": x}))
}

#[test]
fn hello_caps_carry_sess1_back_only_to_clients_that_announced_it() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    // 옛 폰(caps 없음) — 응답 모양 그대로(caps 칸 없음)
    let (_, old) = hello(&mut r, 1, &d, None);
    assert_eq!(old["r"], json!({"desktop": "PC", "version": "t", "can_reply": true, "can_manage": true, "can_schedule": false}));
    // caps 를 보냈지만 sess1 은 없음 — 예전과 같은 caps
    let (_, h2) = hello(&mut r, 2, &d, Some(json!(["xid1"])));
    assert_eq!(h2["r"]["caps"], json!(["xid1"]));
    // sess1 을 알리면 되돌려 알린다(모르는 이름은 무시)
    let (_, h3) = hello(&mut r, 3, &d, Some(json!(["xid1", "sess1"])));
    assert_eq!(h3["r"]["caps"], json!(["xid1", "sess1"]));
    let (_, h4) = hello(&mut r, 4, &d, Some(json!(["sess1", "sess2", "nope"])));
    assert_eq!(h4["r"]["caps"], json!(["xid1", "sess1"]));
}

#[test]
fn session_requests_without_sess1_on_the_channel_are_unknown_methods_like_before() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s1, _) = hello(&mut r, 1, &d, None);
    let unknown = ask(&mut r, 1, &mut s1, 2, "zz_not_a_method", json!({}));
    assert_eq!(unknown, json!({"id": 2, "ok": false, "err": "unknown_method", "msg": "모르는 요청"}));
    for m in crate::relay::sess_rpc::METHODS {
        assert_eq!(ask(&mut r, 1, &mut s1, 2, m, json!({"dry": true})), unknown, "옛 폰: {m}");
    }
    let (mut s2, _) = hello(&mut r, 2, &d, Some(json!(["xid1", "focus1", "sess2"])));
    for m in crate::relay::sess_rpc::METHODS {
        assert_eq!(ask(&mut r, 2, &mut s2, 2, m, json!({"dry": true})), unknown, "sess1 없는 새 폰: {m}");
    }
    // 호환 시험의 입구(옛 폰 재현 — caps 없음)도 같다
    let (old, _) = r.call(&d.hex(), &json!({"id": 2, "m": "session_list", "p": {}}));
    assert_eq!(old, unknown);
    // 아무것도 바뀌지 않았다
    assert_eq!(hidden(&c, "sess-ph1-b0001"), 0);
    // sess1 을 알린 통로에서만 받는다
    let (mut s3, _) = hello(&mut r, 3, &d, Some(json!(["sess1"])));
    let ok = ask(&mut r, 3, &mut s3, 2, "session_list", json!({}));
    assert_eq!(ok["ok"], true, "{ok}");
    assert!(!ok.to_string().contains("secret-proj") && !ok.to_string().contains("비밀"), "{ok}");
}

#[test]
fn permission_levels_view_reply_manage_through_the_real_path() {
    let (shared, c, mut id) = runner_fixture();
    let view = add_dev(&c, &mut id, false);
    let reply = add_dev(&c, &mut id, false);
    let mgr = add_dev(&c, &mut id, true);
    c.execute("UPDATE relay_device SET can_reply = 0 WHERE pid = ?1", [view.hex()]).unwrap();
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    for (ch, d, can) in [(1, &view, false), (2, &reply, false), (3, &mgr, true)] {
        let (mut s, h) = hello(&mut r, ch, d, Some(json!(["sess1"])));
        assert_eq!(h["r"]["can_manage"], can);
        let list = ask(&mut r, ch, &mut s, 2, "session_list", json!({}));
        assert_eq!((list["ok"].as_bool(), list["r"]["can_tidy"].as_bool()), (Some(true), Some(can)), "{list}");
        assert_eq!(list["r"].get("undo").is_some(), can, "되돌리기 상태는 기록 관리 기기에만");
        for (m, p) in [("session_tidy", json!({"dry": true})), ("session_undo", json!({}))] {
            let f = ask(&mut r, ch, &mut s, 3, m, p);
            if can {
                assert_eq!(f["ok"], true, "{m}: {f}");
            } else {
                assert_eq!((f["ok"].as_bool(), f["err"].as_str()), (Some(false), Some("rejected")), "{m}: {f}");
            }
        }
    }
    for sid in ["sess-ph1-a0001", "sess-ph1-a0002", "sess-ph1-b0001"] {
        assert_eq!(hidden(&c, sid), 0, "미리보기·빈 되돌리기는 쓰지 않는다");
    }
}

#[test]
fn dry_run_tidy_and_undo_round_trip_with_change_events_and_retransmits() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let k = calls.clone();
    let h = Hooks {
        on_pair_request: Box::new(|_, _| {}),
        on_local_change: Box::new(move |_| {
            k.fetch_add(1, AO::SeqCst);
        }),
    };
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, _) = hello(&mut r, 1, &d, Some(json!(["xid1", "sess1"])));
    let changed0 = shared.changed.load(AO::SeqCst);
    // 미리보기(같은 x 로 두 번 — 기억하지 않으니 매번 새로 계산)
    let pv = ask_x(&mut r, 1, &mut s, 2, "session_tidy", json!({"dry": true}), "dry-1");
    assert_eq!(pv["r"]["n"], 3, "{pv}");
    let plan = pv["r"]["plan"].as_str().unwrap().to_string();
    // 실행
    let run = ask_x(&mut r, 1, &mut s, 3, "session_tidy", json!({"plan": plan}), "run-1");
    assert_eq!((run["ok"].as_bool(), run["r"]["n"].as_i64()), (Some(true), Some(3)), "{run}");
    assert_eq!(hidden(&c, "sess-ph1-b0001"), 1);
    assert_eq!(calls.load(AO::SeqCst), 1, "PC 화면에 알림");
    assert!(shared.changed.load(AO::SeqCst) > changed0, "다른 폰에 바뀜 알림");
    // 응답을 잃고 같은 요청(같은 x·같은 본문)을 다시 보내면 처음 성공 — conflict 가 아니다, 다시 적용하지 않는다
    let again = ask_x(&mut r, 1, &mut s, 4, "session_tidy", json!({"plan": plan}), "run-1");
    assert_eq!(again["r"], run["r"]);
    assert_eq!(calls.load(AO::SeqCst), 1);
    // x 없이 다시 보내면 지금 고른 것(빈 묶음)과 달라 conflict
    let stale = ask(&mut r, 1, &mut s, 5, "session_tidy", json!({"plan": plan}));
    assert_eq!(stale["err"], "conflict");
    // 미리보기는 같은 x 라도 새로 계산(보관 뒤라 0)
    let pv2 = ask_x(&mut r, 1, &mut s, 6, "session_tidy", json!({"dry": true}), "dry-1");
    assert_eq!(pv2["r"]["n"], 0, "{pv2}");
    // 되돌리기 — 쓰기 간격(2초)은 시험에서 비운다
    *shared.sess_limit.lock().unwrap() = crate::relay::sess_rpc::Limit::default();
    let undo = ask_x(&mut r, 1, &mut s, 7, "session_undo", json!({}), "undo-1");
    assert_eq!(undo["r"], json!({"n": 3, "result": "ok"}));
    assert_eq!(hidden(&c, "sess-ph1-b0001"), 0);
    assert_eq!(calls.load(AO::SeqCst), 2);
    let undo2 = ask_x(&mut r, 1, &mut s, 8, "session_undo", json!({}), "undo-1");
    assert_eq!(undo2["r"], undo["r"], "재전송은 처음 성공(“되돌릴 것 없음”이 아니다)");
    let list = ask(&mut r, 1, &mut s, 9, "session_list", json!({}));
    assert_eq!(list["r"]["undo"], Value::Null);
    assert_eq!(list["r"]["groups"][0]["ended"], 2, "{list}");
}

#[test]
fn oversized_and_flooded_session_requests_are_refused_and_the_channel_lives_on() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    seed(&c);
    shared.set_identity_for_test(id.clone());
    let h = super::net_tests::hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let (mut s, _) = hello(&mut r, 1, &d, Some(json!(["sess1"])));
    let big = ask(&mut r, 1, &mut s, 2, "session_tidy", json!({"dry": true, "pad": "x".repeat(crate::relay::sess_rpc::P_MAX)}));
    assert_eq!((big["ok"].as_bool(), big["err"].as_str()), (Some(false), Some("bad_request")), "{big}");
    let mut busy = None;
    for i in 0..(crate::relay::sess_rpc::PER_WINDOW + 1) {
        let f = ask(&mut r, 1, &mut s, 10 + i as i64, "session_list", json!({}));
        if f["ok"] == false {
            busy = Some((i, f));
            break;
        }
    }
    let (i, f) = busy.expect("한도가 걸려야 한다");
    assert_eq!(i, crate::relay::sess_rpc::PER_WINDOW);
    assert_eq!(f["err"], "busy");
    for bad in ["sess-ph1", "alpha", "beta"] {
        assert!(!f.to_string().contains(bad), "{f}");
    }
    // 통로는 살아 있다 — 다른 요청은 그대로
    let other = ask(&mut r, 1, &mut s, 99, "sessions", json!({}));
    assert_eq!(other["ok"], true);
}
