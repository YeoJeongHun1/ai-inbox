//! 하위 에이전트(서브에이전트) 묶음 v0 — 새 표 없이 부모 요청 안에서 묶는 규칙.
//!
//! - 하위가 보낸 말: 하위가 부모에게 보낸 말(`origin.kind=peer` + `senderTaskId`)은 새 요청이 아니라 띄운 요청의 단계("하위가 보냄")다.
//! - 완료 알림 잇기: 작업 알림(`<task-notification>`)은 `task-id`(= Claude `agentId`) · `tool-use-id`(= 띄운 `Agent` 호출)로 **띄운 요청**의 하위 줄을
//!   끝낸다(요청을 넘어). 하위 줄에는 열쇠·상태·토큰·결과 한 줄을 남긴다(`turn_subagent` 가산 열).
//! - 끝남 알림 한 번: 끝남 알림은 요청당 한 번 — 그 요청이 띄운 백그라운드 하위가 아직 돌면 미룬다(실패·중단이 생기거나 30분 조용하거나 부모가
//!   사라지면 푼다). 하위 완료 뒤 부모가 자동으로 이어 쓴 횟수는 `turn.followups`. 부모가 쉬는 중(또는 다음 요청 뒤)에 실패한 하위는
//!   부모의 후속 정리를 기다리지 않고 짧은 유예 뒤 따로 한 번 알린다(`SUB_FAILED` — 유예 안에 끝남 알림이 나가면 그 알림이 담는다).
//!
//! 기록 형식은 공개 계약이 아니다 — 열쇠가 없거나 모양이 다르면 지금 방식(열린 요청에 붙임)으로 물러난다.
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::fmt;

/// 백그라운드 하위가 남아 끝남 알림을 미뤘어도 이만큼 조용하면 그냥 알린다(하위가 소식 없이 죽은 경우)
pub const HOLD_RELEASE_MS: i64 = 30 * 60 * 1000;

/// 작업 알림 한 통(필요한 칸만)
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskNote {
    /// Claude 하위면 `agentId`(16진 17자 안팎) · 셸 백그라운드 작업이면 짧은 영숫자
    pub task_id: Option<String>,
    pub tool_use_id: Option<String>,
    pub status: Option<String>,
    pub summary: String,
    /// `<usage><subagent_tokens>` — 표시용(기록 합계와 더하지 않는다)
    pub tokens: Option<i64>,
}

fn tag(raw: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = raw.find(&open)? + open.len();
    let end = raw[start..].find(&close)? + start;
    Some(raw[start..end].trim().to_string()).filter(|s| !s.is_empty())
}

pub fn parse_note(raw: &str) -> TaskNote {
    let (tool_use_id, status, summary) = crate::text::parse_task_notification(raw);
    TaskNote {
        task_id: tag(raw, "task-id"),
        tool_use_id,
        status,
        summary,
        tokens: tag(raw, "subagent_tokens").and_then(|t| t.replace(',', "").parse().ok()),
    }
}

/// 하위 에이전트 열쇠 모양인가 — 셸 백그라운드 작업 ID(9자 영숫자)는 하위가 아니다
pub fn looks_like_agent_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// 알림 상태 → 하위 줄 상태(running | completed | failed | stopped)
pub fn status_of_note(status: Option<&str>) -> &'static str {
    match status.map(str::to_ascii_lowercase).as_deref() {
        Some("failed") | Some("error") => "failed",
        Some("killed") | Some("stopped") | Some("interrupted") | Some("cancelled") | Some("canceled") => "stopped",
        _ => "completed",
    }
}

/// 한 요청의 하위 줄 상태 묶음
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub total: usize,
    /// 아직 도는 백그라운드 하위
    pub running_bg: usize,
    pub failed: usize,
    pub stopped: usize,
}

pub fn counts<'a>(subs: impl IntoIterator<Item = (bool, &'a str)>) -> Counts {
    let mut c = Counts::default();
    for (background, status) in subs {
        c.total += 1;
        match status {
            "running" if background => c.running_bg += 1,
            "failed" => c.failed += 1,
            "stopped" => c.stopped += 1,
            _ => {}
        }
    }
    c
}

/// 끝남 알림을 미룰까 — 띄운 백그라운드 하위가 아직 돌고, 실패·중단이 없고, 부모 프로세스가 살아 있고, 30분 안쪽일 때만.
/// 닫힌 요청(다음 요청이 시작됨)은 미루지 않는다 — 사용자가 이미 다음 일을 시작했다.
pub fn hold_finish(c: &Counts, closed: bool, parent_alive: bool, quiet_ms: Option<i64>) -> bool {
    c.running_bg > 0 && c.failed == 0 && c.stopped == 0 && !closed && parent_alive && quiet_ms.is_some_and(|q| q < HOLD_RELEASE_MS)
}

