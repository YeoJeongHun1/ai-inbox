//! 구독 사용량 읽기 — 상태줄 입력 해석·기록 합치기 · `/usage` 스냅샷 · Codex `token_count` 해석 · 기록 파일 꼬리 읽기(거꾸로·앞으로·상한) ·
//! 여러 파일에서 이벤트 시각으로 고르기 · 보기 모양. 모든 값·경로는 가짜다(실제 홈을 읽지 않는다 — `roots()` 는 시험에서 없는 폴더).

use super::*;
use serde_json::json;
use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn tmp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-usage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const T0: i64 = 1_791_000_000_000; // 2026-10-03 쯤(ms)

fn statusline(five: Option<(f64, i64)>, week: Option<(f64, i64)>, transcript: &str) -> Vec<u8> {
    let mut rl = serde_json::Map::new();
    if let Some((u, r)) = five {
        rl.insert("five_hour".into(), json!({"used_percentage": u, "resets_at": r}));
    }
    if let Some((u, r)) = week {
        rl.insert("seven_day".into(), json!({"used_percentage": u, "resets_at": r}));
    }
    serde_json::to_vec(&json!({
        "hook_event_name": "Status", "session_id": "abc", "transcript_path": transcript, "cwd": "/work/x",
        "model": {"id": "claude-x", "display_name": "X"}, "rate_limits": rl,
        "context_window": {"used_percentage": 8}
    }))
    .unwrap()
}

#[test]
fn tap_command_name_is_a_registered_subcommand() {
    assert_eq!(TAP_CMD, "usage-tap");
    assert!(crate::rename::CLI_SUBCOMMANDS.contains(&TAP_CMD));
}

#[test]
fn statusline_rate_limits_are_read_with_the_transcript_time() {
    let raw = statusline(Some((23.0, 1_791_020_000)), Some((81.4, 1_791_500_000)), "/home/u/.claude/projects/p/s.jsonl");
    let (five, week) = parse_statusline(&raw, T0, &|_| Some(T0 - 60_000)).unwrap();
    assert_eq!(five, Some(Win { used: 23.0, resets_at: Some(1_791_020_000), at: T0 - 60_000, minutes: 300 }));
    assert_eq!(week, Some(Win { used: 81.4, resets_at: Some(1_791_500_000), at: T0 - 60_000, minutes: 10_080 }));
    // 기록 시각이 미래면 지금 · 상대 경로·다른 확장자·못 읽음이면 지금
    assert_eq!(parse_statusline(&raw, T0, &|_| Some(T0 + 5_000)).unwrap().0.unwrap().at, T0);
    assert_eq!(parse_statusline(&raw, T0, &|_| None).unwrap().0.unwrap().at, T0);
    let rel = statusline(Some((1.0, 1_791_020_000)), None, "s.jsonl");
    assert_eq!(parse_statusline(&rel, T0, &|_| panic!("상대 경로는 stat 하지 않는다")).unwrap().0.unwrap().at, T0);
    let other = statusline(Some((1.0, 1_791_020_000)), None, "/etc/passwd");
    assert_eq!(parse_statusline(&other, T0, &|_| panic!("jsonl 만")).unwrap().0.unwrap().at, T0);
    // 창 하나만
    let only = statusline(None, Some((5.0, 1_791_500_000)), "/a/b.jsonl");
    let (f, w) = parse_statusline(&only, T0, &|_| None).unwrap();
    assert!(f.is_none() && w.is_some());
}

