//! Codex 요청자 확인(기록 대조) — 여섯 조건(서버·도구·결과 ID·시각·작업 폴더·유일)마다 양성·음성, 하이픈/밑줄 서버 이름, 시각 경계, 충돌, 받았는지.
//! 기록 줄은 실측한 칸 이름(0.146 데스크톱 앱 · 0.160 TUI 의 `item_completed`/`McpToolCall`)을 따르고 값은 모두 지어낸 것이다.

use super::*;
use crate::delegate_job::{self, Req};
use serde_json::json;

const T1: &str = "019a0000-0000-7000-8000-00000000aaa1";
const T2: &str = "019a0000-0000-7000-8000-00000000bbb2";
const OWNER: &str = "00112233445566ff";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-bind-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Codex 가 낸 요청 하나 — MCP 서버가 `at` 에 요청 파일을 쓰고 앱이 거뒀다
fn codex_job(dir: &Path, id: &str, cwd: &str, at: i64) -> Job {
    delegate_job::set_flag_in(dir, delegate_job::ON_CODEX, true).unwrap();
    let req = Req {
        v: 1,
        id: id.into(),
        from: "codex".into(),
        folder: "proj".into(),
        kind: "review".into(),
        scope: "text".into(),
        task: "이 계획을 검토해 줘".into(),
        effort: "medium".into(),
        limit_min: 10,
        owner: OWNER.into(),
        at,
        cwd: cwd.into(),
        ..Req::default()
    };
    delegate_job::submit(dir, &req).unwrap();
    delegate_job::drain(dir, at + 500, &delegate_job::flags_in(dir), &|_| None);
    delegate_job::read_job(dir, id).expect("거둔 요청")
}

/// `item_completed`/`McpToolCall` 한 줄(실측 칸 이름 · 지어낸 값). `started` 는 일부 판에만 있다
#[allow(clippy::too_many_arguments)]
fn mcp_line(thread: &str, server: &str, tool: &str, status: &str, is_error: bool, text: &str, end: i64, dur_ms: i64, started: Option<i64>) -> Value {
    let mut p = json!({
        "type": "item_completed", "thread_id": thread, "turn_id": "019a0000-turn-0001", "completed_at_ms": end,
        "item": {
            "type": "McpToolCall", "id": "call_fake_1", "server": server, "tool": tool,
            "arguments": {"task": "지어낸 요청", "kind": "review"},
            "status": status,
            "result": {"content": [{"type": "text", "text": text}], "isError": is_error},
            "duration": {"secs": dur_ms / 1000, "nanos": (dur_ms % 1000) * 1_000_000}
        }
    });
    if let Some(s) = started {
        p["started_at_ms"] = json!(s);
    }
    json!({"timestamp": "2026-10-12T00:00:00.000Z", "type": "event_msg", "payload": p})
}

fn ok_text(id: &str) -> String {
    json!({"id": id, "state": "pending", "to": "claude", "kind": "review", "scope": "text", "note": "기다리는 중"}).to_string()
}

fn call(thread: &str, id: &str, req_at: i64, cwd: &str) -> Call {
    let mut c = call_of(&mcp_line(thread, "conoti-ai", TOOL, "completed", false, &ok_text(id), req_at + 40_000, 40_500, None)).expect("우리 호출");
    c.cwd = Some(cwd.into());
    c
}

fn tui(cwd: &str, id: &str) -> Meta {
    Meta { id: Some(id.into()), originator: Some(ORIGIN_TUI.into()), subagent: false, cwd: Some(cwd.into()) }
}

fn audit_text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("audit.jsonl")).unwrap_or_default()
}