/// 하위를 띄운 요청의 끝남 알림 본문 — "하위 N개 끝남(실패 k · 중단 m) — 결과 첫 줄". 하위가 없으면 그대로
pub fn finish_text(c: &Counts, line: &str) -> String {
    if c.total == 0 {
        return line.to_string();
    }
    let mut extra = Vec::new();
    if c.failed > 0 {
        extra.push(format!("실패 {}", c.failed));
    }
    if c.stopped > 0 {
        extra.push(format!("중단 {}", c.stopped));
    }
    if c.running_bg > 0 {
        extra.push(format!("실행 중 {}", c.running_bg));
    }
    let head = if extra.is_empty() { format!("하위 {}개 끝남", c.total) } else { format!("하위 {}개 끝남({})", c.total, extra.join(" · ")) };
    if line.trim().is_empty() {
        head
    } else {
        crate::text::clip(&format!("{head} — {}", line.trim()), 160)
    }
}

/// 하위 실패 알림의 상태 이름(`ingest::Finished.status`) — 부모 요청의 끝남과 따로 바로 나가는 알림(`Ingestor::settle_sub_fails`)
pub const SUB_FAILED: &str = "sub_failed";

/// 하위 실패 알림 본문 — 한 개면 "하위 「설명」 실패 — 결과 첫 줄", 여럿이면 "하위 N개 실패 — 「가」 · 「나」".
/// 줄 = (설명, 하위 종류, 결과 한 줄). 설명이 없으면 종류, 그것도 없으면 "하위 에이전트"
pub fn fail_text(rows: &[(String, String, Option<String>)]) -> String {
    let name = |(desc, kind, _): &(String, String, Option<String>)| {
        let n = if !desc.trim().is_empty() { desc.trim() } else if !kind.trim().is_empty() { kind.trim() } else { "하위 에이전트" };
        format!("「{}」", crate::text::clip(n, 40))
    };
    match rows {
        [] => "하위 에이전트 실패".to_string(),
        [one] => {
            let head = format!("하위 {} 실패", name(one));
            match one.2.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                Some(r) => crate::text::clip(&format!("{head} — {r}"), 160),
                None => head,
            }
        }
        many => crate::text::clip(&format!("하위 {}개 실패 — {}", many.len(), many.iter().map(name).collect::<Vec<_>>().join(" · ")), 160),
    }
}

/// `toolUseResult` 에서 `agentId` 만 꺼낸다 — 큰 도구 결과(파일 내용 등)를 값 나무로 만들지 않고, 객체가 아니면(문자열 오류 등) None
pub fn de_result_agent_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("toolUseResult")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
            let mut found = None;
            while let Some(k) = m.next_key::<std::borrow::Cow<'de, str>>()? {
                if k == "agentId" {
                    let v: serde_json::Value = m.next_value()?;
                    found = v.as_str().map(str::to_string).filter(|s| !s.is_empty());
                } else {
                    m.next_value::<IgnoredAny>()?;
                }
            }
            Ok(found)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Self::Value, A::Error> {
            while s.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(V)
        }
    }
    d.deserialize_any(V)
}

