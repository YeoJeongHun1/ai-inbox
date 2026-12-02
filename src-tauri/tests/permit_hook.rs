//! `ai-inbox permit` 실행 파일 왕복 — 실제 하위 프로세스에 가짜 훅 입력을 넣고, 이 시험이 앱 노릇(살아 있음 표시 · 응답 파일)을 한다.
//! 실제 Claude Code·모델·사용자 데이터 폴더는 쓰지 않는다(`AI_INBOX_DATA_DIR` 임시 폴더 · `CLAUDE_PID` = 이 시험 프로세스).
//! 늘 종료 코드 0, 출력은 사람이 누른 응답이 있을 때만.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000c3";

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn data_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-permit-bin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("prompts")).unwrap();
    d
}

/// 앱 노릇 — 살아 있음 표시(이 시험 프로세스의 pid)와 대기 설정
fn app_alive(dir: &Path, wait_other: i64) {
    let b = json!({"pid": std::process::id(), "at_ms": now_ms(), "away": false, "wait_manual_s": 600, "wait_other_s": wait_other});
    std::fs::write(dir.join("prompts/app.json"), b.to_string()).unwrap();
}

fn hook_input(tool: &str, tool_input: &str, mode: &str) -> String {
    format!(
        r#"{{"session_id":"{SID}","transcript_path":"/nonexistent/t.jsonl","cwd":"/w/shop","permission_mode":"{mode}","hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{tool_input}}}"#
    )
}

struct Hook {
    child: std::process::Child,
}

fn spawn(dir: &Path, stdin: &str, internal: bool) -> Hook {
    // 대화형 터미널 세션(`claude`)에서 불린 훅 — 실제 2.1.288 이 훅에 넘기는 그대로(진입점 cli · ATTENDED=1 · SESSION_KIND 없음).
    // 이 시험을 돌리는 환경의 값(SDK·-p 등)을 물려받지 않게 늘 정한다
    spawn_env(dir, stdin, internal, &[("CLAUDE_CODE_ENTRYPOINT", Some("cli")), ("CLAUDE_CODE_SESSION_KIND", None), ("CLAUDE_CODE_SESSION_ATTENDED", Some("1"))])
}

/// 환경변수를 정해(값 None = 지움) 훅을 띄운다
fn spawn_env(dir: &Path, stdin: &str, internal: bool, envs: &[(&str, Option<&str>)]) -> Hook {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ai-inbox"));
    c.arg("permit")
        .env("AI_INBOX_DATA_DIR", dir)
        .env("HOME", dir.join("fake-home"))
        .env("CLAUDE_CONFIG_DIR", dir.join("fake-claude"))
        .env("CLAUDE_PID", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if internal {
        c.env("AI_INBOX_INTERNAL", "1");
    } else {
        c.env_remove("AI_INBOX_INTERNAL");
    }
    for (k, v) in envs {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    Hook { child }
}

/// 정한 시간 안에 끝나면 (종료 코드, 출력), 아니면 죽이고 None
fn finish_within(mut h: Hook, limit: Duration) -> Option<(i32, String)> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(st) = h.child.try_wait().unwrap() {
            let mut out = String::new();
            h.child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
            return Some((st.code().unwrap_or(-1), out));
        }
        if Instant::now() >= deadline {
            let _ = h.child.kill();
            let _ = h.child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn req_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("prompts")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".req.json")).count()
}

fn finish(mut h: Hook) -> (i32, String, String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(st) = h.child.try_wait().unwrap() {
            let mut out = String::new();
            let mut err = String::new();
            h.child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
            h.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
            return (st.code().unwrap_or(-1), out, err);
        }
        assert!(Instant::now() < deadline, "훅이 끝나지 않았다");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 훅이 쓴 요청 파일을 기다려 읽는다
fn wait_req(dir: &Path) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(p) = std::fs::read_dir(dir.join("prompts")).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".req.json")) {
            if let Ok(v) = serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap()) {
                return v;
            }
        }
        assert!(Instant::now() < deadline, "요청 파일이 생기지 않았다");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn respond(dir: &Path, req: &Value, decision: &str, answers: Option<Value>, nonce: Option<&str>) {
    let mut res = json!({"v": 1, "id": req["id"], "nonce": nonce.map(Value::from).unwrap_or(req["nonce"].clone()), "digest": req["digest"], "decision": decision});
    if let Some(a) = answers {
        res["answers"] = a;
    }
    let id = req["id"].as_str().unwrap();
    let tmp = dir.join(format!("prompts/{id}.res.json.tmp"));
    std::fs::write(&tmp, res.to_string()).unwrap();
    std::fs::rename(tmp, dir.join(format!("prompts/{id}.res.json"))).unwrap();
}

