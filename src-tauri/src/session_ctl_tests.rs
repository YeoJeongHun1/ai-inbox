//! 세션 제어(`session_ctl`) — 값 검사 · 덮어쓰기 저장·지움·감사 · 이어 실행 옵션에 얹기(Claude `--permission-mode`·`--model`·`--effort` ·
//! Codex `-c`) · 보기(지금 값 · 적용 시점 · 복사본 위험 · 떠 있는 확인 창) · 폰 말 PC 확인 규칙. 실제 claude·codex 는 띄우지 않는다.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::slash::{LiveInfo, Probe};

static N: AtomicUsize = AtomicUsize::new(0);
const T: &str = "2026-10-13T00:00:00Z";

fn sid() -> String {
    format!("5c5c5c5c-0000-4000-8000-{:012x}", N.fetch_add(1, Ordering::SeqCst) + 1)
}

fn mem(sid: &str, agent: Option<&str>) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute("INSERT INTO session (id, project_dir, live_name, agent, model) VALUES (?1, '/w/app', '세션 제어 시험', ?2, 'claude-opus-5-5')", params![sid, agent])
        .unwrap();
    c
}

fn logs(c: &Connection, sid: &str) -> Vec<(String, String, String, Option<String>)> {
    c.prepare("SELECT by, via, field, value FROM ctl_log WHERE session_id = ?1 ORDER BY id")
        .unwrap()
        .query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .flatten()
        .collect()
}

#[test]
fn values_are_closed_lists_or_a_model_name() {
    for m in CLAUDE_MODES {
        assert!(valid(Agent::Claude, "mode", m), "{m}");
    }
    assert!(valid(Agent::Claude, "mode", "bypassPermissions"), "전부 허용도 고를 수 있다(경고 한 줄)");
    for bad in ["manual", "yolo", "Default", "", "acceptedits"] {
        assert!(!valid(Agent::Claude, "mode", bad), "{bad}");
    }
    for e in CLAUDE_EFFORTS {
        assert!(valid(Agent::Claude, "effort", e));
    }
    assert!(!valid(Agent::Claude, "effort", "ultra") && valid(Agent::Codex, "effort", "ultra"), "Codex 만 ultra");
    assert!(valid(Agent::Codex, "mode", "danger-full-access") && !valid(Agent::Codex, "mode", "acceptEdits"));
    assert!(!valid(Agent::Claude, "mode", "workspace-write"));
    for ok in ["opus", "sonnet[1m]", "claude-opus-5-5", "gpt-6.1-sol", "us.anthropic.claude-sonnet-5-5:0"] {
        assert!(valid(Agent::Claude, "model", ok) && valid(Agent::Codex, "model", ok), "{ok}");
    }
    for bad in ["--dangerously-skip-permissions", "a b", "x\"y", "모델", &"m".repeat(65), "a;rm"] {
        assert!(!valid(Agent::Claude, "model", bad), "{bad}");
    }
    assert!(!valid(Agent::Claude, "color", "red"));
}

