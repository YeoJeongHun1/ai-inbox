//! 작업 위임의 분담 정책 — 종류별 적합 쪽(규칙표 [`TABLE`]) + 두 도구의 남은 사용량(`usage.rs` 의 5시간·주간 창 — 보고된 창만, 5시간 창이 없으면 주간만)으로 **추천**한다.
//!
//! - 추천이 기본이다. 자동 선택(설정 표식 `delegate_job::AUTO_PICK`, 기본 끔)은 "보낼지 말지"만 정하고 허용을 대신하지 않는다(`delegate_job` 이 쓴다).
//! - **어느 한쪽이라도 사용량 값이 없으면 추천하지 않고** 까닭(어느 도구의 값이 없는지 · 채우는 법)을 말한다. 사용량 표시를 꺼 두었어도 같다.
//! - 남은 여유 = 알려진 창들의 `100 − 사용률` 중 작은 값(초기화 시각이 지난 창은 100). 값은 그 도구를 쓴 때의 것이라 웹·다른 기기 사용분은 모른다.
//! - 규칙: 적합 쪽 여유가 [`LOW`] 밑이고 다른 쪽이 [`ENOUGH`] 이상이면 다른 쪽(사용량 전환) · 둘 다 [`LOW`] 밑이면 추천 없음 ·
//!   "어느 쪽도" 종류는 여유 차가 [`GAP`]%p 이상일 때만 큰 쪽, 아니면 요청한 쪽이 직접(위임 비용 — 허용·문맥 전달).
//! - 순수 함수다(파일·DB 를 읽지 않는다). 읽기는 부르는 쪽([`current`] — 설정 확인 뒤 `usage::view_of`).

use serde::Serialize;

use crate::usage;

/// 적합 쪽 여유가 이 밑이면 "부족"(%)
pub const LOW: f64 = 15.0;
/// 다른 쪽으로 돌리려면 그쪽 여유가 이만큼은 있어야 한다(%)
pub const ENOUGH: f64 = 30.0;
/// "어느 쪽도" 종류에서 한쪽으로 보낼 만한 여유 차(%p)
pub const GAP: f64 = 20.0;

/// 위임 종류(작업 위임 `delegate_task` 의 `kind` + 이미지)
pub const KINDS: [&str; 9] = ["review", "analysis", "draft_code", "summary", "plan", "writing_ko", "translate", "other", "image"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    /// 화면·도구 응답에 쓰는 이름
    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
        }
    }

    pub fn other(self) -> Agent {
        match self {
            Agent::Claude => Agent::Codex,
            Agent::Codex => Agent::Claude,
        }
    }

    pub fn parse(s: &str) -> Option<Agent> {
        match s {
            "claude" => Some(Agent::Claude),
            "codex" => Some(Agent::Codex),
            _ => None,
        }
    }
}

/// 종류별 적합 쪽 — None = 어느 쪽도(사용량으로만 가른다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub kind: &'static str,
    pub label: &'static str,
    pub pref: Option<Agent>,
    pub why: &'static str,
}

/// 규칙표 — 기본값(사용자 확인 대상). 화면은 이 표를 그대로 보인다
pub const TABLE: [Rule; 9] = [
    Rule { kind: "image", label: "이미지", pref: Some(Agent::Codex), why: "Codex 에 내장 이미지 생성 도구가 있다(Claude 는 비트맵을 만들지 못한다) — 실제 위임은 delegate_image" },
    Rule { kind: "review", label: "긴 검토", pref: Some(Agent::Codex), why: "긴 코드·문서 검토는 Codex 쪽에 맡기는 규칙" },
    Rule { kind: "plan", label: "계획·설계", pref: Some(Agent::Claude), why: "계획·설계 정리는 Claude 쪽에 맡기는 규칙" },
    Rule { kind: "writing_ko", label: "한국어 글", pref: Some(Agent::Claude), why: "한국어 글은 Claude 쪽에 맡기는 규칙" },
    Rule { kind: "analysis", label: "분석", pref: None, why: "정해진 쪽 없음 — 남은 사용량으로 가른다" },
    Rule { kind: "draft_code", label: "코드 초안", pref: None, why: "정해진 쪽 없음 — 남은 사용량으로 가른다" },
    Rule { kind: "summary", label: "요약", pref: None, why: "정해진 쪽 없음 — 남은 사용량으로 가른다" },
    Rule { kind: "translate", label: "번역", pref: None, why: "정해진 쪽 없음 — 남은 사용량으로 가른다" },
    Rule { kind: "other", label: "기타", pref: None, why: "정해진 쪽 없음 — 남은 사용량으로 가른다" },
];