#[test]
fn call_of_reads_only_our_delegate_task_lines() {
    let t = 1_760_000_000_000;
    let id = "00000000000a0001";
    // 하이픈(등록 이름) — 기록에 그대로 남는다(0.162.1 실측) · 밑줄 꼴은 다른 판 대비로만 받는다
    for server in ["conoti-ai", "conoti_ai"] {
        let c = call_of(&mcp_line(T1, server, "delegate_task", "completed", false, &ok_text(id), t, 41_250, None)).expect(server);
        assert!(c.ok);
        assert_eq!(c.result_id.as_deref(), Some(id));
        assert_eq!((c.thread.as_str(), c.end_ms, c.start_ms), (T1, Some(t), Some(t - 41_250)), "시작 칸이 없으면 끝 − 걸린 시간");
    }
    let c = call_of(&mcp_line(T1, "conoti-ai", "delegate_task", "completed", false, &ok_text(id), t, 41_250, Some(t - 40_000))).unwrap();
    assert_eq!(c.start_ms, Some(t - 40_000), "시작 칸이 있으면 그 값");
    assert!(call_of(&mcp_line(T1, "conoti", "delegate_task", "completed", false, &ok_text(id), t, 1, None)).is_none(), "다른 서버");
    assert!(call_of(&mcp_line(T1, "node_repl", "js", "completed", false, "{}", t, 1, None)).is_none());
    assert!(call_of(&mcp_line(T1, "conoti-ai", "task_status", "completed", false, &ok_text(id), t, 1, None)).is_none(), "상태 조회는 남의 ID 를 넣을 수 있어 근거가 아니다");
    assert!(call_of(&mcp_line(T1, "conoti-ai", "recommend_delegate", "completed", false, "{}", t, 1, None)).is_none());
    let err = call_of(&mcp_line(T1, "conoti-ai", "delegate_task", "completed", true, &ok_text(id), t, 1, None)).unwrap();
    assert!(!err.ok, "오류 결과");
    let failed = call_of(&mcp_line(T1, "conoti-ai", "delegate_task", "failed", false, &ok_text(id), t, 1, None)).unwrap();
    assert!(!failed.ok, "실패한 호출");
    let not_json = call_of(&mcp_line(T1, "conoti-ai", "delegate_task", "completed", false, "id 00000000000a0001", t, 1, None)).unwrap();
    assert_eq!(not_json.result_id, None, "결과 글이 JSON 이 아니면 ID 없음");
    let bad_id = call_of(&mcp_line(T1, "conoti-ai", "delegate_task", "completed", false, &ok_text("../../x"), t, 1, None)).unwrap();
    assert_eq!(bad_id.result_id, None, "요청 ID 꼴만");
    // 다른 꼴의 줄(사용자 말 · response_item)은 보지 않는다
    let user = json!({"type": "event_msg", "payload": {"type": "item_completed", "thread_id": T1, "item": {"type": "UserMessage", "content": [{"type": "text", "text": ok_text(id)}]}}});
    assert!(call_of(&user).is_none());
    let fc = json!({"type": "response_item", "payload": {"type": "function_call", "name": "delegate_task", "namespace": "mcp__conoti-ai", "arguments": "{}", "call_id": "c1"}});
    assert!(call_of(&fc).is_none(), "response_item 꼴은 판마다 달라 보지 않는다");
    // 끝 시각이 없으면 시작도 없다 → 시각 조건에서 떨어진다
    let mut no_end = mcp_line(T1, "conoti-ai", "delegate_task", "completed", false, &ok_text(id), t, 1, None);
    no_end["payload"].as_object_mut().unwrap().remove("completed_at_ms");
    let c = call_of(&no_end).unwrap();
    assert_eq!((c.start_ms, c.end_ms), (None, None));
}

#[test]
fn ids_in_finds_request_ids_after_hash_only() {
    assert_eq!(ids_in("작업 위임 #0123456789abcdef 완료(Claude · 검토)"), vec!["0123456789abcdef"]);
    assert!(ids_in("#0123456789abcdef0 더 긴 글").is_empty(), "17자 이상이면 아니다");
    assert!(ids_in("#0123456789ABCDEF").is_empty(), "대문자는 요청 ID 꼴이 아니다");
    assert!(ids_in("0123456789abcdef").is_empty(), "# 없이는 아니다");
    assert_eq!(ids_in("#0123456789abcdef · #0123456789abcdef · #fedcba9876543210").len(), 2, "중복 제거");
    assert!(ids_in("#가나다라마바사아자차카타파하가나다").is_empty(), "UTF-8 경계");
}

