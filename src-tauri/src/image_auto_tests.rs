//! 이미지 위임 "항상 허용" — 켜기(확인 문구·기간·상한·범위) · 판단(범위·세션 확인·글 검사·하루 상한·자동 상한·1분·5분·과금) · 멈춤 · 만료 · 끄기 ·
//! 되돌리기 · 폰 읽기 칸 · MCP 도구 → 자동 허용 → 가짜 `codex` 스크립트 왕복. 실제 Codex·모델은 부르지 않는다. 폴더는 모두 임시 폴더다.

use super::*;
use crate::image_job::{all_jobs, read_job, submit, Req};
use std::path::PathBuf;

const SID: &str = "sess-auto-0000001";
const SID2: &str = "sess-auto-0000002";
const CODEX_SID: &str = "sess-auto-codex01";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-auto-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn lookup(sid: &str) -> Option<SessionInfo> {
    match sid {
        SID => Some(SessionInfo { name: "디자인 세션".into(), codex: false }),
        SID2 => Some(SessionInfo { name: "다른 세션".into(), codex: false }),
        CODEX_SID => Some(SessionInfo { name: "코덱스".into(), codex: true }),
        _ => None,
    }
}

fn req(id: &str, sid: &str, prompt: &str, at: i64) -> Req {
    Req { v: 1, id: id.into(), session_id: sid.into(), verified: true, prompt: prompt.into(), size: "auto".into(), out_name: "hero".into(), at }
}

fn ask(all: bool, sid: Option<&str>, span: &str, cap: usize, typed: &str) -> EnableReq {
    EnableReq { all, session_id: sid.map(String::from), span: span.into(), cap, typed: typed.into(), ..EnableReq::default() }
}

/// 경고(기간·과속 방지만 고름 — 나머지는 기본)
fn warn(all: bool, cap: Option<usize>, forever: bool, rate_off: bool) -> Warning {
    warning(all, cap, &Loose { forever, rate_off, ..Loose::default() })
}

fn grant(all: bool, t: i64) -> Grant {
    grant_from(&ask(all, (!all).then_some(SID), "1h", CAP_DEFAULT, phrase(all)), t, true, &lookup, 0, next_serial()).unwrap()
}

fn id(n: u32) -> String {
    format!("{n:016x}")
}

/// 요청 하나를 내고 한 바퀴 — 만든 상태 파일
fn one(dir: &Path, g: &mut Option<Grant>, n: u32, sid: &str, prompt: &str, t: i64) -> (Job, Step) {
    submit(dir, &req(&id(n), sid, prompt, t)).unwrap();
    let st = step(dir, g, t, &lookup, &mut || Ok(()));
    (read_job(dir, &id(n)).unwrap(), st)
}

/// 실행이 끝난 것처럼(열린 요청 상한에 걸리지 않게)
fn finish(dir: &Path, n: u32, t: i64) {
    image_job::update(dir, &id(n), |j| {
        j.state = state::DONE.into();
        j.started_ms = Some(t);
        j.finished_ms = Some(t);
        true
    })
    .unwrap();
}