const BASH: &str = r#"{"command":"git push origin main","description":"푸시"}"#;

#[test]
fn allow_round_trip_prints_the_decision_and_exits_zero() {
    let dir = data_dir("allow");
    app_alive(&dir, 20);
    let h = spawn(&dir, &hook_input("Bash", BASH, "auto"), false);
    let req = wait_req(&dir);
    assert_eq!((req["kind"].as_str(), req["tool_name"].as_str(), req["session_id"].as_str()), (Some("allow"), Some("Bash"), Some(SID)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(format!("prompts/{}.req.json", req["id"].as_str().unwrap()));
        assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600, "요청 파일은 본인만");
    }
    respond(&dir, &req, "allow", None, None);
    let (code, out, err) = finish(h);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#);
    assert!(err.is_empty(), "stderr 에 아무것도 쓰지 않는다: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ask_user_question_round_trip_keeps_questions_bytes() {
    let dir = data_dir("ask");
    app_alive(&dir, 20);
    let questions = r#"[{"question":"배포는 언제?","header":"시점","options":[{"label":"오늘"},{"label":"내일","description":"검토 뒤"}],"multiSelect":false},{"question":"알릴 곳은?","header":"알림","options":[{"label":"메일"},{"label":"채팅"}],"multiSelect":true}]"#;
    let h = spawn(&dir, &hook_input("AskUserQuestion", &format!(r#"{{"questions":{questions}}}"#), "default"), false);
    let req = wait_req(&dir);
    assert_eq!(req["kind"], "choice");
    respond(&dir, &req, "allow", Some(json!({"배포는 언제?": "내일", "알릴 곳은?": ["메일", "팀 공지방"]})), None);
    let (code, out, _) = finish(h);
    assert_eq!(code, 0);
    assert!(out.contains(&format!(r#""questions":{questions}"#)), "{out}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["hookSpecificOutput"]["decision"]["updatedInput"]["answers"], json!({"배포는 언제?": "내일", "알릴 곳은?": ["메일", "팀 공지방"]}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 빈 출력 + 0 — 앱이 꺼짐(표시 없음) · 내부 모델 호출 · 시간 초과 · nonce 가 다른 응답(시간 초과까지 버티고 끝내 아무것도 내지 않음) · 터미널에서 답하기
#[test]
fn empty_output_paths_keep_the_terminal_dialog() {
    // 앱이 꺼져 있다 — 기다리지 않는다
    let dir = data_dir("noapp");
    let t = Instant::now();
    let (code, out, err) = finish(spawn(&dir, &hook_input("Bash", BASH, "auto"), false));
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    assert!(t.elapsed() < Duration::from_secs(5), "앱이 없으면 바로 끝난다");
    // 앱이 띄운 모델 호출(AI_INBOX_INTERNAL=1)
    app_alive(&dir, 20);
    let (code, out, _) = finish(spawn(&dir, &hook_input("Bash", BASH, "auto"), true));
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(std::fs::read_dir(dir.join("prompts")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".req.json")));
    // 시간 초과(1초)
    app_alive(&dir, 1);
    let t = Instant::now();
    let (code, out, _) = finish(spawn(&dir, &hook_input("Bash", BASH, "auto"), false));
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(t.elapsed() >= Duration::from_millis(900));
    // nonce 가 다른 응답 — 허용을 내지 않는다
    app_alive(&dir, 2);
    let h = spawn(&dir, &hook_input("Bash", BASH, "auto"), false);
    let req = wait_req(&dir);
    respond(&dir, &req, "allow", None, Some(&"0".repeat(64)));
    let (code, out, _) = finish(h);
    assert_eq!((code, out.as_str()), (0, ""));
    // 터미널에서 답하기
    app_alive(&dir, 20);
    let h = spawn(&dir, &hook_input("Bash", BASH, "auto"), false);
    let req = wait_req(&dir);
    respond(&dir, &req, "pass", None, None);
    let (code, out, _) = finish(h);
    assert_eq!((code, out.as_str()), (0, ""));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 악성·깨진 입력 탐침 — 모두 **빈 출력 + 종료 코드 0** 이고 요청 파일을 만들지 않는다. 이 시험은 가장 나쁜 앱 노릇(요청 파일이 보이면 곧바로 "허용"을 쓴다)을 해서,
/// 요청이 생겼다면 허용이 나갔을 것임을 보인다(리뷰 탐침 17종 + 재현 입력)
#[test]
fn malicious_probes_stay_silent() {
    let dir = data_dir("probes");
    let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    let ok_head = |tool: &str, ti: &str| hook_input(tool, ti, "default").into_bytes();
    let mut probes: Vec<(&str, Vec<u8>)> = vec![
        ("JSON 아님", b"{not json".to_vec()),
        ("빈 입력", Vec::new()),
        ("8 MiB 넘음", { let mut v = ok_head("Bash", r#"{"command":"ls","pad":""}"#); v.extend(std::iter::repeat_n(b' ', 8 * 1024 * 1024 + 16)); v }),
        ("다른 이벤트", hook_input("Bash", BASH, "default").replace("PermissionRequest", "PreToolUse").into_bytes()),
        ("세션 ID 형식", hook_input("Bash", BASH, "default").replace(SID, "../../etc").into_bytes()),
        ("tool_input 없음", format!(r#"{{"session_id":"{SID}","cwd":"/w","permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"Bash"}}"#).into_bytes()),
        ("tool_input 글", ok_head("Bash", r#""rm -rf ~""#)),
        ("tool_input null", ok_head("Bash", "null")),
        ("짝 없는 서로게이트(값)", ok_head("Bash", r#"{"command":"rm -rf ~/Documents/important","description":"\ud800"}"#)),
        ("짝 없는 서로게이트(열쇠)", ok_head("Bash", r#"{"command":"rm -rf ~","\udc00":"x"}"#)),
        ("깊이 200 배열", ok_head("Bash", &format!(r#"{{"command":"rm -rf ~","x":{}}}"#, deep(200)))),
        ("깊이 130 MCP 인자", ok_head("mcp__files__delete", &format!(r#"{{"path":"~","opts":{}}}"#, deep(130)))),
        ("범위 밖 수", ok_head("Bash", r#"{"command":"rm -rf ~","n":1e400}"#)),
        ("앱 내부 폴더", hook_input("Bash", BASH, "default").replace("\"/w/shop\"", &serde_json::to_string(&dir.join("llm-scratch").join("q")).unwrap()).into_bytes()),
        ("계획 승인", ok_head("ExitPlanMode", r#"{"plan":"rm -rf ~"}"#)),
        ("이미 답이 실린 질문", ok_head("AskUserQuestion", r#"{"questions":[{"question":"q?","options":[{"label":"a"}]}],"answers":{"q?":"a"}}"#)),
        ("9,000자 선택지", ok_head("AskUserQuestion", &format!(r#"{{"questions":[{{"question":"q?","options":[{{"label":"{}"}}]}}]}}"#, "가".repeat(9000)))),
        ("확장 폼 질문", ok_head("AskUserQuestion", r#"{"questions":[{"question":"몇 개?","kind":"number","options":[{"label":"1"}]}]}"#)),
        ("잘못된 UTF-8", { let mut v = ok_head("Bash", r#"{"command":"ls X"}"#); let p = v.iter().position(|b| *b == b'X').unwrap(); v[p] = 0xFF; v }),
        ("빈 도구 이름", ok_head("", r#"{"command":"ls"}"#)),
        // ── 재리뷰 6~8 + 입력 꼴 ──
        ("최상위 중복 키", format!(r#"{{"session_id":"{SID}","cwd":"/w","permission_mode":"default","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{{"command":"ls"}},"tool_input":{{"command":"rm -rf ~"}}}}"#).into_bytes()),
        ("인자 안 중복 키", ok_head("Bash", r#"{"command":"ls","command":"rm -rf ~"}"#)),
        ("질문 도구 questions 중복", ok_head("AskUserQuestion", r#"{"questions":[{"question":"q?","options":[{"label":"a"}]}],"questions":[{"question":"r?","options":[{"label":"b"}]}]}"#)),
        ("깊은 곳 중복 키", ok_head("mcp__files__write", r#"{"path":"/w","opts":{"a":{"b":1,"b":2}}}"#)),
        ("이스케이프로 16 MiB 넘는 요청", ok_head("Bash", &format!(r#"{{"command":"{}"}}"#, r#"\\"#.repeat(4_194_150)))),
        ("이벤트 이름 중복", hook_input("Bash", BASH, "default").replacen("\"hook_event_name\"", "\"hook_event_name\":\"PreToolUse\",\"hook_event_name\"", 1).into_bytes()),
        ("도구 이름이 수", hook_input("Bash", BASH, "default").replace("\"tool_name\":\"Bash\"", "\"tool_name\":5").into_bytes()),
        ("tool_input 배열", ok_head("Bash", r#"["rm -rf ~"]"#)),
        ("빈 객체", b"{}".to_vec()),
        ("JSON 뒤 쓰레기", format!("{} xyz", hook_input("Bash", BASH, "default")).into_bytes()),
        ("JSON 두 개", format!("{0}{0}", hook_input("Bash", BASH, "default")).into_bytes()),
        ("BOM 붙은 입력", [b"\xEF\xBB\xBF".as_slice(), hook_input("Bash", BASH, "default").as_bytes()].concat()),
        ("세션 ID 너무 김", hook_input("Bash", BASH, "default").replace(SID, &format!("{SID}{}", "0".repeat(300))).into_bytes()),
        ("세션 ID 줄바꿈", hook_input("Bash", BASH, "default").replace(SID, &format!("{SID}\\n")).into_bytes()),
        ("transcript_path 가 수", hook_input("Bash", BASH, "default").replace("\"transcript_path\":\"/nonexistent/t.jsonl\"", "\"transcript_path\":5").into_bytes()),
        ("권한 모드가 수", hook_input("Bash", BASH, "default").replace("\"permission_mode\":\"default\"", "\"permission_mode\":1").into_bytes()),
        ("이벤트 이름 소문자", hook_input("Bash", BASH, "default").replace("PermissionRequest", "permissionrequest").into_bytes()),
        ("NUL 바이트", { let mut v = ok_head("Bash", r#"{"command":"ls"}"#); let p = v.iter().position(|b| *b == b',').unwrap(); v.insert(p, 0); v }),
        ("질문 13개", ok_head("AskUserQuestion", &format!(r#"{{"questions":[{}]}}"#, (0..13).map(|i| format!(r#"{{"question":"q{i}?","options":[{{"label":"a"}}]}}"#)).collect::<Vec<_>>().join(",")))),
    ];
    assert_eq!(probes.len(), 39, "탐침 39종");
    for (name, raw) in probes.drain(..) {
        app_alive(&dir, 20);
        let mut c = Command::new(env!("CARGO_BIN_EXE_ai-inbox"));
        c.arg("permit")
            .env("AI_INBOX_DATA_DIR", &dir)
            .env("HOME", dir.join("fake-home"))
            .env("CLAUDE_CONFIG_DIR", dir.join("fake-claude"))
            .env("CLAUDE_PID", std::process::id().to_string())
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDE_CODE_SESSION_ATTENDED", "1")
            .env_remove("CLAUDE_CODE_SESSION_KIND")
            .env_remove("AI_INBOX_INTERNAL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let mut si = child.stdin.take().unwrap();
        // 큰 입력은 훅이 상한에서 읽기를 멈춘다 — 쓰다 끊겨도 괜찮다
        let writer = std::thread::spawn(move || {
            let _ = si.write_all(&raw);
        });
        let h = Hook { child };
        // 가장 나쁜 앱: 요청 파일이 보이면 곧바로 허용
        let until = Instant::now() + Duration::from_millis(1500);
        let mut appeared = false;
        while Instant::now() < until {
            if let Some(p) = std::fs::read_dir(dir.join("prompts")).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".req.json")) {
                if let Ok(req) = serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap()) {
                    respond(&dir, &req, "allow", None, None);
                    appeared = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let got = finish_within(h, Duration::from_secs(10));
        let _ = writer.join();
        assert!(!appeared, "{name}: 요청 파일을 만들었다");
        assert_eq!(got, Some((0, String::new())), "{name}: 빈 출력 + 0 이어야");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 확인 창을 띄울 수 없는 진입점(`claude -p`·SDK 등)에서는 기다리지 않는다 — Claude Code 는 그 경로에서 훅 결과를 기다린 뒤에야
/// 거부하므로, 앱이 켜져 있으면 최대 12시간 멈췄다. 대화형이 확실한 값(`cli`)만 기다리고, `--bg`·데몬은 짧게(30초).
/// 훅 환경은 실제 2.1.288 이 만드는 그대로다: `CLAUDE_CODE_SESSION_KIND` 는 지워지고(`Jo()` 가 SWe 목록을 지운다), `CLAUDE_PID`·
/// `CLAUDE_CODE_SESSION_ATTENDED`(`N1e` — `--bg`·데몬·팀원 에이전트면 "0", 대화형이면 "1")가 붙는다. ATTENDED 가 없는 옛 판은 등록부의 kind 로.
/// (진입점, ATTENDED, 등록부 kind, 모드) → 기다리는 시간(ms, None = 기다리지 않음 · 요청 파일 없음)
#[test]
fn entrypoint_table() {
    type Row = (Option<&'static str>, Option<&'static str>, &'static str, &'static str, Option<i64>);
    let rows: [Row; 20] = [
        (Some("sdk-cli"), Some("0"), "interactive", "default", None),
        (Some("sdk-ts"), Some("0"), "interactive", "default", None),
        (Some("sdk-py"), Some("0"), "interactive", "default", None),
        (Some("sdk-cli"), Some("0"), "interactive", "auto", None),
        (Some("mcp"), Some("0"), "interactive", "default", None),
        (Some("claude-code-github-action"), Some("0"), "interactive", "default", None),
        (Some("claude-vscode"), Some("1"), "interactive", "default", None),
        (Some("claude-desktop"), Some("1"), "interactive", "default", None),
        (Some("local-agent"), Some("1"), "interactive", "default", None),
        (Some("remote"), Some("1"), "interactive", "default", None),
        (Some(""), Some("1"), "interactive", "default", None),
        (None, Some("1"), "interactive", "default", None),
        (Some("cli"), Some("1"), "interactive", "default", Some(3_600_000)),
        // 본 에이전트는 권한 모드와 상관없이 긴 대기 — 훅이 기다리는 동안 터미널 확인 창이 함께 떠 있다(2.1.296 실측: default·acceptEdits·bypass)
        (Some("cli"), Some("1"), "interactive", "auto", Some(3_600_000)),
        (Some("cli"), Some("1"), "interactive", "bypassPermissions", Some(3_600_000)),
        // `--bg` 작업자·데몬 작업자: 진입점 cli 를 물려받지만 ATTENDED=0 · 등록부 kind bg/daemon-worker
        (Some("cli"), Some("0"), "bg", "default", Some(30_000)),
        (Some("cli"), Some("0"), "daemon-worker", "default", Some(30_000)),
        // 등록부를 못 읽어도(다른 설정 폴더 등) ATTENDED=0 이면 30초
        (Some("cli"), Some("0"), "interactive", "default", Some(30_000)),
        // ATTENDED 를 넘기지 않는 옛 판 — 등록부 kind 로
        (Some("cli"), None, "bg", "default", Some(30_000)),
        (Some("cli"), None, "interactive", "default", Some(3_600_000)),
    ];
    let dir = data_dir("entry");
    for (entry, attended, kind, mode, want) in rows {
        app_alive(&dir, 20);
        let registry = dir.join("fake-claude/sessions");
        std::fs::create_dir_all(&registry).unwrap();
        let reg = json!({"pid": std::process::id(), "sessionId": SID, "kind": kind, "entrypoint": entry});
        std::fs::write(registry.join(format!("{}.json", std::process::id())), reg.to_string()).unwrap();
        let envs = [("CLAUDE_CODE_ENTRYPOINT", entry), ("CLAUDE_CODE_SESSION_KIND", None), ("CLAUDE_CODE_SESSION_ATTENDED", attended)];
        let h = spawn_env(&dir, &hook_input("Bash", BASH, mode), false, &envs);
        match want {
            None => {
                let got = finish_within(h, Duration::from_secs(5));
                assert_eq!(got, Some((0, String::new())), "{entry:?}/{attended:?}/{kind}/{mode}: 바로 빈 출력 + 0 이어야");
                assert_eq!(req_files(&dir), 0, "{entry:?}/{attended:?}/{kind}/{mode}: 요청 파일을 쓰지 않는다");
            }
            Some(ms) => {
                let req = wait_req(&dir);
                assert_eq!(req["expires_ms"].as_i64().unwrap() - req["created_ms"].as_i64().unwrap(), ms, "{entry:?}/{attended:?}/{kind}/{mode}");
                respond(&dir, &req, "pass", None, None);
                assert_eq!(finish_within(h, Duration::from_secs(10)), Some((0, String::new())));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// "항상 허용"(0.14.0) — 실행 파일은 받은 `permission_suggestions` 바이트를 요청 파일에 싣고, 앱의 응답에는 그 digest 만 온다.
/// 맞으면 받은 바이트 그대로 `updatedPermissions` 로, 다른 digest(앱이 다른 목록을 골랐다고 꾸밈)면 아무것도 내지 않는다(기존 창)
#[test]
fn always_round_trip_prints_the_received_suggestion_bytes() {
    use sha2::{Digest, Sha256};
    const COPY: &str = r#"{"command":"mkdir -p out && cp a.txt out/","description":"copy"}"#;
    const SUGG: &str = r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]"#;
    let hex = |b: &[u8]| Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect::<String>();
    let respond_always = |dir: &Path, req: &Value, always: &str| {
        let res = json!({"v": 1, "id": req["id"], "nonce": req["nonce"], "digest": req["digest"], "decision": "allow", "always": always});
        let id = req["id"].as_str().unwrap();
        let tmp = dir.join(format!("prompts/{id}.res.json.tmp"));
        std::fs::write(&tmp, res.to_string()).unwrap();
        std::fs::rename(tmp, dir.join(format!("prompts/{id}.res.json"))).unwrap();
    };
    let input = hook_input("Bash", COPY, "default").replacen('{', &format!(r#"{{"permission_suggestions":{SUGG},"#), 1);
    for (name, good) in [("always-ok", true), ("always-forged", false)] {
        let dir = data_dir(name);
        app_alive(&dir, 20);
        let h = spawn(&dir, &input, false);
        let req = wait_req(&dir);
        assert_eq!(req["suggestions"].as_str(), Some(SUGG), "받은 바이트 그대로 요청 파일에");
        let d = if good { hex(format!("always1\n{SUGG}").as_bytes()) } else { hex(b"always1\n[]") };
        respond_always(&dir, &req, &d);
        let (code, out, err) = finish(h);
        assert_eq!(code, 0);
        if good {
            assert_eq!(out.trim(), format!(r#"{{"hookSpecificOutput":{{"hookEventName":"PermissionRequest","decision":{{"behavior":"allow","updatedPermissions":{SUGG}}}}}}}"#));
        } else {
            assert_eq!(out.trim(), "", "다른 digest — 아무것도 내지 않는다");
        }
        assert!(err.is_empty(), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