#[test]
fn set_saves_clears_and_audits_only_real_changes() {
    let s = sid();
    let c = mem(&s, None);
    assert_eq!(load(&c, &s), Ov::default());
    let ov = set(&c, &s, "mode", Some("plan"), "desktop", "session", T).unwrap();
    assert_eq!(ov.mode.as_deref(), Some("plan"));
    set(&c, &s, "model", Some(" sonnet "), "phone:00ff", "session", T).unwrap();
    set(&c, &s, "effort", Some("high"), "desktop", "session", T).unwrap();
    // 같은 값은 쓰지 않는다(감사도 없음)
    set(&c, &s, "effort", Some("high"), "desktop", "session", T).unwrap();
    assert_eq!(load(&c, &s), Ov { mode: Some("plan".into()), model: Some("sonnet".into()), effort: Some("high".into()) });
    let by: (String,) = c.query_row("SELECT updated_by FROM session_ctl WHERE session_id = ?1", params![s], |r| Ok((r.get(0)?,))).unwrap();
    assert_eq!(by.0, "desktop");
    assert_eq!(logs(&c, &s).len(), 3);
    assert_eq!(logs(&c, &s)[1], ("phone:00ff".into(), "session".into(), "model".into(), Some("sonnet".into())));
    // 틀린 값 · 모르는 칸 · 없는 세션 · 형식 오류 — 저장값 그대로
    assert!(set(&c, &s, "mode", Some("yolo"), "desktop", "session", T).is_err());
    assert!(set(&c, &s, "color", Some("red"), "desktop", "session", T).is_err());
    assert!(set(&c, &sid(), "mode", Some("plan"), "desktop", "session", T).is_err());
    assert!(set(&c, "../x", "mode", Some("plan"), "desktop", "session", T).is_err());
    assert_eq!(load(&c, &s).mode.as_deref(), Some("plan"));
    // 지우기(빈 글 = None) — 셋 다 지우면 행이 없어진다
    set(&c, &s, "mode", None, "desktop", "session", T).unwrap();
    set(&c, &s, "model", Some(""), "desktop", "session", T).unwrap();
    set(&c, &s, "effort", None, "desktop", "session", T).unwrap();
    let n: i64 = c.query_row("SELECT COUNT(*) FROM session_ctl", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
    assert_eq!(logs(&c, &s).last().unwrap().3, None, "지움도 감사에 남는다");
}

#[test]
fn codex_sessions_take_sandbox_and_codex_efforts() {
    let s = sid();
    let c = mem(&s, Some("codex"));
    assert!(set(&c, &s, "mode", Some("bypassPermissions"), "desktop", "session", T).is_err());
    set(&c, &s, "mode", Some("danger-full-access"), "desktop", "session", T).unwrap();
    set(&c, &s, "effort", Some("ultra"), "desktop", "session", T).unwrap();
    assert!(bypass_override(&c, &s), "전권 샌드박스도 전부 허용으로 본다");
    let p = layered(CliPrefs::inherit(), &load(&c, &s), Agent::Codex);
    assert_eq!((p.codex_sandbox.as_deref(), p.codex_effort.as_deref(), p.claude_mode.as_deref()), (Some("danger-full-access"), Some("ultra"), None));
    assert_eq!(crate::cli_prefs::codex_effort_override(&p).as_deref(), Some("model_reasoning_effort=\"ultra\""));
}

#[test]
fn session_overrides_win_over_global_prefs_and_reach_the_resume_flags() {
    let s = sid();
    let c = mem(&s, None);
    let global = CliPrefs { follow: true, claude_mode: Some("acceptEdits".into()), claude_model: Some("haiku".into()), ..Default::default() };
    // 덮어쓰기 없음 = 전역 그대로
    assert_eq!(layered(global.clone(), &load(&c, &s), Agent::Claude), global);
    set(&c, &s, "model", Some("opus"), "desktop", "session", T).unwrap();
    set(&c, &s, "effort", Some("max"), "desktop", "session", T).unwrap();
    let p = layered(global.clone(), &load(&c, &s), Agent::Claude);
    assert_eq!(
        crate::deliver::resume_args(&s, &p, Some("plan"), "말"),
        ["--bg", "--permission-mode", "acceptEdits", "--model", "opus", "--effort", "max", "--resume", &s, "말"],
        "모드는 전역 덮어쓰기 · 모델·effort 는 세션 덮어쓰기"
    );
    set(&c, &s, "mode", Some("bypassPermissions"), "desktop", "session", T).unwrap();
    let p = layered(global, &load(&c, &s), Agent::Claude);
    assert_eq!(crate::deliver::resume_args(&s, &p, None, "말")[1..3], ["--permission-mode", "bypassPermissions"], "사용자가 고른 전부 허용은 그대로");
    assert!(!crate::deliver::resume_args(&s, &p, None, "말").iter().any(|a| a.contains("dangerously")), "전권 플래그는 쓰지 않는다");
    assert_eq!(
        crate::slash::args(&s, crate::slash::Cmd::Compact, &p)[..9],
        ["-p", "--permission-mode", "bypassPermissions", "--model", "opus", "--effort", "max", "--resume", s.as_str()]
    );
    // 따르기 켬 · 덮어쓰기 없음 → 옵션 없음(이전과 같다)
    let none = layered(CliPrefs::inherit(), &Ov::default(), Agent::Claude);
    assert_eq!(crate::deliver::resume_args(&s, &none, Some("plan"), "말"), ["--bg", "--resume", &s, "말"]);
}

#[test]
fn new_task_choices_are_remembered_for_later_resumes() {
    let s = sid();
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    // 세션 행이 아직 없어도(수집 전) 남는다
    let ov = Ov { mode: Some("plan".into()), model: Some("sonnet".into()), effort: None };
    remember_task(&c, &s, Agent::Claude, &ov, T);
    assert_eq!(load(&c, &s), ov);
    assert_eq!(logs(&c, &s).iter().map(|l| (l.1.as_str(), l.2.as_str())).collect::<Vec<_>>(), [("task", "mode"), ("task", "model")]);
    // 틀린 값이 섞이면 아무것도 남기지 않는다 · 빈 선택은 아무것도
    let s2 = sid();
    remember_task(&c, &s2, Agent::Claude, &Ov { mode: Some("read-only".into()), ..Default::default() }, T);
    remember_task(&c, &s2, Agent::Claude, &Ov::default(), T);
    assert_eq!(load(&c, &s2), Ov::default());
    assert_eq!(
        crate::deliver::start_args("이름", &layered(CliPrefs::inherit(), &ov, Agent::Claude), "말"),
        ["--bg", "--name=이름", "--permission-mode", "plan", "--model", "sonnet", "말"]
    );
}

fn probe(live: Option<LiveInfo>) -> Probe {
    Probe { exists: true, live, last: String::new(), name: "세션 제어 시험".into(), ..Default::default() }
}

fn hook(c: &Connection, s: &str, at: &str, mode: &str) {
    c.execute(
        "INSERT INTO hook_event (session_id, event, at, detail) VALUES (?1, 'Stop', ?2, ?3)",
        params![s, at, serde_json::json!({"permission_mode": mode}).to_string()],
    )
    .unwrap();
}

#[test]
fn view_shows_current_values_timing_and_risks() {
    let s = sid();
    let c = mem(&s, None);
    hook(&c, &s, "2026-10-13T00:00:01Z", "default");
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, effort, last_activity_at)
         VALUES (?1, 'u1', 1, 'human', '2026-10-13T00:00:00Z', '일', 'done', 'high', '2026-10-13T00:00:00Z')",
        params![s],
    )
    .unwrap();
    let v = view(&c, &s, &probe(Some(LiveInfo { background: false, idle: true, shell: false, waiting: false })), None).unwrap();
    assert_eq!((v.agent, v.place, v.copy_risk), ("claude", "terminal", false));
    assert_eq!((v.mode.current.as_deref(), v.model.current.as_deref(), v.effort.current.as_deref()), (Some("default"), Some("claude-opus-5-5"), Some("high")));
    assert_eq!((v.mode.when, v.model.when, v.effort.when), ("next_start", "next_start", "next_start"));
    assert!(v.mode.note.contains("터미널에서 실행 중") && v.mode.note.contains("허용하고 모드 바꾸기"));
    assert!(v.model.free && !v.mode.free && !v.effort.free);
    assert_eq!(v.mode.options.iter().map(|o| o.v.as_str()).collect::<Vec<_>>(), CLAUDE_MODES);
    let warned: Vec<&str> = v.mode.options.iter().filter(|o| o.warn.is_some()).map(|o| o.v.as_str()).collect();
    assert_eq!(warned, ["dontAsk", "bypassPermissions"], "경고는 묻지 않음·전부 허용에만");
    assert!(v.dialog.is_none() && v.updated_at.is_none());
    // 확인 창으로 모드를 바꾼 기록이 훅 기록보다 늦으면 그것이 지금 모드
    c.execute(
        "INSERT INTO prompt (id, session_id, kind, source, state, created_at, answered_at, ctl_mode) VALUES ('p1', ?1, 'allow', 'hook', 'answered', ?2, ?3, 'acceptEdits')",
        params![s, "2026-10-13T00:00:02Z", "2026-10-13T00:00:03.000Z"],
    )
    .unwrap();
    assert_eq!(observed(&c, &s, Agent::Claude).0.mode.as_deref(), Some("acceptEdits"));
    hook(&c, &s, "2026-10-13T00:00:04Z", "plan");
    assert_eq!(observed(&c, &s, Agent::Claude).0.mode.as_deref(), Some("plan"), "그 뒤 훅이 본 모드가 더 늦다");
    // 앱이 --bg 로 이은 적 있는 세션 · 쉬는 백그라운드 세션 → 복사본 위험
    db::set_meta(&c, &format!("conoti.bg.{s}"), "abcd1234").unwrap();
    let dialog = Some(Dialog { id: "p2".into(), tool: Some("Bash".into()) });
    set(&c, &s, "mode", Some("auto"), "phone:00ff", "session", T).unwrap();
    let v = view(&c, &s, &probe(None), dialog.clone()).unwrap();
    assert!(v.copy_risk && v.place == "ended");
    assert_eq!((v.mode.set.as_deref(), v.updated_by.as_deref(), v.dialog.clone()), (Some("auto"), Some("phone"), dialog), "폰 번호는 싣지 않는다");
    let j = serde_json::to_value(&v).unwrap();
    for k in ["sid", "agent", "name", "place", "mode", "model", "effort", "dialog", "copy_risk", "updated_at", "updated_by"] {
        assert!(j.get(k).is_some(), "칸 {k}");
    }
    for k in ["current", "set", "when", "note", "options", "free"] {
        assert!(j["mode"].get(k).is_some(), "mode.{k}");
    }
    // (가산) 일하는 중인 바로 넣기 세션 표시는 참일 때만 실린다 — 기존 응답 바이트는 그대로
    assert!(j.get("live_wait").is_none(), "거짓이면 칸이 없다");
    let mut w = v.clone();
    w.live_wait = true;
    assert_eq!(serde_json::to_value(&w).unwrap()["live_wait"], serde_json::json!(true));
    // 실제 보기는 바로 넣을 수 있는 터미널이 일하는 중일 때만 켠다(session_live::TermInfo.busy — apply 와 같은 판정)
    assert!(include_str!("session_ctl.rs").contains("v.live_wait = v.live && t.busy;"));
    assert!(view(&c, &sid(), &probe(None), None).is_none(), "없는 세션");
}

