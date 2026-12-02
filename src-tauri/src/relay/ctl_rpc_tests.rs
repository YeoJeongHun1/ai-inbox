//! 폰의 세션 설정(`ctl_rpc` — RELAY §4-13) — 설정 기본값 · 검사 순서(크기 → 횟수 → 형식 → 설정 → 자격 → 세션 → 멈춤·막기 → 값) ·
//! 보기 모양 · 저장(폰 표지 · 감사) · 진단 기록. 실제 요청 경로(Noise 통로 · hello caps · xid)는 `client` 의 caps 시험이 본다.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use super::*;
use crate::slash::Probe;

const PID: &str = "00112233445566778899aabbccddeeff";
static N: AtomicUsize = AtomicUsize::new(0);

fn sid() -> String {
    format!("c7c7c7c7-0000-4000-8000-{:012x}", N.fetch_add(1, Ordering::SeqCst) + 1)
}

fn mem(sid: &str, agent: Option<&str>) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute("INSERT INTO session (id, project_dir, live_name, agent) VALUES (?1, '/w/app', '설정 시험', ?2)", params![sid, agent]).unwrap();
    c
}

fn admin(c: &Connection, pid: &str) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, last_seen)
         VALUES (?1, '내 폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', '2026-10-11T00:00:00Z')",
        params![pid],
    )
    .unwrap();
}

fn reply_only(c: &Connection, pid: &str) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, last_seen)
         VALUES (?1, '보조 폰', 'cd', 1, 0, 0, 'phone', 1, 0, 't', '2026-10-11T00:00:00Z')",
        params![pid],
    )
    .unwrap();
}

/// 등록부·요청 파일 없이 DB 만 보는 보기
fn view_db(c: &Connection, s: &str) -> Option<session_ctl::CtlView> {
    let codex = session_ctl::agent_of(c, s) == Some(session_ctl::Agent::Codex);
    session_ctl::view(c, s, &Probe { exists: true, codex, ..Default::default() }, None)
}

fn reason(r: Result<Value, SchedRej>) -> (&'static str, Option<&'static str>) {
    let e = r.unwrap_err();
    (e.0, e.2)
}

/// 바로 넣기 가짜 — 실제 터미널·등록부를 보지 않고 칸·값을 까닭에 적어 돌려준다
fn apply_fake(a: &session_live::Ask) -> session_live::Applied {
    session_live::Applied::next(&format!("가짜 {} {}", a.field, a.value.as_deref().unwrap_or("-")))
}

fn call1(c: &Connection, m: &str, p: Value, pid: &str) -> (Result<Value, SchedRej>, bool) {
    call(c, m, &p, pid, &Mutex::new(Limit::default()), &view_db, &apply_fake, Instant::now())
}

#[test]
fn setting_is_on_by_default_respects_stored_off_and_whitelisted() {
    let s = sid();
    let c = mem(&s, None);
    assert!(phone_on(&c), "저장값이 없으면 켬");
    admin(&c, PID);
    assert!(eligible(&c, PID));
    db::set_meta(&c, "setting.ctl_phone", "0").unwrap();
    assert!(!phone_on(&c) && !eligible(&c, PID));
    assert_eq!(setting_ok(SETTING, 1), Some(true));
    assert_eq!(setting_ok(SETTING, 2), Some(false));
    assert_eq!(setting_ok("cmd_phone", 1), None);
}

