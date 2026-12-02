//! 작업 위임 결과 알림(Codex 요청자)의 기록 대조 — 실제 실행 파일(`ai-inbox ingest-once`)로 수집기 갈고리가 앱 데이터 폴더의 묶음·받음까지 가는지.
//! 데이터 폴더·Codex 기록 폴더·HOME 은 모두 임시 폴더이고 Codex 기록은 실측 칸 이름의 지어낸 값이다(실제 Codex·구독·네트워크 없음).
//!
//! 못 박는 것: 여섯 조건이 맞는 `delegate_task` 끝 줄 → `<id>.bind.json`(스레드·originator) · 감사 기록에 경로·글 없음 ·
//! 앱을 다시 켠 뒤(새 프로세스) 이어 읽은 사용자 말에 작업 위임 머리말과 `#<id>` 가 있으면 `seen` · 작업 폴더가 다르면 묶지 않음.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

const THREAD: &str = "019a3333-0000-7000-8000-0000000000f1";
const OTHER: &str = "019a3333-0000-7000-8000-0000000000f2";
/// 앱이 넣는 작업 위임 결과 머리말(`conoti::TASK_HEADER`) — 이 문구가 바뀌면 이미 기록에 남은 알림을 못 알아본다
const TASK_HEADER: &str = "Conoti AI 작업 위임 결과 (이 세션이 작업 위임 도구로 낸 요청의 결과 — 앱이 자동 전달, 사용자가 친 말 아님)";

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(name: &str) -> Env {
        let root = std::env::temp_dir().join(format!("aiinbox-cxn-it-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["home", "claude/projects", "codex/sessions/2026/10/12", "data/delegate-jobs", "proj"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Env { root }
    }

    fn jobs(&self) -> PathBuf {
        self.root.join("data/delegate-jobs")
    }

    fn rollout(&self, thread: &str) -> PathBuf {
        self.root.join(format!("codex/sessions/2026/10/12/rollout-2026-10-12T00-00-00-{thread}.jsonl"))
    }

    fn ingest(&self) {
        let out = Command::new(env!("CARGO_BIN_EXE_ai-inbox"))
            .arg("ingest-once")
            .env("HOME", self.root.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.root.join("claude"))
            .env("CODEX_HOME", self.root.join("codex"))
            .env("AI_INBOX_DATA_DIR", self.root.join("data"))
            .env_remove("CLAUDE_PID")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("AI_INBOX_INTERNAL")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    fn job(&self, id: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.jobs().join(format!("{id}.json"))).unwrap()).unwrap()
    }

    fn set_job(&self, v: &Value) {
        std::fs::write(self.jobs().join(format!("{}.json", v["id"].as_str().unwrap())), v.to_string()).unwrap();
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 앱이 거둔 Codex 요청의 상태 파일(필요한 칸만 — 나머지는 기본값)
fn job(id: &str, cwd: &str, req_at: i64) -> Value {
    json!({
        "v": 1, "id": id, "from": "codex", "to": "claude", "session_id": "", "session_name": "Codex 세션(확인 안 됨) · proj", "verified": false,
        "folder": "proj", "kind": "review", "scope": "text", "task": "원 요청 글", "effort": "medium", "limit_min": 10, "owner": "00112233445566ff",
        "state": "pending", "created_ms": req_at + 300, "req_at": req_at, "cwd": cwd
    })
}

fn lines(thread: &str, cwd: &str, id: &str, end: i64) -> Vec<String> {
    let text = json!({"id": id, "state": "pending", "to": "claude", "kind": "review", "scope": "text"}).to_string();
    vec![
        json!({"timestamp": "2026-10-12T00:00:00.000Z", "type": "session_meta", "payload": {"id": thread, "cwd": cwd, "originator": "codex-tui", "cli_version": "0.160.0", "source": "cli", "thread_source": "user", "model_provider": "openai"}}).to_string(),
        json!({"timestamp": "2026-10-12T00:00:01.000Z", "type": "turn_context", "payload": {"turn_id": "t1", "cwd": cwd, "model": "gpt-fake", "effort": "medium"}}).to_string(),
        json!({"timestamp": "2026-10-12T00:00:01.100Z", "type": "event_msg", "payload": {"type": "task_started", "turn_id": "t1"}}).to_string(),
        json!({"timestamp": "2026-10-12T00:00:01.200Z", "type": "event_msg", "payload": {"type": "item_completed", "thread_id": thread, "turn_id": "t1", "completed_at_ms": end - 42_000, "item": {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "Claude 에 검토 맡겨 줘"}]}}}).to_string(),
        json!({"timestamp": "2026-10-12T00:00:43.000Z", "type": "event_msg", "payload": {"type": "item_completed", "thread_id": thread, "turn_id": "t1", "completed_at_ms": end,
            "item": {"type": "McpToolCall", "id": "exec-1", "server": "conoti-ai", "tool": "delegate_task", "arguments": {"task": "지어낸 요청"}, "status": "completed",
                     "result": {"content": [{"type": "text", "text": text}], "isError": false}, "duration": {"secs": 41, "nanos": 500_000_000}}}}).to_string(),
        json!({"timestamp": "2026-10-12T00:00:44.000Z", "type": "event_msg", "payload": {"type": "task_complete", "turn_id": "t1", "last_agent_message": "맡겼습니다"}}).to_string(),
    ]
}

