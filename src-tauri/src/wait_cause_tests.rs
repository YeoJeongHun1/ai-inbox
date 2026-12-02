//! wait_cause.rs 시험 — 하위 에이전트 기록까지 본 "무엇을 묻나" · 까닭 가르기 · 캐시가 파일 변화를 따르는지.

use super::*;
use crate::db;
use serde_json::json;

const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000c1";
const PROMPT_AT: &str = "2026-10-09T14:17:57.013Z";
const NOTIFY_AT: &str = "2026-10-09T14:26:41.158Z";

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute(
        "INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, '/tmp/x', '2026-10-09T00:00:00Z', '2026-10-09T00:00:00Z')",
        params![SID],
    )
    .unwrap();
    c
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-waitcause-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn use_line(id: &str, name: &str, at: &str) -> String {
    json!({"type": "assistant", "timestamp": at, "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": name, "input": {}}]}}).to_string()
}

fn result_line(id: &str, at: &str) -> String {
    json!({"type": "user", "timestamp": at, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}).to_string()
}

fn write(p: &Path, lines: &[String]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, lines.join("\n") + "\n").unwrap();
}

fn run(c: &Connection, transcript: &Path, notify_msg: Option<&str>, main_tool: Option<&str>, ready: bool) -> Probe {
    probe(c, SID, Some(transcript.to_str().unwrap()), PROMPT_AT, Some(NOTIFY_AT), notify_msg, main_tool, &|| ready)
}

