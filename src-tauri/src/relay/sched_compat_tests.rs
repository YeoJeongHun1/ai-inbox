//! 0.12.0 에서 더한 예약 폰 규격의 회귀 시험(빌드 기능 `p2p` 켬·끔 모두). 진짜 요청 경로(`Runner` + 암호 통로)로 본다.
//!
//! 1. 예약 항목의 `by`(`desktop` | `phone`) — 불투명 분류값이라 기기 pid·이름을 싣지 않는다. `sched_list`·`sched_add`·`sched_edit` 응답 모두.
//!    그 밖의 예약 필드는 이름 그대로(키 목록이 0.10.x 와 `by` 하나만 다르다).
//! 2. 예약 거절 오류 프레임 최상위 `reason_code` — 폰이 아는 여섯 코드(`rpc::REASON_CODES`)만, `err`·`msg` 는 예전 그대로.
//!    사유가 없는 거절(형식 오류·충돌·세션당 상한)과 예약 밖 요청의 오류 프레임에는 키 자체가 없다(바이트까지 예전과 같다).

use super::net_tests::{add_dev, hooks, open, rpc, runner_fixture, ACCT};
use super::device_guard_tests::runner;
use super::*;

const SID: &str = "sess-t8-0001";
const SID_FULL: &str = "sess-t8-0002";

fn seed(c: &Connection) {
    for sid in [SID, SID_FULL] {
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at, live_name) VALUES (?1, '/tmp/x', '2026-10-01T00:00:00Z', '2026-10-01T00:00:00Z', 't8')",
            params![sid],
        )
        .unwrap();
    }
}

fn desktop_schedule(c: &Connection, sid: &str) -> String {
    let n = crate::sched::NewSchedule {
        session_id: sid.into(),
        text: "PC 에서 건 예약".into(),
        atts: vec![],
        quote_turn: None,
        quote_part: None,
        when: crate::sched::WhenIn::After { min: 30 },
        on_missed: "within".into(),
        missed_within_min: None,
        busy_policy: None,
        rid: None,
    };
    crate::sched::add(c, chrono::Utc::now(), crate::conoti::DESKTOP, &n, &crate::sched::LiveProbe).unwrap()["id"].as_str().unwrap().to_string()
}

fn body(rid: &str, sid: &str) -> Value {
    json!({"rid": rid, "sid": sid, "text": "테스트 돌려 줘", "when": {"after_min": 30}})
}

/// 0.10.x 의 `Sched` 키 + 0.12.0 의 `by` 하나
const SCHED_KEYS: [&str; 21] = [
    "id", "sid", "name", "text", "quote", "turn_id", "atts", "at", "kind", "tz", "on_missed", "within_min", "busy", "state", "rev", "created_at", "mine",
    "run", "perm", "sched_warn", "by",
];

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