fn audit_lines(dir: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("audit.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

// ── 켜기 ──

#[test]
fn enable_needs_the_exact_typed_phrase_and_checks_span_cap_and_scope_again() {
    let t = now();
    let ok = |r: EnableReq| grant_from(&r, t, true, &lookup, 0, 1);
    // 확인 문구: 정확히 · 앞뒤 공백만 무시 · 범위마다 다르다
    for typed in ["", "항상허용", "항상 허용함", "allow", "모든 세션 항상 허용"] {
        assert!(ok(ask(false, Some(SID), "1h", 15, typed)).unwrap_err().contains("확인 문구"), "{typed:?}");
    }
    assert!(ok(ask(false, Some(SID), "1h", 15, "  항상 허용 ")).is_ok());
    assert!(ok(ask(true, None, "1h", 15, "항상 허용")).unwrap_err().contains("모든 세션 항상 허용"), "모든 세션은 더 긴 문구");
    let all = ok(ask(true, None, "8h", 15, PHRASE_ALL)).unwrap();
    assert!(all.all && all.session_id.is_empty());
    assert_eq!(all.until_ms, Some(t + 8 * 3_600_000));
    // 이미지 위임이 꺼져 있으면 못 켠다
    assert!(grant_from(&ask(false, Some(SID), "1h", 15, PHRASE_SESSION), t, false, &lookup, 0, 1).unwrap_err().contains("꺼져"));
    // 기간: 넷 중 하나(무기한은 `forever` 라는 이름으로만) — 임의 시간·다른 이름 없음
    for span in ["", "24h", "Forever", "영구", "0", "-1h", "permanent", "infinite"] {
        assert!(ok(ask(false, Some(SID), span, 15, PHRASE_SESSION)).unwrap_err().contains("유효 기간"), "{span}");
    }
    let h1 = ok(ask(false, Some(SID), "1h", 15, PHRASE_SESSION)).unwrap();
    assert_eq!((h1.span, h1.until_ms, h1.since_ms, h1.count_from_ms, h1.cap, h1.rate_off), ("1h", Some(t + 3_600_000), t, t, Some(15), false));
    let today = ok(ask(false, Some(SID), "today", 15, PHRASE_SESSION)).unwrap();
    let today_end = today.until_ms.unwrap();
    assert!(today_end > t && today_end <= t + 25 * 3_600_000, "다음 자정까지");
    let end = chrono::DateTime::from_timestamp_millis(today_end).unwrap().with_timezone(&chrono::Local);
    assert_eq!(end.format("%H:%M").to_string(), "00:00");
    // 상한: 고르는 값만 · 전체 하루 상한 이하 · 오늘 이미 쓴 수 미만
    for cap in [0, 1, 16, 31, 100] {
        assert!(ok(ask(false, Some(SID), "1h", cap, PHRASE_SESSION)).unwrap_err().contains("상한"), "{cap}");
    }
    assert!(CAPS.iter().all(|c| *c <= image_job::DAILY_CAP));
    assert!(grant_from(&ask(false, Some(SID), "1h", 5, PHRASE_SESSION), t, true, &lookup, 5, 1).unwrap_err().contains("상한"));
    assert!(grant_from(&ask(false, Some(SID), "1h", 10, PHRASE_SESSION), t, true, &lookup, 5, 1).is_ok());
    // 범위: 형식 · 아는 세션 · Claude Code 세션만
    assert!(ok(ask(false, None, "1h", 15, PHRASE_SESSION)).unwrap_err().contains("세션을 고르세요"));
    assert!(ok(ask(false, Some("../x"), "1h", 15, PHRASE_SESSION)).unwrap_err().contains("세션을 고르세요"));
    assert!(ok(ask(false, Some("sess-unknown-0001"), "1h", 15, PHRASE_SESSION)).unwrap_err().contains("찾을 수 없습니다"));
    assert!(ok(ask(false, Some(CODEX_SID), "1h", 15, PHRASE_SESSION)).unwrap_err().contains("Codex"));
    assert_eq!(h1.session_name, "디자인 세션");
}

#[test]
fn warning_names_the_five_risks_and_all_sessions_is_stronger() {
    let w = warn(false, Some(15), false, false);
    assert!(w.loose.is_empty(), "제한을 풀지 않으면 추가 경고 없음");
    assert_eq!(w.lines.len(), 5);
    assert!(w.strong.is_none());
    assert_eq!(w.phrase, PHRASE_SESSION);
    let joined = w.lines.join("\n");
    for must in ["허용 창 없이", "Codex", "ChatGPT 구독 사용량", "추가 요금", "알 수 없습니다", "속아", "요청 글을 사람이 보지 않습니다", "개인정보", "흔한 형식", "OpenAI 로 전송", "데이터 폴더", "지워지지 않습니다"] {
        assert!(joined.contains(must), "{must}");
    }
    for must in ["15회", "1분에 3회", "5분 안에 8회", "앱을 다시 켜도", "서명해 저장", "언제든 끌 수"] {
        assert!(w.limits.contains(must), "{must}");
    }
    let a = warn(true, Some(5), false, false);
    assert_eq!(a.phrase, PHRASE_ALL);
    assert!(a.strong.as_deref().unwrap().contains("앞으로 여는 세션"));
    assert!(a.lines[0].contains("모든 Claude Code 세션"));
    assert!(a.limits.contains("5회"));
}

// ── 판단 ──

#[test]
fn auto_allows_only_the_chosen_session_and_never_other_sessions() {
    let dir = tmp("scope").join("image-jobs");
    let t = now();
    let mut g = Some(grant(false, t));
    let (mine, st) = one(&dir, &mut g, 1, SID, "오크색 노트북 일러스트, 글자 없음", t);
    assert_eq!((mine.state.as_str(), mine.decided_by.as_deref(), mine.decided_ms), ("approved", Some("auto"), Some(t)));
    assert_eq!(st.auto.len(), 1);
    assert!(mine.auto_note.is_none());
    let (other, st2) = one(&dir, &mut g, 2, SID2, "다른 세션의 그림", t + 1);
    assert_eq!(other.state, "pending", "다른 세션은 허용 창으로");
    assert!(other.decided_by.is_none() && st2.auto.is_empty());
    assert!(other.auto_note.as_deref().unwrap().contains("항상 허용 대상(디자인 세션)이 아닌"));
    // 세션을 프로세스로 확인하지 못한 요청은(같은 세션 ID 라도) 허용 창으로
    submit(&dir, &Req { verified: false, ..req(&id(3), SID, "확인 못 한 세션", t + 2) }).unwrap();
    step(&dir, &mut g, t + 2, &lookup, &mut || Ok(()));
    let u = read_job(&dir, &id(3)).unwrap();
    assert_eq!(u.state, "pending");
    assert!(u.auto_note.unwrap().contains("확인하지 못해"));
    // 감사 기록: 자동 허용은 ev auto · by auto, 요청 글은 없다
    let lines = audit_lines(&dir);
    let auto: Vec<_> = lines.iter().filter(|l| l["ev"] == "auto").collect();
    assert_eq!(auto.len(), 1);
    assert_eq!((auto[0]["id"].as_str(), auto[0]["by"].as_str()), (Some(id(1).as_str()), Some("auto")));
    let raw = std::fs::read_to_string(dir.join("audit.jsonl")).unwrap();
    assert!(!raw.contains("오크색") && !raw.contains("다른 세션의 그림"), "감사 기록에 요청 글 없음");
    // 모든 세션이면 다른 세션도 — 단 Codex 세션은 drain 이 먼저 거절
    let mut all = Some(grant(true, t));
    finish(&dir, 1, t);
    let (x, _) = one(&dir, &mut all, 4, SID2, "모든 세션 범위", t + 3);
    assert_eq!(x.decided_by.as_deref(), Some("auto"));
    let (c, _) = one(&dir, &mut all, 5, CODEX_SID, "코덱스 세션", t + 4);
    assert_eq!(c.state, "denied");
    // 항상 허용이 없으면 평소대로 — 까닭 칸도 없고, 시작 전이던 자동 허용(4)은 허용 창으로 되돌린다
    let (plain, st) = one(&dir, &mut None, 6, SID, "평소 요청", t + 5);
    assert_eq!(plain.state, "pending");
    assert!(plain.auto_note.is_none() && plain.decided_by.is_none());
    assert_eq!(st.revoked.iter().map(|j| j.id.clone()).collect::<Vec<_>>(), vec![id(4)]);
}

#[test]
fn screened_text_billing_gate_and_daily_cap_send_requests_to_the_dialog() {
    let dir = tmp("screen").join("image-jobs");
    let t = now();
    let mut g = Some(grant(false, t));
    let cases = [
        "명함 디자인 — hong@example.com 을 넣어",
        "연락처 010-1234-5678 을 크게",
        "주민번호 900101-1234567 카드",
        "카드 번호 4111 1111 1111 1111 그림",
        "/Users/someone/secret/plan.png 처럼 그려",
        "C:\\Users\\kim\\Desktop 화면",
        "https://example.com/a.png 을 참고",
        "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVowMTIzNDU2Nzg5YWJjZA== 패턴",
    ];
    for (i, p) in cases.iter().enumerate() {
        let n = 10 + i as u32;
        let (j, _) = one(&dir, &mut g, n, SID, p, t + i as i64);
        assert_eq!(j.state, "pending", "{p}");
        assert!(j.auto_note.as_deref().unwrap().contains("개인정보·경로·주소"), "{p}");
        // 열린 요청 상한(세션 3)에 걸리지 않게 닫는다
        image_job::decide(&dir, &id(n), false, t, Ok(())).unwrap();
    }
    for ok in ["따뜻한 오크색 배경의 노트북 일러스트, 1536x1024, 글자 없음", "고양이 3마리와 2026년 달력", "로고: 파란 원 + 흰 별"] {
        assert!(screen(ok).is_none(), "{ok}");
    }
    // 과금 게이트(ChatGPT 구독 로그인 확인)가 안 되면 허용 창
    submit(&dir, &req(&id(30), SID, "과금 게이트", t)).unwrap();
    step(&dir, &mut g, t, &lookup, &mut || Err("API 키 로그인".into()));
    let b = read_job(&dir, &id(30)).unwrap();
    assert_eq!(b.state, "pending");
    assert!(b.auto_note.unwrap().contains("과금 경로"));
    image_job::decide(&dir, &id(30), false, t, Ok(())).unwrap();
    // 하루 실행 상한(30)에 닿았으면 허용 창(그 창이 [허용]을 막는다)
    for k in 0..image_job::DAILY_CAP as u32 {
        image_job::submit(&dir, &req(&id(100 + k), SID2, "실행 기록", t)).unwrap();
        image_job::drain(&dir, t, &lookup);
        finish(&dir, 100 + k, t);
    }
    let (d, _) = one(&dir, &mut g, 40, SID, "상한 뒤", t);
    assert_eq!(d.state, "pending");
    assert!(d.auto_note.unwrap().contains("실행 상한"));
}

#[test]
fn per_minute_limit_falls_back_and_burst_pauses_and_revokes_unstarted() {
    let dir = tmp("burst").join("image-jobs");
    let t0 = now();
    let mut g = Some(grant(true, t0));
    // 1분 3회 — 넷째는 허용 창, 1분이 지나면 다시 자동
    for k in 0..3u32 {
        let (j, _) = one(&dir, &mut g, 1 + k, SID, "아이콘", t0 + k as i64 * 1000);
        assert_eq!(j.decided_by.as_deref(), Some("auto"));
        finish(&dir, 1 + k, t0);
    }
    let (fourth, _) = one(&dir, &mut g, 4, SID2, "넷째", t0 + 10_000);
    assert_eq!(fourth.state, "pending");
    assert!(fourth.auto_note.unwrap().contains("1분 안 자동 처리 3회"));
    image_job::decide(&dir, &id(4), false, t0, Ok(())).unwrap();
    // 5분 안 8회까지는 자동(1분에 3회 넘지 않게 25초 간격), 아홉째가 오면 멈춤
    let mut t = t0 + 61_000;
    for k in 0..5u32 {
        let (j, _) = one(&dir, &mut g, 10 + k, SID, "연속", t);
        assert_eq!(j.decided_by.as_deref(), Some("auto"), "{k}");
        if k < 4 {
            finish(&dir, 10 + k, t);
        }
        t += 25_000;
    }
    // 지금까지 자동 8회(첫 3 + 5) — 열네 번째 요청(10+4)은 아직 시작 전(approved)
    assert_eq!(auto_since(&all_jobs(&dir), t0), 8);
    assert!(t - t0 < BURST_MS);
    let (ninth, st) = one(&dir, &mut g, 20, SID, "아홉째", t);
    assert_eq!(ninth.state, "pending");
    assert!(ninth.auto_note.unwrap().contains("항상 허용을 멈췄습니다"));
    assert_eq!(st.paused, Some(why::BURST));
    assert_eq!(g.as_ref().unwrap().paused.map(|p| p.why), Some(why::BURST));
    // 멈추면 시작 전이던 자동 허용 요청은 허용 창으로 되돌린다(새 30분 · 까닭)
    assert_eq!(st.revoked.iter().map(|j| j.id.clone()).collect::<Vec<_>>(), vec![id(14)]);
    let back = read_job(&dir, &id(14)).unwrap();
    assert_eq!((back.state.as_str(), back.decided_by.as_deref(), back.created_ms), ("pending", None, t));
    assert_eq!(back.auto_note.as_deref(), Some(NOTE_REVOKED));
    assert!(audit_lines(&dir).iter().any(|l| l["ev"] == "auto_revoked" && l["id"] == id(14).as_str()));
    // 멈춘 동안의 요청은 허용 창(멈춤 알림은 한 번만)
    image_job::decide(&dir, &id(14), false, t, Ok(())).unwrap();
    image_job::decide(&dir, &id(20), false, t, Ok(())).unwrap();
    let (later, st2) = one(&dir, &mut g, 21, SID, "멈춘 뒤", t + 1000);
    assert_eq!(later.state, "pending");
    assert!(later.auto_note.unwrap().contains("멈춰 있어"));
    assert_eq!(st2.paused, None);
}

#[test]
fn auto_cap_pauses_and_counts_survive_turning_off_and_on() {
    let dir = tmp("cap").join("image-jobs");
    let t = now();
    let mut g = Some(grant_from(&ask(false, Some(SID), "8h", 5, PHRASE_SESSION), t, true, &lookup, 0, next_serial()).unwrap());
    for k in 0..5u32 {
        let at = t + k as i64 * 30_000;
        let (j, _) = one(&dir, &mut g, 1 + k, SID, "상한 시험", at);
        assert_eq!(j.decided_by.as_deref(), Some("auto"), "{k}");
        finish(&dir, 1 + k, at);
    }
    let (six, st) = one(&dir, &mut g, 6, SID, "여섯째", t + 200_000);
    assert_eq!(six.state, "pending");
    assert_eq!(st.paused, Some(why::CAP));
    assert!(pause_body(why::CAP, g.as_ref()).contains("상한(5회)"));
    // 오늘 쓴 수는 상태 파일에서 센다 — 껐다 켜도 줄지 않는다(같은 상한으로는 다시 못 켠다)
    let used = used_today(&all_jobs(&dir), t + 200_000);
    assert_eq!(used, 5);
    assert!(grant_from(&ask(false, Some(SID), "8h", 5, PHRASE_SESSION), t, true, &lookup, used, 9).is_err());
    assert!(grant_from(&ask(false, Some(SID), "8h", 10, PHRASE_SESSION), t, true, &lookup, used, 9).is_ok());
}

#[test]
fn expiry_turns_off_notifies_once_and_revokes_unstarted_auto_jobs() {
    let dir = tmp("expire").join("image-jobs");
    let t = now();
    let mut gr = grant(false, t);
    gr.until_ms = Some(t + 5_000);
    let mut g = Some(gr);
    let (j, _) = one(&dir, &mut g, 1, SID, "곧 끝남", t);
    assert_eq!(j.state, "approved");
    // 기간 안의 다음 바퀴 — 그대로
    let st = step(&dir, &mut g, t + 4_999, &lookup, &mut || Ok(()));
    assert!(!st.ended && st.revoked.is_empty() && g.is_some());
    // 끝 — 끄고, 시작 전이던 자동 허용 요청을 허용 창으로
    let st = step(&dir, &mut g, t + 5_000, &lookup, &mut || Ok(()));
    assert!(st.ended && g.is_none());
    assert_eq!(st.revoked.len(), 1);
    assert_eq!(read_job(&dir, &id(1)).unwrap().state, "pending");
    // 끝난 뒤 새 요청은 평소대로 · 끝 알림은 한 번
    let (after, st2) = one(&dir, &mut g, 2, SID, "끝난 뒤", t + 6_000);
    assert_eq!(after.state, "pending");
    assert!(!st2.ended);
    // 이미 도는 요청은 되돌리지 않는다(Codex 는 끝까지 — 5분 제한)
    let mut g2 = Some(grant(false, t));
    image_job::decide(&dir, &id(1), false, t, Ok(())).unwrap();
    image_job::decide(&dir, &id(2), false, t, Ok(())).unwrap();
    let (r, _) = one(&dir, &mut g2, 3, SID, "도는 중", t + 7_000);
    assert_eq!(r.state, "approved");
    image_job::update(&dir, &id(3), |x| {
        x.state = state::RUNNING.into();
        true
    });
    assert!(revoke(&dir, t + 8_000).is_empty());
    assert_eq!(read_job(&dir, &id(3)).unwrap().state, "running");
}

#[test]
fn turning_off_from_the_pc_reverts_and_a_stale_thread_round_cannot_turn_it_back_on() {
    let dir = tmp("off").join("image-jobs");
    let t = now();
    assert!(snapshot().is_none() && !active());
    install(grant(false, t));
    assert!(active());
    let before = snapshot();
    // 이미지 스레드가 한 바퀴 도는 사이에 …
    let mut g = before.clone();
    let (j, _) = one(&dir, &mut g, 1, SID, "끄기 직전", t);
    assert_eq!(j.state, "approved");
    // … 화면(또는 트레이)에서 껐다
    assert!(turn_off(&dir, "desktop", t + 1));
    assert!(!active() && snapshot().is_none());
    assert_eq!(read_job(&dir, &id(1)).unwrap().state, "pending", "시작 전이던 자동 허용은 허용 창으로");
    // 늦게 온 바퀴의 결과는 버린다(꺼진 것을 되살리지 않는다)
    assert!(!commit(&before, g.clone()));
    assert!(snapshot().is_none());
    assert!(!turn_off(&dir, "desktop", t + 2), "이미 꺼짐");
    // 같은 일련번호일 때만 적는다(멈춤 · 만료)
    install(grant(false, t));
    let b2 = snapshot();
    let mut paused = b2.clone().unwrap();
    paused.paused = Some(Pause { why: why::BURST, at_ms: t });
    assert!(commit(&b2, Some(paused)));
    assert!(!active());
    assert_eq!(mark_of(snapshot().as_ref(), &crate::allow_store::Limits::default()), 2);
    assert!(commit(&snapshot(), None));
    assert_eq!(mark_of(snapshot().as_ref(), &crate::allow_store::Limits::default()), 0);
    // 감사 기록: 끄기(누가)
    assert!(audit_lines(&dir).iter().any(|l| l["ev"] == "auto_off" && l["why"] == "desktop" && l["scope"] == "session" && l["sid"] == "sess-a"));
}

// ── 폰 · 도구 ──

#[test]
fn phone_list_only_reads_auto_allow_and_keeps_old_bytes_when_off() {
    use crate::relay::img_rpc;
    let dir = tmp("phone").join("image-jobs");
    let t = now();
    let mut g = Some(grant(false, t));
    one(&dir, &mut g, 1, SID, "폰에서 보기", t);
    image_job::decide(&dir, &id(1), true, t, Ok(())).unwrap_err();
    // 항상 허용이 없으면 칸이 없다 — 예전 응답과 같은 모양
    let off = img_rpc::list_with(&dir, "pid-a", t + 1000, None);
    assert!(off.get("auto_allow").is_none());
    assert_eq!(img_rpc::list(&dir, "pid-a", t + 1000), off, "이 스레드의 항상 허용은 없음");
    // 자동 허용된 요청은 recent 에 by desktop + auto true (by 의 값은 늘리지 않는다)
    let r = &off["recent"][0];
    assert_eq!((r["by"].as_str(), r["auto"].as_bool(), r["mine"].as_bool()), (Some("desktop"), Some(true), Some(false)));
    // 켜져 있으면 읽기 칸 — 세션 ID·요청 글 없음
    let on = img_rpc::list_with(&dir, "pid-a", t + 1000, g.as_ref());
    let a = &on["auto_allow"];
    assert_eq!(a["scope"], "session");
    assert_eq!(a["session"], "디자인 세션");
    assert_eq!(a["paused"], serde_json::Value::Null);
    assert_eq!((a["used_today"].as_u64(), a["cap"].as_u64()), (Some(1), Some(15)));
    assert_eq!(a["left_s"].as_i64(), Some(3599));
    let s = on.to_string();
    assert!(!s.contains(SID) && !s.contains("폰에서 보기"));
    let all = img_rpc::list_with(&dir, "pid-a", t, Some(&grant(true, t)));
    assert!(all["auto_allow"].get("session").is_none());
    assert_eq!(all["auto_allow"]["scope"], "all");
    // 폰 rpc 에는 항상 허용을 바꾸는 메서드가 없다
    assert_eq!(img_rpc::METHODS, ["img_requests", "img_decide"]);
    // 푸시: 자동 처리에는 없고, 멈춤·끝남은 새 종류 — 한 번에 하나면 새 대기 요청이 먼저
    let mut pg = img_rpc::PushGate::default();
    let i0 = std::time::Instant::now();
    assert_eq!(pg.take(&[PUSH_END, PUSH_PAUSE], i0, "d"), Some(PUSH_PAUSE));
    assert_eq!(pg.take(&[img_rpc::PUSH_REMIND, PUSH_END], i0, "d"), Some(PUSH_END));
    assert_eq!(pg.take(&[PUSH_PAUSE, img_rpc::PUSH_NEW], i0, "d"), Some(img_rpc::PUSH_NEW));
}

#[test]
fn status_summarises_recent_auto_jobs_without_full_text() {
    let dir = tmp("status").join("image-jobs");
    let t = now();
    let mut g = Some(grant(false, t));
    one(&dir, &mut g, 1, SID, "첫 줄 요약\n둘째 줄은 요약에 없음", t);
    // 평소 요청(항상 허용 판단 없이 거두기 — 판단 단계에 항상 허용 없음을 넘기면 시작 전 자동 허용을 되돌린다)
    submit(&dir, &req(&id(2), SID, "평소 요청", t + 1)).unwrap();
    image_job::drain(&dir, t + 1, &lookup);
    let s = status_of(g.as_ref(), &all_jobs(&dir), t + 2);
    assert!(s.on && s.paused.is_none() && !s.all);
    assert_eq!((s.session_name.as_str(), s.used_today, s.cap, s.daily_cap, s.per_min, s.burst_n, s.burst_min), ("디자인 세션", 1, Some(15), 30, 3, 8, 5));
    assert_eq!(s.recent.len(), 1, "자동 처리만");
    assert_eq!(s.recent[0].prompt, "첫 줄 요약");
    let off = status_of(None, &all_jobs(&dir), t + 2);
    assert!(!off.on && off.recent.len() == 1, "꺼도 최근 자동 처리는 보인다");
    // 알림 문구: 요청 글 없음
    let j = read_job(&dir, &id(1)).unwrap();
    let (title, body) = auto_text(&j, 1, g.as_ref());
    assert!(title.contains("디자인 세션") && body.contains("1/15") && !title.contains("첫 줄") && !body.contains("첫 줄"));
}

/// 끝에서 끝: MCP 도구(같은 프로세스) → 항상 허용(허용 창 없음) → 가짜 `codex` 스크립트 → 도구 응답에 파일.
/// 같은 때 다른 세션의 요청은 허용 창에 남는다
#[cfg(unix)]
#[test]
fn mcp_tool_to_fake_codex_round_trip_without_a_dialog_only_for_the_allowed_session() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering as O};
    use std::sync::Arc;
    let root = tmp("e2e");
    let dir = root.join("data/image-jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let home = root.join("codex");
    std::fs::create_dir_all(&home).unwrap();
    let log = root.join("log");
    std::fs::create_dir_all(&log).unwrap();
    let bin = root.join("codex-fake");
    let tid = "01a1fake-0000-7000-8000-00000000a070";
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\ncat > '{log}/stdin'\nmkdir -p \"$CODEX_HOME/generated_images/{tid}\"\nprintf '\\211PNG\\r\\n\\032\\n0000' > \"$CODEX_HOME/generated_images/{tid}/exec-1.png\"\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"{tid}\"}}'\n",
            log = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    // 앱의 이미지 스레드 흉내 — 1바퀴: 거두기+판단, 승인된 것 하나 실행
    let app = {
        let (dir, root, stop, bin, home) = (dir.clone(), root.clone(), stop.clone(), bin.clone(), home.clone());
        std::thread::spawn(move || {
            let mut g = Some(grant(false, now()));
            let runner = image_job::CodexRunner { bin: Some(bin), home: Some(home), pre_env: vec![] };
            let roots = image_job::Roots { scratch: root.join("data/llm-scratch"), images: root.join("data/attachments/images") };
            while !stop.load(O::SeqCst) {
                step(&dir, &mut g, now(), &lookup, &mut || Ok(()));
                image_job::run_next(&dir, &now, &runner, &|| Ok(()), &roots);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        })
    };
    let no = AtomicBool::new(false);
    let ctx = crate::mcp::Ctx { dir: dir.clone(), caller: Some((SID.into(), true)), app_alive: true };
    let r = crate::mcp::delegate(&ctx, &serde_json::json!({"prompt": "줄무늬 고양이 — 흰 배경", "out_name": "cat", "wait_sec": 20}), &no);
    let b: serde_json::Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(b["state"], "done", "{b}");
    let rid = b["id"].as_str().unwrap().to_string();
    assert!(b["files"][0].as_str().unwrap().ends_with(&format!("{rid}/cat.png")));
    let j = read_job(&dir, &rid).unwrap();
    assert_eq!(j.decided_by.as_deref(), Some("auto"), "허용 창 없이");
    assert!(std::fs::read_to_string(log.join("stdin")).unwrap().contains("줄무늬 고양이 — 흰 배경"), "요청 글은 표준입력으로");
    // 다른 세션: 항상 허용 범위 밖 — 2초 기다려도 pending(허용 창), 실행되지 않는다
    let other = crate::mcp::Ctx { caller: Some((SID2.into(), true)), ..ctx };
    let r2 = crate::mcp::delegate(&other, &serde_json::json!({"prompt": "다른 세션 그림", "wait_sec": 2}), &no);
    let b2: serde_json::Value = serde_json::from_str(r2["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(b2["state"], "pending");
    stop.store(true, O::SeqCst);
    app.join().unwrap();
    let j2 = read_job(&dir, b2["id"].as_str().unwrap()).unwrap();
    assert_eq!((j2.state.as_str(), j2.decided_by.as_deref()), ("pending", None));
    assert!(j2.auto_note.unwrap().contains("아닌 세션"));
}

// ── 제한 풀기(무기한 · 무제한 · 과속 방지 끄기) — 사용자가 켜기 창에서 고를 때만 ──

fn loose(all: bool, span: &str, unlimited: bool, rate_off: bool) -> EnableReq {
    EnableReq { unlimited, rate_off, ..ask(all, (!all).then_some(SID), span, CAP_DEFAULT, phrase(all)) }
}

/// 대기 요청(판단만 — 파일 없음)
fn pending(n: u32, sid: &str, prompt: &str, t: i64) -> Job {
    Job { id: id(n), session_id: sid.into(), session_name: "디자인 세션".into(), verified: true, prompt: prompt.into(), state: state::PENDING.into(), created_ms: t, ..Job::default() }
}

/// 항상 허용으로 허용된 지난 요청(시작은 안 함 — 하루 실행 상한에 세지 않는다)
fn auto_done(n: u32, at: i64) -> Job {
    Job { decided_by: Some(BY_AUTO.into()), decided_ms: Some(at), state: state::DONE.into(), ..pending(n, SID, "지난 그림", at) }
}

#[test]
fn loose_choices_are_opt_in_combine_freely_and_still_need_the_typed_phrase() {
    let t = now();
    let ok = |r: EnableReq, used: usize| grant_from(&r, t, true, &lookup, used, 1);
    // 칸이 없는 예전 요청 = 기본값 그대로(기간·상한·과속 방지 모두 있음)
    let plain: EnableReq = serde_json::from_value(serde_json::json!({"all": false, "session_id": SID, "span": "1h", "cap": 15, "typed": PHRASE_SESSION})).unwrap();
    assert!(!plain.unlimited && !plain.rate_off);
    let g = ok(plain, 0).unwrap();
    assert_eq!((g.until_ms.is_some(), g.cap, g.rate_off), (true, Some(15), false));
    // 조합: 무기한+상한 · 기간+무제한 · 무기한+무제한 · 기간+과속 방지 끔 · 셋 다
    for (span, unlimited, rate_off) in [(FOREVER, false, false), ("1h", true, false), (FOREVER, true, false), ("today", false, true), ("8h", true, true), (FOREVER, true, true)] {
        let g = ok(loose(false, span, unlimited, rate_off), 0).unwrap();
        assert_eq!(g.span, span);
        assert_eq!(g.until_ms.is_none(), span == FOREVER, "{span}");
        assert_eq!(g.cap, (!unlimited).then_some(CAP_DEFAULT), "{span} {unlimited}");
        assert_eq!(g.rate_off, rate_off);
    }
    // 무제한은 상한 값을 보지 않는다(오늘 이미 많이 썼어도 켜진다) — 상한을 고르면 예전 검사 그대로
    assert!(ok(EnableReq { cap: 0, ..loose(false, "1h", true, false) }, 100).is_ok());
    assert!(ok(EnableReq { cap: 0, ..loose(false, "1h", false, false) }, 0).unwrap_err().contains("무제한 중 하나"));
    assert!(ok(loose(false, FOREVER, false, false), CAP_DEFAULT).unwrap_err().contains("상한"));
    // 확인 문구 · 범위 검사는 풀리지 않는다
    assert!(ok(EnableReq { typed: String::new(), ..loose(false, FOREVER, true, true) }, 0).unwrap_err().contains("확인 문구"));
    assert!(ok(EnableReq { typed: PHRASE_SESSION.into(), ..loose(true, FOREVER, true, true) }, 0).unwrap_err().contains("모든 세션 항상 허용"));
    assert!(ok(EnableReq { session_id: Some(CODEX_SID.into()), ..loose(false, FOREVER, true, true) }, 0).unwrap_err().contains("Codex"));
    assert!(grant_from(&loose(false, FOREVER, true, true), t, false, &lookup, 0, 1).unwrap_err().contains("꺼져"));
    assert!(ok(loose(true, FOREVER, true, true), 0).is_ok());
    assert_eq!(SPANS, ["1h", "8h", "today", "forever"]);
}

#[test]
fn forever_never_ends_with_time_and_unlimited_never_pauses_on_count() {
    let dir = tmp("forever").join("image-jobs");
    let t = now();
    // 무기한: 10년 뒤 바퀴에도 끝나지 않는다(끝 알림·푸시 img_auto_end 없음 · 되돌리기 없음)
    let mut g = Some(grant_from(&loose(false, FOREVER, false, false), t, true, &lookup, 0, next_serial()).unwrap());
    let far = t + 10 * 365 * 24 * 3_600_000;
    let st = step(&dir, &mut g, far, &lookup, &mut || Ok(()));
    assert!(!st.ended && st.revoked.is_empty() && st.paused.is_none());
    assert!(g.as_ref().is_some_and(|x| x.live(far) && !x.expired(far)));
    let mut gg = g.clone().unwrap();
    assert_eq!(judge(&mut gg, &pending(1, SID, "십 년 뒤 그림", far), &[], far, &mut || Ok(())), Verdict::Auto);
    // 기간을 고른 것은 그대로 끝난다(대조)
    let mut h = Some(grant(false, t));
    assert!(step(&dir, &mut h, t + 3_600_000, &lookup, &mut || Ok(())).ended && h.is_none());
    // 무제한: 오늘 자동 처리가 상한(15)의 두 배를 넘어도 상한으로 멈추지 않는다(img_auto_pause 없음).
    // 켜기 전에 처리한 것으로 두어(1분·5분 수에는 세지 않는다) 상한만 본다
    let before: Vec<Job> = (0..40).map(|k| auto_done(100 + k, t - 1)).collect();
    if image_job::local_day(t - 1) == image_job::local_day(t + 1_000) {
        assert_eq!(used_today(&before, t + 1_000), 40);
        let mut un = grant_from(&loose(false, "8h", true, false), t, true, &lookup, 0, 1).unwrap();
        assert_eq!(judge(&mut un, &pending(2, SID, "무제한", t + 1_000), &before, t + 1_000, &mut || Ok(())), Verdict::Auto);
        assert!(un.paused.is_none());
        // 같은 수에 상한을 고른 것은 멈춘다(대조)
        let mut capped = grant_from(&loose(false, "8h", false, false), t, true, &lookup, 0, 1).unwrap();
        assert_eq!(judge(&mut capped, &pending(3, SID, "상한", t + 1_000), &before, t + 1_000, &mut || Ok(())), Verdict::Pause(why::CAP));
    }
    // 무제한이어도 하루 실행 상한(30)은 그대로 — 허용 창으로
    let started: Vec<Job> = (0..image_job::DAILY_CAP as u32).map(|k| Job { started_ms: Some(t), ..pending(200 + k, SID2, "실행 기록", t) }).collect();
    let mut wide = grant_from(&loose(false, FOREVER, true, true), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut wide, &pending(4, SID, "하루 상한 뒤", t), &started, t, &mut || Ok(())), Verdict::Manual("daily"));
}

#[test]
fn rate_off_lifts_minute_and_burst_limits_but_screen_scope_session_and_billing_stay() {
    let t = now();
    // 10초 사이 자동 10회(상한 15 안) — 1분 3회 · 5분 8회를 넘었다
    let jobs: Vec<Job> = (0..10).map(|k| auto_done(1 + k, t + k as i64 * 1_000)).collect();
    let at = t + 20_000;
    let mut off = grant_from(&loose(true, "8h", false, true), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut off, &pending(50, SID, "아이콘", at), &jobs, at, &mut || Ok(())), Verdict::Auto);
    assert!(off.paused.is_none(), "과속 방지를 끄면 멈추지 않는다(img_auto_pause 없음)");
    // 과속 방지가 켜져 있으면 같은 수에서 멈춘다(대조)
    let mut on = grant_from(&loose(true, "8h", false, false), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut on, &pending(51, SID, "아이콘", at), &jobs, at, &mut || Ok(())), Verdict::Pause(why::BURST));
    let mut on2 = grant_from(&loose(true, "8h", false, false), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut on2, &pending(52, SID, "아이콘", at), &jobs[..3], at, &mut || Ok(())), Verdict::Manual("rate"));
    // 기간·상한·과속 방지만 풀면 그대로인 것: 글 검사(개인정보·경로·주소 꼴) · 세션 확인 · 범위 · 과금 게이트(각각 따로 고를 때만 풀린다)
    let mut wide = grant_from(&loose(false, FOREVER, true, true), t, true, &lookup, 0, 1).unwrap();
    for p in ["명함 — hong@example.com", "연락처 010-1234-5678", "/Users/someone/secret/plan.png 처럼", "https://example.com/a.png 참고"] {
        assert_eq!(judge(&mut wide, &pending(60, SID, p, at), &jobs, at, &mut || Ok(())), Verdict::Manual("screen"), "{p}");
    }
    assert_eq!(judge(&mut wide, &Job { verified: false, ..pending(61, SID, "그림", at) }, &jobs, at, &mut || Ok(())), Verdict::Manual("unverified"));
    assert_eq!(judge(&mut wide, &pending(62, SID2, "그림", at), &jobs, at, &mut || Ok(())), Verdict::Manual("scope"));
    assert_eq!(judge(&mut wide, &pending(63, SID, "그림", at), &jobs, at, &mut || Err("API 키".into())), Verdict::Manual("billing"));
    assert_eq!(judge(&mut wide, &pending(64, SID, "그림", at), &jobs, at, &mut || Ok(())), Verdict::Auto);
}