#[test]
fn ingest_once_binds_the_requesting_thread_and_sees_the_notice() {
    let e = Env::new("bind");
    let cwd = e.root.join("proj").to_string_lossy().to_string();
    let t = now();
    let (id, wrong) = ("00000000002a0001", "00000000002a0002");
    e.set_job(&job(id, &cwd, t - 45_000));
    // 작업 폴더가 다른 요청 — 묶지 않는다
    e.set_job(&job(wrong, "/w/elsewhere", t - 45_000));
    std::fs::write(e.rollout(THREAD), lines(THREAD, &cwd, id, t - 4_000).join("\n") + "\n").unwrap();
    std::fs::write(e.rollout(OTHER), lines(OTHER, &cwd, wrong, t - 4_000).join("\n") + "\n").unwrap();
    e.ingest();
    let bind: Value = serde_json::from_slice(&std::fs::read(e.jobs().join(format!("{id}.bind.json"))).expect("묶음 파일")).unwrap();
    assert_eq!((bind["state"].as_str(), bind["thread"].as_str(), bind["originator"].as_str(), bind["how"].as_str()), (Some("bound"), Some(THREAD), Some("codex-tui"), Some("rollout")));
    assert!(!e.jobs().join(format!("{wrong}.bind.json")).exists(), "작업 폴더가 다르면 묶지 않는다");
    let audit = std::fs::read_to_string(e.jobs().join("audit.jsonl")).unwrap();
    assert!(audit.contains("\"ev\":\"bind\"") && audit.contains("\"why\":\"cwd\""), "{audit}");
    assert!(!audit.contains(&cwd) && !audit.contains("elsewhere") && !audit.contains("원 요청"), "감사 기록에 경로·글 없음");
    // 앱이 결과 알림을 넣었고(전달됨) Codex 가 그 글로 턴을 시작했다 — 앱을 다시 켠 뒤(새 프로세스) 이어 읽기
    let mut j = e.job(id);
    j["state"] = json!("done");
    j["notify"] = json!("delivered");
    j["sent_ms"] = json!(t);
    e.set_job(&j);
    let notice = format!("{TASK_HEADER}\n\n작업 위임 #{id} 완료(Claude · 긴 검토)\n결과 파일:\n- /x/result.md");
    let more = [
        json!({"timestamp": "2026-10-12T00:01:00.000Z", "type": "event_msg", "payload": {"type": "task_started", "turn_id": "t2"}}).to_string(),
        json!({"timestamp": "2026-10-12T00:01:00.100Z", "type": "event_msg", "payload": {"type": "item_completed", "thread_id": THREAD, "turn_id": "t2", "completed_at_ms": t, "item": {"type": "UserMessage", "id": "u2", "content": [{"type": "text", "text": notice}]}}}).to_string(),
    ];
    let mut f = std::fs::OpenOptions::new().append(true).open(e.rollout(THREAD)).unwrap();
    f.write_all((more.join("\n") + "\n").as_bytes()).unwrap();
    drop(f);
    // 다른 대화에 같은 글이 들어와도 받았다고 보지 않는다
    let mut g = std::fs::OpenOptions::new().append(true).open(e.rollout(OTHER)).unwrap();
    g.write_all((more.join("\n").replace(THREAD, OTHER).replace(id, wrong) + "\n").as_bytes()).unwrap();
    drop(g);
    let mut w = e.job(wrong);
    w["notify"] = json!("delivered");
    e.set_job(&w);
    e.ingest();
    assert_eq!(e.job(id)["notify"], "seen");
    assert_eq!(e.job(wrong)["notify"], "delivered", "묶이지 않은 요청은 그대로");
}