#[test]
fn binds_only_when_all_six_conditions_hold() {
    let dir = tmp("pos");
    let t = now();
    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let cwd = proj.to_string_lossy().to_string();
    let j = codex_job(&dir, "00000000000b0001", &cwd, t);
    assert_eq!((j.req_at, j.cwd.as_str()), (t, cwd.as_str()), "요청 시각·작업 폴더가 상태 파일에 실린다");
    assert_eq!(observe(&dir, T1, &tui(&cwd, T1), &call(T1, &j.id, t, &cwd), t), Outcome::Bound);
    let b = read(&dir, &j.id).unwrap();
    assert_eq!((b.state.as_str(), b.thread.as_str(), b.how.as_str()), (BOUND, T1, "rollout"));
    assert!(b.pushable());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(format!("{}{SUFFIX}", j.id))).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "묶음 파일은 600");
    }
    let a = audit_text(&dir);
    assert!(a.contains("\"ev\":\"bind\"") && a.contains("\"thread\":\"019a00\"") && a.contains("\"origin\":\"tui\""), "{a}");
    assert!(!a.contains(&cwd) && !a.contains("이 계획을 검토해"), "감사 기록에 경로·글 없음");
    // 같은 줄을 다시 읽어도(앱을 다시 켬) 같다
    assert_eq!(observe(&dir, T1, &tui(&cwd, T1), &call(T1, &j.id, t, &cwd), t + 1), Outcome::Again);
    assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")), "임시 파일을 남기지 않는다");
}

#[test]
fn each_condition_refuses_on_its_own() {
    let dir = tmp("neg");
    let t = now();
    let cwd = "/w/proj";
    // 1. 오류 결과 · 다른 도구는 보지 않는다
    let j1 = codex_job(&dir, "00000000000c0001", cwd, t);
    let mut c = call(T1, &j1.id, t, cwd);
    c.ok = false;
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &c, t), Outcome::Ignored);
    let mut c = call(T1, &j1.id, t, cwd);
    c.tool = "task_status".into();
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &c, t), Outcome::Ignored, "task_status 는 근거가 아니다");
    let mut c = call(T1, &j1.id, t, cwd);
    c.server = "conoti".into();
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &c, t), Outcome::Ignored);
    // 2. 요청이 없거나 Codex 가 낸 것이 아니면
    let mut c = call(T1, &j1.id, t, cwd);
    c.result_id = Some("00000000000cffff".into());
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &c, t), Outcome::Ignored, "이 PC 의 요청이 아님");
    let mut claude = j1.clone();
    claude.from = "claude".into();
    assert_eq!(check(&claude, T1, &tui(cwd, T1), &call(T1, &j1.id, t, cwd)), Some("from"));
    // 3. 시각 — 경계 5초
    let c = call(T1, &j1.id, t, cwd);
    let (start, end) = (c.start_ms.unwrap(), c.end_ms.unwrap());
    let at = |req_at: i64| Job { req_at, ..j1.clone() };
    assert_eq!(check(&at(start - SLACK_MS), T1, &tui(cwd, T1), &c), None);
    assert_eq!(check(&at(start - SLACK_MS - 1), T1, &tui(cwd, T1), &c), Some("time"));
    assert_eq!(check(&at(end + SLACK_MS), T1, &tui(cwd, T1), &c), None);
    assert_eq!(check(&at(end + SLACK_MS + 1), T1, &tui(cwd, T1), &c), Some("time"));
    assert_eq!(check(&at(0), T1, &tui(cwd, T1), &c), Some("time"), "옛 상태 파일(요청 시각 없음)");
    let mut no_time = c.clone();
    no_time.start_ms = None;
    assert_eq!(check(&j1, T1, &tui(cwd, T1), &no_time), Some("time"));
    // 4. 작업 폴더
    assert_eq!(check(&j1, T1, &tui(cwd, T1), &call(T1, &j1.id, t, "/w/other")), Some("cwd"));
    assert_eq!(check(&j1, T1, &tui(cwd, T1), &call(T1, &j1.id, t, "/w/proj/")), None, "끝 / 는 같게");
    assert_eq!(check(&Job { cwd: String::new(), ..j1.clone() }, T1, &tui(cwd, T1), &call(T1, &j1.id, t, cwd)), Some("cwd"), "요청에 폴더가 없으면 묶지 않음");
    let mut turnless = call(T1, &j1.id, t, cwd);
    turnless.cwd = None;
    assert_eq!(check(&j1, T1, &tui(cwd, T1), &turnless), None, "턴 폴더가 없으면 첫 줄 폴더");
    assert_eq!(check(&j1, T1, &tui("/w/x", T1), &turnless), Some("cwd"));
    // 5. 스레드 — 줄의 스레드 = 파일의 스레드 · 하위 에이전트 아님
    assert_eq!(check(&j1, T2, &tui(cwd, T2), &call(T1, &j1.id, t, cwd)), Some("thread"), "포크로 복사된 남의 줄");
    let no_meta_id = Meta { id: None, ..tui(cwd, T2) };
    assert_eq!(check(&j1, T2, &no_meta_id, &call(T1, &j1.id, t, cwd)), Some("thread"), "첫 줄을 못 읽어도 파일의 스레드와 대조한다");
    assert_eq!(check(&j1, T1, &Meta { id: None, ..tui(cwd, T1) }, &call(T1, &j1.id, t, cwd)), None);
    assert_eq!(check(&j1, "-x", &no_meta_id, &call("-x", &j1.id, t, cwd)), Some("thread"), "세션 ID 꼴이 아니면");
    assert_eq!(check(&j1, T1, &tui(cwd, T2), &call(T1, &j1.id, t, cwd)), Some("thread"), "첫 줄의 스레드와 다름");
    assert_eq!(check(&j1, T1, &tui(cwd, T1), &call("", &j1.id, t, cwd)), Some("thread"), "스레드 칸 없음");
    let sub = Meta { subagent: true, ..tui(cwd, T1) };
    assert_eq!(check(&j1, T1, &sub, &call(T1, &j1.id, t, cwd)), Some("subagent"));
    let scratch = crate::paths::llm_scratch_dir().join("x").to_string_lossy().to_string();
    let inner = Job { cwd: scratch.clone(), ..j1.clone() };
    assert_eq!(check(&inner, T1, &tui(&scratch, T1), &call(T1, &j1.id, t, &scratch)), Some("internal"), "앱이 띄운 실행");
    // 거절은 사유 코드만 감사에 남기고 묶지 않는다
    let wrong = call(T1, &j1.id, t, "/w/other");
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &wrong, t), Outcome::Refused("cwd"));
    assert!(read(&dir, &j1.id).is_none());
    let a = audit_text(&dir);
    assert!(a.contains("\"ev\":\"bind_refused\"") && a.contains("\"why\":\"cwd\"") && !a.contains("/w/other"), "{a}");
}

