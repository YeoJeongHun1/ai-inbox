//! 1회성 요청(`codex exec`) 수집 — 판별(`oneshot.rs`)이 수집기에서 세션·알림으로 이어지는지. 기록은 임시 폴더에 지어낸 것이다
//! (실측 칸 이름: session_meta `originator`·`source` · event_msg `task_started`·`user_message`·`agent_message`·`task_complete`).

use super::*;
use serde_json::json;

const THREAD: &str = "019a2222-0000-7000-8000-0000000000e1";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-shot-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn new_ing() -> Ingestor {
    let conn = Connection::open_in_memory().unwrap();
    db::migrate(&conn).unwrap();
    super::tests::ingestor_with(conn)
}

/// 지금부터 `sec` 초 전(알림 창 10분 안)
fn ago(sec: i64) -> String {
    time::iso_from_ms(chrono::Utc::now().timestamp_millis() - sec * 1000)
}

fn meta(originator: &str, source: &str, cwd: &str) -> String {
    json!({"timestamp": ago(60), "type": "session_meta", "payload": {"id": THREAD, "cwd": cwd, "originator": originator, "cli_version": "0.160.0", "source": source, "thread_source": "user", "model_provider": "openai"}}).to_string()
}

/// 요청 한 개(시작 · 사용자 말 · 답 · 끝) — `t` 초 전에 시작
fn turn(id: &str, text: &str, answer: &str, t: i64) -> Vec<String> {
    let ev = |ty: &str, extra: serde_json::Value, at: i64| {
        let mut p = json!({"type": ty});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"timestamp": ago(at), "type": "event_msg", "payload": p}).to_string()
    };
    vec![
        ev("task_started", json!({"turn_id": id}), t),
        ev("user_message", json!({"message": text}), t - 1),
        ev("agent_message", json!({"message": answer}), t - 20),
        ev("task_complete", json!({"turn_id": id, "last_agent_message": answer}), t - 21),
    ]
}

fn write(path: &Path, lines: &[String]) -> u64 {
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
    std::fs::metadata(path).unwrap().len()
}

fn append(path: &Path, lines: &[String]) -> u64 {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all((lines.join("\n") + "\n").as_bytes()).unwrap();
    std::fs::metadata(path).unwrap().len()
}

fn read(ing: &mut Ingestor, path: &Path, size: u64) -> Report {
    let mut rep = Report::default();
    ing.files.entry(path.to_path_buf()).or_insert_with(|| FileState::fresh(THREAD.into(), 0, 0, false, true));
    ing.process_file(path, size, 1, &mut rep);
    rep
}

fn sessions(ing: &Ingestor) -> i64 {
    ing.conn.query_row("SELECT COUNT(*) FROM session", [], |r| r.get(0)).unwrap()
}

fn turns(ing: &Ingestor) -> i64 {
    ing.conn.query_row("SELECT COUNT(*) FROM turn", [], |r| r.get(0)).unwrap()
}

/// 기본(알림만): 밖에서 돈 `codex exec` 는 세션·요청 행을 만들지 않고, 끝나면 한 번만 알린다(같은 파일을 다시 봐도 · 상태 재확인에서도)
#[test]
fn exec_run_is_not_a_session_and_alerts_once() {
    let d = tmp("notify");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/team/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 40));
    let size = write(&path, &lines);
    let mut ing = new_ing();
    assert_eq!(ing.shot_mode, oneshot::Mode::Notify, "기본은 알림만");
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), turns(&ing)), (0, 0), "세션·요청 행을 만들지 않는다");
    assert!(rep.finished.is_empty() && rep.changed.is_empty(), "일반 알림·목록 갱신 없음");
    assert_eq!(rep.oneshot.len(), 1, "끝난 1회성 요청 알림 한 번");
    let done = &rep.oneshot[0];
    assert_eq!((done.agent, done.folder.as_str(), done.status.as_str(), done.text.as_str()), ("Codex", "proj", "done", "요약했습니다."));
    assert!(done.duration_ms >= 15_000, "시작 → 끝: {}", done.duration_ms);
    // 다시 켤 때 숨김을 이어 가는 표시(세션 ID 칸 비움 · skipped 2)
    let (sid, skipped): (String, i64) = ing.conn.query_row("SELECT session_id, skipped FROM source_file", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((sid.as_str(), skipped), ("", SHOT_HIDDEN_MARK));
    // 같은 파일을 다시 봐도(늘지 않음) · 열린 요청 상태 재확인에서도 다시 알리지 않는다
    assert!(read(&mut ing, &path, size).oneshot.is_empty());
    let mut rep = Report::default();
    ing.recheck_open(&mut rep);
    assert!(rep.oneshot.is_empty() && rep.finished.is_empty() && rep.changed.is_empty(), "상태 재확인도 목록을 건드리지 않는다");
    assert_eq!((sessions(&ing), turns(&ing)), (0, 0), "상태 재확인도 DB 에 쓰지 않는다");
    let _ = std::fs::remove_dir_all(&d);
}