#[test]
fn codex_view_has_no_dialog_and_reads_the_model_cache() {
    let s = sid();
    let c = mem(&s, Some("codex"));
    let v = view(&c, &s, &Probe { exists: true, codex: true, ..Default::default() }, Some(Dialog { id: "x".into(), tool: None })).unwrap();
    assert_eq!((v.agent, v.place, v.copy_risk), ("codex", "codex", false));
    assert!(v.dialog.is_none(), "Codex 에는 확인 창 모드 바꾸기가 없다");
    assert_eq!(v.mode.options.iter().map(|o| o.v.as_str()).collect::<Vec<_>>(), CODEX_SANDBOXES);
    assert!(v.mode.note.contains("열린 Codex 화면이 있으면 바로 바꾸고") && v.mode.note.contains("sandbox_mode"));
    let d = std::env::temp_dir().join(format!("aiinbox-ctl-models-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("models_cache.json");
    std::fs::write(
        &f,
        r#"{"models":[{"slug":"gpt-6.1-sol","display_name":"GPT-6.1-Sol","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"ultra"},{"effort":"weird"}]},
                      {"slug":"gpt-hidden","visibility":"hide"},{"slug":"-bad","visibility":"list"},{"slug":"gpt-5.5"}]}"#,
    )
    .unwrap();
    let m = codex_models_in(&f);
    assert_eq!(m.iter().map(|o| o.v.as_str()).collect::<Vec<_>>(), ["gpt-6.1-sol", "gpt-5.5"]);
    assert_eq!((m[0].label.as_str(), m[0].efforts.clone()), ("GPT-6.1-Sol", vec!["low".to_string(), "ultra".to_string()]));
    assert!(codex_models_in(&d.join("none.json")).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn bypass_override_makes_phone_messages_need_pc_confirmation() {
    let s = sid();
    let c = mem(&s, None);
    hook(&c, &s, "2026-10-13T00:00:01Z", "default");
    let pid = "00112233445566778899aabbccddeeff";
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, origin, acct, last_seen)
         VALUES (?1, '계정 폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', 'account', 'acct0000acct0000', '2026-10-11T00:00:00Z')",
        params![pid],
    )
    .unwrap();
    assert!(!crate::relay::grants::needs_pc_confirm(&c, pid, &s), "default 모드 세션은 바로");
    set(&c, &s, "mode", Some("bypassPermissions"), "desktop", "session", T).unwrap();
    assert!(crate::relay::grants::needs_pc_confirm(&c, pid, &s), "세션 덮어쓰기가 전부 허용이면 PC 확인");
    set(&c, &s, "mode", None, "desktop", "session", T).unwrap();
    assert!(!crate::relay::grants::needs_pc_confirm(&c, pid, &s));
}

