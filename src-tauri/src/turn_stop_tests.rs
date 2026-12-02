use super::*;
use crate::session_live::Reg;

fn reg(background: bool) -> Reg {
    Reg { pid: 4242, background, status: Some("busy".into()), waiting: None }
}

const RULE: &str = "────────────────────────────────────────";

/// 일하는 중인 대화형 화면(작업 줄 + 빈 입력 칸)
fn busy_screen() -> String {
    format!("● 파일을 읽는 중\n\n✻ Thinking… (12s · ↑ 1.2k tokens · \x1b[2mesc to interrupt\x1b[0m)\n\n{RULE}\n❯ \n{RULE}\n  ⏵⏵ accept edits on (shift+tab to cycle)\n")
}

fn idle_screen() -> String {
    format!("● 다 했습니다.\n\n{RULE}\n❯ \n{RULE}\n  ? for shortcuts\n")
}

fn confirm_screen() -> String {
    "● Bash(rm -rf build)\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No, and tell Claude what to do differently (esc)\n\n esc to interrupt\n".to_string()
}

#[test]
fn route_bg_term_codex_gone() {
    assert_eq!(pre_route(false, Some(&reg(true)), false), Pre::Bg, "백그라운드 세션은 claude stop");
    assert_eq!(pre_route(false, Some(&reg(true)), true), Pre::Bg, "Windows 에서도 claude stop 은 된다");
    assert_eq!(pre_route(false, Some(&reg(false)), false), Pre::Term(4242), "대화형은 그 터미널에 Esc");
    assert_eq!(pre_route(false, Some(&reg(false)), true), Pre::No(why::WINDOWS_TERM), "Windows 터미널에는 넣을 길이 없다");
    assert_eq!(pre_route(true, Some(&reg(true)), false), Pre::No(why::CODEX), "Codex 는 아직 막는다");
    assert_eq!(pre_route(false, None, false), Pre::No(why::GONE), "등록부에 살아 있는 프로세스가 없으면 멈출 것이 없다");
}

#[test]
fn escape_only_while_busy_and_without_dialog() {
    assert_eq!(escape_ok(&busy_screen()), Ok(()));
    assert_eq!(escape_ok(&idle_screen()), Err(why::IDLE), "쉬는 화면에 Esc 를 보내지 않는다(거듭 누르면 되감기 목록)");
    assert_eq!(escape_ok(&confirm_screen()), Err(why::CONFIRM), "확인 창의 Esc 는 '거부'다 — 일하는 표시가 있어도 보내지 않는다");
    assert_eq!(escape_ok(""), Err(why::IDLE));
}

#[test]
fn busy_reads_only_the_bottom_of_the_screen() {
    // 대화 글 위쪽에 같은 말이 있어도 아래 25줄에 없으면 일하는 중이 아니다
    let mut raw = String::from("사용 설명: esc to interrupt 를 누르면 멈춘다\n");
    for i in 0..30 {
        raw.push_str(&format!("줄 {i}\n"));
    }
    raw.push_str(&idle_screen());
    assert!(!busy(&raw));
    assert!(busy(&busy_screen()), "제어 글이 끼어 있어도 읽는다");
    assert!(busy("✻ Working… (ESC TO INTERRUPT)"), "대소문자 무관");
}

#[test]
fn busy_ignores_blank_rows_below_short_content() {
    // 36줄 창에 내용이 위쪽 몇 줄뿐이면 capture-pane 끝에 빈 줄(공백만 있는 줄 포함)이 수십 줄 붙는다
    let mut tall = busy_screen();
    for i in 0..32 {
        tall.push_str(if i % 3 == 0 { "   \n" } else { "\n" });
    }
    assert!(busy(&tall), "끝의 빈 줄을 떼고 아래 25줄을 본다");
    assert_eq!(escape_ok(&tall), Ok(()));
    let mut tall_idle = idle_screen();
    tall_idle.push_str(&"\n".repeat(32));
    assert!(!busy(&tall_idle), "빈 줄을 떼도 쉬는 화면은 쉬는 화면");
    let mut tall_confirm = confirm_screen();
    tall_confirm.push_str(&"\n".repeat(32));
    assert_eq!(escape_ok(&tall_confirm), Err(why::CONFIRM), "높은 창의 확인 창도 그대로 막는다");
    // 빈 줄을 뗀 뒤에도 일하는 표시가 25줄 밖이면 여전히 아니다(위쪽 대화 글로 오판하지 않는다)
    let mut old = busy_screen();
    for i in 0..30 {
        old.push_str(&format!("줄 {i}\n"));
    }
    old.push_str(&"\n".repeat(20));
    assert!(!busy(&old));
    assert!(!busy("\n\n\n"), "빈 화면");
}

