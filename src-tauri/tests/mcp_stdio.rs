//! `ai-inbox mcp`(이미지 위임 MCP 서버) — 실제 실행 파일을 stdio 로 끝에서 끝까지. 이 시험 프로세스가 "Claude Code"(부모)이고,
//! 앱은 시험 안에서 파일로 흉내 낸다(요청 파일 → 상태 파일 · 결과 claim 규약). 데이터·설정 폴더는 모두 임시 폴더, 모델·Codex 는 부르지 않는다.
//!
//! 못 박는 것: 도구 목록 · 앱이 꺼져 있으면 요청 파일 없이 거절 · 등록부로 찾은 호출 세션이 요청에 실림(모델 인자 아님) ·
//! 앱이 끝낸 결과를 도구가 돌려주고 claim 을 `tool` 로 잡음 · 내부 호출(`AI_INBOX_INTERNAL=1`)이면 도구 없음.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const SID: &str = "sess-it-img00001";

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(name: &str) -> Env {
        let root = std::env::temp_dir().join(format!("aiinbox-mcp-it-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["home", "claude/sessions", "codex", "data/prompts"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        // 이 시험 프로세스를 Claude Code 세션으로 — 등록부(시작 시각 없음 = PID 만으로)
        let me = std::process::id();
        std::fs::write(root.join(format!("claude/sessions/{me}.json")), json!({"pid": me, "sessionId": SID, "cwd": "/tmp/work"}).to_string()).unwrap();
        Env { root }
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn jobs(&self) -> PathBuf {
        self.data().join("image-jobs")
    }

    /// 앱 박동(3초마다 쓰는 파일) 흉내
    fn beat(&self) {
        let b = json!({"pid": std::process::id(), "at_ms": chrono::Utc::now().timestamp_millis(), "away": false, "wait_manual_s": 43200, "wait_other_s": 30});
        std::fs::write(self.data().join("prompts/app.json"), b.to_string()).unwrap();
    }

    fn spawn(&self, internal: bool) -> Server {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ai-inbox"));
        c.arg("mcp")
            .env("HOME", self.root.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.root.join("claude"))
            .env("CODEX_HOME", self.root.join("codex"))
            .env("AI_INBOX_DATA_DIR", self.data())
            .env("CLAUDE_PID", std::process::id().to_string())
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("AI_INBOX_INTERNAL")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if internal {
            c.env("AI_INBOX_INTERNAL", "1");
        }
        let mut child = c.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        Server { child, stdin, rx }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Server {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
}

impl Server {
    fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn reply(&self, id: i64, wait: Duration) -> Value {
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if let Ok(v) = self.rx.recv_timeout(Duration::from_millis(100)) {
                if v["id"] == json!(id) {
                    return v;
                }
            }
        }
        panic!("응답 {id} 이 오지 않음");
    }

    fn init(&mut self) {
        self.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}));
        assert_eq!(self.reply(1, Duration::from_secs(10))["result"]["serverInfo"]["name"], "conoti-ai");
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn tool_body(v: &Value) -> Value {
    serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn req_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".req.json")).collect()).unwrap_or_default()
}

#[test]
fn lists_tools_and_refuses_when_app_is_off() {
    let e = Env::new("off");
    let mut s = e.spawn(false);
    s.init();
    s.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let names: Vec<String> = s.reply(2, Duration::from_secs(5))["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, vec!["delegate_image", "image_status"]);
    // 박동 없음 = 앱 꺼짐
    s.send(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"delegate_image","arguments":{"prompt":"고양이"}}}));
    let r = s.reply(3, Duration::from_secs(5));
    assert_eq!(r["result"]["isError"], true);
    assert!(tool_body(&r)["error"].as_str().unwrap().contains("꺼져"));
    assert!(req_files(&e.jobs()).is_empty());
}

