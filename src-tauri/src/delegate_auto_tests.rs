//! 작업 항상 허용 — 켜기 검사(문구·기간·상한·범위) · 판단 순서(대상 아님·개인정보·상한·속도·게이트) · 되돌리기 · 메모리 상태.

use super::*;
use crate::delegate_job::{set_flag_in, submit, Attach, Req, ON_CLAUDE, ON_CODEX};

const SID: &str = "sess-dauto-00001";
const SID2: &str = "sess-dauto-00002";
const OWNER: &str = "00112233445566ff";

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-dauto-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn known(_: &str) -> Option<SessionInfo> {
    Some(SessionInfo { name: "작업 세션".into(), codex: false })
}

fn en(all: bool, span: &str, cap: usize, files: bool, typed: &str) -> EnableReq {
    EnableReq { all, session_id: (!all).then(|| SID.to_string()), span: span.into(), cap, files, typed: typed.into(), ..EnableReq::default() }
}

/// 경고(기간·과속 방지만 고름 — 나머지는 기본)
fn warn(all: bool, cap: Option<usize>, files: bool, forever: bool, rate_off: bool) -> Warning {
    warning(all, cap, files, &Loose { forever, rate_off, ..Loose::default() })
}

fn grant(all: bool, files: bool, t: i64) -> Grant {
    grant_from(&en(all, "1h", 5, files, phrase(all)), t, true, &known, 0, 1).unwrap()
}

fn job(id: &str, scope: &str, from: &str, t: i64) -> Job {
    Job {
        id: id.into(),
        from: from.into(),
        to: if from == "claude" { "codex" } else { "claude" }.into(),
        session_id: if from == "claude" { SID.into() } else { String::new() },
        verified: from == "claude",
        scope: scope.into(),
        kind: "summary".into(),
        task: "요약".into(),
        state: "pending".into(),
        created_ms: t,
        ..Job::default()
    }
}

fn ok(_: Agent) -> Result<(), String> {
    Ok(())
}

#[test]
fn enable_checks_phrase_span_cap_scope_and_feature() {
    let t = now();
    let g = grant(false, false, t);
    assert_eq!((g.all, g.session_id.as_str(), g.session_name.as_str(), g.span, g.cap, g.files), (false, SID, "작업 세션", "1h", Some(5), false));
    assert_eq!((g.until_ms, g.rate_off), (Some(t + 60 * 60_000), false));
    assert!(grant_from(&en(false, "1h", 5, false, "항상 허용"), t, true, &known, 0, 1).unwrap_err().contains("작업 항상 허용"), "이미지 문구로는 안 켜진다");
    assert!(grant_from(&en(true, "1h", 5, false, PHRASE_SESSION), t, true, &known, 0, 1).is_err(), "모든 세션은 더 긴 문구");
    assert!(grant_from(&en(true, "1h", 5, false, PHRASE_ALL), t, true, &known, 0, 1).is_ok());
    assert!(grant_from(&en(false, "today", 5, false, PHRASE_SESSION), t, true, &known, 0, 1).is_err(), "하루 단위는 없다");
    assert!(grant_from(&en(false, "8h", 30, false, PHRASE_SESSION), t, true, &known, 0, 1).is_err(), "상한은 3·5·10");
    assert!(grant_from(&en(false, "8h", 5, false, PHRASE_SESSION), t, false, &known, 0, 1).unwrap_err().contains("꺼져"));
    assert!(grant_from(&en(false, "8h", 5, false, PHRASE_SESSION), t, true, &known, 5, 1).is_err(), "오늘 이미 상한");
    let codex_sess = |_: &str| Some(SessionInfo { name: "c".into(), codex: true });
    assert!(grant_from(&en(false, "8h", 5, false, PHRASE_SESSION), t, true, &codex_sess, 0, 1).unwrap_err().contains("Codex"));
}