/// 무시: 세션도 알림도 없다 · 세션으로: 이 설정 전의 동작 그대로(세션·요청·일반 알림)
#[test]
fn ignore_and_session_modes() {
    let d = tmp("modes");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "테스트 돌려 줘", "모두 통과.", 40));
    let size = write(&path, &lines);

    let mut quiet = new_ing();
    quiet.shot_mode = oneshot::Mode::Ignore;
    let rep = read(&mut quiet, &path, size);
    assert_eq!((sessions(&quiet), turns(&quiet), rep.oneshot.len(), rep.finished.len()), (0, 0, 0, 0), "무시");

    let mut old = new_ing();
    old.shot_mode = oneshot::Mode::Session;
    let rep = read(&mut old, &path, size);
    assert_eq!((sessions(&old), turns(&old)), (1, 1), "세션으로 — 이전 동작");
    assert_eq!((rep.finished.len(), rep.oneshot.len()), (1, 0), "일반 요청 알림으로");
    let agent: Option<String> = old.conn.query_row("SELECT agent FROM session", [], |r| r.get(0)).unwrap();
    assert_eq!(agent.as_deref(), Some("codex"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 대화형(TUI·IDE)과 이 앱에서 시작한 `codex exec`(새 작업 창·폰 — 앱 머리말)는 설정과 무관하게 세션이다
#[test]
fn interactive_and_app_started_threads_stay_sessions() {
    let d = tmp("keep");
    for (i, (originator, source, prompt)) in [
        ("codex-tui", "cli", "README 요약해 줘".to_string()),
        ("codex-tui", "vscode", "README 요약해 줘".to_string()),
        ("Codex Desktop", "vscode", "README 요약해 줘".to_string()),
        ("codex_exec", "exec", crate::conoti::wrap_desk("README 요약해 줘")),
    ]
    .into_iter()
    .enumerate()
    {
        let path = d.join(format!("rollout-{i}-{THREAD}.jsonl"));
        let mut lines = vec![meta(originator, source, "/w/proj")];
        lines.extend(turn("t1", &prompt, "요약했습니다.", 40));
        let size = write(&path, &lines);
        for mode in [oneshot::Mode::Notify, oneshot::Mode::Ignore] {
            let mut ing = new_ing();
            ing.shot_mode = mode;
            let rep = read(&mut ing, &path, size);
            assert_eq!((sessions(&ing), turns(&ing)), (1, 1), "{originator}/{source} {mode:?}");
            assert!(rep.oneshot.is_empty(), "{originator}/{source}");
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// 이미 세션 행이 있는 exec 스레드(이 설정 전에 만든 것)는 그대로 세션 — 숨기지 않는다(정리는 세션 정리로)
#[test]
fn existing_session_rows_are_kept() {
    let d = tmp("exists");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 40));
    let size = write(&path, &lines);
    let mut ing = new_ing();
    ing.conn.execute("INSERT INTO session (id, agent) VALUES (?1, 'codex')", params![THREAD]).unwrap();
    read(&mut ing, &path, size);
    assert_eq!(turns(&ing), 1, "있던 세션에 요청을 이어 쓴다");
    let _ = std::fs::remove_dir_all(&d);
}

/// 첫 요청 글이 오기 전에 읽으면 판정을 미룬다(아무것도 쓰지 않음) — 요청이 붙은 뒤 처음부터 다시 읽어 판정한다
#[test]
fn verdict_waits_for_the_first_prompt() {
    let d = tmp("wait");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut t = turn("t1", "README 요약해 줘", "요약했습니다.", 40);
    let size = write(&path, &[meta("codex_exec", "exec", "/w/proj"), t.remove(0)]);
    let mut ing = new_ing();
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), rep.oneshot.len()), (0, 0));
    assert_eq!(ing.conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM source_file", [], |r| r.get(0)).unwrap(), 0, "아직 쓰지 않는다");
    assert_eq!(ing.files[&path].read_pos, 0, "다음엔 처음부터");
    let size = append(&path, &t);
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), rep.oneshot.len()), (0, 1), "판정 뒤 숨김 + 알림");
    let _ = std::fs::remove_dir_all(&d);
}