#[test]
fn grant_state_stays_out_of_the_jobs_folder_and_a_fresh_process_without_restore_is_off_and_reverts() {
    let dir = tmp("mem").join("image-jobs");
    let t = now();
    let g = grant_from(&loose(true, FOREVER, true, true), t, true, &lookup, 0, next_serial()).unwrap();
    audit_grant(&dir, "auto_on", Some(&g), "desktop", t);
    install(g);
    let mut cur = snapshot();
    let (j, _) = one(&dir, &mut cur, 1, SID, "메모리 시험 그림", t);
    assert_eq!(j.decided_by.as_deref(), Some("auto"));
    // 요청 폴더에는 켜짐 상태가 없다 — 감사 기록(모드 값) 말고는 무기한·무제한·과속 방지 표시가 없다(저장은 `allow_store` 의 서명 파일 하나)
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name == "audit.jsonl" {
            continue;
        }
        let body = std::fs::read_to_string(e.path()).unwrap_or_default();
        for k in ["forever", "rate_off", "unlimited", "until_ms"] {
            assert!(!body.contains(k), "{name}: {k}");
        }
    }
    // 감사 기록: 모드 값만(무기한 until null · 무제한 cap null · span · rate_off) — 요청 글 없음
    let on = audit_lines(&dir).into_iter().find(|l| l["ev"] == "auto_on").unwrap();
    assert_eq!((on["span"].as_str(), on["until"].is_null(), on["cap"].is_null(), on["rate_off"].as_bool(), on["scope"].as_str()), (Some("forever"), true, true, Some(true), Some("all")));
    assert!(!std::fs::read_to_string(dir.join("audit.jsonl")).unwrap().contains("메모리 시험"));
    // 복원하지 않은 새 실행(시험에서는 새 스레드 — 저장 파일 복원은 allow_store 시험)은 꺼진 채로 시작하고, 시작 전이던 자동 허용을 허용 창으로 돌린다
    let d2 = dir.clone();
    let (fresh_off, reverted) = std::thread::spawn(move || {
        let off = snapshot().is_none() && !active() && mark_of(snapshot().as_ref(), &crate::allow_store::Limits::default()) == 0;
        let mut none = None;
        let st = step(&d2, &mut none, t + 1, &lookup, &mut || Ok(()));
        (off, st.revoked.len())
    })
    .join()
    .unwrap();
    assert!(fresh_off);
    assert_eq!(reverted, 1);
    assert_eq!(read_job(&dir, &id(1)).unwrap().state, "pending");
    assert!(turn_off(&dir, "desktop", t + 2));
}

