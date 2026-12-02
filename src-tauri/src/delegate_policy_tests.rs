use super::*;
use crate::usage::{ToolView, View, WinView};

fn win(used: f64, reset: bool) -> WinView {
    WinView { used, resets_at: None, at: "2026-10-10T00:00:00.000Z".into(), reset, minutes: 300 }
}

/// (Claude 5시간·주간 사용률, Codex 5시간·주간 사용률) — None 이면 그 창 없음
fn view(cl: (Option<f64>, Option<f64>), cx: (Option<f64>, Option<f64>)) -> View {
    let t = |tool: &'static str, (f, w): (Option<f64>, Option<f64>)| ToolView {
        tool,
        src: Some("x"),
        plan: None,
        five_hour: f.map(|u| win(u, false)),
        weekly: w.map(|u| WinView { minutes: 10080, ..win(u, false) }),
    };
    View { now: "2026-10-10T00:00:00.000Z".into(), tools: vec![t("claude", cl), t("codex", cx)] }
}

fn both(cl: f64, cx: f64) -> View {
    view((Some(cl), Some(0.0)), (Some(cx), Some(0.0)))
}

#[test]
fn table_covers_every_kind_once_and_matches_the_examples() {
    for k in KINDS {
        assert_eq!(TABLE.iter().filter(|r| r.kind == k).count(), 1, "{k}");
    }
    assert_eq!(TABLE.len(), KINDS.len());
    // 요구서의 예: 이미지·긴 검토는 Codex, 계획·한국어 글은 Claude
    assert_eq!(rule_of("image").unwrap().pref, Some(Agent::Codex));
    assert_eq!(rule_of("review").unwrap().pref, Some(Agent::Codex));
    assert_eq!(rule_of("plan").unwrap().pref, Some(Agent::Claude));
    assert_eq!(rule_of("writing_ko").unwrap().pref, Some(Agent::Claude));
    assert_eq!(table().len(), TABLE.len());
}

#[test]
fn no_usage_data_means_no_recommendation_with_reason() {
    // 표시를 꺼 둠 — 파일을 읽지 않았다
    let r = recommend("review", Agent::Claude, None);
    assert_eq!((r.best, r.for_caller, r.rule), (None, None, "usage_off"));
    assert!(r.reasons.iter().any(|s| s.contains("사용량 표시를 꺼")), "{:?}", r.reasons);
    // Claude 값 없음
    let v = view((None, None), (Some(10.0), Some(10.0)));
    let r = recommend("review", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.for_caller, r.rule), (None, None, "no_data"));
    assert!(r.reasons.iter().any(|s| s.contains("Claude 의 남은 사용량 값이 없어")), "{:?}", r.reasons);
    assert!(r.reasons.iter().any(|s| s.contains("usage-tap")));
    // Codex 값 없음 — 종류가 분명해도(이미지) 추천하지 않는다
    let v = view((Some(10.0), None), (None, None));
    let r = recommend("image", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.rule), (None, "no_data"));
    assert!(r.reasons.iter().any(|s| s.contains("Codex 를 한 번 쓰면")));
}

#[test]
fn kind_preference_wins_when_that_side_has_room() {
    let v = both(50.0, 50.0);
    let r = recommend("review", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("codex"), Some("delegate"), "kind"));
    let r = recommend("plan", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("claude"), Some("self"), "kind"), "계획은 Claude 가 직접");
    let r = recommend("plan", Agent::Codex, Some(&v));
    assert_eq!((r.best, r.for_caller), (Some("claude"), Some("delegate")), "Codex 세션의 계획은 Claude 에");
    // 근거에 두 도구의 남은 비율이 그대로
    assert!(r.reasons.iter().any(|s| s.starts_with("Claude 5시간 50% 남음 · 주간 100% 남음")), "{:?}", r.reasons);
    assert_eq!(r.usage[0].left, Some(50.0));
    assert_eq!(r.usage[1].tool, "codex");
}

#[test]
fn usage_switches_away_from_an_exhausted_preferred_side() {
    // 검토는 Codex 적합인데 Codex 주간이 95% 쓰임(5% 남음) — Claude 는 70% 남음
    let v = view((Some(30.0), Some(10.0)), (Some(0.0), Some(95.0)));
    let r = recommend("review", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("claude"), Some("self"), "usage_switch"));
    assert_eq!(r.usage[1].left, Some(5.0), "두 창 중 작은 쪽");
    // 둘 다 바닥 — 추천 없음
    let v = both(90.0, 92.0);
    let r = recommend("review", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.for_caller, r.rule), (None, None, "both_low"));
    // 적합 쪽 부족 + 다른 쪽도 넉넉하지 않음(ENOUGH 밑) — 추천 없음
    let v = both(80.0, 90.0);
    let r = recommend("review", Agent::Claude, Some(&v));
    assert_eq!(r.rule, "both_low");
}

#[test]
fn neutral_kinds_follow_headroom_or_stay_with_the_caller() {
    // 차 20%p 이상 → 여유 큰 쪽
    let r = recommend("summary", Agent::Claude, Some(&both(70.0, 20.0)));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("codex"), Some("delegate"), "headroom"));
    // 차가 작으면 요청한 쪽이 직접
    let r = recommend("summary", Agent::Codex, Some(&both(40.0, 45.0)));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("codex"), Some("self"), "self_similar"));
    // 요청한 쪽이 바닥이면 차가 작아도 다른 쪽
    let r = recommend("analysis", Agent::Claude, Some(&both(90.0, 80.0)));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("codex"), Some("delegate"), "usage_switch"));
    // 다른 쪽이 바닥이면 직접
    let r = recommend("analysis", Agent::Claude, Some(&both(80.0, 90.0)));
    assert_eq!((r.best, r.for_caller, r.rule), (Some("claude"), Some("self"), "usage_switch"));
}

#[test]
fn reset_window_counts_as_full_and_unknown_kind_is_explained() {
    let mut v = both(99.0, 0.0);
    v.tools[0].five_hour.as_mut().unwrap().reset = true; // 초기화 시각이 지남
    assert_eq!(side_of(Some(&v), Agent::Claude).five_left, Some(100.0));
    let r = recommend("rm -rf", Agent::Claude, Some(&v));
    assert_eq!((r.best, r.rule), (None, "unknown_kind"));
    // 한 창만 있어도 계산한다
    let v = view((Some(40.0), None), (None, Some(10.0)));
    assert_eq!(side_of(Some(&v), Agent::Claude).left, Some(60.0));
    assert_eq!(side_of(Some(&v), Agent::Codex).left, Some(90.0));
}