#[cfg(unix)]
#[test]
fn same_dir_follows_symlinks() {
    let dir = tmp("link");
    let real = dir.join("real");
    std::fs::create_dir_all(&real).unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(same_dir(&real.to_string_lossy(), &link.to_string_lossy()), "macOS 의 /tmp ↔ /private/tmp 같은 경우");
    assert!(!same_dir(&real.to_string_lossy(), &dir.to_string_lossy()));
    assert!(!same_dir("", ""));
}

#[test]
fn another_thread_with_the_same_id_turns_the_bind_into_a_conflict() {
    let dir = tmp("conflict");
    let t = now();
    let cwd = "/w/proj";
    let j = codex_job(&dir, "00000000000d0001", cwd, t);
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &call(T1, &j.id, t, cwd), t), Outcome::Bound);
    assert_eq!(observe(&dir, T2, &tui(cwd, T2), &call(T2, &j.id, t, cwd), t), Outcome::Conflict);
    let b = read(&dir, &j.id).unwrap();
    assert_eq!((b.state.as_str(), b.thread.as_str()), (CONFLICT, ""), "어느 쪽인지 정할 수 없다");
    assert!(!b.pushable() && b.hold_reason() == Some("conflict"));
    assert_eq!(observe(&dir, T1, &tui(cwd, T1), &call(T1, &j.id, t, cwd), t), Outcome::Conflict, "충돌 뒤에는 다시 묶지 않는다");
    assert!(audit_text(&dir).contains("\"ev\":\"bind_conflict\""));
}