/// 실사고 #156 — 본 에이전트의 Bash 는 이미 끝났고, 백그라운드 하위 에이전트(desktop)가 Computer Use 앱 허용 창을 띄웠다.
/// 0.13.0 은 "Bash 승인"으로 보였다
#[test]
fn background_subagent_computer_use_access_is_named_with_its_agent() {
    let c = mem();
    let d = tmp("sub-cu");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[use_line("toolu_a", "Agent", "2026-10-09T14:18:15.789Z"), result_line("toolu_a", "2026-10-09T14:18:16.000Z"),
        use_line("toolu_b", "Bash", "2026-10-09T14:24:54.275Z"), result_line("toolu_b", "2026-10-09T14:24:55.588Z")]);
    let sub = subagents_dir(&main).join("agent-a744.jsonl");
    write(&sub, &[use_line("toolu_s1", "Bash", "2026-10-09T14:20:00.000Z"), result_line("toolu_s1", "2026-10-09T14:23:11.000Z"),
        use_line("toolu_s2", "mcp__computer-use__request_access", "2026-10-09T14:26:35.118Z")]);
    std::fs::write(subagents_dir(&main).join("agent-a744.meta.json"), r#"{"agentType":"desktop","description":"x"}"#).unwrap();
    let p = run(&c, &main, Some("Claude needs your permission"), Some("Bash"), true);
    assert_eq!((p.tool.as_deref(), p.agent.as_deref(), p.cause), (Some("mcp__computer-use__request_access"), Some("desktop"), "cu_access"));
    assert_eq!(summary(&p), "하위 에이전트(desktop) Computer Use 앱 허용 — PC 화면에서 직접 눌러야 합니다");
    // 훅이 걸려 있어도 이 창은 훅으로 오지 않는다 — 까닭은 그대로
    assert_eq!(run(&c, &main, None, Some("Bash"), false).cause, "cu_access");
    // 터미널에서 답해 결과가 붙으면(같은 파일 크기·시각 캐시를 넘어) 더는 그 호출이 아니다 — 0.14.0 부터는 본 기록의 마지막(끝난) 도구로 돌아가지
    // 않는다(기록을 읽었는데 결과를 기다리는 호출이 없으면 도구 허용 창이 아니다 — 메시지 승인 창이 "Bash 승인"으로 보이던 실사고)
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut lines: Vec<String> = std::fs::read_to_string(&sub).unwrap().lines().map(str::to_string).collect();
    lines.push(result_line("toolu_s2", "2026-10-09T14:46:20.000Z"));
    write(&sub, &lines);
    let after = run(&c, &main, None, Some("Bash"), true);
    assert_eq!((after.tool.as_deref(), after.agent, after.cause), (None, None, "unknown"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 실사고 #159 — 본 에이전트가 직접 띄운 Computer Use 앱 허용 창
#[test]
fn main_agent_computer_use_access() {
    let c = mem();
    let d = tmp("main-cu");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[use_line("toolu_t", "ToolSearch", "2026-10-09T14:20:34.000Z"), result_line("toolu_t", "2026-10-09T14:20:35.000Z"),
        use_line("toolu_c", "mcp__computer-use__request_access", "2026-10-09T14:26:40.000Z")]);
    let p = run(&c, &main, Some("Claude needs your permission"), Some("mcp__computer-use__request_access"), true);
    assert_eq!((p.agent.as_deref(), p.cause), (None, "cu_access"));
    assert_eq!(summary(&p), "Computer Use 앱 허용 — PC 화면에서 직접 눌러야 합니다");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn ordinary_tool_causes_follow_the_hook_record() {
    let c = mem();
    let d = tmp("bash");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[use_line("toolu_r", "Bash", "2026-10-09T14:26:30.000Z")]);
    // 훅이 없다 → no_hook · 있는데 요청이 오지 않았다 → no_request
    assert_eq!(run(&c, &main, None, Some("Bash"), false).cause, "no_hook");
    assert_eq!(run(&c, &main, None, Some("Bash"), true).cause, "no_request");
    // 앱이 받았다가 기다린 시간(30초)이 지나 넘김 → expired + 30
    c.execute(
        "INSERT INTO prompt (id, session_id, kind, source, tool_name, state, created_at, expires_at) VALUES ('p1', ?1, 'allow', 'hook', 'Bash', 'expired', '2026-10-09T14:26:30.500Z', '2026-10-09T14:27:00.500Z')",
        params![SID],
    )
    .unwrap();
    let p = run(&c, &main, None, Some("Bash"), true);
    assert_eq!((p.cause, p.wait_s), ("expired", Some(30)));
    assert_eq!(summary(&p), "Bash 승인 — 터미널에서 답하기");
    // 앱에서 [터미널에서 답하기]로 넘김 → passed
    c.execute("UPDATE prompt SET state = 'cancelled'", []).unwrap();
    assert_eq!(run(&c, &main, None, Some("Bash"), true).cause, "passed");
    // 이 창보다 한참 앞의 훅 요청(다른 창)은 근거가 아니다
    c.execute("UPDATE prompt SET state = 'expired', created_at = '2026-10-09T14:18:00.000Z'", []).unwrap();
    assert_eq!(run(&c, &main, None, Some("Bash"), true).cause, "no_request");
    // 다른 도구의 요청도 근거가 아니다
    c.execute("UPDATE prompt SET created_at = '2026-10-09T14:26:31.000Z', tool_name = 'Edit'", []).unwrap();
    assert_eq!(run(&c, &main, None, Some("Bash"), true).cause, "no_request");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn plan_question_and_unknown() {
    let c = mem();
    let d = tmp("plan");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[use_line("toolu_p", "ExitPlanMode", "2026-10-09T14:26:30.000Z")]);
    assert_eq!(summary(&run(&c, &main, None, None, true)), "계획 승인 — 터미널에서 답하기");
    write(&main, &[use_line("toolu_q", "AskUserQuestion", "2026-10-09T14:26:30.000Z")]);
    let q = run(&c, &main, None, None, true);
    assert_eq!((q.cause, summary(&q).as_str()), ("ask_shape", "질문 — 터미널에서 답하기"));
    assert_eq!(run(&c, &main, None, None, false).cause, "no_hook");
    // 결과를 기다리는 호출이 없고 본 기록의 도구도 모름 — 계획 승인 알림이면 계획, 아니면 모름
    write(&main, &[use_line("toolu_x", "Read", "2026-10-09T14:26:30.000Z"), result_line("toolu_x", "2026-10-09T14:26:31.000Z")]);
    assert_eq!(run(&c, &main, Some("Claude Code needs your approval for the plan"), None, true).cause, "plan");
    let u = run(&c, &main, Some("Claude needs your permission"), None, true);
    assert_eq!((u.cause, summary(&u).as_str()), ("unknown", "확인 창 — 터미널에서 답하기"));
    // 기록이 없으면 본 기록의 마지막 도구(DB)로 — 0.13.0 과 같은 요약
    let none = probe(&c, SID, None, PROMPT_AT, None, None, Some("Edit"), &|| true);
    assert_eq!((none.cause, summary(&none).as_str()), ("no_request", "Edit 승인 — 터미널에서 답하기"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 요청 시작 전 호출 · 알림(+2초) 뒤 호출 · 하위 에이전트를 띄우는 호출(Agent·Task — 끝날 때까지 결과가 없다)은 확인 창이 아니다
#[test]
fn only_calls_in_the_window_and_not_agent_launches() {
    let c = mem();
    let d = tmp("window");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[
        use_line("toolu_old", "Edit", "2026-10-09T14:10:00.000Z"),
        use_line("toolu_ag", "Agent", "2026-10-09T14:26:30.000Z"),
        use_line("toolu_ok", "Write", "2026-10-09T14:26:20.000Z"),
        use_line("toolu_late", "Bash", "2026-10-09T14:30:00.000Z"),
    ]);
    let p = run(&c, &main, None, None, true);
    assert_eq!((p.tool.as_deref(), p.cause), (Some("Write"), "no_request"));
    // 요청 시작 전에 바뀐 하위 에이전트 기록은 보지 않는다 — 그 안의 끝나지 않은 호출(멈춘 에이전트)이 끌려오지 않게
    let sub = subagents_dir(&main).join("agent-old.jsonl");
    write(&sub, &[use_line("toolu_s", "mcp__computer-use__request_access", "2026-10-09T14:26:25.000Z")]);
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::File::options().write(true).open(&sub).unwrap().set_modified(old).unwrap();
    assert_eq!(run(&c, &main, None, None, true).tool.as_deref(), Some("Write"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 꼬리만 읽는다 — 잘린 첫 줄은 버리고 깨진 줄·다른 형식 줄은 건너뛴다
#[test]
fn tail_is_tolerant() {
    let c = mem();
    let d = tmp("tail");
    let main = d.join(format!("{SID}.jsonl"));
    let pad = "x".repeat(TAIL as usize);
    write(&main, &[
        format!("{{\"type\":\"assistant\",\"timestamp\":\"2026-10-09T14:26:00.000Z\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"toolu_cut\",\"name\":\"Bash\",\"input\":{{\"pad\":\"{pad}\"}}}}]}}}}"),
        "{not json \"tool_use\"".to_string(),
        use_line("toolu_k", "Edit", "2026-10-09T14:26:10.000Z"),
    ]);
    assert_eq!(run(&c, &main, None, None, true).tool.as_deref(), Some("Edit"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 실제 기록으로 판정만 본다(읽기만) — `AI_INBOX_WAIT_PROBE=<기록 .jsonl> AI_INBOX_WAIT_PROMPT_AT=<요청 시각> AI_INBOX_WAIT_NOTIFY_AT=<알림 시각>
/// cargo test real_transcript_probe -- --ignored --nocapture`. 기본 실행에선 건너뛴다
#[test]
#[ignore]
fn real_transcript_probe() {
    let path = std::env::var("AI_INBOX_WAIT_PROBE").expect("AI_INBOX_WAIT_PROBE");
    let prompt_at = std::env::var("AI_INBOX_WAIT_PROMPT_AT").expect("AI_INBOX_WAIT_PROMPT_AT");
    let notify_at = std::env::var("AI_INBOX_WAIT_NOTIFY_AT").ok();
    let c = mem();
    let p = probe(&c, SID, Some(&path), &prompt_at, notify_at.as_deref(), Some("Claude needs your permission"), Some("Bash"), &|| true);
    println!("PROBE {p:?} → {}", summary(&p));
}

/// 0.14.0 — 허용 확인 훅이 불리지 않는 창은 알림 글로 가르고 "PC 화면에서 직접"으로 안내한다. 결과를 기다리는 호출이 없는데 기록을 읽을 수 있으면
/// 본 기록의 마지막(끝난) 도구 이름을 쓰지 않는다(실사고 — 메시지 승인 창이 "Bash 승인"으로 보였다)
#[test]
fn hookless_dialogs_are_named_by_the_notification_and_never_by_the_last_tool() {
    let c = mem();
    let d = tmp("hookless");
    let main = d.join(format!("{SID}.jsonl"));
    write(&main, &[use_line("toolu_b", "Bash", "2026-10-09T14:20:00.000Z"), result_line("toolu_b", "2026-10-09T14:20:01.000Z")]);
    let peer = run(&c, &main, Some("A message from another session needs your approval"), Some("Bash"), true);
    assert_eq!((peer.cause, summary(&peer).as_str()), ("peer_msg", "다른 세션이 보낸 메시지 승인 — PC 화면에서 직접 눌러야 합니다"));
    assert!(pc_only(peer.cause) && note(peer.cause) == PC_ONLY_NOTE);
    // 훅이 없어도(설치 전) 같은 까닭 — 훅을 설치해도 앱이 받을 수 없는 창이다
    assert_eq!(run(&c, &main, Some("A message from another session needs your approval"), Some("Bash"), false).cause, "peer_msg");
    let usage = run(&c, &main, Some("Session paused"), Some("Bash"), true);
    assert_eq!((usage.cause, what(&usage).as_str()), ("usage", "사용량 동의(사용량 크레딧으로 계속 · 모델 바꾸기)"));
    assert_eq!(run(&c, &main, Some("A sandboxed command needs network access"), None, true).cause, "dialog");
    // 일반 글 · 결과를 기다리는 호출 없음 · 기록은 읽힘 — 끝난 Bash 를 이름으로 쓰지 않는다
    let generic = run(&c, &main, Some("Claude needs your permission"), Some("Bash"), true);
    assert_eq!((generic.cause, generic.tool.as_deref(), summary(&generic).as_str()), ("unknown", None, "확인 창 — 터미널에서 답하기"));
    assert!(!pc_only("unknown") && note("unknown") == TERMINAL_NOTE);
    // 결과를 기다리는 Bash 가 메시지 알림보다 늦다 — 도구 허용 창(앞선 알림은 다른 창의 것)
    write(&main, &[use_line("toolu_c", "Bash", "2026-10-09T14:26:42.000Z")]);
    assert_ne!(run(&c, &main, Some("A message from another session needs your approval"), None, true).cause, "peer_msg");
    // 알림이 요청 시작보다 오래됐으면(지난 창의 알림) 쓰지 않는다
    let stale = probe(&c, SID, Some(main.to_str().unwrap()), PROMPT_AT, Some("2026-10-09T14:00:00.000Z"), Some("Session paused"), None, &|| true);
    assert_ne!(stale.cause, "usage");
    // Computer Use 앱 허용도 PC 화면에서 직접
    write(&main, &[use_line("toolu_cu", CU_ACCESS[0], "2026-10-09T14:26:30.000Z")]);
    let cu = run(&c, &main, Some("Claude needs your permission"), None, true);
    assert_eq!(summary(&cu), "Computer Use 앱 허용 — PC 화면에서 직접 눌러야 합니다");
    let _ = std::fs::remove_dir_all(&d);
}