#[test]
fn statusline_without_usable_rate_limits_records_nothing() {
    for raw in [
        json!({"model": {"id": "x"}}),
        json!({"rate_limits": null}),
        json!({"rate_limits": {}}),
        json!({"rate_limits": {"five_hour": {"used_percentage": "9"}}}),
        json!({"rate_limits": {"five_hour": {"used_percentage": -1}}}),
        json!({"rate_limits": {"spend_limit": {"used_percentage": 40, "resets_at": 1_791_020_000}}}),
    ] {
        assert_eq!(parse_statusline(&serde_json::to_vec(&raw).unwrap(), T0, &|_| None), None, "{raw}");
    }
    assert_eq!(parse_statusline(b"not json", T0, &|_| None), None);
    // 100 넘는 값은 100 · 이상한 초기화 시각은 모름
    let raw = json!({"rate_limits": {"five_hour": {"used_percentage": 140, "resets_at": 12}}});
    let (f, _) = parse_statusline(&serde_json::to_vec(&raw).unwrap(), T0, &|_| None).unwrap();
    assert_eq!(f.unwrap().used, 100.0);
    assert_eq!(f.unwrap().resets_at, None);
}

#[test]
fn tap_record_keeps_the_newer_reading_per_window() {
    let d = tmp_dir("tap");
    let path = d.join("usage").join("claude.json");
    let w = |used: f64, at: i64| Some(Win { used, resets_at: Some(1_791_020_000), at, minutes: 300 });
    let wk = |used: f64, at: i64| Some(Win { used, resets_at: Some(1_791_500_000), at, minutes: 10_080 });
    assert!(record_tap(&path, w(10.0, T0), wk(50.0, T0)).unwrap());
    // 쉬는 세션이 옛 값을 다시 그려도(관측 시각이 더 옛날) 덮지 않는다
    assert!(!record_tap(&path, w(4.0, T0 - 3_600_000), wk(40.0, T0 - 3_600_000)).unwrap());
    assert_eq!(read_tap(&path), (w(10.0, T0), wk(50.0, T0)));
    // 더 새 관측은 창마다 따로 받는다
    assert!(record_tap(&path, w(12.0, T0 + 1_000), None).unwrap());
    assert_eq!(read_tap(&path), (w(12.0, T0 + 1_000), wk(50.0, T0)));
    // 같은 시각이면 더 많이 쓴 쪽
    assert!(record_tap(&path, None, wk(51.0, T0)).unwrap());
    assert!(!record_tap(&path, None, wk(49.0, T0)).unwrap());
    assert_eq!(read_tap(&path).1, wk(51.0, T0));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }
    // 기록 파일에는 숫자만
    let body = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), vec!["five_hour", "seven_day"]);
    assert!(!body.contains("abc") && !body.contains("/work"), "세션·경로를 남기지 않는다: {body}");
    // 깨진 파일은 없는 것으로
    std::fs::write(&path, b"{oops").unwrap();
    assert_eq!(read_tap(&path), (None, None));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn tap_record_drops_an_ended_window_that_a_newer_reading_no_longer_reports() {
    // 5시간 한도가 없어진 플랜(2026-11 Claude Ultra 검증 계정) — 상태줄 rate_limits 에 five_hour 가 더는 없다
    let d = tmp_dir("tap-gone");
    let path = d.join("usage").join("claude.json");
    let r5 = 1_791_020_000; // T0 + 20_000 초
    let w = |used: f64, at: i64| Some(Win { used, resets_at: Some(r5), at, minutes: 300 });
    let wk = |used: f64, at: i64| Some(Win { used, resets_at: Some(1_791_500_000), at, minutes: 10_080 });
    assert!(record_tap(&path, w(40.0, T0), wk(50.0, T0)).unwrap());
    // 5시간 창이 아직 안 끝났으면 한 번 빠진 관측으로 지우지 않는다(예전 그대로)
    assert!(record_tap(&path, None, wk(51.0, T0 + 60_000)).unwrap());
    assert_eq!(read_tap(&path), (w(40.0, T0), wk(51.0, T0 + 60_000)));
    // 끝난 뒤의 더 새 관측이 다시 보고하지 않으면 지운다 — "초기화됨"으로 끝없이 남지 않는다
    let after = r5 * 1000 + 60_000;
    assert!(record_tap(&path, None, wk(52.0, after)).unwrap());
    assert_eq!(read_tap(&path), (None, wk(52.0, after)));
    // 쉬는 세션(더 옛 관측)이 끝난 창을 되살리지 못한다 · 주간은 더 옛 관측이라 그대로
    assert!(!record_tap(&path, w(40.0, T0), wk(50.0, T0)).unwrap());
    assert_eq!(read_tap(&path), (None, wk(52.0, after)));
    // 창이 다시 보고되면(플랜을 바꿈 · 다음 창의 첫 응답) 바로 다시 보인다
    let nw = Some(Win { used: 3.0, resets_at: Some(r5 + 18_000), at: after + 1_000, minutes: 300 });
    assert!(record_tap(&path, nw, wk(53.0, after + 1_000)).unwrap());
    assert_eq!(read_tap(&path), (nw, wk(53.0, after + 1_000)));
    // 기록 파일 모양은 그대로(없는 창은 null)
    record_tap(&path, None, wk(54.0, r5 * 1000 + 18_000_000 + 1)).unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), vec!["five_hour", "seven_day"]);
    assert!(v["five_hour"].is_null());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn merge_obs_without_a_reset_time_uses_the_window_length() {
    let five = |at: i64| Some(Win { used: 9.0, resets_at: None, at, minutes: 300 });
    let week = |at: i64| Some(Win { used: 1.0, resets_at: None, at, minutes: 10_080 });
    // 관측 뒤 5시간이 안 지났으면 남기고, 지났으면 지운다
    assert_eq!(merge_obs((five(T0), week(T0)), (None, week(T0 + 4 * 3_600_000))), (five(T0), week(T0 + 4 * 3_600_000)));
    assert_eq!(merge_obs((five(T0), week(T0)), (None, week(T0 + 5 * 3_600_000))), (None, week(T0 + 5 * 3_600_000)));
    // 순서와 무관(합치는 두 쪽이 대칭) · 빈 관측은 아무것도 지우지 않는다
    assert_eq!(merge_obs((None, week(T0 + 5 * 3_600_000)), (five(T0), week(T0))), (None, week(T0 + 5 * 3_600_000)));
    assert_eq!(merge_obs((five(T0), None), (None, None)), (five(T0), None));
    assert_eq!(merge_obs((None, None), (None, None)), (None, None));
    // 이상한 값(손으로 고친 기록 파일)에도 넘치지 않는다
    let big = Some(Win { used: 1.0, resets_at: None, at: T0, minutes: i64::MAX });
    assert_eq!(merge_obs((big, None), (None, week(T0 + 1))), (big, week(T0 + 1)));
    let far = Some(Win { used: 1.0, resets_at: Some(i64::MAX), at: T0, minutes: 300 });
    assert_eq!(merge_obs((far, None), (None, week(T0 + 1))).0, far);
}