#[test]
fn only_codex_terminal_threads_are_pushable() {
    let b = Bind { v: 1, id: "00000000000e0001".into(), state: BOUND.into(), thread: T1.into(), originator: ORIGIN_TUI.into(), at: 1, how: "rollout".into(), ..Bind::default() };
    assert!(b.pushable() && b.hold_reason().is_none());
    assert_eq!(Bind { originator: "Codex Desktop".into(), ..b.clone() }.hold_reason(), Some("desktop"), "데스크톱 앱 대화는 대기열을 가져가는지 확인 전");
    assert_eq!(Bind { originator: "codex_exec".into(), ..b.clone() }.hold_reason(), Some("origin"));
    assert_eq!(Bind { originator: String::new(), ..b.clone() }.hold_reason(), Some("origin"), "모르면 넣지 않는다");
    assert_eq!(Bind { thread: "-x".into(), ..b.clone() }.hold_reason(), Some("thread"));
}

#[test]
fn meta_of_reads_the_first_line_only() {
    let dir = tmp("meta");
    let f = dir.join("rollout-2026-10-12T00-00-00-019a0000-0000-7000-8000-00000000aaa1.jsonl");
    let meta = json!({"timestamp": "2026-10-12T00:00:00.000Z", "type": "session_meta", "payload": {"id": T1, "cwd": "/w/proj", "originator": "codex-tui", "cli_version": "0.160.0", "source": "cli", "base_instructions": {"text": "x".repeat(50_000)}}});
    std::fs::write(&f, format!("{meta}\n{{\"type\":\"turn_context\",\"payload\":{{\"cwd\":\"/w/other\"}}}}\n")).unwrap();
    assert_eq!(meta_of(&f), Meta { id: Some(T1.into()), originator: Some("codex-tui".into()), subagent: false, cwd: Some("/w/proj".into()) });
    let sub = json!({"type": "session_meta", "payload": {"id": T2, "source": {"subagent": {"thread_spawn": {"parent_thread_id": T1}}}, "thread_source": "subagent"}});
    std::fs::write(&f, format!("{sub}\n")).unwrap();
    assert!(meta_of(&f).subagent);
    std::fs::write(&f, "{\"type\":\"turn_context\",\"payload\":{}}\n").unwrap();
    assert_eq!(meta_of(&f), Meta::default(), "첫 줄이 session_meta 가 아니면 아무것도");
    assert_eq!(meta_of(&dir.join("없음.jsonl")), Meta::default());
}

#[test]
fn seen_needs_the_bound_thread_and_a_queued_notice() {
    let dir = tmp("seen");
    let t = now();
    let cwd = "/w/proj";
    let j = codex_job(&dir, "00000000000f0001", cwd, t);
    observe(&dir, T1, &tui(cwd, T1), &call(T1, &j.id, t, cwd), t);
    let ids = vec![j.id.clone()];
    assert!(mark_seen(&dir, T1, &ids, t).is_empty(), "넣은 적 없는 요청(사람이 옮겨 친 글)은 바꾸지 않는다");
    delegate_job::update(&dir, &j.id, |x| {
        x.notify = notify::DELIVERED.into();
        true
    });
    assert!(mark_seen(&dir, T2, &ids, t).is_empty(), "다른 대화에 들어온 글은 아니다");
    let got = mark_seen(&dir, T1, &ids, t);
    assert_eq!(got.len(), 1);
    assert_eq!(delegate_job::read_job(&dir, &j.id).unwrap().notify, delegate_job::NOTIFY_SEEN);
    assert!(mark_seen(&dir, T1, &ids, t).is_empty(), "다시 읽어도 한 번만");
    assert_eq!(audit_text(&dir).matches("\"ev\":\"seen\"").count(), 1);
}

#[test]
fn hook_does_nothing_in_tests_without_a_dir() {
    // 시험에서 폴더를 정하지 않으면 실제 데이터 폴더를 보지 않는다
    set_test_dir(None);
    assert!(dir().is_none());
    after_read(Path::new("/없는/파일.jsonl"), T1, &[Call::default()], &["00000000000f0002".into()]);
}