#[test]
fn phone_view_keeps_old_bytes_for_limited_modes_and_adds_flags_only_for_loose_ones() {
    let t = now();
    let lim = grant(false, t);
    let old = serde_json::json!({
        "scope": "session", "until": crate::time::iso_from_ms(t + 3_600_000), "left_s": 3_600, "paused": null,
        "used_today": 0, "cap": CAP_DEFAULT, "session": "디자인 세션",
    });
    assert_eq!(phone_view(Some(&lim), &[], t).unwrap().to_string(), old.to_string(), "고르지 않으면 예전 바이트 그대로");
    let mut wide = grant_from(&loose(true, FOREVER, true, true), t, true, &lookup, 0, 1).unwrap();
    let v = phone_view(Some(&wide), &[], t).unwrap();
    // 옛 폰: until 은 null(가짜 날짜 없음) · left_s 는 9999시간(0 이면 "0분 남음"으로 꺼진 듯 보인다) · cap 은 하루 실행 상한 — 모두 유한한 정수
    assert!(v["until"].is_null());
    assert_eq!(v["left_s"].as_i64(), Some(FOREVER_LEFT_S));
    const { assert!(FOREVER_LEFT_S > 0 && FOREVER_LEFT_S < 9_000_000_000_000, "폰 Duration(초) 범위 안") };
    assert_eq!(v["cap"].as_u64(), Some(image_job::DAILY_CAP as u64));
    assert_eq!((v["forever"].as_bool(), v["unlimited"].as_bool(), v["rate_off"].as_bool()), (Some(true), Some(true), Some(true)));
    assert!(v.get("session").is_none() && !v.to_string().contains(SID));
    // 하나만 풀면 그 칸만
    let only_rate = grant_from(&loose(false, "1h", false, true), t, true, &lookup, 0, 1).unwrap();
    let r = phone_view(Some(&only_rate), &[], t).unwrap();
    assert!(r.get("forever").is_none() && r.get("unlimited").is_none() && r["rate_off"] == true);
    assert_eq!(r["left_s"].as_i64(), Some(3_600));
    // 무기한이 멈추면(과속) 멈춤 까닭은 예전 값 그대로
    wide.rate_off = false;
    wide.paused = Some(Pause { why: why::BURST, at_ms: t });
    assert_eq!(phone_view(Some(&wide), &[], t).unwrap()["paused"], "burst");
}