#[test]
fn audit_log_keeps_only_recent_rows() {
    let s = sid();
    let c = mem(&s, None);
    for i in 0..(LOG_KEEP + 5) {
        log(&c, &s, "desktop", "session", "effort", Some(if i % 2 == 0 { "low" } else { "high" }), T).unwrap();
    }
    let n: i64 = c.query_row("SELECT COUNT(*) FROM ctl_log", [], |r| r.get(0)).unwrap();
    assert_eq!(n, LOG_KEEP);
}

fn turn(c: &Connection, s: &str, uuid: &str, at: &str, model: Option<&str>, effort: Option<&str>) {
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, model, effort, last_activity_at)
         VALUES (?1, ?2, (SELECT COUNT(*) + 1 FROM turn WHERE session_id = ?1), 'human', ?3, '일', 'done', ?4, ?5, ?3)",
        params![s, uuid, at, model, effort],
    )
    .unwrap();
    if model.is_some() {
        c.execute("UPDATE session SET model = ?2 WHERE id = ?1", params![s, model]).unwrap();
    }
}

fn now_of(v: &CtlView) -> [(Option<&str>, Option<&str>, bool); 3] {
    [&v.mode, &v.model, &v.effort].map(|f| (f.current.as_deref(), f.current_src, f.in_effect))
}

