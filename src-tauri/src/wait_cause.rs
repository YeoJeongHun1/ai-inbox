//! 터미널 확인 창(`must` 의 `wait` 항목)이 **무엇을** 묻고 **왜 앱이 받지 못했는지**(0.13.1).
//!
//! `wait` 항목은 세션이 확인을 기다리는데(`turn.status='waiting'`) 허용 확인 훅(`ai-inbox permit`)의 요청이 없을 때 생긴다. 0.13.0 은 본 대화
//! 기록의 마지막 도구 이름만 보였는데, 두 가지가 틀렸다(실사고):
//! 1. **하위 에이전트가 물으면 엉뚱한 도구**가 보였다 — 하위 에이전트의 도구 호출은 본 기록이 아니라 `<기록>/subagents/agent-<id>.jsonl` 에 있다
//!    (본 에이전트의 끝난 Bash 가 "Bash 승인"으로 보였는데 실제로는 백그라운드 하위 에이전트의 Computer Use 앱 허용 창이었다).
//! 2. **까닭이 한 문장**("훅 미설치 · 계획 승인 · 받지 않는 질문 꼴")이었다 — 실제 까닭은 창의 종류마다 다르다.
//!
//! Claude Code 2.1.295 실측(격리 HOME · 가짜 API · 대화형 가상 터미널): `PermissionRequest` 훅은 일반 도구(Bash·Write…) · MCP 도구 ·
//! `AskUserQuestion` · `ExitPlanMode` · bypass 모드의 위험 경로 rm 확인에서 불린다. **Computer Use 의 앱 허용 창**("Computer Use wants to
//! control these apps")은 권한 확인이 아니라 도구 안에서 여는 대화 상자(`requestDialog` · 종류 `computer_use_approval`)라 어떤 훅도 불리지
//! 않는다 — 앱이 답할 길이 없다. 알림 훅은 둘 다 같은 글("Claude needs your permission")이라 알림만으로는 가를 수 없어 기록을 본다.
//!
//! 0.14.0 — **허용 확인 훅이 불리지 않는 창은 앱·폰이 답할 길이 없다**(Claude Code 의 안전 설계 — 우회하지 않는다). 그런 창은 까닭을 따로 두고
//! (`pc_only` — Computer Use 앱 허용 · 다른 세션이 보낸 메시지 승인 · 사용량 동의 · 그 밖의 대화 상자) 앱·폰 알림이 "이 창은 PC 화면에서 직접 눌러야
//! 합니다"로 안내한다. 무엇인지는 알림 훅의 글로 가른다(2.1.296 실행 파일의 대화 상자 → 알림 글 표 — 메시지 승인은 "A message from another session needs
//! your approval", 사용량 동의는 "Session paused"). 대화 기록을 읽었는데 결과를 기다리는 도구 호출이 없으면 본 기록의 **마지막 도구 이름을 쓰지 않는다**
//! (0.13.0 은 끝난 Bash 를 "Bash 승인"으로 보였는데 실제로는 메시지 승인 창이었다) — 기록을 읽지 못할 때만 예전처럼 마지막 도구로 본다.
//!
//! 읽기만 한다(기록 꼬리 최대 [`TAIL`] · 하위 에이전트 기록은 그 요청이 시작한 뒤 바뀐 것 최대 [`MAX_AGENTS`]개). 같은 파일 크기·시각이면 앞 결과를 쓴다.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

/// 기록마다 읽는 꼬리(바이트)
const TAIL: u64 = 1024 * 1024;
/// 살펴보는 하위 에이전트 기록 수(최근 바뀐 것부터)
const MAX_AGENTS: usize = 24;

/// Computer Use 의 앱 허용·가르치기 허용 — 권한 확인이 아니라 도구 안의 대화 상자(훅이 불리지 않는다)
pub const CU_ACCESS: [&str; 2] = ["mcp__computer-use__request_access", "mcp__computer-use__request_teach_access"];

/// 확인을 기다리는(결과가 아직 없는) 도구 호출
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// 호출 시각(기록의 ISO)
    pub at: String,
    /// 하위 에이전트의 호출이면 그 종류(`agent-<id>.meta.json` 의 `agentType`, 없으면 "하위 에이전트")
    pub agent: Option<String>,
}