#[test]
fn warning_status_and_notices_name_the_loosened_limits() {
    // 기본 경고의 제한 글은 예전과 같은 글자
    assert_eq!(
        warn(false, Some(15), false, false).limits,
        "유효 기간이 지나면 저절로 꺼지고 알립니다(앱을 다시 켜도 남은 기간만큼 이어집니다). 자동 처리는 오늘 15회 · 1분에 3회까지이고, 5분 안에 8회를 넘으려 하면 멈춥니다. \
         세션 확인이 안 된 요청과 개인정보·경로·주소처럼 보이는 글이 든 요청은 허용 창으로 갑니다. \
         켜 둔 상태는 데이터 폴더에 서명해 저장되고, 메인 창 위의 띠와 메뉴 막대의 Conoti AI 에서 언제든 끌 수 있습니다."
    );
    let f = warn(false, Some(15), true, false);
    assert_eq!(f.loose.len(), 2);
    assert!(f.loose[0].contains("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다(앱을 다시 켜도 이어집니다 — 개인정보·경로 꼴 검사, 세션 확인, 하루 실행 상한 30회는 그대로입니다)"), "{}", f.loose[0]);
    assert!(f.loose[1].contains("저절로 꺼지지 않고, 앱을 다시 켜도 켜진 채로 이어집니다") && f.limits.starts_with("무기한") && f.limits.contains("15회"));
    let u = warn(false, None, false, false);
    assert!(u.loose.iter().any(|l| l.starts_with("무제한") && l.contains("하루 실행 상한 30회")));
    assert!(u.limits.contains("횟수 상한은 없고(하루 실행 30회까지)") && u.limits.contains("1분에 3회"));
    let r = warn(false, Some(15), false, true);
    assert_eq!(r.loose, vec!["과속 방지 끄기: 짧은 시간에 요청이 몰려도 멈추지 않습니다. 루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다.".to_string()]);
    assert!(r.limits.contains("과속 방지(1분·5분 안 수)는 꺼집니다") && !r.limits.contains("1분에 3회"));
    let all = warn(true, None, true, true);
    assert_eq!(all.loose.len(), 4);
    assert!(all.strong.is_some() && all.phrase == PHRASE_ALL, "모든 세션 경고·문구는 그대로");
    // 화면 상태: 무기한 until_ms null · 무제한 cap null · rate_off — 꺼져 있으면 예전 값(0 · 기본 상한)
    let t = now();
    let wide = grant_from(&loose(false, FOREVER, true, true), t, true, &lookup, 0, 1).unwrap();
    let s = serde_json::to_value(status_of(Some(&wide), &[], t)).unwrap();
    assert_eq!((s["until_ms"].is_null(), s["cap"].is_null(), s["rate_off"].as_bool(), s["span"].as_str()), (true, true, Some(true), Some("forever")));
    let off = serde_json::to_value(status_of(None, &[], t)).unwrap();
    assert_eq!((off["until_ms"].as_i64(), off["cap"].as_u64(), off["rate_off"].as_bool()), (Some(0), Some(15), Some(false)));
    // 알림 글: 켜기 · 자동 처리(요청 글 없음)
    assert_eq!(mode_text(None, None, true), "무기한([끄기]를 누를 때까지) · 자동 상한 없음 · 과속 방지 꺼짐");
    assert_eq!(mode_text(Some(t + 3_600_000), Some(15), false), format!("{}까지 · 오늘 자동 15회 상한", local_time(t + 3_600_000)));
    let (_, body) = auto_text(&pending(1, SID, "비밀 그림", t), 3, Some(&wide));
    assert!(body.contains("오늘 자동 3/무제한") && !body.contains("비밀 그림"));
    assert_eq!(note(why::CAP, &grant(false, t)), "항상 허용의 오늘 상한(15회)에 닿아 항상 허용을 멈췄습니다 — 직접 확인합니다");
}