fn sorted(k: &[&'static str]) -> Vec<&'static str> {
    let mut v = k.to_vec();
    v.sort_unstable();
    v
}

#[test]
fn sched_by_and_reason_code_are_additive() {
    let (shared, c, mut id) = runner_fixture();
    seed(&c);
    let d = add_dev(&c, &mut id, true);
    let other = add_dev(&c, &mut id, true);
    for x in [&d, &other] {
        c.execute("UPDATE relay_device SET can_schedule = 1, kind = 'phone', kind_confirmed = 1 WHERE pid = ?1", [x.hex()]).unwrap();
    }
    let pc = desktop_schedule(&c, SID);
    let theirs = crate::relay::rpc::sched_add(&c, &body("rid-t8-other-01", SID), &crate::relay::rpc::Caller { pid: &other.hex(), can_reply: true, can_manage: true, can_schedule: true })
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut s = open(&mut r, 1, &d);
    assert_eq!(rpc(&mut r, 1, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT}}))["ok"], true);
    let mut n = 1;
    let mut call = |r: &mut Runner, s: &mut Session, m: &str, p: Value| {
        n += 1;
        rpc(r, 1, s, json!({"id": n, "m": m, "p": p}))
    };
    let mut seen: Vec<String> = Vec::new();
    let mut reject = |f: &Value, err: &str, msg_has: &str, reason: Option<&str>| {
        assert_eq!((f["ok"].as_bool(), f["err"].as_str()), (Some(false), Some(err)), "{f}");
        assert!(f["msg"].as_str().unwrap().contains(msg_has), "msg 는 예전 문구 그대로: {f}");
        assert_eq!(f.get("reason_code").and_then(Value::as_str), reason, "{f}");
        let mut k = keys(f);
        k.retain(|k| *k != "reason_code");
        assert_eq!(k, ["err", "id", "msg", "ok"], "오류 프레임은 reason_code 하나만 더한다: {f}");
        if let Some(rc) = f.get("reason_code") {
            seen.push(rc.as_str().unwrap().to_string());
        }
    };

    // ── 1. by ──
    let mine = call(&mut r, &mut s, "sched_add", body("rid-t8-mine-001", SID));
    assert_eq!((mine["ok"].as_bool(), mine["r"]["by"].as_str(), mine["r"]["mine"].as_bool()), (Some(true), Some("phone"), Some(true)), "{mine}");
    assert!(!mine.to_string().contains(&d.hex()), "기기 pid 를 싣지 않는다: {mine}");
    let mine_id = mine["r"]["id"].as_str().unwrap().to_string();
    let l = call(&mut r, &mut s, "sched_list", json!({}));
    let items = l["r"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for it in items {
        assert_eq!(keys(it), sorted(&SCHED_KEYS), "예약 필드는 0.10.x 그대로 + by: {it}");
        let want = if it["id"] == json!(pc) { ("desktop", false) } else { ("phone", it["id"] == json!(mine_id)) };
        assert_eq!((it["by"].as_str().unwrap(), it["mine"].as_bool().unwrap()), want, "{it}");
        assert!(it["id"] != json!(theirs) || it["mine"] == false, "다른 폰이 만든 예약은 by=phone · mine=false");
    }
    assert!(!l.to_string().contains(&other.hex()) && !l.to_string().contains(&d.hex()), "목록에 기기 pid 가 없다");
    let e = call(&mut r, &mut s, "sched_edit", json!({"id": mine_id, "rev": 1, "text": "고친 말", "when": {"after_min": 40}}));
    assert_eq!((e["r"]["by"].as_str(), e["r"]["rev"].as_i64()), (Some("phone"), Some(2)), "{e}");

    // ── 2. reason_code ──
    // not_owner — PC·다른 폰이 만든 예약 고치기·취소
    for sid in [&pc, &theirs] {
        let f = call(&mut r, &mut s, "sched_edit", json!({"id": sid, "rev": 1, "text": "x", "when": {"after_min": 5}}));
        reject(&f, "rejected", "이 기기가 만든 예약만", Some("not_owner"));
        let f = call(&mut r, &mut s, "sched_cancel", json!({"id": sid}));
        reject(&f, "rejected", "이 기기가 만든 예약만", Some("not_owner"));
    }
    // not_found — 없는 예약 · 없는 세션
    reject(&call(&mut r, &mut s, "sched_cancel", json!({"id": "scnope"})), "not_found", "예약이 없습니다", Some("not_found"));
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-nf-0001", "sess-t8-none")), "not_found", "세션이 없습니다", Some("not_found"));
    // 사유가 없는 거절 — 형식 오류 · 충돌 · 세션당 상한(폰의 limit 문구는 기기 24시간 상한 전용이라 달지 않는다)
    reject(&call(&mut r, &mut s, "sched_add", json!({"rid": "x", "sid": SID, "text": "x", "when": {"after_min": 5}})), "bad_request", "rid", None);
    reject(&call(&mut r, &mut s, "sched_edit", json!({"id": mine_id, "rev": 1, "text": "낡은 화면", "when": {"after_min": 5}})), "conflict", "목록을 새로", None);
    for _ in 0..crate::sched::MAX_ACTIVE_PER_SESSION {
        desktop_schedule(&c, SID_FULL);
    }
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-full-001", SID_FULL)), "rejected", "너무 많습니다(세션당", None);
    // paused — 전체 멈춤
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-pause-01", SID)), "rejected", "멈춤", Some("paused"));
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    // session_blocked — 이 세션의 폰 답 막기(만들기 · 받지 못한 예약 보내기 둘 다)
    c.execute("UPDATE schedule SET next_due_at = NULL WHERE id = ?1", params![pc]).unwrap();
    c.execute(
        "INSERT INTO schedule_run (schedule_id, occurrence_at, created_at, state, reason, notified_at) VALUES (?1, '2026-10-01T00:00:00.000Z', '2026-10-01T00:00:00.000Z', 'held', 'ended', 't')",
        params![pc],
    )
    .unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-block-01", SID)), "rejected", "PC 에서 막아 둠", Some("session_blocked"));
    reject(&call(&mut r, &mut s, "sched_act", json!({"id": pc, "op": "send"})), "rejected", "폰 답을 막아 둠", Some("session_blocked"));
    c.execute("DELETE FROM conoti_session", []).unwrap();
    // no_permission — 이 기기의 예약 허용 끔
    c.execute("UPDATE relay_device SET can_schedule = 0 WHERE pid = ?1", [d.hex()]).unwrap();
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-perm-001", SID)), "rejected", "예약 허용을 꺼 둠", Some("no_permission"));
    reject(&call(&mut r, &mut s, "sched_warn_off", json!({"sid": SID})), "rejected", "예약 허용을 꺼 둠", Some("no_permission"));
    c.execute("UPDATE relay_device SET can_schedule = 1 WHERE pid = ?1", [d.hex()]).unwrap();
    // limit — 이 기기의 24시간 생성 상한(취소한 것도 센다)
    let me = crate::relay::rpc::Caller { pid: &d.hex(), can_reply: true, can_manage: true, can_schedule: true };
    let made: i64 = c.query_row("SELECT COUNT(*) FROM schedule WHERE created_by = ?1", [d.hex()], |r| r.get(0)).unwrap();
    for i in made..crate::sched::MAX_DEVICE_ADDS_PER_DAY {
        let v = crate::relay::rpc::sched_add(&c, &body(&format!("rid-t8-lim-{i:05}"), SID), &me).unwrap();
        crate::relay::rpc::sched_cancel(&c, &json!({"id": v["id"]}), &me).unwrap();
    }
    reject(&call(&mut r, &mut s, "sched_add", body("rid-t8-lim-99999", SID)), "rejected", "24시간에", Some("limit"));

    // 예약 밖 요청의 오류 프레임은 바이트까지 예전 그대로(reason_code 없음)
    let u = call(&mut r, &mut s, "no_such", json!({}));
    assert_eq!(u.to_string(), format!(r#"{{"id":{n},"ok":false,"err":"unknown_method","msg":"모르는 요청"}}"#, n = u["id"]), "{u}");
    let t = call(&mut r, &mut s, "turn", json!({"id": 987654}));
    assert_eq!((t["ok"].as_bool(), t.get("reason_code")), (Some(false), None), "{t}");
    // 나온 코드는 모두 폰이 아는 여섯 개 안이고, 여섯 개를 다 시험했다
    seen.sort();
    seen.dedup();
    let mut all: Vec<String> = crate::relay::rpc::REASON_CODES.iter().map(|s| s.to_string()).collect();
    all.sort();
    assert_eq!(seen, all);
}

/// sched.rs 의 문구 → 사유 코드는 문구를 만든 상수·표로만 되찾는다(문구를 고치면 같이 따라온다)
#[test]
fn sched_error_texts_map_to_reason_codes_by_source_constants() {
    use crate::sched::{block_msg, DEVICE_LIMIT, MAX_DEVICE_ADDS_PER_DAY, NO_SESSION};
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    let pid = "d".repeat(32);
    let me = crate::relay::rpc::Caller { pid: &pid, can_reply: true, can_manage: true, can_schedule: true };
    // 없는 세션은 rpc 가 먼저 not_found 로 거른다 — sched::add 의 NO_SESSION 문구는 PC 화면 쪽과 같다
    let e = crate::relay::rpc::sched_add(&c, &body("rid-t8-u-00001", "sess-t8-none"), &me).unwrap_err();
    assert_eq!((e.0, e.2), ("not_found", Some("not_found")));
    assert!(NO_SESSION.contains("세션을 찾을 수 없") && DEVICE_LIMIT.contains("이 기기에서 만든"), "폰 옛 판별(원문)이 쓰는 낱말을 지킨다");
    const { assert!(MAX_DEVICE_ADDS_PER_DAY > 0) };
    for (block, phone_old_word) in [("paused", "멈"), ("session_blocked", "폰 답을 막아"), ("device_off", "답 보내기를 꺼")] {
        assert!(block_msg(block).contains(phone_old_word), "옛 폰 판별 낱말 {phone_old_word} 유지: {}", block_msg(block));
    }
}