/// 터미널 확인 창의 까닭
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// 묻는 도구(모르면 None) — 허용 확인이 아닌 대화 상자(`peer_msg`·`usage`·`dialog`)면 그 창의 이름(`dialog_of`)
    pub tool: Option<String>,
    pub agent: Option<String>,
    /// cu_access · peer_msg · usage · dialog(앱이 받을 수 없는 창 — `pc_only`) · plan · ask_shape · no_hook · expired · passed · no_request · unknown
    pub cause: &'static str,
    /// expired 일 때 앱이 기다린 시간(초)
    pub wait_s: Option<i64>,
}

/// 앱·폰이 답할 수 없는 창(허용 확인 훅이 불리지 않는 Claude Code 대화 상자) — PC 화면에서 직접 눌러야 한다
pub fn pc_only(cause: &str) -> bool {
    matches!(cause, "cu_access" | "peer_msg" | "usage" | "dialog")
}

/// 앱·폰이 답할 수 없는 창의 안내(알림 본문 · 폰 목록 `terminal[].note`)
pub const PC_ONLY_NOTE: &str = "이 창은 PC 화면에서 직접 눌러야 합니다";
/// 앱이 받을 수 있는 종류인데 이번엔 받지 못한 창의 안내
pub const TERMINAL_NOTE: &str = "PC 의 터미널에서 답하세요";

pub fn note(cause: &str) -> &'static str {
    if pc_only(cause) {
        PC_ONLY_NOTE
    } else {
        TERMINAL_NOTE
    }
}

/// 알림 훅의 글로 가르는, 허용 확인이 아닌 창 — (까닭, 무엇). Claude Code 2.1.296 실행 파일의 대화 상자 → 알림 글 표에서 고른 것.
/// 일반 글("Claude needs your permission")은 도구 허용과 Computer Use 등이 같이 써서 여기서 가르지 않는다
pub fn dialog_of(msg: &str) -> Option<(&'static str, &'static str)> {
    let m = msg.trim();
    if m.contains("message from another session") {
        return Some(("peer_msg", "다른 세션이 보낸 메시지 승인"));
    }
    if m == "Session paused" {
        return Some(("usage", "사용량 동의(사용량 크레딧으로 계속 · 모델 바꾸기)"));
    }
    const OTHER: [(&str, &str); 10] = [
        ("needs network access", "샌드박스 네트워크 허용"),
        ("wants to use your browser", "브라우저 사용 허용"),
        ("Setting up Claude in Chrome", "Chrome 연결 설정"),
        ("MCP server needs your input", "MCP 입력 요청"),
        ("Managed settings need your review", "관리 설정 검토"),
        ("proposed a session goal", "세션 목표 제안"),
        ("approval for a review artifact", "검토 결과물 승인"),
        ("Auto-mode setup", "auto 모드 설정 검토"),
        ("classifier billing notice", "auto 모드 과금 안내 확인"),
        ("Teammate setup needs your input", "팀원 설정"),
    ];
    OTHER.iter().find(|(k, _)| m.contains(k)).map(|(_, w)| ("dialog", *w))
}

/// 무엇을 묻는 창인가(짧게 — 폰 목록 `terminal[].what`)
pub fn what(p: &Probe) -> String {
    let what = match (p.cause, p.tool.as_deref()) {
        ("cu_access", _) => "Computer Use 앱 허용".to_string(),
        ("plan", _) => "계획 승인".to_string(),
        ("peer_msg" | "usage" | "dialog", Some(t)) => t.to_string(),
        ("peer_msg", None) => "다른 세션이 보낸 메시지 승인".to_string(),
        ("usage", None) => "사용량 동의".to_string(),
        ("dialog", None) => "도구 승인이 아닌 확인 창".to_string(),
        (_, Some("AskUserQuestion")) => "질문".to_string(),
        (_, Some(t)) => format!("{t} 승인"),
        (_, None) => "확인 창".to_string(),
    };
    match &p.agent {
        Some(a) => format!("하위 에이전트({a}) {what}"),
        None => what,
    }
}

/// 한 줄 요약(목록·사이드바·알림) — "<누가> <무엇> — 터미널에서 답하기", 앱·폰이 답할 수 없는 창은 "… — PC 화면에서 직접 눌러야 합니다"
pub fn summary(p: &Probe) -> String {
    let tail = if pc_only(p.cause) { "PC 화면에서 직접 눌러야 합니다" } else { "터미널에서 답하기" };
    format!("{} — {tail}", what(p))
}

