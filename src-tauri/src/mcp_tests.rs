//! MCP 서버(도구 목록·요청·기다림·소유 확인)와 등록·스킬. 앱 쪽은 같은 프로세스의 스레드가 `image_job` 함수로 흉내 낸다.
//! 실제 `claude`·Codex·모델은 부르지 않는다(등록은 가짜 CLI — 실제 CLI 왕복은 `--ignored` 시험 하나, 격리 설정 폴더).

use super::*;
use crate::image_job;
use std::sync::atomic::AtomicBool;

const SID: &str = "sess-mcp-0000001";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ctx(dir: &Path) -> Ctx {
    Ctx { dir: dir.to_path_buf(), caller: Some((SID.into(), true)), app_alive: true }
}

fn body(v: &Value) -> Value {
    serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn db(p: &Path) -> rusqlite::Connection {
    let c = crate::db::open(p).unwrap();
    crate::db::migrate(&c).unwrap();
    c
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[test]
fn protocol_lists_two_tools_and_hides_them_for_internal_calls() {
    let init = handle_simple(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}), false).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert_eq!(init["result"]["serverInfo"]["name"], SERVER);
    let list = handle_simple(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), false).unwrap();
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["delegate_image", "image_status"]);
    let schema = &list["result"]["tools"][0]["inputSchema"];
    assert_eq!(schema["required"], json!(["prompt"]));
    assert_eq!(schema["properties"]["size"]["enum"], json!(image_job::SIZES));
    const { assert!(WAIT_DEFAULT < 120, "Claude Code 의 120초 백그라운드 전환보다 짧게") };
    assert!(schema["properties"]["wait_sec"]["description"].as_str().unwrap().contains("기본 110"));
    // 항상 허용: 도구에는 그 모드를 켜거나 우회하는 인자가 없다(인자는 넷뿐 · 다른 칸 거절) — 설명에는 허용 창 없이 진행될 수 있음을 적는다
    let keys: Vec<&str> = schema["properties"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 4, "{keys:?}");
    assert!(["prompt", "size", "out_name", "wait_sec"].iter().all(|k| keys.contains(k)));
    assert_eq!(schema["additionalProperties"], json!(false));
    let desc = list["result"]["tools"][0]["description"].as_str().unwrap();
    assert!(desc.contains("항상 허용") && desc.contains("켜거나 우회하는 인자가 없다"), "{desc}");
    assert!(INSTRUCTIONS.contains("항상 허용") && INSTRUCTIONS.contains("켜거나 바꿀 수 없습니다"));
    assert!(SKILL_MD.contains("항상 허용") && SKILL_MD.contains("켤 수 없다"));
    let internal = handle_simple(&json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}), true).unwrap();
    assert_eq!(internal["result"]["tools"], json!([]));
    assert!(handle_simple(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{}}), false).is_none(), "도구 호출은 스레드가 따로");
    assert_eq!(handle_simple(&json!({"jsonrpc":"2.0","id":5,"method":"resources/list"}), false).unwrap()["error"]["code"], -32601);
    assert!(handle_simple(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), false).is_none());
}

#[test]
fn delegate_refuses_before_writing_anything() {
    let dir = tmp("refuse");
    let no = AtomicBool::new(false);
    let call = |c: &Ctx, a: Value| body(&delegate(c, &a, &no))["error"].as_str().unwrap_or("").to_string();
    assert!(call(&ctx(&dir), json!({"prompt": ""})).contains("비어"));
    assert!(call(&ctx(&dir), json!({"prompt": "그림", "size": "9x9"})).contains("크기"));
    assert!(call(&ctx(&dir), json!({"prompt": "그림", "out_name": "../evil"})).contains("파일 이름"));
    assert!(call(&ctx(&dir), json!({"prompt": concat!("토큰 gh", "p_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123 을 그림에")})).contains("비밀"));
    assert!(call(&Ctx { caller: None, ..ctx(&dir) }, json!({"prompt": "그림"})).contains("세션을 확인하지"));
    assert!(call(&Ctx { app_alive: false, ..ctx(&dir) }, json!({"prompt": "그림"})).contains("꺼져"));
    image_job::set_enabled_in(&dir, false).unwrap();
    assert!(call(&ctx(&dir), json!({"prompt": "그림"})).contains("꺼 두었습니다"));
    image_job::set_enabled_in(&dir, true).unwrap();
    let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(left.iter().all(|n| !n.ends_with(".req.json")), "{left:?}");
}