fn usage_cache(fetched: i64, five: Option<(f64, &str)>, week: Option<(f64, &str)>) -> Value {
    let mut u = serde_json::Map::new();
    if let Some((x, r)) = five {
        u.insert("five_hour".into(), json!({"utilization": x, "resets_at": r}));
    }
    if let Some((x, r)) = week {
        u.insert("seven_day".into(), json!({"utilization": x, "resets_at": r}));
    }
    u.insert("seven_day_opus".into(), Value::Null);
    u.insert("limits".into(), json!([{"kind": "session", "percent": 8}]));
    json!({
        "numStartups": 3, "oauthAccount": {"emailAddress": "someone@example.invalid"},
        "cachedUsageUtilization": {"fetchedAtMs": fetched, "accountUuid": "00000000-0000-0000-0000-000000000000", "utilization": u}
    })
}

#[test]
fn usage_cache_snapshot_is_read_in_percent_with_iso_reset_times() {
    let v = usage_cache(T0, Some((8.0, "2026-10-10T05:19:59.746938+00:00")), Some((94.0, "2026-10-11T17:59:59.746965+00:00")));
    let (f, w) = parse_usage_cache(&v).unwrap();
    assert_eq!(f, Some(Win { used: 8.0, resets_at: Some(1_791_609_599), at: T0, minutes: 300 }));
    assert_eq!(w.unwrap().used, 94.0);
    assert_eq!(w.unwrap().resets_at, Some(1_791_741_599));
    assert_eq!(parse_usage_cache(&json!({"numStartups": 1})), None);
    assert_eq!(parse_usage_cache(&usage_cache(T0, None, None)), None);
    assert_eq!(parse_usage_cache(&json!({"cachedUsageUtilization": {"utilization": {"five_hour": {"utilization": 1}}}})), None, "시각 없음");
}