// ── 더 푼 선택지(개인정보 검사 끄기 · 확인 안 된 세션 포함) · 제한 풀기(하루·열린 요청 상한 · API 키 과금) · 저장용 값 ──

use crate::allow_store::{self, Feature, Limits};

#[test]
fn each_extra_choice_lifts_only_its_own_check() {
    allow_store::reset();
    let t = now();
    let mut gate = || Ok(());
    let pii = pending(70, SID, "명함 — hong@example.com · 010-1234-5678 · /Users/someone/plan.png", t);
    let unv = Job { verified: false, ..pending(71, SID, "그림", t) };
    let base = || grant_from(&loose(false, "8h", false, false), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut base(), &pii, &[], t, &mut gate), Verdict::Manual("screen"));
    assert_eq!(judge(&mut base(), &unv, &[], t, &mut gate), Verdict::Manual("unverified"));
    // 개인정보 검사 끄기 — 그 검사만
    let mut s = grant_from(&EnableReq { screen_off: true, ..loose(false, "8h", false, false) }, t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut s, &pii, &[], t, &mut gate), Verdict::Auto);
    assert_eq!(judge(&mut s, &unv, &[], t, &mut gate), Verdict::Manual("unverified"));
    // 확인 안 된 세션 포함 — 그 검사만
    let mut u = grant_from(&EnableReq { unverified_in: true, ..loose(false, "8h", false, false) }, t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut u, &unv, &[], t, &mut gate), Verdict::Auto);
    assert_eq!(judge(&mut u, &pii, &[], t, &mut gate), Verdict::Manual("screen"));
    // 둘 다 + 범위·과금 게이트는 그대로
    let mut both = grant_from(&EnableReq { screen_off: true, unverified_in: true, ..loose(false, FOREVER, true, true) }, t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut both, &Job { verified: false, ..pii.clone() }, &[], t, &mut gate), Verdict::Auto);
    assert_eq!(judge(&mut both, &pending(72, SID2, "그림", t), &[], t, &mut gate), Verdict::Manual("scope"));
    assert_eq!(judge(&mut both, &pending(73, SID, "그림", t), &[], t, &mut || Err("API".into())), Verdict::Manual("billing"));
    // 비밀 꼴(API 키·토큰) 거절은 풀지 않는다 — 요청 검사(check_prompt)
    assert!(image_job::check_prompt("키 sk-proj-ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 로 그려").is_err());
}