pub fn rule_of(kind: &str) -> Option<&'static Rule> {
    TABLE.iter().find(|r| r.kind == kind)
}

/// 한 도구의 남은 비율
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Side {
    pub tool: &'static str,
    /// 두 창 중 작은 남은 비율(%) — 창이 하나도 없으면 null
    pub left: Option<f64>,
    pub five_left: Option<f64>,
    pub week_left: Option<f64>,
    /// 가장 오래된 관측 시각(UTC ISO) — "N분 전 기준"
    pub at: Option<String>,
}

fn win_left(w: Option<&usage::WinView>) -> Option<f64> {
    let w = w?;
    Some(if w.reset { 100.0 } else { ((100.0 - w.used).clamp(0.0, 100.0) * 10.0).round() / 10.0 })
}

pub fn side_of(view: Option<&usage::View>, a: Agent) -> Side {
    let t = view.and_then(|v| v.tools.iter().find(|t| t.tool == a.name()));
    let five_left = win_left(t.and_then(|t| t.five_hour.as_ref()));
    let week_left = win_left(t.and_then(|t| t.weekly.as_ref()));
    let left = match (five_left, week_left) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    };
    let at = t.and_then(|t| [t.five_hour.as_ref(), t.weekly.as_ref()].into_iter().flatten().map(|w| w.at.clone()).min());
    Side { tool: a.name(), left, five_left, week_left, at }
}

/// 추천 결과
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Rec {
    pub kind: String,
    /// 요청한 쪽(`claude` · `codex`)
    pub caller: &'static str,
    /// 맡기기 좋은 쪽 — null 이면 추천하지 않음
    pub best: Option<&'static str>,
    /// 요청한 쪽에게: `delegate`(맡겨라) · `self`(직접 하라) · null(추천 없음)
    pub for_caller: Option<&'static str>,
    /// 적용한 규칙 — `kind` · `usage_switch` · `headroom` · `self_similar` · `no_data` · `usage_off` · `both_low` · `unknown_kind`
    pub rule: &'static str,
    pub reasons: Vec<String>,
    /// 늘 claude, codex 순서
    pub usage: Vec<Side>,
}

fn pct(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{x:.0}%")
    } else {
        format!("{x:.1}%")
    }
}

fn side_text(s: &Side, label: &str) -> String {
    match s.left {
        Some(l) => {
            let parts: Vec<String> = [("5시간", s.five_left), ("주간", s.week_left)].iter().filter_map(|(n, v)| v.map(|v| format!("{n} {} 남음", pct(v)))).collect();
            format!("{label} {} (가장 적은 쪽 {})", parts.join(" · "), pct(l))
        }
        None => format!("{label} 값 없음"),
    }
}