#[test]
fn judge_never_auto_allows_write_codex_unverified_pii_or_unselected_files() {
    let t = now();
    let mut g = grant(true, false, t);
    let jobs = Vec::new();
    let mut gate = ok;
    assert_eq!(judge(&mut g, &job("0000000000000001", "text", "claude", t), &jobs, t, &mut gate), Verdict::Auto);
    assert_eq!(judge(&mut g, &job("0000000000000002", "write", "claude", t), &jobs, t, &mut gate), Verdict::Manual("write"));
    assert_eq!(judge(&mut g, &job("0000000000000003", "text", "codex", t), &jobs, t, &mut gate), Verdict::Manual("from"));
    assert_eq!(judge(&mut g, &job("0000000000000004", "files", "claude", t), &jobs, t, &mut gate), Verdict::Manual("files"), "글만으로 켰다");
    let mut gf = grant(true, true, t);
    assert_eq!(judge(&mut gf, &job("0000000000000005", "files", "claude", t), &jobs, t, &mut gate), Verdict::Auto, "파일 첨부까지 켰다");
    assert_eq!(judge(&mut g, &Job { verified: false, ..job("0000000000000006", "text", "claude", t) }, &jobs, t, &mut gate), Verdict::Manual("unverified"));
    assert_eq!(judge(&mut g, &Job { pii: Some("작업 글(email)".into()), ..job("0000000000000007", "text", "claude", t) }, &jobs, t, &mut gate), Verdict::Manual("screen"));
    let mut gs = grant(false, false, t);
    assert_eq!(judge(&mut gs, &Job { session_id: SID2.into(), ..job("0000000000000008", "text", "claude", t) }, &jobs, t, &mut gate), Verdict::Manual("scope"));
    let mut bad = |_: Agent| Err("API".to_string());
    assert_eq!(judge(&mut g, &job("0000000000000009", "text", "claude", t), &jobs, t, &mut bad), Verdict::Manual("billing"));
    assert_eq!(judge(&mut g, &job("000000000000000a", "text", "claude", t), &jobs, t + 61 * 60_000, &mut gate), Verdict::Manual("expired"));
}

#[test]
fn judge_rate_burst_cap_and_daily_limits() {
    let t = now();
    let auto = |id: &str, at: i64| Job { decided_by: Some(BY_AUTO.into()), decided_ms: Some(at), state: "done".into(), ..job(id, "text", "claude", at) };
    let mut gate = ok;
    // 1분 2회 → 그 요청은 허용 창
    let mut g = grant(true, false, t - 20 * 60_000);
    let jobs = vec![auto("0000000000000101", t - 10_000), auto("0000000000000102", t - 5_000)];
    assert_eq!(judge(&mut g, &job("0000000000000103", "text", "claude", t), &jobs, t, &mut gate), Verdict::Manual("rate"));
    assert!(g.paused.is_none());
    // 10분 5회 → 멈춤
    let jobs: Vec<Job> = (0..BURST_N).map(|i| auto(&format!("00000000000002{i:02x}"), t - 9 * 60_000 + i as i64 * 70_000)).collect();
    let mut g = grant(true, false, t - 20 * 60_000);
    g.cap = Some(10);
    assert_eq!(judge(&mut g, &job("0000000000000210", "text", "claude", t), &jobs, t, &mut gate), Verdict::Pause(why::BURST));
    assert_eq!(judge(&mut g, &job("0000000000000211", "text", "claude", t), &jobs, t, &mut gate), Verdict::Manual("paused"));
    // 오늘 자동 상한 → 멈춤
    let mut g = grant(true, false, t);
    g.cap = Some(3);
    let jobs: Vec<Job> = (0..3).map(|i| auto(&format!("00000000000003{i:02x}"), t - 3 * 60 * 60_000 + i as i64)).collect();
    if crate::image_job::local_day(t - 3 * 60 * 60_000) == crate::image_job::local_day(t) {
        assert_eq!(judge(&mut g, &job("0000000000000310", "text", "claude", t), &jobs, t, &mut gate), Verdict::Pause(why::CAP));
    }
    // 하루 실행 상한(두 방향 합)
    let mut g = grant(true, false, t);
    let jobs: Vec<Job> = (0..crate::delegate_job::DAILY_CAP).map(|i| Job { started_ms: Some(t), ..job(&format!("00000000000004{i:02x}"), "text", "codex", t) }).collect();
    assert_eq!(judge(&mut g, &job("0000000000000410", "text", "claude", t), &jobs, t, &mut gate), Verdict::Manual("daily"));
}