#[test]
fn claude_reading_merges_statusline_and_usage_snapshot_per_window() {
    let d = tmp_dir("claude");
    let tap = d.join("claude.json");
    let cj = d.join(".claude.json");
    // 둘 다 없음
    assert_eq!(claude_reading(&tap, &cj), Reading::default());
    // 상태줄만
    record_tap(&tap, Some(Win { used: 30.0, resets_at: Some(1_791_020_000), at: T0, minutes: 300 }), None).unwrap();
    let r = claude_reading(&tap, &cj);
    assert_eq!((r.src, r.five.unwrap().used, r.week), (Some("statusline"), 30.0, None));
    // `/usage` 스냅샷이 더 새면 그 창은 스냅샷, 없는 창은 스냅샷에서
    let v = usage_cache(T0 + 60_000, Some((33.0, "2026-10-10T05:19:59Z")), Some((70.0, "2026-10-11T17:59:59Z")));
    std::fs::write(&cj, serde_json::to_vec(&v).unwrap()).unwrap();
    let r = claude_reading(&tap, &cj);
    assert_eq!((r.src, r.five.unwrap().used, r.week.unwrap().used), (Some("usage_cache"), 33.0, 70.0));
    // 상태줄이 다시 더 새면 그 창만 상태줄
    record_tap(&tap, Some(Win { used: 35.0, resets_at: Some(1_791_020_000), at: T0 + 120_000, minutes: 300 }), None).unwrap();
    let r = claude_reading(&tap, &cj);
    assert_eq!((r.src, r.five.unwrap().used, r.week.unwrap().used), (Some("statusline"), 35.0, 70.0));
    // 깨진 ~/.claude.json 은 무시
    std::fs::write(&cj, b"{").unwrap();
    assert_eq!(claude_reading(&tap, &cj).week, None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn claude_reading_drops_an_ended_snapshot_window_the_newer_statusline_no_longer_reports() {
    let d = tmp_dir("claude-gone");
    let tap = d.join("claude.json");
    let cj = d.join(".claude.json");
    // 옛 `/usage` 스냅샷엔 5시간 창(이미 끝남)이 있고, 그 뒤 상태줄은 주간만 보고한다
    let v = usage_cache(T0, Some((60.0, "2026-10-03T06:00:00Z")), Some((10.0, "2026-10-09T00:00:00Z")));
    std::fs::write(&cj, serde_json::to_vec(&v).unwrap()).unwrap();
    let later = crate::time::ms_of_iso("2026-10-03T07:00:00Z").unwrap();
    record_tap(&tap, None, Some(Win { used: 12.0, resets_at: Some(1_791_500_000), at: later, minutes: 10_080 })).unwrap();
    let r = claude_reading(&tap, &cj);
    assert_eq!((r.src, r.five, r.week.unwrap().used), (Some("statusline"), None, 12.0));
    // 보기·폰 응답에서 그 창은 null(모양 그대로)
    let tv = tool_view("claude", r, later);
    let j = serde_json::to_value(&tv).unwrap();
    assert!(j["five_hour"].is_null() && j["weekly"]["minutes"] == 10_080);
    let _ = std::fs::remove_dir_all(&d);
}

fn tc_line(ts: &str, limit_id: Option<&str>, primary: Value, secondary: Value) -> String {
    let mut rl = json!({"limit_name": null, "primary": primary, "secondary": secondary,
        "credits": {"has_credits": false, "unlimited": false, "balance": null}, "plan_type": "plus", "rate_limit_reached_type": null});
    if let Some(id) = limit_id {
        rl["limit_id"] = json!(id);
    }
    json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 10}}, "rate_limits": rl}}).to_string()
}