#[test]
fn call_checks_size_rate_shape_setting_and_device_in_order() {
    let s = sid();
    let c = mem(&s, None);
    let big = json!({"sid": s, "x": "a".repeat(P_MAX)});
    assert_eq!(reason(call1(&c, GET, big, PID).0), ("bad_request", None));
    let lim = Mutex::new(Limit::default());
    let t = Instant::now();
    for _ in 0..PER_WINDOW {
        let _ = call(&c, GET, &json!({"sid": s}), PID, &lim, &view_db, &apply_fake, t);
    }
    assert_eq!(reason(call(&c, GET, &json!({"sid": s}), PID, &lim, &view_db, &apply_fake, t).0), ("busy", None));
    assert_eq!(reason(call1(&c, GET, json!([1]), PID).0), ("bad_request", None));
    // 기기 자격 없음 → no_permission · 설정 끔이 먼저
    assert_eq!(reason(call1(&c, GET, json!({"sid": s}), PID).0), ("rejected", Some("no_permission")));
    reply_only(&c, "ffeeddccbbaa99887766554433221100");
    assert_eq!(reason(call1(&c, GET, json!({"sid": s}), "ffeeddccbbaa99887766554433221100").0), ("rejected", Some("no_permission")));
    admin(&c, PID);
    db::set_meta(&c, "setting.ctl_phone", "0").unwrap();
    assert_eq!(reason(call1(&c, GET, json!({"sid": s}), PID).0), ("rejected", Some("ctl_off")));
    db::set_meta(&c, "setting.ctl_phone", "1").unwrap();
    assert_eq!(reason(call1(&c, GET, json!({"sid": "../x"}), PID).0), ("bad_request", None));
    assert_eq!(reason(call1(&c, GET, json!({"sid": sid()}), PID).0), ("rejected", Some("not_found")));
    let (r, changed) = call1(&c, GET, json!({"sid": s}), PID);
    assert!(!changed);
    let v = r.unwrap();
    assert_eq!((v["sid"].as_str(), v["agent"].as_str(), v["mode"]["when"].as_str()), (Some(s.as_str()), Some("claude"), Some("next_start")));
    assert_eq!(v["mode"]["options"].as_array().unwrap().len(), session_ctl::CLAUDE_MODES.len());
    assert!(v["dialog"].is_null() && v["mode"]["set"].is_null());
}

#[test]
fn set_saves_with_the_phone_mark_and_checks_pause_block_and_values() {
    let s = sid();
    let c = mem(&s, None);
    admin(&c, PID);
    // 형식
    assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "color", "value": "red"}), PID).0), ("bad_request", None));
    assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "mode", "value": 3}), PID).0), ("bad_request", None));
    assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "mode", "value": "a".repeat(81)}), PID).0), ("bad_request", None));
    // 값 — Codex 값 · 모르는 모드 · 옵션 흉내
    for bad in ["workspace-write", "yolo", "--dangerously-skip-permissions"] {
        assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "mode", "value": bad}), PID).0), ("rejected", Some("ctl_value")), "{bad}");
    }
    // 멈춤 · 세션 막기
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "mode", "value": "plan"}), PID).0), ("rejected", Some("paused")));
    assert!(call1(&c, GET, json!({"sid": s}), PID).0.is_ok(), "보기는 된다");
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![s]).unwrap();
    assert_eq!(reason(call1(&c, SET, json!({"sid": s, "field": "mode", "value": "plan"}), PID).0), ("rejected", Some("session_blocked")));
    c.execute("UPDATE conoti_session SET mode = 0 WHERE session_id = ?1", params![s]).unwrap();
    // 바꾸기 — 전부 허용도(경고는 폰이 그린다) · 보기가 돌아온다
    let (r, changed) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": "bypassPermissions"}), PID);
    assert!(changed);
    let v = r.unwrap();
    assert_eq!((v["mode"]["set"].as_str(), v["updated_by"].as_str()), (Some("bypassPermissions"), Some("phone")));
    assert!(v["mode"]["options"].as_array().unwrap().iter().any(|o| o["v"] == "bypassPermissions" && o["warn"].is_string()));
    let by: String = c.query_row("SELECT by FROM ctl_log WHERE session_id = ?1 ORDER BY id DESC LIMIT 1", params![s], |r| r.get(0)).unwrap();
    assert_eq!(by, format!("phone:{PID}"));
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "model", "value": "claude-sonnet-5-5"}), PID);
    assert_eq!(r.unwrap()["model"]["set"].as_str(), Some("claude-sonnet-5-5"));
    // 바로 넣기 결과(가산) — 응답에만 applied·reason, 마지막 결과는 보기의 last_live 로 남는다(칸·값 이름만)
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "effort", "value": "high"}), PID);
    let v = r.unwrap();
    assert_eq!((v["applied"].as_str(), v["reason"].as_str()), (Some("next_resume"), Some("가짜 effort high")));
    assert!(v.get("via").is_none());
    assert_eq!(
        (v["last_live"]["field"].as_str(), v["last_live"]["value"].as_str(), v["last_live"]["applied"].as_str()),
        (Some("effort"), Some("high"), Some("next_resume"))
    );
    let g = call1(&c, GET, json!({"sid": s}), PID).0.unwrap();
    assert!(g.get("applied").is_none() && g.get("reason").is_none(), "보기(get)에는 이번 결과 칸이 없다");
    assert_eq!((g["live"].as_bool(), g.get("term").is_none()), (Some(false), true));
    assert_eq!(g["last_live"]["applied"].as_str(), Some("next_resume"));
    // 지우기(null)
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": null}), PID);
    assert!(r.unwrap()["mode"]["set"].is_null());
    // Codex 세션은 샌드박스
    let x = sid();
    c.execute("INSERT INTO session (id, project_dir, agent) VALUES (?1, '/w/x', 'codex')", params![x]).unwrap();
    assert_eq!(reason(call1(&c, SET, json!({"sid": x, "field": "mode", "value": "plan"}), PID).0), ("rejected", Some("ctl_value")));
    let (r, _) = call1(&c, SET, json!({"sid": x, "field": "mode", "value": "read-only"}), PID);
    assert_eq!(r.unwrap()["agent"].as_str(), Some("codex"));
}