/// 둘째 요청이 붙으면(이어 간 대화) 세션으로 바꿔 처음부터 다시 읽는다 — 숨긴 동안 이미 알린 첫 요청은 다시 알리지 않는다
#[test]
fn second_request_turns_it_into_a_session() {
    let d = tmp("promote");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 90));
    let size = write(&path, &lines);
    let mut ing = new_ing();
    assert_eq!(read(&mut ing, &path, size).oneshot.len(), 1);
    let size = append(&path, &turn("t2", "이어서 목차도", "목차를 붙였습니다.", 40));
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), rep.oneshot.len()), (0, 0), "이번엔 바꾸기만");
    assert_eq!(ing.files[&path].size, 0, "다음 훑기에서 다시 읽게");
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), turns(&ing)), (1, 2), "두 요청을 가진 세션");
    let notified: Vec<String> = rep
        .finished
        .iter()
        .map(|f| ing.conn.query_row("SELECT prompt_uuid FROM turn WHERE id = ?1", [f.turn_id], |r| r.get(0)).unwrap())
        .collect();
    assert_eq!(notified, ["t2"], "첫 요청은 이미 알렸다");
    let _ = std::fs::remove_dir_all(&d);
}

/// 앞부분을 읽지 않은 기록(백필 기간 밖에서 다시 늘어남 — 앞 요청이 있을 수 있다)은 세션으로
#[test]
fn partially_read_exec_thread_is_a_session() {
    let d = tmp("partial");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 90));
    let first = write(&path, &lines);
    let size = append(&path, &turn("t2", "이어서 목차도", "목차를 붙였습니다.", 40));
    let mut ing = new_ing();
    ing.files.insert(path.clone(), FileState::fresh(THREAD.into(), 0, first, true, true));
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), turns(&ing), rep.oneshot.len()), (1, 1, 0));
    let _ = std::fs::remove_dir_all(&d);
}

/// 다시 켤 때: 숨김 표시가 있는 기록은 스레드 ID 로 숨김을 이어 가고(세션 아님), 켜기 전에 끝난 요청은 다시 알리지 않는다
#[test]
fn restart_keeps_it_hidden_without_realerting() {
    // (1) 불러오기 — 표시가 있는 줄만 숨김으로(하위 에이전트처럼 세션 ID 만 빈 줄은 예전처럼 건너뜀 · 세션 줄은 그대로)
    let hidden = PathBuf::from(format!("/x/sessions/2026/11/05/rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let st = FileState::from_row(&hidden, Some(String::new()), 1, 5, SHOT_HIDDEN_MARK, true);
    assert_eq!((st.session_id.as_str(), st.shot, st.offset, st.skipped, st.cx.as_ref().map(|c| c.skip)), (THREAD, Shot::Hidden, 5, false, Some(false)));
    let st = FileState::from_row(&hidden, Some(String::new()), 1, 5, 0, true);
    assert_eq!((st.session_id.as_str(), st.shot, st.cx.as_ref().map(|c| c.skip)), ("", Shot::Unknown, Some(true)), "하위 에이전트");
    let st = FileState::from_row(&hidden, Some(THREAD.into()), 1, 5, 1, true);
    assert_eq!((st.session_id.as_str(), st.shot, st.skipped, st.cx.as_ref().map(|c| c.skip)), (THREAD, Shot::Unknown, true, Some(false)), "세션 줄");
    let st = FileState::from_row(Path::new("/x/projects/p/abc.jsonl"), Some(String::new()), 1, 5, SHOT_HIDDEN_MARK, false);
    assert_eq!((st.session_id.as_str(), st.shot), ("abc", Shot::Hidden), "Claude 기록은 파일 이름으로 이어 간다");
    let st = FileState::from_row(Path::new("/x/projects/p/abc.jsonl"), Some(String::new()), 1, 5, 0, false);
    assert_eq!((st.session_id.as_str(), st.shot), ("", Shot::Unknown), "앱 내부 실행 줄(세션 ID 만 빈 줄)은 예전 그대로");

    // (2) 다시 읽기 — 켜기 전에 끝난 요청은 알리지 않고 숨김 유지
    let d = tmp("restart");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 40));
    let size = write(&path, &lines);
    let mut ing = new_ing();
    ing.started_at = time::now_iso();
    let mut st = FileState::fresh(THREAD.into(), 0, 0, false, true);
    st.shot = Shot::Hidden;
    ing.files.insert(path.clone(), st);
    let rep = read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), rep.oneshot.len()), (0, 0));
    let _ = std::fs::remove_dir_all(&d);
}