#[test]
fn delegate_round_trip_with_fake_app_files() {
    let e = Env::new("round");
    e.beat();
    let mut s = e.spawn(false);
    s.init();
    s.send(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"delegate_image","arguments":{"prompt":"오크색 노트북 일러스트","out_name":"hero","wait_sec":30}}}));
    // 앱 흉내: 요청 파일을 거둬 상태 파일(끝남)로
    let until = Instant::now() + Duration::from_secs(10);
    let (id, req) = loop {
        assert!(Instant::now() < until, "요청 파일이 생기지 않음");
        e.beat();
        if let Some(p) = req_files(&e.jobs()).first() {
            let v: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
            std::fs::remove_file(p).unwrap();
            break (v["id"].as_str().unwrap().to_string(), v);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(req["session_id"], SID, "호출 세션은 부모 등록부로");
    assert_eq!(req["prompt"], "오크색 노트북 일러스트");
    assert_eq!((req["size"].as_str(), req["out_name"].as_str()), (Some("auto"), Some("hero")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(e.jobs()).unwrap().permissions().mode() & 0o777, 0o700);
    }
    let file = format!("{}/attachments/images/{id}/hero.png", e.data().display());
    let job = json!({"v":1,"id":id,"session_id":SID,"prompt":"오크색 노트북 일러스트","size":"auto","out_name":"hero","state":"done",
        "created_ms":0,"finished_ms":1,"files":[file],"notify":""});
    std::fs::write(e.jobs().join(format!("{id}.json")), job.to_string()).unwrap();
    let r = s.reply(7, Duration::from_secs(10));
    assert_eq!(r["result"]["isError"], false);
    let b = tool_body(&r);
    assert_eq!((b["id"].as_str(), b["state"].as_str()), (Some(id.as_str()), Some("done")));
    assert_eq!(b["files"][0], file);
    assert_eq!(std::fs::read_to_string(e.jobs().join(format!("{id}.claim"))).unwrap(), "tool", "도구가 결과를 가져갔다고 남긴다");
    // 같은 세션은 상태를 본다
    s.send(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"image_status","arguments":{"id":id}}}));
    assert_eq!(tool_body(&s.reply(8, Duration::from_secs(5)))["state"], "done");
}

#[test]
fn internal_calls_expose_no_tools() {
    let e = Env::new("internal");
    let mut s = e.spawn(true);
    s.init();
    s.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(s.reply(2, Duration::from_secs(5))["result"]["tools"], json!([]));
}

// ── 작업 위임(0.13.0) ──

impl Server {
    fn init_as(&mut self, client: &str) {
        self.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":client,"version":"0"}}}));
        let r = self.reply(1, Duration::from_secs(10));
        assert_eq!(r["result"]["serverInfo"]["name"], "conoti-ai");
        let ins = r["result"]["instructions"].as_str().unwrap();
        assert_eq!(ins.contains("delegate_image"), client != "codex-mcp-client", "Codex 에는 이미지 안내 대신 작업 위임 안내");
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    }