#[test]
fn marks_add_dedupe_and_cap() {
    let a = add_mark(None, 7, "2026-11-09T00:00:00Z", 3);
    assert_eq!(parse_marks(Some(&a)), vec![Mark { turn_id: 7, at: "2026-11-09T00:00:00Z".into() }]);
    let b = add_mark(Some(&a), 8, "t2", 3);
    let c = add_mark(Some(&b), 7, "t3", 3);
    assert_eq!(parse_marks(Some(&c)).iter().map(|m| (m.turn_id, m.at.as_str())).collect::<Vec<_>>(), vec![(8, "t2"), (7, "t3")], "같은 요청은 새 시각으로 맨 뒤에");
    let d = add_mark(Some(&add_mark(Some(&c), 9, "t4", 3)), 10, "t5", 3);
    assert_eq!(parse_marks(Some(&d)).iter().map(|m| m.turn_id).collect::<Vec<_>>(), vec![7, 9, 10], "상한을 넘으면 오래된 것부터 버린다");
}

#[test]
fn marks_parse_tolerates_garbage() {
    assert!(parse_marks(None).is_empty());
    assert!(parse_marks(Some("not json")).is_empty());
    assert!(parse_marks(Some("{\"a\":1}")).is_empty());
    assert_eq!(parse_marks(Some("[[1,\"x\"],[\"bad\",\"y\"],[2],[3,\"z\"]]")).iter().map(|m| m.turn_id).collect::<Vec<_>>(), vec![1, 3]);
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    for (sid, agent) in [("s1", None), ("s2", Some("codex"))] {
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at, agent) VALUES (?1, '/tmp/p', '2026-11-09T00:00:00Z', '2026-11-09T00:00:00Z', ?2)",
            params![sid, agent],
        )
        .unwrap();
    }
    for (sid, seq, status) in [("s1", 1, "done"), ("s1", 2, "running"), ("s1", 3, "waiting"), ("s1", 4, "background"), ("s2", 1, "running")] {
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES (?1, ?2, ?3, '2026-11-09T00:00:00Z', 'x', ?4)",
            params![sid, format!("{sid}-{seq}"), seq, status],
        )
        .unwrap();
    }
    c
}

fn id_of(c: &Connection, sid: &str, seq: i64) -> i64 {
    c.query_row("SELECT id FROM turn WHERE session_id = ?1 AND seq = ?2", params![sid, seq], |r| r.get(0)).unwrap()
}

#[test]
fn only_running_turns_of_that_session_can_be_stopped() {
    let c = mem();
    assert_eq!(check_turn(&c, "s1", id_of(&c, "s1", 1)), Err(why::NOT_RUNNING), "끝난 요청");
    assert_eq!(check_turn(&c, "s1", id_of(&c, "s1", 2)), Ok(()));
    assert_eq!(check_turn(&c, "s1", id_of(&c, "s1", 3)), Ok(()), "허용 대기도 멈출 수 있다");
    assert_eq!(check_turn(&c, "s1", id_of(&c, "s1", 4)), Ok(()), "백그라운드 작업만 남은 요청");
    assert_eq!(check_turn(&c, "s1", id_of(&c, "s2", 1)), Err(why::NOT_RUNNING), "다른 세션의 요청 ID 로는 못 멈춘다");
    assert_eq!(check_turn(&c, "s1", 99_999), Err(why::NOT_RUNNING));
    assert!(!is_codex(&c, "s1"));
    assert!(is_codex(&c, "s2"));
}

#[test]
fn marks_are_listed_per_session_and_survive_reopen() {
    let c = mem();
    let (a, b) = (id_of(&c, "s1", 2), id_of(&c, "s2", 1));
    record(&c, a, "2026-11-09T01:00:00Z").unwrap();
    record(&c, b, "2026-11-09T01:00:01Z").unwrap();
    assert_eq!(marks_of(&c, "s1"), vec![Mark { turn_id: a, at: "2026-11-09T01:00:00Z".into() }]);
    assert_eq!(marks_of(&c, "s2").len(), 1);
    assert!(marked(&c, a) && marked(&c, b));
    assert!(!marked(&c, id_of(&c, "s1", 1)));
    // 앱을 다시 켜도(같은 DB) 남는다 — meta 에 있다
    assert!(db::get_meta(&c, MARK_KEY).is_some_and(|v| v.contains(&a.to_string())));
}