#[test]
fn diagnostics_carry_method_and_field_only() {
    assert_eq!(log_line(SET, &json!({"sid": "5c5c5c5c-0000-4000-8000-000000000001", "field": "model", "value": "opus"})), "session_ctl_set model");
    assert_eq!(log_line(SET, &json!({"field": "mode", "value": null})), "session_ctl_set mode 지움");
    assert_eq!(log_line(SET, &json!({"field": "x"})), "session_ctl_set ?");
    assert_eq!(log_line(GET, &json!({})), "session_ctl_get");
    assert!(set_text(&json!({"field": "mode"})).contains("권한 모드"));
    assert!(REASON_CODES.iter().all(|c| c.len() <= 20));
    assert!(super::super::transport::XID_METHODS.contains(&SET) && !super::super::transport::XID_METHODS.contains(&GET));
}

/// 바로 넣기가 `now` 면 폰 보기의 지금 값(`current` — 이름 그대로)도 넣은 값이다 — 가산 칸 `current_src: "live"` · `in_effect`.
/// 바로 넣지 못한 칸(next_resume)은 기록에서 본 값 그대로이고 `current_src` 칸이 없다
#[test]
fn phone_view_current_follows_a_live_applied_value() {
    let s = sid();
    let c = mem(&s, None);
    admin(&c, PID);
    let now = |_: &session_live::Ask| session_live::Applied::now(None);
    let (r, _) = call(&c, SET, &json!({"sid": s, "field": "effort", "value": "high"}), PID, &Mutex::new(Limit::default()), &view_db, &now, Instant::now());
    let v = r.unwrap();
    assert_eq!(v["applied"].as_str(), Some("now"));
    for v in [v.clone(), call1(&c, GET, json!({"sid": s}), PID).0.unwrap()] {
        assert_eq!((v["effort"]["current"].as_str(), v["effort"]["current_src"].as_str(), v["effort"]["in_effect"].as_bool()), (Some("high"), Some("live"), Some(true)));
        assert_eq!(v["effort"]["set"].as_str(), Some("high"), "덮어쓰기 칸은 그대로");
    }
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": "plan"}), PID);
    let v = r.unwrap();
    assert!(v["mode"]["current"].is_null() && v["mode"].get("current_src").is_none());
    assert_eq!(v["mode"]["in_effect"].as_bool(), Some(false), "next_resume — 다음 이어 실행 때");
    assert_eq!(v["effort"]["current_src"].as_str(), Some("live"), "칸마다 따로 — 뒤 칸의 결과가 앞 칸을 지우지 않는다");
}

