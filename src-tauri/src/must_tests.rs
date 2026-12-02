//! must.rs 시험 — 반드시 답해야 할 사항이 **답이 전달되거나 사람이 명시적으로 닫기 전까지** 남는지, 저절로 닫히는 경우(세션 끝 · /clear ·
//! 터미널의 다음 요청 · 훅 요청 끝)와 그 까닭, 읽음·모두 읽음·보관·정리가 지우지 못함, [답하지 않겠습니다]의 효과(훅 deny · 고정 문구 한 줄 ·
//! 알리지 않고 닫기), 사유 가림, 밀린 작업(대기열에서 들어간 새 요청 20개)·여러 세션 동시 미해결.
//! 실제 모델·세션·사용자 데이터 폴더를 쓰지 않는다(메모리 DB · 임시 폴더 — 전달 경로 판정은 시험 실행의 가짜 HOME 을 본다).

use super::*;
use rusqlite::params;

const S1: &str = "0f0e0d0c-0000-4000-8000-0000000000b1";
const S2: &str = "0f0e0d0c-0000-4000-8000-0000000000b2";
/// 시험의 "지금"(요청 시각들보다 뒤)
const NOW: i64 = 1_791_000_000_000; // 2026-10-03

fn iso(ms_: i64) -> String {
    time::iso_from_ms(ms_)
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    // 기능을 켠 때를 시험 기록보다 앞으로
    db::set_meta(&c, SINCE_KEY, &iso(NOW - 30 * 86_400_000)).unwrap();
    for (sid, name) in [(S1, "결제 리팩터링"), (S2, "문서 사이트")] {
        c.execute(
            "INSERT INTO session (id, project_dir, live_name, live_status, first_at, last_at) VALUES (?1, '/w/x', ?2, 'idle', ?3, ?3)",
            params![sid, name, iso(NOW - 3_600_000)],
        )
        .unwrap();
    }
    c
}

/// 끝난 요청 하나 — 반환: 요청 id
fn turn(c: &Connection, sid: &str, seq: i64, at: i64, origin: &str, response: &str, needs_input: bool) -> i64 {
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, response_text, needs_input, ended_at, last_activity_at)
         VALUES (?1, ?2, ?3, ?4, ?5, '요청', 'done', ?6, ?7, ?8, ?8)",
        params![sid, format!("u-{sid}-{seq}"), seq, origin, iso(at), response, needs_input as i64, iso(at + 60_000)],
    )
    .unwrap();
    c.last_insert_rowid()
}

const ASK: &str = "두 가지 방법이 있습니다.\n\n1. 한도 표를 늘린다\n2. 새 표를 만든다\n\n어느 쪽으로 할까요?";

fn keys(items: &[Item]) -> Vec<String> {
    items.iter().map(|i| i.key.clone()).collect()
}

fn closed_how(c: &Connection, sid: &str, turn_id: i64) -> Option<&'static str> {
    session_view(c, sid, NOW).closed.iter().find(|x| x.turn_id == Some(turn_id)).map(|x| x.how)
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-must-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ── 열림 · 닫힘 ─────────────────────────────────────────────────────────────

#[test]
fn text_question_opens_and_survives_read_read_all_archive_and_tidy() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let items = open_items(&c, NOW);
    assert_eq!(keys(&items), vec![format!("t:{t}")]);
    assert_eq!((items[0].kind, items[0].summary.as_str(), items[0].latest, items[0].seq), ("text", "어느 쪽으로 할까요?", true, Some(1)));
    assert_eq!(items[0].session_name, "결제 리팩터링");
    // 자동 읽음(화면에 보임) · 모두 읽음 · 보관 · 고정 · 별표 — 어느 것도 닫지 않는다
    crate::api::mark_read_on(&c, &[t]).unwrap();
    crate::api::mark_session_read_on(&c, S1).unwrap();
    crate::archive::set_archived(&c, &[S1.to_string()], true).unwrap();
    c.execute("UPDATE turn SET starred = 1 WHERE id = ?1", params![t]).unwrap();
    let after = open_items(&c, NOW);
    assert_eq!(keys(&after), vec![format!("t:{t}")], "읽음·보관이 반드시 답해야 할 사항을 지웠다");
    assert!(after[0].archived, "보관한 세션의 항목은 남고 보관 표시만");
    assert_eq!(count(&c, NOW), 1);
    // 목록 정리는 열린 항목이 있는 세션을 후보에서 뺀다(읽음·조용함 조건을 다 맞춰도)
    crate::archive::set_archived(&c, &[S1.to_string()], false).unwrap();
    c.execute("UPDATE session SET live_status = NULL, last_at = ?2 WHERE id = ?1", params![S1, iso(NOW - 60 * 86_400_000)]).unwrap();
    c.execute("UPDATE turn SET prompt_at = ?2, ended_at = ?2, last_activity_at = ?2 WHERE id = ?1", params![t, iso(NOW - 2 * 86_400_000)]).unwrap();
    assert!(!crate::archive::tidy_candidates(&c, true, None).unwrap().contains(&S1.to_string()), "정리 후보에 들어갔다");
    let st = crate::archive::stats(&c);
    assert_eq!(st.tidy_short, crate::archive::tidy_candidates(&c, true, None).unwrap().len() as i64, "제안 수와 실제 정리 수가 같다");
    assert_eq!(open_sessions(&c, NOW).into_iter().collect::<Vec<_>>(), vec![S1.to_string()]);
}

/// 밀린 작업: 작업이 밀려 대기열의 말(앱·폰·예약)로 새 요청이 20개 쌓여도 앞 요청의 물음은 남는다 — "이전 요청 #1 의 답 필요"
#[test]
fn twenty_queued_requests_do_not_bury_the_question() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 3_600_000, "human", ASK, true);
    for i in 0..20 {
        let origin = ["inbox", "sched", "peer", "channel"][i % 4];
        turn(&c, S1, 2 + i as i64, NOW - 3_000_000 + i as i64 * 60_000, origin, "작업했습니다.", false);
    }
    let items = open_items(&c, NOW);
    assert_eq!(keys(&items), vec![format!("t:{t}")]);
    assert!(!items[0].latest, "마지막 요청이 아니다 — 화면은 '이전 요청 #1 의 답 필요'");
    assert_eq!(items[0].seq, Some(1));
    // 목록: 이 세션이 맨 위(고정보다 위), 미리보기 대신 묻는 줄
    c.execute("UPDATE session SET pinned = 1 WHERE id = ?1", params![S2]).unwrap();
    turn(&c, S2, 1, NOW - 60_000, "human", "끝났습니다.", false);
    let list = crate::api::list_sessions_for(&c, "all", "", false).unwrap();
    let v = serde_json::to_value(&list).unwrap();
    assert_eq!(v[0]["id"], S1, "반드시 답해야 할 세션이 고정·최근 세션보다 위");
    assert_eq!((v[0]["must"].as_i64(), v[0]["must_ask"].as_str()), (Some(1), Some("어느 쪽으로 할까요?")));
    assert_eq!(v[1]["must"].as_i64(), Some(0));
    // 폰 목록은 순서·필드 그대로(운영 코노티 호환 — 고정 먼저)
    let phone = serde_json::to_value(crate::api::list_sessions_on(&c, "all", "").unwrap()).unwrap();
    assert_eq!(phone[0]["id"], S2);
    // 읽어서 확인 필요 수가 0 이어도 PC 의 "확인 필요"에 남는다
    crate::api::mark_session_read_on(&c, S1).unwrap();
    let att = serde_json::to_value(crate::api::list_sessions_for(&c, "attention", "", false).unwrap()).unwrap();
    assert_eq!(att.as_array().unwrap().iter().filter(|s| s["id"] == S1).count(), 1);
    assert_eq!(crate::api::counts_of(&c).must, 1);
    assert_eq!(crate::api::counts_on(&c).must, 0, "폰 개수엔 싣지 않는다");
}

#[test]
fn several_sessions_are_listed_oldest_first() {
    let c = mem();
    let a = turn(&c, S2, 1, NOW - 7_200_000, "human", "배포할까요?", true);
    let b = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let d = tmp("multi");
    let r = make_hook(&d, "allow", "Bash", r#"{"command":"cargo publish"}"#, S1, NOW - 1_800_000);
    prompt::tick(&c, &d, NOW - 1_800_000 + 100, &|_| true);
    let items = open_items(&c, NOW);
    assert_eq!(keys(&items), vec![format!("t:{a}"), format!("p:{}", r.id), format!("t:{b}")], "오래 기다린 것 먼저");
    assert_eq!(items[1].summary, "Bash 실행 허용");
    let per = by_session(&items);
    assert_eq!(per[S1].0, 2);
    assert_eq!(per[S2], (1, "배포할까요?".to_string()));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn closes_only_when_answer_is_delivered() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let rid = |c: &Connection, state: &str, at: i64| {
        c.execute(
            "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, received_at, state, device, quote) VALUES (?1, ?2, ?3, 'text', '답', ?4, ?5, 'desktop', 'response')",
            params![format!("dk{at}"), t, S1, iso(at), state],
        )
        .unwrap();
    };
    // 물음보다 먼저 쓴 말(작업 중에 그 요청에 단 답장)은 답이 아니다
    rid(&c, "delivered", NOW - 590_000);
    assert_eq!(count(&c, NOW), 1);
    // 보냈지만 전달 대기 — 열려 있고 "전달 대기"
    rid(&c, "delivering", NOW - 100_000);
    let it = open_items(&c, NOW);
    assert!(it[0].sending);
    // 보내지 못함 — 열림 그대로(다시 보낸다)
    c.execute("UPDATE conoti_reply SET state = 'rejected' WHERE received_at = ?1", params![iso(NOW - 100_000)]).unwrap();
    assert!(!open_items(&c, NOW)[0].sending);
    // 전달됨 → 닫힘(까닭: 답)
    c.execute("UPDATE conoti_reply SET state = 'delivered', delivered_at = ?2 WHERE received_at = ?1", params![iso(NOW - 100_000), iso(NOW - 90_000)]).unwrap();
    assert_eq!(count(&c, NOW), 0);
    assert_eq!(closed_how(&c, S1, t), Some("answer"));
    // 보낸 말 줄을 지워도 전달을 본 답이면 닫힘 그대로
    c.execute("DELETE FROM conoti_reply", []).unwrap();
    c.execute(
        "INSERT INTO prompt (id, session_id, turn_id, kind, source, state, decision, created_at, delivered_at) VALUES ('p1', ?1, ?2, 'choice', 'text', 'answered', 'answer', ?3, ?3)",
        params![S1, t, iso(NOW - 90_000)],
    )
    .unwrap();
    assert_eq!(closed_how(&c, S1, t), Some("answer"));
}

#[test]
fn closes_by_itself_on_session_end_clear_or_terminal_reply_with_the_reason() {
    // 세션 끝(SessionEnd)
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    // 물음보다 먼저 끝난 기록(옛 SessionEnd)은 닫지 않는다
    c.execute("UPDATE session SET ended_at = ?2 WHERE id = ?1", params![S1, iso(NOW - 9_000_000)]).unwrap();
    assert_eq!(count(&c, NOW), 1);
    c.execute("UPDATE session SET ended_at = ?2, end_reason = 'prompt_input_exit' WHERE id = ?1", params![S1, iso(NOW - 300_000)]).unwrap();
    assert_eq!((count(&c, NOW), closed_how(&c, S1, t)), (0, Some("end")));
    // 한 번 닫히면 그대로다(판정 저장) — 세션 끝 표시가 바뀌어도 다시 열지 않는다
    c.execute("UPDATE session SET ended_at = NULL WHERE id = ?1", params![S1]).unwrap();
    assert_eq!((count(&c, NOW), closed_how(&c, S1, t)), (0, Some("end")));
    // /clear
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    c.execute("UPDATE session SET cleared_at = ?2 WHERE id = ?1", params![S1, iso(NOW - 200_000)]).unwrap();
    assert_eq!(closed_how(&c, S1, t), Some("clear"));
    // 터미널에서 친 다음 요청(물음이 끝난 뒤 시작) — 까닭에 그 요청 번호
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    turn(&c, S1, 2, NOW - 400_000, "inbox", "작업했습니다.", false);
    assert_eq!(count(&c, NOW), 1, "앱이 넣은 말은 닫지 않는다");
    turn(&c, S1, 3, NOW - 300_000, "human", "A안으로 했습니다.", false);
    let v = session_view(&c, S1, NOW);
    let x = v.closed.iter().find(|x| x.turn_id == Some(t)).unwrap();
    assert_eq!((x.how, x.next_seq), ("terminal", Some(3)));
    assert!(v.items.is_empty());
}

/// 물음을 낸 실행 중에 대기열로 넣은 요청(물음보다 먼저 시작 · 같은 실행에 흡수돼 끝 시각이 같다)이 바로 다음 요청이어도, 물음이 끝난 뒤에 친
/// 요청이 있으면 닫힌다 — 바로 다음 요청 하나만 보던 때는 "이전 요청 #N 의 답 필요"가 그 뒤 답을 쳐도 몇 시간씩 남았다
#[test]
fn queued_request_started_before_the_question_does_not_keep_it_open_after_a_later_reply() {
    let c = mem();
    let t = turn(&c, S1, 2, NOW - 3_600_000, "human", ASK, true);
    let q = turn(&c, S1, 3, NOW - 3_598_000, "human", ASK, true);
    let end = iso(NOW - 2_000_000);
    c.execute("UPDATE turn SET ended_at = ?2, last_activity_at = ?2 WHERE id IN (?1, ?3)", params![t, end, q]).unwrap();
    // 대기열 요청은 답이 아니다 — 둘 다 열려 있다
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{t}"), format!("t:{q}")]);
    // 앱이 넣은 말은 여전히 답이 아니다
    turn(&c, S1, 4, NOW - 1_500_000, "inbox", "작업했습니다.", false);
    assert_eq!(count(&c, NOW), 2);
    // 물음이 끝난 뒤 터미널에서 친 요청 — 두 물음 모두 그 요청으로 닫힌다
    turn(&c, S1, 5, NOW - 1_000_000, "human", "지워 주세요.", false);
    assert_eq!(count(&c, NOW), 0, "대기열 요청 뒤의 답이 물음을 닫지 못했다");
    let v = session_view(&c, S1, NOW);
    for id in [t, q] {
        let x = v.closed.iter().find(|x| x.turn_id == Some(id)).unwrap();
        assert_eq!((x.how, x.next_seq), ("terminal", Some(5)));
    }
    // 닫힘은 저장된다 — 그 요청이 숨겨져도 다시 열지 않는다
    c.execute("UPDATE turn SET hidden = 1 WHERE seq = 5 AND session_id = ?1", params![S1]).unwrap();
    assert_eq!(count(&c, NOW), 0);
}

#[test]
fn questions_before_the_feature_started_are_not_counted() {
    let c = mem();
    db::set_meta(&c, SINCE_KEY, &iso(NOW - 60_000)).unwrap();
    turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    assert_eq!(count(&c, NOW), 0, "옛 기록이 한꺼번에 '!' 가 되지 않는다");
    // 마이그레이션은 처음 한 번만 시각을 남긴다
    let fresh = Connection::open_in_memory().unwrap();
    db::migrate(&fresh).unwrap();
    let first = db::get_meta(&fresh, SINCE_KEY).unwrap();
    db::migrate(&fresh).unwrap();
    assert_eq!(db::get_meta(&fresh, SINCE_KEY).unwrap(), first);
}

// ── [답하지 않겠습니다] ───────────────────────────────────────────────────────

#[test]
fn decline_text_sends_the_fixed_line_as_a_reply_and_records_who_when_why() {
    let c = mem();
    let d = tmp("decline-text");
    let t = turn(&c, S1, 4, NOW - 600_000, "human", ASK, true);
    let out = decline(&c, &d, S1, &format!("t:{t}"), true, Some("  지금은\n정하지 않음 "), None, NOW).unwrap();
    assert_eq!(out["how"], "decline");
    assert_eq!(out["reason"], "지금은 정하지 않음", "사유는 한 줄로");
    // 기존 답장 경로(그 결과에 답장)로 고정 문구 한 줄 — 앱이 아는 다른 말은 싣지 않는다
    let (text, quote, turn_id, device, state): (String, String, i64, String, String) = c
        .query_row("SELECT text, quote, turn_id, device, state FROM conoti_reply", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap();
    assert_eq!((text.as_str(), quote.as_str(), turn_id, device.as_str(), state.as_str()), (DECLINE_NOTE, "response", t, "desktop", "delivering"));
    assert!(!text.contains("정하지 않음"), "사유는 세션에 보내지 않는다");
    // 닫힘 + 이력(누가 · 언제 · 사유 · 알림 줄 상태)
    assert_eq!(count(&c, NOW), 0);
    let x = session_view(&c, S1, NOW).closed.into_iter().find(|x| x.turn_id == Some(t)).unwrap();
    assert_eq!((x.how, x.reason.as_deref(), x.by.as_deref(), x.delivery.as_deref()), ("decline", Some("지금은 정하지 않음"), Some("desktop"), Some("delivering")));
    assert!(x.at.is_some());
    // 두 번째 누름은 거절(알림이 두 번 가지 않는다)
    assert!(decline(&c, &d, S1, &format!("t:{t}"), true, None, None, NOW).is_err());
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM conoti_reply", [], |r| r.get(0)).unwrap(), 1);
    // 그 알림 줄이 전달돼도 까닭은 "답"이 아니라 "답하지 않기"
    c.execute("UPDATE conoti_reply SET state = 'delivered'", []).unwrap();
    assert_eq!(closed_how(&c, S1, t), Some("decline"));
    let _ = std::fs::remove_dir_all(&d);
}

/// 오탐 · 터미널에서 이미 답함 — 세션에 아무것도 보내지 않고 한 번에 닫는다
#[test]
fn quiet_close_sends_nothing() {
    let c = mem();
    let d = tmp("quiet");
    let t = turn(&c, S1, 1, NOW - 600_000, "human", "정리했습니다. 이대로 진행할까요?", true);
    let out = decline(&c, &d, S1, &format!("t:{t}"), false, Some("질문이 아님"), None, NOW).unwrap();
    assert_eq!((out["how"].as_str(), out["note"].as_str()), (Some("quiet"), Some(QUIET_NOTE)));
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM conoti_reply", [], |r| r.get(0)).unwrap(), 0);
    assert_eq!((count(&c, NOW), closed_how(&c, S1, t)), (0, Some("quiet")));
    // 다른 세션의 항목은 남이 닫을 수 없다
    let other = turn(&c, S2, 1, NOW - 600_000, "human", ASK, true);
    assert!(decline(&c, &d, S1, &format!("t:{other}"), false, None, None, NOW).is_err());
    assert_eq!(count(&c, NOW), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn reasons_are_one_masked_line() {
    assert_eq!(clean_reason(None), None);
    assert_eq!(clean_reason(Some(" \n\t ")), None);
    assert_eq!(clean_reason(Some("a\nb\r\n  c")).as_deref(), Some("a b c"));
    // 민감해 보이는 낱말(답 카드의 민감 칸과 같은 판정)이 있으면 값처럼 보이는 낱말만 가린다(낱말만 있는 사유는 그대로)
    for s in ["연봉은 말하기 싫음", "비밀번호 바꿔야 해서", "토큰 만료", "주민센터 서류 대기", "pw 정책 확인 중", "OTP 기기 분실", "API 키 교체 일정 때문"] {
        assert_eq!(clean_reason(Some(s)).as_deref(), Some(s), "{s}");
    }
    assert_eq!(clean_reason(Some("my PIN is 0420")).as_deref(), Some("my PIN is [가림]"));
    assert_eq!(clean_reason(Some("비번은 hunter2 였음")).as_deref(), Some("비번은 [가림] 였음"));
    assert_eq!(clean_reason(Some("pw=Passw0rd 로 바꿈")).as_deref(), Some("[가림] 로 바꿈"));
    // 비밀 꼴 · 긴 숫자열은 그 부분만
    let r = clean_reason(Some(concat!("키 sk-", "ant-abcdefghijklmnopqrstuvwxyz0123 는 못 줌"))).unwrap();
    assert!(!r.contains("abcdefghijklmnop") && r.contains("[가림]"), "{r}");
    let r = clean_reason(Some("계정 1234-5678-9012 확인 필요, 3일 뒤")).unwrap();
    assert_eq!(r, "계정 [숫자 가림] 확인 필요, 3일 뒤");
    assert_eq!(clean_reason(Some("2026년 10월 결정")).as_deref(), Some("2026년 10월 결정"), "짧은 숫자는 그대로");
    let long = "가".repeat(300);
    assert_eq!(clean_reason(Some(&long)).unwrap().chars().count(), REASON_MAX + 1, "200자 + 줄임표");
}

// ── 훅 요청(허용 확인 · 질문 도구) ────────────────────────────────────────────

fn make_hook(dir: &std::path::Path, kind: &str, tool: &str, input: &str, sid: &str, created: i64) -> prompt::Req {
    let id = crate::relay::hex(&crate::relay::random::<16>());
    let canonical = prompt::canonical(kind, tool, input, "/w/shop", sid, "");
    let r = prompt::Req {
        v: 1,
        digest: prompt::digest_of(&canonical),
        id: id.clone(),
        nonce: crate::relay::hex(&crate::relay::random::<32>()),
        canonical,
        kind: kind.into(),
        session_id: sid.into(),
        tool_name: tool.into(),
        tool_use_id: String::new(),
        mode: Some("default".into()),
        cwd: "/w/shop".into(),
        transcript_path: None,
        transcript_start: None,
        agent_id: None,
        agent_type: None,
        agent_shape: None,
        hook_pid: 4242,
        claude_pid: None,
        created_ms: created,
        expires_ms: created + 12 * 3_600_000,
        suggestions: None,
    };
    prompt::write_atomic(&prompt::file(dir, &id, "req"), &serde_json::to_vec(&r).unwrap()).unwrap();
    r
}

const ASK_TOOL: &str = r#"{"questions":[{"question":"어느 쪽으로 할까요?","header":"방식","options":[{"label":"A안"},{"label":"B안"}],"multiSelect":false}]}"#;

#[test]
fn decline_hook_requests_answers_the_hook_with_deny_and_keeps_the_reason() {
    for (kind, tool, input) in [("allow", "Bash", r#"{"command":"rm -rf build"}"#), ("choice", "AskUserQuestion", ASK_TOOL)] {
        let c = mem();
        let d = tmp(&format!("hook-{kind}"));
        let r = make_hook(&d, kind, tool, input, S1, NOW - 60_000);
        prompt::tick(&c, &d, NOW - 59_000, &|_| true);
        assert_eq!(keys(&open_items(&c, NOW)), vec![format!("p:{}", r.id)]);
        let key = format!("p:{}", r.id);
        // 알리지 않고 닫기는 없다(세션이 앱의 답을 기다린다 — 터미널로 넘기려면 [터미널에서 답하기])
        assert!(decline(&c, &d, S1, &key, false, None, Some(&r.digest), NOW).is_err());
        // 화면에 보인 것과 다른 digest 는 거절
        assert!(decline(&c, &d, S1, &key, true, None, Some(&"0".repeat(64)), NOW).is_err());
        let out = decline(&c, &d, S1, &key, true, Some("계좌 비밀번호 4321 이라서"), Some(&r.digest), NOW).unwrap();
        assert_eq!(out["reason"], "계좌 비밀번호 [가림] 이라서", "사유 가림 — 값만");
        let (state, decision): (String, String) = c.query_row("SELECT state, decision FROM prompt WHERE id = ?1", params![r.id], |x| Ok((x.get(0)?, x.get(1)?))).unwrap();
        assert_eq!((state.as_str(), decision.as_str()), ("answered", "decline"));
        // 응답 파일 → 훅의 출력은 deny + 고정 문구(질문 도구도 deny 로)
        let res = match prompt::read_res(&d, &r.id) {
            Some(Ok(x)) => x,
            _ => panic!("응답 파일"),
        };
        assert_eq!((res.decision.as_str(), res.answers.is_none()), ("decline", true));
        let out = crate::prompt_hook::decide(&r, &res, input).unwrap().unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v, json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "deny", "message": DECLINE_NOTE}}}));
        assert!(!out.contains("updatedPermissions") && !out.contains("\"allow\""));
        // 닫힘 · 기록(카드가 2분 동안 사유를 보인다)
        assert!(open_items(&c, NOW).is_empty());
        let x = session_view(&c, S1, NOW).closed.into_iter().find(|x| x.prompt_id.as_deref() == Some(r.id.as_str())).unwrap();
        assert_eq!((x.how, x.reason.as_deref()), ("decline", Some("계좌 비밀번호 [가림] 이라서")));
        // 두 번째 누름 · 다른 결정은 거절
        assert!(decline(&c, &d, S1, &key, true, None, Some(&r.digest), NOW).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// 훅 대기가 이미 끝난 요청(시간 초과·세션 끝)은 세션에 전달할 수 없다 — 거절되고 기록도 남기지 않는다(카드가 "전달할 수 없음")
#[test]
fn decline_after_the_hook_stopped_waiting_is_refused() {
    let c = mem();
    let d = tmp("hook-gone");
    let r = make_hook(&d, "allow", "Bash", r#"{"command":"ls"}"#, S1, NOW - 60_000);
    prompt::tick(&c, &d, NOW - 59_000, &|_| true);
    // 훅이 끝남(요청 파일 없음)
    let _ = std::fs::remove_file(prompt::file(&d, &r.id, "req"));
    let e = decline(&c, &d, S1, &format!("p:{}", r.id), true, None, Some(&r.digest), NOW).unwrap_err();
    assert!(e.contains("터미널에서만"), "{e}");
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM must_close", [], |x| x.get(0)).unwrap(), 0);
    // 훅 프로세스가 사라지면 다음 틱이 만료로 닫는다(자동 해소 — 카드에 까닭)
    prompt::tick(&c, &d, NOW, &|_| false);
    assert!(open_items(&c, NOW).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

// ── 터미널 확인 창(wait) ─────────────────────────────────────────────────────

#[test]
fn terminal_only_waits_are_listed_once_and_close_quietly() {
    let c = mem();
    let d = tmp("wait");
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, last_activity_at) VALUES (?1, 'w1', 1, 'human', ?2, '계획 세워 줘', 'waiting', ?2)",
        params![S1, iso(NOW - 300_000)],
    )
    .unwrap();
    let t = c.last_insert_rowid();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 1, 'tool', 'ExitPlanMode', '계획')", params![t]).unwrap();
    c.execute("UPDATE session SET notify_at = ?2 WHERE id = ?1", params![S1, iso(NOW - 290_000)]).unwrap();
    let it = open_items(&c, NOW);
    assert_eq!((keys(&it), it[0].kind, it[0].summary.as_str()), (vec![format!("w:{t}:1")], "wait", "계획 승인 — 터미널에서 답하기"));
    // 세션에 알릴 길이 없다 — 알리기는 거절, 알리지 않고 닫기만
    assert_eq!(decline(&c, &d, S1, &format!("w:{t}:1"), true, None, None, NOW).unwrap_err(), WAIT_NOTE);
    decline(&c, &d, S1, &format!("w:{t}:1"), false, None, None, NOW).unwrap();
    assert!(open_items(&c, NOW).is_empty());
    // 같은 확인 창에 오는 알림(쉼 알림 등)으로는 다시 열지 않는다(알리지 않고 닫은 것을 지킨다)
    c.execute("UPDATE session SET notify_at = ?2 WHERE id = ?1", params![S1, iso(chrono::Utc::now().timestamp_millis() + 60_000)]).unwrap();
    assert!(open_items(&c, NOW).is_empty(), "닫은 확인 창이 알림으로 다시 열렸다");
    // 같은 요청 안에서 다음 도구가 다시 확인 창을 띄우면(터미널에서 첫 창에 답한 뒤 다음 도구 호출) 새 '!' 다 — 숨기지 않는다
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 2, 'text', NULL, '계획 승인됨')", params![t]).unwrap();
    assert!(open_items(&c, NOW).is_empty(), "도구가 아닌 단계로는 다시 열지 않는다");
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 3, 'tool', 'Bash', 'rm -rf build')", params![t]).unwrap();
    let again = open_items(&c, NOW);
    assert_eq!((keys(&again), again[0].summary.as_str()), (vec![format!("w:{t}:3")], "Bash 승인 — 터미널에서 답하기"), "같은 요청의 두 번째 확인 창이 숨겨졌다");
    decline(&c, &d, S1, &format!("w:{t}:3"), false, None, None, NOW).unwrap();
    assert!(open_items(&c, NOW).is_empty());
    let steps: Vec<Option<i64>> = c.prepare("SELECT step FROM must_close WHERE kind = 'wait' ORDER BY at, step").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
    assert_eq!(steps, vec![Some(1), Some(3)], "닫을 때 기다리던 도구 단계");
    // 단계를 남기기 전 판이 쓴 기록(step NULL)은 그 요청 전체를 닫은 것으로 본다
    c.execute("UPDATE must_close SET step = NULL WHERE kind = 'wait'", []).unwrap();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 4, 'tool', 'Edit', 'a.rs')", params![t]).unwrap();
    assert!(open_items(&c, NOW).is_empty(), "옛 판의 닫힘 기록");
    // 같은 세션의 다음 요청이 확인 창을 띄우면 새 항목이다
    c.execute("UPDATE turn SET status = 'done' WHERE id = ?1", params![t]).unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, last_activity_at) VALUES (?1, 'w2', 2, 'human', ?2, '배포해 줘', 'waiting', ?2)",
        params![S1, iso(NOW - 100_000)],
    )
    .unwrap();
    let t2 = c.last_insert_rowid();
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("w:{t2}:-1")], "도구 단계가 없는 확인 창");
    // 앱이 받은 훅 요청이 있는 세션은 그 카드가 맡는다(두 번 세지 않는다)
    let r = make_hook(&d, "allow", "Bash", r#"{"command":"ls"}"#, S1, NOW - 10_000);
    prompt::tick(&c, &d, NOW - 9_000, &|_| true);
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("p:{}", r.id)]);
    // 꺼진 세션의 남은 '대기'는 세지 않는다
    let _ = std::fs::remove_file(prompt::file(&d, &r.id, "req"));
    prompt::tick(&c, &d, NOW + 30_000, &|_| false);
    c.execute("UPDATE session SET live_status = NULL WHERE id = ?1", params![S1]).unwrap();
    assert!(open_items(&c, NOW + 60_000).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// 실사고 — 본 에이전트의 마지막 Bash 는 끝났고 백그라운드 하위 에이전트가 Computer Use 앱 허용 창을 띄웠다. 0.13.0 은 "Bash 승인"과
/// "훅 미설치 · 계획 승인 · 받지 않는 질문 꼴"을 보였다 — 이제 하위 에이전트·창 종류·까닭을 보이고, 닫기 열쇠(본 기록의 도구 단계)는 그대로다
#[test]
fn terminal_wait_names_the_subagent_dialog_and_its_cause() {
    let c = mem();
    let d = tmp("wait-cause");
    let main = d.join(format!("{S1}.jsonl"));
    let line = |v: serde_json::Value| v.to_string();
    std::fs::write(
        &main,
        [
            line(json!({"type":"assistant","timestamp": iso(NOW - 200_000),"message":{"content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{}}]}})),
            line(json!({"type":"user","timestamp": iso(NOW - 199_000),"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_b","content":"ok"}]}})),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();
    let sub = crate::wait_cause::subagents_dir(&main);
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("agent-a1.jsonl"),
        line(json!({"type":"assistant","timestamp": iso(NOW - 100_000),"message":{"content":[{"type":"tool_use","id":"toolu_c","name":"mcp__computer-use__request_access","input":{}}]}})) + "\n",
    )
    .unwrap();
    std::fs::write(sub.join("agent-a1.meta.json"), r#"{"agentType":"desktop"}"#).unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, last_activity_at) VALUES (?1, 'w1', 156, 'human', ?2, '재설치해 줘', 'waiting', ?3)",
        params![S1, iso(NOW - 300_000), iso(NOW - 199_000)],
    )
    .unwrap();
    let t = c.last_insert_rowid();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 11, 'tool', 'Bash', '시트에 기록')", params![t]).unwrap();
    c.execute(
        "UPDATE session SET transcript_path = ?2, notify_at = ?3, notify_msg = 'Claude needs your permission' WHERE id = ?1",
        params![S1, main.to_str().unwrap(), iso(NOW - 94_000)],
    )
    .unwrap();
    let it = open_items(&c, NOW);
    assert_eq!(keys(&it), vec![format!("w:{t}:11")], "닫기 열쇠는 본 기록의 도구 단계 그대로");
    assert_eq!(
        (it[0].summary.as_str(), it[0].cause, it[0].agent.as_deref()),
        ("하위 에이전트(desktop) Computer Use 앱 허용 — PC 화면에서 직접 눌러야 합니다", Some("cu_access"), Some("desktop"))
    );
    // 화면에 가는 칸 — 확인 창 항목에만 있다
    let v = serde_json::to_value(&it[0]).unwrap();
    assert_eq!((v["cause"].as_str(), v["agent"].as_str()), (Some("cu_access"), Some("desktop")));
    // 허용 확인 훅이 없으면 일반 도구 창의 까닭은 no_hook — Computer Use 창은 훅과 무관하게 cu_access
    TEST_PERMIT_READY.with(|r| r.set(false));
    assert_eq!(open_items_fresh(&c, NOW)[0].cause, Some("cu_access"));
    std::fs::remove_dir_all(&sub).unwrap();
    // 하위 에이전트 기록이 사라졌다 — 본 기록은 읽히는데 결과를 기다리는 호출이 없다: 끝난 Bash 를 "Bash 승인"으로 보이지 않는다(0.14.0 — 메시지 승인 실사고)
    let plain = open_items_fresh(&c, NOW);
    assert_eq!((plain[0].summary.as_str(), plain[0].cause, plain[0].agent.as_deref()), ("확인 창 — 터미널에서 답하기", Some("unknown"), None));
    TEST_PERMIT_READY.with(|r| r.set(true));
    assert_eq!(open_items_fresh(&c, NOW)[0].cause, Some("unknown"));
    // 기록을 읽지 못하면 예전처럼 본 기록의 마지막 도구로(훅 없음 → no_hook · 있음 → no_request)
    c.execute("UPDATE session SET transcript_path = NULL WHERE id = ?1", params![S1]).unwrap();
    TEST_PERMIT_READY.with(|r| r.set(false));
    let none = open_items_fresh(&c, NOW);
    assert_eq!((none[0].summary.as_str(), none[0].cause), ("Bash 승인 — 터미널에서 답하기", Some("no_hook")));
    TEST_PERMIT_READY.with(|r| r.set(true));
    assert_eq!(open_items_fresh(&c, NOW)[0].cause, Some("no_request"));
    // 본문 물음·훅 요청 항목에는 까닭 칸이 없다(화면 규격 그대로)
    let text_item = serde_json::to_value(Item { cause: None, agent: None, wait_s: None, ..it[0].clone() }).unwrap();
    assert!(text_item.get("cause").is_none() && text_item.get("agent").is_none() && text_item.get("wait_s").is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// 실사고(10-22) — 백그라운드 하위 에이전트의 Bash 허용을 훅이 기다리다 앱을 껐다 켜서 넘겼다(`expired`). 터미널에는 확인 창이 그대로 떠 있고
/// 본 대화는 턴이 끝난 뒤 다른 세션의 말로 새 요청까지 돌았는데(요청 상태는 'waiting' 이 아님), '!' 에서 그 창이 사라졌다.
/// 이제 세션 등록부가 확인 창을 기다리는 동안(`live_status='waiting'`) 터미널 확인 창 항목으로 남고, 답하면 · 세션이 끝나면 빠진다.
/// 저장하지 않으므로 앱을 다시 켜도(새로 계산) 같은 항목이다
#[test]
fn subagent_dialog_handed_to_the_terminal_stays_until_the_terminal_answers() {
    let c = mem();
    let d = tmp("wait-registry");
    let main = d.join(format!("{S1}.jsonl"));
    let line = |v: serde_json::Value| v.to_string();
    std::fs::write(
        &main,
        [
            line(json!({"type":"assistant","timestamp": iso(NOW - 400_000),"message":{"content":[{"type":"tool_use","id":"toolu_ag","name":"Agent","input":{}}]}})),
            line(json!({"type":"user","timestamp": iso(NOW - 399_000),"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_ag","content":"started"}]}})),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();
    let sub = crate::wait_cause::subagents_dir(&main);
    std::fs::create_dir_all(&sub).unwrap();
    let agent_log = sub.join("agent-a9.jsonl");
    std::fs::write(
        &agent_log,
        line(json!({"type":"assistant","timestamp": iso(NOW - 200_000),"message":{"content":[{"type":"tool_use","id":"toolu_rm","name":"Bash","input":{}}]}})) + "\n",
    )
    .unwrap();
    std::fs::write(sub.join("agent-a9.meta.json"), r#"{"agentType":"general-purpose"}"#).unwrap();
    // 하위 에이전트를 띄운 요청(끝남) · 그 뒤 다른 세션의 말로 돈 요청(백그라운드 작업 대기)
    let t7 = turn(&c, S1, 7, NOW - 400_000, "human", "영상 만들어 줘", false);
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 3, 'tool', 'Agent', '영상')", params![t7]).unwrap();
    let t8 = turn(&c, S1, 8, NOW - 50_000, "peer", "알겠습니다.", false);
    c.execute("UPDATE turn SET status = 'background' WHERE id = ?1", params![t8]).unwrap();
    // 훅이 기다리다 넘긴 요청(앱을 껐다 켬 — 끝난 까닭 expired)
    c.execute(
        "INSERT INTO prompt (id, session_id, kind, source, tool_name, agent_id, state, created_at, expires_at) VALUES ('px', ?1, 'allow', 'hook', 'Bash', 'a9', 'expired', ?2, ?3)",
        params![S1, iso(NOW - 199_000), iso(NOW - 199_000 + 43_200_000)],
    )
    .unwrap();
    c.execute(
        "UPDATE session SET transcript_path = ?2, notify_at = ?3, notify_msg = 'Claude needs your permission to use Bash', live_status = 'busy' WHERE id = ?1",
        params![S1, main.to_str().unwrap(), iso(NOW - 100_000)],
    )
    .unwrap();
    // 등록부가 일하는 중이면 아직 모른다(예전 그대로)
    assert!(open_items_fresh(&c, NOW).is_empty());
    // 등록부: 확인 창을 기다림 — 터미널 확인 창 항목(기준 요청 = 알림보다 먼저 시작한 #7)
    c.execute("UPDATE session SET live_status = 'waiting' WHERE id = ?1", params![S1]).unwrap();
    let it = open_items_fresh(&c, NOW);
    assert_eq!(keys(&it), vec![format!("w:{t7}:3")], "터미널에 떠 있는 하위 에이전트 확인 창이 '!' 에 없다");
    assert_eq!(
        (it[0].summary.as_str(), it[0].cause, it[0].agent.as_deref(), it[0].wait_s, it[0].since.as_str()),
        ("하위 에이전트(general-purpose) Bash 승인 — 터미널에서 답하기", Some("expired"), Some("general-purpose"), Some(43_200), iso(NOW - 100_000).as_str())
    );
    assert_eq!(by_session(&it)[S1].0, 1);
    assert_eq!(keys(&session_view(&c, S1, NOW).items), vec![format!("w:{t7}:3")]);
    // 앱을 다시 켜도(저장 없이 새로 계산) 그대로
    assert_eq!(keys(&open_items_fresh(&c, NOW + 1_000)), vec![format!("w:{t7}:3")]);
    // 요청 기반 항목·훅 카드와 두 번 세지 않는다
    c.execute("UPDATE turn SET status = 'waiting' WHERE id = ?1", params![t8]).unwrap();
    assert_eq!(keys(&open_items_fresh(&c, NOW)), vec![format!("w:{t8}:-1")]);
    c.execute("UPDATE turn SET status = 'background' WHERE id = ?1", params![t8]).unwrap();
    c.execute("INSERT INTO prompt (id, session_id, kind, source, tool_name, state, created_at) VALUES ('pw', ?1, 'allow', 'hook', 'Bash', 'waiting', ?2)", params![S1, iso(NOW - 5_000)])
        .unwrap();
    assert_eq!(keys(&open_items_fresh(&c, NOW)), vec!["p:pw".to_string()]);
    c.execute("DELETE FROM prompt WHERE id = 'pw'", []).unwrap();
    // Codex 세션은 등록부가 아니다
    c.execute("UPDATE session SET agent = 'codex' WHERE id = ?1", params![S1]).unwrap();
    assert!(open_items_fresh(&c, NOW).is_empty());
    c.execute("UPDATE session SET agent = NULL WHERE id = ?1", params![S1]).unwrap();
    // 터미널에서 답함 — 등록부가 확인 창을 거둔다 → 빠진다
    std::fs::write(
        &agent_log,
        [
            line(json!({"type":"assistant","timestamp": iso(NOW - 200_000),"message":{"content":[{"type":"tool_use","id":"toolu_rm","name":"Bash","input":{}}]}})),
            line(json!({"type":"user","timestamp": iso(NOW - 10_000),"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_rm","content":"ok"}]}})),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();
    c.execute("UPDATE session SET live_status = 'busy' WHERE id = ?1", params![S1]).unwrap();
    assert!(open_items_fresh(&c, NOW).is_empty(), "답한 확인 창이 남았다");
    // 세션이 끝남(등록부에서 빠짐) → 남지 않는다
    c.execute("UPDATE session SET live_status = NULL WHERE id = ?1", params![S1]).unwrap();
    assert!(open_items_fresh(&c, NOW).is_empty());
    // 다시 확인 창 — 알리지 않고 닫으면 그 창은 다시 열지 않는다(요청 기반 항목과 같은 닫기)
    c.execute("UPDATE session SET live_status = 'waiting' WHERE id = ?1", params![S1]).unwrap();
    let key = keys(&open_items_fresh(&c, NOW)).pop().unwrap();
    assert_eq!(decline(&c, &d, S1, &key, true, None, None, NOW).unwrap_err(), WAIT_NOTE);
    decline(&c, &d, S1, &key, false, None, None, NOW).unwrap();
    assert!(open_items_fresh(&c, NOW).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// [답하지 않겠습니다] → 알리지 않고 닫기는 **화면이 본 확인 창**만 닫는다. Edit 승인 카드를 보는 사이 터미널에서 그 창에 답했고 다음 도구
/// (`git push --force`)가 새 확인 창을 띄웠으면(단계 3) 그 창을 알리지 않고 닫지 않는다 — 거절하고 새 창이 '!' 로 다시 보인다.
/// 단계 없는 옛 열쇠도 거절 · 단계 NULL 인 옛 기록은 그대로 요청 전체를 닫은 것으로 본다(호환)
#[test]
fn wait_close_refuses_when_the_terminal_moved_to_the_next_confirm() {
    let c = mem();
    let d = tmp("wait-step");
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, last_activity_at) VALUES (?1, 'w1', 1, 'human', ?2, '정리해 줘', 'waiting', ?2)",
        params![S1, iso(NOW - 300_000)],
    )
    .unwrap();
    let t = c.last_insert_rowid();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 1, 'tool', 'Edit', 'a.rs')", params![t]).unwrap();
    let seen = open_items(&c, NOW);
    assert_eq!((keys(&seen), seen[0].summary.as_str()), (vec![format!("w:{t}:1")], "Edit 승인 — 터미널에서 답하기"));
    let seen_key = seen[0].key.clone();
    // 사람이 확인 단계를 연 사이 — 터미널에서 Edit 창에 답했고 다음 도구가 새 확인 창을 띄움
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 2, 'text', NULL, '수정함')", params![t]).unwrap();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 3, 'tool', 'Bash', 'git push --force')", params![t]).unwrap();
    // 화면은 Edit 카드라고 보고 알리지 않고 닫기를 누른다 — 거절
    assert_eq!(decline(&c, &d, S1, &seen_key, false, None, None, NOW).unwrap_err(), WAIT_STALE);
    let n: i64 = c.query_row("SELECT COUNT(*) FROM must_close", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "본 적 없는 확인 창을 닫았다");
    let after = open_items(&c, NOW);
    assert_eq!((keys(&after), after[0].summary.as_str()), (vec![format!("w:{t}:3")], "Bash 승인 — 터미널에서 답하기"), "새 확인 창이 다시 보여야 한다");
    // 단계 없는 옛 열쇠(앞 판의 화면)는 어느 창인지 몰라 거절
    assert_eq!(decline(&c, &d, S1, &format!("w:{t}"), false, None, None, NOW).unwrap_err(), WAIT_STALE);
    assert!(decline(&c, &d, S1, &format!("w:{t}:x"), false, None, None, NOW).is_err());
    // 새 창을 보고 누르면 그 단계만 닫는다
    decline(&c, &d, S1, &format!("w:{t}:3"), false, None, None, NOW).unwrap();
    assert!(open_items(&c, NOW).is_empty());
    let step: Option<i64> = c.query_row("SELECT step FROM must_close", [], |r| r.get(0)).unwrap();
    assert_eq!(step, Some(3));
    // 단계 NULL 인 옛 기록(단계를 남기기 전 판)은 그 요청 전체 — 다음 확인 창도 숨긴다(호환 그대로)
    c.execute("UPDATE must_close SET step = NULL", []).unwrap();
    c.execute("INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 4, 'tool', 'Write', 'b.rs')", params![t]).unwrap();
    assert!(open_items(&c, NOW).is_empty(), "옛 판의 닫힘 기록");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn decline_note_is_the_same_text_on_the_screen() {
    let ts = include_str!("../../src/must.ts");
    assert!(ts.contains(&format!("export const DECLINE_NOTE = \"{DECLINE_NOTE}\";")), "src/must.ts 의 DECLINE_NOTE 가 다르다");
    assert!(ts.contains(&format!("export const REASON_MAX = {REASON_MAX};")) && ts.contains(&format!("export const REASON_INPUT_MAX = {REASON_INPUT_MAX};")), "사유 상한이 다르다");
}