/// 일도 답도 없이 끝난 요청(목록에서도 숨기는 꼴)과 오래전에 끝난 요청은 알리지 않는다
#[test]
fn empty_or_old_runs_do_not_alert() {
    let d = tmp("quiet");
    let path = d.join(format!("rollout-2026-11-05T00-00-00-{THREAD}.jsonl"));
    let ev = |ty: &str, at: i64| json!({"timestamp": ago(at), "type": "event_msg", "payload": {"type": ty, "turn_id": "t1", "message": "README 요약해 줘"}}).to_string();
    let size = write(&path, &[meta("codex_exec", "exec", "/w/proj"), ev("task_started", 40), ev("user_message", 39), ev("task_complete", 38)]);
    let mut ing = new_ing();
    assert!(read(&mut ing, &path, size).oneshot.is_empty(), "답 없음");
    let old = d.join(format!("rollout-old-{THREAD}.jsonl"));
    let mut lines = vec![meta("codex_exec", "exec", "/w/proj")];
    lines.extend(turn("t1", "README 요약해 줘", "요약했습니다.", 3_600));
    let size = write(&old, &lines);
    let mut ing2 = new_ing();
    assert!(read(&mut ing2, &old, size).oneshot.is_empty(), "알림 창(10분) 밖");
    assert_eq!(sessions(&ing2), 0, "알리지 않아도 숨김은 그대로");
    let _ = std::fs::remove_dir_all(&d);
}

// ── Claude Code `claude -p` ─────────────────────────────────────────────────
// 실측(2.1.299) 줄 모양: `-p` 의 사용자 줄은 `entrypoint: "sdk-cli"`·`promptSource: "sdk"` 이고 `origin` 칸이 없다 · 대화형·`--bg` 는 `cli`

const SID: &str = "0b5e7a10-0000-4000-8000-0000000000c1";

fn cl_user(ep: &str, uuid: &str, text: &str, at: i64) -> String {
    let mut v = json!({"type": "user", "uuid": uuid, "timestamp": ago(at), "entrypoint": ep, "sessionId": SID, "cwd": "/w/team/proj",
                       "message": {"role": "user", "content": text}});
    if ep == "sdk-cli" {
        v["promptSource"] = json!("sdk");
    } else {
        v["promptSource"] = json!("typed");
        v["origin"] = json!({"kind": "human"});
    }
    v.to_string()
}

fn cl_said(ep: &str, text: &str, at: i64) -> String {
    json!({"type": "assistant", "timestamp": ago(at), "requestId": format!("req_{at}"), "entrypoint": ep, "sessionId": SID,
           "message": {"id": format!("msg_{at}"), "model": "claude-fake", "content": [{"type": "text", "text": text}], "usage": {"output_tokens": 1}}})
    .to_string()
}

fn cl_done(ep: &str, at: i64) -> String {
    json!({"type": "system", "subtype": "turn_duration", "timestamp": ago(at), "durationMs": 20_000, "entrypoint": ep, "sessionId": SID}).to_string()
}

fn cl_turn(ep: &str, uuid: &str, text: &str, answer: &str, t: i64) -> Vec<String> {
    vec![cl_user(ep, uuid, text, t), cl_said(ep, answer, t - 20), cl_done(ep, t - 21)]
}

