//! `ai-inbox permit` 시험 — 가짜 훅 입력(PermissionRequest · AskUserQuestion)과 가짜 앱(응답 파일)으로 출력 꼴 · `questions` 바이트 보존 ·
//! `answers` 열쇠 · 빈 출력으로 끝나는 모든 경우(앱 꺼짐 · 시간 초과 · 세션 끝 · 터미널 먼저 · 업데이트 · 꾸민 응답) · 자동 허용 경로 없음.
//! 실제 모델·세션 없이 돈다(시계·잠·생존 확인을 바꿔 끼운다). 실행 파일 왕복은 `tests/permit_hook.rs`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::prompt::{self, AppBeat, Res};

const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000b2";
const APP_PID: i64 = 777;
const CLAUDE: i64 = 888;
const T0: i64 = 1_790_000_000_000;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-permit-{name}-{}", std::process::id())).join("prompts");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 앱 표시 — 하위 에이전트 "터미널 먼저"(짧은 대기 `wait_other`)로 둔다: 짧은 대기·자리 비움 경로를 시험한다(기본 "앱·폰 먼저"는 `beat_default`)
fn beat(dir: &Path, at: i64, wait_other: i64, away: bool) {
    let b = AppBeat { pid: APP_PID as u32, at_ms: at, away, wait_manual_s: 600, wait_other_s: wait_other, agent_terminal: true };
    std::fs::write(dir.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
}

fn input(tool: &str, tool_input: &str, mode: &str, transcript: Option<&Path>) -> Vec<u8> {
    format!(
        r#"{{"session_id":"{SID}","transcript_path":{},"cwd":"/w/shop","permission_mode":"{mode}","hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{tool_input}}}"#,
        transcript.map(|p| serde_json::to_string(&p.to_string_lossy()).unwrap()).unwrap_or_else(|| "null".into())
    )
    .into_bytes()
}

/// 하위 에이전트의 요청(메타 파일 없음 = 동기인지 모름 → 막는 쪽) — "터미널 먼저"일 때 짧은 대기(`wait_other_s`)를 쓰는 유일한 대화형 경로
/// (본 에이전트·동기 하위 에이전트는 모드와 상관없이 긴 대기 · `AppBeat::hook_wait`)
fn agent_input(tool: &str, tool_input: &str, mode: &str) -> Vec<u8> {
    String::from_utf8(input(tool, tool_input, mode, None)).unwrap().replacen('{', r#"{"agent_id":"a1b2","agent_type":"general-purpose","#, 1).into_bytes()
}

/// 실제 transcript 구조: assistant/tool_use 뒤 user/tool_result. PermissionRequest 입력에는 호출 ID가 없다.
fn finished_tool(path: &Path, error: bool) {
    let at = |ms| chrono::DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let call = json!({"type":"assistant","sessionId":SID,"timestamp":at(T0+1),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_01ABC","name":"Bash","input":serde_json::from_str::<Value>(BASH).unwrap()}]}});
    let result = json!({"type":"user","sessionId":SID,"timestamp":at(T0+2),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01ABC","is_error":error,"content":"ok"}]}});
    std::fs::write(path, format!("{call}\n{result}\n")).unwrap();
}

/// 하위 에이전트 기록의 같은 꼴(2.1.296 실측 — 줄마다 `isSidechain: true` · `agentId` · 부모 `sessionId`)
fn finished_agent_tool(path: &Path, agent: &str) {
    let at = |ms| chrono::DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let call = json!({"type":"assistant","isSidechain":true,"agentId":agent,"sessionId":SID,"timestamp":at(T0+1),"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_sub1","name":"Bash","input":serde_json::from_str::<Value>(BASH).unwrap()}]}});
    let result = json!({"type":"user","isSidechain":true,"agentId":agent,"sessionId":SID,"timestamp":at(T0+2),"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_sub1","is_error":false,"content":"ok"}]}});
    std::fs::write(path, format!("{call}\n{result}\n")).unwrap();
}

/// 기다리는 동안 한 번(첫 잠) 가짜 앱이 하는 일 — 요청 파일을 읽어 응답을 쓰는 등
type Act = Box<dyn Fn(&Path, &prompt::Req)>;

thread_local! {
    /// 훅이 본 `CLAUDE_CODE_ENTRYPOINT` · `CLAUDE_CODE_SESSION_ATTENDED` · 세션 등록부의 kind — 기본은 2.1.288 대화형 터미널 세션이 훅에 주는 그대로
    /// (`cli` · "1" · interactive). 진입점 표 시험만 바꾼다. `CLAUDE_CODE_SESSION_KIND` 는 실제 훅 환경에서 지워지므로 쓰지 않는다
    static ENTRY: RefCell<Option<String>> = RefCell::new(Some("cli".into()));
    static ATTENDED: RefCell<Option<String>> = RefCell::new(Some("1".into()));
    static KIND: RefCell<Option<String>> = const { RefCell::new(None) };
}

struct Run {
    out: Option<String>,
    sleeps: usize,
    end: Option<String>,
    req_seen: bool,
    /// 훅이 마지막으로 다시 쓴 요청 파일의 호출 번호(요청 뒤에 기록된 호출을 고르면 훅이 채운다)
    last_tool_use_id: String,
}

fn files_ending(dir: &Path, tail: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(tail)).collect()
}