/// 추천 — `view` 가 None 이면 사용량 표시가 꺼져 있다(파일을 읽지 않았다)
pub fn recommend(kind: &str, caller: Agent, view: Option<&usage::View>) -> Rec {
    let claude = side_of(view, Agent::Claude);
    let codex = side_of(view, Agent::Codex);
    let mut rec = Rec { kind: kind.to_string(), caller: caller.name(), best: None, for_caller: None, rule: "no_data", reasons: Vec::new(), usage: vec![claude.clone(), codex.clone()] };
    let Some(rule) = rule_of(kind) else {
        rec.rule = "unknown_kind";
        rec.reasons.push(format!("모르는 종류입니다 — {} 중 하나", KINDS.join(" · ")));
        return rec;
    };
    rec.reasons.push(format!("종류 「{}」: {}", rule.label, rule.why));
    if view.is_none() {
        rec.rule = "usage_off";
        rec.reasons.push("Conoti AI 설정에서 구독 사용량 표시를 꺼 두어 남은 사용량을 읽지 않았습니다 — 추천하지 않습니다".into());
        return rec;
    }
    let left = |a: Agent| if a == Agent::Claude { claude.left } else { codex.left };
    let missing: Vec<&str> = [Agent::Claude, Agent::Codex].into_iter().filter(|a| left(*a).is_none()).map(Agent::label).collect();
    if !missing.is_empty() {
        rec.rule = "no_data";
        rec.reasons.push(format!("{} 의 남은 사용량 값이 없어 추천하지 않습니다", missing.join("·")));
        if claude.left.is_none() {
            rec.reasons.push("Claude 값은 Claude Code 상태줄에 Conoti AI 의 usage-tap 한 줄을 이어야 생깁니다(설정 › 구독 사용량)".into());
        }
        if codex.left.is_none() {
            rec.reasons.push("Codex 값은 Codex 를 한 번 쓰면 이 PC 의 기록에서 읽힙니다".into());
        }
        return rec;
    }
    rec.reasons.push(side_text(&claude, "Claude"));
    rec.reasons.push(side_text(&codex, "Codex"));
    let (cl, cx) = (claude.left.unwrap_or(0.0), codex.left.unwrap_or(0.0));
    let of = |a: Agent| if a == Agent::Claude { cl } else { cx };
    let best = match rule.pref {
        Some(p) => {
            let o = p.other();
            if of(p) >= LOW {
                rec.rule = "kind";
                Some(p)
            } else if of(o) >= ENOUGH {
                rec.rule = "usage_switch";
                rec.reasons.push(format!("{} 의 남은 사용량이 {} 밑이라 {} 쪽으로 돌립니다", p.label(), pct(LOW), o.label()));
                Some(o)
            } else {
                rec.rule = "both_low";
                rec.reasons.push(format!("두 도구 모두 남은 사용량이 적습니다 — 지금은 맡기지 말고 줄이거나 초기화 뒤로 미루는 편이 낫습니다(기준 {} · {})", pct(LOW), pct(ENOUGH)));
                None
            }
        }
        None => {
            let o = caller.other();
            if cl < LOW && cx < LOW {
                rec.rule = "both_low";
                rec.reasons.push(format!("두 도구 모두 남은 사용량이 {} 밑입니다 — 지금은 맡기지 않는 편이 낫습니다", pct(LOW)));
                None
            } else if of(caller) < LOW {
                rec.rule = "usage_switch";
                rec.reasons.push(format!("요청한 {} 의 남은 사용량이 {} 밑이라 {} 쪽으로 돌립니다", caller.label(), pct(LOW), o.label()));
                Some(o)
            } else if of(o) < LOW {
                rec.rule = "usage_switch";
                rec.reasons.push(format!("{} 의 남은 사용량이 {} 밑이라 요청한 쪽이 직접", o.label(), pct(LOW)));
                Some(caller)
            } else if (cl - cx).abs() >= GAP {
                rec.rule = "headroom";
                let big = if cl > cx { Agent::Claude } else { Agent::Codex };
                rec.reasons.push(format!("남은 사용량 차가 {}p 이상이라 여유가 큰 {} 쪽", pct(GAP), big.label()));
                Some(big)
            } else {
                rec.rule = "self_similar";
                rec.reasons.push(format!("남은 사용량 차가 {}p 밑이라 맡기는 비용(허용·문맥 전달)을 들일 까닭이 적습니다 — 요청한 쪽이 직접", pct(GAP)));
                Some(caller)
            }
        }
    };
    rec.best = best.map(Agent::name);
    rec.for_caller = best.map(|b| if b == caller { "self" } else { "delegate" });
    rec
}

/// 지금 추천 — 사용량 표시가 꺼져 있으면 파일을 읽지 않는다(`usage::show`)
pub fn current(conn: Option<&rusqlite::Connection>, kind: &str, caller: Agent, now_ms: i64) -> Rec {
    let show = conn.map(usage::show).unwrap_or(true);
    let view = show.then(|| usage::view_of(&usage::roots(), now_ms));
    recommend(kind, caller, view.as_ref())
}

/// 화면용 규칙표
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RuleView {
    pub kind: &'static str,
    pub label: &'static str,
    pub pref: Option<&'static str>,
    pub why: &'static str,
}

pub fn table() -> Vec<RuleView> {
    TABLE.iter().map(|r| RuleView { kind: r.kind, label: r.label, pref: r.pref.map(Agent::name), why: r.why }).collect()
}

#[cfg(test)]
#[path = "delegate_policy_tests.rs"]
mod tests;