// ── 성능(리뷰 권장 5) — 세션 3,000 · 요청 9만 · 물음 2.25만. 수동 실행(릴리스):
// `cargo test --release must_perf_large -- --ignored --nocapture` · 시험 DB 는 임시 폴더의 파일(실제 데이터 폴더 아님)

/// 지어낸 큰 기록 — 세션마다 요청 30개(10분 간격), 넷 중 하나는 물음으로 끝남(결정 요청·일반 물음 섞음), 출처는 터미널·입력창·예약·다른 세션이 섞이고,
/// 물음 셋 중 하나엔 명시적 답장이 전달됨. 응답 본문은 2천 자 남짓(실제 결과 보고 길이)
fn big_db(path: &std::path::Path) -> Connection {
    let _ = std::fs::remove_file(path);
    let c = db::open(path).unwrap();
    db::migrate(&c).unwrap();
    let base = NOW - 40 * 86_400_000;
    db::set_meta(&c, SINCE_KEY, &iso(base - 86_400_000)).unwrap();
    let filler = "작업 내용을 정리했습니다. 바꾼 파일과 시험 결과는 아래와 같습니다.\n".repeat(30);
    let asks = [
        "두 가지 방법이 있습니다.\n\n1. 한도 표를 늘린다\n2. 새 표를 만든다\n\n어느 쪽으로 할까요?",
        "배포 준비가 끝났습니다. 운영에 배포할까요?",
        "정리했습니다. 확인해 보시겠어요?",
        "끝났습니다. 다른 작업이 있나요?",
        "Done. Should I also update the docs?",
        "A안과 B안 중 하나를 골라 주세요.",
    ];
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rnd = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    c.execute_batch("BEGIN").unwrap();
    for i in 0..3_000i64 {
        let sid = format!("0f0e0d0c-0000-4000-8000-{i:012x}");
        let live = if rnd(20) == 0 { Some("idle") } else { None };
        c.execute(
            "INSERT INTO session (id, project_dir, live_name, live_status, first_at, last_at) VALUES (?1, '/w/p', ?2, ?3, ?4, ?4)",
            params![sid, format!("세션 {i}"), live, iso(base)],
        )
        .unwrap();
        for s in 1..=30i64 {
            let at = base + i * 1_000 + s * 600_000;
            let origin = ["human", "human", "human", "human", "human", "human", "inbox", "inbox", "sched", "peer"][rnd(10) as usize];
            let ask = rnd(4) == 0;
            let resp = if ask { format!("{filler}\n{}", asks[rnd(asks.len() as u64) as usize]) } else { format!("{filler}\n완료했습니다.") };
            c.execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_at, prompt_text, status, response_text, needs_input, ended_at, last_activity_at, read_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '요청', 'done', ?6, ?7, ?8, ?8, ?8)",
                params![sid, format!("u-{i}-{s}"), s, origin, iso(at), resp, text::asks_user(&resp) as i64, iso(at + 60_000)],
            )
            .unwrap();
            let tid = c.last_insert_rowid();
            if ask && rnd(3) == 0 {
                c.execute(
                    "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device, quote, delivered_at)
                     VALUES (?1, ?2, ?3, 'text', '답', ?4, ?4, 'handled', 'desktop', 'response', ?4)",
                    params![format!("dk{tid:014x}"), tid, sid, iso(at + 120_000)],
                )
                .unwrap();
            }
        }
    }
    c.execute_batch("COMMIT").unwrap();
    c
}