#[test]
fn step_auto_approves_then_revokes_when_turned_off() {
    let dir = tmp("step");
    set_flag_in(&dir, ON_CLAUDE, true).unwrap();
    set_flag_in(&dir, ON_CODEX, true).unwrap();
    let t = now();
    let base = |id: &str, from: &str| Req {
        v: 1,
        id: id.into(),
        from: from.into(),
        session_id: if from == "claude" { SID.into() } else { String::new() },
        verified: from == "claude",
        folder: "p".into(),
        kind: "summary".into(),
        scope: "text".into(),
        task: "요약해 줘".into(),
        effort: "low".into(),
        limit_min: 3,
        owner: OWNER.into(),
        at: t,
        ..Req::default()
    };
    submit(&dir, &base("0000000000000501", "claude")).unwrap();
    submit(&dir, &base("0000000000000502", "codex")).unwrap();
    submit(&dir, &Req { scope: "files".into(), files: vec![Attach { path: "a.md".into(), bytes: 1, sha256: crate::relay::hex(&<sha2::Sha256 as sha2::Digest>::digest(b"x")), text: "x".into() }], ..base("0000000000000503", "claude") }).unwrap();
    let mut g = Some(grant(true, false, t));
    let flags = crate::delegate_job::flags_in(&dir);
    let mut gate = ok;
    let s = step(&dir, &mut g, t, &flags, &known, &|_, _| None, &mut gate);
    assert_eq!(s.new.len(), 3);
    assert_eq!(s.auto.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(), vec!["0000000000000501"]);
    let codex = crate::delegate_job::read_job(&dir, "0000000000000502").unwrap();
    assert_eq!(codex.state, "pending");
    assert!(codex.auto_note.unwrap().contains("Codex 가 낸 요청"));
    assert!(crate::delegate_job::read_job(&dir, "0000000000000503").unwrap().auto_note.unwrap().contains("글만"));
    // 끄기 — 시작 전이던 자동 허용을 허용 창으로
    install(g.clone().unwrap());
    assert!(active());
    assert!(turn_off(&dir, "desktop", t + 1));
    assert!(!active() && snapshot().is_none());
    let back = crate::delegate_job::read_job(&dir, "0000000000000501").unwrap();
    assert_eq!((back.state.as_str(), back.decided_by.as_deref()), ("pending", None));
    assert_eq!(back.auto_note.as_deref(), Some(NOTE_REVOKED));
    // 기간이 지나면 끈다
    let mut g2 = Some(grant(true, false, t - 2 * 60 * 60_000));
    let s2 = step(&dir, &mut g2, t, &flags, &known, &|_, _| None, &mut gate);
    assert!(s2.ended && g2.is_none());
    let audit = std::fs::read_to_string(dir.join("audit.jsonl")).unwrap();
    assert!(audit.contains("\"ev\":\"auto_off\"") && audit.contains("\"ev\":\"auto\"") && !audit.contains("요약해 줘"));
}

#[test]
fn commit_drops_a_stale_round_and_warning_is_stronger_than_images() {
    let t = now();
    let a = grant(true, false, t);
    install(a.clone());
    let before = snapshot();
    let mut b = grant(false, false, t);
    b.serial = 99;
    install(b);
    assert!(!commit(&before, None), "그사이 새로 켰으면 이 바퀴 결과를 버린다");
    assert_eq!(snapshot().unwrap().serial, 99);
    turn_off(&tmp("commit"), "t", t);
    let w = warn(true, Some(5), true, false, false);
    assert!(w.loose.is_empty());
    assert_eq!(w.phrase, PHRASE_ALL);
    assert_eq!(w.strong.len(), 3, "작업 위임 일반 · 모든 세션 · 파일 첨부");
    assert!(w.strong[0].contains("이미지보다 위험"));
    assert!(w.lines.iter().any(|l| l.contains("쓰기 범위") && l.contains("늘 허용 창")));
    assert_eq!(warn(false, Some(5), false, false, false).strong.len(), 1);
    let st = status_of(None, &[], t);
    assert!(!st.on && st.caps == CAPS && st.spans == SPANS);
    assert!(phone_view(None, &[], t).is_none(), "꺼져 있으면 폰 칸을 싣지 않는다");
    let pv = phone_view(Some(&grant(false, true, t)), &[], t).unwrap();
    assert_eq!((pv["scope"].as_str(), pv["files"].as_bool()), (Some("session"), Some(true)));
    assert!(pv.get("session_id").is_none());
}