/// (재현 막음) QR 기기가 폰에서 전부 허용으로 바꾼 세션 — 그 세션으로 가는 폰 말은 PC 확인(기본 켬 · 설정으로 끔).
/// 전에는 QR 기기 기본(`remote.qr_perm_confirm` 없음)이라 확인 없이 `--permission-mode bypassPermissions` 로 이어 실행됐다
#[test]
fn qr_phone_that_sets_bypass_needs_pc_confirm_by_default() {
    let s = sid();
    let c = mem(&s, None);
    admin(&c, PID); // QR 기기(origin 기본) · 기기 관리 권한
    let (r, changed) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": "bypassPermissions"}), PID);
    assert!(r.is_ok() && changed, "{r:?}");
    assert!(crate::session_ctl::phone_full_override(&c, &s));
    assert!(grants::needs_pc_confirm(&c, PID, &s), "폰이 바꾼 전부 허용 — QR 기기도 PC 확인");
    db::set_meta(&c, &format!("setting.{CONFIRM_SETTING}"), "0").unwrap();
    assert!(!grants::needs_pc_confirm(&c, PID, &s), "설정으로 끄면 예전처럼(QR 기기 기본)");
    db::set_meta(&c, &format!("setting.{CONFIRM_SETTING}"), "1").unwrap();
    // PC 가 고른 전부 허용은 이 규칙이 아니다(기기 출처 규칙 그대로 — QR 기본은 바로)
    let s2 = sid();
    c.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, '/w/app', '둘째')", params![s2]).unwrap();
    crate::session_ctl::set(&c, &s2, "mode", Some("bypassPermissions"), "desktop", "session", "2026-10-16T00:00:00Z").unwrap();
    assert!(!crate::session_ctl::phone_full_override(&c, &s2));
    assert!(!grants::needs_pc_confirm(&c, PID, &s2));
    assert!(setting_ok(CONFIRM_SETTING, 0) == Some(true) && setting_ok(CONFIRM_SETTING, 2) == Some(false));
}

/// 폰별 "항상 허용" 범위를 좁혀 둔 폰은 넓은 모드(auto · dontAsk · 전부 허용)로 세션을 바꾸지 못한다 — 기본 범위("모두")는 그대로 된다
#[test]
fn narrowed_phone_scope_blocks_wide_modes_in_session_ctl() {
    let s = sid();
    let c = mem(&s, None);
    admin(&c, PID);
    crate::prompt_always::set_phone_scope(&c, PID, 1).unwrap();
    for wide in ["bypassPermissions", "auto", "dontAsk"] {
        let (r, changed) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": wide}), PID);
        assert_eq!(reason(r), ("rejected", Some("ctl_scope")), "{wide}");
        assert!(!changed);
    }
    assert!(!crate::session_ctl::bypass_override(&c, &s));
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": "plan"}), PID);
    assert!(r.is_ok(), "좁은 모드는 그대로: {r:?}");
    crate::prompt_always::set_phone_scope(&c, PID, 3).unwrap();
    let (r, _) = call1(&c, SET, json!({"sid": s, "field": "mode", "value": "bypassPermissions"}), PID);
    assert!(r.is_ok(), "범위 '모두'면 된다: {r:?}");
}

/// 0.14.0 으로 처음 켜질 때 이미 기기 관리 권한이 있던 기기만 한 번 적어 화면이 알린다 — 확인하면 끄고, 다시 켜도 또 적지 않는다
#[test]
fn approve_widen_notice_marks_existing_admins_once() {
    let s = sid();
    let c = mem(&s, None);
    admin(&c, PID);
    reply_only(&c, "ffeeddccbbaa99887766554433221100");
    grants::widen_init(&c);
    assert_eq!(grants::widen_pending(&c), vec![PID.to_string()], "관리 권한 기기만");
    let devs = crate::relay::devices(&c);
    assert!(devs.iter().any(|d| d.pid == PID && d.approve_widened));
    assert!(devs.iter().any(|d| d.pid != PID && !d.approve_widened));
    grants::widen_ack(&c);
    assert!(grants::widen_pending(&c).is_empty());
    grants::widen_init(&c);
    assert!(grants::widen_pending(&c).is_empty(), "한 번만 — 다시 켜도 또 적지 않는다");
    // 새로 설치한 PC(기기 없음)는 아무것도 적지 않는다
    let c2 = mem(&sid(), None);
    grants::widen_init(&c2);
    admin(&c2, PID);
    grants::widen_init(&c2);
    assert!(grants::widen_pending(&c2).is_empty(), "이 판에서 새로 준 권한은 확인 창이 넓어진 뜻을 보인다");
}