#[test]
fn limits_lift_daily_and_open_caps_and_the_typed_phrase_stays() {
    allow_store::reset();
    let t = now();
    let started: Vec<Job> = (0..image_job::DAILY_CAP as u32).map(|k| Job { started_ms: Some(t), ..pending(300 + k, SID2, "실행 기록", t) }).collect();
    let mut wide = grant_from(&loose(false, FOREVER, true, true), t, true, &lookup, 0, 1).unwrap();
    assert_eq!(judge(&mut wide, &pending(1, SID, "그림", t), &started, t, &mut || Ok(())), Verdict::Manual("daily"));
    allow_store::set_limits(Feature::Image, Limits { daily_off: true, ..Limits::default() });
    assert_eq!(judge(&mut wide, &pending(2, SID, "그림", t), &started, t, &mut || Ok(())), Verdict::Auto, "하루 실행 상한 없음");
    // 열린 요청 상한(세션당 3) — 기본은 네 번째를 거절, 풀면 받는다
    let dir = tmp("open-off").join("image-jobs");
    for k in 0..4u32 {
        submit(&dir, &req(&id(400 + k), SID, "그림", t + k as i64)).unwrap();
    }
    allow_store::set_limits(Feature::Image, Limits::default());
    let got = image_job::drain(&dir, t + 10, &lookup);
    assert_eq!(got.iter().filter(|j| j.state == "denied").count(), 1);
    allow_store::set_limits(Feature::Image, Limits { open_off: true, ..Limits::default() });
    submit(&dir, &req(&id(410), SID, "그림", t + 20)).unwrap();
    assert_eq!(image_job::drain(&dir, t + 30, &lookup)[0].state, "pending");
    // 제한을 모두 풀어도 켜기는 확인 문구가 있어야 한다(API 키 과금 허용 포함)
    let all = EnableReq { limits: Some(Limits::ALL_OFF), screen_off: true, unverified_in: true, ..loose(true, FOREVER, true, true) };
    assert!(grant_from(&EnableReq { typed: "항상 허용".into(), ..all.clone() }, t, true, &lookup, 0, 1).unwrap_err().contains("확인 문구"));
    assert!(grant_from(&all, t, true, &lookup, 0, 1).is_ok());
    assert!(grant_from(&EnableReq { limits: Some(Limits { depth: 7, ..Limits::default() }), ..all.clone() }, t, true, &lookup, 0, 1).is_err(), "틀린 값");
    allow_store::reset();
}