fn cl_read(ing: &mut Ingestor, path: &Path, size: u64) -> Report {
    let mut rep = Report::default();
    ing.files.entry(path.to_path_buf()).or_insert_with(|| FileState::fresh(SID.into(), 0, 0, false, false));
    ing.process_file(path, size, 1, &mut rep);
    rep
}

fn cl_path(d: &Path) -> PathBuf {
    d.join(format!("{SID}.jsonl"))
}

/// 기본(알림만): `claude -p` 한 번은 세션·요청 행을 만들지 않고 끝나면 한 번 알린다 · 다시 켤 때 숨김을 잇는 표시
#[test]
fn claude_print_run_is_not_a_session_and_alerts_once() {
    let d = tmp("cl-notify");
    let path = cl_path(&d);
    let size = write(&path, &cl_turn("sdk-cli", "u1", "README 요약해 줘", "요약했습니다.", 40));
    let mut ing = new_ing();
    assert_eq!(ing.shot_mode_claude, oneshot::Mode::Notify, "기본은 알림만");
    let rep = cl_read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), turns(&ing), rep.finished.len()), (0, 0, 0));
    assert_eq!(rep.oneshot.len(), 1);
    assert_eq!((rep.oneshot[0].agent, rep.oneshot[0].folder.as_str(), rep.oneshot[0].status.as_str()), ("Claude Code", "proj", "done"));
    let (sid, skipped): (String, i64) = ing.conn.query_row("SELECT session_id, skipped FROM source_file", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((sid.as_str(), skipped), ("", SHOT_HIDDEN_MARK));
    assert!(cl_read(&mut ing, &path, size).oneshot.is_empty(), "다시 알리지 않는다");
    let mut rep = Report::default();
    ing.recheck_open(&mut rep);
    assert!(rep.oneshot.is_empty() && rep.changed.is_empty());
    assert_eq!((sessions(&ing), turns(&ing)), (0, 0));
    // 다시 켤 때 — Claude 기록은 파일 이름이 세션 ID
    let st = FileState::from_row(&path, Some(String::new()), 1, 0, SHOT_HIDDEN_MARK, false);
    assert_eq!((st.session_id.as_str(), st.shot, st.cx.is_none()), (SID, Shot::Hidden, true));
    // 무시 · 세션으로
    let mut quiet = new_ing();
    quiet.shot_mode_claude = oneshot::Mode::Ignore;
    let rep = cl_read(&mut quiet, &path, size);
    assert_eq!((sessions(&quiet), rep.oneshot.len(), rep.finished.len()), (0, 0, 0), "무시");
    let mut old = new_ing();
    old.shot_mode_claude = oneshot::Mode::Session;
    let rep = cl_read(&mut old, &path, size);
    assert_eq!((sessions(&old), turns(&old), rep.finished.len(), rep.oneshot.len()), (1, 1, 1, 0), "세션으로 — 이전 동작");
    // Codex 설정은 Claude 에 걸리지 않는다
    let mut cx_only = new_ing();
    cx_only.shot_mode = oneshot::Mode::Session;
    cl_read(&mut cx_only, &path, size);
    assert_eq!(sessions(&cx_only), 0, "소스마다 따로");
    let _ = std::fs::remove_dir_all(&d);
}