/// 앱 흉내: 요청을 거두고(허용 결정은 `decide`) 실행 대신 결과를 써 넣는다
fn fake_app(dir: PathBuf, approve: bool, until: Instant) -> std::thread::JoinHandle<Vec<String>> {
    std::thread::spawn(move || {
        let mut seen = Vec::new();
        while Instant::now() < until {
            let t = now();
            for j in image_job::drain(&dir, t, &|_s: &str| Some(image_job::SessionInfo { name: "디자인".into(), codex: false })) {
                seen.push(j.id.clone());
                image_job::decide(&dir, &j.id, approve, t, Ok(())).unwrap();
                if approve {
                    image_job::update(&dir, &j.id, |x| {
                        x.state = "done".into();
                        x.files = vec![format!("/data/attachments/images/{}/hero.png", x.id)];
                        x.finished_ms = Some(now());
                        true
                    });
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        seen
    })
}

#[test]
fn delegate_waits_and_returns_files_when_done_and_claims_delivery() {
    let dir = tmp("sync");
    let app = fake_app(dir.clone(), true, Instant::now() + Duration::from_secs(5));
    let no = AtomicBool::new(false);
    let r = delegate(&ctx(&dir), &json!({"prompt": "오크색 노트북 일러스트", "out_name": "hero", "wait_sec": 20}), &no);
    assert_eq!(r["isError"], false);
    let b = body(&r);
    assert_eq!(b["state"], "done");
    let id = b["id"].as_str().unwrap().to_string();
    assert_eq!(b["files"][0], format!("/data/attachments/images/{id}/hero.png"));
    assert!(b.get("note").is_none(), "도구가 결과를 가져갔다 — 세션에 따로 넣지 않는다");
    assert_eq!(image_job::claimed_by(&dir, &id).as_deref(), Some("tool"));
    assert_eq!(app.join().unwrap(), vec![id.clone()]);
    let j = image_job::read_job(&dir, &id).unwrap();
    assert_eq!((j.session_id.as_str(), j.verified, j.prompt.as_str()), (SID, true, "오크색 노트북 일러스트"));
    // 앱의 결과 넘기기는 도구가 가져간 것을 대기열에 넣지 않는다
    let c = db(&dir.join("x.db"));
    let p = image_job::pump(&dir, &c, now() + image_job::CLAIM_GRACE_MS + 1);
    assert_eq!(p[0].notify, "tool");
    assert_eq!(c.query_row("SELECT COUNT(*) FROM conoti_reply", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    // 같은 세션은 상태를 볼 수 있고, 다른 세션은 못 본다
    assert_eq!(body(&image_status(&ctx(&dir), &json!({"id": id})))["state"], "done");
    let other = Ctx { caller: Some(("sess-other-000001".into(), true)), ..ctx(&dir) };
    assert!(body(&image_status(&other, &json!({"id": id})))["error"].as_str().unwrap().contains("이 세션의 요청이 아닙니다"));
    assert!(body(&image_status(&ctx(&dir), &json!({"id": "../x"})))["error"].is_string());
}

#[test]
fn delegate_returns_denied_as_error_and_short_wait_returns_pending_then_app_pushes() {
    let dir = tmp("async");
    let app = fake_app(dir.clone(), false, Instant::now() + Duration::from_secs(4));
    let no = AtomicBool::new(false);
    let r = delegate(&ctx(&dir), &json!({"prompt": "거절될 그림", "wait_sec": 10}), &no);
    assert_eq!(r["isError"], true);
    assert_eq!(body(&r)["state"], "denied");
    app.join().unwrap();
    // 기다리지 않는 요청: 앱이 가져간 것만 확인하고 pending 으로 돌아온다
    let dir2 = tmp("async2");
    let picker = {
        let d = dir2.clone();
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                if !image_job::drain(&d, now(), &|_s: &str| None).is_empty() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let r = delegate(&ctx(&dir2), &json!({"prompt": "나중 그림", "wait_sec": 0}), &no);
    picker.join().unwrap();
    let b = body(&r);
    assert_eq!((b["state"].as_str(), r["isError"].as_bool()), (Some("pending"), Some(false)));
    assert!(b["note"].as_str().unwrap().contains("허용을 기다리는"));
    let id = b["id"].as_str().unwrap().to_string();
    // 그 뒤 앱이 끝내면, 도구가 없으니 유예 뒤 앱이 잡아 대기열에
    image_job::update(&dir2, &id, |x| {
        x.state = "done".into();
        x.files = vec!["/f.png".into()];
        x.finished_ms = Some(now());
        true
    });
    let c = db(&dir2.join("x.db"));
    let p = image_job::pump(&dir2, &c, now() + image_job::CLAIM_GRACE_MS + 1);
    assert_eq!((p[0].notify.as_str(), p[0].reply_id.clone()), ("queued", Some(format!("im_{id}"))));
    // 앱이 넣은 뒤 상태를 보면 "따로 전달됨"을 알린다
    assert!(body(&image_status(&ctx(&dir2), &json!({"id": id})))["note"].as_str().unwrap().contains("따로 전달"));
}

#[test]
fn status_on_a_finished_job_takes_delivery_so_the_app_does_not_push_again() {
    let dir = tmp("status-claim");
    let id = "0000000000000c01";
    std::fs::create_dir_all(&dir).unwrap();
    let j = json!({"v":1,"id":id,"session_id":SID,"prompt":"p","size":"auto","out_name":"image","state":"done","created_ms":0,"finished_ms":0,"files":["/f.png"],"notify":""});
    std::fs::write(dir.join(format!("{id}.json")), j.to_string()).unwrap();
    assert_eq!(body(&image_status(&ctx(&dir), &json!({"id": id})))["files"][0], "/f.png");
    assert_eq!(image_job::claimed_by(&dir, id).as_deref(), Some("tool"));
    let c = db(&dir.join("x.db"));
    assert_eq!(image_job::pump(&dir, &c, now())[0].notify, "tool");
}

#[test]
fn unpicked_request_is_withdrawn_and_cancel_stops_waiting() {
    let dir = tmp("unpicked");
    let no = AtomicBool::new(false);
    let t = Instant::now();
    let r = delegate(&ctx(&dir), &json!({"prompt": "아무도 안 받는 그림", "wait_sec": 30}), &no);
    assert!(t.elapsed() >= PICKUP_WAIT && t.elapsed() < PICKUP_WAIT + Duration::from_secs(3));
    assert!(body(&r)["error"].as_str().unwrap().contains("받지 못했습니다"));
    assert!(std::fs::read_dir(&dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".req.json")), "요청을 거둔다");
    let yes = AtomicBool::new(true);
    let r = delegate(&ctx(&dir), &json!({"prompt": "취소", "wait_sec": 30}), &yes);
    assert_eq!(body(&r)["error"], "취소됨");
}

// ── 등록 ──

/// `claude mcp add/remove` 흉내 — 설정 파일을 그 명령대로 고친다. None 이면 CLI 없음
struct FakeCli {
    path: PathBuf,
    present: bool,
    calls: std::cell::RefCell<Vec<String>>,
}

impl Cli for FakeCli {
    fn run(&self, args: &[String]) -> Option<bool> {
        self.calls.borrow_mut().push(args.join(" "));
        if !self.present {
            return None;
        }
        let mut v: Value = std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
        match (args[1].as_str(), args.iter().position(|a| a == "--")) {
            ("add", Some(i)) => {
                v["mcpServers"][args[4].as_str()] = json!({"type": "stdio", "command": args[i + 1], "args": args[i + 2..].to_vec(), "env": {}});
            }
            ("remove", _) => {
                v["mcpServers"].as_object_mut().map(|m| m.remove(args[4].as_str()));
            }
            _ => return Some(false),
        }
        std::fs::write(&self.path, v.to_string()).unwrap();
        Some(true)
    }
}

#[test]
fn registration_adds_ours_moves_stale_and_never_touches_foreign() {
    let root = tmp("reg");
    let path = root.join(".claude.json");
    let exe = "/Applications/Example App.app/Contents/MacOS/ai-inbox";
    let cli = FakeCli { path: path.clone(), present: true, calls: Default::default() };
    assert_eq!(reg_status_at(&path, exe), "absent");
    std::fs::write(&path, r#"{"projects":{},"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
    assert_eq!(register_with(&path, exe, &cli), "installed");
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["mcpServers"][SERVER]["command"], exe);
    assert_eq!(v["mcpServers"][SERVER]["args"], json!(["mcp"]));
    assert_eq!(v["mcpServers"]["other"]["command"], "x", "다른 등록은 그대로");
    assert_eq!(cli.calls.borrow().last().unwrap(), &format!("mcp add --scope user {SERVER} -- {exe} mcp"));
    // 이미 지금 경로면 CLI 를 부르지 않는다
    let n = cli.calls.borrow().len();
    assert_eq!(register_with(&path, exe, &cli), "installed");
    assert_eq!(cli.calls.borrow().len(), n);
    // 앱 폴더가 바뀌면(옛 경로) 지우고 다시
    let moved = "/Applications/Example App 2.app/Contents/MacOS/ai-inbox";
    assert_eq!(reg_status_at(&path, moved), "stale");
    assert_eq!(register_with(&path, moved, &cli), "installed");
    assert!(cli.calls.borrow()[n].starts_with("mcp remove --scope user"));
    // 같은 이름의 남의 것은 손대지 않는다
    std::fs::write(&path, format!(r#"{{"mcpServers":{{"{SERVER}":{{"command":"/usr/bin/python3","args":["server.py"]}}}}}}"#)).unwrap();
    let n = cli.calls.borrow().len();
    assert_eq!(register_with(&path, exe, &cli), "foreign");
    assert_eq!(unregister_with(&path, exe, &cli), "foreign");
    assert_eq!(cli.calls.borrow().len(), n);
    std::fs::write(&path, format!(r#"{{"mcpServers":{{"{SERVER}":{{"command":"{exe}","args":["channel"]}}}}}}"#)).unwrap();
    assert_eq!(reg_status_at(&path, exe), "foreign", "다른 하위 명령이면 우리 것이 아니다");
    // 지우기 — 우리 것만
    std::fs::write(&path, "{}").unwrap();
    register_with(&path, exe, &cli);
    assert_eq!(unregister_with(&path, exe, &cli), "absent");
    assert_eq!(unregister_with(&path, exe, &cli), "absent");
    // CLI 가 없으면 상태만
    let none = FakeCli { path: path.clone(), present: false, calls: Default::default() };
    assert_eq!(register_with(&path, exe, &none), "no_tool");
    std::fs::write(&path, "{not json").unwrap();
    assert_eq!(register_with(&path, exe, &cli), "error", "깨진 설정 파일은 건드리지 않는다");
}

#[test]
fn skill_installs_marker_and_removes_only_ours() {
    let root = tmp("skill");
    let claude = root.join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    assert_eq!(skill_status_at(None), "no_tool");
    assert_eq!(skill_status_at(Some(&claude)), "absent");
    assert_eq!(skill_install_at(Some(&claude)), "installed");
    let md = std::fs::read_to_string(claude.join("skills").join(SKILL_NAME).join("SKILL.md")).unwrap();
    assert!(md.starts_with("---\nname: conoti-delegate-image\n"));
    assert!(md.contains(&format!("mcp__{SERVER}__delegate_image")) && !md.contains("{{"), "자리표시를 채운다");
    assert!(!md.contains("/Users/") && !md.contains("C:\\"), "경로 없음");
    assert_eq!(skill_status_at(Some(&claude)), "installed");
    assert_eq!(skill_remove_at(Some(&claude)), "absent");
    assert!(!claude.join("skills").join(SKILL_NAME).exists());
    // 남의 같은 이름 폴더
    std::fs::create_dir_all(claude.join("skills").join(SKILL_NAME)).unwrap();
    std::fs::write(claude.join("skills").join(SKILL_NAME).join("SKILL.md"), "mine").unwrap();
    assert_eq!(skill_install_at(Some(&claude)), "foreign");
    assert_eq!(skill_remove_at(Some(&claude)), "foreign");
    assert_eq!(std::fs::read_to_string(claude.join("skills").join(SKILL_NAME).join("SKILL.md")).unwrap(), "mine");
}

/// 실제 `claude mcp add/remove` 왕복 — 격리 설정 폴더(`CLAUDE_CONFIG_DIR`·`HOME`)에서만. 모델을 부르지 않는다.
/// `cargo test live_claude_mcp_registration -- --ignored --nocapture`
#[test]
#[ignore]
fn live_claude_mcp_registration() {
    struct Iso(PathBuf);
    impl Cli for Iso {
        fn run(&self, args: &[String]) -> Option<bool> {
            let mut c = std::process::Command::new(crate::deliver::find_claude()?);
            c.args(args).env("HOME", &self.0).env("CLAUDE_CONFIG_DIR", self.0.join(".claude")).current_dir(&self.0).stdin(std::process::Stdio::null());
            crate::deliver::output_within(c, Duration::from_secs(60)).map(|o| o.status.success())
        }
    }
    let root = tmp("live-reg");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let path = root.join(".claude").join(".claude.json");
    let exe = "/Applications/Example App.app/Contents/MacOS/ai-inbox";
    let cli = Iso(root.clone());
    assert_eq!(register_with(&path, exe, &cli), "installed");
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    println!("등록: {}", v["mcpServers"]);
    assert_eq!(v["mcpServers"][SERVER]["args"], json!(["mcp"]));
    assert_eq!(register_with(&path, "/Applications/Moved.app/Contents/MacOS/ai-inbox", &cli), "installed", "옛 경로 → 새 경로");
    assert_eq!(unregister_with(&path, "/Applications/Moved.app/Contents/MacOS/ai-inbox", &cli), "absent");
}

#[test]
fn registered_command_reads_the_entry_only() {
    let root = tmp("regcmd");
    let path = root.join(".claude.json");
    assert_eq!(registered_command(&path), None);
    std::fs::write(&path, format!(r#"{{"mcpServers":{{"{SERVER}":{{"command":"/gone/ai-inbox","args":["mcp"]}},"x":{{"command":"/y"}}}}}}"#)).unwrap();
    assert_eq!(registered_command(&path).as_deref(), Some("/gone/ai-inbox"));
}