fn run_with(dir: &Path, raw: &[u8], alive: &dyn Fn(i64) -> bool, paused: bool, act: Option<Act>) -> Run {
    // 앞 실행이 남긴 끝 표시는 치운다(앱 틱이 하는 일)
    for p in files_ending(dir, ".end.json") {
        let _ = std::fs::remove_file(p);
    }
    let clock = Cell::new(T0);
    let sleeps = Cell::new(0usize);
    let seen = RefCell::new(None::<prompt::Req>);
    let latest = RefCell::new(String::new());
    let now = || clock.get();
    let sleep = |d: Duration| {
        sleeps.set(sleeps.get() + 1);
        if let Some(r) = files_ending(dir, ".req.json").first().and_then(|p| serde_json::from_slice::<prompt::Req>(&std::fs::read(p).ok()?).ok()) {
            *latest.borrow_mut() = r.tool_use_id;
        }
        // 첫 잠에서 요청 파일을 집는다(훅이 쓴 그대로)
        if seen.borrow().is_none() {
            if let Some(r) = std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .find(|e| e.file_name().to_string_lossy().ends_with(".req.json"))
                .and_then(|e| serde_json::from_slice::<prompt::Req>(&std::fs::read(e.path()).unwrap()).ok())
            {
                if let Some(a) = &act {
                    a(dir, &r);
                }
                *seen.borrow_mut() = Some(r);
            }
        }
        clock.set(clock.get() + d.as_millis() as i64);
        // 앱은 3초마다 살아 있다고 쓴다(꺼진 경우는 act 가 지운다)
        if dir.join(prompt::APP_FILE).exists() && clock.get() % 3000 < 250 {
            if let Some(mut b) = prompt::read_app(dir) {
                b.at_ms = clock.get();
                std::fs::write(dir.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
            }
        }
    };
    let paused_f = move || paused;
    let registry = dir.parent().unwrap().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let reg = json!({"pid":CLAUDE,"sessionId":SID,"kind":KIND.with(|k| k.borrow().clone()).unwrap_or_else(|| "interactive".into()),"entrypoint":"cli"});
    std::fs::write(registry.join(format!("{CLAUDE}.json")), reg.to_string()).unwrap();
    let env = Env {
        dir: dir.to_path_buf(),
        claude_pid: Some(CLAUDE),
        alive,
        now_ms: &now,
        sleep: &sleep,
        paused: &paused_f,
        hook_pid: 4242,
        entry: ENTRY.with(|e| e.borrow().clone()),
        attended: ATTENDED.with(|a| a.borrow().clone()),
        registry_dir: dir.parent().unwrap().join("registry"),
    };
    let out = handle(raw, &env);
    let req = seen.borrow().clone();
    let ends = files_ending(dir, ".end.json");
    assert!(ends.len() <= 1);
    let end = ends.first().map(|p| serde_json::from_slice::<prompt::End>(&std::fs::read(p).unwrap()).unwrap().reason);
    assert!(files_ending(dir, ".req.json").is_empty(), "끝나면 요청 파일을 지운다");
    assert!(files_ending(dir, ".res.json").is_empty(), "끝나면 응답 파일을 지운다");
    let last_tool_use_id = latest.borrow().clone();
    Run { out, sleeps: sleeps.get(), end, req_seen: req.is_some() || !ends.is_empty(), last_tool_use_id }
}

fn everyone_alive(_: i64) -> bool {
    true
}

fn res_of(r: &prompt::Req, decision: &str, answers: Option<Value>) -> Res {
    Res { v: 1, id: r.id.clone(), nonce: r.nonce.clone(), digest: r.digest.clone(), decision: decision.into(), answers: answers.map(|a| a.as_object().unwrap().clone()), always: None, mode: None }
}

fn write_res(dir: &Path, r: &prompt::Req, res: &Res) {
    prompt::write_atomic(&prompt::file(dir, &r.id, "res"), &serde_json::to_vec(res).unwrap()).unwrap();
}

const BASH: &str = r#"{"command":"rm -rf /tmp/build","description":"빌드 폴더 지우기"}"#;

#[test]
fn allow_and_deny_print_the_documented_shape() {
    let d = tmp("allow");
    beat(&d, T0, 30, false);
    let r = run_with(&d, &input("Bash", BASH, "auto", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "allow", None)))));
    assert_eq!(r.out.as_deref(), Some(r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#));
    assert_eq!(r.end.as_deref(), Some("answered"));
    let r = run_with(&d, &input("Bash", BASH, "default", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "deny", None)))));
    let v: Value = serde_json::from_str(r.out.as_deref().unwrap()).unwrap();
    assert_eq!(v, json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": DENY_MESSAGE}}}));
    assert!(!r.out.unwrap().contains("updatedPermissions") && v["hookSpecificOutput"]["decision"].get("interrupt").is_none());
    // 터미널에서 답하기 — 아무것도 출력하지 않는다
    let r = run_with(&d, &input("Bash", BASH, "auto", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "pass", None)))));
    assert_eq!((r.out, r.end.as_deref()), (None, Some("pass")));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 질문 도구 — `questions`(와 다른 원래 칸)는 받은 바이트·순서 그대로, `answers` 는 질문 문구가 열쇠(한 개 고름 = 글 · 여러 개 = 배열 · 직접 입력 = 글)