/// 바로 넣기(`now`)로 넣은 칸은 새 요청·훅이 값을 알려 올 때까지 넣은 값이 "지금"이다(`current_src: live` · `in_effect`) — 셋을 차례로
/// 넣어도 칸마다 남는다. 그 뒤 기록이 알려 오면 그 값이 앞서고, 모델 별칭이 가리키는 전체 이름이면 들어가 있는 것(`in_effect`)으로 본다.
/// 변이 검사: `now_value` 가 늘 기록 값을 돌려주면 첫 단언이, `seen_at < 넣은 때` 비교를 빼면 둘째 단언이 빨개진다
#[test]
fn live_applied_values_are_current_until_a_newer_record_reports() {
    use crate::session_live::{record, Applied};
    let s = sid();
    let c = mem(&s, None);
    hook(&c, &s, "2026-10-13T00:00:01Z", "auto");
    turn(&c, &s, "u1", "2026-10-13T00:00:00.000Z", Some("claude-haiku-5-5"), Some("medium"));
    for (f, v) in [("mode", "plan"), ("model", "opus"), ("effort", "high")] {
        set(&c, &s, f, Some(v), "desktop", "session", T).unwrap();
        record(&c, &s, f, Some(v), &Applied::now(None), "2026-10-13T00:01:00.000Z");
    }
    let v = view(&c, &s, &probe(None), None).unwrap();
    assert_eq!(now_of(&v), [(Some("plan"), Some("live"), true), (Some("opus"), Some("live"), true), (Some("high"), Some("live"), true)]);
    let j = serde_json::to_value(&v).unwrap();
    assert_eq!((j["model"]["current"].as_str(), j["model"]["current_src"].as_str(), j["model"]["in_effect"].as_bool()), (Some("opus"), Some("live"), Some(true)));
    assert_eq!(j["last_live"]["field"].as_str(), Some("effort"), "last_live(세션의 마지막 한 건)는 그대로");
    // 그 뒤 새 요청·훅이 실제 값을 알려 오면 그 값이 앞선다 — opus 는 claude-opus-5-5 로 기록된다(들어가 있음) · effort 는 터미널에서 바꿈
    hook(&c, &s, "2026-10-13T00:02:00Z", "plan");
    turn(&c, &s, "u2", "2026-10-13T00:02:00.000Z", Some("claude-opus-5-5"), Some("low"));
    let v = view(&c, &s, &probe(None), None).unwrap();
    assert_eq!(now_of(&v), [(Some("plan"), None, true), (Some("claude-opus-5-5"), None, true), (Some("low"), None, false)]);
    assert!(serde_json::to_value(&v).unwrap()["mode"].get("current_src").is_none(), "기록에서 본 값이면 칸이 없다");
}