fn w(used: f64, minutes: i64, resets: i64) -> Value {
    json!({"used_percent": used, "window_minutes": minutes, "resets_at": resets})
}

#[test]
fn codex_token_count_lines_give_five_hour_and_weekly_windows() {
    let l = tc_line("2026-10-07T05:30:22.372Z", Some("codex"), w(25.0, 300, 1_791_366_915), w(4.0, 10_080, 1_791_953_715));
    let o = parse_token_count(l.as_bytes()).unwrap();
    let at = crate::time::ms_of_iso("2026-10-07T05:30:22.372Z").unwrap();
    assert_eq!(o.at, at);
    assert_eq!(o.five, Some(Win { used: 25.0, resets_at: Some(1_791_366_915), at, minutes: 300 }));
    assert_eq!(o.week, Some(Win { used: 4.0, resets_at: Some(1_791_953_715), at, minutes: 10_080 }));
    assert_eq!(o.plan.as_deref(), Some("plus"));
    // limit_id 없음(옛 판)도 받는다 · 창 자리가 바뀌어 있어도 길이로 가른다
    let swapped = tc_line("2026-10-07T05:30:22Z", None, w(9.0, 10_080, 1_791_953_715), w(1.0, 300, 1_791_366_915));
    let o = parse_token_count(swapped.as_bytes()).unwrap();
    assert_eq!((o.five.unwrap().used, o.week.unwrap().used), (1.0, 9.0));
    // 옛 판: window_minutes·resets_at 없이 resets_in_seconds
    let old = tc_line("2026-10-07T05:30:22Z", None, json!({"used_percent": 50.0, "resets_in_seconds": 600}), json!({"used_percent": 20.0}));
    let o = parse_token_count(old.as_bytes()).unwrap();
    let at_s = crate::time::ms_of_iso("2026-10-07T05:30:22Z").unwrap() / 1000;
    assert_eq!(o.five.unwrap().resets_at, Some(at_s + 600));
    assert_eq!((o.five.unwrap().minutes, o.week.unwrap().minutes, o.week.unwrap().resets_at), (300, 10_080, None));
}

#[test]
fn codex_plan_without_a_five_hour_window_gives_weekly_only() {
    // 5시간 한도가 없는 플랜(2026-11 Codex Pro) — 주간 창만 primary 나 secondary 에 온다
    let p = tc_line("2026-10-07T05:30:22Z", Some("codex"), w(7.0, 10_080, 1_791_953_715), Value::Null);
    let s = tc_line("2026-10-07T05:30:22Z", Some("codex"), Value::Null, w(7.0, 10_080, 1_791_953_715));
    for l in [p, s] {
        let o = parse_token_count(l.as_bytes()).unwrap();
        assert_eq!((o.five, o.week.unwrap().used, o.week.unwrap().minutes), (None, 7.0, 10_080));
    }
}