/// 늘 세션: 대화형·`--bg`(cli) · SDK 앱(sdk-ts) · 앱에서 보낸 첫 말 · `/clear` 로 새로 생긴 세션(앱의 `-p --resume … /clear` 뒤 — 첫 줄이 명령 메아리)
#[test]
fn claude_sessions_that_are_never_hidden() {
    let d = tmp("cl-keep");
    let clear = vec![
        json!({"type": "user", "isMeta": true, "timestamp": ago(30), "entrypoint": "sdk-cli", "sessionId": SID,
               "message": {"role": "user", "content": "<local-command-caveat>Caveat: local command</local-command-caveat>"}}).to_string(),
        json!({"type": "user", "timestamp": ago(30), "entrypoint": "sdk-cli", "sessionId": SID, "uuid": "c1",
               "message": {"role": "user", "content": "<command-name>/clear</command-name>\n<command-message>clear</command-message>\n<command-args></command-args>"}}).to_string(),
        json!({"type": "system", "subtype": "local_command", "timestamp": ago(30), "entrypoint": "sdk-cli", "sessionId": SID, "content": ""}).to_string(),
    ];
    let cases: Vec<(&str, Vec<String>)> = vec![
        ("대화형·--bg", cl_turn("cli", "u1", "README 요약해 줘", "요약했습니다.", 40)),
        ("SDK 앱", cl_turn("sdk-ts", "u1", "README 요약해 줘", "요약했습니다.", 40)),
        ("앱에서 보낸 첫 말", cl_turn("sdk-cli", "u1", &crate::conoti::wrap_desk("README 요약해 줘"), "요약했습니다.", 40)),
        ("/clear 뒤 새 세션", clear),
    ];
    for (what, lines) in cases {
        let path = cl_path(&d);
        let size = write(&path, &lines);
        for mode in [oneshot::Mode::Notify, oneshot::Mode::Ignore] {
            let mut ing = new_ing();
            ing.shot_mode_claude = mode;
            let rep = cl_read(&mut ing, &path, size);
            assert_eq!(sessions(&ing), 1, "{what} {mode:?}");
            assert!(rep.oneshot.is_empty(), "{what}");
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `claude -p` 를 터미널에서 이어 열면(`claude --resume` — 대화형 진입점 줄이 붙음) 세션으로 바꿔 처음부터 다시 읽는다
#[test]
fn claude_print_resumed_interactively_becomes_a_session() {
    let d = tmp("cl-promote");
    let path = cl_path(&d);
    let size = write(&path, &cl_turn("sdk-cli", "u1", "README 요약해 줘", "요약했습니다.", 90));
    let mut ing = new_ing();
    assert_eq!(cl_read(&mut ing, &path, size).oneshot.len(), 1);
    let size = append(&path, &[cl_user("cli", "u2", "이어서 목차도", 40)]);
    let rep = cl_read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), rep.oneshot.len()), (0, 0), "이번엔 바꾸기만");
    let rep = cl_read(&mut ing, &path, size);
    assert_eq!((sessions(&ing), turns(&ing)), (1, 2), "두 요청을 가진 세션");
    assert!(rep.finished.is_empty(), "첫 요청은 이미 알렸고 둘째는 아직 진행 중");
    // 요청 없이 대화형 진입점 줄만 붙어도(터미널에서 열어 둔 채) 세션으로
    let path2 = d.join("0b5e7a10-0000-4000-8000-0000000000c2.jsonl");
    let size = write(&path2, &cl_turn("sdk-cli", "u1", "README 요약해 줘", "요약했습니다.", 90));
    let mut ing = new_ing();
    cl_read(&mut ing, &path2, size);
    assert_eq!(sessions(&ing), 0);
    let size = append(&path2, &[json!({"type": "system", "subtype": "informational", "timestamp": ago(30), "entrypoint": "cli", "sessionId": SID, "content": ""}).to_string()]);
    cl_read(&mut ing, &path2, size);
    assert_eq!(ing.files[&path2].size, 0, "대화형 진입점 줄 — 다시 읽게");
    cl_read(&mut ing, &path2, size);
    assert_eq!((sessions(&ing), turns(&ing)), (1, 1));
    let _ = std::fs::remove_dir_all(&d);
}

fn hook(ing: &mut Ingestor, event: &str, source: Option<&str>, entry: Option<&str>) -> Report {
    let mut v = json!({"hook_event_name": event, "session_id": SID, "transcript_path": "/x/t.jsonl", "cwd": "/w/proj", "received_at_ms": 1_793_800_000_000i64});
    if let Some(s) = source {
        v["source"] = json!(s);
    }
    if let Some(e) = entry {
        v["entrypoint"] = json!(e);
    }
    let mut rep = Report::default();
    ing.apply_hook(&v, &mut rep);
    rep
}

