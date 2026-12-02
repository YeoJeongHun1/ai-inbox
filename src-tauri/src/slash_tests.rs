//! 세션 명령(`slash.rs`) — 고정 인자 · 세션 상태 판정 · 스트림 결과 읽기(실측 줄 모양) · 실행 흐름(가짜 환경) · /clear 와 lifecycle 연결 · `/` 목록(스킬 앞머리·가림)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Condvar;

use super::*;

static N: AtomicUsize = AtomicUsize::new(0);

/// 시험마다 다른 세션 ID(실행 상태·알림이 프로세스 전체에서 하나라)
fn sid() -> String {
    let n = N.fetch_add(1, Ordering::SeqCst) + 1;
    format!("5a5a5a5a-0000-4000-8000-{n:012x}")
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-slash-{}-{name}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ended(folder: &Path) -> Probe {
    Probe { exists: true, folder: Some(folder.to_path_buf()), last: "7".into(), name: "작업".into(), ..Default::default() }
}

/// 가짜 환경 — 판정 재료·멈춤·조용함을 정하고, 돌린 인자를 적고, 정한 출력을 돌려준다. `hold` 가 있으면 풀 때까지 실행을 붙잡는다
struct Fake {
    probe: Probe,
    quiet: bool,
    stop_ok: bool,
    out: Mutex<Option<ExecOut>>,
    calls: Mutex<Vec<String>>,
    hold: Option<Arc<(Mutex<bool>, Condvar)>>,
}

impl Fake {
    fn new(probe: Probe, out: ExecOut) -> Fake {
        Fake { probe, quiet: true, stop_ok: true, out: Mutex::new(Some(out)), calls: Mutex::new(vec![]), hold: None }
    }
}

impl Env for Fake {
    fn probe(&self, _: &Connection, _: &str) -> Probe {
        self.probe.clone()
    }
    fn stop_bg(&self, _: &str) -> bool {
        self.calls.lock().unwrap().push("stop".into());
        self.stop_ok
    }
    fn quiet(&self, _: &str) -> bool {
        self.quiet
    }
    fn exec(&self, cwd: &Path, args: &[String], limit: Duration) -> ExecOut {
        if let Some(h) = &self.hold {
            let (m, cv) = &**h;
            let mut open = m.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
        }
        self.calls.lock().unwrap().push(format!("exec {} {} ({}s)", cwd.display(), args.join(" "), limit.as_secs()));
        self.out.lock().unwrap().take().unwrap_or(Err(RunErr::Spawn))
    }
}

fn wait_done(sid: &str) -> Job {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let j = job_of(sid, chrono::Utc::now().timestamp_millis()).expect("job");
        if j.phase != Phase::Running {
            return j;
        }
        assert!(Instant::now() < until, "끝나지 않음");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 실측 줄 모양(Claude Code 2.1.296 `-p --resume <id> --output-format stream-json --verbose /compact` — 값만 바꿨다)
fn compact_stream(sid: &str) -> Vec<u8> {
    [
        format!(r#"{{"type":"system","subtype":"hook_started","hook_event":"SessionStart","session_id":"{sid}"}}"#),
        format!(r#"{{"type":"system","subtype":"status","status":"compacting","session_id":"{sid}"}}"#),
        format!(r#"{{"type":"system","subtype":"status","status":null,"compact_result":"success","session_id":"{sid}"}}"#),
        format!(r#"{{"type":"system","subtype":"init","session_id":"{sid}","slash_commands":["compact","clear"]}}"#),
        format!(r#"{{"type":"system","subtype":"compact_boundary","session_id":"{sid}","compact_metadata":{{"trigger":"manual","pre_tokens":21300,"post_tokens":3100}}}}"#),
        format!(r#"{{"type":"user","message":{{"role":"user","content":"This session is being continued…"}},"session_id":"{sid}"}}"#),
        format!(r#"{{"type":"result","subtype":"success","is_error":false,"num_turns":0,"session_id":"{sid}"}}"#),
    ]
    .join("\n")
    .into_bytes()
}

/// 실측 줄 모양(`… /clear`) — `conversation_reset` 뒤의 session_id 가 새 세션이고 `new_conversation_id` 는 다른 값
fn clear_stream(old: &str, new: &str) -> Vec<u8> {
    [
        format!(r#"{{"type":"system","subtype":"hook_started","hook_event":"SessionStart","session_id":"{old}"}}"#),
        format!(r#"{{"type":"conversation_reset","new_conversation_id":"99999999-9999-4999-8999-999999999999","trigger":"clear","timestamp":"2026-10-11T08:13:33.039Z","session_id":"{old}"}}"#),
        format!(r#"{{"type":"system","subtype":"init","session_id":"{new}"}}"#),
        format!(r#"{{"type":"result","subtype":"success","is_error":false,"num_turns":0,"session_id":"{new}"}}"#),
    ]
    .join("\n")
    .into_bytes()
}

// ── 고정 인자 ─────────────────────────────────────────────────────────────────

/// 보안: 인자는 고정 옵션 + 세션 ID + 고정 명령 글뿐 — `--bg`(복사본)·전권 우회·도구 허용이 없고, 명령 글은 맨 끝.
/// 권한 모드는 CLI 설정 따르기(기본)면 붙이지 않고, 따르기를 끄면 default, 덮어쓰기가 있으면 그 값
#[test]
fn args_are_fixed_and_never_widen_permissions() {
    use crate::cli_prefs::CliPrefs;
    let s = "11111111-2222-4333-8444-555555555555";
    for c in Cmd::ALL {
        let inherit = args(s, c, &CliPrefs::inherit());
        assert_eq!(inherit, ["-p", "--resume", s, "--output-format", "stream-json", "--verbose", c.slash()], "따르기: 모드·모델 없음");
        let over = args(s, c, &CliPrefs { follow: true, claude_mode: Some("plan".into()), claude_model: Some("haiku".into()), ..Default::default() });
        assert_eq!(over[..5], ["-p", "--permission-mode", "plan", "--model", "haiku"]);
        let a = args(s, c, &CliPrefs { follow: false, ..Default::default() });
        assert_eq!(a.first().map(String::as_str), Some("-p"));
        let i = a.iter().position(|x| x == "--permission-mode").expect("따르기 끔: 권한 모드 명시");
        assert_eq!(a[i + 1], "default");
        let r = a.iter().position(|x| x == "--resume").unwrap();
        assert_eq!(a[r + 1], s);
        assert_eq!(a.last().unwrap(), c.slash());
        assert!(a.iter().all(|x| !x.contains("dangerously") && !x.contains("allowedTools") && x != "--bg" && x != "bypassPermissions"), "{a:?}");
        assert!(!c.slash().starts_with('-'), "명령 글이 옵션으로 읽히지 않는다");
    }
    assert_eq!(Cmd::parse("compact"), Some(Cmd::Compact));
    assert_eq!(Cmd::parse("/compact"), None, "이름표만 받는다 — 슬래시 글은 받지 않는다");
    assert_eq!(Cmd::parse("model"), None);
}

// ── 세션 상태 ─────────────────────────────────────────────────────────────────

#[test]
fn where_and_check_follow_the_measured_limits() {
    let f = tmp("where");
    let base = ended(&f);
    assert_eq!(check(&base), Ok(Where::Ended));
    // 터미널(TUI)은 쉬어도 안 된다 — 앱이 넣는 말은 명령이 아니라 글
    let tui = Probe { live: Some(LiveInfo { background: false, idle: true, ..Default::default() }), ..base.clone() };
    assert_eq!(check(&tui), Err(Why::Terminal));
    let chan = Probe { channel: true, ..base.clone() };
    assert_eq!(check(&chan), Err(Why::Terminal), "채널 세션도 터미널");
    // 쉬는 백그라운드 세션은 멈춘 뒤 — 일하는 중·권한 대기·셸은 기다린다
    let bg = Probe { live: Some(LiveInfo { background: true, idle: true, ..Default::default() }), ..base.clone() };
    assert_eq!(check(&bg), Ok(Where::Bg));
    for l in [
        LiveInfo { background: true, idle: false, ..Default::default() },
        LiveInfo { background: true, idle: true, waiting: true, ..Default::default() },
        LiveInfo { background: true, idle: true, shell: true, ..Default::default() },
    ] {
        assert_eq!(check(&Probe { live: Some(l.clone()), ..base.clone() }), Err(Why::Busy), "{l:?}");
    }
    assert_eq!(check(&Probe { codex: true, ..base.clone() }), Err(Why::Codex));
    assert_eq!(check(&Probe { running: true, ..base.clone() }), Err(Why::Running));
    assert_eq!(check(&Probe { pending: true, ..base.clone() }), Err(Why::Pending));
    assert_eq!(check(&Probe { folder: None, ..base.clone() }), Err(Why::NoFolder));
    assert_eq!(check(&Probe::default()), Err(Why::NotFound));
    // 문구: 터미널 안내는 그 명령 글을 알려 주고, 어떤 문구에도 경로·오류 원문 자리가 없다
    assert!(Why::Terminal.note(Cmd::Compact).contains("/compact") && Why::Terminal.note(Cmd::Clear).contains("/clear"));
    for w in Why::ALL {
        assert!(!w.note(Cmd::Clear).contains('/') || w == Why::Terminal || w == Why::Off, "{w:?}");
    }
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn probe_db_reads_pending_and_last_turn() {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    let s = sid();
    let f = tmp("probe");
    c.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, ?2, '압축 시험')", params![s, f.to_string_lossy()]).unwrap();
    let p = probe_db(&c, &s, Some(f.to_string_lossy().into_owned()), false);
    assert_eq!((p.pending, p.last.as_str(), p.folder.is_some()), (false, "", true));
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES (?1, 'u1', 1, '2026-10-11T00:00:00Z', 'x', 'done')",
        params![s],
    )
    .unwrap();
    let id: i64 = c.query_row("SELECT id FROM turn WHERE session_id = ?1", params![s], |r| r.get(0)).unwrap();
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('r1', ?1, 'text', 'x', '2026-10-11T00:00:00Z', 'delivering', 'desktop')",
        params![s],
    )
    .unwrap();
    let p = probe_db(&c, &s, Some(f.to_string_lossy().into_owned()), false);
    assert_eq!((p.pending, p.last), (true, id.to_string()));
    let gone = probe_db(&c, &s, Some("/없는/폴더".into()), false);
    assert!(gone.folder.is_none());
    let _ = std::fs::remove_dir_all(&f);
}

// ── 결과 읽기 ─────────────────────────────────────────────────────────────────

#[test]
fn compact_and_clear_results_come_from_the_stream() {
    let old = "5e551d00-0000-4000-8000-0000000000a1";
    let new = "5e551d00-0000-4000-8000-0000000000a2";
    let o = interpret(Cmd::Compact, old, Some(0), &compact_stream(old));
    assert!(o.ok, "{o:?}");
    assert_eq!((o.pre, o.post), (Some(21300), Some(3100)));
    let o = interpret(Cmd::Clear, old, Some(0), &clear_stream(old, new));
    assert!(o.ok);
    assert_eq!(o.new_sid.as_deref(), Some(new), "새 세션은 result 의 session_id — new_conversation_id 가 아니다");
    assert_eq!(o.reset_at.as_deref(), Some("2026-10-11T08:13:33.039Z"));
    // 압축하지 않고 끝남 · 오류로 끝남 · 비우지 않음 — 고정 문구만(출력 글을 옮기지 않는다)
    let plain = format!(r#"{{"type":"result","subtype":"success","is_error":false,"session_id":"{old}","result":"비밀 hunter2"}}"#);
    let o = interpret(Cmd::Compact, old, Some(0), plain.as_bytes());
    assert!(!o.ok && o.note.contains("압축하지 않았습니다") && !o.note.contains("hunter2"));
    let o = interpret(Cmd::Compact, old, Some(1), b"No conversation found");
    assert!(!o.ok && o.note.contains("오류"));
    let o = interpret(Cmd::Clear, old, Some(0), plain.as_bytes());
    assert!(!o.ok && o.new_sid.is_none());
    // 같은 ID 를 돌려주면 비운 게 아니다
    let same = clear_stream(old, old);
    assert!(!interpret(Cmd::Clear, old, Some(0), &same).ok);
    // 세션 ID 형식이 아닌 값은 받지 않는다
    let odd = clear_stream(old, "../../etc");
    assert!(!interpret(Cmd::Clear, old, Some(0), &odd).ok);
}

// ── 실행 흐름 ─────────────────────────────────────────────────────────────────

fn events_for(log: &Arc<Mutex<Vec<Event>>>, s: &str) -> Vec<(Phase, bool)> {
    log.lock().unwrap().iter().filter(|e| e.sid == s).map(|e| (e.phase, e.announce)).collect()
}

fn listen() -> Arc<Mutex<Vec<Event>>> {
    static LOG: OnceLock<Arc<Mutex<Vec<Event>>>> = OnceLock::new();
    let log = LOG.get_or_init(|| Arc::new(Mutex::new(Vec::new()))).clone();
    let l2 = log.clone();
    set_notifier(Arc::new(move |e: &Event| l2.lock().unwrap().push(e.clone())));
    log
}

/// 오프라인 스위치가 켜져 있으면 압축·비우기가 `claude -p` 를 띄우지 않고, 쉬는 백그라운드 세션을 멈추지도 않는다(고정 문구로 실패)
#[test]
fn offline_switch_runs_no_cli_and_stops_no_session() {
    let s = sid();
    let f = tmp("offline");
    let fake = Fake::new(ended(&f), Ok((Some(0), compact_stream(&s))));
    let prefs = crate::cli_prefs::CliPrefs::inherit();
    {
        let _off = crate::net_gate::force(true);
        for w in [Where::Bg, Where::Ended] {
            let out = run_job(&s, Cmd::Compact, w, &f, &fake, &prefs);
            assert_eq!((out.ok, out.note.as_str()), (false, crate::net_gate::NOTE));
        }
        assert!(fake.calls.lock().unwrap().is_empty(), "멈춤·실행 0: {:?}", fake.calls.lock().unwrap());
    }
    let _on = crate::net_gate::force(false);
    assert!(run_job(&s, Cmd::Compact, Where::Ended, &f, &fake, &prefs).ok, "스위치가 꺼져 있으면 지금처럼 돈다");
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
}

#[test]
fn ended_session_runs_once_with_fixed_args_and_reports_tokens() {
    let log = listen();
    let s = sid();
    let f = tmp("run");
    let hold = Arc::new((Mutex::new(false), Condvar::new()));
    let mut fake = Fake::new(ended(&f), Ok((Some(0), compact_stream(&s))));
    fake.hold = Some(hold.clone());
    let fake = Arc::new(fake);
    let p = fake.probe.clone();
    start(f.join("none.db"), &s, Cmd::Compact, "desktop", fake.clone(), &p).unwrap();
    // 도는 동안에는 두 번째가 자리를 못 잡는다(PC·폰이 동시에 눌러도 한 번)
    assert!(running(&s));
    assert_eq!(start(f.join("none.db"), &s, Cmd::Clear, "phone:ab", fake.clone(), &p), Err(Why::Running));
    {
        let (m, cv) = &*hold;
        *m.lock().unwrap() = true;
        cv.notify_all();
    }
    let j = wait_done(&s);
    assert_eq!((j.phase, j.pre, j.post, j.by.as_str()), (Phase::Done, Some(21300), Some(3100), "desktop"));
    let calls = fake.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].ends_with(&format!(" -p --resume {s} --output-format stream-json --verbose /compact (900s)")), "CLI 설정 따르기(기본) — 모드·모델 없음: {calls:?}");
    let v = job_json(&j, None);
    assert_eq!((v["by"].as_str(), v["mine"].as_bool(), v["phase"].as_str()), (Some("desktop"), Some(true), Some("done")));
    assert_eq!(job_json(&j, Some("ab"))["mine"], json!(false));
    assert_eq!(events_for(&log, &s), vec![(Phase::Running, false), (Phase::Done, false)]);
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn background_session_is_stopped_first_and_live_one_is_left_alone() {
    let _ = listen();
    let f = tmp("bg");
    let bg = Probe { live: Some(LiveInfo { background: true, idle: true, ..Default::default() }), ..ended(&f) };
    // 멈춘 뒤 실행
    let s = sid();
    let fake = Arc::new(Fake::new(bg.clone(), Ok((Some(0), compact_stream(&s)))));
    start(f.join("x.db"), &s, Cmd::Compact, "desktop", fake.clone(), &bg).unwrap();
    assert_eq!(wait_done(&s).phase, Phase::Done);
    let calls = fake.calls.lock().unwrap().clone();
    assert_eq!(calls[0], "stop");
    assert!(calls[1].starts_with("exec "));
    // 멈추지 못하면 돌리지 않는다
    let s = sid();
    let mut f2 = Fake::new(bg.clone(), Ok((Some(0), compact_stream(&s))));
    f2.stop_ok = false;
    let f2 = Arc::new(f2);
    start(f.join("x.db"), &s, Cmd::Compact, "desktop", f2.clone(), &bg).unwrap();
    let j = wait_done(&s);
    assert_eq!(j.phase, Phase::Failed);
    assert!(f2.calls.lock().unwrap().iter().all(|c| !c.starts_with("exec")));
    // 실행 직전 다시 봤더니 누가 이어서 열었다 — 돌리지 않는다
    let s = sid();
    let mut f3 = Fake::new(ended(&f), Ok((Some(0), compact_stream(&s))));
    f3.quiet = false;
    let f3 = Arc::new(f3);
    let p3 = f3.probe.clone();
    start(f.join("x.db"), &s, Cmd::Compact, "desktop", f3.clone(), &p3).unwrap();
    assert_eq!(wait_done(&s).phase, Phase::Failed);
    assert!(f3.calls.lock().unwrap().is_empty());
    // 터미널·Codex·일하는 중은 자리를 잡기 전에 거절(실행 스레드 없음)
    for (p, w) in [
        (Probe { live: Some(LiveInfo { background: false, idle: true, ..Default::default() }), ..ended(&f) }, Why::Terminal),
        (Probe { codex: true, ..ended(&f) }, Why::Codex),
        (Probe { live: Some(LiveInfo { background: true, idle: false, ..Default::default() }), ..ended(&f) }, Why::Busy),
    ] {
        let s = sid();
        let fake = Arc::new(Fake::new(p.clone(), Err(RunErr::Spawn)));
        assert_eq!(start(f.join("x.db"), &s, Cmd::Compact, "desktop", fake.clone(), &p), Err(w));
        assert!(job_of(&s, chrono::Utc::now().timestamp_millis()).is_none());
    }
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn timeout_and_missing_cli_fail_with_fixed_notes() {
    let _ = listen();
    let f = tmp("fail");
    for (err, want) in [(RunErr::Timeout, "시간 안에"), (RunErr::Spawn, "실행하지 못했습니다")] {
        let s = sid();
        let fake = Arc::new(Fake::new(ended(&f), Err(err)));
        let p = fake.probe.clone();
        start(f.join("x.db"), &s, Cmd::Compact, "desktop", fake, &p).unwrap();
        let j = wait_done(&s);
        assert_eq!(j.phase, Phase::Failed);
        assert!(j.note.contains(want), "{}", j.note);
    }
    let _ = std::fs::remove_dir_all(&f);
}

/// /clear 성공 → 옛 세션이 기존 규칙대로 "끝난 대화"(기본 삭제 예약)가 되고 새 대화를 잇는다 · 처음이면 결정 안내 알림.
/// 훅이 같은 /clear 를 곧이어 보고해도(2초 안) 두 번째 표시는 없다
#[test]
fn clear_links_the_successor_and_follows_lifecycle_rules() {
    let log = listen();
    let f = tmp("clear");
    let dbp = f.join("inbox.db");
    let c = db::open(&dbp).unwrap();
    db::migrate(&c).unwrap();
    let s = sid();
    let new = sid();
    c.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, ?2, '비우기 시험')", params![s, f.to_string_lossy()]).unwrap();
    let fake = Arc::new(Fake::new(ended(&f), Ok((Some(0), clear_stream(&s, &new)))));
    let p = fake.probe.clone();
    start(dbp.clone(), &s, Cmd::Clear, "phone:ab", fake.clone(), &p).unwrap();
    let j = wait_done(&s);
    assert_eq!((j.phase, j.new_sid.as_deref()), (Phase::Done, Some(new.as_str())));
    let (cleared, to, state): (Option<String>, Option<String>, Option<String>) =
        c.query_row("SELECT cleared_at, cleared_to, clear_state FROM session WHERE id = ?1", params![s], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    assert_eq!(cleared.as_deref(), Some("2026-10-11T08:13:33.039Z"));
    assert_eq!(to.as_deref(), Some(new.as_str()));
    assert_eq!(state.as_deref(), Some(lifecycle::default_state(&c)));
    assert_eq!(events_for(&log, &s), vec![(Phase::Running, false), (Phase::Done, true)]);
    // 훅이 같은 /clear 를 보고(몇백 ms 차이) — 다시 표시하지 않는다
    assert!(!lifecycle::on_clear(&c, &s, "2026-10-11T08:13:32.775Z"));
    let v = job_json(&j, Some("ab"));
    assert_eq!((v["by"].as_str(), v["mine"].as_bool(), v["new_sid"].as_str()), (Some("phone"), Some(true), Some(new.as_str())));
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn view_lists_both_commands_with_reasons_and_job() {
    let f = tmp("view");
    let s = sid();
    let p = ended(&f);
    let v = view(&s, &p, None, &|_| None, chrono::Utc::now().timestamp_millis());
    assert_eq!(v["where"], "ended");
    assert_eq!(v["last"], "7");
    assert_eq!(v["agent"], "claude");
    assert_eq!(v["cmds"], json!([{"cmd": "compact", "ok": true}, {"cmd": "clear", "ok": true}]));
    assert_eq!(v["job"], Value::Null);
    let gated = view(&s, &p, Some("ab"), &|c| (c == Cmd::Clear).then_some(Why::Off), 0);
    assert_eq!(gated["cmds"][0]["ok"], true);
    assert_eq!(gated["cmds"][1]["why"], "cmd_off");
    assert!(gated["cmds"][1]["note"].as_str().unwrap().contains("비우기"));
    let tui = Probe { live: Some(LiveInfo { background: false, idle: true, ..Default::default() }), ..p.clone() };
    let t = view(&s, &tui, None, &|_| None, 0);
    assert_eq!(t["where"], "terminal");
    assert_eq!(t["cmds"][0]["why"], "cmd_terminal");
    assert!(t["cmds"][0]["note"].as_str().unwrap().contains("직접 입력"));
    let _ = std::fs::remove_dir_all(&f);
}

// ── `/` 목록 ──────────────────────────────────────────────────────────────────

#[test]
fn front_matter_reads_simple_yaml_only() {
    let (fm, body) = front_matter("---\nname: my-skill\ndescription: \"한 줄 설명\"\nuser-invocable: false\n---\n# 본문\n");
    assert_eq!(fm.get("name").map(String::as_str), Some("my-skill"));
    assert_eq!(fm.get("description").map(String::as_str), Some("한 줄 설명"));
    assert_eq!(fm.get("user-invocable").map(String::as_str), Some("false"));
    assert_eq!(body, "# 본문\n");
    let (fm, _) = front_matter("\u{feff}---\r\nname: x\r\ndescription: >\r\n  접힌\r\n  설명\r\n---\r\n");
    assert_eq!(fm.get("description").map(String::as_str), Some("접힌 설명"));
    let (fm, body) = front_matter("앞머리 없음\n---\nname: x\n---\n");
    assert!(fm.is_empty());
    assert!(body.starts_with("앞머리 없음"));
    let (fm, _) = front_matter("---\nname: 닫히지 않음\n");
    assert!(fm.is_empty(), "닫히지 않은 앞머리는 읽지 않는다");
}

#[test]
fn descriptions_hide_secrets_and_home_paths() {
    let home = Path::new("/Users/someone");
    let d = clean_desc(concat!("키 sk-", "ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA 로 /Users/someone/work/app 을 정리\n\t다음 줄"), home);
    assert!(!d.contains("AAAAAAAAAAAAAAAAAAAA") && !d.contains("/Users/someone"), "{d}");
    assert!(d.contains("~/work/app") && d.contains("다음 줄"), "{d}");
    let long = clean_desc(&format!("값 {}", "Ab9".repeat(20)), home);
    assert!(long.contains('…') && !long.contains("Ab9Ab9Ab9Ab9"), "{long}");
    assert!(clean_desc(&"가".repeat(500), home).chars().count() <= DESC_MAX + 1);
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

#[test]
fn skills_come_from_user_project_and_command_folders() {
    let root = tmp("skills");
    let home = root.join("home");
    let claude = home.join(".claude");
    let codex = home.join(".codex");
    let proj = home.join("code/app");
    std::fs::create_dir_all(&proj).unwrap();
    write(&claude.join("skills/alpha/SKILL.md"), "---\nname: alpha\ndescription: 사용자 스킬\n---\n");
    write(&claude.join("skills/beta/SKILL.md"), "---\nname: beta\ndescription: 사용자 쪽 beta\n---\n");
    write(&claude.join("skills/hidden/SKILL.md"), "---\nname: hidden\ndescription: x\ndisable-model-invocation: true\n---\n");
    write(&claude.join("skills/bg-only/SKILL.md"), "---\nname: bg-only\ndescription: x\nuser-invocable: false\n---\n");
    write(&claude.join("skills/bad/SKILL.md"), "---\nname: \"rm -rf; x\"\ndescription: x\n---\n");
    write(&claude.join("skills/compact/SKILL.md"), "---\nname: compact\ndescription: 같은 이름\n---\n");
    write(&claude.join("skills/noname/SKILL.md"), "설명 없는 스킬\n");
    write(&claude.join("commands/deploy.md"), "# 배포 절차를 돈다\n\n본문\n");
    write(&claude.join("commands/sub/nested.md"), "---\ndescription: 하위 폴더\n---\n");
    write(&home.join("code/.claude/skills/beta/SKILL.md"), "---\nname: beta\ndescription: 프로젝트 쪽 beta\n---\n");
    write(&proj.join(".claude/commands/test-all.md"), "---\ndescription: 시험 전부\n---\n");
    write(&codex.join("skills/gamma/SKILL.md"), "---\nname: gamma\ndescription: Codex 스킬\n---\n");
    write(&codex.join("skills/.system/delta/SKILL.md"), "---\nname: delta\ndescription: 기본 스킬\n---\n");
    let roots = Roots { home: home.clone(), claude, codex };

    let (v, more) = skills_in(false, Some(&proj), &roots);
    assert!(!more);
    let names: Vec<(&str, &str, &str)> = v.iter().map(|s| (s.name.as_str(), s.src, s.insert.as_str())).collect();
    assert_eq!(
        names,
        vec![
            ("alpha", "user", "/alpha "),
            ("beta", "project", "/beta "),
            ("deploy", "command", "/deploy "),
            ("noname", "user", "/noname "),
            ("test-all", "command", "/test-all "),
        ],
        "모델이 부를 수 없는 것·사용자 목록에 없는 것·이상한 이름·앱 명령과 같은 이름·하위 폴더 명령은 빠지고, 같은 이름은 가까운 프로젝트 것"
    );
    assert_eq!(v.iter().find(|s| s.name == "beta").unwrap().desc, "프로젝트 쪽 beta");
    assert_eq!(v.iter().find(|s| s.name == "deploy").unwrap().desc, "배포 절차를 돈다");
    // Codex 세션은 Codex 스킬만 — `$이름 ` 으로 넣는다
    let (c, _) = skills_in(true, Some(&proj), &roots);
    let cn: Vec<(&str, &str)> = c.iter().map(|s| (s.name.as_str(), s.insert.as_str())).collect();
    assert_eq!(cn, vec![("delta", "$delta "), ("gamma", "$gamma ")]);
    // 시험용 바꿔 끼우기 — view 의 skills 칸이 같은 목록
    TEST_ROOTS.with(|r| *r.borrow_mut() = Some(Roots { home: roots.home.clone(), claude: roots.claude.clone(), codex: roots.codex.clone() }));
    let p = ended(&proj);
    let view = view(&sid(), &p, None, &|_| None, 0);
    assert_eq!(view["skills"].as_array().unwrap().len(), 5);
    assert!(view["skills"].to_string().find(&roots.home.to_string_lossy().to_string()).is_none(), "경로를 싣지 않는다");
    TEST_ROOTS.with(|r| *r.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn skill_list_is_capped() {
    let root = tmp("cap");
    let home = root.join("home");
    let claude = home.join(".claude");
    for i in 0..(SKILLS_MAX + 5) {
        write(&claude.join(format!("skills/s{i:03}/SKILL.md")), &format!("---\nname: s{i:03}\ndescription: d\n---\n"));
    }
    let (v, more) = skills_in(false, None, &Roots { home: home.clone(), claude, codex: home.join(".codex") });
    assert_eq!(v.len(), SKILLS_MAX);
    assert!(more);
    let _ = std::fs::remove_dir_all(&root);
}

/// 실제 claude 로 앱의 실행 경로를 끝까지: 시험 세션 만들기(`-p`) → [대화 압축](RealEnv · 고정 인자) → [대화 비우기] → lifecycle 연결.
/// 데이터 폴더는 임시 · 사용자 훅은 실제처럼 불린다. 사용량을 줄이려면 가벼운 모델로:
/// `ANTHROPIC_MODEL=haiku AI_INBOX_LIVE_DIR=<폴더> cargo test live_slash_roundtrip -- --ignored --nocapture`
#[test]
#[ignore]
fn live_slash_roundtrip() {
    let dir = PathBuf::from(std::env::var("AI_INBOX_LIVE_DIR").expect("AI_INBOX_LIVE_DIR"));
    let data = std::env::temp_dir().join(format!("aiinbox-live-slash-{}", std::process::id()));
    paths::set_data_dir_override(data.clone());
    let dbp = paths::db_path();
    let conn = db::open(&dbp).unwrap();
    db::migrate(&conn).unwrap();
    let mut c = deliver::claude_cmd().unwrap();
    c.current_dir(&dir).args(["-p", "-n", "slash-ctl-test", "--output-format", "json", "Reply with exactly: ok"]);
    let out = c.output().expect("claude");
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    let s = v["session_id"].as_str().expect("session_id").to_string();
    println!("session {s}");
    conn.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, ?2, 'slash-ctl-test')", params![s, dir.to_string_lossy()]).unwrap();
    let env = real_env();
    // 등록부에서 내려갈 때까지
    let until = Instant::now() + Duration::from_secs(20);
    while !env.quiet(&s) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(300));
    }
    let p = env.probe(&conn, &s);
    assert_eq!(check(&p), Ok(Where::Ended), "{p:?}");
    let t0 = Instant::now();
    start(dbp.clone(), &s, Cmd::Compact, "desktop", env.clone(), &p).unwrap();
    let j = wait_long(&s, 600);
    println!("compact {:?} {:?} {:?}→{:?} {:.1}s", j.phase, j.note, j.pre, j.post, t0.elapsed().as_secs_f32());
    assert_eq!(j.phase, Phase::Done, "{j:?}");
    let p = env.probe(&conn, &s);
    let t1 = Instant::now();
    start(dbp.clone(), &s, Cmd::Clear, "desktop", env.clone(), &p).unwrap();
    let j = wait_long(&s, 120);
    println!("clear {:?} {:?} new={:?} {:.1}s", j.phase, j.note, j.new_sid, t1.elapsed().as_secs_f32());
    assert_eq!(j.phase, Phase::Done, "{j:?}");
    let (cleared, to): (Option<String>, Option<String>) =
        conn.query_row("SELECT cleared_at, cleared_to FROM session WHERE id = ?1", params![s], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    println!("lifecycle cleared_at={cleared:?} cleared_to={to:?}");
    assert!(cleared.is_some() && to == j.new_sid);
    let _ = std::fs::remove_dir_all(&data);
}

fn wait_long(sid: &str, secs: u64) -> Job {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        let j = job_of(sid, chrono::Utc::now().timestamp_millis()).expect("job");
        if j.phase != Phase::Running {
            return j;
        }
        assert!(Instant::now() < until, "끝나지 않음");
        std::thread::sleep(Duration::from_millis(500));
    }
}