#[test]
fn codex_lines_that_are_not_the_codex_limit_are_skipped() {
    // premium 묶음(값 없음) · 다른 limit_id · 창 없음 · rate_limits null · 다른 이벤트 · 본문에 낱말만 든 줄 · 시각 없음 · 너무 긴 줄
    let premium = tc_line("2026-10-07T05:30:22Z", Some("premium"), Value::Null, Value::Null);
    let other = tc_line("2026-10-07T05:30:22Z", Some("other_model"), w(5.0, 300, 1_791_366_915), Value::Null);
    let empty = tc_line("2026-10-07T05:30:22Z", Some("codex"), Value::Null, Value::Null);
    let null_rl = json!({"timestamp": "2026-10-07T05:30:22Z", "type": "event_msg", "payload": {"type": "token_count", "rate_limits": null}}).to_string();
    let chatter = json!({"timestamp": "2026-10-07T05:30:22Z", "type": "event_msg", "payload": {"type": "agent_message", "message": "\"token_count\" \"rate_limits\""}}).to_string();
    let no_ts = json!({"type": "event_msg", "payload": {"type": "token_count", "rate_limits": {"primary": w(5.0, 300, 1_791_366_915)}}}).to_string();
    let mut long = tc_line("2026-10-07T05:30:22Z", Some("codex"), w(5.0, 300, 1_791_366_915), Value::Null);
    long.insert_str(1, &format!("\"pad\":\"{}\",", "x".repeat(LINE_MAX)));
    for l in [premium, other, empty, null_rl, chatter, no_ts, long] {
        assert_eq!(parse_token_count(l.as_bytes()), None, "{}", &l[..l.len().min(160)]);
    }
}

fn line_at(ts_ms: i64, used5: f64) -> String {
    tc_line(&crate::time::iso_from_ms(ts_ms), Some("codex"), w(used5, 300, 1_791_366_915), w(40.0, 10_080, 1_791_953_715))
}

fn append(path: &Path, s: &str) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    f.write_all(s.as_bytes()).unwrap();
}

fn scan(path: &Path, prev: Option<&Scan>) -> Scan {
    let md = std::fs::metadata(path).unwrap();
    let mt = md.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    scan_file(path, md.len(), mt, prev)
}

#[test]
fn rollout_tail_is_read_backwards_then_forwards_skipping_long_and_unfinished_lines() {
    let d = tmp_dir("tail");
    let p = d.join("rollout-2026-10-07T00-00-00-x.jsonl");
    append(&p, &format!("{}\n", json!({"type": "session_meta", "payload": {"id": "x"}})));
    append(&p, &format!("{}\n", line_at(T0, 10.0)));
    append(&p, &format!("{}\n", line_at(T0 + 1_000, 11.0)));
    // 덩어리(256 KiB)보다 긴 줄 둘 — 긴 줄 안의 낱말은 풀지 않는다
    let big = json!({"type": "response_item", "payload": {"text": format!("\"token_count\" \"rate_limits\" {}", "y".repeat(600 << 10))}}).to_string();
    append(&p, &format!("{big}\n"));
    append(&p, &format!("{}\n", json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "끝"}})));
    // 끝나지 않은 마지막 줄(쓰는 중)
    let pending = line_at(T0 + 9_000, 99.0);
    append(&p, &pending[..pending.len() / 2]);
    let s1 = scan(&p, None);
    let b = s1.best.clone().unwrap();
    assert_eq!((b.at, b.five.unwrap().used), (T0 + 1_000, 11.0), "끝나지 않은 줄은 아직 아니다");
    // 남은 반쪽이 쓰이면 앞으로 읽기로 잡는다
    append(&p, &format!("{}\n", &pending[pending.len() / 2..]));
    let s2 = scan(&p, Some(&s1));
    assert_eq!(s2.best.clone().unwrap().five.unwrap().used, 99.0);
    // 그대로면 다시 읽지 않는다(같은 결과)
    let s3 = scan(&p, Some(&s2));
    assert_eq!(s3.best, s2.best);
    assert_eq!(s3.pos, std::fs::metadata(&p).unwrap().len());
    // 앞으로 읽은 것 중 옛 시각 줄은 새 값을 이기지 못한다
    append(&p, &format!("{}\n", line_at(T0 - 5_000, 1.0)));
    let s4 = scan(&p, Some(&s3));
    assert_eq!(s4.best.unwrap().five.unwrap().used, 99.0);
    // 파일이 줄면(새로 씀) 끝에서 다시
    std::fs::write(&p, format!("{}\n", line_at(T0 + 50_000, 7.0))).unwrap();
    let s5 = scan(&p, Some(&s2));
    assert_eq!(s5.best.unwrap().five.unwrap().used, 7.0);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn rollout_backward_read_stops_at_the_limit_and_resumes_forward_from_an_unaligned_spot() {
    let d = tmp_dir("limit");
    let p = d.join("rollout-2026-10-07T00-00-00-y.jsonl");
    append(&p, &format!("{}\n", line_at(T0, 10.0)));
    // 상한(16 MiB)보다 긴 줄바꿈 없는 꼬리 — 줄 머리를 못 찾는다
    let filler = "z".repeat((BACK_MAX + (1 << 20)) as usize);
    append(&p, &filler);
    let s1 = scan(&p, None);
    assert!(s1.best.is_none(), "상한 밖의 값은 보지 않는다");
    assert!(!s1.aligned);
    // 긴 줄이 끝나고 새 값이 오면 — 첫 줄바꿈까지(긴 줄의 나머지)는 건너뛰고 그 뒤를 본다
    append(&p, &format!("\n{}\n", line_at(T0 + 2_000, 12.0)));
    let s2 = scan(&p, Some(&s1));
    assert_eq!(s2.best.unwrap().five.unwrap().used, 12.0);
    let _ = std::fs::remove_dir_all(&d);
}