#[test]
fn rec_roundtrip_and_restore_validation() {
    let t = now();
    let g = grant_from(&EnableReq { screen_off: true, ..loose(false, "today", false, true) }, t, true, &lookup, 0, 1).unwrap();
    let r = rec_of(&g);
    assert_eq!((r.pick.session_id.as_str(), r.pick.span.as_str(), r.pick.cap, r.pick.rate_off, r.pick.screen_off), (SID, "today", Some(CAP_DEFAULT), true, true));
    let back = from_rec(&r, t + 5, true, &lookup, 9).unwrap();
    assert_eq!((back.serial, back.session_name.as_str(), back.until_ms, back.count_from_ms), (9, "디자인 세션", g.until_ms, t + 5));
    assert_eq!(Grant { serial: g.serial, count_from_ms: g.count_from_ms, ..back }, g, "다른 값은 그대로");
    // 저장 값 검사 — 꼴이 틀리면 복원하지 않는다
    let bad = |f: &dyn Fn(&mut allow_store::Rec)| {
        let mut x = r.clone();
        f(&mut x);
        from_rec(&x, t, true, &lookup, 1).unwrap_err()
    };
    assert_eq!(bad(&|x| x.pick.span = "24h".into()), "form");
    assert_eq!(bad(&|x| x.pick.cap = Some(7)), "form");
    assert_eq!(bad(&|x| x.until_ms = None), "form", "무기한이 아닌데 끝 시각 없음");
    assert_eq!(bad(&|x| x.pick.session_id = "../x".into()), "form");
    assert_eq!(bad(&|x| x.pick.session_id = CODEX_SID.into()), "form");
    assert_eq!(bad(&|x| x.paused = Some("loop".into())), "form");
    assert_eq!(from_rec(&r, t, false, &lookup, 1).unwrap_err(), "off");
    assert_eq!(from_rec(&r, g.until_ms.unwrap() + 1, true, &lookup, 1).unwrap_err(), "expired");
    // 세션이 DB 에 없으면 짧은 이름으로(기간 · 범위는 그대로)
    let mut gone = r.clone();
    gone.pick.session_id = "sess-gone-000001".into();
    assert_eq!(from_rec(&gone, t, true, &lookup, 1).unwrap().session_name, "세션 sess-g");
}

#[test]
fn warnings_status_and_phone_flags_for_every_extra_choice() {
    allow_store::reset();
    let t = now();
    // 개인정보 검사 끄기: 외부 서비스로 나갈 수 있다는 사실 + 폰↔PC 암호화와 다른 경로
    let w = warning(false, Some(15), &Loose { screen_off: true, ..Loose::default() });
    assert_eq!(w.loose.len(), 1);
    assert!(w.loose[0].contains("비밀번호·카드번호") && w.loose[0].contains("ChatGPT(Codex)") && w.loose[0].contains("폰↔PC 사이의 암호화와는 다른 경로"), "{}", w.loose[0]);
    assert!(!w.limits.contains("개인정보·경로·주소처럼 보이는 글이 든 요청") && w.limits.contains("세션 확인이 안 된 요청은 허용 창"));
    // 모두 풀기: 줄마다 하나 · 남은 통제 없음 · 루프 경고는 그대로
    let all = Loose { forever: true, unlimited: true, rate_off: true, screen_off: true, unverified_in: true, limits: Limits::ALL_OFF, ..Loose::default() };
    let wa = warning(true, None, &all);
    let joined = wa.loose.join("\n");
    for must in ["다른 통제도 모두 풀었습니다", "무기한:", "무제한:", "과속 방지 끄기", "개인정보 검사 끄기", "확인 안 된 세션 포함", "하루 실행 상한 없음", "열린 요청 상한 없음", "API 키 과금 허용", "키 값을 읽거나 기록하지 않습니다"] {
        assert!(joined.contains(must), "{must}");
    }
    assert!(!joined.contains("위임 깊이"), "이미지에는 깊이가 없다");
    assert!(wa.lines[0].contains("API 요금") && wa.limits.contains("하루 실행 상한도 없고") && !wa.limits.contains("허용 창으로 갑니다"));
    assert_eq!(phrase(true), wa.phrase, "확인 문구는 그대로");
    // 화면 상태: 제한 풀기는 꺼져 있어도 보인다 · 고른 값
    allow_store::set_limits(Feature::Image, Limits { daily_off: true, api_key: true, ..Limits::default() });
    allow_store::set_last(Feature::Image, allow_store::loosest_pick(false));
    let off = serde_json::to_value(status_of(None, &[], t)).unwrap();
    assert_eq!((off["limits"]["daily_off"].as_bool(), off["limits"]["api_key"].as_bool(), off["limits"]["depth"].as_u64()), (Some(true), Some(true), Some(1)));
    assert_eq!(off["loose"].as_array().unwrap().len(), 2, "켜져 있지 않아도 제한 풀기 경고는 보인다");
    assert_eq!(off["last"]["span"], "forever");
    assert_eq!((off["open_per_session"].as_u64(), off["open_total"].as_u64()), (Some(3), Some(10)));
    assert!(off["persist"]["ok"].as_bool().unwrap());
    // 폰: 고른 칸만(옛 폰은 모르는 칸을 무시 — 숫자 칸은 그대로 유한한 정수)
    let g = grant_from(&EnableReq { screen_off: true, unverified_in: true, ..loose(true, FOREVER, true, true) }, t, true, &lookup, 0, 1).unwrap();
    let v = phone_view(Some(&g), &[], t).unwrap();
    for k in ["forever", "unlimited", "rate_off", "screen_off", "unverified_in", "daily_off", "api_key"] {
        assert_eq!(v[k], true, "{k}");
    }
    for k in ["open_off", "write_in", "codex_in", "depth"] {
        assert!(v.get(k).is_none(), "{k}");
    }
    assert!(v["cap"].is_u64() && v["left_s"].is_i64() && v["used_today"].is_u64());
    allow_store::reset();
    let plain = grant(false, t);
    assert!(phone_view(Some(&plain), &[], t).unwrap().as_object().unwrap().keys().all(|k| ["scope", "until", "left_s", "paused", "used_today", "cap", "session"].contains(&k.as_str())), "고르지 않으면 예전 칸만");
    // 알림 이름
    assert_eq!(loose_names(&all, false), vec!["개인정보 검사 꺼짐", "확인 안 된 세션 포함", "하루 상한 없음", "열린 요청 상한 없음", "API 키 과금 허용"]);
    // 트레이 비트: 모두 풀었을 때만 "제한 없음"
    assert!(all_loose(&grant_from(&EnableReq { screen_off: true, unverified_in: true, ..loose(true, FOREVER, true, true) }, t, true, &lookup, 0, 1).unwrap(), &Limits::ALL_OFF));
    assert!(!all_loose(&g, &Limits::default()));
    let m = mark_of(Some(&g), &Limits::ALL_OFF);
    assert_eq!(allow_store::mark_text(m).as_deref(), Some("켜짐 · 무기한 · 제한 없음"));
}
