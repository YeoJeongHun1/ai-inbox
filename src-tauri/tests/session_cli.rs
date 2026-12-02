//! `ai-inbox session …`(세션 스킬이 부르는 명령) — 실제 실행 파일로 끝에서 끝까지. 데이터 폴더·도구 설정 폴더는 모두 임시 폴더다.
//!
//! 못 박는 것: 내부 호출이면 아무것도 안 함 · DB 없으면 `no_data` · 목록에 경로·요청 글이 없음 · 정리 → 되돌리기 왕복 ·
//! 호출한 세션을 모르면 화면 옮기기를 거절 · 앱이 꺼져 있으면 `app_off` · 인자 오류는 종료 코드 2.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(name: &str) -> Env {
        let root = std::env::temp_dir().join(format!("aiinbox-scli-it-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["home", "claude/sessions", "codex", "data"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Env { root }
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ai-inbox"));
        c.args(args)
            .env("HOME", self.root.join("home"))
            .env("CLAUDE_CONFIG_DIR", self.root.join("claude"))
            .env("CODEX_HOME", self.root.join("codex"))
            .env("AI_INBOX_DATA_DIR", self.data())
            // 이 시험을 돌린 셸이 Claude Code·Codex 안이어도 그 세션으로 알아보지 않게
            .env_remove("CLAUDE_PID")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("AI_INBOX_INTERNAL");
        c
    }

    fn run(&self, args: &[&str]) -> (i32, Value) {
        let out = self.cmd(args).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().last().unwrap_or("").to_string();
        (out.status.code().unwrap_or(-1), serde_json::from_str(&line).unwrap_or(Value::Null))
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn iso(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn seed(db: &Path) {
    let c = rusqlite::Connection::open(db).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    for (id, name, ago_days) in [("sess-it-alpha0001", "alpha-02", 3), ("sess-it-alpha0002", "alpha-02", 2), ("sess-it-beta00001", "beta", 2)] {
        let at = iso(now - ago_days * 86_400_000);
        c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, '/private/work/secret-folder', ?2)", rusqlite::params![id, name]).unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, ended_at, read_at, origin)
             VALUES (?1, 'u1', 1, ?2, '비밀 요청 글', 'done', ?2, ?2, 'human')",
            rusqlite::params![id, at],
        )
        .unwrap();
    }
}

#[test]
fn internal_calls_do_nothing_and_missing_data_is_reported() {
    let e = Env::new("internal");
    let out = e.cmd(&["session", "tidy"]).env("AI_INBOX_INTERNAL", "1").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), r#"{"result":"internal"}"#);
    assert!(!e.data().join("spool").exists() && !e.data().join("inbox.db").exists(), "내부 호출은 아무것도 만들지 않는다");
    assert_eq!(e.run(&["session", "list"]).1["result"], "no_data");
    assert_eq!(e.run(&["session", "tidy"]).1["result"], "no_data");
    assert!(!e.data().join("inbox.db").exists(), "DB 가 없으면 새로 만들지 않는다");
    let (code, v) = e.run(&["session", "explode"]);
    assert_eq!((code, v["result"].as_str()), (2, Some("bad_args")));
    let (code, _) = e.run(&["session", "list", "--rm"]);
    assert_eq!(code, 2);
}