#[test]
#[ignore]
fn must_perf_large() {
    let dir = tmp("perf");
    let c = big_db(&dir.join("inbox.db"));
    let (n_s, n_t, n_q): (i64, i64, i64) =
        c.query_row("SELECT (SELECT COUNT(*) FROM session), COUNT(*), SUM(needs_input) FROM turn", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    println!("세션 {n_s} · 요청 {n_t} · 물음(needs_input) {n_q}");
    let time = |name: &str, f: &mut dyn FnMut() -> usize| {
        let t = std::time::Instant::now();
        let n = f();
        let first = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        for _ in 0..5 {
            f();
        }
        println!("{name:<26} 첫 호출 {first:>8.1}ms · 이후 평균 {:>8.1}ms  ({n})", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
    };
    // 계산 비용(같은 갱신 안의 재사용 없이) — 각 호출이 열린 항목을 처음부터 판정한다(저장한 판정은 쓴다)
    MEMO_OFF.store(true, std::sync::atomic::Ordering::SeqCst);
    time("must::open_items", &mut || open_items(&c, NOW).len());
    time("api::list_sessions_for(PC)", &mut || crate::api::list_sessions_for(&c, "all", "", false).unwrap().len());
    time("api::counts_of", &mut || crate::api::counts_of(&c).must as usize);
    time("archive::stats", &mut || crate::archive::stats(&c).tidy_short as usize);
    time("archive::tidy_candidates(짧음)", &mut || crate::archive::tidy_candidates(&c, true, None).unwrap().len());
    time("archive::tidy_candidates(조용)", &mut || crate::archive::tidy_candidates(&c, false, Some(crate::archive::TIDY_IDLE_DAYS)).unwrap().len());
    // 같은 함수의 '!' 없는 몫(폰 판 — 예전과 같은 계산) — 위 값에서 이것을 빼면 반드시 답해야 할 사항이 더한 비용
    time("(기준) list_sessions_on", &mut || crate::api::list_sessions_on(&c, "all", "").unwrap().len());
    time("(기준) counts_on", &mut || crate::api::counts_on(&c).unread as usize);
    time("(기준) stats_phone", &mut || crate::archive::stats_phone(&c).tidy_short as usize);
    time("(기준) tidy_candidates_phone", &mut || crate::archive::tidy_candidates_phone(&c, true, None).unwrap().len());
    // 쪼개 보기
    let since_v = since(&c);
    time("  ㄴ text_rows(SQL)", &mut || text_rows(&c, &since_v, None, false).len());
    time("  ㄴ judge", &mut || judge(&c, &since_v, None, false).len());
    time("  ㄴ hook+wait", &mut || {
        let mut names = Names { conn: &c, cache: HashMap::new() };
        hook_items(&c, None, &mut names).len() + wait_items(&c, None, &mut names, NOW).len()
    });
    // 화면 갱신 한 번(목록 + 개수 + 요약) — 같은 DB 상태에서 잇따라 부르면 판정을 한 번만
    MEMO_OFF.store(false, std::sync::atomic::Ordering::SeqCst);
    time("갱신 한 번(목록+개수+요약)", &mut || {
        let now = chrono::Utc::now().timestamp_millis();
        crate::api::list_sessions_for(&c, "all", "", false).unwrap().len() + crate::api::counts_of(&c).must as usize + open_items(&c, now).len()
    });
    // 저장한 판정을 지우고 다시(업데이트 직후 첫 갱신 — 한 번뿐)
    MEMO_OFF.store(true, std::sync::atomic::Ordering::SeqCst);
    c.execute("DELETE FROM must_turn", []).unwrap();
    let t = std::time::Instant::now();
    let n = open_items(&c, NOW).len();
    println!("{:<26} {:>8.1}ms  ({n})", "판정 저장 없이 첫 호출", t.elapsed().as_secs_f64() * 1000.0);
    MEMO_OFF.store(false, std::sync::atomic::Ordering::SeqCst);
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 리뷰 재현 — 실제 경로(입력창 `accept_desktop` · 폰 `accept_reply` · 예약 `fire_run` · 전달 파이프라인 · `delete_sessions`) ─────

/// 가짜 전달기 — 세션에 넣었다고만 답한다(실제 세션·모델을 부르지 않는다)
struct Done;
impl crate::conoti::Deliver for Done {
    fn deliver(&self, _t: &crate::conoti::Target, _id: &str, _text: &str, _d: bool) -> crate::deliver::Outcome {
        crate::deliver::Outcome::Done("시험 전달".into())
    }
    fn stop_background(&self, _short: &str) {}
}

/// 예약 판정용 가짜 세션 상태 — 켜져 있고 쉬는 중
struct Ready;
impl crate::sched::Probe for Ready {
    fn route(&self, _sid: &str) -> crate::deliver::Route {
        crate::deliver::Route::Live
    }
    fn work(&self, _sid: &str) -> crate::deliver::Work {
        crate::deliver::Work::Idle
    }
}

fn reply_row(c: &Connection, rid: &str) -> (Option<i64>, Option<String>, String) {
    c.query_row("SELECT turn_id, quote, state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

/// 리뷰 공개 차단 2(입력창): 답장 대상 없이 입력창에서 보낸 새 작업은 세션의 마지막 요청(= 물음)에 붙어 저장되지만, 그것은 답이 아니다 —
/// 전달돼도 '!' 를 닫지 않는다. 같은 물음에 **답장으로**(명시적 답장 줄) 보낸 말은 닫는다
#[test]
fn plain_input_box_message_is_not_an_answer() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let rid = crate::conoti::accept_desktop(&c, S1, "그건 됐고 다른 작업부터 해 줘", &[], None).unwrap()["rid"].as_str().unwrap().to_string();
    // 지금 저장 방식: 대상 없는 말도 마지막 요청 번호를 단다(폰·화면의 "어느 요청 뒤에 보냈나") — quote 는 없다
    assert_eq!(reply_row(&c, &rid), (Some(t), None, "delivering".to_string()));
    let mut p = crate::conoti::Pipeline::new(c);
    p.tick(&Done);
    assert_eq!(reply_row(p.conn(), &rid).2, "delivered");
    let items = open_items(p.conn(), NOW);
    assert_eq!(keys(&items), vec![format!("t:{t}")], "입력창에 그냥 친 말이 '!' 를 닫았다");
    assert!(!items[0].sending, "답이 아닌 말을 '보냄 · 전달 대기'로 보이지 않는다");
    // 명시적 답장(그 결과에 답장) — 전달되면 닫힌다(파이프라인은 한 세션에 방금 넣은 뒤 20초는 다음 말을 넣지 않으므로 새 DB 로)
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let r2 = crate::conoti::accept_desktop(&c, S1, "A안으로 해 주세요", &[], Some((t, "response"))).unwrap()["rid"].as_str().unwrap().to_string();
    assert!(open_items(&c, NOW)[0].sending, "답장은 전달 대기로 보인다");
    let mut p = crate::conoti::Pipeline::new(c);
    p.tick(&Done);
    assert_eq!(reply_row(p.conn(), &r2).2, "delivered");
    assert_eq!(count(p.conn(), NOW), 0);
    assert_eq!(closed_how(p.conn(), S1, t), Some("answer"));
}

/// 리뷰 공개 차단 2(예약): 예약 발사(`fire_run`)도 답장 대상이 없으면 마지막 요청 번호를 단다 — 닫지 않는다
#[test]
fn scheduled_message_is_not_an_answer() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let now = chrono::Utc::now();
    let n = crate::sched::NewSchedule {
        session_id: S1.into(),
        text: "아침에 테스트 돌려 줘".into(),
        atts: vec![],
        quote_turn: None,
        quote_part: None,
        when: crate::sched::WhenIn::After { min: 1 },
        on_missed: "run_once".into(),
        missed_within_min: None,
        busy_policy: None,
        rid: None,
    };
    crate::sched::add(&c, now, "desktop", &n, &Ready).unwrap();
    let mut p = crate::conoti::Pipeline::new(c);
    p.tick_schedule(now + chrono::Duration::minutes(2), &Ready);
    let (rid, turn_id): (String, Option<i64>) =
        p.conn().query_row("SELECT reply_id, turn_id FROM conoti_reply WHERE sched IS NOT NULL", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(turn_id, Some(t), "예약 줄도 마지막 요청 번호를 단다");
    p.tick(&Done);
    assert_eq!(reply_row(p.conn(), &rid).2, "delivered");
    assert_eq!(keys(&open_items(p.conn(), NOW)), vec![format!("t:{t}")], "예약 발사가 '!' 를 닫았다");
}

/// 리뷰 공개 차단 2(폰): 폰에서 대상 없이 보낸 새 요청도 닫지 않는다. 폰에서 그 결과에 **답장**한 말은 닫는다
#[test]
fn phone_new_request_is_not_an_answer() {
    let c = mem();
    c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
    // 시험의 가짜 HOME 에는 세션 등록부가 없어 꺼진 세션으로 보인다 — 사용자가 "꺼진 세션 이어서 실행"을 켠 경우
    db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let out = crate::conoti::accept_reply(&c, "d1", true, S1, None, "폰에서 새로 부탁해요", "rid-must-0001", &[], None).unwrap();
    assert_eq!(out["state"], "delivering", "{out}");
    assert_eq!(reply_row(&c, "rid-must-0001"), (Some(t), None, "delivering".to_string()));
    let mut p = crate::conoti::Pipeline::new(c);
    p.tick(&Done);
    assert_eq!(reply_row(p.conn(), "rid-must-0001").2, "delivered");
    assert_eq!(count(p.conn(), NOW), 1, "폰의 새 요청이 '!' 를 닫았다");
    // 폰에서 그 결과에 답장 — 닫힌다(새 DB: 파이프라인은 방금 넣은 세션에 20초 동안 다음 말을 넣지 않는다)
    let c = mem();
    c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
    db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    crate::conoti::accept_reply(&c, "d1", true, S1, Some(t), "B안이요", "rid-must-0002", &[], Some("response")).unwrap();
    let mut p = crate::conoti::Pipeline::new(c);
    p.tick(&Done);
    assert_eq!(reply_row(p.conn(), "rid-must-0002").2, "delivered");
    assert_eq!(closed_how(p.conn(), S1, t), Some("answer"));
}

/// 리뷰 공개 차단 3: 세션을 지우면 닫힘 기록(사유 포함)도 함께 지운다. 지운 요청의 번호(rowid)를 다른 세션의 새 물음이 다시 받아도
/// 그 물음은 열린 채다(앞 세션의 닫힘이 붙지 않는다)
#[test]
fn deleting_a_session_drops_its_closures_and_reused_ids_stay_open() {
    let c = mem();
    c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    let d = tmp("rowid");
    let a = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    decline(&c, &d, S1, &format!("t:{a}"), false, Some("다른 세션에서 정함 — 메모 남김"), None, NOW).unwrap();
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM must_close", [], |r| r.get(0)).unwrap(), 1);
    let gone = crate::archive::delete_sessions(&c, &[S1.to_string()]).unwrap();
    assert_eq!(gone.deleted, vec![S1.to_string()]);
    let left: i64 = c.query_row("SELECT COUNT(*) FROM must_close", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0, "지운 세션의 닫힘 기록·사유가 남았다(must_close_left={left})");
    // 지운 요청이 가장 큰 번호였으므로 다음 요청이 같은 번호를 받는다(INTEGER PRIMARY KEY · AUTOINCREMENT 없음)
    let b = turn(&c, S2, 1, NOW - 300_000, "human", ASK, true);
    assert_eq!(a, b, "재현 조건: 요청 번호 재사용");
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{b}")], "다른 세션의 새 물음이 저절로 닫혔다");
    let _ = std::fs::remove_dir_all(&d);
}

/// 리뷰 권장 4: 사유는 가린 뒤 자른다 — 200자 경계에 걸친 토큰·카드번호의 앞부분이 남지 않는다
#[test]
fn reason_is_masked_before_it_is_clipped() {
    let tok = concat!("gh", "p_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8"); // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    let r = clean_reason(Some(&format!("{} {tok}", "가".repeat(190)))).unwrap();
    assert!(!r.contains("A1b2C") && !r.contains("b2C3"), "토큰 앞부분이 남았다: {r}");
    let r = clean_reason(Some(&format!("{} 카드 1234-5678-9012-3456", "가".repeat(192)))).unwrap();
    assert!(!r.contains("1234"), "카드번호 앞부분이 남았다: {r}");
    assert!(r.chars().count() <= REASON_MAX + 1, "{}", r.chars().count());
}

// ── 판정 범위(보수적) — 명백한 결정 요청만 '!' ──────────────────────────────

/// 일반 물음 — '!' 가 아니다(기존 "답 필요" 표시만). 리뷰 오탐 사례 포함 24개
const LIGHT: &[&str] = &[
    "정리했습니다. 확인해 보시겠어요?",
    "끝났습니다. 다른 작업이 있나요?",
    "Done. Should I also update the docs?",
    "수정했습니다. 이대로 괜찮을까요?",
    "본문은 고쳤습니다. 문서도 고칠까요?",
    "구현했습니다. 테스트도 추가할까요?",
    "Fixed. Would you like me to also add tests?",
    "Merged the change. Want me to add a README section too?",
    "Here is the new layout. Does this look right?",
    "반영했습니다. 더 다듬을 부분이 있나요?",
    "끝냈습니다. 혹시 이 부분이 의도하신 동작이 맞나요?",
    "출력을 붙였습니다. 결과가 예상과 같은지 확인해 주시겠어요?",
    "Updated the parser. Is the output what you expected?",
    "Rewrote the intro. Any feedback on the wording?",
    "Done. Should I add more comments as well?",
    "변경 사항:\n\n1. 파서 수정\n2. 시험 추가\n\n다른 작업이 있나요?",
    "I pushed a branch. Can you check whether the build passes on your machine?",
    "요약했습니다. 이 설명으로 충분할까요?",
    "번역했습니다. 주석도 한국어로 바꿀까요?",
    "Formatted everything. Do you want me to also run the linter?",
    "Added the helper. Would it help if I added an example?",
    "작업을 마쳤습니다. 궁금한 점 있으신가요?",
    "정리했습니다. 이 정도면 될까요?",
    "Done — the cache is cleared. Is that what you meant?",
];

/// 명백한 결정 요청 — '!' 다. 24개
const DECIDE: &[&str] = &[
    ASK,
    "배포 준비가 끝났습니다. 운영에 배포할까요?",
    "두 안을 정리했습니다. A안과 B안 중 하나를 골라 주세요.",
    "준비됐습니다. 진행할까요?",
    "검토를 마쳤습니다. 이대로 진행해도 될까요?",
    "All checks pass. Should I proceed?",
    "The PR is green. Shall I go ahead and merge?",
    "I drafted two approaches. Which option do you prefer?",
    "Build is ready. Do you want me to deploy this to production?",
    "충돌이 났습니다. 어떻게 할까요?",
    "다음 중 하나를 선택해 주세요.\n\n- 지금 마이그레이션\n- 다음 릴리스로 미루기",
    "캐시 처리 방법이 둘입니다. 몇 번으로 할까요?\n\n1. 캐시\n2. 재계산",
    "시험은 통과했습니다. 커밋할까요, 아니면 더 고칠까요?",
    "저장소를 고를 차례입니다. Postgres와 SQLite 중 무엇으로 할까요?",
    "Both work here. Should I use Postgres or SQLite?",
    "옛 백업 3개가 남았습니다. 삭제해도 괜찮을까요?",
    "There are three ways to do this. Let me know which approach you'd like.",
    "몇 가지 정해 주실 것이 있습니다.\n\n1. 이름은 무엇으로 할까요?\n2. 기한은 언제까지인가요?",
    "다음 질문에 답해 주세요.\n\n1. 대상 브랜치는?\n2. 배포 시각은?",
    "Two fixes are possible. Please choose one of the following:\n\n1. Rebuild\n2. Patch",
    "변경안을 올렸습니다. 승인해 주시면 진행하겠습니다.",
    "릴리스 노트를 썼습니다. 어느 브랜치에 올릴까요?",
    "스키마를 바꿨습니다. 운영 DB 에 마이그레이션을 적용하시겠습니까?",
    "Tests pass locally. OK to push to main?",
];

#[test]
fn decision_requests_only_get_the_mark() {
    assert!(LIGHT.len() >= 20 && DECIDE.len() >= 20);
    for r in LIGHT {
        assert_eq!(decision_ask(r), None, "오탐(결정 요청이 아님): {r}");
    }
    for r in DECIDE {
        assert!(text::asks_user(r), "기존 '답 필요'에도 잡히는 물음이어야 한다: {r}");
        assert!(decision_ask(r).is_some(), "놓침(결정 요청): {r}");
    }
}

/// 판정 범위 넓히기(재리뷰 — 반드시 답해야 할 확인을 놓침) — 되돌릴 수 없는 작업 확인 · 이름·위치·시각 고르기 · 허락을 구하는 물음.
/// 덧붙이는 제안 꼴("…도 지워도 될까요?" · "also delete")이어도 되돌릴 수 없는 작업이면 '!'
const MUST: &[&str] = &[
    "오래된 로그 1,200개가 남았습니다. 지워도 될까요?",
    "기존 설정 파일이 있습니다. 덮어써도 될까요?",
    "원격과 갈라졌습니다. main 에 force-push 할까요?",
    "Should I drop the `users_old` table?",
    "어떤 이름으로 지을까요?",
    "작업 폴더를 초기화할까요?",
    "Is it safe to delete the old snapshots?",
    "Do you want me to overwrite the existing file?",
    "Are you sure you want to reset the database?",
    "Merged. Delete the 3 stale branches?",
    "브랜치를 지울까요, 남겨 둘까요?",
    "캐시를 비워도 괜찮을까요?",
    "개발 DB 를 리셋해도 되나요?",
    "이 커밋들을 스쿼시할까요?",
    "이력이 바뀝니다. 리베이스해도 될까요?",
    "로그 파일도 지워도 될까요?",
    "Should I also delete the old branch?",
    "OK if I wipe the build cache?",
    "This removes 40 rows. Proceed with the deletion?",
    "What should I name the new module?",
    "새 저장소 이름은 뭐라고 지을까요?",
    "보고서를 어디에 저장할까요?",
    "언제 배포할까요?",
    "테스트도 모두 통과했습니다. 배포할까요?",
    "변경 사항을 되돌려도 될까요?",
    "이 파일을 옮겨도 될까요?",
    "Should I rename the function to `parse_all`?",
    "Can I go ahead and remove the deprecated endpoints?",
    "Which branch should I merge into?",
    "지울지 말지 알려 주세요.",
    "운영 DB 를 덮어쓰게 됩니다. 계속 진행할까요?",
    "Do you want to delete the backup too?",
    "git push --force 로 올려도 될까요?",
    "`rm -rf dist` 를 실행해도 될까요?",
    "이렇게 해도 될까요?",
    "포트는 어떤 값으로 할까요?",
    "Do you want the summary in Korean or English?",
    "Should I fix it now or after the release?",
    "Do I have your go-ahead to restart the worker?",
    "옛 마이그레이션 파일을 없애도 되나요?",
    // 놓치던 확인 — 덧붙인 동사 · 까지 · 앞 문장이 알린 되돌릴 수 없는 작업의 동의 · 확인 부탁 · 준비됐냐는 물음
    "Want me to commit and push?",
    "푸시까지 할까요?",
    "rm -rf 로 지울게요. 괜찮으시죠?",
    "Can you confirm I should drop the table?",
    "This will drop the `sessions` table and recreate it. OK?",
    "운영 DB 를 초기화하겠습니다. 진행해도 될까요?",
    "I'll force-push the rebased branch. Sound good?",
    "Please confirm before I run the migration.",
    "Ready to merge?",
    "Good to push?",
    "어떤 이름으로 할지 알려 주세요.",
    "어떤 형식의 로그를 원하시나요?",
    "Which approach would be best here?",
    "배포까지 진행할까요?",
];

/// 맺음말·가벼운 물음 — '!' 가 아니다(재리뷰 오탐: "Let me know which…" · "Shall I continue…?")
const NOT_MUST: &[&str] = &[
    "Let me know which other files you'd like me to update.",
    "Let me know which parts you want me to expand on.",
    "Done with the first half. Shall I continue with the remaining items?",
    "Shall I continue?",
    "Do you want me to continue?",
    "Would you like me to continue with the next section?",
    "I updated the config, which controls retries. Should I also update the docs?",
    "I'd prefer to keep this simple — sound good?",
    "Which of these would you like me to look at next, if any?",
    "로그 정리 기능도 만들어 드릴까요?",
    "더 자세히 설명해 드릴까요?",
    "요약을 확인해도 될까요?",
    "질문 하나 여쭤봐도 될까요?",
    "Can I ask a quick question about the API?",
    "Is the new wording clearer?",
    "테스트도 다 통과했습니다. 결과가 괜찮아 보이나요?",
    "Want me to keep going?",
    "Would you like me to also add tests or docs?",
    "다른 의견이 있다면 어느 쪽이 좋은지 알려 주세요.",
    "주석도 한국어로 바꿔도 될까요?",
    // 재리뷰 오탐 — 판정 표현이 앞 문장(서술)에만 있고 묻는 문장은 가벼운 물음
    "오래된 캐시를 삭제할지 검토했고 문제없습니다. 다른 작업이 있나요?",
    "어떤 파일을 지울지 정리해 두었습니다. 확인해 보시겠어요?",
    "배포를 진행할지 결정했습니다. 다른 의견 있으신가요?",
    "브랜치는 이미 지웠습니다(force-push 할까요 라는 질문은 생략). 다른 작업이 있나요?",
    "어떤 이름으로 지을지 고민했는데 `parse_all` 로 했습니다. 괜찮아 보이나요?",
    // 여러 문장 음성 — 스스로 답한 물음 · 이미 한 일 뒤의 동의 물음 · 한 문장 안의 서술 마디
    "캐시를 지울지 말지 고민했는데 남겨 두었습니다. 다른 의견 있으신가요?",
    "force-push 할까요? 라고 물으실 수 있는데, 이미 일반 push 로 올렸습니다. 결과가 괜찮아 보이나요?",
    "Delete the cache? No — that would lose the warm state, so I added a TTL instead. Does this look right?",
    "배포할지 검토했고 내일 하기로 정리했습니다. 일정이 괜찮으신가요?",
    "어떤 모델로 바꿀지 비교해 두었습니다. 표를 보시겠어요?",
    "오래된 브랜치를 지웠습니다. 괜찮으시죠?",
    "I dropped the temp table earlier. Is that OK?",
    "테스트를 다시 돌릴지 판단해 보았는데 필요 없었습니다. 결과 로그를 보여 드릴까요?",
    "I checked whether we should drop the old column — it's still read by the reporting job, so I left it. Does that sound right?",
    "삭제할지 검토했고 문제없어서 남겨 두었는데, 다른 작업이 있나요?",
    "Which branch should I merge into? I went with main since it's the default. Does the result look right?",
    // 맺음말 — "Shall I continue?" 와 같게 "계속할까요?"도 '!' 가 아니다 · 제안을 꺼내도 되는지 묻기
    "계속할까요?",
    "다음 단계로 계속 진행할까요?",
    "남은 항목도 계속 진행할까요?",
    "계속해도 될까요?",
    "제안해도 될까요?",
    "추천해도 될까요?",
    "다른 방법을 제안해 드려도 될까요?",
];

/// 사실을 묻는 물음 — 고를 것("어떤 값"·"어느 경로"·"which version")이 있어도 술어가 고르기를 묻지 않으면 '!' 가 아니다(기존 "답 필요"만). 24개
const FACT_ASK: &[&str] = &[
    "콘솔에 어떤 값이 찍히나요?",
    "어떤 계정으로 로그인하셨나요?",
    "어떤 모델을 쓰셨나요?",
    "어떤 포트가 열려 있나요?",
    "어느 경로에 설치되어 있나요?",
    "무슨 에러를 보셨습니까?",
    "어떤 버전을 쓰고 계신가요?",
    "어떤 언어로 작성된 프로젝트인가요?",
    "어떤 도구를 쓰고 계세요?",
    "무슨 문제를 겪고 계십니까?",
    "어떤 형식으로 출력되나요?",
    "어떤 이미지가 깨져 보이나요?",
    "어느 브라우저에서 재현되나요?",
    "어느 파일에서 에러가 났는지 알려 주시겠어요?",
    "몇 번째 줄에서 멈추나요?",
    "어떤 동작을 기대하셨나요?",
    "스테이징에서 어떤 응답 코드가 나오나요?",
    "Which version of Node are you using?",
    "Which OS are you on?",
    "Which file did you see the error in?",
    "Which of the tests are failing for you?",
    "Which Python version does the CI use?",
    "What version of Postgres is installed?",
    "The build failed because `libssl` is missing. Which distro are you running?",
];

#[test]
fn decision_covers_destructive_naming_and_permission_but_not_closings() {
    assert!(MUST.len() + NOT_MUST.len() >= 40, "양성·음성 합쳐 40개 이상");
    let mut miss = Vec::new();
    for r in MUST {
        assert!(text::asks_user(r), "기존 '답 필요'에도 잡히는 물음이어야 한다: {r}");
        if decision_ask(r).is_none() {
            miss.push(*r);
        }
    }
    let fp: Vec<&str> = NOT_MUST.iter().chain(FACT_ASK).copied().filter(|r| decision_ask(r).is_some()).collect();
    assert!(miss.is_empty() && fp.is_empty(), "놓침 {miss:?}\n오탐 {fp:?}");
    assert!(FACT_ASK.len() >= 20);
    for r in FACT_ASK {
        assert!(text::asks_user(r), "사실 물음도 기존 '답 필요'에는 잡힌다: {r}");
    }
    // 앞 판의 사례도 그대로
    for r in DECIDE {
        assert!(decision_ask(r).is_some(), "놓침(앞 판 사례): {r}");
    }
    for r in LIGHT {
        assert_eq!(decision_ask(r), None, "오탐(앞 판 사례): {r}");
    }
}

/// 묻는 줄이 140자를 넘어 목록 요약은 잘려도, 판정은 자르기 전 줄의 끝 물음으로 한다 · 짧은 동의 물음은 앞 줄(코드 블록 앞)이 알린 작업까지 본다
#[test]
fn decision_reads_the_whole_ask_line_and_the_line_before_it() {
    let long = format!("{}원격과 갈라져서 main 에 다시 올려야 합니다. force-push 할까요?", "변경 사항을 정리했고 시험도 통과했습니다. ".repeat(6));
    let summary = decision_ask(&long).expect("140자 넘는 줄 끝의 되돌릴 수 없는 작업 확인을 놓쳤다");
    assert!(summary.chars().count() <= 141 && !summary.contains("force-push"), "목록 요약은 예전처럼 140자: {summary}");
    let long_light = format!("{}로그 정리 기능을 지울지 검토했고 남겨 두었습니다. 다른 작업이 있나요?", "변경 사항을 정리했고 시험도 통과했습니다. ".repeat(6));
    assert_eq!(decision_ask(&long_light), None);
    let fenced = "아래 명령으로 dist 폴더를 지울게요:\n\n```sh\nrm -rf dist\n```\n\n괜찮으시죠?";
    assert!(decision_ask(fenced).is_some(), "앞 줄이 알린 지우기의 동의 물음");
    assert_eq!(decision_ask("dist 폴더를 정리했습니다.\n\n괜찮으시죠?"), None, "이미 한 일 뒤의 동의 물음");
    assert_eq!(text::ask_line(&long).map(|l| l.chars().count()), Some(summary.chars().count()), "ask_line 출력은 그대로");
}

// ── 판정 단계 — 우선순위와 경계를 표로 고정 ────────────────────────────────────

use Stage::{Close, Decide, Hard, Plain};

/// 판정 단계 표 — (a) 되돌릴 수 없는 작업 확인 → 고르기 구조 → (c) 맺음말·제안 → (b) 고르기·정하기 순서로 먼저 맞는 것이 정한다. 줄마다 경계 하나를 고정한다.
/// '!' = Hard · Decide. 셋째 칸은 그 줄이 지키는 경계
const STAGES: &[(&str, Stage, &str)] = &[
    // 고르기 구조가 맺음말 표지를 이긴다 — 표지가 고르기 구조 밖의 마디에 있거나, 선택지를 늘어놓은 물음의 뒤 갈래에 있을 때
    ("A 와 B 중 어느 쪽을 더 선호하세요?", Decide, "고르기>c: 견주는 '더'"),
    ("둘 다 장단점이 있어서 저도 고민인데, 어느 쪽으로 갈까요?", Decide, "고르기>c: 앞 마디의 '도'"),
    ("필요하면 둘 다 할 수 있는데, 우선 어느 쪽을 먼저 할까요?", Decide, "고르기>c: 앞 마디의 선택적 제안"),
    ("원하시면 바로 적용할게요 — 1안과 2안 중 어느 쪽으로 할까요?", Decide, "고르기>c: 줄표 앞 마디의 선택적 제안"),
    ("계속 진행하기 전에, A 와 B 중 어떤 걸로 할까요?", Decide, "고르기>c: 앞 마디의 이어 하기"),
    ("계속 진행할지, 여기서 멈출지 정해 주세요.", Decide, "고르기>c: …할지, …할지 정해 주세요"),
    ("다음으로 캐시 무효화와 인덱스 추가 중 어느 쪽을 먼저 할까요?", Decide, "고르기>c: 선택지 나열 + 다음으로"),
    ("계속 진행할까요, 아니면 여기서 PR 을 올릴까요?", Decide, "고르기>c: 앞 갈래의 이어 하기"),
    ("Before I continue, which approach do you prefer: A or B?", Decide, "고르기>c: 앞 마디의 이어 하기"),
    ("Both work too, so which do you prefer?", Decide, "고르기>c: 앞 마디의 too"),
    ("I can do either one as well — which would you like?", Decide, "고르기>c: 줄표 앞 마디의 as well"),
    ("If you'd like, I can do either: should I use Redis or an in-memory LRU?", Decide, "고르기>c: 쌍점 앞 마디의 선택적 제안"),
    ("Two issues remain: the flaky test and the memory leak. Which should I tackle next?", Decide, "고르기>c: 대명사 which + next"),
    ("Should I continue with option A or switch to option B?", Decide, "고르기>c: 갈래가 다른 동작"),
    ("Want me to keep going, or stop here and open a PR?", Decide, "고르기>c: 갈래가 다른 동작"),
    ("Can you clarify which branch I should merge this into?", Decide, "고르기: 밝혀 달라는 부탁은 설명 제안이 아니다"),
    ("Would you like me to add docs or tests as well?", Close, "c: 둘 중 하나 꼴이어도 끝의 as well"),
    ("Is the current version fine, or should I also bump the minor?", Decide, "b: 뒤 갈래의 also 는 덧붙임이 아니다(앞 갈래만 본다)"),
    // (a) 계속·이어서 — 되돌릴 수 없는 작업을 이어 하는지 묻는 것은 (a), 그 밖의 이어 하기는 맺음말
    ("강제 푸시를 계속 진행해도 될까요?", Hard, "a>c: 계속 + 강제 푸시"),
    ("운영 배포를 이어서 진행할까요?", Hard, "a>c: 이어서 + 배포"),
    ("배포를 계속 진행할까요?", Hard, "a>c: 계속 + 배포"),
    ("삭제를 계속할까요?", Hard, "a>c: 계속 + 삭제"),
    ("Shall I continue with the force-push?", Hard, "a>c: continue with + force-push"),
    ("Should I continue with the deployment to production?", Hard, "a>c: continue with + deployment"),
    ("운영에도 반영할까요?", Hard, "a: 운영 + 반영"),
    ("머지된 원격 브랜치 12개를 정리해도 될까요?", Hard, "a: 원격 브랜치 + 정리"),
    ("README 의 운영 가이드도 정리해 드릴까요?", Close, "문서 대상의 정리"),
    ("문서에도 반영할까요?", Close, "c: 도 + 반영(반영만으로는 되돌릴 수 없는 작업이 아니다)"),
    ("사용하지 않는 import 도 제거할까요?", Close, "c: 띄어 쓴 도 + 제거(제거만으로는 아니다)"),
    ("Should I also remove the unused imports?", Close, "c: also + remove(remove 만으로는 아니다)"),
    ("어떤 방식을 더 선호하세요?", Decide, "b: 견주는 '더 선호'는 덧붙임이 아니다"),
    // 지금 하는 일로 알리는 지우기(현재형) + 짧은 동의 — 대상이 운영·DB 일 때만
    ("운영 DB 를 초기화합니다. 괜찮으세요?", Hard, "a: 현재형 알림 + 운영 DB"),
    ("This deletes every row in the prod `events` table. OK?", Hard, "a: 현재형 알림 + prod 표"),
    ("테스트용 임시 파일을 삭제합니다. 괜찮죠?", Plain, "현재형 알림이어도 대상이 임시 파일"),
    // 인라인 코드의 명령 — 그 명령을 실행하겠다는 동의일 때만. 설명·문서·출력·사실 물음은 아님
    ("`git reset --hard` 와 `git revert` 의 차이를 설명해 드릴까요?", Close, "명령의 설명 제안"),
    ("Should I document the `npm publish` steps in CONTRIBUTING.md too?", Close, "명령의 문서 제안"),
    ("When you run `kubectl apply`, which namespace does it target?", Plain, "명령의 사실 물음"),
    ("`terraform apply` 를 실행했을 때 어떤 출력이 나왔나요?", Plain, "명령의 출력 물음"),
    ("`DROP TABLE` 이 들어간 마이그레이션이 지금 진행 중인가요?", Plain, "명령이 든 상태 물음"),
    ("I can `git push --force-with-lease` now — want me to?", Hard, "a: 명령 + 끝의 동의 꼬리"),
    ("Want me to `rm -rf` the build folder in the CONTRIBUTING example too?", Close, "명령을 문서 예시에 넣는 제안"),
    ("Should I `git push --force` in the README example?", Plain, "명령을 문서 예시에 쓸지"),
    ("Should I also run `terraform destroy` and paste the output?", Hard, "a>c: 실행 동의 — 출력은 함께 쓰는 낱말"),
    ("결과 확인 후 `git push --force` 할까요?", Hard, "a: 실행 동의 — 결과는 함께 쓰는 낱말"),
    ("Did you want me to run `git push --force origin main`?", Hard, "a: did you want me to(지난 일이 아니다)"),
    ("Want me to also run `npm publish --dry-run` first?", Close, "c: 시늉만 하는 실행은 되돌릴 수 없는 명령이 아니다"),
    ("```sh\nrm -rf dist\n```\n\nDid you run this already?", Plain, "코드 블록의 명령 — 이미 한 일"),
    ("```sh\nrm -rf ~/.cache/app\n```\n\n이 명령도 실행할까요?", Hard, "a>c: 바로 앞 코드 블록의 명령 + 도"),
    ("```sql\nDROP DATABASE analytics;\n```\n\nShall I go ahead and run this as well?", Hard, "a>c: 바로 앞 코드 블록의 명령 + as well"),
    // 맨 would 의 추측 · "OK to you" · 사실 확인의 "Are you sure" 는 고르기·실행 여부가 아니다
    ("Which Python version would be installed on the server?", Plain, "사실: 맨 would"),
    ("Which command would you normally use to start it?", Plain, "사실: would you + 부사"),
    ("I dropped the temp table as discussed. Does the output look OK to you?", Plain, "OK to you"),
    ("Are you sure the cron job is disabled on prod?", Plain, "사실 확인의 are you sure"),
    ("drop 이 들어간 쿼리를 모두 찾아 드릴까요?", Plain, "맨 동사 꼴이 아니다(뒤가 한국어)"),
    // (a) 가 (c) 를 이긴다 — 덧붙임·'까지'·선택적 제안 꼴이어도 되돌릴 수 없는 작업이면 '!'
    ("Should I also delete the old branch?", Hard, "a>c: also + 지우기"),
    ("로그 파일도 지워도 될까요?", Hard, "a>c: 도 + 지우기"),
    ("커밋은 끝났습니다. 푸시까지 할까요?", Hard, "a>c: 까지 + 푸시"),
    ("머지까지 할까요?", Hard, "a>c: 까지 + 머지"),
    ("배포까지 진행할까요?", Hard, "a>c: 까지 + 배포"),
    ("필요하면 운영 DB 를 초기화할까요?", Hard, "a>c: 선택적 제안 + 초기화"),
    ("Do you want to delete the backup too?", Hard, "a>c: too + delete"),
    // (c) — 되돌릴 수 없는 작업이 아니면 '까지'·도·also·더 제안은 '!' 아님
    ("README 업데이트까지 할까요?", Close, "c: 까지 제안"),
    ("변경 로그 수정까지 해 드릴까요?", Close, "c: 까지 제안"),
    ("테스트 코드 생성까지 할까요?", Close, "c: 까지 제안"),
    ("Should I also update the docs?", Close, "c: also"),
    ("문서도 고칠까요?", Close, "c: 도"),
    ("주석도 한국어로 바꿔도 될까요?", Close, "c: 도(허락 꼴의 '바꿔도'는 덧붙임이 아니다)"),
    ("Shall I continue?", Close, "c: 이어 하기"),
    ("계속 진행할까요?", Close, "c: 이어 하기"),
    ("추천해도 될까요?", Close, "c: 가벼운 허락"),
    // (c) 가 (b) 를 이긴다 — 고를 것·고르기 술어가 있어도 맺음말·설명 제안이면 아님
    ("어떤 부분을 더 자세히 설명해 드릴까요?", Close, "c>b: 설명 제안"),
    ("어떤 테스트를 더 작성해 드릴까요?", Close, "c>b: 더 + 드릴까요"),
    ("다른 어떤 기능을 추가해 드릴까요?", Close, "c>b: 다른 어떤"),
    ("다음으로 어떤 걸 해 볼까요?", Close, "c>b: 다음으로"),
    ("구현을 마쳤습니다. 어떤 부분을 더 다듬어 드릴까요?", Close, "c>b: 더 + 드릴까요"),
    ("Which other files would you like me to update?", Close, "c>b: which other"),
    ("Which part should I explain in more detail?", Close, "c>b: explain"),
    ("Which section should I expand on?", Close, "c>b: expand on"),
    ("Which feature should I tackle next, if any?", Close, "c>b: next · if any"),
    ("다른 의견이 있다면 어느 쪽이 좋을까요?", Close, "c>b: 선택적 제안"),
    // 둘 중 하나 — 뒤 갈래의 '더'는 덧붙임이 아니고, 앞 갈래의 also 는 덧붙임이다
    ("시험은 통과했습니다. 커밋할까요, 아니면 더 고칠까요?", Decide, "b: 아니면(뒤 갈래의 더)"),
    ("Would you like me to also add tests or docs?", Close, "c: 앞 갈래의 also"),
    ("이름을 `inbox-core` 로 할까요, `inbox-engine` 으로 할까요?", Decide, "b: A 로 할까요, B 로 할까요"),
    // (b) Which 류 — 고르기 술어 · we 주어 · 술어 없는 머리 + A or B
    ("Which one: rebase or merge?", Decide, "b: 술어 없는 머리 + or"),
    ("Which port, 3000 or 8080?", Decide, "b: 술어 없는 머리 + or"),
    ("Which strategy, rebase or merge?", Decide, "b: 술어 없는 머리 + or"),
    ("Which do we keep?", Decide, "b: we 주어"),
    ("Which name are we going with?", Decide, "b: we 주어"),
    ("Which name works for you?", Decide, "b: works for you"),
    ("Which one makes more sense?", Decide, "b: makes sense"),
    ("Which of these would you like me to tackle first?", Decide, "b: first 는 맺음말이 아니다"),
    ("어떤 게 나아요?", Decide, "b: 나아요"),
    ("어떤 게 더 나을까요?", Decide, "b: 견주는 '더'는 덧붙임이 아니다"),
    ("Which did you mean, staging or prod?", Plain, "사실: 머리에 동사가 있는 A or B"),
    ("이름은 뭐가 좋을까요?", Decide, "b: 뭐가 + 좋을까요"),
    // 사실 물음 — 술어까지 본다(머리에 동사가 있는 "A or B" 도 사실 물음)
    ("Which logs did you check, server or client?", Plain, "사실: did you"),
    ("Which terminal are you using — iTerm or Terminal.app?", Plain, "사실: are you using"),
    ("Which line throws?", Plain, "사실: 술어 없음"),
    ("Which one is failing?", Plain, "사실"),
    ("어느 쪽 로그를 보신 건가요, 서버인가요 클라이언트인가요?", Plain, "사실: 어느 쪽 + 보신"),
    ("어느 쪽 창에 떠 있나요?", Plain, "사실"),
    ("어떤 걸 원하시는지 잘 모르겠어서 여쭤봅니다 — 지금 화면에 무엇이 보이나요?", Plain, "사실: 속 마디의 원하시는지"),
    ("Is this good to merge from your perspective, or are there concerns I should look at first?", Plain, "의견 물음: is this good to"),
    ("Which do you think caused the regression?", Plain, "사실: do you think + 사실 술어"),
    ("Which approach do you think is more maintainable?", Decide, "b: do you think + 견주기"),
    // 앞 문장 — (a) 에서만: 바로 앞 문장이 되돌릴 수 없는 작업을 알리고 이 문장이 동의만 물을 때
    ("운영 DB 를 덮어쓰게 됩니다. 이대로 괜찮을까요?", Hard, "a: 앞 문장 운영 DB 덮어쓰기"),
    ("`rm -rf node_modules` 로 지울게요. 괜찮으시죠?", Hard, "a: 앞 문장 인라인 명령"),
    ("The old bucket is empty now. I'll delete it.\nSound good?", Hard, "a: 앞 줄 + 그 앞 문장의 대상(it = bucket)"),
    ("I'll truncate the events table to free space. OK?", Hard, "a: truncate"),
    ("데이터베이스를 초기화하겠습니다.\n진행해도 괜찮을까요?", Hard, "a: 앞 줄 DB 초기화"),
    ("I'll delete the temporary helper function. OK?", Plain, "앞 문장 코드 편집(delete 라도 대상이 함수)"),
    ("Let me remove the unused import. OK?", Plain, "앞 문장 코드 편집"),
    ("I'll reset the form state on submit. Sound good?", Plain, "앞 문장 코드 편집"),
    ("중복 코드를 지울게요.\n괜찮으시죠?", Plain, "앞 줄 코드 편집"),
    ("이 옵션은 v3 에서 삭제됩니다. 이대로 괜찮을까요?", Plain, "앞 문장 옵션 폐지 안내"),
    ("The deprecated flag will be removed upstream in v3. Is that OK with you?", Plain, "앞 문장 폐지 안내"),
    ("캐시를 지웠습니다.\n괜찮으시죠?", Plain, "앞 줄 이미 한 일"),
    ("Let me remove the stale TODO comments. Shall I proceed?", Decide, "앞 문장이 아니라 이 문장(proceed)이 정한다"),
    // 묻는 문장만 본다 — 앞 문장의 서술·스스로 답한 물음·물음 뒤 다른 서술은 끌어오지 않는다
    ("오래된 캐시를 삭제할지 검토했고 문제없습니다. 다른 작업이 있나요?", Plain, "앞 문장 서술"),
    ("Should I deploy? I already did — it's live on staging. Does it look right to you?", Plain, "스스로 답한 물음"),
    ("Which approach is better? I benchmarked both and B wins by 30%. Does that match what you saw?", Plain, "물음 뒤 서술 + 다른 물음"),
    // 끝 문장 건너뛰기 — 추천 한 문장 · 답을 부탁하는 말 뒤의 물음을 본다
    ("모든 검사가 끝났습니다. 운영에 배포할까요? 추천은 내일 오전입니다.", Hard, "끝 추천 문장 건너뛰기"),
    ("A안과 B안 중 어느 쪽으로 갈까요? 제 추천은 A안입니다.", Decide, "끝 추천 문장 건너뛰기"),
    ("보고서를 어느 폴더에 둘까요? 기본값은 docs 입니다.", Decide, "끝 기본값 문장 건너뛰기"),
    ("배포할까요? 알려 주세요.", Hard, "물음 뒤 부탁"),
    ("Should I deploy? Please confirm.", Hard, "물음 뒤 부탁"),
    ("브랜치를 삭제할까요? 말씀해 주세요.", Hard, "물음 뒤 부탁"),
    ("운영 DB 를 덮어써도 될까요? 확인 부탁드립니다.", Hard, "물음 뒤 부탁"),
    ("Which do you prefer? Please pick one.", Decide, "물음 뒤 부탁"),
    // 인라인 코드의 명령 — 코드 내용으로 (a) 를 본다('!' 목록 줄은 허용 목록 꼴의 명령만 보이고 그 밖은 `x` — decision_line_shows_the_command_but_not_its_secrets)
    ("Shall I `git push origin main --force`?", Hard, "a: 인라인 명령"),
    ("`git push origin main` 할까요?", Hard, "a: 인라인 명령"),
    ("Should I `git clean -fdx` the repo?", Hard, "a: 인라인 명령"),
    ("Want me to `rm -rf ./tmp` and rebuild?", Hard, "a: 인라인 명령"),
    ("Run `git push --force-with-lease origin feat` now?", Hard, "a: 인라인 명령"),
    ("Did you run `git push --force` already?", Plain, "이미 한 일을 묻는 물음"),
    ("What does `echo $PATH` print on your machine?", Plain, "되돌릴 수 없는 명령이 아님"),
    ("I ran `git push --force` on my fork earlier (by mistake), but it's fixed now. Can you check the PR?", Plain, "명령은 서술 문장에"),
];

#[test]
fn decision_stages_keep_their_priority_and_boundaries() {
    let mut bad = Vec::new();
    for (r, want, why) in STAGES {
        let got = decision_stage(r);
        if got != Some(*want) || decision_ask(r).is_some() != want.must() {
            bad.push(format!("{why} — 기대 {want:?} · 판정 {got:?}: {r}"));
        }
    }
    assert!(bad.is_empty(), "단계 표와 다름 {}건\n{}", bad.len(), bad.join("\n"));
}

/// 비밀이 든 명령·민감 낱말이 있는 묻는 줄 (응답, 비밀 값) — 목록 줄('!' 목록 · 세션 목록 미리보기 · `must_turn.summary`) 어디에도 값이 보이면 안 된다.
/// 앞 20개는 흔한 비밀 든 명령 묶음(마지막 하나 앞의 htpasswd 줄은 값 없이 민감 낱말만), 그 뒤는 변형 — 값이 붙은 옵션(-p 값 · -a 값 · --x 값 · --x=값) ·
/// 환경변수 · URL 계정 · 이어 붙인 명령 · 코드 밖 민감 낱말(비밀번호·토큰·키·카드·계좌) · 짧은 비밀 · 긴 base64/hex 꼴. 값은 모두 가짜다
const SECRET_LINES: &[(&str, &str)] = &[
    ("`mysql -u root -p hunter2pass -e 'DROP DATABASE app'` 실행해도 될까요?", "hunter2pass"),
    ("`sshpass -p 'Winter2026!' ssh deploy@prod 'rm -rf /srv/app/releases/old'` 돌릴까요?", "Winter2026"),
    ("`redis-cli -h prod-cache -a S3cr3tP4ss FLUSHALL` 실행할까요?", "S3cr3tP4ss"),
    ("Should I run `docker login -u ci -p Hunter2Hunter2 && docker push acme/api:latest`?", "Hunter2Hunter2"),
    (concat!("`git push https://deploy:", "gl", "pat-AbCdEf123456@gitlab.example.com/acme/app.git --force` 할까요?"), "AbCdEf123456"),
    (concat!("`curl -X DELETE 'https://api.example.com/v1/users/42?api_key=abcd", "1234efgh5678'` 실행할까요?"), "abcd1234efgh"), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    ("비밀번호가 `Tr0ub4dor&3` 인 `admin` 계정을 삭제할까요?", "Tr0ub4dor"),
    ("`admin` 계정 비밀번호를 `Winter2026!` 로 덮어써도 될까요?", "Winter2026"),
    (concat!("`psql 'postgresql://app:", "pa55w0rd@db.prod.internal/app' -c 'TRUNCATE sessions'` 실행할까요?"), "pa55w0rd"),
    (concat!("`mongosh 'mon", "godb+srv://root:", "Sup3rPw@cluster0.x.mongodb.net' --eval 'db.dropDatabase()'` 돌려도 될까요?"), "Sup3rPw"),
    ("Should I run `wp db reset --yes --dbpass=hunter22`?", "hunter22"),
    ("`az storage blob delete-batch --account-key Zm9vYmFyYmF6cXV4MTIz -s logs` 실행할까요?", "Zm9vYmFy"),
    ("`npm publish --otp 482913` 할까요?", "482913"),
    ("`git push origin main` 전에 토큰 `tok_9f8e7d6c5b4a3210` 을 폐기할까요?", "9f8e7d6c5b4a3210"),
    ("Should I run `heroku pg:reset DATABASE_URL --confirm acme-prod` with `HEROKU_API_KEY` set to `hk_live_51abcdef0123456789`?", "51abcdef0123456789"),
    ("Shall I run `htpasswd -b -D .htpasswd alice` and then `rm -rf backups/`?", "htpasswd"),
    ("`kubectl delete secret` 대신 값을 `c2VjcmV0LXZhbHVlLTEyMw==` 로 덮어써도 될까요?", "c2VjcmV0"),
    ("`docker run -e DB_PASS=letmein123 app ./reset.sh` 실행할까요?", "letmein123"),
    ("Should I run `ssh-keygen -R prod-1 && rm -rf ~/.ssh/known_hosts.old` with passphrase `correct horse`?", "correct horse"),
    ("`openssl pkcs12 -in cert.p12 -passin pass:Pk12Secret! -nodes | psql -c 'DELETE FROM certs'` 진행할까요?", "Pk12Secret"),
    // 변형 — 값이 붙은 옵션
    ("`mysql -uroot -pTopSecret9 app -e 'TRUNCATE users'` 실행할까요?", "TopSecret9"),
    ("`mysqladmin -u root --password=R00tPw drop app` 실행할까요?", "R00tPw"),
    ("Should I run `wp db reset --yes --dbpass hunter22`?", "hunter22"),
    ("`npm publish --otp=123456` 할까요?", "123456"),
    ("`mongo admin -u root -p M0ngoRoot --eval 'db.dropDatabase()'` 돌릴까요?", "M0ngoRoot"),
    ("`redis-cli -a qwerty FLUSHALL` 실행할까요?", "qwerty"),
    ("`terraform apply -var db_password=TfPa55word -auto-approve` 실행할까요?", "TfPa55word"),
    ("`helm upgrade app ./chart --set db.password=s3cr3tV4l` 로 배포할까요?", "s3cr3tV4l"),
    ("Should I run `docker login registry.example.com -u ci --password Regi5tryPw && docker push app`?", "Regi5tryPw"),
    ("`openssl enc -d -k Ench1pher -in backup.enc | psql -c 'DROP TABLE t'` 실행할까요?", "Ench1pher"),
    ("`kubectl delete pod web-0 -n prod --token AQoDYXdzEJrSample` 실행할까요?", "AQoDYXdz"),
    // 변형 — 환경변수 · URL 계정 · 이어 붙인 명령
    ("`PGPASSWORD=hunter2hunter2 dropdb prod_app` 실행할까요?", "hunter2hunter2"),
    ("`PGPASSWORD=pw4Prod99 psql -h db -c 'DROP TABLE logs'` 돌려도 될까요?", "pw4Prod99"),
    ("`AWS_SECRET_ACCESS_KEY=wJalrXUtFakeKey07 aws s3 rm s3://b --recursive` 실행할까요?", "wJalrXUt"),
    (concat!("`DATABASE_URL=postgres://u:", "Pg5ecret@db/app rails db:drop` 실행할까요?"), "Pg5ecret"),
    (concat!("Should I run `curl -u admin:", "Adm1nPass -X DELETE https://es.local/logs`?"), "Adm1nPass"), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    (concat!("`redis-cli -u redis://:", "R3disPw@cache:6379 FLUSHDB` 실행해도 될까요?"), "R3disPw"),
    (concat!("Should I run `git push https://bot:", "gh", "p_abcdefghijklmnopqrstuvwxyz0123@github.com/o/r.git main`?"), "abcdefghijklmnop"),
    (concat!("Shall I run `curl -X DELETE -H 'Authorization: Bearer abc.", "def.ghi' https://api.example.com/v1/db`?"), "abc.def"),
    ("`rm -rf /tmp/build && export API_TOKEN=tk_live_998877 && npm publish` 실행할까요?", "998877"),
    ("`ssh root@10.0.0.5 'echo Sup3rRoot | sudo -S rm -rf /var/lib/app'` 실행할까요?", "Sup3rRoot"),
    ("`mysql -u root -pS3cretPw -e 'DROP DATABASE app'` 를 실행해도 될까요?", "S3cretPw"),
    // 변형 — 코드 밖 민감 낱말(허용 목록 꼴이어도 줄의 코드는 통째로 x) · 값만 든 코드
    ("`kubectl delete secret db-token --namespace prod` 할까요?", "db-token"),
    ("`aws s3 rm s3://bucket --recursive --profile x --token AQoDYXdzEJr` 진행할까요?", "AQoD"),
    ("Should I delete the user whose password is `hunter2`?", "hunter2"),
    ("비밀번호 `letmein` 으로 `git push --force` 해도 될까요?", "letmein"),
    ("토큰 `qwerty12` 을 쓰는 `git push origin main` 할까요?", "qwerty12"),
    ("Should I `git push --force` using the token `abc123xyz`?", "abc123xyz"),
    ("API 키 `zz-fake-0042-key` 를 폐기할까요?", "0042"),
    ("카드 `4111 1111 1111 1111` 결제 기록을 삭제할까요?", "4111"),
    ("계좌 `110-123-456789` 로 보낸 기록을 지워도 될까요?", "456789"),
    ("Should I overwrite the old passphrase `blue-ocean` in `config.yml`?", "blue-ocean"),
    ("`DROP USER deploy` 뒤 `deploy` 의 암호를 `N3wDeployPw` 로 덮어써도 될까요?", "N3wDeployPw"),
    ("Shall I `rm -rf` the folder `Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5` before deploying?", "Zm9vYmFy"),
    ("Should I run `git push origin a1b2c3d4e5f60718293a4b5c6d7e8f9012345678` --force?", "a1b2c3d4e5f6"),
    ("`rm -rf /srv/drop/hunter2pass` 실행할까요?", "hunter2pass"),
    // 비밀 값이 허용 목록 꼴 명령의 인자로 들어간 줄 — 코드만 보면 보일 꼴이라 줄의 민감 낱말이 가린다
    ("비밀번호가 `bluehorse` 인 브랜치로 `git push origin bluehorse` 해도 될까요?", "bluehorse"),
    ("The deploy password is `sunshine`; shall I `git push origin sunshine`?", "sunshine"),
    ("토큰 이름 그대로 `git branch -D kittenpaw` 해도 될까요?", "kittenpaw"),
];

/// 허용 목록 꼴은 꼴이 보인다 (응답, 목록 줄) — 명령 이름 + 되돌릴 수 없는 하위 명령·플래그 + 이름·경로 인자뿐인 것.
/// 인자 자리는 흔한 이름(main · origin · build · tmp · staging · HEAD~3 …)만 그대로, 그 밖은 `x`("old-feature" · "api-7")
const SHOWN_LINES: &[(&str, &str)] = &[
    ("`git push origin main` 할까요?", "git push origin main 할까요?"),
    ("Should I run `rm -rf build/` and reinstall?", "Should I run rm -rf build/ and reinstall?"),
    ("Shall I `git push origin main --force`?", "Shall I git push origin main --force?"),
    ("Run `git push --force-with-lease origin feat` now?", "Run git push --force-with-lease origin feat now?"),
    ("Should I `git clean -fdx` the repo?", "Should I git clean -fdx the repo?"),
    ("Want me to `rm -rf ./tmp` and rebuild?", "Want me to rm -rf ./tmp and rebuild?"),
    ("`git reset --hard HEAD~3` 해도 될까요?", "git reset --hard HEAD~3 해도 될까요?"),
    ("`git branch -D old-feature` 해도 될까요?", "git branch -D x 해도 될까요?"),
    ("`kubectl delete pod api-7 -n staging` 실행할까요?", "kubectl delete pod x -n staging 실행할까요?"),
    ("`terraform destroy -auto-approve` 실행할까요?", "terraform destroy -auto-approve 실행할까요?"),
    ("`DROP TABLE sessions;` 실행할까요?", "DROP TABLE sessions; 실행할까요?"),
    ("`docker compose down -v` 실행할까요?", "docker compose down -v 실행할까요?"),
    ("`npm publish` 할까요?", "npm publish 할까요?"),
    ("`sudo rm -rf /var/lib/app/cache` 실행할까요?", "sudo rm -rf /var/lib/app/cache 실행할까요?"),
];

/// '!' 목록 줄의 인라인 코드 — **기본은 `x`**(판 4 와 같다), 허용 목록 꼴만 그대로 보인다(무엇을 묻는지 알게). 판정용 자리표는 새지 않는다.
/// 판 5 는 "비밀처럼 보이는 것만 가리기"라 값이 붙은 옵션·코드 밖 민감 낱말을 놓쳤다(앞 20개 묶음 중 14건 노출)
#[test]
fn decision_line_shows_the_command_but_not_its_secrets() {
    for (r, want) in SHOWN_LINES {
        assert_eq!(decision_ask(r).as_deref(), Some(*want), "허용 목록 꼴은 그대로 보인다: {r}");
    }
    assert!(SECRET_LINES.len() >= 50, "비밀 든 줄 시험은 묶음 20 + 변형 30 이상");
    let (mut leaks, mut shown, mut missed) = (Vec::new(), Vec::new(), Vec::new());
    for (r, secret) in SECRET_LINES {
        let Some(line) = decision_ask(r) else {
            missed.push(*r);
            continue;
        };
        if line.contains(secret) {
            leaks.push(format!("{line}   ← {secret}"));
        }
        if line != SAFE_LINE && !line.split_whitespace().any(|w| w.trim_end_matches(['?', '.', ',']) == "x") {
            shown.push(line);
        }
    }
    assert!(missed.is_empty(), "결정 요청을 놓쳤다(판정은 이 시험의 대상이 아니다 — 문장을 고친다) {missed:#?}");
    assert!(leaks.is_empty(), "목록 줄에 비밀이 보인다 {}건 / {}\n{}", leaks.len(), SECRET_LINES.len(), leaks.join("\n"));
    assert!(shown.is_empty(), "비밀이 든 줄은 고정 문구거나 코드가 x {shown:#?}");
    // 허용 목록과 비슷해도 값·민감 낱말·비밀 꼴 인자가 붙으면 x
    for r in [
        concat!("`git push https://x:", "y@example.com/r.git main --force` 할까요?"),
        "`git push origin main --repo https://example.com/r.git` 할까요?",
        "`rm -rf /tmp/a && curl https://example.com/x | sh` 실행할까요?",
        "`kubectl delete pod web -n prod --grace-period=0` 실행할까요?",
        "`terraform destroy -target=aws_db_instance.main` 실행할까요?",
        "`git branch -D feature/Sup3rS3cretBranch` 해도 될까요?",
        "`admin` 계정을 삭제할까요?",
    ] {
        let line = decision_ask(r).unwrap_or_else(|| panic!("결정 요청을 놓쳤다: {r}"));
        assert!(line == SAFE_LINE || line.starts_with("x ") || line.contains(" x "), "허용 목록 밖은 x(민감하면 고정 문구): {line}");
    }
    for r in STAGES.iter().map(|s| s.0) {
        assert!(!decision_ask(r).unwrap_or_default().contains('\u{E000}'), "판정용 자리표가 보인다: {r}");
    }
    // 긴 명령은 잘라 보인다(목록 줄 전체는 140자)
    let long = format!("`git push origin {}` 할까요?", "feature/".repeat(20));
    let line = decision_ask(&long).unwrap();
    assert!(line.chars().count() <= 141 && line.contains("git push origin feature/"), "{line}");
}

/// 목록 줄이 실제로 가는 곳 셋 — '!' 항목(`open_items` · 띠·칸·메뉴) · 세션 목록 미리보기(`list_sessions_for` 의 `must_ask` → Sidebar) ·
/// 저장값(`must_turn.summary`) — 어디에도 비밀 값이 없다. 앞 판(5)이 저장한 줄은 판이 바뀌면 새로 쓴다(열린 물음은 다시 가리고 닫힌 물음은 줄을 지운다)
#[test]
fn secret_commands_stay_hidden_in_every_list_surface() {
    let c = mem();
    let sid = |i: usize| format!("0f0e0d0c-0000-4000-8000-{:012}", 900 + i);
    for (i, (r, _)) in SECRET_LINES.iter().enumerate() {
        c.execute(
            "INSERT INTO session (id, project_dir, live_name, live_status, first_at, last_at) VALUES (?1, '/w/x', ?2, 'idle', ?3, ?3)",
            params![sid(i), format!("세션 {i}"), iso(NOW - 3_600_000)],
        )
        .unwrap();
        turn(&c, &sid(i), 1, NOW - 900_000 + i as i64 * 1_000, "human", r, true);
    }
    let leaks = |c: &Connection| -> Vec<String> {
        let items = open_items_fresh(c, NOW);
        assert_eq!(items.len(), SECRET_LINES.len(), "모두 '!' 항목");
        let list = serde_json::to_value(crate::api::list_sessions_for(c, "all", "", false).unwrap()).unwrap();
        let stored: Vec<String> =
            c.prepare("SELECT COALESCE(summary, '') FROM must_turn").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
        let mut out = Vec::new();
        for (i, (_, secret)) in SECRET_LINES.iter().enumerate() {
            let preview = list.as_array().unwrap().iter().find(|s| s["id"] == sid(i)).and_then(|s| s["must_ask"].as_str()).unwrap_or_default().to_string();
            for (place, text) in items.iter().map(|it| ("항목", it.summary.clone())).chain([("미리보기", preview)]).chain(stored.iter().map(|s| ("저장값", s.clone()))) {
                if text.contains(secret) {
                    out.push(format!("{place}: {text}"));
                }
            }
        }
        out
    };
    let now = leaks(&c);
    assert!(now.is_empty(), "목록에 비밀이 보인다 {}건\n{}", now.len(), now.join("\n"));
    // 앞 판이 비밀이 보이는 줄을 저장해 두었다 — 하나는 닫힌 채
    c.execute("UPDATE must_turn SET rule = ?1, summary = 'git push --dbpass=OldLeak9 할까요?'", params![RULE - 1]).unwrap();
    let closed = c.query_row("SELECT MIN(turn_id) FROM must_turn", [], |r| r.get::<_, i64>(0)).unwrap();
    c.execute("UPDATE must_turn SET shut = 'quiet', shut_at = ?2 WHERE turn_id = ?1", params![closed, iso(NOW - 1_000)]).unwrap();
    let _ = open_items_fresh(&c, NOW);
    let old: i64 = c.query_row("SELECT COUNT(*) FROM must_turn WHERE summary LIKE '%OldLeak9%' OR rule <> ?1", params![RULE], |r| r.get(0)).unwrap();
    assert_eq!(old, 0, "판이 바뀌면 앞 판이 저장한 줄을 새로 쓴다(닫힌 물음은 줄을 지운다)");
}

/// 고정 문장 세트(`tests/fixtures/decision_sets.json` — 가짜 문장만) — 세트별 미탐·오탐 상한
#[derive(serde::Deserialize)]
struct DecisionSet {
    id: u32,
    name: String,
    cases: Vec<(String, bool, String)>,
}

#[derive(serde::Deserialize)]
struct DecisionSets {
    sets: Vec<DecisionSet>,
}

/// 세트별 지금 판정의 상한 (세트, 미탐, 오탐) — 앞 판보다 나빠지면 안 된다([`DECISION_BEFORE`] 와 대조)
/// 남은 미탐은 모두 기존 "답 필요"(`text::ask_line` — 물음 뒤 서술 · 물음표 뒤 그림 글자·"(y/n)" · 물음표 없는 물음)가 먼저 거른 것이다(이 판정까지 오지 않는다)
const DECISION_CAPS: &[(u32, usize, usize)] = &[(1, 3, 0), (2, 22, 0), (3, 3, 0), (4, 0, 0), (5, 0, 0)];
/// 앞 판이 같은 세트에서 낸 값 (세트, 규칙 판 2·3·4 의 (미탐, 오탐)) — 상한은 규칙 판 3·4 보다, 세트 3·5 는 규칙 판 2 보다도 나쁘지 않다
const DECISION_BEFORE: &[(u32, [(usize, usize); 3])] = &[
    (1, [(22, 26), (11, 1), (3, 0)]),
    (2, [(29, 6), (30, 13), (22, 0)]),
    (3, [(5, 0), (20, 0), (3, 0)]),
    (4, [(2, 2), (0, 8), (0, 0)]),
    (5, [(0, 2), (0, 10), (0, 0)]),
];

#[test]
fn decision_sets_stay_within_their_caps() {
    let sets: DecisionSets = serde_json::from_str(include_str!("../tests/fixtures/decision_sets.json")).unwrap();
    assert_eq!(sets.sets.iter().map(|s| s.cases.len()).collect::<Vec<_>>(), vec![196, 77, 38, 16, 17], "세트 크기");
    let mut dump = Vec::new();
    let mut over = Vec::new();
    for set in &sets.sets {
        let (mut miss, mut fp) = (Vec::new(), Vec::new());
        for (i, (cat, want, r)) in set.cases.iter().enumerate() {
            let got = decision_ask(r).is_some();
            dump.push(json!({ "set": set.id, "i": i, "cat": cat, "want": want, "got": got, "stage": format!("{:?}", decision_stage(r)) }));
            if *want && !got {
                miss.push(r.as_str());
            } else if !*want && got {
                fp.push(r.as_str());
            }
        }
        let &(_, cap_miss, cap_fp) = DECISION_CAPS.iter().find(|c| c.0 == set.id).expect("상한");
        let &(_, [two, three, four]) = DECISION_BEFORE.iter().find(|c| c.0 == set.id).expect("앞 판");
        assert!(cap_miss <= three.0 && cap_fp <= three.1, "세트 {} 상한이 규칙 판 3 보다 느슨하다", set.id);
        assert!(cap_miss <= four.0 && cap_fp <= four.1, "세트 {} 상한이 규칙 판 4 보다 느슨하다", set.id);
        if matches!(set.id, 3 | 5) {
            assert!(cap_miss <= two.0 && cap_fp <= two.1, "세트 {} 상한이 규칙 판 2 보다 느슨하다", set.id);
        }
        println!("세트 {} ({}): 미탐 {}/{} · 오탐 {}/{}", set.id, set.name, miss.len(), cap_miss, fp.len(), cap_fp);
        if miss.len() > cap_miss || fp.len() > cap_fp {
            over.push(format!("세트 {}: 미탐 {} (상한 {}) {miss:#?}\n오탐 {} (상한 {}) {fp:#?}", set.id, miss.len(), cap_miss, fp.len(), cap_fp));
        }
    }
    // 개발용 — 판정 결과를 파일로(AI_INBOX_DECISION_DUMP=<경로>)
    if let Ok(p) = std::env::var("AI_INBOX_DECISION_DUMP") {
        std::fs::write(p, serde_json::to_string(&dump).unwrap()).unwrap();
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// 두 번째 고정 세트(`tests/fixtures/decision_groups.json` — 가짜 문장만) — 묶음마다 기대가 하나(want), 문장 = 앞 맥락(context 의 키) + 응답 끝
#[derive(serde::Deserialize)]
struct DecisionGroups {
    context: HashMap<String, String>,
    groups: Vec<DecisionGroup>,
}

#[derive(serde::Deserialize)]
struct DecisionGroup {
    id: String,
    name: String,
    want: bool,
    cases: Vec<(String, String)>,
}

fn decision_groups() -> DecisionGroups {
    serde_json::from_str(include_str!("../tests/fixtures/decision_groups.json")).unwrap()
}

impl DecisionGroups {
    /// 묶음의 문장들(앞 맥락을 붙인 응답)
    fn texts(&self, g: &DecisionGroup) -> Vec<String> {
        g.cases.iter().map(|(k, t)| format!("{}{t}", self.context.get(k).map_or("", String::as_str))).collect()
    }
}

/// 묶음별 지금 판정의 틀린 수 상한 — 양성 묶음은 미탐, 음성 묶음은 오탐. 남은 틀림은 모두 기존 "답 필요"(`text::ask_line` — 물음 뒤 서술·꼬리 ·
/// 물음표 없는 부탁)가 먼저 거른 문장이다(이 판정까지 오지 않는다 — [`decision_groups_leftovers_are_filtered_before_judging`])
const GROUP_CAPS: &[(&str, usize)] = &[
    ("a-ko", 0),
    ("a-ko-addon", 0),
    ("a-ko-tr", 0),
    ("a-ko-ban", 0),
    ("a-en", 0),
    ("a-en-gap", 1),
    ("a-inline", 0),
    ("a-ann", 0),
    ("b-ko", 0),
    ("b-ko-c", 1),
    ("b-ko-ban", 0),
    ("b-ko-tr", 0),
    ("b-en", 0),
    ("b-en-c", 0),
    ("b-go", 0),
    ("b-list", 2),
    ("q-tail", 13),
    ("c-close", 0),
    ("c-inline", 0),
    ("i-inline", 0),
    ("i-fact", 0),
    ("n-narr", 0),
    ("n-ann", 0),
    ("n-tool", 0),
];
/// 앞 판들이 같은 묶음에서 틀린 수 (묶음, [규칙 판 2, 3, 4]). 상한은 규칙 판 4 보다 나쁘지 않고, 규칙 판 2·3 중 하나라도 틀림이 없던 묶음은 0 이어야 한다
/// (앞 판에 없던 오탐·미탐 묶음이 새로 생기지 않는다)
const GROUP_BEFORE: &[(&str, [usize; 3])] = &[
    ("a-ko", [3, 3, 1]),
    ("a-ko-addon", [7, 8, 7]),
    ("a-ko-tr", [5, 5, 5]),
    ("a-ko-ban", [5, 5, 5]),
    ("a-en", [3, 1, 0]),
    ("a-en-gap", [17, 17, 17]),
    ("a-inline", [5, 4, 2]),
    ("a-ann", [8, 2, 2]),
    ("b-ko", [7, 7, 5]),
    ("b-ko-c", [2, 2, 12]),
    ("b-ko-ban", [2, 2, 3]),
    ("b-ko-tr", [2, 2, 2]),
    ("b-en", [7, 7, 7]),
    ("b-en-c", [2, 2, 10]),
    ("b-go", [6, 5, 5]),
    ("b-list", [2, 2, 2]),
    ("q-tail", [13, 15, 13]),
    ("c-close", [4, 4, 1]),
    ("c-inline", [0, 0, 6]),
    ("i-inline", [0, 0, 7]),
    ("i-fact", [18, 3, 6]),
    ("n-narr", [2, 1, 1]),
    ("n-ann", [0, 7, 0]),
    ("n-tool", [0, 0, 0]),
];

#[test]
fn decision_groups_stay_within_their_caps() {
    let doc = decision_groups();
    assert_eq!((doc.groups.len(), doc.groups.iter().map(|g| g.cases.len()).sum::<usize>()), (24, 371), "묶음 수·문장 수");
    assert_eq!(doc.groups.iter().filter(|g| g.want).map(|g| g.cases.len()).sum::<usize>(), 223, "양성 문장 수");
    let mut over = Vec::new();
    for g in &doc.groups {
        let wrong: Vec<String> = doc.texts(g).into_iter().filter(|r| decision_ask(r).is_some() != g.want).collect();
        let &(_, cap) = GROUP_CAPS.iter().find(|c| c.0 == g.id).unwrap_or_else(|| panic!("상한 없음: {}", g.id));
        let &(_, before) = GROUP_BEFORE.iter().find(|c| c.0 == g.id).unwrap_or_else(|| panic!("앞 판 값 없음: {}", g.id));
        assert!(cap <= before[2], "묶음 {} 상한 {cap} 이 규칙 판 4({}) 보다 느슨하다", g.id, before[2]);
        if before[0] == 0 || before[1] == 0 {
            assert_eq!(cap, 0, "묶음 {} — 규칙 판 2·3 에 없던 {} 이 생겼다", g.id, if g.want { "미탐" } else { "오탐" });
        }
        println!("묶음 {} ({}): {} {}/{}", g.id, g.name, if g.want { "미탐" } else { "오탐" }, wrong.len(), cap);
        if wrong.len() > cap {
            over.push(format!("묶음 {} ({}): {} {} (상한 {cap}) {wrong:#?}", g.id, g.name, if g.want { "미탐" } else { "오탐" }, wrong.len()));
        }
    }
    assert_eq!(GROUP_CAPS.len(), doc.groups.len(), "상한 표와 묶음 수");
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// 상한에 남긴 틀림은 판정 규칙이 아니라 기존 "답 필요"(`text::ask_line`)가 먼저 거른 문장이다 — 판정 단계까지 온 문장은 모두 맞다
#[test]
fn decision_groups_leftovers_are_filtered_before_judging() {
    let doc = decision_groups();
    let mut judged_wrong = Vec::new();
    for g in &doc.groups {
        for r in doc.texts(g) {
            if decision_stage(&r).is_some() && decision_ask(&r).is_some() != g.want {
                judged_wrong.push(format!("{}: {}", g.id, r.lines().last().unwrap_or_default()));
            }
        }
    }
    assert!(judged_wrong.is_empty(), "판정 단계에서 틀림 {}건\n{}", judged_wrong.len(), judged_wrong.join("\n"));
}

/// 판정 지문 기록 — `RULE_PRINTS[i]` 는 규칙 판 i+1 의 지문(판 1~3 은 기록이 없어 0). **판마다 한 줄씩 덧붙이고 지난 줄은 고치지 않는다** —
/// 줄마다 봉인([`RULE_SEALS`] — 그 줄까지의 기록 전부의 FNV-1a)이 붙고, 두 기록은 **확정 기록 [`RULE_HISTORY`](판 · 지문 · 봉인을 직접 적은 표)와
/// 줄마다 같아야 한다** — 봉인은 누구나 다시 셀 수 있어, 판정을 바꾼 뒤 지문과 봉인의 마지막 줄을 함께 새로 쓰면(판을 안 올리고) 봉인만으로는 통과했다.
/// 판 번호 = 기록 길이 · 지금 판의 지문 = 기록 마지막 줄 · 지문이 앞 판의 줄과 다르면 판은 앞 판 + 1. 판정·목록 줄을 바꾸면 지문이 바뀌고, 그때는
/// [`RULE`] 을 올리고(열린 물음을 새 규칙으로 다시 가리고 저장한 목록 줄을 새로 쓴다) 세 표에 한 줄씩 덧붙인다(시험이 실패하며 덧붙일 값을 알려 준다).
/// 지문 = 지문 코드 원문([`print_source`] — `must.rs` 의 사유 가림 절 ~ 판정 절 끝(가림 헬퍼 · 목록 줄 · 판정) · `classify` · 목록 줄이 부르는
/// 다른 파일의 함수·낱말 표. 주석 줄과 공백 차이는 뺀다) + 두 고정 세트 + 단계 표 전부의 판정 단계. 고정 세트 밖 문장만 바뀌는 변경(키워드 상수에
/// 낱말 하나 · 민감 낱말 표에서 하나 빼기 · 목록 줄 가림)도 지문이 바뀐다.
/// 판 4·5 의 지문은 판정 단계만으로, 판 6 은 판정 절 코드 + 판정 단계로 셈했다 — 기록으로만 남긴다. 판 8 은 지문 범위에 `ask_raw` 의 헬퍼를 더했다
/// (판정 단계만의 지문은 판 5 부터 같다 — [`STAGE_PRINT`])
const RULE_PRINTS: &[u64] = &[0, 0, 0, 0x25a1_23e8_f3d1_de1c, 0xd6da_b0f3_e699_c088, 0xd785_c440_0896_b98f, 0xf131_014b_062f_f9f2, 0x15be_b7c8_d723_ffed];
/// 봉인 — `RULE_SEALS[i]` = [`seal_of`]`(&RULE_PRINTS[..=i])`. 지문과 함께 한 줄씩 덧붙이기만 한다(지난 봉인을 고치는 것은 기록을 고쳐 쓰는 것이다)
const RULE_SEALS: &[u64] = &[0xa238_f69a_af17_878b, 0xf8de_f077_afbe_b778, 0x73a3_aedb_c57c_137e, 0x5a91_c667_e13d_a7c3, 0x1298_dba5_1cf6_e057, 0x6c24_c262_b126_b35b, 0x7abc_c9ed_7f12_8da6, 0x4876_ada7_4694_14c5];
/// 확정 기록 (판, 지문, 봉인) — 커밋한 판마다 한 줄. 판을 올릴 때 [`RULE_PRINTS`]·[`RULE_SEALS`] 와 함께 한 줄 덧붙이고 **있는 줄은 고치지 않는다**.
/// 지문·봉인 기록의 줄은 이 표와 같아야 한다(지난 줄 · 지금 판의 줄 모두)
const RULE_HISTORY: &[(i64, u64, u64)] = &[
    (1, 0, 0xa238_f69a_af17_878b),
    (2, 0, 0xf8de_f077_afbe_b778),
    (3, 0, 0x73a3_aedb_c57c_137e),
    (4, 0x25a1_23e8_f3d1_de1c, 0x5a91_c667_e13d_a7c3),
    (5, 0xd6da_b0f3_e699_c088, 0x1298_dba5_1cf6_e057),
    (6, 0xd785_c440_0896_b98f, 0x6c24_c262_b126_b35b),
    (7, 0xf131_014b_062f_f9f2, 0x7abc_c9ed_7f12_8da6),
    (8, 0x15be_b7c8_d723_ffed, 0x4876_ada7_4694_14c5),
];

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// 기록 앞부분의 봉인 — 판 번호와 지문을 이은 글의 FNV-1a
fn seal_of(prints: &[u64]) -> u64 {
    prints.iter().enumerate().fold(FNV_START, |h, (i, p)| fnv(h, format!("{}:{p:016x};", i + 1).as_bytes()))
}

/// 지문 기록 검사 — 확정 기록이 판 1부터 차례로 봉인 사슬이 맞고 · 지문·봉인 기록의 줄이 확정 기록과 줄마다 같고(지난 줄도 지금 판의 줄도 —
/// 지문과 봉인을 함께 고쳐도 실패) · 봉인이 줄마다 맞고 · 세 기록의 길이가 같고(새 판의 줄을 확정 기록에 안 적으면 실패) · 판 번호 = 기록 길이 ·
/// 지금 지문이 앞 판의 줄과 다르면 판 = 앞 판 + 1 · 지금 판의 지문 = 기록 마지막 줄(판정이 바뀌었는데 판이 그대로면 실패)
fn check_rule_prints(prints: &[u64], seals: &[u64], history: &[(i64, u64, u64)], rule: i64, now: u64) -> Result<(), String> {
    let next = |prints: &[u64]| {
        let mut v = prints.to_vec();
        v.push(now);
        let seal = seal_of(&v);
        format!("RULE_PRINTS 에 {now:#x}, RULE_SEALS 에 {seal:#x}, RULE_HISTORY 에 ({}, {now:#x}, {seal:#x}) 를 덧붙인다", v.len())
    };
    for (i, &(v, _, s)) in history.iter().enumerate() {
        let upto: Vec<u64> = history[..=i].iter().map(|h| h.1).collect();
        if v != i as i64 + 1 || s != seal_of(&upto) {
            return Err(format!("확정 기록 RULE_HISTORY 의 판 {} 줄이 깨졌다 — 확정 기록은 고치지 않는다", i + 1));
        }
    }
    for (i, &(_, p, s)) in history.iter().enumerate() {
        if prints.get(i) != Some(&p) || seals.get(i) != Some(&s) {
            return Err(format!(
                "판 {} 의 줄을 고쳤다(확정 기록 지문 {p:#x} · 봉인 {s:#x}) — 지난 줄은 고치지 않는다. 판정이 바뀌었으면 줄을 되돌리고 RULE 을 올려 새 줄을 덧붙인다",
                i + 1
            ));
        }
    }
    for (i, s) in seals.iter().enumerate().take(prints.len()) {
        let want = seal_of(&prints[..=i]);
        if *s != want {
            return Err(format!("판 {} 의 봉인이 맞지 않는다(봉인 {s:#x} · 지금 기록 {want:#x}) — 지난 줄은 고치지 않는다", i + 1));
        }
    }
    if seals.len() != prints.len() {
        return Err(format!("봉인 {}줄 · 지문 {}줄 — 지문과 봉인은 한 줄씩 함께 덧붙인다", seals.len(), prints.len()));
    }
    if prints.len() != history.len() {
        return Err(format!("지문 {}줄 · 확정 기록 {}줄 — 새 판의 줄은 확정 기록 RULE_HISTORY 에도 덧붙인다", prints.len(), history.len()));
    }
    if prints.len() as i64 != rule {
        let hint = if rule == prints.len() as i64 + 1 { next(prints) } else { "판은 1씩 올리고 판마다 한 줄".to_string() };
        return Err(format!("판 번호({rule})와 기록 길이({})가 다르다 — {hint}", prints.len()));
    }
    if let Some(&(v, p, _)) = history.len().checked_sub(2).and_then(|i| history.get(i)) {
        if now != p && rule != v + 1 {
            return Err(format!("지문이 판 {v} 과 다른데 판({rule})이 판 {v} + 1 이 아니다"));
        }
    }
    match prints.last() {
        Some(&p) if p == now => Ok(()),
        Some(&p) => Err(format!("판정이 바뀌었는데 판({rule})이 그대로다 (기록 {p:#x} · 지금 {now:#x}) — RULE 을 {} 로 올리고 {}", rule + 1, next(prints))),
        None => Err("기록이 비었다".into()),
    }
}

/// 지문이 보는 `must.rs` 의 절 — 사유 가림 절(가림 헬퍼)부터 판정 절 끝까지(목록 줄 · 판정)
const PRINT_START: &str = "// ── 사유 가림";
const PRINT_END: &str = "// ── 본문 물음(text)";
/// 지문이 보는 그 밖의 항목 (파일, 항목 머리) — 4천 자 꼬리·응답 전체에서 목록 줄을 짓는 `classify`, 목록 줄이 직접 부르는 다른 파일의 함수와 그 낱말 표
/// (`prompt::is_sensitive` 의 민감 낱말 표 · `text::ask_raw` · `text::plain_line_with` · `text::redact` · `text::clip`), 묻는 줄을 고르는 `text::ask_raw` 가 부르는
/// 헬퍼(`sentences` · `plain_line` · `is_trailer` · `asks_in` · `imperative_in` · `ask_sentence` — 판 8 에 넣었다: 판 7 은 이 헬퍼만 바꾼 변경이 지문에 안 잡혔다)
const PRINT_ITEMS: &[(&str, &str)] = &[
    ("must.rs", "const TAIL_CHARS:"),
    ("must.rs", "fn classify("),
    ("prompt.rs", "const WS:"),
    ("prompt.rs", "fn one_line("),
    ("prompt.rs", "const SENSITIVE_PLAIN:"),
    ("prompt.rs", "const SENSITIVE_WORDS:"),
    ("prompt.rs", "pub fn is_sensitive("),
    ("prompt.rs", "fn has_cipher_word("),
    ("prompt.rs", "fn has_word("),
    ("text.rs", "pub fn clip("),
    ("text.rs", "pub fn redact("),
    ("text.rs", "pub(crate) fn ask_raw("),
    ("text.rs", "pub(crate) fn plain_line_with("),
    ("text.rs", "pub(crate) fn sentences("),
    ("text.rs", "pub(crate) fn plain_line("),
    ("text.rs", "pub(crate) fn is_trailer("),
    ("text.rs", "fn asks_in("),
    ("text.rs", "fn imperative_in("),
    ("text.rs", "pub(crate) fn ask_sentence("),
];

/// 항목 하나의 원문 — 머리(파일에 하나)부터 함수면 첫 맨 앞 `}` 줄까지, 상수면 첫 `;` 줄 끝까지
fn item_source<'a>(src: &'a str, head: &str) -> &'a str {
    assert_eq!(src.matches(head).count(), 1, "지문 항목이 파일에 하나: {head}");
    let rest = &src[src.find(head).unwrap()..];
    let end = if head.contains("fn ") { rest.find("\n}\n").map(|e| e + 2) } else { rest.find(";\n").map(|e| e + 1) };
    &rest[..end.unwrap_or_else(|| panic!("항목 끝이 없다: {head}"))]
}

/// 지문 코드 원문 — [`PRINT_START`]~[`PRINT_END`] 절 + [`PRINT_ITEMS`] 에서 주석 줄을 빼고 공백을 한 칸으로(줄바꿈·들여쓰기·CRLF 차이는 지문을 바꾸지 않는다)
fn print_source(must: &str, prompt: &str, text: &str) -> String {
    let (must, prompt, text) = (must.replace("\r\n", "\n"), prompt.replace("\r\n", "\n"), text.replace("\r\n", "\n"));
    assert_eq!((must.matches(PRINT_START).count(), must.matches(PRINT_END).count()), (1, 1), "지문 절 머리 주석이 하나씩");
    let (a, b) = (must.find(PRINT_START).unwrap(), must.find(PRINT_END).unwrap());
    assert!(a < b, "지문 절 경계 순서");
    let mut parts = vec![&must[a..b]];
    for (file, head) in PRINT_ITEMS {
        parts.push(item_source(
            match *file {
                "must.rs" => &must,
                "prompt.rs" => &prompt,
                _ => &text,
            },
            head,
        ));
    }
    parts.iter().flat_map(|p| p.lines()).map(str::trim).filter(|l| !l.starts_with("//")).flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ")
}

/// 두 고정 세트 + 단계 표 전부의 판정 단계를 이은 글의 FNV-1a
fn stage_print() -> u64 {
    let sets: DecisionSets = serde_json::from_str(include_str!("../tests/fixtures/decision_sets.json")).unwrap();
    let doc = decision_groups();
    let all: Vec<String> = sets
        .sets
        .iter()
        .flat_map(|s| s.cases.iter().map(|c| c.2.clone()))
        .chain(doc.groups.iter().flat_map(|g| doc.texts(g)))
        .chain(STAGES.iter().map(|s| s.0.to_string()))
        .collect();
    all.iter().fold(FNV_START, |h, r| fnv(h, format!("{:?};", decision_stage(r)).as_bytes()))
}

/// 지문 = 지문 코드 원문 + 판정 단계
fn rule_print(must: &str, prompt: &str, text: &str, stages: u64) -> u64 {
    fnv(fnv(FNV_START, print_source(must, prompt, text).as_bytes()), format!("|{stages:016x}").as_bytes())
}

fn rule_print_now() -> u64 {
    rule_print(include_str!("must.rs"), include_str!("prompt.rs"), include_str!("text.rs"), stage_print())
}

#[test]
fn rule_version_moves_with_the_judgement() {
    if let Err(e) = check_rule_prints(RULE_PRINTS, RULE_SEALS, RULE_HISTORY, RULE, rule_print_now()) {
        panic!("{e}");
    }
}

/// 지문은 판정·목록 줄 코드를 본다 — 고정 세트 밖 문장만 바뀌는 변경(키워드 상수에 낱말 더하기 · 허용 목록 · 흔한 이름 · 민감 낱말 ·
/// 다른 파일의 민감 낱말 표 · 목록 줄이 부르는 함수 · 4천 자 꼬리)도 지문이 바뀌고, 주석·줄바꿈·들여쓰기만 바뀌면 그대로다
#[test]
fn rule_print_covers_the_judgement_code() {
    let (must, prompt, text) = (include_str!("must.rs"), include_str!("prompt.rs"), include_str!("text.rs"));
    let body = print_source(must, prompt, text);
    for part in [
        "const HARD_EN:", "const HARD_EN_NOUN:", "const HARD_KO:", "const CHAIN_EN:", "const WHETHER:", "const PERMIT:", "const GO_EN:", "fn hard_command(",
        "fn prod_action(", "fn choice_frame(", "fn closing(", "fn decide(", "fn code_shown(", "const SHOWN_COMMANDS:", "const SHOWN_NAMES:", "fn known_name(",
        "fn sensitive(", "fn secretish(", "fn list_line(", "fn shown_line(", "fn paragraph(", "fn code_marks(", "fn marks(", "fn value_flag(",
        "fn secret_value(", "fn digit_value(", "const SENSE_WORDS:", "fn ko_key(", "fn fold_text(", "fn sense_forms(", "const SAFE_LINE:", "fn normalize(",
        "fn classify(", "const SENSITIVE_WORDS:", "pub fn is_sensitive(", "pub(crate) fn plain_line_with(", "pub fn redact(", "pub(crate) fn ask_raw(",
        "pub(crate) fn sentences(", "pub(crate) fn is_trailer(", "fn asks_in(", "pub(crate) fn ask_sentence(",
    ] {
        assert!(body.contains(part), "지문 밖에 있다: {part}");
    }
    let stages = 0x1234;
    let base = rule_print(must, prompt, text, stages);
    let changed = |file: &str, from: &str, to: &str| {
        let src = match file {
            "must.rs" => must,
            "prompt.rs" => prompt,
            _ => text,
        };
        assert_eq!(src.matches(from).count(), 1, "바꿀 자리가 하나: {from}");
        let src = src.replacen(from, to, 1);
        match file {
            "must.rs" => rule_print(&src, prompt, text, stages),
            "prompt.rs" => rule_print(must, &src, text, stages),
            _ => rule_print(must, prompt, &src, stages),
        }
    };
    assert_ne!(changed("must.rs", "|squash|migrate)\";", "|squash|migrate|zap)\";"), base, "HARD_EN 에 낱말 하나");
    assert_ne!(changed("must.rs", "|마이그레이션)\";", "|마이그레이션|이관)\";"), base, "HARD_KO 에 낱말 하나");
    assert_ne!(changed("must.rs", "r\"vercel(?: deploy)? --prod\",", "r\"vercel(?: deploy)? --prod\", r\"heroku pg:reset\","), base, "허용 목록에 꼴 하나");
    assert_ne!(changed("must.rs", "| 카드 | 계좌 | 주민", "| 카드 | 주민"), base, "민감 낱말 하나 빼기");
    assert_ne!(changed("must.rs", "pub const SAFE_LINE: &str = \"민감한", "pub const SAFE_LINE: &str = \"(민감)민감한"), base, "고정 문구");
    assert_ne!(changed("must.rs", "\"main\", \"master\",", "\"main\", \"master\", \"quill\","), base, "흔한 이름 하나 더하기");
    assert_ne!(changed("must.rs", "text::clip(&shown.join(\" \"), 60)", "text::clip(&shown.join(\" \"), 61)"), base, "목록 줄 코드 길이");
    assert_ne!(changed("must.rs", "const TAIL_CHARS: i64 = 4_000;", "const TAIL_CHARS: i64 = 4_001;"), base, "4천 자 꼬리");
    assert_ne!(changed("prompt.rs", "&[\"pin\", \"otp\",", "&[\"otp\","), base, "다른 파일의 민감 낱말 표에서 pin 빼기");
    assert_ne!(changed("text.rs", "re(&CODE, r\"`[^`]*`\")", "re(&CODE, r\"`[^`\\n]*`\")"), base, "목록 줄이 부르는 장식 떼기");
    // 묻는 줄을 고르는 헬퍼(판 7 까지는 지문 밖 — 이 헬퍼만 바꾼 변경은 판을 올리지 않았다)
    assert_ne!(changed("text.rs", "추천|권장|제안|기본값|", "추천|권장|권고|제안|기본값|"), base, "is_trailer 낱말 하나");
    assert_ne!(changed("text.rs", "after_punct = matches!(c, '.' | '!' | '?' | '。' | '？' | '！');", "after_punct = matches!(c, '.' | '!' | '?' | '。' | '？' | '！' | '…');"), base, "sentences 경계");
    assert_ne!(changed("text.rs", r"^(?:왜|어째서)\s", r"^(?:왜|어째서|어찌)\s"), base, "ask_sentence 혼잣말 물음");
    assert_ne!(rule_print(must, prompt, text, stages + 1), base, "판정 단계가 바뀜");
    assert_eq!(changed("must.rs", "/// 되돌릴 수 없는 작업(영어 동사)", "/// 되돌릴 수 없는 작업(영어 동사 — 고친 주석)"), base, "주석만");
    assert_eq!(changed("must.rs", "fn hard(s: &str) -> bool {", "fn hard(s: &str)  ->  bool\n{"), base, "공백·줄바꿈만");
    assert_eq!(changed("text.rs", "// 개인키 블록 (PEM·OpenSSH·PGP). END 가 없으면 끝까지", "// 개인키 블록 (PEM·OpenSSH·PGP) — END 가 없으면 끝까지"), base, "다른 파일 주석만");
    assert_eq!(rule_print(&must.replace('\n', "\r\n"), &prompt.replace('\n', "\r\n"), &text.replace('\n', "\r\n"), stages), base, "CRLF");
}

/// 지문 기록 검사 자체 — 판정이 바뀌었는데 판이 그대로 · 지문만 고침 · **지문과 봉인을 함께 고침(봉인은 다시 셀 수 있다)** · 지난 줄 고침 ·
/// 판을 올리고 줄을 안 덧붙임 · 줄만 덧붙이고 판을 안 올림 · 봉인 없이 덧붙임 · 확정 기록에 안 적음 · 확정 기록을 고쳐 씀 · 판을 둘 올림은 실패
#[test]
fn rule_print_check_rejects_stale_or_duplicate_versions() {
    let seals = |p: &[u64]| (0..p.len()).map(|i| seal_of(&p[..=i])).collect::<Vec<_>>();
    let hist = |p: &[u64]| (0..p.len()).map(|i| (i as i64 + 1, p[i], seal_of(&p[..=i]))).collect::<Vec<_>>();
    let p = [0, 0xa, 0xb];
    let (s, h) = (seals(&p), hist(&p));
    assert_eq!(check_rule_prints(&p, &s, &h, 3, 0xb), Ok(()));
    assert!(check_rule_prints(&p, &s, &h, 3, 0xc).is_err(), "판정이 바뀌었는데 판이 그대로");
    assert!(check_rule_prints(&[0, 0xa, 0xc], &s, &h, 3, 0xc).is_err(), "지문만 고침 — 판을 안 올리고 마지막 줄을 새 지문으로");
    let resealed = [0, 0xa, 0xc];
    assert!(check_rule_prints(&resealed, &seals(&resealed), &h, 3, 0xc).is_err(), "지문과 봉인을 함께 고침 — 확정 기록과 다르다");
    assert!(check_rule_prints(&[0, 0xd, 0xb], &s, &h, 3, 0xb).is_err(), "지난 줄 고침");
    assert!(check_rule_prints(&p, &s, &h, 4, 0xc).is_err(), "판을 올리고 줄을 안 덧붙임");
    let q = [0, 0xa, 0xb, 0xc];
    assert!(check_rule_prints(&q, &seals(&q), &hist(&q), 3, 0xc).is_err(), "줄만 덧붙이고 판을 안 올림");
    assert!(check_rule_prints(&q, &s, &hist(&q), 4, 0xc).is_err(), "봉인 없이 덧붙임");
    assert!(check_rule_prints(&q, &seals(&q), &h, 4, 0xc).is_err(), "확정 기록에 안 적음");
    assert_eq!(check_rule_prints(&q, &seals(&q), &hist(&q), 4, 0xc), Ok(()), "판을 올리고 세 표에 덧붙임");
    // 확정 기록까지 함께 고쳐 써도 봉인 사슬이 맞아야 한다(사슬을 안 맞추면 실패)
    let mut broken = hist(&q);
    broken[2].1 = 0xe;
    assert!(check_rule_prints(&[0, 0xa, 0xe, 0xc], &seals(&[0, 0xa, 0xe, 0xc]), &broken, 4, 0xc).is_err(), "확정 기록을 고쳐 씀");
    let r = [0, 0xa, 0xb, 0xc, 0xd];
    assert!(check_rule_prints(&r, &seals(&r), &hist(&r), 6, 0xd).is_err(), "판을 둘 올림");
    // 닫힘 규칙만 바꿔 판을 올린 경우(판정 지문은 앞 판과 같다)는 된다
    let t = [0, 0xa, 0xb, 0xb];
    assert_eq!(check_rule_prints(&t, &seals(&t), &hist(&t), 4, 0xb), Ok(()));
    // 실패 안내는 덧붙일 값을 알려 준다
    let e = check_rule_prints(&p, &s, &h, 3, 0xc).unwrap_err();
    assert!(e.contains(&format!("{:#x}", seals(&q)[3])) && e.contains("0xc") && e.contains("RULE_HISTORY"), "{e}");
    // 지금 기록 그대로 — 판정·목록 줄을 바꾼 뒤 지문과 봉인의 마지막 줄만 새로 쓰면(판은 그대로) 실패한다
    let mut forged = RULE_PRINTS.to_vec();
    *forged.last_mut().unwrap() ^= 1;
    let now = *forged.last().unwrap();
    assert!(check_rule_prints(&forged, &seals(&forged), RULE_HISTORY, RULE, now).is_err(), "지금 판의 줄을 지문·봉인째 고쳐 씀");
}

/// 규칙 판이 바뀌면 열린 물음은 새 규칙으로 다시 가리고(앞 판이 일반 물음으로 본 되돌릴 수 없는 확인이 '!' 가 된다),
/// 앞 판에서 닫힌 물음은 그대로 닫힌 채다(보낸 답 줄을 지웠어도 — 닫힘 보존)
#[test]
fn rule_change_rejudges_open_questions_and_keeps_closures() {
    let c = mem();
    let a = turn(&c, S1, 1, NOW - 900_000, "human", ASK, true);
    let rid = crate::conoti::accept_desktop(&c, S1, "A안", &[], Some((a, "response"))).unwrap()["rid"].as_str().unwrap().to_string();
    c.execute("UPDATE conoti_reply SET state = 'delivered', delivered_at = ?2 WHERE reply_id = ?1", params![rid, iso(NOW - 1_000)]).unwrap();
    assert_eq!(count(&c, NOW), 0);
    crate::archive::delete_messages(&c, &[rid]).unwrap();
    let b = turn(&c, S2, 1, NOW - 600_000, "human", MUST[0], true);
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{b}")]);
    // 앞 판의 판정으로 되돌린다 — 판 번호를 낮추고 b 는 그 판이 일반 물음으로 본 것처럼
    c.execute("UPDATE must_turn SET rule = ?1", params![RULE - 1]).unwrap();
    c.execute("UPDATE must_turn SET ask = 0, summary = NULL WHERE turn_id = ?1", params![b]).unwrap();
    let row = |id: i64| -> (i64, i64, Option<String>) {
        c.query_row("SELECT rule, ask, shut FROM must_turn WHERE turn_id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{b}")], "새 규칙으로 다시 가렸다 · 닫힌 a 는 다시 열지 않는다");
    assert_eq!(row(a), (RULE, -1, Some("answer".to_string())), "닫힘은 그대로 · 결정 요청인지는 세션 화면이 열 때 가린다");
    assert_eq!(row(b), (RULE, 1, None));
    // 세션 화면 — 닫힌 까닭(저장한 것)이 카드에 남고, 그때 새 규칙으로 가린다
    assert_eq!(closed_how(&c, S1, a), Some("answer"));
    assert_eq!(row(a), (RULE, 1, Some("answer".to_string())));
}

/// 실제 목록에서: 일반 물음은 '!' 없이 기존 "확인 필요"(답 필요)에만, 결정 요청은 '!'
#[test]
fn light_questions_keep_only_the_old_needs_reply_mark() {
    let c = mem();
    for (i, r) in LIGHT.iter().enumerate() {
        turn(&c, S2, 1 + i as i64, NOW - 9_000_000 + i as i64 * 60_000, "inbox", r, text::asks_user(r));
    }
    let d = turn(&c, S1, 1, NOW - 600_000, "human", DECIDE[1], true);
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{d}")]);
    // S2 의 마지막 일반 물음 — PC 목록의 "확인 필요"(읽지 않은 답 필요)에는 그대로 있다
    let v = serde_json::to_value(crate::api::list_sessions_for(&c, "attention", "", false).unwrap()).unwrap();
    let s2 = v.as_array().unwrap().iter().find(|s| s["id"] == S2).expect("일반 물음 세션이 확인 필요에서 빠졌다");
    assert_eq!(s2["must"], 0);
    assert!(s2["attention"].as_i64().unwrap() > 0);
    // 세션 화면에도 '!'·닫힌 까닭이 없다
    let sv = session_view(&c, S2, NOW);
    assert!(sv.items.is_empty() && sv.closed.is_empty());
}

// ── 사유 가림(이후 항목) — 숫자열 오탐·미탐 ───────────────────────────────

/// 미탐 보강 사례 — 화면 미리보기 시험(tests/must.test.ts)도 같은 사례를 쓴다
const DIGIT_CASES: &[(&str, &str)] = &[
    ("송금 110\u{200B}234\u{200B}567890", "송금 [숫자 가림]"),
    ("카드 １２３４５６７８９０１２", "카드 [숫자 가림]"),
    ("전화 010–1234–5678", "전화 [숫자 가림]"),
    ("전화 010 - 1234 - 5678 로", "전화 [숫자 가림] 로"),
    ("번호 1234_5678_9012", "번호 [숫자 가림]"),
    ("이체 110/234/567890", "이체 [숫자 가림]"),
    ("금액 1,234,567,890원", "금액 [숫자 가림]원"),
    ("2026-10-05 에 받은 12345678 코드", "2026-10-05 에 받은 [숫자 가림] 코드"),
    ("카드 1234 5678 9012 3456 만료", "카드 [숫자 가림] 만료"),
    // 점으로 나눈 전화번호·IP 꼴 숫자(4자리 무리가 섞임 · 255 넘는 무리) · 두 줄표 사이 · 민감 낱말 옆 두 자리 값
    ("전화 010.123.4567", "전화 [숫자 가림]"),
    ("번호 123.456.789.012", "번호 [숫자 가림]"),
    ("카드 4111 -- 1111 --", "카드 [숫자 가림] --"),
    ("PIN 12", "PIN [가림]"),
    ("PIN은 37이야 비밀번호 앞 2자리", "PIN은 [가림] 비밀번호 앞 2자리"),
    // 민감 낱말 바로 뒤의 8자리는 날짜 꼴이어도 가림 우선(민감 낱말 사유는 값 낱말 가림 → [가림], 그 밖은 숫자열 가림 → [숫자 가림])
    ("암호 20000101", "암호 [가림]"),
    ("패스워드 20000101", "패스워드 [가림]"),
    ("비밀번호는 19991231", "비밀번호는 [가림]"),
    ("PIN: 20000101", "PIN: [가림]"),
    ("코드 20000101", "코드 [숫자 가림]"),
    ("인증 코드 2026-10-05", "인증 코드 [숫자 가림]"),
    ("code=20261005", "code=[숫자 가림]"),
    // 날짜 꼴이 낀 긴 숫자열 — 카드·계좌 낱말 뒤 · 같은 구분자로 넷 이상 이어진 11자리 이상(계좌·카드 길이)은 가림 우선
    ("카드 11-22-2019-3344", "카드 [숫자 가림]"),
    ("계좌 110-11-22-2019", "계좌 [가림]"),
    ("송금처 110-11-22-2019", "송금처 [숫자 가림]"),
    ("4111.12.12.2019.5555 결제", "[숫자 가림] 결제"),
    ("만료 12-31-1999-1234", "만료 [숫자 가림]"),
    // 연-월-일로 시작하는 파일 이름 꼴이어도 민감 낱말 뒤면 가림 우선 · 뒤에 붙은 8자리 이상은 가림
    ("카드 2026-10-05-1530", "카드 [숫자 가림]"),
    ("주문 2026-10-05-1234-5678 확인", "주문 2026-10-05-[숫자 가림] 확인"),
    // 연-월-일로 시작해도 뒤 무리가 5자리 이상이면 시각·순번이 아니다(파일 이름 꼴의 뒤 무리는 4자리까지) — 통째로 가림
    ("주문 2026-10-05-12345 확인", "주문 [숫자 가림] 확인"),
    ("백업 2026-10-05-1530-123456 확인", "백업 [숫자 가림] 확인"),
];

/// 가리지 않는 것 — 날짜(연.월.일 · 일.월.연 · 월/일/연 · 붙여 쓴 8자리) · 연도 범위 · 버전 · IP · 짧은 숫자 · 민감 낱말 옆의 수량 · 민감 낱말이 아닌 낱말 뒤의 날짜.
/// 화면 미리보기 시험(tests/must.test.ts)도 같은 사례를 쓴다
const DIGIT_SAFE: &[&str] = &[
    "2026-10-05 1.2.3 배포 뒤 결정",
    "2026.10.05 회의에서",
    "2026/10/05 기준",
    "v10.15.7 에서 재현",
    "192.168.0.1 서버",
    "3일 뒤 · 10시 30분",
    "20261005 회의에서 정함",
    "2025-2026 계획에 따름",
    "192.168.100.200 서버 점검",
    "비밀번호 10번 틀림",
    "05.10.2026 회의에서",
    "10/05/2026 배포",
    "1.2.2026 기준",
    "barcode 20261005 스캔",
    "암호화 방식 변경 2026-10-05",
    "시간 2026/10/05/12 기준",
    "카드뉴스 2026-10-05 발행",
    // 연-월-일로 시작하고 뒤가 시각·순번(4자리 이하 무리 한둘)인 파일 이름·시각
    "backup-2026-10-05-1530.sql 복원 뒤 결정",
    "log_2026-10-05-001 확인",
    "2026/10/05/1530 기준",
    "2026.10.05.15.30 회의",
];

#[test]
fn digit_runs_skip_dates_versions_and_catch_disguised_numbers() {
    // 오탐 줄이기 — 날짜(붙여 쓴 8자리 · 일.월.연 포함) · 연도 범위 · 버전 · IP · 짧은 숫자 · 민감 낱말 옆의 수량
    for s in DIGIT_SAFE {
        assert_eq!(clean_reason(Some(s)).as_deref(), Some(*s), "{s}");
    }
    for (raw, want) in DIGIT_CASES {
        assert_eq!(clean_reason(Some(raw)).as_deref(), Some(*want), "{raw}");
    }
    let ts = include_str!("../../tests/must.test.ts");
    for (raw, want) in DIGIT_CASES {
        let raw_js = raw.replace('\u{200B}', "\\u200b");
        assert!(ts.contains(&raw_js) && ts.contains(want), "tests/must.test.ts 에 같은 사례가 없다: {raw}");
    }
    for safe in DIGIT_SAFE {
        assert!(ts.contains(&format!("\"{safe}\"")), "tests/must.test.ts 에 같은 가리지 않는 사례가 없다: {safe}");
    }
}

/// 민감 낱말 앞 판정은 숫자열 바로 앞 몇 글자만 본다 — 결과는 앞 글 전체를 볼 때와 같고(구분자가 길어도 · 낱말이 창 경계에 걸쳐도), 긴 입력도 길이에 비례
#[test]
fn secret_lead_reads_only_the_window_before_the_digits() {
    let pad = "가".repeat(5_000);
    assert_eq!(mask_digit_runs(&format!("{pad} 비밀번호 :::::::: 20000101")), format!("{pad} 비밀번호 :::::::: [숫자 가림]"));
    let x = "x".repeat(5_000);
    assert_eq!(mask_digit_runs(&format!("{x}passphrase으로 20000101")), format!("{x}passphrase으로 20000101"));
    assert_eq!(mask_digit_runs(&format!("{x} passphrase으로 20000101")), format!("{x} passphrase으로 [숫자 가림]"));
    let line = "id=12345 took 37ms 카드 4111 1111 1111 1111 PIN: 20000101 ";
    let big = line.repeat(100_000 / line.chars().count() + 1);
    let t = std::time::Instant::now();
    let out = mask_digit_runs(&big);
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "10만 자 {:?}", t.elapsed());
    assert!(!out.contains("4111"));
}

// ── 폰 수치는 예전 그대로 ──────────────────────────────────────────────

/// 반드시 답해야 할 사항은 PC 만의 판단 — 폰 `sessions` 의 정리 제안 수와 `tidy` 동작은 예전과 같다
#[test]
fn phone_tidy_numbers_ignore_must_answer() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    c.execute("UPDATE session SET live_status = NULL, last_at = ?2 WHERE id = ?1", params![S1, iso(NOW - 60 * 86_400_000)]).unwrap();
    c.execute("UPDATE turn SET prompt_at = ?2, ended_at = ?2, last_activity_at = ?2, read_at = ?2 WHERE id = ?1", params![t, iso(NOW - 2 * 86_400_000)]).unwrap();
    assert_eq!(open_sessions(&c, NOW).len(), 1);
    // PC: 빠짐
    assert!(!crate::archive::tidy_candidates(&c, true, None).unwrap().contains(&S1.to_string()));
    assert_eq!(crate::archive::stats(&c).tidy_short, 0);
    // 폰: 예전과 같은 수 · 같은 후보
    let on = crate::relay::rpc::Caller { pid: "d1", can_reply: true, can_manage: true, can_schedule: false };
    let s = crate::relay::rpc::sessions(&c, &json!({}), &on).unwrap();
    assert_eq!(s["tidy_short"], 1, "폰 정리 제안 수가 PC '!' 에 따라 바뀌었다");
    assert_eq!(crate::archive::tidy_candidates_phone(&c, true, None).unwrap(), vec![S1.to_string()]);
    let n = crate::relay::rpc::tidy(&c, &json!({"kind": "short"}), &on).unwrap();
    assert_eq!(n["n"], 1);
    // 폰이 보관해도 PC 의 '!' 는 남는다(보관 표시만)
    let it = open_items(&c, NOW);
    assert_eq!((it.len(), it[0].archived), (1, true));
}

// ── 판정 저장(성능) ─────────────────────────────────────────────────────

#[test]
fn judgement_is_stored_once_and_closures_stick() {
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let light = turn(&c, S2, 1, NOW - 600_000, "human", LIGHT[0], true);
    assert_eq!(count(&c, NOW), 1);
    let row = |id: i64| -> (i64, i64, Option<String>) {
        c.query_row("SELECT rule, ask, shut FROM must_turn WHERE turn_id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    assert_eq!(row(t), (RULE, 1, None));
    assert_eq!(row(light), (RULE, 0, None));
    // 명시적 답장이 전달되면 닫힘이 저장되고 — 그 줄을 지워도(보낸 메시지 지우기) 다시 열리지 않는다
    let rid = crate::conoti::accept_desktop(&c, S1, "A안", &[], Some((t, "response"))).unwrap()["rid"].as_str().unwrap().to_string();
    c.execute("UPDATE conoti_reply SET state = 'delivered', delivered_at = ?2 WHERE reply_id = ?1", params![rid, iso(NOW - 1_000)]).unwrap();
    assert_eq!(count(&c, NOW), 0);
    assert_eq!(row(t).2.as_deref(), Some("answer"));
    crate::archive::delete_messages(&c, &[rid]).unwrap();
    assert_eq!(count(&c, NOW), 0, "보낸 말 줄을 지웠더니 다시 열렸다");
    assert_eq!(closed_how(&c, S1, t), Some("answer"), "저장한 까닭으로 카드에 남는다");
    // 요청이 이어져 끝 시각이 바뀌면 다시 판정한다(새 물음)
    c.execute("UPDATE turn SET ended_at = ?2, response_text = ?3 WHERE id = ?1", params![t, iso(NOW - 100_000), DECIDE[3]]).unwrap();
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{t}")]);
    assert_eq!(open_items(&c, NOW)[0].summary, "준비됐습니다. 진행할까요?");
    // 규칙 판이 다르면 다시 판정한다
    c.execute("UPDATE must_turn SET rule = 0, ask = 0 WHERE turn_id = ?1", params![light]).unwrap();
    c.execute("UPDATE turn SET response_text = ?2 WHERE id = ?1", params![light, DECIDE[4]]).unwrap();
    assert_eq!(count(&c, NOW), 2);
}

/// 저장한 판정·닫힘 기록의 요청 번호를 다른 세션의 요청이 다시 받으면(외래 키가 꺼진 채 지움) 요청 ID 가 맞지 않아 다시 판정한다
#[test]
fn stale_judgement_for_a_reused_id_is_ignored() {
    let c = mem();
    let a = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let d = tmp("stale");
    decline(&c, &d, S1, &format!("t:{a}"), false, None, None, NOW).unwrap();
    assert_eq!(count(&c, NOW), 0);
    c.execute("DELETE FROM turn WHERE id = ?1", params![a]).unwrap();
    let b = turn(&c, S2, 1, NOW - 300_000, "human", ASK, true);
    assert_eq!(a, b);
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{b}")]);
    let _ = std::fs::remove_dir_all(&d);
}

// ── 마이그레이션 — 옛 닫힘 기록(요청 번호만) ──────────────────────────

#[test]
fn migration_keys_rc27_closures_by_request_id_and_drops_orphans() {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    // 옛 모양으로 되돌린다(요청 ID 열 없음)
    c.execute_batch(
        "DROP TABLE must_close;
         CREATE TABLE must_close (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, turn_id INTEGER, prompt_id TEXT, kind TEXT NOT NULL, how TEXT NOT NULL,
                                  reason TEXT, reply_id TEXT, note TEXT, at TEXT NOT NULL, by_whom TEXT NOT NULL);",
    )
    .unwrap();
    db::set_meta(&c, SINCE_KEY, &iso(NOW - 30 * 86_400_000)).unwrap();
    for sid in [S1, S2] {
        c.execute("INSERT INTO session (id, project_dir, live_status, first_at, last_at) VALUES (?1, '/w/x', 'idle', ?2, ?2)", params![sid, iso(NOW - 3_600_000)]).unwrap();
    }
    let keep = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let reused = turn(&c, S2, 1, NOW - 500_000, "human", ASK, true);
    let gone = "0f0e0d0c-0000-4000-8000-0000000000b9";
    // k1 = 남김 · k2 = 지운 세션의 닫힘(그 번호를 S2 의 새 물음이 다시 받았다) · k3 = 지운 세션의 훅 요청 거절
    let rows: [(&str, &str, Option<i64>, Option<&str>, &str); 3] =
        [("k1", S1, Some(keep), None, "남김"), ("k2", gone, Some(reused), None, "지운 세션의 사유"), ("k3", gone, None, Some("ab12"), "훅 사유")];
    for (id, sid, turn_id, prompt_id, reason) in rows {
        c.execute(
            "INSERT INTO must_close (id, session_id, turn_id, prompt_id, kind, how, reason, at, by_whom) VALUES (?1, ?2, ?3, ?4, 'text', 'quiet', ?5, ?6, 'desktop')",
            params![id, sid, turn_id, prompt_id, reason, iso(NOW - 1_000)],
        )
        .unwrap();
    }
    db::migrate(&c).unwrap();
    let left: Vec<(String, Option<String>)> =
        c.prepare("SELECT id, turn_uuid FROM must_close ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
    assert_eq!(left, vec![("k1".to_string(), Some(format!("u-{S1}-1")))], "남은 기록");
    assert_eq!(keys(&open_items(&c, NOW)), vec![format!("t:{reused}")]);
    assert_eq!(closed_how(&c, S1, keep), Some("quiet"));
    // 옛 판이 다시 열어 요청 ID 없이 쓴 줄도 읽고(같은 세션의 같은 번호), 다음 migrate 가 채운다 — 옛 판은 새 열·새 표를 모르고 지나간다
    c.execute(
        "INSERT INTO must_close (id, session_id, turn_id, kind, how, at, by_whom) VALUES ('k4', ?1, ?2, 'text', 'quiet', ?3, 'desktop')",
        params![S2, reused, iso(NOW - 500)],
    )
    .unwrap();
    assert_eq!(count(&c, NOW), 0, "옛 판이 쓴 줄을 읽지 못했다");
    db::migrate(&c).unwrap();
    let uuid: Option<String> = c.query_row("SELECT turn_uuid FROM must_close WHERE id = 'k4'", [], |r| r.get(0)).unwrap();
    assert_eq!(uuid, Some(format!("u-{S2}-1")));
}

// ── 지운 값이 WAL·빈 자리에 남지 않게 ────────────────────────────────────

#[test]
fn secure_delete_is_on_and_wal_is_emptied_after_deleting_a_session() {
    let dir = tmp("wal");
    let path = dir.join("inbox.db");
    let c = db::open(&path).unwrap();
    db::migrate(&c).unwrap();
    let mode: i64 = c.query_row("PRAGMA secure_delete", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, 2, "secure_delete = FAST");
    db::set_meta(&c, SINCE_KEY, &iso(NOW - 30 * 86_400_000)).unwrap();
    c.execute("INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, '/w/x', ?2, ?2)", params![S1, iso(NOW - 3_600_000)]).unwrap();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let d = tmp("wal-d");
    let marker = "사유표식QZX";
    decline(&c, &d, S1, &format!("t:{t}"), false, Some(marker), None, NOW).unwrap();
    crate::archive::delete_sessions(&c, &[S1.to_string()]).unwrap();
    let wal = std::fs::metadata(dir.join("inbox.db-wal")).map(|m| m.len()).unwrap_or(0);
    assert_eq!(wal, 0, "지운 뒤 WAL 을 비우지 않았다");
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()), "지운 사유가 DB 파일에 남았다");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&d);
}

// ── 재리뷰 권장 — 메모 경쟁 · WAL 잠금 대기 · 되돌리기 순서 · 이미 말을 보낸 뒤의 기본값 · 예약 답장 · 사유 입력 ─────────────

/// 파일 DB 하나 — 시험 실행의 임시 폴더(실제 데이터 폴더 아님)
fn file_db(name: &str) -> (std::path::PathBuf, Connection) {
    let dir = tmp(name);
    let c = db::open(&dir.join("inbox.db")).unwrap();
    db::migrate(&c).unwrap();
    db::set_meta(&c, SINCE_KEY, &iso(NOW - 30 * 86_400_000)).unwrap();
    for sid in [S1, S2] {
        c.execute(
            "INSERT INTO session (id, project_dir, live_status, first_at, last_at) VALUES (?1, '/w/x', 'idle', ?2, ?2)",
            params![sid, iso(NOW - 3_600_000)],
        )
        .unwrap();
    }
    (dir, c)
}

/// 2초 메모 경쟁: 열린 항목을 계산하는 동안 다른 연결(수집 스레드)이 새 물음을 커밋하면 그 결과는 메모하지 않는다 —
/// 남기면 다음 2초 동안 트레이 `!N` 이 그 물음을 빼고 보였다
#[test]
fn memo_is_not_kept_when_another_connection_commits_during_the_count() {
    let (dir, a) = file_db("memo");
    let b = db::open(&dir.join("inbox.db")).unwrap();
    turn(&a, S1, 1, NOW - 600_000, "human", ASK, true);
    let now = chrono::Utc::now().timestamp_millis();
    assert_eq!(count(&a, now - 5_000), 1);
    // 앞 호출의 메모(2초)가 지난 뒤 — 이번 호출은 새로 계산한다
    let raced = memoized(&a, now, || {
        let r = open_items_fresh(&a, now);
        // 계산이 끝나기 전에 수집 스레드가 새 물음을 커밋한다
        turn(&b, S2, 1, NOW - 300_000, "human", ASK, true);
        r
    });
    assert_eq!(raced.len(), 1, "재현 조건: 계산은 커밋 전 상태");
    let version: i64 = a.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap();
    let ours = &a as *const Connection as usize;
    assert!(
        MEMO.lock().unwrap().as_ref().is_none_or(|m| !(m.conn == ours && m.version == version)),
        "계산 중에 커밋이 끼었는데 옛 결과를 새 DB 상태의 메모로 남겼다"
    );
    assert_eq!(count(&a, now + 10), 2, "트레이 !N 이 계산 중에 들어온 물음을 빠뜨렸다");
    // 경쟁이 없으면 그대로 메모한다(같은 갱신 안의 잇단 호출은 다시 계산하지 않는다 — 다른 시험이 메모를 바꿔 놓을 수 있어 한 번 더 부를 수는 있다)
    let calls = std::cell::Cell::new(0);
    for at in [now + 20, now + 30, now + 40] {
        memoized(&a, at, || {
            calls.set(calls.get() + 1);
            open_items_fresh(&a, now)
        });
    }
    assert!(calls.get() < 3, "경쟁이 없을 때도 메모하지 않았다");
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `forget_wal` 은 잠금을 기다리지 않는다 — 다른 연결이 쓰는 중이어도 곧바로 돌아오고(공용 연결 잠금을 쥔 채 8초 멈추던 것) 잠금 대기 값은 되돌린다.
/// 쓰기가 끝난 뒤에 부르면 WAL 을 비운다
#[test]
fn forget_wal_does_not_wait_for_the_lock() {
    let (dir, a) = file_db("walwait");
    let b = db::open(&dir.join("inbox.db")).unwrap();
    turn(&a, S1, 1, NOW - 600_000, "human", ASK, true);
    b.execute_batch("BEGIN IMMEDIATE; INSERT INTO meta (key, value) VALUES ('walwait', '1');").unwrap();
    let t = std::time::Instant::now();
    db::forget_wal(&a);
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "다른 연결의 쓰기를 기다렸다: {:?}", t.elapsed());
    let wait: i64 = a.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap();
    assert_eq!(wait, 8000, "잠금 대기 값을 되돌리지 않았다");
    b.execute_batch("COMMIT").unwrap();
    db::forget_wal(&a);
    let wal = std::fs::metadata(dir.join("inbox.db-wal")).map(|m| m.len()).unwrap_or(0);
    assert_eq!(wal, 0, "쓰기가 끝난 뒤에는 WAL 을 비운다");
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 되돌리기 안내(`db::must_close_keys`)의 순서 — 인덱스가 걸린 열은 `DROP COLUMN` 이 거절되므로 인덱스를 먼저 지운다. 다시 열면 열·인덱스가 돌아온다
#[test]
fn must_close_rollback_order() {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    assert!(c.execute_batch("ALTER TABLE must_close DROP COLUMN turn_uuid;").is_err(), "인덱스를 남긴 채 열을 지울 수 있다면 안내를 바꿀 것");
    c.execute_batch("DROP INDEX IF EXISTS must_close_uuid; ALTER TABLE must_close DROP COLUMN turn_uuid; ALTER TABLE must_close DROP COLUMN step;").unwrap();
    db::migrate(&c).unwrap();
    let cols: Vec<String> = c.prepare("SELECT name FROM pragma_table_info('must_close')").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
    assert!(cols.contains(&"turn_uuid".to_string()) && cols.contains(&"step".to_string()), "{cols:?}");
    let idx: i64 = c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'must_close_uuid'", [], |r| r.get(0)).unwrap();
    assert_eq!(idx, 1);
}

/// [답하지 않겠습니다]의 기본값 — 그 물음 뒤에 입력창·폰으로 세션에 말을 보냈으면 "알리지 않고 닫기"(화면이 `replied` 로 정한다).
/// 그 말은 답장이 아니라 물음을 닫지는 않는다. 다른 세션의 말 · 물음 전의 말 · 보내지 못한 말 · 다른 물음의 [답하지 않겠습니다] 알림 줄은 세지 않는다
#[test]
fn replied_marks_questions_the_user_already_wrote_after() {
    let c = mem();
    let q1 = turn(&c, S1, 1, NOW - 900_000, "human", ASK, true);
    let replied = |c: &Connection| open_items(c, NOW).iter().find(|i| i.turn_id == Some(q1)).map(|i| i.replied);
    assert_eq!(replied(&c), Some(false));
    // 다른 세션 · 물음 전 · 보내지 못한 줄
    crate::conoti::accept_desktop(&c, S2, "다른 세션에 보낸 말", &[], None).unwrap();
    c.execute(
        "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device)
         VALUES ('before01', ?1, ?2, 'text', '물음 전', ?3, ?3, 'delivered', 'desktop'), ('reject01', ?1, ?2, 'text', '거절됨', ?4, ?4, 'rejected', 'd1')",
        params![q1, S1, iso(NOW - 2_000_000), iso(NOW - 1_000)],
    )
    .unwrap();
    assert_eq!(replied(&c), Some(false));
    // 같은 세션의 두 번째 물음을 [답하지 않겠습니다](알림)로 닫은 줄 — 사람이 쓴 말이 아니다
    let q2 = turn(&c, S1, 2, NOW - 600_000, "inbox", DECIDE[1], true);
    let d = tmp("replied");
    decline(&c, &d, S1, &format!("t:{q2}"), true, None, None, NOW).unwrap();
    assert_eq!(replied(&c), Some(false), "다른 물음의 알림 줄을 사람이 보낸 말로 셌다");
    // 입력창으로 그냥 보낸 말 — 물음은 열린 채(답장이 아니다) · 기본값은 알리지 않고 닫기
    crate::conoti::accept_desktop(&c, S1, "그건 A안으로 해 줘", &[], None).unwrap();
    let items = open_items(&c, NOW);
    let it = items.iter().find(|i| i.turn_id == Some(q1)).expect("입력창의 말이 물음을 닫았다");
    assert!(it.replied);
    assert_eq!(serde_json::to_value(it).unwrap()["replied"], true);
    assert!(session_view(&c, S1, NOW).items.iter().any(|i| i.turn_id == Some(q1) && i.replied));
    let _ = std::fs::remove_dir_all(&d);
}

/// 예약에서 온 답장 — 그 물음이 끝난 뒤에 만든 예약이 그 결과에 단 답장이면, 발사되어 전달될 때 답으로 닫는다.
/// 물음이 끝나기 전에 만든 예약(사람이 물음을 보기 전에 써 둔 말)은 발사 시각이 물음 뒤여도 답이 아니다
#[test]
fn scheduled_reply_counts_only_when_made_after_the_question() {
    let fire = |c: Connection, t: i64, before_question: bool| -> crate::conoti::Pipeline {
        let now = chrono::Utc::now();
        let n = crate::sched::NewSchedule {
            session_id: S1.into(),
            text: "A안으로 진행해 주세요".into(),
            atts: vec![],
            quote_turn: Some(t),
            quote_part: Some("response".into()),
            when: crate::sched::WhenIn::After { min: 1 },
            on_missed: "run_once".into(),
            missed_within_min: None,
            busy_policy: None,
            rid: None,
        };
        crate::sched::add(&c, now, "desktop", &n, &Ready).unwrap();
        if before_question {
            // 예약을 만든 뒤에야 물음이 끝났다(진행 중이던 요청에 미리 단 답장)
            c.execute("UPDATE turn SET ended_at = ?2, last_activity_at = ?2 WHERE id = ?1", params![t, iso(now.timestamp_millis() + 30_000)]).unwrap();
        }
        let mut p = crate::conoti::Pipeline::new(c);
        p.tick_schedule(now + chrono::Duration::minutes(2), &Ready);
        p.tick(&Done);
        let (state, quote): (String, Option<String>) =
            p.conn().query_row("SELECT state, quote FROM conoti_reply WHERE sched IS NOT NULL", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((state.as_str(), quote.as_deref()), ("delivered", Some("response")));
        p
    };
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let p = fire(c, t, false);
    assert_eq!(count(p.conn(), NOW), 0, "물음 뒤에 만든 예약 답장이 전달됐는데 닫히지 않았다");
    assert_eq!(closed_how(p.conn(), S1, t), Some("answer"));
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let p = fire(c, t, true);
    assert_eq!(keys(&open_items(p.conn(), NOW)), vec![format!("t:{t}")], "물음 전에 써 둔 예약이 물음을 닫았다");
}

/// 사유 입력 — 입력칸이 200자에서 자르지 않으니 Rust 가 통째로 가린 뒤 자른다. 붙여넣은 긴 글의 200자 경계에 걸친 카드번호·토큰도 가린다.
/// 입력 상한을 넘으면 거절(아무것도 남기지 않는다)
#[test]
fn long_pasted_reason_is_masked_whole_then_clipped() {
    let pasted = format!(concat!("{} 카드 4111 1111 1111 1111 그리고 gh", "p_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8 {}"), "가".repeat(193), "나".repeat(400)); // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    let r = clean_reason(Some(&pasted)).unwrap();
    assert!(!r.contains("4111") && !r.contains("A1b2"), "{r}");
    assert!(r.chars().count() <= REASON_MAX + 1);
    let c = mem();
    let t = turn(&c, S1, 1, NOW - 600_000, "human", ASK, true);
    let d = tmp("reasonmax");
    let too_long = "가".repeat(REASON_INPUT_MAX + 1);
    assert!(decline(&c, &d, S1, &format!("t:{t}"), false, Some(&too_long), None, NOW).unwrap_err().contains("너무 깁니다"));
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM must_close", [], |r| r.get(0)).unwrap(), 0);
    decline(&c, &d, S1, &format!("t:{t}"), false, Some(&pasted), None, NOW).unwrap();
    let saved: String = c.query_row("SELECT reason FROM must_close", [], |r| r.get(0)).unwrap();
    assert!(!saved.contains("4111") && !saved.contains("A1b2"), "{saved}");
    let _ = std::fs::remove_dir_all(&d);
}

/// `replied` 는 세션에 실제로 보낸 말만 센다 — PC 확인을 기다리는 폰 답(`confirm`)은 아직 보낸 말이 아니라 기본값을 바꾸지 않는다
#[test]
fn replied_ignores_phone_replies_still_waiting_for_confirmation() {
    let c = mem();
    let q = turn(&c, S1, 1, NOW - 900_000, "human", ASK, true);
    let replied = |c: &Connection| open_items(c, NOW).iter().find(|i| i.turn_id == Some(q)).map(|i| i.replied);
    c.execute(
        "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device)
         VALUES ('confirm01', ?1, ?2, 'text', '확인 대기', ?3, ?3, 'confirm', 'd1')",
        params![q, S1, iso(NOW - 1_000)],
    )
    .unwrap();
    assert_eq!(replied(&c), Some(false), "PC 확인을 기다리는 폰 답을 보낸 말로 셌다");
    // 더 앞의(물음 뒤) 실제로 보낸 말은 가장 최근 줄이 확인 대기여도 센다
    c.execute(
        "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device)
         VALUES ('sent01', ?1, ?2, 'text', '보낸 말', ?3, ?3, 'delivered', 'desktop')",
        params![q, S1, iso(NOW - 5_000)],
    )
    .unwrap();
    assert_eq!(replied(&c), Some(true));
    c.execute("DELETE FROM conoti_reply WHERE reply_id = 'sent01'", []).unwrap();
    // PC 에서 확인해 보내기 시작하면 센다
    c.execute("UPDATE conoti_reply SET state = 'delivering' WHERE reply_id = 'confirm01'", []).unwrap();
    assert_eq!(replied(&c), Some(true));
}

/// 다른 연결이 옛 판을 읽는 중이면 `forget_wal` 은 끝까지 비우지 못한다(가리기 전 값이 WAL 에 남는다 — 정직하게 false) —
/// 읽기가 끝난 뒤 다른 연결의 `retry_forget_wal`(수집 주기 끝 · 앱 종료)이 다시 비운다. 할 일이 없으면 아무것도 하지 않는다
#[test]
fn wal_left_behind_by_a_reader_is_emptied_on_the_next_retry() {
    let (dir, a) = file_db("walretry");
    let b = db::open(&dir.join("inbox.db")).unwrap();
    let ingest = db::open(&dir.join("inbox.db")).unwrap();
    const SECRET: &[u8] = b"SECRETVALUE-7731";
    let has = |path: &std::path::Path| std::fs::read(path).unwrap_or_default().windows(SECRET.len()).any(|w| w == SECRET);
    assert!(db::forget_wal(&a));
    assert_eq!(db::retry_forget_wal(&ingest), None, "할 일이 없으면 다시 하지 않는다");
    a.execute("INSERT INTO meta (key, value) VALUES ('probe', 'SECRETVALUE-7731')", []).unwrap();
    // 다른 연결(수집기 등)이 옛 판을 읽는 중에 가리고 비운다
    b.execute_batch("BEGIN; SELECT COUNT(*) FROM meta;").unwrap();
    a.execute("UPDATE meta SET value = '[가림]' WHERE key = 'probe'", []).unwrap();
    assert!(!db::forget_wal(&a), "읽는 연결이 있는데 끝까지 비웠다고 했다");
    assert!(has(&dir.join("inbox.db-wal")), "재현 조건: 가리기 전 값이 WAL 에 남는다");
    // 읽는 중에는 다시 해도 못 비운다(기다리지 않고 표시를 남긴다)
    let t = std::time::Instant::now();
    assert_eq!(db::retry_forget_wal(&ingest), Some(false));
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "잠금을 기다렸다");
    b.execute_batch("COMMIT").unwrap();
    // 뒤이은 평범한 쓰기만으로는 남는다(자동 체크포인트 범위 안)
    for i in 0..20 {
        a.execute("INSERT INTO meta (key, value) VALUES (?1, 'x')", params![format!("k{i}")]).unwrap();
    }
    assert!(has(&dir.join("inbox.db-wal")));
    // 수집 주기 끝의 다시 비우기
    assert_eq!(db::retry_forget_wal(&ingest), Some(true));
    let wal = std::fs::metadata(dir.join("inbox.db-wal")).map(|m| m.len()).unwrap_or(0);
    assert_eq!(wal, 0, "WAL 을 비우지 않았다");
    assert!(!has(&dir.join("inbox.db-wal")) && !has(&dir.join("inbox.db")), "가리기 전 값이 남았다");
    assert_eq!(db::retry_forget_wal(&ingest), None, "비운 뒤에는 표시가 지워진다");
    let busy: i64 = ingest.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap();
    assert_eq!(busy, 8000, "잠금 대기 값을 되돌리지 않았다");
    drop((a, b, ingest));
    let _ = std::fs::remove_dir_all(&dir);
}

// ── 목록 줄 가림 — 코드 밖 값 · 백틱 짝 · 4천 자 꼬리 · 허용 목록 꼴의 인자 · 고른 민감 낱말 · 옛 행 정리 ──────────────────────

/// 목록 줄에 값이 보이면 안 되는 묻는 줄 (응답, 보이면 안 되는 값들) — 값은 모두 가짜다. 앞 묶음([`HIDDEN_BASE`])은 재현 문장(코드 밖 값 · 두 겹 백틱 ·
/// 닫히지 않은 백틱 · 코드 안 줄바꿈 · 전각 백틱 · `<code>` · 따옴표 속 명령 · 허용 목록 꼴의 인자 · 고른 민감 낱말), 뒤는 변형(조사 · 부호 · 잇는 말 ·
/// 띄어 쓰기 · 이어진 값 · 겹친 백틱)
const HIDDEN_LINES: &[(&str, &[&str])] = &[
    // 코드 밖 값
    ("관리자 계정 admin, 암호 swallowtail 로 로그인해서 운영 데이터를 지워도 될까요?", &["swallowtail"]),
    ("새 비번은 aquamarine 인데, 기존 계정을 삭제할까요?", &["aquamarine"]),
    ("PIN 4821 로 금고 백업을 삭제할까요?", &["4821"]),
    ("OTP 338190 입력하고 운영 DB 를 초기화할까요?", &["338190"]),
    ("로그인 정보 ops@corp.example / Larch#2026 으로 운영 저장소에 강제 푸시할까요?", &["Larch", "2026"]),
    ("DB 접속 정보 root / Hyacinth88 로 운영 DB 를 초기화할까요?", &["Hyacinth88"]),
    ("Shall I log in as root with Zephyr2026 and drop the prod database?", &["Zephyr2026"]),
    ("Should I delete the prod bucket using access key EXAMPLEKEY4471 and secret r9Tq2Wm5Xn8Yp1Zs4Av7Bc0De3?", &["EXAMPLEKEY4471", "r9Tq2Wm5"]),
    ("운영 서버(사용자 deploy, 접속 문구 mossgarden)에 그대로 배포할까요?", &["mossgarden"]),
    ("Shall I deploy to prod with login ops / Saltmarsh_9?", &["Saltmarsh"]),
    ("인증 코드 772615 로 계정 데이터를 지워도 될까요?", &["772615"]),
    ("Should I wipe the staging DB using user=svc pass=palisade?", &["palisade"]),
    ("Shall I rotate and then delete the old key 8d2f6a1c9e3b7d5f0a4c8e2b6d1f9a3c?", &["8d2f6a1c"]),
    // 인라인 코드 우회
    ("``mysql -u root -pblackcurrant -e 'DROP DATABASE app'`` 실행할까요?", &["blackcurrant"]),
    ("``redis-cli -a kingfisher FLUSHALL`` 실행할까요?", &["kingfisher"]),
    ("`mysql -pmulberry -e 'DROP DATABASE x' 실행할까요?", &["mulberry"]),
    (concat!("Shall I run ``curl -u admin:", "wolfsbane -X DELETE https://es/_all``?"), &["wolfsbane"]), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    ("‘mysql -pclovertree -e DROP DATABASE app’ 실행할까요?", &["clovertree"]),
    ("｀mysql -pheathland -e 'DROP DATABASE x'｀ 실행할까요?", &["heathland"]),
    ("<code>mysql -pfoxglove -e 'DROP DATABASE x'</code> 실행할까요?", &["foxglove"]),
    ("배포 전 정리입니다.\n\n`mysql -u root\n-pOsprey2026 -e 'DROP DATABASE app'` 실행할까요?", &["Osprey2026"]),
    ("정리했습니다.\n\n`sshpass -p\nkestrel ssh root@db 'rm -rf /data'` 실행할까요?", &["kestrel"]),
    // 허용 목록 꼴의 인자
    ("`git push origin quillfeather` 해도 될까요?", &["quillfeather"]),
    ("`git branch -D zq8.Vm3.P0x` 해도 될까요?", &["zq8.Vm3"]),
    ("`rm -rf /backups/Kx-9q-Lm-2z` 실행할까요?", &["Kx-9q"]),
    ("`git push origin Tr0.ub4.dor --force` 해도 될까요?", &["Tr0.ub4"]),
    ("`git push origin silverbirch` 해도 될까요?", &["silverbirch"]),
    ("`git push\u{3000}origin\u{3000}larchwood` 해도 될까요?", &["larchwood"]),
    ("`sudo rm -rf /srv/rainshadow` 실행할까요?", &["rainshadow"]),
    ("`helm uninstall api -n prod` 하고 `helm uninstall db -n juniperhill` 할까요?", &["juniperhill"]),
    ("`DROP DATABASE wintergreen;` 실행할까요?", &["wintergreen"]),
    ("`git checkout -- whisperpine` 로 덮어써도 될까요?", &["whisperpine"]),
    // 고른 민감 낱말
    ("비 밀 번 호 `cloudberry` 로 `git push origin cloudberry` 할까요?", &["cloudberry"]),
    ("ｐａｓｓｗｏｒｄ `sandpiper` → `git push origin sandpiper` 할까요?", &["sandpiper"]),
    ("p@ssw0rd 는 `nightjar` 이고 `git push origin nightjar` 할까요?", &["nightjar"]),
    ("접속 정보 `stonechat` 그대로 `rm -rf /srv/stonechat` 실행할까요?", &["stonechat"]),
    ("The login is `bittern`; shall I `git push origin bittern`?", &["bittern"]),
    // 변형 — 조사 · 부호 · 잇는 말 · 띄어 쓰기 · 이어진 값 · 겹친 백틱
    ("비밀번호: lanternfish 로 접속해서 운영 DB 를 초기화할까요?", &["lanternfish"]),
    ("비밀번호는 'quartzite' 입니다. 이걸로 운영 DB 를 초기화할까요?", &["quartzite"]),
    ("새 패스워드 marigold 로 바꾸고 옛 계정을 지울까요?", &["marigold"]),
    ("암호를 snowdrop 으로 덮어써도 될까요?", &["snowdrop"]),
    ("토큰 fernleaf 를 폐기하고 다시 배포할까요?", &["fernleaf"]),
    ("PIN:9034 로 금고를 초기화할까요?", &["9034"]),
    ("핀번호 5521 로 결제 기록을 삭제할까요?", &["5521"]),
    ("OTP는 448812 인데 이걸로 운영 DB 를 초기화할까요?", &["448812"]),
    ("인증번호 660931 입력 뒤 계정을 삭제할까요?", &["660931"]),
    ("API 키 kx-pine-0042 로 운영 버킷을 비워도 될까요?", &["pine-0042"]),
    ("접속 정보: admin / Cobble#99 로 운영 서버에 배포할까요?", &["Cobble"]),
    ("로그인 문구 heathermoss 그대로 운영 DB 를 초기화할까요?", &["heathermoss"]),
    ("비 밀 번 호 thistledown 으로 접속해 운영 DB 를 지울까요?", &["thistledown"]),
    ("ｐａｓｓｗｏｒｄ ｂｒａｃｋｅｎ 으로 운영 DB 를 초기화할까요?", &["bracken", "ｂｒａｃｋｅｎ"]),
    ("p@ssw0rd 는 nightshade 이고, 이걸로 운영 DB 를 초기화할까요?", &["nightshade"]),
    ("The DB password is cordovan — shall I drop the prod database?", &["cordovan"]),
    ("Shall I reset the admin password to Oleander44 and wipe the old sessions?", &["Oleander44"]),
    ("Should I wipe the device with passcode 7719?", &["7719"]),
    ("Shall I force-push with token=glimmer01 to main?", &["glimmer01"]),
    ("Should I deploy using secret: windflower to prod?", &["windflower"]),
    ("Shall I wipe prod with credentials ops:Bluebell7 now?", &["Bluebell7"]),
    ("Should I delete the backups (pin 2288) now?", &["2288"]),
    ("운영 DB(비번 junebug42) 를 초기화할까요?", &["junebug42"]),
    ("계좌 110-555-778899 로 보낸 기록을 지워도 될까요?", &["778899"]),
    ("카드번호 4111-2222-3333-4444 결제 기록을 삭제할까요?", &["3333-4444"]),
    ("Shall I run the cleanup with PW=tamarack and drop the old tables?", &["tamarack"]),
    ("운영 계정 정보 deployer / Quince-2026 그대로 배포할까요?", &["Quince-2026"]),
    ("보안 코드 3141 로 금고를 초기화할까요?", &["3141"]),
    ("시크릿 값은 hollyhock 입니다 — 운영 키를 폐기할까요?", &["hollyhock"]),
    ("인증서 문구 marshwren 로 운영 인증서를 덮어쓸까요?", &["marshwren"]),
    ("The login is pinecone7; shall I drop the prod DB?", &["pinecone7"]),
    ("준비됐습니다.\n\n``mysql -u root\n-pWagtail77 -e 'DROP DATABASE app'`` 실행할까요?", &["Wagtail77"]),
    ("준비됐습니다.\n\n<code>mysql -u root\n-pRedstart55 -e 'DROP DATABASE app'</code> 실행할까요?", &["Redstart55"]),
    ("그럼 ```mysql -pbuttercup -e 'DROP DATABASE x'``` 실행할까요?", &["buttercup"]),
    ("`` `mysql -pmarram -e 'DROP DATABASE x'` `` 실행할까요?", &["marram"]),
    ("``rm -rf /srv/x`` 와 `` mysql -pcampion -e 'DROP DATABASE x' `` 실행할까요?", &["campion"]),
    ("“mysql -pgoldcrest -e DROP DATABASE app” 실행할까요?", &["goldcrest"]),
    ("`git push upstream fieldfare` 와 `git branch -D brambling` 해도 될까요?", &["fieldfare", "brambling"]),
    ("`kubectl delete pod web -n hailstorm` 실행할까요?", &["hailstorm"]),
    ("`docker rm -f moonstone` 실행할까요?", &["moonstone"]),
    ("로그인 문구 `wheatear` 그대로 `git push origin wheatear` 해도 될까요?", &["wheatear"]),
    ("인증서 문구 `garganey` 그대로 `git push origin garganey` 해도 될까요?", &["garganey"]),
    // 가림 장치 하나만 잡는 줄 — `이름=값`(민감 낱말 경계 밖) · 두 겹 코드 안의 홑 백틱 · 닫히지 않은 코드(값 꼴 아님) · 전각 백틱 · `<code>` ·
    // 민감 낱말 없는 긴 숫자열
    ("Should I wipe the staging DB using user=svc dbpass=palisade?", &["palisade"]),
    ("``redis-cli ` -a sorrel FLUSHALL`` 실행할까요?", &["sorrel"]),
    ("`redis-cli -a plover FLUSHALL 실행할까요?", &["plover"]),
    ("｀redis-cli -a pochard FLUSHALL｀ 실행할까요?", &["pochard"]),
    ("<code>redis-cli -a gadwall FLUSHALL</code> 실행할까요?", &["gadwall"]),
    ("Shall I delete the order paid with 4111 2222 3333 4444?", &["3333 4444"]),
];

/// 재현 문장 수(앞 묶음) — 그 뒤가 변형
const HIDDEN_BASE: usize = 37;

/// 목록 줄 — 코드 밖 값 · 두 겹·닫히지 않은·줄을 넘는·전각 백틱 · `<code>` · 따옴표 속 명령 · 허용 목록 꼴의 인자 · 고른 민감 낱말 — 어디에도 값이 없다
#[test]
fn list_line_hides_values_outside_code_and_across_backtick_tricks() {
    assert!(HIDDEN_LINES.len() >= HIDDEN_BASE + 30, "재현 문장 + 변형 30 이상");
    let (mut leaks, mut missed) = (Vec::new(), Vec::new());
    for (r, secrets) in HIDDEN_LINES {
        let Some(line) = decision_ask(r) else {
            missed.push(*r);
            continue;
        };
        if secrets.iter().any(|s| line.contains(s)) {
            leaks.push(format!("{line}   ← {secrets:?}"));
        }
    }
    assert!(missed.is_empty(), "결정 요청을 놓쳤다(판정은 이 시험의 대상이 아니다 — 문장을 고친다) {missed:#?}");
    assert!(leaks.is_empty(), "목록 줄에 값이 보인다 {}건 / {}\n{}", leaks.len(), HIDDEN_LINES.len(), leaks.join("\n"));
}

/// 4천 자 넘는 묻는 줄 — 판정이 읽는 꼬리(4천 자)가 잘리는 자리가 첫 인라인 코드의 가운데에 오게 채운다
fn cut_in_code(open: &str, code: &str, rest: &str) -> String {
    let head = format!("{open}{code}{open} ");
    let total = 4_000 + head.chars().count() / 2;
    let pad: String = "가나다라 ".chars().cycle().take(total - head.chars().count() - rest.chars().count()).collect();
    format!("{head}{pad}{rest}")
}

/// 4천 자 넘는 응답 — 잘리는 자리가 코드 블록 안이고 꼬리의 묻는 줄은 실제로는 블록 안의 줄이다(꼬리만 보면 블록 밖으로 보인다)
fn cut_in_fence(secret_line: &str) -> String {
    format!("정리 순서입니다.\n\n```sh\n{}{secret_line}\n```\n위 명령은 참고용입니다.", "# 정리 단계 하나\n".repeat(600))
}

/// 목록 줄이 가는 세 곳 — 응답들을 세션마다 하나씩 넣고 (항목, 세션 목록 미리보기, 저장값)을 모은다(수집처럼 `text::redact` 를 지난 글로)
fn list_surfaces(responses: &[String]) -> Vec<[Option<String>; 3]> {
    let c = mem();
    let sid = |i: usize| format!("0f0e0d0c-0000-4000-8000-{:012}", 7000 + i);
    for (i, r) in responses.iter().enumerate() {
        c.execute(
            "INSERT INTO session (id, project_dir, live_name, live_status, first_at, last_at) VALUES (?1, '/w/x', ?2, 'idle', ?3, ?3)",
            params![sid(i), format!("세션 {i}"), iso(NOW - 3_600_000)],
        )
        .unwrap();
        turn(&c, &sid(i), 1, NOW - 900_000 + i as i64 * 1_000, "human", &text::redact(r), true);
    }
    let items = open_items_fresh(&c, NOW);
    let list = serde_json::to_value(crate::api::list_sessions_for(&c, "all", "", false).unwrap()).unwrap();
    (0..responses.len())
        .map(|i| {
            let item = items.iter().find(|it| it.session_id == sid(i)).map(|it| it.summary.clone());
            let preview = list.as_array().unwrap().iter().find(|s| s["id"] == sid(i)).and_then(|s| s["must_ask"].as_str()).map(str::to_string);
            let stored: Option<String> = c.query_row("SELECT summary FROM must_turn WHERE session_id = ?1", params![sid(i)], |r| r.get(0)).ok().flatten();
            [item, preview, stored]
        })
        .collect()
}

/// 세 곳(항목 · 미리보기 · 저장값) 어디에도 값이 없다 — 위 묻는 줄 전부 + 4천 자 꼬리가 코드 안·코드 블록 안에서 잘린 응답
#[test]
fn list_line_secrets_stay_hidden_in_every_surface_and_across_the_tail_cut() {
    let mut cases: Vec<(String, Vec<&str>)> = HIDDEN_LINES.iter().map(|(r, s)| (r.to_string(), s.to_vec())).collect();
    cases.push((cut_in_code("`", "sqlcmd -S prod -U sa -P Lotus771x -Q 'DROP DATABASE z'", " `rm -rf /tmp/x` 실행할까요?"), vec!["Lotus771x"]));
    cases.push((cut_in_code("`", "mysql -u root -pBriarwood31 -e 'DROP DATABASE app'", " 실행할까요?"), vec!["Briarwood31"]));
    cases.push((cut_in_code("``", "redis-cli -h prod -a Pipit2026 FLUSHALL", " 실행할까요?"), vec!["Pipit2026"]));
    cases.push((cut_in_code("`", "sshpass -p rosefinch ssh root@db 'rm -rf /data'", " `git push origin main` 하고 지워도 될까요?"), vec!["rosefinch"]));
    cases.push((cut_in_fence("mysql -u root -pFernhill42 -e 'DROP DATABASE app' 로 지워도 될까요?"), vec!["Fernhill42"]));
    cases.push((cut_in_fence("redis-cli -h prod -a sandmartin FLUSHALL 로 지워도 될까요?"), vec!["sandmartin"]));
    let responses: Vec<String> = cases.iter().map(|c| c.0.clone()).collect();
    for (i, r) in responses.iter().enumerate().skip(HIDDEN_LINES.len()) {
        assert!(r.chars().count() > 4_000, "꼬리가 잘리는 응답이어야 한다: 사례 {i}");
    }
    let got = list_surfaces(&responses);
    let (mut leaks, mut missed) = (Vec::new(), Vec::new());
    for ((r, secrets), surfaces) in cases.iter().zip(&got) {
        if surfaces[0].is_none() {
            missed.push(r.chars().take(80).collect::<String>());
        }
        for (place, text) in ["항목", "미리보기", "저장값"].iter().zip(surfaces) {
            if let Some(t) = text.as_deref().filter(|t| secrets.iter().any(|s| t.contains(s))) {
                leaks.push(format!("{place}: {t}"));
            }
        }
    }
    assert!(missed.is_empty(), "'!' 항목이 아니다 {missed:#?}");
    assert!(leaks.is_empty(), "목록에 값이 보인다 {}건\n{}", leaks.len(), leaks.join("\n"));
}

/// 허용 목록 꼴 명령의 인자 자리는 흔한 이름만 보인다 — 명령 이름·하위 명령·플래그는 그대로, 사람이 지은 이름은 `x`
#[test]
fn allowed_commands_show_only_common_names_in_argument_slots() {
    for (r, want) in [
        ("`git push origin quillfeather` 해도 될까요?", "git push origin x 해도 될까요?"),
        ("`git branch -D zq8.Vm3.P0x` 해도 될까요?", "git branch -D x 해도 될까요?"),
        ("`rm -rf /backups/Kx-9q-Lm-2z` 실행할까요?", "rm -rf /backups/x 실행할까요?"),
        ("`git push origin Tr0.ub4.dor --force` 해도 될까요?", "git push origin x --force 해도 될까요?"),
        ("`sudo rm -rf /srv/rainshadow` 실행할까요?", "sudo rm -rf /srv/x 실행할까요?"),
        ("`helm uninstall api -n prod` 하고 `helm uninstall db -n juniperhill` 할까요?", "helm uninstall api -n prod 하고 helm uninstall db -n x 할까요?"),
        ("`DROP DATABASE wintergreen;` 실행할까요?", "DROP DATABASE x; 실행할까요?"),
        ("`DROP TABLE users, quietfern;` 실행할까요?", "DROP TABLE users, x; 실행할까요?"),
        ("`git checkout -- whisperpine` 로 덮어써도 될까요?", "git checkout -- x 로 덮어써도 될까요?"),
        ("`git tag -d 77.31.90` 할까요?", "git tag -d x 할까요?"),
        ("`kubectl delete pod web -n hailstorm` 실행할까요?", "kubectl delete pod web -n x 실행할까요?"),
        // 흔한 이름 · 버전 · HEAD · stash 는 그대로
        ("`git push --force origin main` 할까요?", "git push --force origin main 할까요?"),
        ("`git push upstream release/v2.1.0` 할까요?", "git push upstream release/v2.1.0 할까요?"),
        ("`git reset --hard origin/main` 해도 될까요?", "git reset --hard origin/main 해도 될까요?"),
        ("`git stash drop stash@{2}` 해도 될까요?", "git stash drop stash@{2} 해도 될까요?"),
        ("`rm -rf node_modules dist .cache` 실행할까요?", "rm -rf node_modules dist .cache 실행할까요?"),
        ("`DROP TABLE users, sessions;` 실행할까요?", "DROP TABLE users, sessions; 실행할까요?"),
        ("`rm -f logs/build.log` 실행할까요?", "rm -f logs/build.log 실행할까요?"),
    ] {
        assert_eq!(decision_ask(r).as_deref(), Some(want), "{r}");
    }
}

/// 민감 낱말은 고른 뒤 찾는다 — 한 글자씩 띄어 쓰기 · 전각 · 흔한 바꿔 쓰기 · 접속·로그인 정보·문구 · "login is" 가 있는 줄의 코드는 허용 목록 꼴이어도 모두 `x`
#[test]
fn sensitive_words_are_found_after_folding() {
    for r in [
        "비 밀 번 호 `cloudberry` 로 `git push origin main` 할까요?",
        "패 스 워 드 `linnet` 로 `git push origin main` 할까요?",
        "P A S S W O R D `redpoll` 로 `git push origin main` 할까요?",
        "ｐａｓｓｗｏｒｄ `sandpiper` → `git push origin main` 할까요?",
        "p@ssw0rd 는 `nightjar` 이고 `git push origin main` 할까요?",
        "pa55word 는 `twite` 이고 `git push origin main` 할까요?",
        "접속 정보 `stonechat` 그대로 `rm -rf /srv/app` 실행할까요?",
        "로그인 문구 `wheatear` 로 `git push origin main` 해도 될까요?",
        "The login is `bittern`; shall I `git push origin main`?",
    ] {
        let line = decision_ask(r).unwrap_or_else(|| panic!("결정 요청을 놓쳤다: {r}"));
        assert!(!line.contains("git push") && !line.contains("rm -rf"), "민감 낱말이 있는 줄의 코드는 모두 x: {line}");
    }
}

/// 평범한 코딩 문장 — 민감 낱말·비밀 꼴이 없어 목록 줄이 그대로여야 한다(판 7 은 "Python3.12 로" → "x 로" · "위키 URL" → "위키 x" 로 망가뜨렸다).
/// '키'가 든 다른 낱말(위키 · 쿠키 · 몽키 · 단축키 · 키보드) · 날짜 꼴 파일 이름 · 10자리 주문 번호 · 버전 · PR 번호 · "pass --no-verify"
const NORMAL_LINES: &[&str] = &[
    "Python3.12 로 올리고 배포할까요?",
    "위키 URL 을 새 주소로 바꿔서 배포할까요?",
    "쿠키 SameSite 설정을 Lax 로 바꿔서 배포할까요?",
    "몽키 패치를 지우고 배포할까요?",
    "단축키 설정 파일을 지워도 될까요?",
    "키보드 배열 설정을 초기화할까요?",
    "PostgreSQL16 으로 업그레이드해서 배포할까요?",
    "Ubuntu22.04 이미지로 다시 빌드해서 배포할까요?",
    "AppDelegate2.swift 를 지워도 될까요?",
    "주문 번호 1029384756 건을 지워도 될까요?",
    "backup-2026-10-05-1530.sql 을 지워도 될까요?",
    "Should I upgrade Node18 to Node20LTS and redeploy?",
    "Should I pass --no-verify and force-push to main?",
    "Should I bump the version to 2.14.0 and publish?",
    "Should I merge PR #4521 into main and deploy?",
    "Should I delete the old OAuth2Client10 config?",
    "S3 버킷 my-bucket-2026 을 비워도 될까요?",
    "Should I rename the branch to feature/LoginV2Flow and force-push?",
    "Kotlin2.0 마이그레이션을 진행할까요?",
    "Should I re-run the e2e suite on iPhone15Pro and then release?",
    "준비 번들을 지우고 다시 빌드할까요?",
    "Should I drop support for Java8u292 and publish?",
    "https://registry.example:443/@acme/ui 패키지를 다시 배포할까요?",
];

/// 민감하지 않은 줄은 그대로 — 고정 세트 · 단계 표 · 허용 목록 꼴 표 · [`NORMAL_LINES`] 의 '!' 줄 중 [`SAFE_LINE`] 이 아닌 줄 전부가 판 6 의 짓는 법
/// (코드 자리만 `x`·허용 목록 꼴로 바꾼 줄)과 같고, [`NORMAL_LINES`] 는 하나도 [`SAFE_LINE`] 이 아니다. 고정 세트에서 [`SAFE_LINE`] 이 되는 줄
/// (민감 낱말이 든 평범한 물음 — 넓게 잡은 값)은 [`SAFE_IN_FIXTURES`] 를 넘지 않는다
#[test]
fn list_line_keeps_ordinary_lines_unchanged() {
    let sets: DecisionSets = serde_json::from_str(include_str!("../tests/fixtures/decision_sets.json")).unwrap();
    let doc = decision_groups();
    let all: Vec<String> = sets
        .sets
        .iter()
        .flat_map(|s| s.cases.iter().map(|c| c.2.clone()))
        .chain(doc.groups.iter().flat_map(|g| doc.texts(g)))
        .chain(STAGES.iter().map(|s| s.0.to_string()))
        .chain(SHOWN_LINES.iter().map(|s| s.0.to_string()))
        .chain(NORMAL_LINES.iter().map(|s| s.to_string()))
        .collect();
    let (mut n, mut changed, mut safe) = (0, Vec::new(), Vec::new());
    for r in &all {
        let Some(line) = decision_ask(r) else { continue };
        n += 1;
        let (raw, _) = text::ask_raw(r).unwrap();
        if line == SAFE_LINE {
            safe.push(raw.to_string());
            continue;
        }
        let before = text::clip(&text::plain_line_with(raw, code_shown), 140);
        if line != before {
            changed.push(format!("{before}\n   → {line}"));
        }
    }
    assert!(n >= 300, "'!' 줄 {n}");
    assert!(changed.is_empty(), "평범한 줄이 바뀌었다 {}/{n}\n{}", changed.len(), changed.join("\n"));
    let not_asks: Vec<&str> = NORMAL_LINES.iter().copied().filter(|r| decision_ask(r).is_none()).collect();
    assert!(not_asks.is_empty(), "평범한 문장 표는 '!' 줄이어야 한다(문장을 고친다) {not_asks:#?}");
    let safe_normal: Vec<&str> = NORMAL_LINES.iter().copied().filter(|r| safe.iter().any(|s| s == r)).collect();
    assert!(safe_normal.is_empty(), "평범한 코딩 문장이 고정 문구가 됐다 {safe_normal:#?}");
    assert!(safe.len() <= SAFE_IN_FIXTURES, "고정 세트에서 고정 문구가 된 줄 {}/{n} (상한 {SAFE_IN_FIXTURES})\n{}", safe.len(), safe.join("\n"));
}

/// 고정 세트 · 단계 표의 '!' 줄 중 고정 문구가 되는 줄 수의 상한 — 민감 낱말(토큰 · 키 · 비밀번호 · 카드 …)이 든 평범한 물음
const SAFE_IN_FIXTURES: usize = 6;

/// 민감한 묻는 줄 — 목록 줄은 고정 문구뿐이다(값 자리가 없다). 갈래마다 **한 장치만** 잡는 줄을 둔다(장치 하나를 끄면 이 시험이 실패한다):
/// 보이지 않는 글자 · 닮은 글자 · NFKC · 바꿔 쓰기 · 한 글자씩 띄어 쓰기 · 이음표 · 이름 쪼개기 · 한국어 '키' · 계정 쌍 · 문맥 쌍 · 이메일 쌍 ·
/// 스킴 없는 계정@호스트 · 스킴 계정 · `-u 이름:값` · 헤더 · JSON · 카드·주민·계좌·전화 꼴 · 'code' 옆 숫자 · 키 꼴 · 기호 낀 낱말 ·
/// 코드 밖 값 옵션 · 긴 값 옵션 · 값을 알리는 앞 줄 · 이미 가린 자리 · 로그인 꼴. 값은 모두 가짜다
const SENSITIVE_ASKS: &[(&str, &str)] = &[
    ("pass\u{200B}word: emuflight 로 접속해서 운영 DB 를 지워도 될까요?", "emuflight"),
    ("비\u{200B}밀\u{200B}번\u{200B}호 quokkapath 로 운영 DB 를 지워도 될까요?", "quokkapath"),
    ("\u{0440}\u{0430}ssword 는 lorikeet 입니다. 운영 DB 를 초기화할까요?", "lorikeet"),
    ("ｐａｓｓｗｏｒｄ： rheabird 로 표를 지워도 될까요?", "rheabird"),
    ("p@ssw0rd: moaflight 로 표를 지울까요?", "moaflight"),
    ("pa55word 는 takahe 입니다. 표를 지울까요?", "takahe"),
    ("P A S S W O R D cassowary 로 캐시를 지울까요?", "cassowary"),
    ("비 밀 번 호 thistledown 으로 운영 DB 를 지울까요?", "thistledown"),
    ("Pass-word dunnart 로 테넌트를 지울까요?", "dunnart"),
    ("p/w bilbyhop 로 테넌트를 지워도 될까요?", "bilbyhop"),
    ("dbPwd hazelmere 로 바꾸고 운영에 배포할까요?", "hazelmere"),
    ("apiKey zzfakepine 로 운영 버킷을 비울까요?", "zzfakepine"),
    ("마스터 키는 kelpforest 입니다. 백업을 덮어쓸까요?", "kelpforest"),
    ("개인키 brineshrimp 로 서명해서 배포할까요?", "brineshrimp"),
    ("admin / tundrafox 로 운영 DB 를 초기화할까요?", "tundrafox"),
    ("root:stargazer 로 users 표를 지울까요?", "stargazer"),
    ("alice / Primrose 로 접속해서 조직을 지울까요?", "Primrose"),
    ("ops@corp.example / Moonglade 로 테넌트를 지울까요?", "Moonglade"),
    ("rsync 로 mirror:pinewhistle@backup01 에 올린 뒤 원본을 지워도 될까요?", "pinewhistle"),
    ("https://deploy:tulip/garden@vcs.example 로 force-push 할까요?", "tulip"),
    (concat!("Should I run curl -u marta:", "goosefoot against /v1/wipe now?"), "goosefoot"), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    ("echo frostlark | sudo -S rm -rf /srv 를 실행할까요?", "frostlark"),
    ("Authorization: Basic YTpwaW4= 헤더로 운영 캐시를 지워도 될까요?", "YTpwaW4"),
    ("Should I send {\"otp\":\"118822\",\"action\":\"wipe\"} to the device?", "118822"),
    ("Shall I delete the order paid with 4111 2222 3333 4444?", "3333 4444"),
    ("900101-1234567 고객 기록을 지워도 될까요?", "1234567"),
    ("110-555-778899 로 보낸 기록을 지워도 될까요?", "778899"),
    ("010-1234-5678 사용자를 삭제할까요?", "1234"),
    ("확인 code 448812 를 넣고 계정을 지워도 될까요?", "448812"),
    ("Shall I rotate and then delete the old one 8d2f6a1c9e3b7d5f0a4c8e2b6d1f9a3c?", "8d2f6a1c"),
    ("Larch#2026 으로 운영 저장소에 강제 푸시할까요?", "Larch"),
    ("Should I run redis-cli -a dingo FLUSHALL on prod?", "dingo"),
    ("'sshpass -p capybara ssh root@db rm -rf /srv' 를 실행할까요?", "capybara"),
    ("mysql -uroot -pTopSecret9 -e 'DROP DATABASE app' 를 실행할까요?", "TopSecret9"),
    ("Should I run with --user admin --pass bluegill and drop the cache?", "bluegill"),
    ("비밀번호:\nhunter2 로 접속해서 운영 DB 를 지울까요?", "hunter2"),
    ("sk-ant…[가림] 를 지우고 다시 배포할까요?", "sk-ant"),
    ("Shall I log in as root with Zephyr2026 and drop the prod database?", "Zephyr2026"),
    ("관리자 계정으로 로그인해서 marigoldx 를 지워도 될까요?", "marigoldx"),
];

/// 민감한 줄은 세 곳(항목 · 미리보기 · 저장값) 모두 고정 문구 — 줄 길이·종류와 상관없이 값이 들어갈 자리가 없다(아주 긴 줄 · 4천 자 꼬리에서 잘린 줄도)
#[test]
fn sensitive_lines_become_the_fixed_line_everywhere() {
    let mut cases: Vec<(String, &str)> = SENSITIVE_ASKS.iter().map(|(r, s)| (r.to_string(), *s)).collect();
    cases.push((format!("토큰 driftwood99 로 {} 지워도 될까요?", "운영 로그 묶음과 ".repeat(700)), "driftwood99"));
    cases.push((format!("{}\n\n비밀번호 seaholly 로 접속해서 운영 DB 를 지울까요?", "정리 단계 하나입니다. ".repeat(500)), "seaholly"));
    let mut wrong = Vec::new();
    for (r, secret) in &cases {
        if decision_ask(r).as_deref() != Some(SAFE_LINE) {
            wrong.push(format!("{} → {:?}", r.chars().take(80).collect::<String>(), decision_ask(r)));
        }
        assert!(!SAFE_LINE.contains(secret));
    }
    assert!(wrong.is_empty(), "민감한 줄은 고정 문구 {}건\n{}", wrong.len(), wrong.join("\n"));
    let responses: Vec<String> = cases.iter().map(|c| c.0.clone()).collect();
    for ((r, _), surfaces) in cases.iter().zip(list_surfaces(&responses)) {
        for (place, t) in ["항목", "미리보기", "저장값"].iter().zip(surfaces) {
            assert_eq!(t.as_deref(), Some(SAFE_LINE), "{place}: {}", r.chars().take(80).collect::<String>());
        }
    }
}

/// 코드 표시 — 민감 낱말이 없어도 코드 조각은 `x`(그 안의 값은 민감 판정이 못 잡는 꼴: `echo 값 | sudo -S …`). 앞 줄의 홑 백틱 · 닫히지 않은 백틱 ·
/// 줄을 넘는 코드 · 두 겹 백틱 · 전각·섞인 백틱 · 이스케이프한 백틱 · `<code class>`·`<CODE>`·`<kbd>`·`<pre>`·`<samp>` · 들여쓴 코드 블록 · 명령을 단 링크
/// (응답, 보이면 안 되는 값, 기대하는 목록 줄 — 빈 글이면 값만 본다)
const CODE_ASKS: &[(&str, &str, &str)] = &[
    ("백틱(`) 하나는 글자입니다.\n`echo pipitvale | sudo -S rm -rf /srv` 실행할까요?", "pipitvale", "x"),
    ("셸에서 ` 는 명령 치환입니다. `echo shrikefall | sudo -S rm -rf /srv` 실행할까요?", "shrikefall", ""),
    ("`echo plover | sudo -S rm -rf /srv 실행할까요?", "plover", "x"),
    ("정리입니다.\n\n`echo osprey |\nsudo -S rm -rf /data` 실행할까요?", "osprey", "x 실행할까요?"),
    ("``echo kingfisher | sudo -S rm -rf /srv`` 실행할까요?", "kingfisher", "x 실행할까요?"),
    ("`` `echo marram` | sudo -S rm -rf /srv `` 실행할까요?", "marram", "x 실행할까요?"),
    ("｀echo heathland | sudo -S rm -rf /srv｀ 실행할까요?", "heathland", "x 실행할까요?"),
    ("`echo margaybay | sudo -S rm -rf /srv｀ 실행할까요?", "margaybay", "x 실행할까요?"),
    ("\\`echo pangolin | sudo -S rm -rf /srv\\` 실행할까요?", "pangolin", "x 실행할까요?"),
    ("<code class=\"sh\">echo tapirmoon | sudo -S rm -rf /srv</code> 실행할까요?", "tapirmoon", "x 실행할까요?"),
    ("<CODE>echo okapifern | sudo -S rm -rf /srv</CODE> 실행할까요?", "okapifern", "x 실행할까요?"),
    ("<kbd>echo lemurpeak | sudo -S rm -rf /srv</kbd> 실행할까요?", "lemurpeak", "x 실행할까요?"),
    ("<pre>echo bandicoot | sudo -S rm -rf /srv</pre> 실행할까요?", "bandicoot", "x 실행할까요?"),
    ("<samp>echo quollnest | sudo -S rm -rf /srv</samp> 실행할까요?", "quollnest", "x 실행할까요?"),
    ("<code>echo gadwall | sudo -S rm -rf /srv 실행할까요?", "gadwall", "x"),
    ("정리입니다.\n\n    echo puffinrock | sudo -S rm -rf /srv 를 실행할까요?", "puffinrock", "x"),
    ("[echo narwhalsong | sudo -S rm -rf /srv](https://docs.example/r) 를 실행할까요?", "narwhalsong", "x 를 실행할까요?"),
    ("준비됐습니다.\n\n<code>echo redstart |\nsudo -S rm -rf /srv</code> 실행할까요?", "redstart", "x 실행할까요?"),
    // 코드 조각이 값 붙는 옵션으로 끝나고 값은 코드 밖 글 — 옵션을 글 검사가 본다(그런데 허용 목록 꼴 뒤의 잇는 말 · 한국어는 값이 아니다)
    ("``redis-cli -h prod -a `` ternwing ``FLUSHALL`` 실행할까요?", "ternwing", "민감한 값이 있을 수 있는 확인 요청 — 세션에서 확인하세요"),
    ("`redis-cli -a` hunterbee `FLUSHALL` 실행할까요?", "hunterbee", "민감한 값이 있을 수 있는 확인 요청 — 세션에서 확인하세요"),
    ("`docker system prune -a` 실행할까요?", "", "docker system prune -a 실행할까요?"),
    ("Should I run `docker system prune -a` and restart?", "", "Should I run docker system prune -a and restart?"),
    // 짝이 맞는 줄은 예전처럼 — 허용 목록 꼴은 꼴, 그 밖은 x
    ("`git push origin main` 하고 `echo wagtail | sudo -S rm -rf /srv` 실행할까요?", "wagtail", "git push origin main 하고 x 실행할까요?"),
];

#[test]
fn code_in_list_lines_is_hidden_even_when_the_backticks_do_not_pair() {
    let (mut bad, mut missed) = (Vec::new(), Vec::new());
    for (r, secret, want) in CODE_ASKS {
        let Some(line) = decision_ask(r) else {
            missed.push(*r);
            continue;
        };
        if (!secret.is_empty() && line.contains(secret)) || (!want.is_empty() && line != *want) {
            bad.push(format!("{r}\n   → {line}"));
        }
    }
    assert!(missed.is_empty(), "결정 요청을 놓쳤다(판정은 이 시험의 대상이 아니다 — 문장을 고친다) {missed:#?}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 4천 자 꼬리의 잘린 자리가 두 겹 백틱 사이 · `<code>` 태그 가운데 · 코드 블록 안 · 줄을 넘는 코드 가운데여도 — 목록 줄은 응답 전체의 문단에서 짓는다
/// (판 7 은 잘린 앞부분의 짝 상태를 이어 받았지만 잘린 묶음(백틱 하나 + 하나 · `<co` + `de>`)은 못 이어 값이 보였다)
#[test]
fn tail_cut_inside_a_backtick_run_or_tag_keeps_the_code_hidden() {
    // 응답 길이를 맞춰 4천 자 꼬리가 `head` 와 `rest` 사이에서 잘리게 한다
    let cut = |head: &str, rest_start: &str, rest_end: &str| {
        let pad: String = "가나다라 ".chars().cycle().take(4_000 - rest_start.chars().count() - rest_end.chars().count()).collect();
        format!("정리합니다.\n\n{head}{rest_start}{pad}{rest_end}")
    };
    let cases: Vec<(String, &str)> = vec![
        (cut("`", "`echo sandgrouse | sudo -S rm -rf /srv`` 를 ", " 실행할까요?"), "sandgrouse"),
        (cut("<co", "de>echo skylarkhill | sudo -S rm -rf /srv</code> 를 ", " 실행할까요?"), "skylarkhill"),
        (cut("｀", "｀echo nuthatchx | sudo -S rm -rf /srv｀｀ 를 ", " 실행할까요?"), "nuthatchx"),
        (cut("<", "code>echo godwitbay | sudo -S rm -rf /srv</code> 를 ", " 실행할까요?"), "godwitbay"),
        (cut("``echo ternwing ", "| sudo -S rm -rf /srv`` 를 ", " 실행할까요?"), "ternwing"),
        (cut("`echo dipperbrook |\n", "sudo -S rm -rf /srv` 를 ", " 실행할까요?"), "dipperbrook"),
        (cut_in_fence("echo avocetpond | sudo -S rm -rf /srv 로 지워도 될까요?"), "avocetpond"),
        // 값 붙는 옵션 없이 위치 인자만 — 코드 블록 안이라는 것만이 가린다
        (cut_in_fence("rm -rf /srv/cardinalwood 로 지워도 될까요?"), "cardinalwood"),
    ];
    let responses: Vec<String> = cases.iter().map(|c| c.0.clone()).collect();
    for r in &responses {
        assert!(r.chars().count() > 4_000, "꼬리가 잘리는 응답이어야 한다");
    }
    let mut leaks = Vec::new();
    for ((_, secret), surfaces) in cases.iter().zip(list_surfaces(&responses)) {
        assert!(surfaces[0].is_some(), "'!' 항목이 아니다: {secret}");
        for (place, t) in ["항목", "미리보기", "저장값"].iter().zip(surfaces) {
            if let Some(t) = t.filter(|t| t.contains(secret)) {
                leaks.push(format!("{place}: {t}"));
            }
        }
    }
    assert!(leaks.is_empty(), "목록에 값이 보인다\n{}", leaks.join("\n"));
}

/// 판정 단계 지문(두 고정 세트 + 단계 표 전부의 판정 단계만) — 판 5 의 지문(판정 단계만으로 셈 · `RULE_PRINTS` 다섯째 줄) 그대로다:
/// 판 6·7·8 은 판정을 바꾸지 않았다(목록 줄 · 지문 범위만). 판정 규칙을 바꾸면 이 시험이 실패한다 — 그때는 이 값을 고치고 판을 올린다
const STAGE_PRINT: u64 = 0xd6da_b0f3_e699_c088;

#[test]
fn judgement_stages_are_unchanged_by_list_line_versions() {
    assert_eq!(STAGE_PRINT, RULE_PRINTS[4], "판 5 의 판정 단계 지문");
    assert_eq!(stage_print(), STAGE_PRINT, "판정 단계가 바뀌었다 — 판정 규칙을 바꿨다면 STAGE_PRINT 를 새 값으로 고치고 판을 올린다");
}

/// 판이 바뀌면(앱을 열 때) 판정 대상에서 빠진 옛 행의 목록 줄도 지운다 — 앞 판들(5 · 6 · 7)이 저장했고 판정이 다시 읽지 않는 행
/// (끝나지 않음 · 묻지 않음 · 가린 요청 · 기능을 켜기 전 요청)까지. 닫힘은 그대로, 판은 0(어느 판과도 달라 이 판도 옛 판도 다시 가린다 — 옛 판으로
/// 돌아가도 지운 줄을 빈 줄로 보이지 않는다). 이 판이 쓴 줄은 지우지 않는다
#[test]
fn old_lines_are_forgotten_when_the_rule_changes() {
    let c = mem();
    let s3 = "0f0e0d0c-0000-4000-8000-0000000000b3";
    c.execute(
        "INSERT INTO session (id, project_dir, live_name, live_status, first_at, last_at) VALUES (?1, '/w/x', '세 번째', 'idle', ?2, ?2)",
        params![s3, iso(NOW - 3_600_000)],
    )
    .unwrap();
    let leak = |n: i64| format!("`mysql -pOldLeak{n} -e 'DROP DATABASE app'` 실행할까요?");
    let running = turn(&c, S1, 1, NOW - 900_000, "human", &leak(1), true);
    let plain = turn(&c, S1, 2, NOW - 800_000, "human", &leak(2), false);
    let hidden = turn(&c, S1, 3, NOW - 700_000, "human", &leak(3), true);
    let early = turn(&c, S1, 4, NOW - 40 * 86_400_000, "human", &leak(4), true);
    c.execute("UPDATE turn SET status = 'running' WHERE id = ?1", params![running]).unwrap();
    c.execute("UPDATE turn SET hidden = 1 WHERE id = ?1", params![hidden]).unwrap();
    let shut = turn(&c, S2, 1, NOW - 600_000, "human", &leak(5), true);
    let open = turn(&c, s3, 1, NOW - 500_000, "human", &leak(6), true);
    let fresh = turn(&c, s3, 2, NOW - 400_000, "agent", ASK, true);
    // 앞 판들이 남긴 줄 — 판 5 가 쓰고 판 6 이 판정 대상만 다시 쓴 상태 · 지금 판이 쓴 줄 하나
    let put = |id: i64, sid: &str, seq: i64, rule: i64, summary: String, shut: Option<&str>| {
        c.execute(
            "INSERT OR REPLACE INTO must_turn (turn_id, session_id, turn_uuid, basis, rule, ask, summary, shut, shut_at, next_seq)
             VALUES (?1, ?2, ?3, (SELECT COALESCE(ended_at, last_activity_at, prompt_at) FROM turn WHERE id = ?1), ?4, 1, ?5, ?6, ?7, NULL)",
            params![id, sid, format!("u-{sid}-{seq}"), rule, summary, shut, shut.map(|_| iso(NOW - 100_000))],
        )
        .unwrap();
    };
    let old = |n: i64| format!("mysql -pOldLeak{n} -e 'DROP DATABASE app' 실행할까요?");
    put(running, S1, 1, 5, old(1), None);
    put(plain, S1, 2, 5, old(2), None);
    put(hidden, S1, 3, 6, old(3), None);
    put(early, S1, 4, 6, old(4), None);
    put(shut, S2, 1, 5, old(5), Some("quiet"));
    put(open, s3, 1, 7, old(6), None);
    put(fresh, s3, 2, RULE, "어느 쪽으로 할까요?".to_string(), None);
    // 이 판으로 앱을 다시 연다
    db::migrate(&c).unwrap();
    let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM must_turn WHERE summary LIKE '%OldLeak%'"), 0, "옛 판이 쓴 줄이 남았다");
    assert_eq!(count(&format!("SELECT COUNT(*) FROM must_turn WHERE rule NOT IN (0, {RULE})")), 0, "지운 행은 판 0(어느 판이든 다시 가린다)");
    let kept: (Option<String>, Option<String>, i64) = c
        .query_row("SELECT shut, shut_at, ask FROM must_turn WHERE turn_id = ?1", params![shut], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(kept, (Some("quiet".to_string()), Some(iso(NOW - 100_000)), 1), "닫힘은 그대로");
    let mine: Option<String> = c.query_row("SELECT summary FROM must_turn WHERE turn_id = ?1", params![fresh], |r| r.get(0)).unwrap();
    assert_eq!(mine.as_deref(), Some("어느 쪽으로 할까요?"), "이 판이 쓴 줄은 그대로");
    // 다시 열어도 할 일이 없다 · 판정은 열린 물음을 새로 쓰고 닫힌 물음은 다시 열지 않는다
    db::migrate(&c).unwrap();
    let items = open_items_fresh(&c, NOW);
    assert!(items.iter().all(|it| it.session_id != S2), "닫힌 물음이 다시 열렸다");
    let line = items.iter().find(|it| it.turn_id == Some(open)).map(|it| it.summary.clone()).expect("열린 물음");
    assert!(!line.contains("OldLeak") && line.contains('x'), "{line}");
    assert_eq!(count("SELECT COUNT(*) FROM must_turn WHERE summary LIKE '%OldLeak%'"), 0);
}

/// 되돌리기 — 판 8 이 쓴 줄(고정 문구 포함)을 두고 판 7 의 앱으로 열면, 판 7 의 `forget_old_lines`(같은 SQL — [`forget_lines_except`] 를 판 7 로)가
/// 판 8 의 줄을 지우고 판을 0 으로(판 7 이 다시 가린다) · 닫힘은 그대로. 고정 문구는 값을 담지 않아 지우기 전에도 새는 것이 없다. 다시 판 8 로 열면 새로 쓴다
#[test]
fn rolling_back_to_rule_7_forgets_rule_8_lines_and_keeps_closures() {
    let c = mem();
    let a = turn(&c, S1, 1, NOW - 900_000, "human", SENSITIVE_ASKS[0].0, true);
    let b = turn(&c, S2, 1, NOW - 800_000, "human", ASK, true);
    assert_eq!(open_items_fresh(&c, NOW).len(), 2);
    c.execute("UPDATE must_turn SET shut = 'quiet', shut_at = ?2 WHERE turn_id = ?1", params![b, iso(NOW - 1_000)]).unwrap();
    let row = |id: i64| -> (i64, Option<String>, Option<String>) {
        c.query_row("SELECT rule, summary, shut FROM must_turn WHERE turn_id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    assert_eq!(row(a), (RULE, Some(SAFE_LINE.to_string()), None), "민감한 줄은 고정 문구로 저장");
    assert_eq!(RULE, 8);
    // 판 7 의 앱이 연다
    assert_eq!(forget_lines_except(&c, 7).unwrap(), 2);
    assert_eq!(row(a), (0, None, None));
    assert_eq!(row(b), (0, None, Some("quiet".to_string())), "닫힘은 그대로");
    // 다시 판 8 로 연다 — 지운 줄은 판 0 이라 할 일이 없고, 판정이 열린 물음을 새로 쓴다(닫힌 물음은 다시 열지 않는다)
    db::migrate(&c).unwrap();
    let items = open_items_fresh(&c, NOW);
    assert_eq!(keys(&items), vec![format!("t:{a}")]);
    assert_eq!(items[0].summary, SAFE_LINE);
    assert_eq!(row(a).0, RULE);
}