    fn tool_names(&mut self, id: i64) -> Vec<String> {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/list"}));
        self.reply(id, Duration::from_secs(5))["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    }
}

fn delegate_dir(e: &Env) -> PathBuf {
    e.data().join("delegate-jobs")
}

fn turn_on(e: &Env, flag: &str) {
    std::fs::create_dir_all(delegate_dir(e)).unwrap();
    std::fs::write(delegate_dir(e).join(flag), "1\n").unwrap();
}

/// 꺼진 사용자는 예전 목록 그대로 · 켜면 그 방향의 도구가 붙는다 · Codex 클라이언트에는 이미지 도구가 없다
#[test]
fn task_tools_appear_only_for_enabled_directions() {
    let e = Env::new("task-list");
    let mut s = e.spawn(false);
    s.init_as("claude-code");
    assert_eq!(s.tool_names(2), vec!["delegate_image", "image_status"]);
    turn_on(&e, "on-claude");
    assert_eq!(s.tool_names(3), vec!["delegate_image", "image_status", "delegate_task", "task_status", "recommend_delegate"]);
    let mut x = e.spawn(false);
    x.init_as("codex-mcp-client");
    assert!(x.tool_names(2).is_empty(), "Codex → Claude 가 꺼져 있다");
    turn_on(&e, "on-codex");
    assert_eq!(x.tool_names(3), vec!["delegate_task", "task_status", "recommend_delegate"]);
    let mut i = e.spawn(true);
    i.init_as("codex-mcp-client");
    assert!(i.tool_names(2).is_empty(), "위임받은 실행(내부 호출)은 다시 위임할 도구가 없다");
}

/// Claude Code 세션의 요청은 등록부로 찾은 세션이 실린다 · 앱이 끝낸 결과를 도구가 가져간다
#[test]
fn claude_task_round_trip_with_fake_app_files() {
    let e = Env::new("task-round");
    turn_on(&e, "on-claude");
    e.beat();
    let mut s = e.spawn(false);
    s.init_as("claude-code");
    s.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delegate_task","arguments":{"task":"이 글을 세 줄로 요약","kind":"summary","context":"긴 글","wait_sec":20}}}));
    let dir = delegate_dir(&e);
    let until = Instant::now() + Duration::from_secs(10);
    let req = loop {
        if let Some(p) = req_files(&dir).into_iter().next() {
            break p;
        }
        assert!(Instant::now() < until, "요청 파일이 생기지 않음");
        std::thread::sleep(Duration::from_millis(50));
    };
    let r: Value = serde_json::from_slice(&std::fs::read(&req).unwrap()).unwrap();
    assert_eq!((r["from"].as_str(), r["session_id"].as_str(), r["scope"].as_str()), (Some("claude"), Some(SID), Some("text")), "{r}");
    assert_eq!(r["owner"].as_str().unwrap().len(), 16);
    let id = r["id"].as_str().unwrap().to_string();
    // 앱 흉내: 요청을 거두고 끝난 상태 파일을 쓴다
    std::fs::remove_file(&req).unwrap();
    let job = json!({"v":1,"id":id,"from":"claude","to":"codex","session_id":SID,"kind":"summary","scope":"text","task":"x","effort":"medium","limit_min":10,
        "owner":r["owner"],"state":"done","created_ms":0,"result":"/d/attachments/delegate/r.md"});
    std::fs::write(dir.join(format!("{id}.json")), job.to_string()).unwrap();
    let v = s.reply(2, Duration::from_secs(15));
    let b = tool_body(&v);
    assert_eq!((b["state"].as_str(), b["result"].as_str()), (Some("done"), Some("/d/attachments/delegate/r.md")), "{b}");
    assert_eq!(std::fs::read_to_string(dir.join(format!("{id}.claim"))).unwrap(), "tool");
}

/// `task_status{wait_sec}`(롱폴링) — 실행 파일 그대로: 바뀌기 전에는 답하지 않고, 상태 파일이 바뀌는 즉시 답한다 · 생략하면 바로 · 끝나면 claim 을 잡는다
#[test]
fn task_status_long_poll_over_stdio() {
    let e = Env::new("task-longpoll");
    turn_on(&e, "on-claude");
    e.beat();
    let mut s = e.spawn(false);
    s.init_as("claude-code");
    let tools = {
        s.send(json!({"jsonrpc":"2.0","id":9,"method":"tools/list"}));
        s.reply(9, Duration::from_secs(5))["result"]["tools"].clone()
    };
    let st = tools.as_array().unwrap().iter().find(|t| t["name"] == "task_status").unwrap();
    assert_eq!(st["inputSchema"]["properties"]["wait_sec"]["maximum"], json!(110), "Claude Code 의 120초 백그라운드 전환 안");
    assert_eq!(st["inputSchema"]["required"], json!(["id"]));
    s.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delegate_task","arguments":{"task":"이 계획을 검토해 줘","kind":"review","wait_sec":0}}}));
    let dir = delegate_dir(&e);
    let until = Instant::now() + Duration::from_secs(10);
    let req = loop {
        if let Some(p) = req_files(&dir).into_iter().next() {
            break p;
        }
        assert!(Instant::now() < until, "요청 파일이 생기지 않음");
        std::thread::sleep(Duration::from_millis(50));
    };
    let r: Value = serde_json::from_slice(&std::fs::read(&req).unwrap()).unwrap();
    let id = r["id"].as_str().unwrap().to_string();
    std::fs::remove_file(&req).unwrap();
    let write = |state: &str| {
        let job = json!({"v":1,"id":id,"from":"claude","to":"codex","session_id":SID,"kind":"review","scope":"text","task":"x","effort":"medium","limit_min":10,
            "owner":r["owner"],"state":state,"created_ms":0,"result": if state == "done" { json!("/d/attachments/delegate/r.md") } else { json!(null) }});
        let tmp = dir.join(format!("{id}.json.tmp"));
        std::fs::write(&tmp, job.to_string()).unwrap();
        std::fs::rename(&tmp, dir.join(format!("{id}.json"))).unwrap();
    };
    write("pending");
    assert_eq!(tool_body(&s.reply(2, Duration::from_secs(15)))["state"], "pending");
    // 생략 = 예전 그대로 바로
    let t = Instant::now();
    s.send(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"task_status","arguments":{"id":id}}}));
    assert_eq!(tool_body(&s.reply(3, Duration::from_secs(5)))["state"], "pending");
    assert!(t.elapsed() < Duration::from_secs(2));
    // 기다림: 바뀌기 전에는 답이 없다 → 실행으로 바뀌면 곧바로
    e.beat();
    s.send(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"task_status","arguments":{"id":id,"wait_sec":30}}}));
    let quiet = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < quiet {
        if let Ok(v) = s.rx.recv_timeout(Duration::from_millis(100)) {
            assert_ne!(v["id"], json!(4), "상태가 그대로인데 답함: {v}");
        }
    }
    let t = Instant::now();
    write("running");
    let b = tool_body(&s.reply(4, Duration::from_secs(5)));
    assert_eq!(b["state"], "running", "{b}");
    assert!(t.elapsed() < Duration::from_secs(3));
    // 끝남 → 결과 · 도구가 claim 을 잡는다
    e.beat();
    s.send(json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"task_status","arguments":{"id":id,"wait_sec":30}}}));
    std::thread::sleep(Duration::from_millis(600));
    write("done");
    let b = tool_body(&s.reply(5, Duration::from_secs(5)));
    assert_eq!((b["state"].as_str(), b["result"].as_str()), (Some("done"), Some("/d/attachments/delegate/r.md")), "{b}");
    assert_eq!(std::fs::read_to_string(dir.join(format!("{id}.claim"))).unwrap(), "tool");
}

/// Codex 라고 밝힌 클라이언트라도 부모가 Codex 가 아니면(여기서는 시험 프로세스) 받지 않는다 — 이름만으로 Codex 를 흉내 낼 수 없다
#[test]
fn codex_client_name_alone_is_not_enough() {
    let e = Env::new("task-fakecodex");
    turn_on(&e, "on-codex");
    e.beat();
    let mut s = e.spawn(false);
    s.init_as("codex-mcp-client");
    s.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delegate_task","arguments":{"task":"요약","wait_sec":0}}}));
    let v = s.reply(2, Duration::from_secs(10));
    if cfg!(unix) {
        assert_eq!(v["result"]["isError"], true);
        assert!(tool_body(&v)["error"].as_str().unwrap().contains("Codex 를 확인하지 못했습니다"), "{v}");
        assert!(req_files(&delegate_dir(&e)).is_empty());
    }
    // 이미지 도구는 Codex 클라이언트에게 없다
    s.send(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"delegate_image","arguments":{"prompt":"고양이"}}}));
    assert!(tool_body(&s.reply(3, Duration::from_secs(5)))["error"].as_str().unwrap().contains("Codex 세션에서는"));
}