/// 훅 경로도 같은 판정: 새로 시작한 `claude -p`(SessionStart startup · sdk-cli)는 훅이 세션 행을 만들지 않고 대화 기록의 판정에 맡긴다.
/// 비우기·이어 열기로 시작한 세션 · 진입점을 모르는 옛 훅 · 대화형 · "세션으로" · 이미 행이 있는 세션은 예전처럼 만든다
#[test]
fn hooks_leave_claude_print_rows_to_the_transcript_verdict() {
    let mut ing = new_ing();
    let rep = hook(&mut ing, "SessionStart", Some("startup"), Some("sdk-cli"));
    assert_eq!((sessions(&ing), rep.changed.len()), (0, 0), "새 -p — 행 없음");
    hook(&mut ing, "Stop", None, Some("sdk-cli"));
    assert_eq!(sessions(&ing), 0);
    assert!(ing.live.get(SID).is_some_and(|l| l.stop_hook_at.is_some()), "끝남 신호는 메모리에 남긴다(알림 판정용)");
    // 기록이 1회성으로 정해진 뒤에는 진입점과 무관하게 훅이 행을 만들지 않는다
    let d = tmp("cl-hook");
    let path = cl_path(&d);
    let size = write(&path, &cl_turn("sdk-cli", "u1", "README 요약해 줘", "요약했습니다.", 40));
    cl_read(&mut ing, &path, size);
    for (ev, src, ep) in [("SessionEnd", None, Some("sdk-cli")), ("Stop", None, None), ("SessionStart", Some("resume"), Some("cli"))] {
        hook(&mut ing, ev, src, ep);
        assert_eq!(sessions(&ing), 0, "숨긴 세션 {ev} {ep:?}");
    }
    let _ = std::fs::remove_dir_all(&d);
    // 예전처럼 바로 만드는 경우
    for (src, ep, mode) in [
        (Some("clear"), Some("sdk-cli"), oneshot::Mode::Notify),
        (Some("resume"), Some("sdk-cli"), oneshot::Mode::Notify),
        (Some("compact"), Some("sdk-cli"), oneshot::Mode::Notify),
        (Some("startup"), None, oneshot::Mode::Notify),
        (Some("startup"), Some("cli"), oneshot::Mode::Notify),
        (Some("startup"), Some("sdk-ts"), oneshot::Mode::Notify),
        (Some("startup"), Some("sdk-cli"), oneshot::Mode::Session),
    ] {
        let mut ing = new_ing();
        ing.shot_mode_claude = mode;
        let rep = hook(&mut ing, "SessionStart", src, ep);
        assert_eq!((sessions(&ing), rep.changed.len()), (1, 1), "{src:?} {ep:?} {mode:?}");
    }
    // 이미 행이 있는 세션(앱이 `-p --resume` 으로 압축하는 세션 등)의 sdk-cli 훅
    let mut ing = new_ing();
    ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![SID]).unwrap();
    let rep = hook(&mut ing, "SessionEnd", None, Some("sdk-cli"));
    assert_eq!(rep.changed.len(), 1);
}

/// 등록부 경로의 판정(`shot_defer` — 등록부 JSON 의 `entrypoint`, `kind` 는 -p 도 interactive 라 보지 않는다)
#[test]
fn registry_defers_only_fresh_print_runs_without_rows() {
    let mut ing = new_ing();
    assert!(ing.shot_defer(SID, Some("sdk-cli"), true));
    assert!(!ing.shot_defer(SID, Some("cli"), true), "대화형·--bg");
    assert!(!ing.shot_defer(SID, None, true), "진입점 모름");
    assert!(!ing.shot_defer(SID, Some("sdk-cli"), false), "새로 시작한 세션이 아님");
    ing.shot_mode_claude = oneshot::Mode::Session;
    assert!(!ing.shot_defer(SID, Some("sdk-cli"), true), "세션으로");
    ing.shot_mode_claude = oneshot::Mode::Ignore;
    assert!(ing.shot_defer(SID, Some("sdk-cli"), true));
    ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![SID]).unwrap();
    assert!(!ing.shot_defer(SID, Some("sdk-cli"), true), "이미 행이 있다");
    // 숨긴 기록의 세션은 진입점과 무관하게
    let mut ing = new_ing();
    let mut st = FileState::fresh(SID.into(), 0, 0, false, false);
    st.shot = Shot::Hidden;
    ing.files.insert(PathBuf::from("/x/h.jsonl"), st);
    assert!(ing.shot_defer(SID, Some("cli"), false) && ing.shot_defer(SID, None, true));
}