/// tmux 화면 아래 줄에서 읽은 모드가 기록(훅)보다 앞선다 — Shift+Tab 으로 바꾼 모드는 다음 요청의 훅에서야 기록에 남는다.
/// `current_src: "screen"` · in_effect 는 덮어쓰기와 화면 값으로 · 바로 넣은 값과 같으면 `live` 그대로
#[test]
fn the_screen_mode_label_beats_the_hook_record() {
    use crate::session_live::{record, Applied};
    let s = sid();
    let c = mem(&s, None);
    hook(&c, &s, "2026-10-13T00:00:01Z", "auto");
    let mut v = view(&c, &s, &probe(None), None).unwrap();
    assert_eq!(now_of(&v)[0], (Some("auto"), None, false));
    seen_on_screen(&mut v.mode, "acceptEdits");
    assert_eq!(now_of(&v)[0], (Some("acceptEdits"), Some("screen"), false));
    assert_eq!(serde_json::to_value(&v).unwrap()["mode"]["current_src"].as_str(), Some("screen"));
    // 덮어쓰기와 같은 화면 값 = 들어가 있음(manual = default) · 다르면 아님
    set(&c, &s, "mode", Some("default"), "desktop", "session", T).unwrap();
    let mut v = view(&c, &s, &probe(None), None).unwrap();
    seen_on_screen(&mut v.mode, "default");
    assert_eq!(now_of(&v)[0], (Some("default"), Some("screen"), true));
    // 바로 넣은 값(live)과 화면이 같으면 live 그대로 · 그 뒤 터미널에서 바꿨으면 화면 값
    set(&c, &s, "mode", Some("plan"), "desktop", "session", T).unwrap();
    record(&c, &s, "mode", Some("plan"), &Applied::now(None), "2026-10-13T00:01:00.000Z");
    let mut v = view(&c, &s, &probe(None), None).unwrap();
    seen_on_screen(&mut v.mode, "plan");
    assert_eq!(now_of(&v)[0], (Some("plan"), Some("live"), true));
    seen_on_screen(&mut v.mode, "auto");
    assert_eq!(now_of(&v)[0], (Some("auto"), Some("screen"), false));
}