// ── 제한 풀기(무기한 · 무제한 · 과속 방지 끄기) ──

fn loose(all: bool, span: &str, unlimited: bool, rate_off: bool) -> EnableReq {
    EnableReq { unlimited, rate_off, ..en(all, span, CAP_DEFAULT, false, phrase(all)) }
}

#[test]
fn loose_choices_combine_and_lift_only_time_count_and_rate() {
    let t = now();
    let ok = |r: EnableReq, used: usize| grant_from(&r, t, true, &known, used, 1);
    let plain: EnableReq = serde_json::from_value(serde_json::json!({"all": true, "span": "1h", "cap": 5, "typed": PHRASE_ALL})).unwrap();
    assert!(!plain.unlimited && !plain.rate_off, "칸이 없으면 예전 그대로");
    for (span, unlimited, rate_off) in [(FOREVER, false, false), ("8h", true, false), (FOREVER, true, false), ("1h", false, true), (FOREVER, true, true)] {
        let g = ok(loose(false, span, unlimited, rate_off), 0).unwrap();
        assert_eq!((g.span, g.until_ms.is_none(), g.cap.is_none(), g.rate_off), (span, span == FOREVER, unlimited, rate_off));
    }
    assert!(ok(loose(false, "today", false, false), 0).unwrap_err().contains("무기한 중 하나"), "하루 단위는 여전히 없다");
    assert!(ok(EnableReq { cap: 30, ..loose(false, "1h", true, false) }, 50).is_ok(), "무제한은 상한 값을 보지 않는다");
    assert!(ok(EnableReq { typed: "작업 항상 허용함".into(), ..loose(false, FOREVER, true, true) }, 0).unwrap_err().contains("확인 문구"));
    // 판단: 무기한은 시간으로 끝나지 않고 · 무제한은 상한으로 · 과속 방지 끔은 1분·10분 수로 멈추지 않는다
    let mut wide = ok(loose(true, FOREVER, true, true), 0).unwrap();
    let far = t + 10 * 365 * 24 * 3_600_000;
    let auto = |id: &str, at: i64| Job { decided_by: Some(BY_AUTO.into()), decided_ms: Some(at), state: "done".into(), ..job(id, "text", "claude", at) };
    let burst: Vec<Job> = (0..12).map(|i| auto(&format!("00000000000006{i:02x}"), t + i as i64 * 1_000)).collect();
    let mut gate = ok_gate;
    assert_eq!(judge(&mut wide, &job("0000000000000701", "text", "claude", far), &[], far, &mut gate), Verdict::Auto);
    assert_eq!(judge(&mut wide, &job("0000000000000702", "text", "claude", t + 20_000), &burst, t + 20_000, &mut gate), Verdict::Auto);
    assert!(wide.paused.is_none());
    let mut sure = grant(true, false, t);
    assert_eq!(judge(&mut sure, &job("0000000000000703", "text", "claude", t + 20_000), &burst, t + 20_000, &mut gate), Verdict::Pause(why::CAP), "대조: 상한 5");
    // 기간·상한·과속 방지만 풀면 그대로인 것(각각 따로 고를 때만 풀린다): 쓰기 범위 · Codex 요청 · 미확인 세션 · 개인정보 꼴 · 글만으로 켠 파일 첨부 · 하루 실행 상한 · 과금 게이트
    assert_eq!(judge(&mut wide, &job("0000000000000704", "write", "claude", t), &[], t, &mut gate), Verdict::Manual("write"));
    assert_eq!(judge(&mut wide, &job("0000000000000705", "text", "codex", t), &[], t, &mut gate), Verdict::Manual("from"));
    assert_eq!(judge(&mut wide, &Job { verified: false, ..job("0000000000000706", "text", "claude", t) }, &[], t, &mut gate), Verdict::Manual("unverified"));
    assert_eq!(judge(&mut wide, &Job { pii: Some("작업 글(email)".into()), ..job("0000000000000707", "text", "claude", t) }, &[], t, &mut gate), Verdict::Manual("screen"));
    assert_eq!(judge(&mut wide, &job("0000000000000708", "files", "claude", t), &[], t, &mut gate), Verdict::Manual("files"));
    let daily: Vec<Job> = (0..crate::delegate_job::DAILY_CAP).map(|i| Job { started_ms: Some(t), ..job(&format!("00000000000008{i:02x}"), "text", "codex", t) }).collect();
    assert_eq!(judge(&mut wide, &job("0000000000000709", "text", "claude", t), &daily, t, &mut gate), Verdict::Manual("daily"));
    let mut bad = |_: Agent| Err("API".to_string());
    assert_eq!(judge(&mut wide, &job("000000000000070a", "text", "claude", t), &[], t, &mut bad), Verdict::Manual("billing"));
    // step: 무기한은 10년 뒤에도 끝나지 않는다
    let dir = tmp("forever");
    let flags = crate::delegate_job::flags_in(&dir);
    let mut g = Some(wide.clone());
    let s = step(&dir, &mut g, far, &flags, &known, &|_, _| None, &mut gate);
    assert!(!s.ended && g.is_some());
}