fn set_mtime(p: &Path, ms: i64) {
    let f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_millis(ms as u64)).unwrap();
}

#[test]
fn codex_reading_picks_the_newest_event_not_the_newest_file() {
    let d = tmp_dir("codex");
    let day = d.join("2026").join("10").join("07");
    std::fs::create_dir_all(&day).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let a = day.join("rollout-2026-10-07T01-00-00-a.jsonl");
    let b = day.join("rollout-2026-10-07T02-00-00-b.jsonl");
    let old = day.join("rollout-2026-09-20T02-00-00-c.jsonl");
    let not_rollout = day.join("notes.jsonl");
    append(&a, &format!("{}\n", line_at(now - 60_000, 70.0))); // 이벤트가 더 새 파일
    append(&b, &format!("{}\n", line_at(now - 3_600_000, 20.0)));
    append(&old, &format!("{}\n", line_at(now, 99.0)));
    append(&not_rollout, &format!("{}\n", line_at(now, 98.0)));
    set_mtime(&a, now - 30 * 60_000); // 파일 수정 시각은 b 가 더 새것
    set_mtime(&b, now - 60_000);
    set_mtime(&old, now - 9 * 86_400_000); // 8일 밖
    set_mtime(&not_rollout, now);
    let r = codex_reading(&[d.clone(), d.join("없는 폴더")], now);
    assert_eq!(r.src, Some("rollout"));
    assert_eq!(r.five.unwrap().used, 70.0);
    assert_eq!(r.plan.as_deref(), Some("plus"));
    // 기록이 없으면 정보 없음
    assert_eq!(codex_reading(&[d.join("없는 폴더")], now), Reading::default());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn view_marks_passed_windows_as_reset_and_keeps_tool_order() {
    let d = tmp_dir("view");
    let roots = Roots { tap: d.join("usage").join("claude.json"), claude_json: d.join(".claude.json"), codex: vec![d.join("sessions")] };
    let now = T0 + 10 * 3_600_000;
    // 비어 있으면 두 도구 모두 null
    let v = serde_json::to_value(view_of(&roots, now)).unwrap();
    assert_eq!(
        v,
        json!({"now": crate::time::iso_from_ms(now), "tools": [
            {"tool": "claude", "src": null, "plan": null, "five_hour": null, "weekly": null},
            {"tool": "codex", "src": null, "plan": null, "five_hour": null, "weekly": null}]})
    );
    // 5시간 창은 초기화 시각이 지났고 주간은 남았다
    let past = now / 1000 - 60;
    let future = now / 1000 + 86_400;
    record_tap(&roots.tap, Some(Win { used: 12.345, resets_at: Some(past), at: T0, minutes: 300 }), Some(Win { used: 80.0, resets_at: Some(future), at: T0, minutes: 10_080 })).unwrap();
    let v = serde_json::to_value(view_of(&roots, now)).unwrap();
    assert_eq!(
        v["tools"][0],
        json!({"tool": "claude", "src": "statusline", "plan": null,
            "five_hour": {"used": 12.3, "resets_at": crate::time::iso_from_ms(past * 1000), "at": crate::time::iso_from_ms(T0), "reset": true, "minutes": 300},
            "weekly": {"used": 80.0, "resets_at": crate::time::iso_from_ms(future * 1000), "at": crate::time::iso_from_ms(T0), "reset": false, "minutes": 10_080}})
    );
    // 보기에는 경로·세션 글이 없다
    let s = v.to_string();
    assert!(!s.contains(d.to_string_lossy().as_ref()) && !s.contains("aiinbox-usage"), "{s}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn tests_never_read_the_real_home() {
    set_test_roots(None);
    let r = roots();
    let home = dirs::home_dir().unwrap_or_default();
    for p in [&r.tap, &r.claude_json] {
        assert!(!p.starts_with(&home) || p.starts_with(std::env::temp_dir()), "{}", p.display());
    }
    assert!(r.codex.is_empty());
}

#[test]
fn settings_and_status_line_snippet() {
    assert_eq!(setting_ok(SHOW_SETTING, 1), Some(true));
    assert_eq!(setting_ok(PHONE_SETTING, 0), Some(true));
    assert_eq!(setting_ok(SHOW_SETTING, 2), Some(false));
    assert_eq!(setting_ok("notify", 1), None);
    let c = Connection::open_in_memory().unwrap();
    crate::db::migrate(&c).unwrap();
    assert!(show(&c) && phone(&c), "없으면 켬");
    crate::db::set_meta(&c, &format!("setting.{PHONE_SETTING}"), "0").unwrap();
    assert!(show(&c) && !phone(&c));
    crate::db::set_meta(&c, &format!("setting.{PHONE_SETTING}"), "1").unwrap();
    crate::db::set_meta(&c, &format!("setting.{SHOW_SETTING}"), "0").unwrap();
    assert!(!show(&c) && !phone(&c), "표시를 끄면 폰도");
    // 따옴표가 든 경로도 셸 글자 그대로
    let line = tap_line(Path::new("/Applications/Conoti AI.app/Contents/MacOS/it's/ai-inbox"));
    assert_eq!(line, r#"printf '%s' "$input" | '/Applications/Conoti AI.app/Contents/MacOS/it'\''s/ai-inbox' usage-tap 2>/dev/null"#);
}

/// 이 PC 의 실제 기록에서 읽기(읽기 전용 · 퍼센트·시각·걸린 시간만 출력 — 앱 데이터 폴더는 보지 않는다):
/// `cargo test live_usage_read -- --ignored --nocapture`
#[test]
#[ignore]
fn live_usage_read() {
    let c = crate::paths::codex_dir();
    let dirs = [c.join("sessions"), c.join("archived_sessions")];
    let now = now_ms();
    let t = std::time::Instant::now();
    let r = codex_reading(&dirs, now);
    let first = t.elapsed();
    let t = std::time::Instant::now();
    let again = codex_reading(&dirs, now);
    let second = t.elapsed();
    assert_eq!(r, again, "그대로면 같은 값");
    let show = |w: Option<Win>| w.map(|w| format!("{}% · 초기화 {} · 관측 {}", w.used, w.resets_at.map_or("?".into(), |s| crate::time::iso_from_ms(s * 1000)), crate::time::iso_from_ms(w.at)));
    println!("codex plan={:?} 5h={:?} 주간={:?} (처음 {first:?} · 다시 {second:?})", r.plan, show(r.five), show(r.week));
    let none = std::env::temp_dir().join("conoti-usage-live-none").join("claude.json");
    let cl = claude_reading(&none, &crate::rename::claude_json_path());
    println!("claude(/usage 스냅샷만) src={:?} 5h={:?} 주간={:?}", cl.src, show(cl.five), show(cl.week));
}