/// 까닭을 정한다. `main_tool` = 본 기록의 마지막 도구 단계(DB) — 기록을 읽지 못하면 이것으로 본다.
/// `permit_ready` = 허용 확인 훅이 settings.json 에 지금 실행 파일로 걸려 있나
#[allow(clippy::too_many_arguments)]
pub fn probe(
    conn: &Connection,
    sid: &str,
    transcript: Option<&str>,
    prompt_at: &str,
    notify_at: Option<&str>,
    notify_msg: Option<&str>,
    main_tool: Option<&str>,
    permit_ready: &dyn Fn() -> bool,
) -> Probe {
    let path = transcript.filter(|p| !p.is_empty()).map(Path::new);
    let call = path.and_then(|p| pending_cached(sid, p, prompt_at, notify_at));
    // 기록을 읽을 수 있는데 결과를 기다리는 도구 호출이 없으면 도구 허용 창이 아니다 — 본 기록의 마지막(끝난) 도구 이름을 쓰지 않는다
    let readable = path.is_some_and(|p| stat(p).is_some());
    let (tool, agent, at) = match &call {
        Some(c) => (Some(c.tool.clone()), c.agent.clone(), Some(c.at.clone())),
        None if readable => (None, None, None),
        None => (main_tool.map(str::to_string), None, None),
    };
    let plan_note = notify_msg.is_some_and(|m| m.to_lowercase().contains("approval for the plan"));
    let mk = |cause: &'static str, wait_s: Option<i64>| Probe { tool: tool.clone(), agent: agent.clone(), cause, wait_s };
    // 알림 글이 허용 확인이 아닌 대화 상자(메시지 승인 · 사용량 동의 …)를 가리킨다 — 그 알림이 결과를 기다리는 호출보다 늦을 때만(앞선 도구 창 위에 뜬 창)
    let fresh = notify_at.is_none_or(|n| n >= prompt_at);
    let dialog = notify_msg.and_then(dialog_of).filter(|_| {
        fresh
            && match (&at, notify_at) {
                (Some(a), Some(n)) => n >= a.as_str(),
                (Some(_), None) => false,
                (None, _) => true,
            }
    });
    match tool.as_deref() {
        Some(t) if CU_ACCESS.contains(&t) => return mk("cu_access", None),
        Some("ExitPlanMode") => return mk("plan", None),
        _ if plan_note => return Probe { tool: Some("ExitPlanMode".into()), agent: agent.clone(), cause: "plan", wait_s: None },
        _ => {}
    }
    if let Some((cause, label)) = dialog {
        return Probe { tool: Some(label.to_string()), agent: None, cause, wait_s: None };
    }
    if tool.is_none() {
        return mk("unknown", None);
    }
    if !permit_ready() {
        return mk("no_hook", None);
    }
    // 앱이 받았던 훅 요청(이 창 무렵 이후) — 기다리다 넘긴 것이면 그 까닭
    let from = at.as_deref().map(|a| crate::time::ms_of_iso(a).map(|m| crate::time::iso_from_ms(m - 10_000)).unwrap_or_else(|| a.to_string())).unwrap_or_else(|| prompt_at.to_string());
    let row: Option<(String, String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT state, created_at, expires_at, tool_name FROM prompt WHERE session_id = ?1 AND source = 'hook' AND created_at >= ?2 ORDER BY created_at DESC LIMIT 1",
            params![sid, from],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .ok()
        .flatten();
    if let Some((state, created, expires, row_tool)) = row {
        if row_tool.is_none() || row_tool == tool {
            match state.as_str() {
                "expired" => {
                    let w = match (crate::time::ms_of_iso(&created), expires.as_deref().and_then(crate::time::ms_of_iso)) {
                        (Some(c), Some(e)) if e > c => Some((e - c + 500) / 1000),
                        _ => None,
                    };
                    return mk("expired", w);
                }
                "cancelled" => return mk("passed", None),
                _ => {}
            }
        }
    }
    if tool.as_deref() == Some("AskUserQuestion") {
        return mk("ask_shape", None);
    }
    mk("no_request", None)
}

type Sig = Vec<(String, u64, u128)>;
/// 세션 → (파일 서명 · 요청 시각 · 알림 시각 · 결과)
type Cached = (Sig, String, Option<String>, Option<Call>);
static CACHE: Mutex<Option<HashMap<String, Cached>>> = Mutex::new(None);

fn stat(p: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some((m.len(), t))
}

/// 하위 에이전트 기록 폴더 — `<기록 경로에서 .jsonl 을 뗀 것>/subagents`
pub fn subagents_dir(transcript: &Path) -> PathBuf {
    transcript.with_extension("").join("subagents")
}

fn pending_cached(sid: &str, transcript: &Path, prompt_at: &str, notify_at: Option<&str>) -> Option<Call> {
    let since_ms = crate::time::ms_of_iso(prompt_at).unwrap_or(0).max(0) as u128;
    let mut files: Vec<(PathBuf, u64, u128)> = Vec::new();
    if let Some((len, t)) = stat(transcript) {
        files.push((transcript.to_path_buf(), len, t));
    }
    let mut agents: Vec<(PathBuf, u64, u128)> = std::fs::read_dir(subagents_dir(transcript))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("agent-") && n.ends_with(".jsonl")))
                .filter_map(|p| stat(&p).map(|(l, t)| (p, l, t)))
                .filter(|(_, _, t)| *t + 5_000 >= since_ms)
                .collect()
        })
        .unwrap_or_default();
    agents.sort_by_key(|a| std::cmp::Reverse(a.2));
    agents.truncate(MAX_AGENTS);
    files.extend(agents);
    let sig: Sig = files.iter().map(|(p, l, t)| (p.to_string_lossy().into_owned(), *l, *t)).collect();
    let note = notify_at.map(str::to_string);
    if let Ok(g) = CACHE.lock() {
        if let Some((s, pa, na, call)) = g.as_ref().and_then(|m| m.get(sid)) {
            if *s == sig && pa == prompt_at && *na == note {
                return call.clone();
            }
        }
    }
    let call = pending_call(&files, prompt_at, notify_at);
    if let Ok(mut g) = CACHE.lock() {
        let m = g.get_or_insert_with(HashMap::new);
        if m.len() > 64 {
            m.clear();
        }
        m.insert(sid.to_string(), (sig, prompt_at.to_string(), note, call.clone()));
    }
    call
}