fn ok_gate(_: Agent) -> Result<(), String> {
    Ok(())
}

#[test]
fn loose_warning_status_phone_and_audit_carry_only_mode_values() {
    let t = now();
    let base = warn(false, Some(5), false, false, false);
    assert_eq!(
        base.limits,
        "유효 기간이 지나면 저절로 꺼지고 알립니다(앱을 다시 켜도 남은 기간만큼 이어집니다). 자동 처리는 오늘 5회 · 1분에 2회까지이고, 10분 안에 5회를 넘으려 하면 멈춥니다. 켜 둔 상태는 데이터 폴더에 서명해 저장되고, 설정 › 작업 위임·메인 창 위 띠·메뉴 막대에서 언제든 끌 수 있습니다.",
        "기본 경고 — 저장된다는 것을 적는다"
    );
    let w = warn(false, None, false, true, true);
    assert_eq!(w.loose.len(), 4);
    assert!(w.loose[0].contains("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다") && w.loose[0].contains("하루 실행 상한 20회"), "{}", w.loose[0]);
    assert!(w.loose.iter().any(|l| l.contains("루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다")));
    assert!(w.strong[0].contains("이미지보다 위험"), "작업 위임의 강한 경고는 그대로");
    assert!(w.limits.starts_with("무기한") && w.limits.contains("하루 실행 20회까지") && w.limits.contains("과속 방지(1분·10분 안 수)는 꺼집니다"));
    let g = grant_from(&loose(false, FOREVER, true, true), t, true, &known, 0, 1).unwrap();
    let st = serde_json::to_value(status_of(Some(&g), &[], t)).unwrap();
    assert_eq!((st["until_ms"].is_null(), st["cap"].is_null(), st["rate_off"].as_bool()), (true, true, Some(true)));
    assert_eq!(st["spans"], serde_json::json!(["1h", "8h", "forever"]));
    // 폰: 고르지 않으면 예전 바이트 · 풀면 가산 칸
    let lim = grant(false, true, t);
    let old = serde_json::json!({"scope": "session", "files": true, "until": crate::time::iso_from_ms(t + 3_600_000), "left_s": 3_600, "paused": null, "used_today": 0, "cap": 5, "session": "작업 세션"});
    assert_eq!(phone_view(Some(&lim), &[], t).unwrap().to_string(), old.to_string());
    let pv = phone_view(Some(&g), &[], t).unwrap();
    assert!(pv["until"].is_null());
    assert_eq!((pv["left_s"].as_i64(), pv["cap"].as_u64()), (Some(FOREVER_LEFT_S), Some(crate::delegate_job::DAILY_CAP as u64)));
    assert_eq!((pv["forever"].as_bool(), pv["unlimited"].as_bool(), pv["rate_off"].as_bool()), (Some(true), Some(true), Some(true)));
    // 감사 기록: 모드 값만
    let dir = tmp("loose-audit");
    audit_grant(&dir, "auto_on", Some(&g), "desktop", t);
    let line: serde_json::Value = serde_json::from_str(std::fs::read_to_string(dir.join("audit.jsonl")).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!((line["span"].as_str(), line["until"].is_null(), line["cap"].is_null(), line["rate_off"].as_bool()), (Some("forever"), true, true, Some(true)));
    let (_, body) = auto_text(&job("0000000000000901", "text", "claude", t), 7, Some(&g));
    assert!(body.contains("오늘 자동 7/무제한"));
}

// ── 더 푼 선택지(쓰기 범위 · Codex 요청 · 확인 안 된 세션 · 개인정보 검사) · 저장용 값 ──

use crate::allow_store::{self, Feature, Limits};

#[test]
fn write_codex_unverified_and_screen_choices_each_lift_one_rule() {
    allow_store::reset();
    let t = now();
    let mut gate_seen: Vec<Agent> = Vec::new();
    let base = EnableReq { ..en(true, "8h", 5, false, PHRASE_ALL) };
    let g = |r: EnableReq| grant_from(&r, t, true, &known, 0, 1).unwrap();
    let write = job("0000000000000a01", "write", "claude", t);
    let from_codex = job("0000000000000a02", "text", "codex", t);
    let unv = Job { verified: false, ..job("0000000000000a03", "text", "claude", t) };
    let pii = Job { pii: Some("작업 글(card)".into()), ..job("0000000000000a04", "text", "claude", t) };
    let j = |gr: &mut Grant, x: &Job, seen: &mut Vec<Agent>| {
        judge(gr, x, &[], t, &mut |a| {
            seen.push(a);
            Ok(())
        })
    };
    // 기본: 모두 허용 창
    let mut b = g(base.clone());
    for (x, code) in [(&write, "write"), (&from_codex, "from"), (&unv, "unverified"), (&pii, "screen")] {
        assert_eq!(j(&mut b, x, &mut gate_seen), Verdict::Manual(code));
    }
    // 하나씩
    assert_eq!(j(&mut g(EnableReq { write_in: true, ..base.clone() }), &write, &mut gate_seen), Verdict::Auto);
    assert_eq!(j(&mut g(EnableReq { write_in: true, ..base.clone() }), &from_codex, &mut gate_seen), Verdict::Manual("from"));
    gate_seen.clear();
    assert_eq!(j(&mut g(EnableReq { codex_in: true, ..base.clone() }), &from_codex, &mut gate_seen), Verdict::Auto, "Codex 요청 포함(미확인이어도)");
    assert_eq!(gate_seen, vec![Agent::Claude], "Codex → Claude 는 Claude 쪽 과금 게이트를 본다");
    assert_eq!(j(&mut g(EnableReq { codex_in: true, ..base.clone() }), &unv, &mut gate_seen), Verdict::Manual("unverified"), "Claude 미확인은 따로");
    assert_eq!(j(&mut g(EnableReq { unverified_in: true, ..base.clone() }), &unv, &mut gate_seen), Verdict::Auto);
    assert_eq!(j(&mut g(EnableReq { screen_off: true, ..base.clone() }), &pii, &mut gate_seen), Verdict::Auto);
    // Codex 요청 포함은 세션 하나 범위와 맞지 않는다(Codex 요청에는 세션 ID 가 없다)
    let mut one = grant_from(&EnableReq { codex_in: true, ..en(false, "8h", 5, false, PHRASE_SESSION) }, t, true, &known, 0, 1).unwrap();
    assert_eq!(j(&mut one, &from_codex, &mut gate_seen), Verdict::Manual("from"), "세션 하나 범위에서는 Codex 요청 포함이 쓰이지 않는다");
    // 쓰기 범위 + 파일: 파일 첨부 없이 켠 것은 files 범위를 막는다(쓰기 포함과 별개)
    assert_eq!(j(&mut g(EnableReq { write_in: true, ..base.clone() }), &job("0000000000000a05", "files", "claude", t), &mut gate_seen), Verdict::Manual("files"));
    // 하루 실행 상한 없음(제한 풀기)
    let daily: Vec<Job> = (0..crate::delegate_job::DAILY_CAP).map(|i| Job { started_ms: Some(t), ..job(&format!("0000000000000b{i:02x}"), "text", "codex", t) }).collect();
    assert_eq!(judge(&mut g(base.clone()), &job("0000000000000a06", "text", "claude", t), &daily, t, &mut ok), Verdict::Manual("daily"));
    allow_store::set_limits(Feature::Task, Limits { daily_off: true, ..Limits::default() });
    assert_eq!(judge(&mut g(base.clone()), &job("0000000000000a07", "text", "claude", t), &daily, t, &mut ok), Verdict::Auto);
    // 켜기: Codex 요청 포함이면 Codex → Claude 만 켜져 있어도(모든 세션) — 화면 명령이 넘기는 값으로
    assert!(grant_from(&EnableReq { codex_in: true, ..base.clone() }, t, false, &known, 0, 1).is_err());
    allow_store::reset();
}

#[test]
fn task_rec_roundtrip_warning_and_phone_flags() {
    allow_store::reset();
    let t = now();
    let r = EnableReq { write_in: true, codex_in: true, unverified_in: true, screen_off: true, ..loose(true, FOREVER, true, true) };
    let g = grant_from(&EnableReq { files: true, ..r }, t, true, &known, 0, 1).unwrap();
    let rec = rec_of(&g);
    let back = from_rec(&rec, t + 1, true, &known, 3).unwrap();
    assert_eq!(Grant { serial: g.serial, count_from_ms: g.count_from_ms, ..back }, g);
    assert_eq!(from_rec(&rec, t, false, &known, 1).unwrap_err(), "off");
    // 경고: 고른 것마다 · 깊이 무제한이면 루프 경고 · 남은 대상 아님 줄이 없다
    let all = Loose { forever: true, unlimited: true, rate_off: true, screen_off: true, unverified_in: true, write_in: true, codex_in: true, limits: Limits::ALL_OFF };
    let w = warning(true, None, true, &all);
    let joined = w.loose.join("\n");
    for must in ["쓰기 범위 포함", "Codex 요청 포함", "확인 안 된 세션 포함", "개인정보 검사 끄기", "ChatGPT(Codex)·Claude", "폰↔PC", "API 키 과금 허용", "Codex·Claude Code", "위임 깊이 무제한: 두 AI 가 서로 끝없이 위임하는 루프를 막는 장치가 없습니다", "안전 모드 대신"] {
        assert!(joined.contains(must), "{must}");
    }
    assert!(!w.lines.iter().any(|l| l.contains("늘 허용 창")), "모두 포함하면 '늘 허용 창' 줄이 없다");
    let two = warning(false, Some(5), false, &Loose { limits: Limits { depth: 2, ..Limits::default() }, ..Loose::default() });
    assert_eq!(two.loose.len(), 1);
    assert!(two.loose[0].starts_with("위임 깊이 2단계") && !two.loose[0].contains("루프를 막는 장치가 없습니다"));
    // 화면 상태 · 폰 칸
    allow_store::set_limits(Feature::Task, Limits { depth: 0, open_off: true, ..Limits::default() });
    let st = serde_json::to_value(status_of(Some(&g), &[], t)).unwrap();
    assert_eq!((st["write_in"].as_bool(), st["codex_in"].as_bool(), st["limits"]["depth"].as_u64()), (Some(true), Some(true), Some(0)));
    assert_eq!(st["depths"], serde_json::json!([1, 2, 3, 0]));
    let v = phone_view(Some(&g), &[], t).unwrap();
    for k in ["forever", "unlimited", "rate_off", "screen_off", "unverified_in", "write_in", "codex_in", "open_off"] {
        assert_eq!(v[k], true, "{k}");
    }
    assert_eq!(v["depth"], 0, "깊이 무제한 = 0(1 이 아닐 때만 싣는다)");
    assert!(v.get("api_key").is_none() && v.get("daily_off").is_none());
    allow_store::set_limits(Feature::Task, Limits::default());
    let plain = grant(true, false, t);
    assert!(phone_view(Some(&plain), &[], t).unwrap().get("depth").is_none());
    assert_eq!(crate::image_auto::loose_names(&loose_of(Some(&g), Limits::ALL_OFF), true).last().map(String::as_str), Some("위임 깊이 무제한"));
    allow_store::reset();
}