/// 하위가 보낸 말의 단계 이름 — "하위 에이전트 · 설명"(설명을 모르면 종류)
pub fn sender_label(desc: Option<&str>, agent_type: Option<&str>) -> String {
    match desc.map(str::trim).filter(|d| !d.is_empty()).or(agent_type.map(str::trim).filter(|t| !t.is_empty())) {
        Some(d) => format!("하위 에이전트 · {}", crate::text::clip(d, 60)),
        None => "하위 에이전트".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_fields_and_agent_id_shape() {
        let n = parse_note(
            "<task-notification>\n<task-id>a0b1c2d3e4f5a6b7c</task-id>\n<tool-use-id>toolu_x</tool-use-id>\n<status>killed</status>\n<summary>요약</summary>\n<usage><subagent_tokens>12,345</subagent_tokens><tool_uses>3</tool_uses></usage>\n</task-notification>",
        );
        assert_eq!(n.task_id.as_deref(), Some("a0b1c2d3e4f5a6b7c"));
        assert_eq!(n.tool_use_id.as_deref(), Some("toolu_x"));
        assert_eq!(status_of_note(n.status.as_deref()), "stopped");
        assert_eq!(n.tokens, Some(12345));
        assert!(looks_like_agent_id("a0b1c2d3e4f5a6b7c"));
        assert!(!looks_like_agent_id("b7x2k9q1z"), "셸 백그라운드 작업 ID 는 하위가 아니다");
        assert!(!looks_like_agent_id("abc123def"), "9자는 16진이어도 셸 작업");
        // 칸이 없는 옛 알림
        let n = parse_note("<task-notification><status>completed</status><summary>셸 끝</summary></task-notification>");
        assert_eq!((n.task_id, n.tool_use_id, n.tokens), (None, None, None));
        assert_eq!(status_of_note(Some("completed")), "completed");
        assert_eq!(status_of_note(Some("failed")), "failed");
        assert_eq!(status_of_note(None), "completed");
    }

    #[test]
    fn hold_rule_and_finish_text() {
        let c = counts([(true, "running"), (true, "completed"), (false, "completed")]);
        assert_eq!(c, Counts { total: 3, running_bg: 1, failed: 0, stopped: 0 });
        assert!(hold_finish(&c, false, true, Some(60_000)), "백그라운드 하위가 돌면 미룬다");
        assert!(!hold_finish(&c, true, true, Some(60_000)), "다음 요청이 시작되면 미루지 않는다");
        assert!(!hold_finish(&c, false, false, Some(60_000)), "부모가 사라지면 푼다");
        assert!(!hold_finish(&c, false, true, Some(HOLD_RELEASE_MS + 1)), "30분 조용하면 푼다");
        assert!(!hold_finish(&c, false, true, None));
        let f = counts([(true, "running"), (true, "failed")]);
        assert!(!hold_finish(&f, false, true, Some(1)), "부모가 끝난 뒤 실패는 바로 알린다");
        let fg = counts([(false, "running")]);
        assert!(!hold_finish(&fg, false, true, Some(1)), "포그라운드 하위는 부모가 기다린다 — 미루지 않는다");
        assert_eq!(finish_text(&counts([(true, "completed"), (true, "completed")]), "정리했습니다"), "하위 2개 끝남 — 정리했습니다");
        assert_eq!(finish_text(&counts([(true, "completed"), (true, "failed"), (true, "stopped")]), ""), "하위 3개 끝남(실패 1 · 중단 1)");
        assert_eq!(finish_text(&Counts::default(), "그대로"), "그대로");
    }

    #[test]
    fn fail_text_names_the_failed_subagents() {
        let row = |d: &str, k: &str, r: Option<&str>| (d.to_string(), k.to_string(), r.map(str::to_string));
        assert_eq!(fail_text(&[row("테스트 정리", "research", Some("권한이 없어 멈춤"))]), "하위 「테스트 정리」 실패 — 권한이 없어 멈춤");
        assert_eq!(fail_text(&[row("", "research", None)]), "하위 「research」 실패", "설명이 없으면 종류");
        assert_eq!(fail_text(&[row(" ", "", Some(" "))]), "하위 「하위 에이전트」 실패");
        assert_eq!(fail_text(&[row("가", "x", Some("a")), row("나", "x", None)]), "하위 2개 실패 — 「가」 · 「나」");
    }

    #[test]
    fn result_agent_id_reads_only_that_field() {
        #[derive(serde::Deserialize)]
        struct L {
            #[serde(rename = "toolUseResult", default, deserialize_with = "de_result_agent_id")]
            r: Option<String>,
        }
        let p = |s: &str| serde_json::from_str::<L>(s).unwrap().r;
        assert_eq!(p(r#"{"toolUseResult":{"status":"async_launched","agentId":"a0b1c2d3e4f5a6b7c","isAsync":true,"nested":{"agentId":"x"}}}"#).as_deref(), Some("a0b1c2d3e4f5a6b7c"));
        assert_eq!(p(r#"{"toolUseResult":"Error: denied"}"#), None, "문자열 결과에도 줄 전체가 깨지지 않는다");
        assert_eq!(p(r#"{"toolUseResult":[1,{"a":2}]}"#), None);
        assert_eq!(p(r#"{"toolUseResult":null}"#), None);
        assert_eq!(p(r#"{}"#), None);
        assert_eq!(p(r#"{"toolUseResult":{"agentId":7}}"#), None);
    }

    #[test]
    fn sender_label_prefers_description() {
        assert_eq!(sender_label(Some("README 요약"), Some("research")), "하위 에이전트 · README 요약");
        assert_eq!(sender_label(None, Some("research")), "하위 에이전트 · research");
        assert_eq!(sender_label(Some(" "), None), "하위 에이전트");
    }
}