/// 결과가 없는 도구 호출 중 확인 창일 만한 것 — 요청 시작 뒤 · 알림 시각(있으면 +2초) 전 · 가장 늦은 것.
/// 하위 에이전트를 띄우는 호출(Agent·Task)은 그 에이전트가 끝날 때까지 결과가 없어 뺀다
fn pending_call(files: &[(PathBuf, u64, u128)], prompt_at: &str, notify_at: Option<&str>) -> Option<Call> {
    let upto = notify_at.and_then(crate::time::ms_of_iso).map(|m| crate::time::iso_from_ms(m + 2_000));
    let mut best: Option<Call> = None;
    for (i, (path, _, _)) in files.iter().enumerate() {
        let agent = (i > 0 || is_agent_file(path)).then(|| agent_type(path));
        for (tool, at) in unresolved(path) {
            if at.as_str() < prompt_at || upto.as_deref().is_some_and(|u| at.as_str() > u) || matches!(tool.as_str(), "Agent" | "Task") {
                continue;
            }
            if best.as_ref().is_none_or(|b| at > b.at) {
                best = Some(Call { tool, at, agent: agent.clone() });
            }
        }
    }
    best
}

fn is_agent_file(p: &Path) -> bool {
    p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "subagents")
}

fn agent_type(p: &Path) -> String {
    let meta = p.with_extension("meta.json");
    std::fs::read(&meta)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("agentType").and_then(Value::as_str).map(|s| crate::text::safe(s, 40)))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "하위 에이전트".into())
}

/// 기록 꼬리에서 결과가 없는 tool_use (이름, 시각)
fn unresolved(path: &Path) -> Vec<(String, String)> {
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(TAIL);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.take(TAIL).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let mut uses: Vec<(String, String, String)> = Vec::new();
    let mut done: HashSet<String> = HashSet::new();
    for (n, line) in buf.split(|b| *b == b'\n').enumerate() {
        if (from != 0 && n == 0) || line.is_empty() {
            continue;
        }
        let Ok(s) = std::str::from_utf8(line) else { continue };
        if !s.contains("\"tool_use\"") && !s.contains("\"tool_result\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(s) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(content) = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else { continue };
        for c in content {
            match c.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    if let (Some(id), Some(name)) = (c.get("id").and_then(Value::as_str), c.get("name").and_then(Value::as_str)) {
                        uses.push((id.to_string(), crate::text::safe(name, 120), at.clone()));
                    }
                }
                Some("tool_result") => {
                    if let Some(id) = c.get("tool_use_id").and_then(Value::as_str) {
                        done.insert(id.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    uses.into_iter().filter(|(id, _, at)| !done.contains(id) && !at.is_empty()).map(|(_, n, at)| (n, at)).collect()
}

#[cfg(test)]
#[path = "wait_cause_tests.rs"]
mod tests;