/// 바로 넣지 못한 칸(pending · failed · next_resume) · 넣은 값과 지금 덮어쓰기가 다른 칸 · 덮어쓰기가 없는 칸은 기록에서 본 값 그대로.
/// 칸별 기록이 없는 앞 판의 기록은 세션의 마지막 한 건이 그 칸일 때만 본다
#[test]
fn only_a_successful_live_apply_of_the_saved_value_counts() {
    use crate::session_live::{record, Applied};
    let s = sid();
    let c = mem(&s, None);
    turn(&c, &s, "u1", "2026-10-13T00:00:00.000Z", Some("claude-haiku-5-5"), Some("medium"));
    set(&c, &s, "model", Some("sonnet"), "desktop", "session", T).unwrap();
    set(&c, &s, "effort", Some("high"), "desktop", "session", T).unwrap();
    let at = "2026-10-13T00:01:00.000Z";
    for a in [Applied::pending("일하는 중"), Applied::failed("Cursor"), Applied::next("꺼짐")] {
        record(&c, &s, "model", Some("sonnet"), &a, at);
        let v = view(&c, &s, &probe(None), None).unwrap();
        assert_eq!((v.model.current.as_deref(), v.model.current_src, v.model.in_effect), (Some("claude-haiku-5-5"), None, false), "{}", a.applied);
    }
    // 넣은 뒤 덮어쓰기를 다른 값으로 바꿈(그 바꾸기는 넣지 못함) → 기록 값
    record(&c, &s, "effort", Some("high"), &Applied::now(None), at);
    assert_eq!(view(&c, &s, &probe(None), None).unwrap().effort.current_src, Some("live"));
    set(&c, &s, "effort", Some("max"), "desktop", "session", T).unwrap();
    assert_eq!(now_of(&view(&c, &s, &probe(None), None).unwrap())[2], (Some("medium"), None, false));
    // 덮어쓰기를 지우면 넣은 기록이 있어도 기록 값 · in_effect 는 false
    set(&c, &s, "effort", None, "desktop", "session", T).unwrap();
    assert_eq!(now_of(&view(&c, &s, &probe(None), None).unwrap())[2], (Some("medium"), None, false));
    // 앞 판의 기록(칸별 키 없음 — 세션의 마지막 한 건만)
    let x = sid();
    let c = mem(&x, None);
    set(&c, &x, "mode", Some("acceptEdits"), "desktop", "session", T).unwrap();
    set(&c, &x, "model", Some("haiku"), "desktop", "session", T).unwrap();
    let old = serde_json::json!({"field": "mode", "value": "acceptEdits", "applied": "now", "reason": null, "at": at}).to_string();
    db::set_meta(&c, &format!("ctl.live.{x}"), &old).unwrap();
    let v = view(&c, &x, &probe(None), None).unwrap();
    assert_eq!(now_of(&v)[0], (Some("acceptEdits"), Some("live"), true));
    assert_eq!(now_of(&v)[1], (Some("claude-opus-5-5"), None, false), "다른 칸의 기록은 보지 않는다");
}

#[test]
fn model_aliases_agree_with_the_full_names_in_records() {
    for (set, cur) in [
        ("opus", "claude-opus-5-5"),
        ("sonnet[1m]", "claude-sonnet-5-5"),
        ("haiku", "claude-3-5-haiku-20241022"),
        ("sonnet", "us.anthropic.claude-sonnet-5-5:0"),
        ("opusplan", "claude-sonnet-5-5"),
        ("opusplan", "claude-opus-5-5"),
        ("claude-opus-5-5", "claude-opus-5-5"),
        ("fable", "claude-fable-1"),
    ] {
        assert!(agrees(Agent::Claude, "model", set, cur), "{set} ↔ {cur}");
    }
    for (set, cur) in [("haiku", "claude-opus-5-5"), ("opus", "claude-opusx-1"), ("best", "claude-opus-5-5"), ("claude-opus-5-5", "claude-opus-5-6")] {
        assert!(!agrees(Agent::Claude, "model", set, cur), "{set} ↔ {cur}");
    }
    assert!(!agrees(Agent::Codex, "model", "opus", "claude-opus-5-5"), "Codex 는 같은 이름만");
    assert!(agrees(Agent::Claude, "mode", "default", "manual") && !agrees(Agent::Claude, "mode", "plan", "auto"));
    assert!(agrees(Agent::Codex, "effort", "high", "high") && !agrees(Agent::Claude, "effort", "high", "max"));
}