#[test]
fn list_tidy_undo_round_trip_without_paths_or_prompts() {
    let e = Env::new("roundtrip");
    // 앱이 만드는 것과 같은 DB(마이그레이션까지) — 빈 도구 폴더로 한 번 수집
    let out = e.cmd(&["ingest-once"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    seed(&e.data().join("inbox.db"));

    let (code, list) = e.run(&["session", "list"]);
    assert_eq!(code, 0);
    let text = list.to_string();
    assert!(!text.contains("secret-folder") && !text.contains("/private/") && !text.contains("비밀"), "경로·요청 글을 싣지 않는다: {text}");
    let groups = list["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    let alpha = groups.iter().find(|g| g["name"] == "alpha-02").unwrap();
    assert_eq!((alpha["ended"].as_i64(), alpha["pick"].as_str()), (Some(2), Some("sess-i")));
    assert!(list["me"].is_null(), "터미널에서 직접 부르면 호출 세션이 없다");

    let (_, dry) = e.run(&["session", "tidy", "--dry-run"]);
    assert_eq!((dry["archived"].as_i64(), dry["dry_run"].as_bool()), (Some(3), Some(true)));
    let (_, list2) = e.run(&["session", "list"]);
    assert_eq!(list2["groups"].as_array().unwrap().len(), 2, "마른 실행은 아무것도 바꾸지 않는다");

    let (_, tidy) = e.run(&["session", "tidy"]);
    assert_eq!(tidy["archived"], 3, "{tidy}");
    assert!(tidy["batch"].is_string());
    assert_eq!(e.run(&["session", "list"]).1["groups"].as_array().unwrap().len(), 0);

    let (_, undo) = e.run(&["session", "undo"]);
    assert_eq!(undo["restored"], 3, "{undo}");
    assert!(undo.get("ids").is_none(), "세션 ID 전체는 싣지 않는다");
    assert_eq!(e.run(&["session", "list"]).1["groups"].as_array().unwrap().len(), 2);
    assert_eq!(e.run(&["session", "undo"]).1["result"], "nothing");

    // 화면 옮기기: 호출한 세션을 모르면 거절, 알려 줘도 앱이 꺼져 있으면 app_off(명령 스풀을 남기지 않는다)
    assert_eq!(e.run(&["session", "focus", "--to", "beta"]).1["result"], "no_caller");
    let (_, f) = e.run(&["session", "focus", "--to", "beta", "--from", "sess-it-alpha0002"]);
    assert_eq!((f["result"].as_str(), f["name"].as_str()), (Some("app_off"), Some("beta")));
    let left = std::fs::read_dir(e.data().join("spool").join("cmd")).map(|r| r.count()).unwrap_or(0);
    assert_eq!(left, 0);
    // 이름 해석(진단)
    let (_, r) = e.run(&["session", "resolve", "알파 영이"]);
    assert_eq!((r["result"].as_str(), r["name"].as_str()), (Some("confirm"), Some("alpha-02")));
    let (_, r) = e.run(&["session", "resolve", "alpha 2"]);
    assert_eq!(r["result"], "ok");
}

#[test]
fn a_reply_only_phone_cannot_tidy_or_undo_through_the_skill() {
    // 폰 답("세션 정리")으로 그 세션의 AI 가 부른 tidy·undo — 그 폰에 기록 관리가 없으면 not_allowed(아무것도 바꾸지 않는다)
    let e = Env::new("phoneperm");
    let out = e.cmd(&["ingest-once"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let db = e.data().join("inbox.db");
    seed(&db);
    let caller = "sess-it-beta00001";
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        c.execute(
            "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_manage, created_at) VALUES ('pid-it-reply', '폰', 'ab', 1, 0, ?1)",
            rusqlite::params![iso(now)],
        )
        .unwrap();
        c.execute(
            "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device, delivered_at)
             VALUES ('rid-it-00001', ?1, 'text', '세션 정리', ?2, 'delivered', 'pid-it-reply', ?2)",
            rusqlite::params![caller, iso(now - 60_000)],
        )
        .unwrap();
    }
    let as_caller = |args: &[&str]| {
        let out = e.cmd(args).env("CODEX_THREAD_ID", caller).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        serde_json::from_str::<Value>(text.lines().last().unwrap_or("")).unwrap_or(Value::Null)
    };
    let denied = as_caller(&["session", "tidy"]);
    assert_eq!((denied["result"].as_str(), denied["why"].as_str()), (Some("not_allowed"), Some("unverified_caller")), "{denied}");
    assert_eq!(as_caller(&["session", "undo"])["result"], "not_allowed");
    // [위조 재현] 환경변수로 폰 답이 없는 다른 세션을 호출 세션으로 대도 — 등록부로 확인하지 못한 호출 세션은 믿지 않는다
    let spoof = |vars: &[(&str, String)]| {
        let mut cmd = e.cmd(&["session", "tidy"]);
        for (k, v) in vars {
            cmd.env(k, v);
        }
        let text = String::from_utf8_lossy(&cmd.output().unwrap().stdout).to_string();
        serde_json::from_str::<Value>(text.lines().last().unwrap_or("")).unwrap_or(Value::Null)
    };
    assert_eq!(spoof(&[("CODEX_THREAD_ID", "sess-it-alpha0001".to_string())])["result"], "not_allowed");
    // 살아 있는 아무 PID(이 시험 프로세스)를 CLAUDE_PID 로, 다른 세션 ID 를 CLAUDE_CODE_SESSION_ID 로
    assert_eq!(
        spoof(&[("CLAUDE_PID", std::process::id().to_string()), ("CLAUDE_CODE_SESSION_ID", "sess-it-alpha0001".to_string())])["result"],
        "not_allowed"
    );
    // 터미널에서 직접 불러도(호출 세션 없음) 어느 세션엔가 권한 없는 폰의 작업이 있으면 막는다
    assert_eq!(e.run(&["session", "tidy"]).1["result"], "not_allowed");
    // 미리보기는 쓰지 않으므로 그대로
    assert_eq!(as_caller(&["session", "tidy", "--dry-run"])["dry_run"], true);
    assert_eq!(e.run(&["session", "list"]).1["groups"].as_array().unwrap().len(), 2, "아무것도 보관하지 않았다");
    // 그 폰에 기록 관리를 허용하면 된다 · 터미널에서 직접 부르면(호출 세션 없음) 예전 그대로
    rusqlite::Connection::open(&db).unwrap().execute("UPDATE relay_device SET can_manage = 1 WHERE pid = 'pid-it-reply'", []).unwrap();
    assert_eq!(as_caller(&["session", "tidy"])["archived"], 3);
    assert_eq!(e.run(&["session", "undo"]).1["restored"], 3);
}