#[test]
fn ask_user_question_keeps_the_questions_bytes_and_keys_answers_by_question_text() {
    let d = tmp("ask");
    beat(&d, T0, 30, false);
    let questions = r#"[ {"question":"어느 쪽é \/ 할까요?",  "header":"방식","options":[{"label":"A안","description":"빠름"},{"label":"B안"}],"multiSelect":false},
      {"question":"고칠 파일은?","header":"파일","options":[{"label":"api.rs"},{"label":"db.rs"},{"label":"ui.tsx"}],"multiSelect":true},
      {"question":"이름은?","header":"이름","options":[{"label":"x"},{"label":"y"}]} ]"#;
    let tool_input = format!(r#"{{"questions": {questions} , "metadata":{{"source":"t"}}}}"#);
    let answers = json!({"어느 쪽é / 할까요?": "B안", "고칠 파일은?": ["api.rs", "ui.tsx", "README"], "이름은?": "직접 쓴 이름"});
    let a2 = answers.clone();
    let r = run_with(&d, &input("AskUserQuestion", &tool_input, "auto", None), &everyone_alive, false, Some(Box::new(move |d, r| write_res(d, r, &res_of(r, "allow", Some(a2.clone()))))));
    let out = r.out.expect("답을 내야 한다");
    assert!(out.contains(&format!(r#""questions":{questions}"#)), "questions 바이트 그대로: {out}");
    assert!(out.contains(r#""metadata":{"source":"t"}"#), "다른 원래 칸도 그대로");
    let v: Value = serde_json::from_str(&out).unwrap();
    let d0 = &v["hookSpecificOutput"]["decision"];
    assert_eq!(d0["behavior"], "allow");
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
    assert_eq!(d0["updatedInput"]["answers"], answers);
    let original: Value = serde_json::from_str(&tool_input).unwrap();
    assert_eq!(d0["updatedInput"]["questions"], original["questions"], "뜻으로도 같다");
    assert!(d0.get("updatedPermissions").is_none() && d0.get("interrupt").is_none());
    assert_eq!(r.end.as_deref(), Some("answered"));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// [답하지 않겠습니다](앱 응답 `decline`): 허용 확인·질문 도구 모두 deny + 고정 문구(`must::DECLINE_NOTE`), 답·권한 칸 없음
#[test]
fn decline_prints_deny_with_the_fixed_note_for_both_kinds() {
    let d = tmp("decline");
    beat(&d, T0, 30, false);
    let want = json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": crate::must::DECLINE_NOTE}}});
    let ask = r#"{"questions":[{"question":"어느 쪽?","header":"방식","options":[{"label":"A"},{"label":"B"}],"multiSelect":false}]}"#;
    for (tool, tool_input) in [("Bash", BASH), ("AskUserQuestion", ask)] {
        let r = run_with(&d, &input(tool, tool_input, "default", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "decline", None)))));
        let out = r.out.unwrap_or_else(|| panic!("{tool}: 거부를 내야 한다"));
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), want, "{tool}");
        assert!(!out.contains("updatedInput") && !out.contains("updatedPermissions") && !out.contains("\"allow\""), "{tool}: {out}");
        assert_eq!(r.end.as_deref(), Some("answered"), "{tool}");
    }
    // 답을 실은 decline 은 받지 않는다(앱은 싣지 않는다 — 꾸민 응답)
    let canonical = prompt::canonical("choice", "AskUserQuestion", ask, "/w", SID, "t");
    let req = prompt::Req {
        v: 1, id: "c".repeat(32), nonce: "d".repeat(64), digest: prompt::digest_of(&canonical), canonical, kind: "choice".into(), session_id: SID.into(),
        tool_name: "AskUserQuestion".into(), tool_use_id: "t".into(), mode: None, cwd: "/w".into(), transcript_path: None, transcript_start: None,
        agent_id: None, agent_type: None, agent_shape: None, hook_pid: 1, claude_pid: None, created_ms: 0, expires_ms: 1, suggestions: None,
    };
    assert!(decide(&req, &res_of(&req, "decline", Some(json!({"어느 쪽?": "A"}))), ask).is_err());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 꾸민·깨진 응답은 허용을 내지 않는다.
/// - 이 요청의 번호·nonce·digest 를 모르는 응답 · 모르는 칸(`updatedPermissions` 등)이 있는 응답 · 깨진 응답 — 버리고 제 시간까지 기다린다(사람이 다시 누를 수 있다)
/// - 번호·nonce·digest 는 맞는데 받을 수 없는 응답(판 번호 · 허용 확인에 답 · 모르는 결정 · 질문에 없는 문구 · 한 개 고름에 배열 · 빈 답 · 질문 도구에 답 없음) —
///   앱이 보낸 것이므로 기다려도 바뀌지 않는다: 바로 빈 출력으로 끝내고 `rejected` 를 남겨 앱이 "답이 전달되지 않았습니다"로 고친다
#[test]
fn forged_or_malformed_responses_never_allow() {
    let d = tmp("forged");
    beat(&d, T0, 3, false);
    let forgeries: Vec<Box<dyn Fn(&Path, &prompt::Req)>> = vec![
        Box::new(|d, r| write_res(d, r, &Res { nonce: "0".repeat(64), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { digest: "0".repeat(64), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { id: "0".repeat(32), ..res_of(r, "allow", None) })),
        Box::new(|d, r| {
            let mut v = serde_json::to_value(res_of(r, "allow", None)).unwrap();
            v["updatedPermissions"] = json!([{"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "allow"}]);
            std::fs::write(prompt::file(d, &r.id, "res"), v.to_string()).unwrap();
        }),
        Box::new(|d, r| std::fs::write(prompt::file(d, &r.id, "res"), b"{not json").unwrap()),
    ];
    for (i, f) in forgeries.into_iter().enumerate() {
        let r = run_with(&d, &agent_input("Bash", BASH, "auto"), &everyone_alive, false, Some(f));
        assert_eq!(r.out, None, "꾸민 응답 {i} 가 출력을 냈다");
        assert_eq!(r.end.as_deref(), Some("expired"), "{i}");
        assert!(r.sleeps >= 12, "꾸민 응답을 받고 바로 끝나지 않고 제 시간까지 기다린다 — {i}");
    }
    let rejected: Vec<Box<dyn Fn(&Path, &prompt::Req)>> = vec![
        Box::new(|d, r| write_res(d, r, &Res { v: 2, ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &res_of(r, "allow", Some(json!({"x": "y"}))))),
        Box::new(|d, r| write_res(d, r, &res_of(r, "always", None))),
    ];
    for (i, f) in rejected.into_iter().enumerate() {
        let r = run_with(&d, &input("Bash", BASH, "auto", None), &everyone_alive, false, Some(f));
        assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")), "받을 수 없는 응답 {i}");
        assert!(r.sleeps <= 2, "받을 수 없는 응답 {i} 를 받고 바로 끝난다");
    }
    let ask = r#"{"questions":[{"question":"어느 쪽?","options":[{"label":"A"},{"label":"B"}],"multiSelect":false}]}"#;
    let bad_answers: Vec<Value> = vec![json!({"없는 질문?": "A"}), json!({"어느 쪽?": ["A", "B"]}), json!({"어느 쪽?": ""}), json!({"어느 쪽?": 1})];
    for (i, a) in bad_answers.into_iter().enumerate() {
        let r = run_with(&d, &input("AskUserQuestion", ask, "auto", None), &everyone_alive, false, Some(Box::new(move |d, r| write_res(d, r, &res_of(r, "allow", Some(a.clone()))))));
        assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")), "잘못된 답 {i}");
    }
    // 질문 도구에 답 없는 허용
    let r = run_with(&d, &input("AskUserQuestion", ask, "auto", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "allow", None)))));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 빈 출력(= 기존 확인 창)으로 끝나는 경우들 — 앱 없음 · 오래된 표시 · 앱 프로세스 없음 · 대기 0 · 다른 이벤트 · 계획 승인 · 이미 답이 실린 질문 ·
/// 확장 폼 · 업데이트 중 · 형식이 틀린 세션 · 깨진 입력. 기다리지도 않는다(auto 모드 터미널이 늦어지지 않는다)
#[test]
fn falls_back_to_the_terminal_without_waiting() {
    let d = tmp("fallback");
    let quick = |d: &Path, raw: &[u8], alive: &dyn Fn(i64) -> bool, paused: bool| {
        let r = run_with(d, raw, alive, paused, None);
        assert_eq!(r.out, None);
        assert_eq!(r.sleeps, 0, "기다리지 않는다");
        assert!(!r.req_seen, "요청 파일을 남기지 않는다");
    };
    let bash = input("Bash", BASH, "auto", None);
    quick(&d, &bash, &everyone_alive, false); // 앱 표시 없음
    beat(&d, T0 - 20_000, 30, false);
    quick(&d, &bash, &everyone_alive, false); // 오래된 표시
    beat(&d, T0, 30, false);
    quick(&d, &bash, &|p| p != APP_PID, false); // 앱 프로세스 없음
    quick(&d, &bash, &everyone_alive, true); // 업데이트 중
    beat(&d, T0, 0, false);
    quick(&d, &agent_input("Bash", BASH, "auto"), &everyone_alive, false); // 하위 에이전트 짧은 대기 0
    beat(&d, T0, 30, false);
    quick(&d, &input("ExitPlanMode", r#"{"plan":"x"}"#, "plan", None), &everyone_alive, false);
    quick(&d, &input("AskUserQuestion", r#"{"questions":[{"question":"q?","options":[{"label":"a"}]}],"answers":{"q?":"a"}}"#, "auto", None), &everyone_alive, false);
    quick(&d, &input("AskUserQuestion", r#"{"questions":[{"question":"몇 개?","kind":"number","min":1,"max":3,"options":[{"label":"a"}]}]}"#, "auto", None), &everyone_alive, false);
    quick(&d, &input("AskUserQuestion", r#"{"questions":[]}"#, "auto", None), &everyone_alive, false);
    quick(&d, br#"{"hook_event_name":"PreToolUse","session_id":"0f0e0d0c-0000-4000-8000-0000000000b2","tool_name":"Bash","tool_input":{}}"#, &everyone_alive, false);
    quick(&d, br#"{"hook_event_name":"PermissionRequest","session_id":"-x","tool_name":"Bash","tool_input":{}}"#, &everyone_alive, false);
    quick(&d, b"{not json", &everyone_alive, false);
    quick(&d, br#"{"hook_event_name":"PermissionRequest","session_id":"0f0e0d0c-0000-4000-8000-0000000000b2","tool_name":"Bash"}"#, &everyone_alive, false);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 기다리다 빈 출력으로 끝나는 경우 — 시간 초과 · 앱이 꺼짐 · 세션 끝 · 업데이트 시작 · 터미널에서 먼저 답함(응답이 와도)
#[test]
fn stops_waiting_quietly_when_the_world_changes() {
    let d = tmp("stops");
    beat(&d, T0, 2, false);
    let bash = agent_input("Bash", BASH, "acceptEdits");
    // 시간 초과(하위 에이전트 짧은 대기 2초 = 잠 8번 안팎)
    let r = run_with(&d, &bash, &everyone_alive, false, None);
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("expired")));
    assert!((8..=10).contains(&r.sleeps), "{}", r.sleeps);
    // manual 모드는 manual 만큼(여기선 600초) — 앱이 꺼지면 바로
    beat(&d, T0, 2, false);
    let r = run_with(&d, &input("Bash", BASH, "default", None), &everyone_alive, false, Some(Box::new(|d, _| {
        let _ = std::fs::remove_file(d.join(prompt::APP_FILE));
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("app_gone")));
    assert!(r.sleeps <= 2);
    // 세션(Claude Code)이 끝남
    beat(&d, T0, 30, false);
    let r = run_with(&d, &bash, &|p| p != CLAUDE, false, None);
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("gone")));
    // 터미널에서 먼저 답함 — 그 뒤에 온 앱의 허용도 내지 않는다
    let tx = d.parent().unwrap().join("t.jsonl");
    std::fs::write(&tx, "").unwrap();
    beat(&d, T0, 30, false);
    let txc = tx.clone();
    let r = run_with(&d, &input("Bash", BASH, "default", Some(&tx)), &everyone_alive, false, Some(Box::new(move |d, r| {
        finished_tool(&txc, false);
        write_res(d, r, &res_of(r, "allow", None));
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("elsewhere")));
    // 응답 없이 터미널이 먼저(manual 모드 — 창이 함께 떠 있다)
    std::fs::write(&tx, "").unwrap();
    beat(&d, T0, 30, false);
    let txc = tx.clone();
    let r = run_with(&d, &input("Bash", BASH, "default", Some(&tx)), &everyone_alive, false, Some(Box::new(move |_, _| {
        finished_tool(&txc, true);
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("elsewhere")));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 자리 비움 — 하위 에이전트의 manual 밖 모드 요청도 하위 에이전트 상한(30분)까지 기다린다(그 안에 사람이 답하면 그 답)
#[test]
fn away_mode_waits_long_in_other_modes() {
    let d = tmp("away");
    beat(&d, T0, 1, true);
    let clock_check = run_with(&d, &agent_input("Bash", BASH, "auto"), &everyone_alive, false, None);
    assert_eq!(clock_check.end.as_deref(), Some("expired"));
    assert!(clock_check.sleeps >= 2000, "자리 비움이면 하위 에이전트 상한까지 기다린다: {}", clock_check.sleeps);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 요청 파일은 본인만(600) · 폴더 700 · digest = 표준 바이트의 해시 · 인자 원문 바이트가 표준 바이트에 그대로
#[test]
fn request_file_is_private_and_self_consistent() {
    let d = tmp("reqfile");
    beat(&d, T0, 1, false);
    let checked = std::rc::Rc::new(Cell::new(false));
    let c2 = checked.clone();
    let r = run_with(&d, &input("Bash", BASH, "auto", None), &everyone_alive, false, Some(Box::new(move |d, r| {
        assert!(prompt::req_ok(r, &r.id));
        assert!(r.canonical.contains(BASH), "원문 바이트 그대로");
        assert_eq!(prompt::digest_of(&r.canonical), r.digest);
        assert_eq!((r.kind.as_str(), r.session_id.as_str(), r.tool_use_id.as_str(), r.mode.as_deref(), r.hook_pid), ("allow", SID, "", Some("auto"), 4242));
        assert_eq!(r.expires_ms - r.created_ms, prompt::WAIT_MANUAL_MIN * 1000, "본 에이전트는 모드(auto)와 상관없이 긴 대기");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(prompt::file(d, &r.id, "req")).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(d).unwrap().permissions().mode() & 0o777, 0o700);
        }
        c2.set(true);
    })));
    assert!(checked.get() && r.out.is_none());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 자동 허용 경로 없음 — 결정 함수는 사람이 쓴 `allow` + 같은 nonce·digest·번호일 때만 허용을 낸다. 무작위로 흔든 응답 수백 개 중
/// 그 조건을 벗어난 것은 하나도 허용을 내지 않는다
#[test]
fn decide_allows_only_an_exact_human_allow() {
    let canonical = prompt::canonical("allow", "Bash", BASH, "/w", SID, "t");
    let req = prompt::Req {
        v: 1,
        id: "a".repeat(32),
        nonce: "b".repeat(64),
        digest: prompt::digest_of(&canonical),
        canonical,
        kind: "allow".into(),
        session_id: SID.into(),
        tool_name: "Bash".into(),
        tool_use_id: "t".into(),
        mode: None,
        cwd: "/w".into(),
        transcript_path: None,
        transcript_start: None,
        agent_id: None,
        agent_type: None,
        agent_shape: None,
        hook_pid: 1,
        claude_pid: None,
        created_ms: 0,
        expires_ms: 1,
        suggestions: None,
    };
    let ok = res_of(&req, "allow", None);
    assert!(decide(&req, &ok, BASH).unwrap().unwrap().contains("\"allow\""));
    let mut seed = 0x2545F4914F6CDD1Du64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut allowed = 0;
    for _ in 0..500 {
        let mut r = ok.clone();
        match rnd() % 7 {
            0 => r.nonce = format!("{:064x}", rnd()),
            1 => r.digest = format!("{:064x}", rnd()),
            2 => r.id = format!("{:032x}", rnd()),
            3 => r.decision = ["Allow", "ALLOW", "allow ", "yes", "approve", "always", ""][(rnd() % 7) as usize].into(),
            4 => r.v = (rnd() % 5 + 2) as u32,
            5 => r.answers = Some(serde_json::Map::from_iter([("q".to_string(), json!("a"))])),
            _ => r.decision = "deny".into(),
        }
        if let Ok(Some(out)) = decide(&req, &r, BASH) {
            if out.contains("\"behavior\":\"allow\"") {
                allowed += 1;
            }
        }
    }
    assert_eq!(allowed, 0, "조건을 벗어난 응답이 허용을 냈다");
}

// ── 독립 리뷰 재현(고치기 전에 실패를 확인한 시험) ─────────────────────────

/// 깊이 n 의 배열 `[[[…]]]`
fn deep_array(n: usize) -> String {
    format!("{}{}", "[".repeat(n), "]".repeat(n))
}

/// 1) 앱이 읽지 못하는 인자(짝 없는 서로게이트 · 깊이 200 배열 칸 · 깊이 130 인자의 MCP 도구) — 훅은 요청 파일을 쓰지 않고 바로 빈 출력.
/// 앱이 "허용"을 써 두어도(재현: 카드에 `[인자] null` 만 보이는데 [허용]이 눌리던 일) 허용을 내지 않는다
#[test]
fn unreadable_arguments_never_reach_the_card() {
    let d = tmp("unreadable");
    let cases = [
        ("Bash", r#"{"command":"rm -rf ~/Documents/important","description":"\ud800"}"#.to_string()),
        ("Bash", format!(r#"{{"command":"rm -rf ~/Documents/important","extra":{}}}"#, deep_array(200))),
        ("mcp__files__delete", format!(r#"{{"path":"~/Documents/important","opts":{}}}"#, deep_array(130))),
    ];
    for (i, (tool, ti)) in cases.iter().enumerate() {
        beat(&d, T0, 30, false);
        let r = run_with(&d, &input(tool, ti, "default", None), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "allow", None)))));
        assert_eq!(r.out, None, "읽지 못하는 인자 {i} 에 허용을 냈다");
        assert!(!r.req_seen, "읽지 못하는 인자 {i} 로 요청 파일을 썼다");
        assert_eq!(r.sleeps, 0, "읽지 못하는 인자 {i} 에 기다렸다");
    }
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 1) 카드가 보이는 바이트 = digest 를 낸 바이트 — 훅이 받은 인자로 요청을 쓰면, 앱 카드의 칸·작업 폴더는 그 요청 파일의 표준 바이트를
/// 앱이 읽은 것이고(`read_canonical`) digest 는 그 표준 바이트의 해시다. 받아들이는 입력(이스케이프 · 깊이 100 · 큰 수 · 이모지·숨은 글자)마다 확인한다
#[test]
fn card_shows_exactly_the_digest_bytes() {
    let d = tmp("samebytes");
    let c = std::rc::Rc::new(rusqlite::Connection::open_in_memory().unwrap());
    crate::db::migrate(&c).unwrap();
    let cases = [
        ("Bash", r#"{"command":"echo \u00e9 \/ \"q\" \\ done","description":"설명"}"#.to_string()),
        ("Bash", r#"{"command":"rm -rf ~/x\u200b y","timeout":120000,"n":12345678901234567890,"f":1e3}"#.to_string()),
        ("mcp__files__write", format!(r#"{{"path":"/w/a 👍","opts":{}}}"#, deep_array(100))),
        ("Write", r#"{"file_path":"/w/.env","content":"A=1\nB=2"}"#.to_string()),
    ];
    for (i, (tool, ti)) in cases.iter().enumerate() {
        beat(&d, T0, 30, false);
        let c2 = c.clone();
        let checked = std::rc::Rc::new(Cell::new(false));
        let ch = checked.clone();
        let raw = ti.clone();
        let r = run_with(&d, &input(tool, ti, "default", None), &everyone_alive, false, Some(Box::new(move |d, r| {
            assert!(r.canonical.contains(raw.as_str()), "{i}: 표준 바이트에 받은 바이트 그대로");
            prompt::tick(&c2, d, T0, &|_| true);
            let l = prompt::list(&c2, d, T0);
            let v = l.iter().find(|v| v.id == r.id).expect("카드");
            let canon = prompt::read_canonical(&r.canonical).expect("받아들인 입력은 읽힌다");
            assert_eq!(v.digest.as_deref(), Some(prompt::digest_of(&r.canonical).as_str()), "{i}: 카드의 digest = 표준 바이트의 해시");
            assert_eq!(v.sections, prompt::sections_of(&canon.input).0, "{i}: 카드의 칸 = 표준 바이트를 읽은 것");
            assert_eq!(v.cwd, prompt::reveal(&canon.cwd).0, "{i}: 작업 폴더도 표준 바이트에서");
            assert_eq!(canon.cwd, "/w/shop");
            // 받은 바이트를 따로 읽은 것과도 같다(앱이 지어낸 값이 없다)
            let direct: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(canon.input, direct, "{i}");
            assert!(!v.unreadable && !v.sections.is_empty());
            ch.set(true);
            write_res(d, r, &res_of(r, "pass", None));
        })));
        assert!(checked.get(), "{i}: 요청이 카드에 왔다");
        assert_eq!(r.end.as_deref(), Some("pass"));
    }
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 2) 진입점·세션 종류·하위 에이전트·권한 모드에 따른 대기 — 대화형이 확실한 `cli` 만 기다리고, 확인 창이 없을 수 있는 신호가 있으면 30초까지만
#[test]
fn waits_only_where_a_dialog_can_exist() {
    let d = tmp("entrytable");
    // (진입점, 세션 종류, 모드, 하위 에이전트, 기다리는 ms — None 이면 요청 없이 바로 빈 출력)
    type Row = (Option<&'static str>, Option<&'static str>, &'static str, bool, Option<i64>);
    let rows: [Row; 16] = [
        (Some("sdk-cli"), None, "default", false, None),
        (Some("sdk-ts"), None, "default", false, None),
        (Some("sdk-py"), None, "auto", false, None),
        (Some("mcp"), None, "default", false, None),
        (Some("claude-code-github-action"), None, "default", false, None),
        (Some("claude-vscode"), None, "default", false, None),
        (Some("claude-desktop"), None, "default", false, None),
        (None, None, "default", false, None),
        (Some("cli"), None, "default", false, Some(3_600_000)),
        // 본 에이전트는 모드와 상관없이 긴 대기(beat 의 600초 → 선택지 하한 1시간) — 확인 창이 터미널에 함께 떠 있다(2.1.296 실측)
        (Some("cli"), None, "auto", false, Some(3_600_000)),
        (Some("cli"), None, "auto", true, Some(20_000)),
        (Some("cli"), Some("bg"), "default", false, Some(30_000)),
        // "터미널 먼저"의 비동기·모르는 하위 에이전트는 manual 모드라도 짧은 대기(0.13.0 까지는 30분 — 백그라운드 하위 에이전트는 모드와 상관없이 훅을 먼저 기다린다)
        (Some("cli"), None, "default", true, Some(20_000)),
        // bypass 도 사람이 보는 세션 — 위험 삭제·질문 창이 함께 뜬다(0.13.0 까지는 30초로 끊었다). 하위 에이전트는 자리 비움이면 30분
        (Some("cli"), None, "bypassPermissions", false, Some(3_600_000)),
        (Some("cli"), None, "bypassPermissions", true, Some(1_800_000)),
        (Some("cli"), None, "someNewMode", false, Some(30_000)),
    ];
    for (entry, kind, mode, agent, want) in rows {
        ENTRY.with(|e| *e.borrow_mut() = entry.map(str::to_string));
        KIND.with(|k| *k.borrow_mut() = kind.map(str::to_string));
        // 자리 비움(하위 에이전트도 30분까지)이어도 신호가 있으면 30초까지
        beat(&d, T0, 20, mode == "bypassPermissions");
        let mut raw = String::from_utf8(input("Bash", BASH, mode, None)).unwrap();
        if agent {
            raw = raw.replacen('{', r#"{"agent_id":"a1b2","agent_type":"general-purpose","#, 1);
        }
        let got = std::rc::Rc::new(Cell::new(None::<i64>));
        let g2 = got.clone();
        let r = run_with(&d, raw.as_bytes(), &everyone_alive, false, Some(Box::new(move |d, r| {
            g2.set(Some(r.expires_ms - r.created_ms));
            write_res(d, r, &res_of(r, "pass", None));
        })));
        assert_eq!(got.get(), want, "{entry:?}/{kind:?}/{mode}/agent={agent}");
        if want.is_none() {
            assert_eq!((r.out.as_deref(), r.sleeps, r.req_seen), (None, 0, false), "{entry:?}/{kind:?}/{mode}");
        }
    }
    ENTRY.with(|e| *e.borrow_mut() = Some("cli".into()));
    KIND.with(|k| *k.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 9) 앱과 훅의 답 상한이 같다 — 9,000자 선택지는 훅이 받지 않는다(받았다면 앱이 보낸 답을 훅이 버려 화면만 "처리됨"이 된다)
#[test]
fn overlong_choice_labels_stay_in_the_terminal() {
    let d = tmp("longlabel");
    beat(&d, T0, 30, false);
    let label = "가".repeat(9000);
    let ask = format!(r#"{{"questions":[{{"question":"어느 쪽?","options":[{{"label":"{label}"}},{{"label":"B"}}],"multiSelect":false}}]}}"#);
    let l2 = label.clone();
    let r = run_with(&d, &input("AskUserQuestion", &ask, "auto", None), &everyone_alive, false, Some(Box::new(move |d, r| {
        write_res(d, r, &res_of(r, "allow", Some(json!({"어느 쪽?": l2.clone()}))))
    })));
    assert_eq!(r.out, None);
    assert!(!r.req_seen && r.sleeps == 0, "훅이 답할 수 없는 질문은 받지 않는다");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 11) 기다리는 훅도 설정을 다시 읽는다 — 자리 비움(30분)으로 기다리던 하위 에이전트의 auto 모드 훅이, 자리 비움을 끄면(짧은 대기 1초) 10초 안팎에 끝난다
#[test]
fn waiting_hooks_pick_up_new_settings() {
    let d = tmp("reread");
    beat(&d, T0, 1, true);
    let r = run_with(&d, &agent_input("Bash", BASH, "auto"), &everyone_alive, false, Some(Box::new(|d, _| {
        let mut b = prompt::read_app(d).unwrap();
        b.away = false;
        std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("expired")));
    assert!(r.sleeps <= 48, "설정을 다시 읽지 않고 {} 번 잤다(10초 안팎이어야)", r.sleeps);
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn duplicate_hook_input_keys_are_rejected() {
    let d = tmp("t25-duplicate");
    beat(&d, T0, 1, false);
    for tool_input in [r#"{"command":"echo a","command":"echo b"}"#, r#"{"command":"echo","nested":{"a":1,"a":2}}"#] {
        let r = run_with(&d, &input("Bash", tool_input, "auto", None), &everyone_alive, false, None);
        assert_eq!((r.out, r.req_seen, r.sleeps), (None, false, 0));
    }
    // 8) 질문 도구의 `questions` 중복 — 훅(첫 값)과 카드(마지막 값)가 다른 질문을 보던 일. 어디서든 같은 규칙(거절 → 요청 없음)
    let dup = r#"{"questions":[{"question":"배포할까요?","options":[{"label":"예"}]}],"questions":[{"question":"지울까요?","options":[{"label":"예"}]}]}"#;
    let r = run_with(&d, &input("AskUserQuestion", dup, "auto", None), &everyone_alive, false, Some(Box::new(|d, r| {
        write_res(d, r, &res_of(r, "allow", Some(json!({"지울까요?": "예"}))))
    })));
    assert_eq!((r.out, r.req_seen, r.sleeps), (None, false, 0));
    // 훅 입력 최상위 중복(같은 칸 두 번)도 같다
    let top = format!(
        r#"{{"session_id":"{SID}","transcript_path":null,"cwd":"/w/shop","permission_mode":"auto","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_name":"Read","tool_input":{BASH}}}"#
    );
    let r = run_with(&d, top.as_bytes(), &everyone_alive, false, None);
    assert_eq!((r.out, r.req_seen, r.sleeps), (None, false, 0));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn escaped_request_size_is_checked_before_writing() {
    let d = tmp("t25-size");
    beat(&d, T0, 1, false);
    // stdin <8 MiB; embedding raw JSON in a JSON string doubles its backslashes.
    let raw_input = format!(r#"{{"command":"{}"}}"#, r#"\\"#.repeat(4_194_150));
    let raw = input("Bash", &raw_input, "auto", None);
    assert!(raw.len() < MAX_INPUT as usize);
    let c = prompt::canonical("allow", "Bash", &raw_input, "/w/shop", SID, "");
    let expected = json!({"v":1,"id":"a".repeat(32),"nonce":"b".repeat(64),"digest":prompt::digest_of(&c),"canonical":c,"kind":"allow","session_id":SID,"tool_name":"Bash","tool_use_id":"","mode":"auto","cwd":"/w/shop","transcript_path":null,"transcript_start":null,"agent_id":null,"agent_type":null,"hook_pid":4242,"claude_pid":CLAUDE,"created_ms":T0,"expires_ms":T0+1000});
    assert!(serde_json::to_vec(&expected).unwrap().len() > prompt::MAX_REQUEST_BYTES);
    let r = run_with(&d, &raw, &everyone_alive, false, None);
    assert_eq!((r.out, r.req_seen, r.sleeps), (None, false, 0));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

fn env_clone<'a>(e: &Env<'a>) -> Env<'a> {
    Env {
        dir: e.dir.clone(),
        claude_pid: e.claude_pid,
        alive: e.alive,
        now_ms: e.now_ms,
        sleep: e.sleep,
        paused: e.paused,
        hook_pid: e.hook_pid,
        entry: e.entry.clone(),
        attended: e.attended.clone(),
        registry_dir: e.registry_dir.clone(),
    }
}

/// 요청 뒤에 기록된 호출(같은 세션·도구·인자, 실제 기록 줄 꼴)을 훅이 고르면 요청 파일에 남긴다 — 앱이 "터미널 답을 알아채지 못할 수 있음"
/// 안내를 거두고, 훅이 먼저 죽어도 앱이 같은 호출로 판정한다. 결과 줄이 없으면 닫지 않는다
#[test]
fn call_recorded_after_the_request_is_tracked() {
    let d = tmp("t25-track");
    let tx = d.parent().unwrap().join("t.jsonl");
    std::fs::write(&tx, "").unwrap();
    beat(&d, T0, 3, false);
    let txc = tx.clone();
    let r = run_with(&d, &input("Bash", BASH, "auto", Some(&tx)), &everyone_alive, false, Some(Box::new(move |_, _| {
        let at = chrono::DateTime::from_timestamp_millis(T0 + 1).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let call = json!({"type":"assistant","sessionId":SID,"timestamp":at,"message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_01XYZ","name":"Bash","input":serde_json::from_str::<Value>(BASH).unwrap()}]}});
        std::fs::write(&txc, format!("{call}\n")).unwrap();
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref(), r.last_tool_use_id.as_str()), (None, Some("expired"), "toolu_01XYZ"));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

#[test]
fn background_cap_requires_the_same_live_registry_process() {
    let d = tmp("t25-registry");
    let registry = d.parent().unwrap().join("registry");
    std::fs::create_dir_all(&registry).unwrap();
    let input: Input = serde_json::from_slice(&input("Bash", BASH, "default", None)).unwrap();
    let env = Env { dir:d.clone(), claude_pid:Some(CLAUDE), alive:&everyone_alive, now_ms:&||T0, sleep:&|_|{}, paused:&||false, hook_pid:4242, entry:Some("cli".into()), attended:None, registry_dir:registry.clone() };
    // 2.1.288 은 훅마다 CLAUDE_CODE_SESSION_ATTENDED 를 넣는다 — "0"(--bg·데몬·팀원 에이전트)이면 등록부를 못 읽어도 30초 상한
    std::fs::write(registry.join(format!("{CLAUDE}.json")), json!({"pid":CLAUDE,"sessionId":SID,"kind":"interactive"}).to_string()).unwrap();
    assert!(suspect(&Env { attended: Some("0".into()), ..Env { registry_dir: registry.join("없음"), ..env_clone(&env) } }, &input));
    assert!(!suspect(&Env { attended: Some("1".into()), ..env_clone(&env) }, &input), "사람이 보는 세션");
    assert!(!suspect(&env, &input), "옛 판(ATTENDED 없음) · 등록부 interactive");
    for kind in ["bg", "background", "daemon", "daemon-worker"] {
        let mut reg = json!({"pid":CLAUDE,"sessionId":SID,"kind":kind});
        let file = registry.join(format!("{CLAUDE}.json"));
        std::fs::write(&file, reg.to_string()).unwrap();
        assert!(suspect(&env, &input), "{kind}");
        reg["sessionId"] = "other".into();
        std::fs::write(&file, reg.to_string()).unwrap();
        assert!(!suspect(&env, &input), "다른 세션의 등록부는 근거가 아니다");
        reg["sessionId"] = SID.into(); reg["pid"] = 999.into();
        std::fs::write(&file, reg.to_string()).unwrap();
        assert!(!suspect(&env, &input), "PID도 일치해야 한다");
    }
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 하위 에이전트 입력 — 부모 기록(`<proj>/<SID>.jsonl`)을 `transcript_path` 로 싣고, 메타 파일(`requestShape`)을 그 옆 하위 에이전트 폴더에 둔다(없으면 안 씀)
fn agent_with_files(root: &Path, mode: &str, shape: Option<&str>) -> (Vec<u8>, PathBuf, PathBuf) {
    let proj = root.join("proj");
    let sub = proj.join(SID).join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    let parent = proj.join(format!("{SID}.jsonl"));
    std::fs::write(&parent, "").unwrap();
    let log = sub.join("agent-a1b2.jsonl");
    std::fs::write(&log, "").unwrap();
    let meta = sub.join("agent-a1b2.meta.json");
    match shape {
        Some(sh) => std::fs::write(&meta, format!(r#"{{"agentType":"general-purpose","requestShape":"{sh}","spawnDepth":1}}"#)).unwrap(),
        None => {
            let _ = std::fs::remove_file(&meta);
        }
    }
    let raw = String::from_utf8(input("Bash", BASH, mode, Some(&parent))).unwrap().replacen('{', r#"{"agent_id":"a1b2","agent_type":"general-purpose","#, 1);
    (raw.into_bytes(), parent, log)
}

/// 하위 에이전트의 확인 창 — 기본("앱·폰 먼저")은 모드·자리 비움과 상관없이 본 대화와 같은 긴 대기(0.12.0~0.13.0 은 30초 — 카드가 30초 뒤
/// 사라지고 선택지가 터미널에만 남았다). "터미널 먼저"면 비동기·모르는 하위 에이전트만 짧게, 동기(메타 파일 `foreground`)는 긴 대기
#[test]
fn subagent_requests_wait_long_unless_terminal_first() {
    let d = tmp("t26-agent");
    let root = d.parent().unwrap().to_path_buf();
    let long = 12 * 3_600_000i64;
    // (터미널 먼저, 자리 비움, 모드, 메타 파일의 requestShape, 기다리는 ms)
    let rows: [(bool, bool, &str, Option<&str>, i64); 9] = [
        (false, false, "bypassPermissions", Some("background"), long),
        (false, false, "default", Some("background"), long),
        (false, false, "auto", None, long),
        (false, true, "acceptEdits", Some("foreground"), long),
        (true, false, "bypassPermissions", Some("background"), 30_000),
        (true, false, "default", None, 30_000),
        (true, true, "default", Some("background"), 1_800_000),
        (true, false, "bypassPermissions", Some("foreground"), long),
        (true, false, "default", Some("weird"), 30_000),
    ];
    for (terminal, away, mode, shape, want) in rows {
        let b = AppBeat { pid: APP_PID as u32, at_ms: T0, away, wait_manual_s: 12 * 3600, wait_other_s: 30, agent_terminal: terminal };
        std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
        let (raw, _, log) = agent_with_files(&root, mode, shape);
        let got = std::rc::Rc::new(RefCell::new(None::<prompt::Req>));
        let g2 = got.clone();
        run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |d, r| {
            *g2.borrow_mut() = Some(r.clone());
            write_res(d, r, &res_of(r, "pass", None));
        })));
        let r = got.borrow().clone().expect("요청 파일");
        assert_eq!(r.expires_ms - r.created_ms, want, "터미널 먼저 {terminal} · 자리 비움 {away} · {mode} · {shape:?}");
        // 요청 파일에는 그 하위 에이전트의 기록(부모 기록이 아니다)과 동기 여부(아는 값만)
        assert_eq!(r.transcript_path.as_deref(), Some(log.to_string_lossy().as_ref()));
        assert_eq!(r.agent_shape.as_deref(), shape.filter(|s| matches!(*s, "foreground" | "background")));
    }
    // 부모 기록 이름이 세션과 다르면 하위 에이전트 기록을 찾지 않는다(판정 없음 · 모름 = 막는 쪽)
    let b = AppBeat { pid: APP_PID as u32, at_ms: T0, away: false, wait_manual_s: 12 * 3600, wait_other_s: 30, agent_terminal: true };
    std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
    let other = root.join("proj").join("other.jsonl");
    std::fs::write(&other, "").unwrap();
    let raw = String::from_utf8(input("Bash", BASH, "default", Some(&other))).unwrap().replacen('{', r#"{"agent_id":"a1b2","#, 1);
    let got = std::rc::Rc::new(RefCell::new(None::<prompt::Req>));
    let g2 = got.clone();
    run_with(&d, raw.as_bytes(), &everyone_alive, false, Some(Box::new(move |d, r| {
        *g2.borrow_mut() = Some(r.clone());
        write_res(d, r, &res_of(r, "pass", None));
    })));
    let r = got.borrow().clone().unwrap();
    assert_eq!((r.transcript_path, r.agent_shape, r.expires_ms - r.created_ms), (None, None, 30_000));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 동기 하위 에이전트(터미널 창이 함께 뜸)를 터미널에서 먼저 답하면 — 훅이 **그 하위 에이전트의 기록**에서 알아채 빈 출력(`elsewhere`)으로 끝나고,
/// 그 뒤에 온 앱의 허용도 내지 않는다. 부모 기록에 같은 호출이 끝난 줄이 있어도 하위 에이전트 요청은 끝내지 않는다(본 대화의 호출일 수 있다)
#[test]
fn subagent_terminal_answer_is_seen_in_its_own_transcript() {
    let d = tmp("t26-agent-elsewhere");
    let root = d.parent().unwrap().to_path_buf();
    let b = AppBeat { pid: APP_PID as u32, at_ms: T0, away: false, wait_manual_s: 3600, wait_other_s: 30, agent_terminal: false };
    std::fs::write(d.join(prompt::APP_FILE), serde_json::to_vec(&b).unwrap()).unwrap();
    let (raw, _, log) = agent_with_files(&root, "default", Some("foreground"));
    let l2 = log.clone();
    let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |d, r| {
        finished_agent_tool(&l2, "a1b2");
        write_res(d, r, &res_of(r, "allow", None));
    })));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("elsewhere")));
    // 응답 없이 터미널이 먼저
    let (raw, _, log) = agent_with_files(&root, "bypassPermissions", Some("foreground"));
    let l2 = log.clone();
    let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |_, _| finished_agent_tool(&l2, "a1b2"))));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("elsewhere")));
    assert!(r.sleeps <= 12, "1초 안팎에 알아챈다 — {}", r.sleeps);
    // 하위 에이전트 기록이 훅 시작 때 아직 없었다(막 시작) — 그 뒤에 생긴 줄로 알아챈다
    let (raw, _, log) = agent_with_files(&root, "default", Some("foreground"));
    std::fs::remove_file(&log).unwrap();
    let l2 = log.clone();
    let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |_, _| finished_agent_tool(&l2, "a1b2"))));
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("elsewhere")));
    // 다른 하위 에이전트의 줄 · 표시 없는 줄(본 대화 꼴)은 단서가 아니다 — 앱의 허용이 그대로 나간다
    for f in [|p: &Path| finished_agent_tool(p, "zz99"), |p: &Path| finished_tool(p, false)] {
        let (raw, _, log) = agent_with_files(&root, "default", Some("foreground"));
        let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |d, r| {
            f(&log);
            write_res(d, r, &res_of(r, "allow", None));
        })));
        assert_eq!(r.end.as_deref(), Some("answered"));
    }
    // 부모 기록의 같은 호출은 단서가 아니다 — 앱의 허용이 그대로 나간다
    let (raw, parent, _) = agent_with_files(&root, "default", Some("foreground"));
    let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(move |d, r| {
        finished_tool(&parent, false);
        write_res(d, r, &res_of(r, "allow", None));
    })));
    assert_eq!(r.end.as_deref(), Some("answered"));
    assert!(r.out.as_deref().is_some_and(|o| o.contains(r#""behavior":"allow""#)));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

// ── "항상 허용"(0.14.0 · prompt_always) ───────────────────────────────────────

/// 2.1.296 이 복합 Bash 명령에 실제로 준 제안(격리 실측)
const SUGG: &str = r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]"#;
const COPY: &str = r#"{"command":"mkdir -p out && cp a.txt out/","description":"copy"}"#;

fn input_sugg(tool: &str, tool_input: &str, sugg: &str) -> Vec<u8> {
    String::from_utf8(input(tool, tool_input, "default", None)).unwrap().replacen('{', &format!(r#"{{"permission_suggestions":{sugg},"#), 1).into_bytes()
}

fn always_res(r: &prompt::Req, d: &str) -> Res {
    Res { always: Some(d.to_string()), ..res_of(r, "allow", None) }
}

/// 맞는 digest → 훅이 **받은 바이트 그대로** `updatedPermissions` 로 낸다(앱이 지은 글이 아니다)
#[test]
fn always_prints_the_hooks_own_suggestion_bytes_for_the_matching_digest() {
    let d = tmp("always");
    beat(&d, T0, 30, false);
    let r = run_with(
        &d,
        &input_sugg("Bash", COPY, SUGG),
        &everyone_alive,
        false,
        Some(Box::new(|d, r| {
            assert_eq!(r.suggestions.as_deref(), Some(SUGG), "요청 파일에 받은 바이트 그대로");
            write_res(d, r, &always_res(r, &crate::prompt_always::digest(SUGG)))
        })),
    );
    let want = format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PermissionRequest","decision":{{"behavior":"allow","updatedPermissions":{SUGG}}}}}}}"#);
    assert_eq!(r.out.as_deref(), Some(want.as_str()));
    let v: Value = serde_json::from_str(&want).unwrap();
    assert_eq!(v["hookSpecificOutput"]["decision"]["updatedPermissions"], serde_json::from_str::<Value>(SUGG).unwrap());
    assert_eq!(r.end.as_deref(), Some("answered"));
    // 제안이 있어도 한 번 허용은 예전 꼴 그대로
    let r = run_with(&d, &input_sugg("Bash", COPY, SUGG), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "allow", None)))));
    assert_eq!(r.out.as_deref(), Some(r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 앱(또는 데이터 폴더에 쓸 수 있는 누군가)이 규칙을 보탤 길이 없다 — digest 가 다르면 · 요청 파일의 제안을 바꿔 써서 그 digest 로 답해도 ·
/// 거부·질문 도구·답과 함께면 출력하지 않는다(`rejected` — 사람이 본 것과 다른 답). 위험 등급 C 는 앱이 경고와 함께 낸 선택지라 그대로 낸다
#[test]
fn always_cannot_add_or_change_rules() {
    let d = tmp("always-forged");
    beat(&d, T0, 30, false);
    let wider = r#"[{"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"userSettings"}]"#;
    let cases: Vec<(Vec<u8>, Act)> = vec![
        (input_sugg("Bash", COPY, SUGG), Box::new(|d, r| write_res(d, r, &always_res(r, &"0".repeat(64))))),
        // 요청 파일을 넓은 규칙으로 바꿔 쓰고 그 digest 로 답함 — 훅은 자기 메모리의 바이트와 맞춘다
        (
            input_sugg("Bash", COPY, SUGG),
            Box::new(move |d, r| {
                let mut t = r.clone();
                t.suggestions = Some(wider.into());
                prompt::write_atomic(&prompt::file(d, &r.id, "req"), &serde_json::to_vec(&t).unwrap()).unwrap();
                write_res(d, r, &always_res(r, &crate::prompt_always::digest(wider)));
            }),
        ),
        (input_sugg("Bash", COPY, SUGG), Box::new(|d, r| write_res(d, r, &Res { always: Some(crate::prompt_always::digest(SUGG)), ..res_of(r, "deny", None) }))),
        (input_sugg("Bash", COPY, SUGG), Box::new(|d, r| write_res(d, r, &Res { always: Some(crate::prompt_always::digest(SUGG)), ..res_of(r, "allow", Some(json!({"x": "y"}))) }))),
    ];
    for (i, (raw, act)) in cases.into_iter().enumerate() {
        let r = run_with(&d, &raw, &everyone_alive, false, Some(act));
        assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")), "{i}");
    }
    // 등급 C(위험 패턴) — 사람이 본 digest 면 훅이 받은 바이트 그대로 낸다(앱이 넓은 단계 · 경고로 가른 뒤)
    let r = run_with(&d, &input_sugg("Bash", BASH, SUGG), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &always_res(r, &crate::prompt_always::digest(SUGG))))));
    let want = format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PermissionRequest","decision":{{"behavior":"allow","updatedPermissions":{SUGG}}}}}}}"#);
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (Some(want.as_str()), Some("answered")));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 제안이 없거나 받지 않는 꼴이면 요청 파일에 싣지 않는다(카드에 선택지 없음 · 허용·거부는 그대로) — 그때 always 응답은 받지 않는다.
/// 질문 도구에는 싣지 않는다
#[test]
fn unknown_or_missing_suggestions_are_not_carried() {
    let d = tmp("always-shape");
    beat(&d, T0, 30, false);
    let odd = r#"[{"type":"replaceRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"}]"#;
    for raw in [input_sugg("Bash", COPY, odd), input("Bash", COPY, "default", None), input_sugg("Bash", COPY, "null")] {
        let r = run_with(
            &d,
            &raw,
            &everyone_alive,
            false,
            Some(Box::new(|d, r| {
                assert!(r.suggestions.is_none());
                write_res(d, r, &always_res(r, &crate::prompt_always::digest(SUGG)))
            })),
        );
        assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")));
        let r = run_with(&d, &raw, &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "allow", None)))));
        assert_eq!(r.out.as_deref(), Some(r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#), "허용은 그대로");
    }
    let ask = r#"{"questions":[{"question":"어느 쪽?","header":"방식","options":[{"label":"A"},{"label":"B"}],"multiSelect":false}]}"#;
    let r = run_with(
        &d,
        &input_sugg("AskUserQuestion", ask, SUGG),
        &everyone_alive,
        false,
        Some(Box::new(|d, r| {
            assert!(r.suggestions.is_none(), "질문 도구에는 싣지 않는다");
            write_res(d, r, &Res { always: Some(crate::prompt_always::digest(SUGG)), ..res_of(r, "allow", Some(json!({"어느 쪽?": "A"}))) })
        })),
    );
    assert_eq!((r.out.as_deref(), r.end.as_deref()), (None, Some("rejected")));
    // 깨진 제안(배열이 아님)이 입력에 있어도 입력 전체는 받는다(제안만 버린다)
    let r = run_with(&d, &input_sugg("Bash", COPY, r#"{"type":"setMode"}"#), &everyone_alive, false, Some(Box::new(|d, r| write_res(d, r, &res_of(r, "deny", None)))));
    assert!(r.out.unwrap().contains("\"deny\""));
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

// ── 세션 제어: [허용하고 모드 바꾸기](0.14.0) ─────────────────────────────────

/// 응답의 `mode`(이름 하나)를 닫힌 목록에서 확인한 뒤 **훅이** setMode 한 줄을 짓는다 — 저장 위치는 늘 session.
/// 허용 확인의 허용 · 답 없음 · "항상 허용" 없음일 때만, 모르는 이름·대소문자 바꿈·질문 도구·거부와 함께는 받지 않는다(빈 출력)
#[test]
fn mode_answers_print_one_session_set_mode_built_by_the_hook() {
    let d = tmp("mode");
    beat(&d, T0, 30, false);
    for m in crate::session_ctl::CLAUDE_MODES {
        let r = run_with(
            &d,
            &input("Bash", BASH, "default", None),
            &everyone_alive,
            false,
            Some(Box::new(move |d, r| write_res(d, r, &Res { mode: Some(m.to_string()), ..res_of(r, "allow", None) }))),
        );
        let v: Value = serde_json::from_str(r.out.as_deref().expect("허용 + 모드")).unwrap();
        assert_eq!(
            v,
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow",
                "updatedPermissions": [{"type": "setMode", "mode": m, "destination": "session"}]}}}),
            "{m}"
        );
        assert_eq!(r.end.as_deref(), Some("answered"));
    }
    let bad: Vec<Act> = vec![
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("Plan".into()), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("manual".into()), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("plan\",\"destination\":\"userSettings".into()), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("plan".into()), ..res_of(r, "deny", None) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("plan".into()), always: Some("0".repeat(64)), ..res_of(r, "allow", None) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("plan".into()), ..res_of(r, "allow", Some(json!({"q": "a"}))) })),
        Box::new(|d, r| write_res(d, r, &Res { mode: Some("plan".into()), nonce: "0".repeat(64), ..res_of(r, "allow", None) })),
    ];
    for (i, act) in bad.into_iter().enumerate() {
        let r = run_with(&d, &input("Bash", BASH, "default", None), &everyone_alive, false, Some(act));
        assert!(r.out.as_deref().is_none_or(|o| !o.contains("updatedPermissions")), "{i}: {:?}", r.out);
        assert!(r.out.as_deref().is_none_or(|o| !o.contains("\"allow\"")), "{i}: 받지 않는 응답은 허용도 내지 않는다");
    }
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// 옛 앱이 쓴 응답(모드 칸 없음)은 그대로 · 모드 칸을 모르는 훅이 읽는 꼴(deny_unknown_fields)은 바이트에 `mode` 가 있을 때만 다르다
#[test]
fn mode_field_is_additive_in_the_response_file() {
    let r = Res { v: 1, id: "a".repeat(32), nonce: "b".repeat(64), digest: "c".repeat(64), decision: "allow".into(), answers: None, always: None, mode: None };
    assert!(!serde_json::to_string(&r).unwrap().contains("mode"), "모드 없는 응답의 바이트는 예전과 같다");
    let with = serde_json::to_string(&Res { mode: Some("plan".into()), ..r }).unwrap();
    assert!(with.ends_with(r#","mode":"plan"}"#));
    assert!(serde_json::from_str::<Res>(&with.replace("\"mode\"", "\"modes\"")).is_err(), "모르는 칸은 여전히 버린다");
}
