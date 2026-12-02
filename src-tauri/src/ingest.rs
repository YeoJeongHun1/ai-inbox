//! 수집 엔진 — 대화 기록(JSONL)을 증분으로 읽어 "요청 1건 = turn 1행" 으로 조립한다.
//! Claude Code(~/.claude/projects) 와 Codex(~/.codex/sessions — 해석은 `ingest_codex.rs`) 를 같은 표로 모은다.
//!
//! Claude Code 쪽 신호는 세 갈래다.
//!   1. 대화 기록 파일(정본) — 요청·중간 보고·도구·토큰·턴 종료(turn_duration)·요약(away_summary)
//!   2. 훅 스풀 — Stop·Notification(권한 대기)·SessionEnd 를 즉시 알려 준다
//!   3. 살아 있는 세션 등록부(~/.claude/sessions/{pid}.json) — busy/idle, 프로세스 생존
//!
//! 요청의 경계: 사람이 친 줄(origin.kind=human) 또는 다른 세션이 보낸 메시지(peer).
//! 백그라운드 작업 완료 알림(task-notification)·한도 리셋 후 이어가기(auto-continuation)는
//! 새 요청이 아니라 **같은 요청의 연장**이다 — 결과 보고는 대개 그 뒤에 나온다.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{db, oneshot, paths, text, time};

#[path = "ingest_codex.rs"]
mod cx;

/// 파서 규칙이 바뀌면 올린다 → 다음 실행 때 백필 기간 안의 파일을 처음부터 다시 읽는다
/// (읽음·별표 같은 사용자 상태는 upsert 가 건드리지 않으므로 보존된다).
/// 15: Windows 에서 도구 대상 경로(`turn_touch`)를 드라이브 문자째(`C:/…`) 모은다(`tags::collect_touched`)
/// 16: 앱에서 보낸 말(입력창·예약·폰 답)은 답 없이 끝나도 숨기지 않는다 — 그렇게 사라진 말을 다시 보이게
/// 17: 이름이 Conoti AI 로 바뀌어 세션 머리말이 둘(새·옛) — 두 머리말을 다 떼고 출처를 같게 매긴다(`conoti::strip_header`)
/// 18: "답이 필요해요"(`needs_input`) 판정을 넓힘 — 끝 선택지 목록 건너뛰기·"고르세요" 같은 물음표 없는 물음, 조건부 끝맺음 인사는 제외(`text::ask_line`)
/// 19: 질문 도구(AskUserQuestion) 단계에 물음뿐 아니라 선택지까지 여러 줄로 남긴다(`text::ask_question_text`) — 카드·알림이 접지 않고 보인다
/// 20: 세션이 실제로 돈 공급자(`session.provider` — Codex `session_meta.model_provider`, Claude 는 기록의 API 표시 `claude_api_of`)를 모은다 ·
///     질문 도구의 물음·선택지를 2,000자에서 자르지 않는다
/// 21: 앱에서 보낸 설문 답의 민감 칸 값을 가린 채 저장한다(`prompt::mask_secrets` — 그 판부터 보낸 답에만 표시가 있다)
/// 22: 민감 답 메아리는 그 답 요청의 단계·도구 결과·요약·태그 재료에도 같은 함수로 가린다.
/// 23: 메아리 경계 — 한글·구두점은 경계(띄어 쓰지 않은 조사가 붙은 값도 가림) · 값은 보낸 말 줄에서 다시 읽고 규칙(`echo_rule`)만 저장해
///     다시 읽어도 가림이 유지된다
pub const PARSER_VERSION: &str = "24";

const FINISHED: &[&str] = &["done", "interrupted", "stopped"];
/// 모델을 부르지 않는 설정 명령 — 인자가 있어도 도는 동안부터 숨긴다(`flush_turn` 의 hidden)
const LOCAL_SETTING_CMDS: [&str; 2] = ["/model", "/effort"];
/// 이보다 오래 조용하고 프로세스도 없으면 멈춘 것으로 본다.
const DEAD_QUIET_MS: i64 = 120_000;
/// 앱이 꺼져 있던 동안 끝난 요청까지 한꺼번에 알리지 않는다.
const NOTIFY_WINDOW_MS: i64 = 10 * 60_000;
/// 부모가 쉬는 중에 실패한 하위는 부모의 후속 정리를 기다리지 않고 이만큼 뒤 알린다(그 안에 후속 정리가 끝나면 끝남 알림 하나로 —
/// 본문에 "실패 k"). 수집 주기(1.5초) 두 번 안쪽
const SUB_FAIL_DEBOUNCE_MS: i64 = 3_000;
/// 1회성으로 숨긴 Codex 기록(`oneshot.rs`)의 `source_file.skipped` 표시 — 다시 켤 때 숨김을 이어 간다(세션 ID 칸은 비운다 · 0/1 은 원래 뜻)
const SHOT_HIDDEN_MARK: i64 = 2;

// ── 대화 기록 한 줄 (필요한 칸만) ──────────────────────────────────────────

#[derive(Deserialize, Default)]
struct Origin {
    kind: Option<String>,
    /// 하위 에이전트가 부모에게 보낸 말(`kind=peer`)이면 그 하위의 `agentId` — 새 요청이 아니다(`subagent.rs`)
    #[serde(rename = "senderTaskId")]
    sender_task_id: Option<String>,
}

#[derive(Deserialize, Default)]
struct Message {
    /// API 가 준 메시지 ID — Anthropic 기본 API `msg_…` · Bedrock `msg_bdrk_…` · Vertex `msg_vrtx_…`
    id: Option<String>,
    model: Option<String>,
    content: Option<Value>,
    usage: Option<Value>,
}

#[derive(Deserialize, Default)]
struct Line {
    #[serde(rename = "type")]
    typ: Option<String>,
    subtype: Option<String>,
    uuid: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: bool,
    #[serde(rename = "isApiErrorMessage", default)]
    is_api_error: bool,
    origin: Option<Origin>,
    /// Claude Code 진입점(`cli` · `sdk-cli` = `claude -p` …) — 1회성 판별(`oneshot.rs`)
    entrypoint: Option<String>,
    #[serde(rename = "promptSource")]
    prompt_source: Option<String>,
    message: Option<Message>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    effort: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "gitBranch")]
    git_branch: Option<String>,
    version: Option<String>,
    #[serde(rename = "customTitle")]
    custom_title: Option<String>,
    #[serde(rename = "agentName")]
    agent_name: Option<String>,
    content: Option<Value>,
    #[serde(rename = "durationMs")]
    duration_ms: Option<i64>,
    #[serde(rename = "pendingBackgroundAgentCount")]
    pending_bg: Option<i64>,
    #[serde(rename = "totalCostUSD")]
    total_cost: Option<f64>,
    #[serde(rename = "totalLinesAdded")]
    lines_added: Option<i64>,
    #[serde(rename = "totalLinesRemoved")]
    lines_removed: Option<i64>,
    /// 작업 도중 들어온 입력(`queued_command`) 등
    attachment: Option<Value>,
    /// 도구 결과 줄의 `toolUseResult.agentId` 만(하위를 띄운 `Agent` 호출의 결과 — 큰 결과를 값으로 만들지 않는다)
    #[serde(rename = "toolUseResult", default, deserialize_with = "crate::subagent::de_result_agent_id")]
    result_agent_id: Option<String>,
}

// ── 요청 하나를 조립하는 누산기 ─────────────────────────────────────────────

#[derive(Clone, Default)]
struct Usage {
    input: i64,
    output: i64,
    thinking: i64,
    cc5m: i64,
    cc1h: i64,
    cache_read: i64,
    web_search: i64,
    web_fetch: i64,
}

impl Usage {
    fn from(v: &Value) -> Usage {
        // 비정상적으로 큰 값이 합계를 넘치게 하지 않도록 호출 하나당 100억 토큰으로 자른다
        let n = |x: Option<&Value>| x.and_then(Value::as_i64).unwrap_or(0).clamp(0, 10_000_000_000);
        let cc = v.get("cache_creation");
        let (cc5m, cc1h) = match cc {
            Some(c) if c.is_object() => (
                n(c.get("ephemeral_5m_input_tokens")),
                n(c.get("ephemeral_1h_input_tokens")),
            ),
            _ => (n(v.get("cache_creation_input_tokens")), 0),
        };
        let stu = v.get("server_tool_use");
        Usage {
            input: n(v.get("input_tokens")),
            output: n(v.get("output_tokens")),
            thinking: n(v.get("output_tokens_details").and_then(|d| d.get("thinking_tokens"))),
            cc5m,
            cc1h,
            cache_read: n(v.get("cache_read_input_tokens")),
            web_search: n(stu.and_then(|s| s.get("web_search_requests"))),
            web_fetch: n(stu.and_then(|s| s.get("web_fetch_requests"))),
        }
    }
    /// 스트리밍 중간본이 같은 requestId 로 여러 줄 온다 → 칸마다 최댓값
    fn merge(&mut self, o: &Usage) {
        self.input = self.input.max(o.input);
        self.output = self.output.max(o.output);
        self.thinking = self.thinking.max(o.thinking);
        self.cc5m = self.cc5m.max(o.cc5m);
        self.cc1h = self.cc1h.max(o.cc1h);
        self.cache_read = self.cache_read.max(o.cache_read);
        self.web_search = self.web_search.max(o.web_search);
        self.web_fetch = self.web_fetch.max(o.web_fetch);
    }
    fn context(&self) -> i64 {
        self.input + self.cc5m + self.cc1h + self.cache_read
    }
}

#[derive(Clone)]
struct Step {
    at: Option<String>,
    kind: &'static str,
    name: Option<String>,
    text: String,
}

#[derive(Clone)]
struct Sub {
    agent_type: String,
    description: String,
    background: bool,
    started_at: Option<String>,
    ended_at: Option<String>,
    /// 띄운 `Agent` 호출 ID
    tool_id: String,
    /// Claude `agentId`(도구 결과·작업 알림 `task-id`·하위가 보낸 말 `senderTaskId` 에 같은 값)
    key: Option<String>,
    /// running | completed | failed | stopped
    status: &'static str,
    /// 알림의 `<subagent_tokens>`(표시용 — 요청 토큰에 더하지 않는다)
    tokens: Option<i64>,
    /// 알림 요약 한 줄(가림)
    result: Option<String>,
}

impl Sub {
    fn new(agent_type: String, description: String, background: bool, started_at: Option<String>, tool_id: String) -> Sub {
        Sub { agent_type, description, background, started_at, ended_at: None, tool_id, key: None, status: "running", tokens: None, result: None }
    }

    fn finish(&mut self, at: &Option<String>, status: &'static str) {
        if self.ended_at.is_none() {
            self.ended_at = at.clone();
        }
        self.status = status;
    }

    fn apply(&mut self, at: &Option<String>, n: &crate::subagent::TaskNote) {
        self.finish(at, crate::subagent::status_of_note(n.status.as_deref()));
        if n.tokens.is_some() {
            self.tokens = n.tokens;
        }
        let line = text::safe(text::first_line(&n.summary), 200);
        if !line.trim().is_empty() {
            self.result = Some(line);
        }
        if self.key.is_none() {
            self.key = n.task_id.clone().filter(|k| crate::subagent::looks_like_agent_id(k));
        }
    }
}

/// 이번 읽기에서 메모리에 없는(이미 저장한) 요청의 하위 줄을 끝내는 알림 — 읽기를 마친 뒤 SQL 로 고친다
#[derive(Clone, Debug)]
struct LateSub {
    /// 띄운 요청(prompt_uuid · 순번) — 모르면 열쇠로 찾는다(앱 재시작 뒤)
    home: Option<(String, usize)>,
    task_id: Option<String>,
    tool_id: Option<String>,
    at: Option<String>,
    note: crate::subagent::TaskNote,
}

/// 부모가 쉬는 중(또는 다음 요청으로 넘어간 뒤)에 실패로 끝난 하위 — 이번 읽기에서 본 것. 저장하기 전에 DB 의 앞 상태와 대조해
/// 새 실패만 알림 대기로 넘긴다(`Ingestor::settle_sub_fails`)
#[derive(Clone, Debug)]
struct SubFail {
    /// 띄운 요청 prompt_uuid · 하위 순번
    uuid: String,
    seq: usize,
    at: Option<String>,
}

/// 알림 대기 중인 하위 실패 — 짧은 유예(`SUB_FAIL_DEBOUNCE_MS`) 뒤 한 번. 그 사이 그 요청의 끝남 알림이 나가면 따로 알리지 않는다
#[derive(Clone, Debug)]
struct PendingFail {
    turn_id: i64,
    seq: i64,
    session_id: String,
    /// 수집기가 이 실패를 본 때(ms)
    seen_ms: i64,
}

#[derive(Clone)]
struct PlanItem {
    text: String,
    status: String,
}

#[derive(Clone)]
struct TurnAcc {
    uuid: String,
    prompt_at: String,
    prompt_text: String,
    /// 앱이 보낸 답 글의 민감 칸 답 줄(메모리만 — 이 요청의 응답에 다시 적힌 값을 가리는 재료, `prompt::EchoSource`). DB에는 저장하지 않는다.
    echo_src: Option<crate::prompt::EchoSource>,
    /// 작업 중에 받은 답의 재료. 이후 모델/도구 출력만 가리고 앞서 쓴 글은 건드리지 않는다.
    echo_follow: Vec<crate::prompt::EchoSource>,
    slash: Option<String>,
    origin: String,
    source: Option<String>,
    peer_name: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,

    understanding: Option<String>,
    saw_tool: bool,
    plan: Vec<PlanItem>,
    response: Option<String>,
    summary: Option<String>,
    first_reply_at: Option<String>,
    last_activity_at: Option<String>,
    stopped_at: Option<String>,
    interrupted_at: Option<String>,
    pending_bg: i64,
    active_ms: i64,

    calls: HashMap<String, Usage>,
    call_order: Vec<String>,
    models: BTreeMap<String, i64>,
    efforts: BTreeMap<String, i64>,
    tools: BTreeMap<String, i64>,
    files: BTreeMap<String, i64>,
    /// 읽거나 고친 경로·명령 속 절대경로(태깅 신호, `tags::collect_touched`)
    touched: BTreeSet<String>,
    subs: Vec<Sub>,
    sub_by_tool: HashMap<String, usize>,
    /// 하위 완료 알림 뒤 부모가 자동으로 이어 쓴 횟수(`turn.followups`)
    followups: i64,
    /// 이번 다시 돎이 하위 완료 알림 때문이다 — 끝남 알림을 다시 내지 않는다(요청당 한 번)
    rerun_by_sub: bool,
    pending_ask: Option<String>,
    errors: i64,
    task_notes: i64,
    steps: Vec<Step>,
    /// 다음 요청이 시작돼 이 요청이 닫혔다
    closed: bool,
    /// 이번 실행에서 DB 에 이미 쓴 step 수 (step 은 append-only 라 새 것만 넣는다)
    steps_saved: usize,
    dirty: bool,
    /// 모델이 일하는 도중에 사용자가 보낸 말 — 원래 요청과 따로 한 쌍으로 보인다(숨기지 않는다)
    side: bool,
    /// 그 말을 받은 직후 모델 응답의 requestId — 이 응답 안의 글만 답으로 친다
    reply_req: Option<String>,
    /// Codex 턴 — 끝남 판정이 다르다(턴 끝 줄이 기록에 분명히 있고, 살아 있음은 잠금 파일로 본다)
    codex: bool,
    /// 대기 훅이 넣은 말 — 첫 답 첫머리의 받은 말 인용(`text::strip_echo`)을 뗀다
    echo: bool,
    /// 작업 중에 보낸 말: 받은 직후 응답이 지나갔다(바로 단 글 모으기 끝)
    answered: bool,
    /// 작업 중에 보낸 말: 그 말을 받은 앞 요청의 상태 — 앞 요청이 끝날 때까지 "작업 중", 끝나면 그 최종 답을 받는다
    follow: Option<String>,
}

impl TurnAcc {
    fn new(uuid: String, at: String, line: &Line, text: String, slash: Option<String>, origin: &str, peer: Option<String>) -> TurnAcc {
        TurnAcc {
            uuid,
            prompt_at: at,
            prompt_text: text,
            echo_src: if matches!(origin, "inbox" | "sched") {
                let raw = line.message.as_ref().and_then(|m| m.content.as_ref()).or(line.content.as_ref())
                    .map(text::text_of).or_else(|| line.attachment.as_ref().and_then(|a| a.get("prompt")).map(text::text_of)).unwrap_or_default();
                crate::prompt::echo_source(&raw)
            } else { None },
            echo_follow: Vec::new(),
            slash,
            origin: origin.to_string(),
            source: line.prompt_source.clone(),
            peer_name: peer,
            cwd: line.cwd.clone(),
            branch: line.git_branch.clone(),
            understanding: None,
            saw_tool: false,
            plan: Vec::new(),
            response: None,
            summary: None,
            first_reply_at: None,
            last_activity_at: None,
            stopped_at: None,
            interrupted_at: None,
            pending_bg: 0,
            active_ms: 0,
            calls: HashMap::new(),
            call_order: Vec::new(),
            models: BTreeMap::new(),
            efforts: BTreeMap::new(),
            tools: BTreeMap::new(),
            files: BTreeMap::new(),
            touched: BTreeSet::new(),
            subs: Vec::new(),
            sub_by_tool: HashMap::new(),
            followups: 0,
            rerun_by_sub: false,
            pending_ask: None,
            errors: 0,
            task_notes: 0,
            steps: Vec::new(),
            closed: false,
            steps_saved: 0,
            dirty: true,
            side: false,
            reply_req: None,
            codex: false,
            echo: false,
            answered: false,
            follow: None,
        }
    }

    fn touch(&mut self, at: &Option<String>) {
        if let Some(a) = at {
            if self.last_activity_at.as_deref().map(|l| a.as_str() > l).unwrap_or(true) {
                self.last_activity_at = Some(a.clone());
            }
        }
        self.dirty = true;
    }

    fn step(&mut self, at: &Option<String>, kind: &'static str, name: Option<String>, text: String) {
        self.steps.push(Step { at: at.clone(), kind, name, text });
        self.dirty = true;
    }

    fn api_calls(&self) -> i64 {
        self.calls.len() as i64
    }

    /// 앱(입력창·예약·폰 답·이미지 위임 결과)에서 보낸 말
    fn from_app(&self) -> bool {
        matches!(self.origin.as_str(), "inbox" | "sched" | "image" | "task") || crate::conoti::is_phone_reply(&self.prompt_text)
    }

    /// 모델이 아무것도 내놓지 못한 요청(호출 0·답 없음)
    fn no_answer(&self) -> bool {
        self.api_calls() == 0 && self.response.is_none()
    }

    fn totals(&self) -> Usage {
        let mut t = Usage::default();
        for u in self.calls.values() {
            t.input += u.input;
            t.output += u.output;
            t.thinking += u.thinking;
            t.cc5m += u.cc5m;
            t.cc1h += u.cc1h;
            t.cache_read += u.cache_read;
            t.web_search += u.web_search;
            t.web_fetch += u.web_fetch;
        }
        t
    }

    fn context_tokens(&self) -> i64 {
        self.call_order
            .last()
            .and_then(|id| self.calls.get(id))
            .map(Usage::context)
            .unwrap_or(0)
    }

    fn top(map: &BTreeMap<String, i64>) -> Option<String> {
        map.iter().max_by_key(|(_, n)| **n).map(|(k, _)| k.clone())
    }

    fn quiet_since_stop(&self) -> bool {
        match (&self.stopped_at, &self.last_activity_at) {
            (Some(s), Some(a)) => s.as_str() >= a.as_str(),
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// 부모가 원래 일을 마쳤다 — 멈춘 뒤 쉬는 중이거나, 멈춘 뒤 하위 완료 소식으로 후속 정리를 하는 중(`rerun_by_sub`).
    /// 다른 하위의 완료 소식이 부모를 '작업 중'으로 되돌려도 원래 일이 끝난 것은 그대로다(갈림길 2 — 부모 끝난 뒤 실패는 바로)
    fn past_own_work(&self) -> bool {
        self.quiet_since_stop() || self.rerun_by_sub
    }

    fn interrupted_last(&self) -> bool {
        match (&self.interrupted_at, &self.last_activity_at) {
            (Some(i), Some(a)) => i.as_str() >= a.as_str(),
            (Some(_), None) => true,
            _ => false,
        }
    }
}

// ── 세션 쪽 정보 ────────────────────────────────────────────────────────────

#[derive(Default)]
struct SessionPatch {
    title: Option<String>,
    agent_name: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    version: Option<String>,
    model: Option<String>,
    /// 실제로 돈 공급자 — Codex: `session_meta.model_provider` · Claude: `claude_api_of`(한 번이라도 기본 API 가 아니면 그것이 남는다)
    provider: Option<String>,
    first_at: Option<String>,
    last_at: Option<String>,
    cost_usd: Option<f64>,
    lines_added: Option<i64>,
    lines_removed: Option<i64>,
}

impl SessionPatch {
    /// Claude 응답 줄 하나의 API 표시를 더한다 — 기본 API 가 아닌 표시가 한 번이라도 있으면 그것을 남긴다(보수적으로)
    fn note_api(&mut self, api: &'static str) {
        if self.provider.as_deref().is_none_or(|p| p == ANTHROPIC) {
            self.provider = Some(api.to_string());
        }
    }
}

const ANTHROPIC: &str = "anthropic";

/// Claude 응답 줄이 어느 API 로 돌았나(응답 요약이 그 세션을 만든 회사로만 가게). 기록에 호스트는 없으니 남은 표시로 가른다:
/// - `bedrock` · `vertex`: 메시지 ID 가 `msg_bdrk_` · `msg_vrtx_`
/// - `anthropic`: claude 모델 이름(소문자·숫자·`-`·`.` — Bedrock `us.anthropic.…`·Vertex `…@날짜` 꼴이 아님) + 메시지 ID `msg_…` + 요청 ID `req_…`
///   (Anthropic API 의 꼴. `ANTHROPIC_BASE_URL` 로 다른 회사의 호환 API 를 쓰면 모델 이름·ID 꼴이 달라 여기서 빠진다)
/// - `other`: 그 밖(확신 못 하면 요약하지 않는다). 합성 줄(`<synthetic>`)은 None — 표시가 아니다
fn claude_api_of(line: &Line, msg: &Message) -> Option<&'static str> {
    let model = msg.model.as_deref()?;
    if model.starts_with('<') {
        return None;
    }
    let id = msg.id.as_deref().unwrap_or("");
    if id.starts_with("msg_bdrk_") {
        return Some("bedrock");
    }
    if id.starts_with("msg_vrtx_") {
        return Some("vertex");
    }
    let claude_name = model.starts_with("claude-") && model.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '[' | ']'));
    let req = line.request_id.as_deref().is_some_and(|r| r.starts_with("req_"));
    Some(if claude_name && id.starts_with("msg_") && req { ANTHROPIC } else { "other" })
}

#[derive(Clone, Default)]
struct Live {
    alive: bool,
    status: Option<String>,
    name: Option<String>,
    pid: Option<i64>,
    /// 훅으로 받은 마지막 Stop / Notification
    stop_hook_at: Option<String>,
    notify_at: Option<String>,
    notify_msg: Option<String>,
}

struct FileState {
    session_id: String,
    size: u64,
    mtime_ms: i64,
    offset: u64,
    read_pos: u64,
    skipped: bool,
    primed: bool,
    open: Option<TurnAcc>,
    /// 작업 도중 들어온 사용자 말 — 모델의 다음 글을 답으로 붙이고 닫는다
    side: Vec<TurnAcc>,
    last_status: Option<(String, bool)>,
    /// Codex 기록 파일이면 그쪽 해석 상태
    cx: Option<cx::CxState>,
    /// 앱이 모델을 부르려고 띄운 세션의 기록(작업 폴더가 `llm-scratch`) — 세션으로 만들지 않는다
    internal: bool,
    /// 1회성 실행(`codex exec` — `oneshot.rs`) 판정. 기록을 처음 볼 때 한 번
    shot: Shot,
    /// 숨긴 1회성 기록에서 본 요청 — 둘째가 붙으면 이어 간 대화로 보고 세션으로 바꾼다(`shot_promote`)
    shot_turns: Vec<String>,
    /// 숨긴 1회성 기록에서 알렸거나 알리지 않기로 정한 요청
    shot_done: Vec<String>,
    /// 세션으로 바꿔 다시 읽을 때 다시 알리지 않을 요청(숨긴 동안 이미 알린 것)
    quiet: Vec<String>,
    /// Claude 기록에서 처음 본 진입점(`entrypoint`) · 그 뒤 대화형 진입점 줄이 붙었나(`claude --resume` 으로 이어 연 대화)
    first_entry: Option<String>,
    entry_other: bool,
    /// 닫힌 요청의 하위 열쇠(`Agent` 호출 ID · agentId) → (띄운 요청 uuid · 순번). 다음 요청 중에 온 완료 알림을 띄운 요청에 잇는다
    sub_home: HashMap<String, (String, usize)>,
    /// 메모리에 없는 요청의 하위 줄 갱신 — 읽기를 마친 뒤 SQL 로(`Ingestor::apply_late_subs`)
    late: Vec<LateSub>,
    /// 부모가 쉬는 중에 실패한 하위(메모리의 요청) — 읽기를 마친 뒤 새 실패만 알림 대기로
    fails: Vec<SubFail>,
}

/// 1회성 실행 판정(`FileState::shot`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shot {
    /// 아직 정하지 않았다
    #[default]
    Unknown,
    /// 세션으로 만든다(대화형 · 확신 없음 · 설정 "세션으로")
    No,
    /// 1회성 — 세션을 만들지 않는다(설정 "알림만"·"무시")
    Hidden,
}

impl FileState {
    fn fresh(session_id: String, mtime_ms: i64, offset: u64, skipped: bool, codex: bool) -> FileState {
        FileState {
            session_id,
            // 0 으로 둬야 켜자마자 한 번 다시 읽어 열린 요청을 메모리에 올린다
            size: 0,
            mtime_ms,
            offset,
            read_pos: offset,
            skipped,
            primed: false,
            open: None,
            side: Vec::new(),
            last_status: None,
            cx: codex.then(cx::CxState::default),
            internal: false,
            shot: Shot::Unknown,
            shot_turns: Vec::new(),
            shot_done: Vec::new(),
            quiet: Vec::new(),
            first_entry: None,
            entry_other: false,
            sub_home: HashMap::new(),
            late: Vec::new(),
            fails: Vec::new(),
        }
    }

    /// 앞 실행이 남긴 `source_file` 한 줄 → 상태(`Ingestor::new`)
    fn from_row(p: &Path, sid: Option<String>, mtime: i64, offset: i64, skipped: i64, codex: bool) -> FileState {
        // 1회성으로 숨긴 기록 — 세션 ID 칸을 비워 두었다(Codex 는 파일 이름의 스레드 ID, Claude 는 파일 이름으로 이어 간다 · 둘째 요청이 붙으면 세션으로)
        let hidden_shot = skipped == SHOT_HIDDEN_MARK && sid.as_deref() == Some("");
        let sid = match (hidden_shot, codex) {
            (true, true) => cx::thread_id_of(p).unwrap_or_default(),
            (true, false) => stem(p),
            _ => sid.unwrap_or_else(|| stem(p)),
        };
        let mut st = FileState::fresh(sid, mtime, offset.max(0) as u64, skipped == 1, codex);
        if let Some(c) = st.cx.as_mut() {
            // 세션 ID 를 비워 둔 Codex 파일 = 하위 에이전트 스레드(건너뛴다)
            c.skip = st.session_id.is_empty();
        }
        if hidden_shot && !st.session_id.is_empty() {
            st.shot = Shot::Hidden;
        }
        st
    }

    #[cfg(test)]
    fn for_test(codex: bool) -> FileState {
        FileState::fresh("t".into(), 0, 0, false, codex)
    }
}

// ── 바깥으로 알리는 것 ──────────────────────────────────────────────────────

#[derive(Clone, serde::Serialize)]
pub struct Finished {
    pub turn_id: i64,
    pub session_id: String,
    pub status: String,
    pub needs_input: bool,
    pub text: String,
}

#[derive(Default)]
pub struct Report {
    pub changed: HashSet<String>,
    pub finished: Vec<Finished>,
    /// 시간 예산을 넘겨 아직 못 읽은 파일이 남았다 (첫 백필 중)
    pub working: bool,
    /// 이번 틱에 읽은 파일 수
    pub processed: usize,
    /// 이번 틱에 새로 /clear 로 끝난 것으로 표시한 세션(화면에 결정 안내를 띄운다)
    pub cleared: Vec<String>,
    /// 만료·되살림으로 세션이 지워지거나 표시가 바뀌었다
    pub lifecycle_changed: bool,
    /// 요청 태그가 새로 붙었다(훅 기록 ↔ 대화 기록이 이어짐) — 태그 목록·개수를 다시 읽게 한다
    pub tags_changed: bool,
    /// 세션으로 만들지 않은 1회성 실행이 끝났다(설정 "알림만" — `lib.rs` 가 OS 알림으로)
    pub oneshot: Vec<oneshot::Done>,
}

/// 만료·되살림 검사 간격(`Ingestor::tick`)
const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

pub struct Ingestor {
    conn: Connection,
    installed_at: String,
    backfill_days: i64,
    files: HashMap<PathBuf, FileState>,
    live: HashMap<String, Live>,
    tick_no: u64,
    /// 만료·되살림 검사를 마지막으로 한 때 — 틱 수가 아니라 시간으로 1분마다(기록 감시가 틱을 앞당겨도 주기가 그대로)
    swept_at: Option<std::time::Instant>,
    /// Codex 기록도 모으나(설정 `codex_enabled`, 기본 켬)
    codex_enabled: bool,
    /// Codex 를 처음 모으기 시작한 때 — 그 전에 끝난 Codex 요청은 본 것으로 친다(업데이트하자마자 안 읽음이 쏟아지지 않게)
    codex_since: String,
    /// Codex 스레드 이름(session_index.jsonl)과 그 파일의 수정 시각
    codex_names: HashMap<String, String>,
    codex_index_mtime: i64,
    /// 지금 열려 있는 Codex 스레드(잠금 파일). None = 이 플랫폼에선 알 수 없다
    codex_live: Option<HashSet<String>>,
    /// 세션 표에 마지막으로 쓴 Codex 세션의 live_status
    codex_written: HashMap<String, Option<String>>,
    /// 방금 SessionEnd(reason=clear) 를 받은 세션과 그 시각(ms) — 뒤따르는 SessionStart(source=clear) 를 잇는다
    last_clear: Option<(String, i64)>,
    /// 앱에서 보낸 말의 첫 답 전 유예(`conoti::empty_grace_ms`) — 그동안은 등록부 idle 을 끝남으로 보지 않고, 답 없는 끝남은 알리지 않는다
    empty_grace_ms: i64,
    /// 이 수집기를 띄운 때 — 숨긴 1회성 실행은 이 뒤에 끝난 것만 알린다(다시 켜거나 다시 모을 때 같은 결과를 또 알리지 않게)
    started_at: String,
    /// 1회성 실행 처리(설정 `oneshot_codex` · `oneshot_claude`) — 틱마다 다시 읽는다
    shot_mode: oneshot::Mode,
    shot_mode_claude: oneshot::Mode,
    /// 알림 대기 중인 하위 실패(`settle_sub_fails`)
    sub_fails: Vec<PendingFail>,
    /// 요청별 마지막 끝남 알림 시각(ms) — 대기 중인 하위 실패를 그 알림이 이미 담았나 가른다
    end_alerts: HashMap<i64, i64>,
    /// 열린 요청의 "묻고 끝났나" 판정 메모 — 틱마다 같은 응답에 정규식을 다시 돌리지 않는다(`ask_cache` 머리말)
    ask: std::cell::RefCell<crate::ask_cache::AskCache>,
}

impl Ingestor {
    pub fn new(conn: Connection) -> Ingestor {
        if db::get_meta(&conn, "parser_version").as_deref() != Some(PARSER_VERSION) {
            let _ = conn.execute("DELETE FROM source_file", []);
            let _ = db::set_meta(&conn, "parser_version", PARSER_VERSION);
        }
        // 민감 답 메아리 가림 규칙(질문 번호만) — 다시 읽는 요청에도 같은 가림을 다시 적용한다
        crate::prompt::load_echo_rules(&conn);
        let installed_at = db::get_meta(&conn, "installed_at").unwrap_or_else(time::now_iso);
        clean_stale_spool();
        let backfill_days = db::setting_i64(&conn, "backfill_days", 7);
        let codex_enabled = db::setting_i64(&conn, "codex_enabled", 1) != 0;
        // 처음 Codex 를 모으기 시작한 때 — 모으기를 꺼 둔 동안은 정하지 않는다(나중에 켜면 그때부터)
        let codex_since = db::get_meta(&conn, "codex_since").unwrap_or_else(|| {
            let now = time::now_iso();
            if codex_enabled {
                let _ = db::set_meta(&conn, "codex_since", &now);
            }
            now
        });
        let codex_root = paths::codex_sessions_dir();
        let mut files = HashMap::new();
        if let Ok(mut st) = conn.prepare("SELECT path, session_id, size, mtime_ms, offset, skipped FROM source_file") {
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            });
            if let Ok(rows) = rows {
                for (path, sid, size, mtime, offset, skipped) in rows.flatten() {
                    let p = PathBuf::from(&path);
                    let codex = p.starts_with(&codex_root);
                    if codex && !codex_enabled {
                        continue;
                    }
                    let st = FileState::from_row(&p, sid, mtime, offset, skipped, codex);
                    files.insert(p, st);
                    let _ = size;
                }
            }
        }
        // 앞 실행이 남긴 Codex 세션의 "실행 중" 표시는 지운다 — 이번 실행이 잠금 파일로 다시 정한다
        let _ = conn.execute("UPDATE session SET live_status = NULL WHERE agent = 'codex' AND live_status IS NOT NULL", []);
        let empty_grace_ms = crate::conoti::empty_grace_ms(&conn);
        let live = live_from_db(&conn);
        let shot_mode = oneshot::codex_mode(&conn);
        let shot_mode_claude = oneshot::claude_mode(&conn);
        Ingestor {
            conn,
            installed_at,
            backfill_days,
            files,
            live,
            tick_no: 0,
            swept_at: None,
            codex_enabled,
            codex_since,
            codex_names: HashMap::new(),
            codex_index_mtime: -1,
            codex_live: None,
            codex_written: HashMap::new(),
            last_clear: None,
            empty_grace_ms,
            started_at: time::now_iso(),
            shot_mode,
            shot_mode_claude,
            sub_fails: Vec::new(),
            end_alerts: HashMap::new(),
            ask: Default::default(),
        }
    }

    pub fn tick(&mut self) -> Report {
        self.tick_no += 1;
        let mut rep = Report::default();
        self.shot_mode = oneshot::codex_mode(&self.conn);
        self.shot_mode_claude = oneshot::claude_mode(&self.conn);
        self.drain_spool(&mut rep);
        self.refresh_registry(&mut rep);
        self.refresh_codex_live();
        self.scan_transcripts(&mut rep);
        self.scan_codex(&mut rep);
        self.refresh_codex(&mut rep);
        self.recheck_open(&mut rep);
        self.notify_deferred(&mut rep);
        self.settle_sub_fails(&mut rep, chrono::Utc::now().timestamp_millis());
        // 만료·되살림 검사 — 1분에 한 번(첫 틱 포함)
        if self.swept_at.is_none_or(|t| t.elapsed() >= SWEEP_EVERY) {
            self.swept_at = Some(std::time::Instant::now());
            crate::tags::sweep_hints(&self.conn, chrono::Utc::now().timestamp_millis());
            let r = crate::lifecycle::sweep(&self.conn, chrono::Utc::now().timestamp_millis());
            if !r.revived.is_empty() || !r.purged.is_empty() {
                rep.lifecycle_changed = true;
                rep.changed.extend(r.revived);
                rep.changed.extend(r.purged);
            }
        }
        rep
    }

    /// 미뤄 둔 "답 없는 끝남" 알림(`flush_turn` 의 `defer`) — 앱에서 보낸 말이 첫 답 전 유예가 지나도 답 없이 끝나 있으면 한 번 알린다.
    /// 그사이 답이 붙었거나(정상 알림이 나간다) 사용자가 읽었으면 알리지 않는다
    fn notify_deferred(&mut self, rep: &mut Report) {
        let now = chrono::Utc::now().timestamp_millis();
        let due = time::iso_from_ms(now - self.empty_grace_ms);
        let recent = time::iso_from_ms(now - NOTIFY_WINDOW_MS - self.empty_grace_ms);
        let rows: Vec<(i64, String, String, String)> = {
            let Ok(mut st) = self.conn.prepare(
                "SELECT id, session_id, status, COALESCE(prompt_text, '') FROM turn
                  WHERE notified = 0 AND hidden = 0 AND read_at IS NULL AND status IN ('done', 'stopped')
                    AND api_calls = 0 AND TRIM(COALESCE(response_text, '')) = ''
                    AND (origin IN ('inbox', 'sched', 'image', 'task') OR prompt_text LIKE ?3 OR prompt_text LIKE ?4)
                    AND prompt_at <= ?1 AND prompt_at >= ?2
                  LIMIT 20",
            ) else {
                return;
            };
            let [like_new, like_old] = crate::conoti::reply_like();
            let Ok(rows) = st.query_map(params![due, recent, like_new, like_old], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            }) else {
                return;
            };
            rows.flatten().collect()
        };
        for (turn_id, sid, status, prompt) in rows {
            let _ = self.conn.execute("UPDATE turn SET notified = 1 WHERE id = ?1", params![turn_id]);
            rep.finished.push(Finished { turn_id, session_id: sid.clone(), status, needs_input: false, text: no_answer_text(&prompt) });
            rep.changed.insert(sid);
        }
    }

    // ── 훅 스풀 ──────────────────────────────────────────────────────────

    fn drain_spool(&mut self, rep: &mut Report) {
        let dir = paths::spool_dir();
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let mut entries: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        if entries.is_empty() {
            return;
        }
        entries.sort();
        let began = self.conn.execute_batch("BEGIN").is_ok();
        for path in entries {
            // 훅이 만드는 파일은 수 KB — 그보다 훨씬 크면 우리 것이 아니다
            if std::fs::metadata(&path).map(|m| m.len() > 1024 * 1024).unwrap_or(true) {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let _ = std::fs::remove_file(&path);
            let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { continue };
            self.apply_hook(&v, rep);
        }
        if began {
            let _ = self.conn.execute_batch("COMMIT");
        }
    }

    /// 훅 이벤트 한 건을 DB 에 반영한다(스풀 파일에서 읽은 JSON).
    fn apply_hook(&mut self, v: &Value, rep: &mut Report) {
        let event = v.get("hook_event_name").and_then(Value::as_str).unwrap_or("?").to_string();
        let sid = v.get("session_id").and_then(Value::as_str).map(str::to_string);
        let at = v
            .get("received_at_ms")
            .and_then(Value::as_i64)
            .map(time::iso_from_ms)
            .unwrap_or_else(time::now_iso);
        let mut detail = serde_json::Map::new();
        for k in ["message", "notification_type", "title", "source", "reason", "agent_type", "permission_mode"] {
            match v.get(k) {
                Some(Value::String(x)) => {
                    detail.insert(k.into(), Value::String(text::safe(x, 1000)));
                }
                Some(x @ (Value::Bool(_) | Value::Number(_))) => {
                    detail.insert(k.into(), x.clone());
                }
                _ => {}
            }
        }
        let _ = self.conn.execute(
            "INSERT INTO hook_event (session_id, event, at, detail) VALUES (?1, ?2, ?3, ?4)",
            params![sid, event, at, Value::Object(detail.clone()).to_string()],
        );
        let _ = db::set_meta(&self.conn, "hook_last_at", &at);
        let Some(sid) = sid else { return };
        // `claude -p` 1회성 요청(`oneshot.rs`) — 세션 행은 대화 기록의 판정에 맡긴다(훅이 먼저 오므로 여기서 만들면 늘 세션이 된다).
        // 비우기·이어 열기·압축으로 시작한 세션과 진입점을 남기지 않은 옛 훅은 예전처럼 바로 만든다
        let fresh = event != "SessionStart" || detail.get("source").and_then(Value::as_str) == Some("startup");
        let defer = self.shot_defer(&sid, v.get("entrypoint").and_then(Value::as_str), fresh);
        if !defer {
            self.ensure_session(&sid, v.get("transcript_path").and_then(Value::as_str));
        }
        let live = self.live.entry(sid.clone()).or_default();
        match event.as_str() {
            "Stop" => live.stop_hook_at = Some(at.clone()),
            "Notification" => {
                let msg = text::safe(detail.get("message").and_then(Value::as_str).unwrap_or(""), 500);
                live.notify_at = Some(at.clone());
                live.notify_msg = Some(msg.clone());
                let _ = self.conn.execute(
                    "UPDATE session SET notify_at = ?2, notify_msg = ?3 WHERE id = ?1",
                    params![sid, at, msg],
                );
            }
            "SessionEnd" => {
                let reason = detail.get("reason").and_then(Value::as_str).map(str::to_string);
                let _ = self.conn.execute(
                    "UPDATE session SET ended_at = ?2, end_reason = ?3 WHERE id = ?1",
                    params![sid, at, reason],
                );
                if reason.as_deref() == Some("clear") {
                    if crate::lifecycle::on_clear(&self.conn, &sid, &at) {
                        rep.cleared.push(sid.clone());
                    }
                    self.last_clear = Some((sid.clone(), time::ms_of_iso(&at).unwrap_or(0)));
                }
            }
            "UserPromptSubmit" => {
                // 요청 시점 태깅: 재료(#태그·지문·저장소 폴더)로 태그를 정해 남기고, 같은 요청이 이미 기록에 있으면 바로 잇는다
                if let Some(hp) = crate::tags::HookPrompt::from_spool(v) {
                    let (_, _, attached) = crate::tags::record_prompt(&self.conn, &hp);
                    rep.tags_changed = true;
                    let _ = attached;
                }
            }
            "SessionStart" if detail.get("source").and_then(Value::as_str) == Some("clear") => {
                // 방금 /clear 된 세션의 후속 — SessionEnd 와 몇십 ms 안에 온다
                if let Some((old, ms)) = self.last_clear.take() {
                    let now = time::ms_of_iso(&at).unwrap_or(0);
                    if (now - ms).abs() <= crate::lifecycle::PAIR_WINDOW_MS {
                        crate::lifecycle::link_successor(&self.conn, &old, &sid);
                    }
                }
            }
            _ => {}
        }
        if !defer {
            rep.changed.insert(sid);
        }
    }

    /// 이 세션의 행을 훅·등록부가 만들지 않고 대화 기록의 1회성 판정에 맡기나 — 이미 숨긴 기록이거나,
    /// 설정이 "세션으로"가 아니고 진입점이 `claude -p`(sdk-cli)이며 새로 시작한 세션(`fresh`)인데 아직 행이 없을 때
    fn shot_defer(&self, sid: &str, entry: Option<&str>, fresh: bool) -> bool {
        if self.files.values().any(|st| st.shot == Shot::Hidden && st.session_id == sid) {
            return true;
        }
        fresh && self.shot_mode_claude != oneshot::Mode::Session && oneshot::claude_print(entry) && !self.session_exists(sid)
    }

    fn ensure_session(&self, sid: &str, transcript: Option<&str>) {
        let _ = self.conn.execute(
            "INSERT INTO session (id, transcript_path) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET transcript_path = COALESCE(session.transcript_path, excluded.transcript_path)",
            params![sid, transcript],
        );
    }

    // ── 살아 있는 세션 등록부 ────────────────────────────────────────────────

    fn refresh_registry(&mut self, rep: &mut Report) {
        // 세션 → (pid, 상태, 사용자가 붙인 이름, 진입점)
        let mut seen: HashMap<String, (i64, Option<String>, Option<String>, Option<String>)> = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(paths::registry_dir()) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&p) else { continue };
                let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { continue };
                let (Some(sid), Some(pid)) = (
                    v.get("sessionId").and_then(Value::as_str),
                    v.get("pid").and_then(Value::as_i64),
                ) else {
                    continue;
                };
                if !pid_alive(pid) {
                    continue;
                }
                // 남은 등록부 파일의 PID 를 다른 프로세스가 다시 쓰면 살아 있는 것으로 보인다 — 시작 시각을 대조할 수 있으면(macOS) 다를 때 건너뛴다
                if crate::live::start_matches(v.get("procStart").and_then(Value::as_str), crate::live::proc_start_utc(pid).as_deref()) == Some(false) {
                    continue;
                }
                let name = if v.get("nameSource").and_then(Value::as_str) == Some("user") {
                    v.get("name").and_then(Value::as_str).map(str::to_string)
                } else {
                    None
                };
                // 앱이 모델을 부르려고 띄운 `claude -p`(llm.rs) — 사용자 세션이 아니다
                if v.get("cwd").and_then(Value::as_str).is_some_and(paths::is_internal_cwd) {
                    continue;
                }
                let status = crate::deliver::input_status(v.get("status").and_then(Value::as_str).map(str::to_string));
                let entry = v.get("entrypoint").and_then(Value::as_str).map(str::to_string);
                seen.insert(sid.to_string(), (pid, status, name, entry));
            }
        }
        let known: Vec<String> = self.live.keys().cloned().collect();
        let mut all: HashSet<String> = known.into_iter().collect();
        all.extend(seen.keys().cloned());
        for sid in all {
            let entry = self.live.entry(sid.clone()).or_default();
            let (alive, pid, status, name, entry_point) = match seen.get(&sid) {
                Some((pid, st, nm, ep)) => (true, Some(*pid), st.clone(), nm.clone(), ep.clone()),
                None => (false, None, None, None, None),
            };
            let changed = entry.alive != alive || entry.status != status || entry.name != name || entry.pid != pid;
            if !changed {
                continue;
            }
            entry.alive = alive;
            entry.status = status.clone();
            entry.pid = pid;
            entry.name = name.clone();
            // `claude -p` 1회성 요청은 행을 만들지 않고 대화 기록의 판정에 맡긴다(`shot_defer`) — 살아 있음은 메모리 지도에만
            let defer = self.shot_defer(&sid, entry_point.as_deref(), true);
            if alive && !defer {
                self.ensure_session_quiet(&sid);
            }
            let _ = self.conn.execute(
                "UPDATE session SET live_status = ?2, live_pid = ?3, live_name = COALESCE(?4, live_name) WHERE id = ?1",
                params![sid, status, pid, name],
            );
            if !defer {
                rep.changed.insert(sid);
            }
        }
    }

    fn ensure_session_quiet(&self, sid: &str) {
        let _ = self.conn.execute("INSERT OR IGNORE INTO session (id) VALUES (?1)", params![sid]);
    }

    // ── 대화 기록 파일 ──────────────────────────────────────────────────────

    fn scan_transcripts(&mut self, rep: &mut Report) {
        let root = paths::projects_dir();
        let Ok(dirs) = std::fs::read_dir(&root) else { return };
        let cutoff_ms = now_ms() - self.backfill_days.max(0) * 86_400_000;
        let mut todo: Vec<(PathBuf, u64, i64)> = Vec::new();
        for d in dirs.flatten() {
            let dp = d.path();
            if !dp.is_dir() {
                continue;
            }
            let Ok(files) = std::fs::read_dir(&dp) else { continue };
            for f in files.flatten() {
                let p = f.path();
                if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let Ok(md) = f.metadata() else { continue };
                let size = md.len();
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                match self.files.get(&p) {
                    Some(st) if st.size == size && st.mtime_ms == mtime && st.primed => {}
                    Some(_) => todo.push((p, size, mtime)),
                    None => {
                        let sid = stem(&p);
                        let skipped = mtime < cutoff_ms;
                        let offset = if skipped { size } else { 0 };
                        self.files.insert(p.clone(), FileState::fresh(sid, mtime, offset, skipped, false));
                        todo.push((p, size, mtime));
                    }
                }
            }
        }
        // 최근 파일부터 — 켜자마자 지금 돌고 있는 세션이 먼저 보이게
        todo.sort_by_key(|(_, _, m)| -m);
        // 첫 백필이 길어도 화면이 먼저 채워지도록 한 번에 1.2초까지만 — 남은 파일은 다음 틱에
        let budget = std::time::Instant::now();
        for (p, size, mtime) in todo {
            if budget.elapsed() > std::time::Duration::from_millis(1200) {
                rep.working = true;
                break;
            }
            rep.processed += 1;
            if let Some(sid) = self.process_file(&p, size, mtime, rep) {
                rep.changed.insert(sid);
            }
        }
    }

    // ── Codex ───────────────────────────────────────────────────────────────

    /// Codex 기록: sessions/YYYY/MM/DD/rollout-<시각>-<스레드 ID>.jsonl. 규칙은 Claude 쪽과 같다
    /// (백필 기간 밖 파일은 그 뒤로 늘어난 부분만, 최근 파일부터, 한 번에 시간 예산만큼).
    fn scan_codex(&mut self, rep: &mut Report) {
        if !self.codex_enabled {
            return;
        }
        let cutoff_ms = now_ms() - self.backfill_days.max(0) * 86_400_000;
        let mut found: Vec<(PathBuf, u64, i64)> = Vec::new();
        walk_rollouts(&paths::codex_sessions_dir(), 0, &mut found);
        let mut todo: Vec<(PathBuf, u64, i64)> = Vec::new();
        for (p, size, mtime) in found {
            match self.files.get(&p) {
                Some(st) if st.size == size && st.mtime_ms == mtime && st.primed => {}
                Some(_) => todo.push((p, size, mtime)),
                None => {
                    let Some(sid) = cx::thread_id_of(&p) else { continue };
                    let skipped = mtime < cutoff_ms;
                    let offset = if skipped { size } else { 0 };
                    let mut st = FileState::fresh(sid, mtime, offset, skipped, true);
                    // 늘어난 부분만 따라갈 파일도 첫 줄(session_meta)로 하위 에이전트 스레드인지는 먼저 본다
                    if skipped && codex_subagent_file(&p) {
                        if let Some(c) = st.cx.as_mut() {
                            c.skip = true;
                        }
                    }
                    self.files.insert(p.clone(), st);
                    todo.push((p, size, mtime));
                }
            }
        }
        todo.sort_by_key(|(_, _, m)| -m);
        let budget = std::time::Instant::now();
        for (p, size, mtime) in todo {
            if budget.elapsed() > std::time::Duration::from_millis(800) {
                rep.working = true;
                break;
            }
            rep.processed += 1;
            if let Some(sid) = self.process_file(&p, size, mtime, rep) {
                rep.changed.insert(sid);
            }
        }
    }

    /// 지금 열려 있는 Codex 스레드 — 상태 판정 전에(작업 중 / 멈춤)
    fn refresh_codex_live(&mut self) {
        if !self.codex_enabled {
            return;
        }
        self.codex_live = if cfg!(windows) { None } else { Some(crate::codex::live_threads()) };
    }

    /// Codex 스레드 이름(session_index.jsonl)과 세션 표의 live_status(busy · idle · 없음)
    fn refresh_codex(&mut self, rep: &mut Report) {
        if !self.codex_enabled {
            return;
        }
        let idx = paths::codex_index_path();
        let mtime = std::fs::metadata(&idx)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if mtime != self.codex_index_mtime {
            self.codex_index_mtime = mtime;
            let mut names: HashMap<String, String> = HashMap::new();
            let small = std::fs::metadata(&idx).map(|m| m.len() < 16 * 1024 * 1024).unwrap_or(false);
            if small {
                if let Ok(body) = std::fs::read_to_string(&idx) {
                    for line in body.lines() {
                        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                        let (Some(id), Some(name)) = (v.get("id").and_then(Value::as_str), v.get("thread_name").and_then(Value::as_str)) else {
                            continue;
                        };
                        let name = text::safe(name.trim(), 120);
                        if crate::channel::valid_session_id(id) && !name.is_empty() {
                            names.insert(id.to_string(), name); // 뒤 줄이 최신
                        }
                    }
                }
            }
            for (id, name) in &names {
                if self.codex_names.get(id) == Some(name) {
                    continue;
                }
                let n = self
                    .conn
                    .execute(
                        "UPDATE session SET title = ?2 WHERE id = ?1 AND agent = 'codex' AND COALESCE(title, '') <> ?2",
                        params![id, name],
                    )
                    .unwrap_or(0);
                if n > 0 {
                    rep.changed.insert(id.clone());
                }
            }
            self.codex_names = names;
        }
        let Some(live) = self.codex_live.clone() else { return };
        let mut sids: HashSet<String> = self.codex_written.keys().cloned().collect();
        sids.extend(live.iter().cloned());
        for sid in sids {
            let want = if live.contains(&sid) {
                let busy = self
                    .files
                    .values()
                    .find(|st| st.cx.is_some() && st.session_id == sid)
                    .and_then(|st| st.last_status.as_ref())
                    .is_some_and(|(s, _)| matches!(s.as_str(), "running" | "waiting" | "background"));
                Some(if busy { "busy" } else { "idle" }.to_string())
            } else {
                None
            };
            if self.codex_written.get(&sid) == Some(&want) {
                continue;
            }
            let n = self
                .conn
                .execute("UPDATE session SET live_status = ?2, live_pid = NULL WHERE id = ?1 AND agent = 'codex'", params![sid, want])
                .unwrap_or(0);
            if n == 0 && want.is_some() {
                continue; // 세션 행이 아직 없다(기록을 읽기 전) — 다음 틱에
            }
            self.codex_written.insert(sid.clone(), want);
            rep.changed.insert(sid);
        }
    }

    fn process_file(&mut self, path: &Path, size: u64, mtime: i64, rep: &mut Report) -> Option<String> {
        let mut st = self.files.remove(path)?;
        // 앞 읽기에서 못 쓴 하위 줄 갱신은 버린다(이번 읽기에서 다시 모인 것만 쓴다 — 숨긴 1회성 기록에서 쌓이지 않게)
        st.late.clear();
        st.fails.clear();
        if !st.primed {
            st.read_pos = st.offset;
            st.open = None;
            st.side.clear();
            st.primed = true;
        }
        if size < st.read_pos {
            // 파일이 줄었다(다시 쓰였다) — 처음부터
            st.read_pos = 0;
            st.offset = 0;
            st.open = None;
            st.side.clear();
        }
        let mut closed: Vec<TurnAcc> = Vec::new();
        let mut patch = SessionPatch::default();
        let codex = st.cx.is_some();
        // 이번 읽기가 기록 첫 줄부터인가(1회성 판정 — 앞부분을 못 본 기록은 세션으로)
        let read_from = st.read_pos;
        let result = read_lines(path, st.read_pos, |line_start, raw| {
            if codex {
                cx::feed(&mut st, line_start, raw, &mut closed, &mut patch);
            } else {
                feed(&mut st, line_start, raw, &mut closed, &mut patch);
            }
        });
        if let Ok(end) = result {
            st.read_pos = end;
        }
        if st.open.is_none() {
            st.offset = st.read_pos;
        }
        st.size = size;
        st.mtime_ms = mtime;

        if patch.cwd.as_deref().is_some_and(paths::is_internal_cwd) {
            st.internal = true;
        }
        // 작업 위임 결과 알림의 기록 대조(`codex_bind`) — 이번에 읽은 줄에서 본 이 앱의 delegate_task 호출·결과 알림 말을 넘긴다.
        // 하위 에이전트·앱 내부 실행 스레드는 넘기지 않는다(묶지 않음 — 그 요청은 예전처럼 도구 응답·상태 조회·파일로)
        if let Some(c) = st.cx.as_mut() {
            let (calls, seen) = (std::mem::take(&mut c.calls), std::mem::take(&mut c.seen));
            if !st.internal && !c.skip && !st.session_id.is_empty() && (!calls.is_empty() || !seen.is_empty()) {
                crate::codex_bind::after_read(path, &st.session_id, &calls, &seen);
            }
        }
        if st.internal || st.cx.as_ref().is_some_and(|c| c.skip) {
            // Codex 하위 에이전트 스레드(또는 앱이 모델을 부르려고 띄운 세션 — llm.rs) — 위치만 기억하고 세션으로 만들지 않는다(세션 ID 를 비워 표시)
            st.session_id.clear();
            st.open = None;
            st.side.clear();
            st.offset = st.read_pos;
            let _ = self.conn.execute(
                "INSERT INTO source_file (path, session_id, size, mtime_ms, offset, skipped)
                 VALUES (?1, '', ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET session_id = '', size = excluded.size, mtime_ms = excluded.mtime_ms,
                     offset = excluded.offset, skipped = excluded.skipped",
                params![path.to_string_lossy(), size as i64, mtime, st.offset as i64, st.skipped as i64],
            );
            self.files.insert(path.to_path_buf(), st);
            return None;
        }

        // 1회성 실행(`codex exec`·`claude -p` — `oneshot.rs`): 처음 볼 때 한 번 판정한다. 설정이 "세션으로"가 아니면 세션을 만들지 않는다
        if st.shot == Shot::Unknown {
            match self.shot_verdict(path, &st, &closed, read_from > 0) {
                oneshot::Verdict::Session => st.shot = Shot::No,
                oneshot::Verdict::OneShot => st.shot = if self.shot_mode_for(codex) == oneshot::Mode::Session { Shot::No } else { Shot::Hidden },
                oneshot::Verdict::Wait => {
                    // 아직 첫 요청 글이 없다 — 아무것도 쓰지 않고, 파일이 늘면 처음부터 다시 읽는다(이번에 닫힌 요청도 잃지 않게)
                    shot_reset(&mut st);
                    self.files.insert(path.to_path_buf(), st);
                    return None;
                }
            }
        }
        if st.shot == Shot::Hidden {
            if !shot_promote(&mut st, &closed) {
                self.shot_alerts(&mut st, &closed, rep);
                let _ = self.conn.execute(
                    "INSERT INTO source_file (path, session_id, size, mtime_ms, offset, skipped)
                     VALUES (?1, '', ?2, ?3, ?4, ?5)
                     ON CONFLICT(path) DO UPDATE SET session_id = '', size = excluded.size, mtime_ms = excluded.mtime_ms,
                         offset = excluded.offset, skipped = excluded.skipped",
                    params![path.to_string_lossy(), size as i64, mtime, st.offset as i64, SHOT_HIDDEN_MARK],
                );
            }
            // 둘째 요청이 붙었으면(이어 간 대화) 다음 훑기에서 처음부터 다시 읽어 세션으로 만든다
            self.files.insert(path.to_path_buf(), st);
            return None;
        }

        let sid = st.session_id.clone();
        let tx = self.conn.unchecked_transaction().ok();
        // 요청이 하나도 없는 Codex 기록(가져온 대화의 사본뿐·아직 말이 없는 새 스레드)은 세션으로 만들지 않는다
        let exists = self.session_exists(&sid);
        let empty = codex && closed.is_empty() && st.open.is_none() && st.side.is_empty() && !exists;
        if codex && !empty && !exists && patch.version.is_none() {
            // 이번 읽기가 첫 줄부터가 아니었다(요청 없던 스레드에 턴이 붙음) — 버전·폴더·브랜치는 첫 줄에서
            if let Some(m) = codex_meta(path) {
                let st_of = |k: &str| m.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_string);
                patch.version = st_of("cli_version");
                patch.cwd = patch.cwd.take().or_else(|| st_of("cwd"));
                patch.branch = patch.branch.take().or_else(|| m.get("git").and_then(|g| g.get("branch")).and_then(Value::as_str).map(str::to_string));
            }
        }
        if !empty {
            self.upsert_session(&sid, path, &patch, codex);
        }
        // 부모가 쉬는 중에 실패한 하위 — 저장하기 전에 DB 의 앞 상태와 대조해 새 실패만(다시 읽기·앱 재시작으로 같은 줄을 또 읽어도 다시 알리지 않게)
        let fails: Vec<SubFail> = std::mem::take(&mut st.fails)
            .into_iter()
            .filter(|f| !st.quiet.contains(&f.uuid) && !self.sub_saved_failed(&sid, &f.uuid, f.seq))
            .collect();
        for acc in closed.iter_mut() {
            let before = rep.finished.len();
            self.flush_turn(&sid, acc, rep);
            quiet_tail(rep, before, &st.quiet, &acc.uuid);
        }
        let mut last = None;
        if let Some(acc) = st.open.as_mut() {
            if acc.dirty {
                let before = rep.finished.len();
                last = self.flush_turn(&sid, acc, rep);
                quiet_tail(rep, before, &st.quiet, &acc.uuid);
            }
        }
        // 아직 답을 못 받은 "작업 중에 보낸 말"도 바로 보이게 — 상태·답은 앞 요청을 따라간다
        self.follow_sides(&sid, &mut st);
        for acc in st.side.iter_mut() {
            if acc.dirty {
                self.flush_turn(&sid, acc, rep);
            }
        }
        // 다음 요청 중에 온 하위 완료 알림 — 이미 저장한 띄운 요청의 하위 줄을 끝낸다
        // 새로 실패한 하위(요청 id · 순번 · 실패 시각) — 쓰기를 마친 뒤 알림 대기로
        let mut failed: Vec<(i64, i64, Option<String>)> = Vec::new();
        if !st.late.is_empty() {
            let late = std::mem::take(&mut st.late);
            self.apply_late_subs(&sid, late, &mut failed);
        }
        for f in fails {
            let turn_id: Option<i64> = self
                .conn
                .query_row("SELECT id FROM turn WHERE session_id = ?1 AND prompt_uuid = ?2", params![sid, f.uuid], |r| r.get(0))
                .optional()
                .ok()
                .flatten();
            if let Some(turn_id) = turn_id {
                failed.push((turn_id, f.seq as i64, f.at));
            }
        }
        if last.is_some() {
            st.last_status = last;
        }
        let _ = self.conn.execute(
            "INSERT INTO source_file (path, session_id, size, mtime_ms, offset, skipped)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(path) DO UPDATE SET session_id = excluded.session_id, size = excluded.size,
                 mtime_ms = excluded.mtime_ms, offset = excluded.offset, skipped = excluded.skipped",
            params![path.to_string_lossy(), sid, size as i64, mtime, st.offset as i64, st.skipped as i64],
        );
        // 트랜잭션을 통째로 넘겨 끝낸다(아래 알림 대기는 수집기를 고쳐 쓴다 — 연결 빌림이 남지 않게)
        let _ = tx.map(|tx| tx.commit());
        self.queue_sub_fails(&sid, failed);
        self.files.insert(path.to_path_buf(), st);
        Some(sid)
    }

    /// 메모리에 없는(이미 저장한) 요청의 하위 줄을 알림으로 끝낸다 — 띄운 요청 uuid·순번을 알면 그것으로, 모르면(앱 재시작 뒤)
    /// 열쇠(agentId · 띄운 호출 ID)로 찾는다. 못 찾으면 버린다(그 요청을 읽지 않았거나 지웠다). 고친 줄 수
    /// 이번에 실패로 바뀐 하위는 `failed` 에 더한다(요청 id · 순번 · 실패 시각 — `queue_sub_fails`)
    fn apply_late_subs(&self, sid: &str, late: Vec<LateSub>, failed: &mut Vec<(i64, i64, Option<String>)>) -> usize {
        let mut changed = 0;
        for l in late {
            let target: Option<(i64, i64)> = match &l.home {
                Some((uuid, i)) => self
                    .conn
                    .query_row("SELECT id FROM turn WHERE session_id = ?1 AND prompt_uuid = ?2", params![sid, uuid], |r| r.get::<_, i64>(0))
                    .optional()
                    .ok()
                    .flatten()
                    .map(|id| (id, *i as i64)),
                None => self
                    .conn
                    .query_row(
                        "SELECT ts.turn_id, ts.seq FROM turn_subagent ts JOIN turn t ON t.id = ts.turn_id
                          WHERE t.session_id = ?1 AND ((?2 IS NOT NULL AND ts.agent_key = ?2) OR (?3 IS NOT NULL AND ts.tool_use_id = ?3))
                          ORDER BY ts.turn_id DESC LIMIT 1",
                        params![sid, l.task_id, l.tool_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .ok()
                    .flatten(),
            };
            let Some((turn_id, seq)) = target else { continue };
            let (started, was): (Option<String>, Option<String>) = self
                .conn
                .query_row("SELECT started_at, status FROM turn_subagent WHERE turn_id = ?1 AND seq = ?2", params![turn_id, seq], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
                .ok()
                .flatten()
                .unwrap_or_default();
            let dur = match (&started, &l.at) {
                (Some(a), Some(b)) => time::diff_ms(a, b),
                _ => None,
            };
            let result = text::safe(text::first_line(&l.note.summary), 200);
            let key = l.task_id.filter(|k| crate::subagent::looks_like_agent_id(k));
            changed += self
                .conn
                .execute(
                    "UPDATE turn_subagent SET status = ?3, ended_at = COALESCE(ended_at, ?4), duration_ms = COALESCE(duration_ms, ?5),
                         tokens = COALESCE(?6, tokens), result = COALESCE(NULLIF(TRIM(?7), ''), result), agent_key = COALESCE(agent_key, ?8)
                      WHERE turn_id = ?1 AND seq = ?2",
                    params![turn_id, seq, crate::subagent::status_of_note(l.note.status.as_deref()), l.at, dur, l.note.tokens, result, key],
                )
                .unwrap_or(0);
            // 이미 저장한(다음 요청으로 넘어간) 요청의 하위가 지금 실패했다 — 부모는 이미 쉬었으니 바로 알릴 거리(앞 상태가 실패면 다시 읽은 것)
            if crate::subagent::status_of_note(l.note.status.as_deref()) == "failed" && was.as_deref() != Some("failed") {
                failed.push((turn_id, seq, l.at.clone()));
            }
        }
        changed
    }

    /// 저장된 하위 줄이 이미 실패인가(띄운 요청 uuid · 순번) — 없으면 false
    fn sub_saved_failed(&self, sid: &str, uuid: &str, seq: usize) -> bool {
        self.conn
            .query_row(
                "SELECT ts.status = 'failed' FROM turn_subagent ts JOIN turn t ON t.id = ts.turn_id
                  WHERE t.session_id = ?1 AND t.prompt_uuid = ?2 AND ts.seq = ?3",
                params![sid, uuid, seq as i64],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false)
    }

    /// 새로 실패한 하위를 알림 대기에 넣는다 — 실패 시각이 알림 창(10분) 안이고 설치 뒤일 때만(앱이 꺼져 있던 동안의 옛 실패를 쏟아내지 않게)
    fn queue_sub_fails(&mut self, sid: &str, failed: Vec<(i64, i64, Option<String>)>) {
        let now = chrono::Utc::now().timestamp_millis();
        for (turn_id, seq, at) in failed {
            let fresh = at
                .as_deref()
                .is_some_and(|a| a >= self.installed_at.as_str() && time::age_ms(a).is_some_and(|ms| ms < NOTIFY_WINDOW_MS));
            if fresh && !self.sub_fails.iter().any(|p| p.turn_id == turn_id && p.seq == seq) {
                self.sub_fails.push(PendingFail { turn_id, seq, session_id: sid.to_string(), seen_ms: now });
            }
        }
    }

    /// 하위 실패 알림(설계 갈림길 2 — 끝남은 요청당 한 번, 부모가 끝난 뒤 실패는 바로). 하위 실패 알림 줄은 부모 요청을 다시 '작업 중'으로
    /// 되돌려 끝남 알림이 부모의 후속 정리 뒤로 밀린다 — 그래서 실패는 그와 따로 짧은 유예 뒤 한 번 알린다(같은 요청의 여러 실패는 하나로).
    /// 유예 안에 그 요청의 끝남 알림이 나가면 그 본문("하위 N개 끝남(실패 k) — …")이 담으므로 따로 알리지 않는다
    fn settle_sub_fails(&mut self, rep: &mut Report, now: i64) {
        for f in &rep.finished {
            if FINISHED.contains(&f.status.as_str()) {
                self.end_alerts.insert(f.turn_id, now);
            }
        }
        self.end_alerts.retain(|_, at| now - *at < NOTIFY_WINDOW_MS);
        if self.sub_fails.is_empty() {
            return;
        }
        let pending: Vec<PendingFail> = std::mem::take(&mut self.sub_fails)
            .into_iter()
            .filter(|p| !self.end_alerts.get(&p.turn_id).is_some_and(|&e| e >= p.seen_ms))
            .collect();
        let (due, keep): (Vec<PendingFail>, Vec<PendingFail>) = pending.into_iter().partition(|p| now - p.seen_ms >= SUB_FAIL_DEBOUNCE_MS);
        self.sub_fails = keep;
        let mut turns: Vec<(i64, String)> = due.iter().map(|p| (p.turn_id, p.session_id.clone())).collect();
        turns.sort();
        turns.dedup();
        for (turn_id, sid) in turns {
            let visible: bool = self
                .conn
                .query_row("SELECT hidden = 0 FROM turn WHERE id = ?1", params![turn_id], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
                .unwrap_or(false);
            if !visible {
                continue;
            }
            let rows: Vec<(String, String, Option<String>)> = due
                .iter()
                .filter(|p| p.turn_id == turn_id)
                .filter_map(|p| {
                    self.conn
                        .query_row(
                            "SELECT COALESCE(description, ''), COALESCE(agent_type, ''), result FROM turn_subagent
                              WHERE turn_id = ?1 AND seq = ?2 AND status = 'failed'",
                            params![turn_id, p.seq],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()
                        .ok()
                        .flatten()
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            rep.finished.push(Finished {
                turn_id,
                session_id: sid,
                status: crate::subagent::SUB_FAILED.into(),
                needs_input: false,
                text: crate::subagent::fail_text(&rows),
            });
        }
    }

    /// 파일은 그대로인데 바깥 신호(프로세스 종료·권한 대기·Stop 훅)로 상태가 바뀌는 요청
    fn recheck_open(&mut self, rep: &mut Report) {
        let keys: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|(_, st)| st.open.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            let Some(mut st) = self.files.remove(&k) else { continue };
            if st.shot == Shot::Hidden {
                // 숨긴 1회성 기록 — DB 에 쓰지 않는다(프로세스가 사라져 멈춘 것도 알림 후보로만)
                self.shot_alerts(&mut st, &[], rep);
                self.files.insert(k, st);
                continue;
            }
            let sid = st.session_id.clone();
            if let Some(acc) = st.open.as_mut() {
                let now = self.status_of(&sid, acc);
                if st.last_status.as_ref() != Some(&now) {
                    let tx = self.conn.unchecked_transaction().ok();
                    acc.dirty = true;
                    st.last_status = self.flush_turn(&sid, acc, rep);
                    if let Some(tx) = tx {
                        let _ = tx.commit();
                    }
                    rep.changed.insert(sid.clone());
                }
            }
            if self.follow_sides(&sid, &mut st) {
                let tx = self.conn.unchecked_transaction().ok();
                for acc in st.side.iter_mut().filter(|a| a.dirty) {
                    self.flush_turn(&sid, acc, rep);
                }
                if let Some(tx) = tx {
                    let _ = tx.commit();
                }
                rep.changed.insert(sid.clone());
            }
            self.files.insert(k, st);
        }
    }

    /// 기록을 처음 볼 때의 1회성 판정 재료 — 세션 행 · 앞부분을 읽었나 · 비대화형인가(Codex 첫 줄 · Claude 첫 진입점) ·
    /// 첫 요청이 세션으로 둘 까닭이 있나(앱에서 보낸 말 · 명령 — `/clear` 로 새로 생긴 세션은 첫 줄이 `/clear` 메아리)
    fn shot_verdict(&self, path: &Path, st: &FileState, closed: &[TurnAcc], partial: bool) -> oneshot::Verdict {
        let exists = self.session_exists(&st.session_id);
        let batch = if st.cx.is_some() {
            codex_meta(path).map(|m| oneshot::codex_exec(&m))
        } else {
            st.first_entry.as_deref().map(|e| oneshot::claude_print(Some(e)))
        };
        let first = closed
            .iter()
            .chain(st.open.iter())
            .chain(st.side.iter())
            .find(|a| !a.prompt_text.trim().is_empty() || a.slash.is_some())
            .map(|a| a.from_app() || a.slash.is_some());
        oneshot::verdict(exists, partial, batch, first)
    }

    fn shot_mode_for(&self, codex: bool) -> oneshot::Mode {
        if codex { self.shot_mode } else { self.shot_mode_claude }
    }

    /// 숨긴 1회성 기록의 끝난 요청 → 알림(설정 "알림만"일 때만). 요청마다 한 번 · 이 수집기가 뜬 뒤에 끝났고 최근인 것만 ·
    /// 일도 답도 없이 끝난 요청(목록에서도 숨기는 꼴)은 알리지 않는다
    fn shot_alerts(&self, st: &mut FileState, closed: &[TurnAcc], rep: &mut Report) {
        let sid = st.session_id.clone();
        let codex = st.cx.is_some();
        for acc in closed.iter().chain(st.open.iter()) {
            if acc.side || st.shot_done.contains(&acc.uuid) {
                continue;
            }
            let (status, needs_input) = self.status_of(&sid, acc);
            if !FINISHED.contains(&status.as_str()) {
                continue;
            }
            st.shot_done.push(acc.uuid.clone());
            let ended = [acc.stopped_at.as_deref(), acc.interrupted_at.as_deref(), acc.last_activity_at.as_deref()]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(acc.prompt_at.as_str())
                .to_string();
            let fresh = ended.as_str() >= self.started_at.as_str() && time::age_ms(&ended).is_some_and(|a| a < NOTIFY_WINDOW_MS);
            if self.shot_mode_for(codex) != oneshot::Mode::Notify || !fresh || acc.no_answer() {
                continue;
            }
            let ask = if needs_input { acc.response.as_deref().and_then(text::ask_line) } else { None };
            let text = ask.unwrap_or_else(|| {
                let line = crate::digest::summary_line(acc.response.as_deref(), acc.summary.as_deref(), None)
                    .unwrap_or_else(|| text::first_line(&acc.prompt_text).to_string());
                text::clip(&line, 140)
            });
            rep.oneshot.push(oneshot::Done {
                agent: if codex { "Codex" } else { "Claude Code" },
                folder: oneshot::folder_name(acc.cwd.as_deref()),
                status,
                needs_input,
                text,
                duration_ms: time::diff_ms(&acc.prompt_at, &ended).unwrap_or(0),
            });
        }
    }

    fn session_exists(&self, sid: &str) -> bool {
        self.conn
            .query_row("SELECT EXISTS(SELECT 1 FROM session WHERE id = ?1)", params![sid], |r| r.get(0))
            .unwrap_or(false)
    }

    fn upsert_session(&self, sid: &str, path: &Path, p: &SessionPatch, codex: bool) {
        let project_dir = p.cwd.clone();
        // Codex 스레드 이름은 기록 파일이 아니라 session_index.jsonl 에 있다
        let title = if codex { p.title.clone().or_else(|| self.codex_names.get(sid).cloned()) } else { p.title.clone() };
        if codex {
            crate::codex::remember(sid);
        }
        let _ = self.conn.execute(
            "INSERT INTO session (id, transcript_path, project_dir, title, agent_name, git_branch, cc_version, model,
                                  first_at, last_at, cost_usd, lines_added, lines_removed, agent, provider)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
                agent         = COALESCE(excluded.agent, session.agent),
                provider      = CASE WHEN excluded.agent IS NULL AND session.provider IS NOT NULL AND session.provider <> 'anthropic'
                                     THEN session.provider ELSE COALESCE(excluded.provider, session.provider) END,
                transcript_path = excluded.transcript_path,
                project_dir   = COALESCE(session.project_dir, excluded.project_dir),
                title         = COALESCE(excluded.title, session.title),
                agent_name    = COALESCE(excluded.agent_name, session.agent_name),
                git_branch    = COALESCE(excluded.git_branch, session.git_branch),
                cc_version    = COALESCE(excluded.cc_version, session.cc_version),
                model         = COALESCE(excluded.model, session.model),
                first_at      = CASE WHEN session.first_at IS NULL OR excluded.first_at < session.first_at
                                     THEN COALESCE(excluded.first_at, session.first_at) ELSE session.first_at END,
                last_at       = CASE WHEN session.last_at IS NULL OR excluded.last_at > session.last_at
                                     THEN COALESCE(excluded.last_at, session.last_at) ELSE session.last_at END,
                cost_usd      = COALESCE(excluded.cost_usd, session.cost_usd),
                lines_added   = COALESCE(excluded.lines_added, session.lines_added),
                lines_removed = COALESCE(excluded.lines_removed, session.lines_removed)",
            params![
                sid,
                path.to_string_lossy(),
                project_dir,
                title,
                p.agent_name,
                p.branch,
                p.version,
                p.model,
                p.first_at,
                p.last_at,
                p.cost_usd,
                p.lines_added,
                p.lines_removed,
                codex.then_some(crate::codex::AGENT),
                p.provider
            ],
        );
    }

    /// Codex 턴의 (status, needs_input). 턴 끝(task_complete)·중단(turn_aborted) 줄이 기록에 분명히 남으므로
    /// 그게 없으면 "작업 중" — 단, 스레드를 연 프로세스가 없고(잠금 파일) 한동안 조용하면 멈춘 것으로 본다.
    fn codex_status(&self, sid: &str, acc: &TurnAcc) -> (String, bool) {
        let has_work = acc.api_calls() > 0 || acc.response.is_some();
        let status = if acc.side && acc.closed {
            "done"
        } else if acc.interrupted_last() {
            "interrupted"
        } else if acc.stopped_at.is_some() {
            if has_work { "done" } else { "stopped" }
        } else if acc.closed {
            // 끝 줄 없이 다음 턴이 시작됐다 — 프로세스가 끊겼다
            "interrupted"
        } else {
            let alive = self.codex_live.as_ref().is_some_and(|l| l.contains(sid));
            // 열려 있는지 알 수 없는 플랫폼이면 조용한 시간으로만(길게) 본다
            let limit = if self.codex_live.is_some() { DEAD_QUIET_MS } else { 30 * 60_000 };
            let quiet = acc
                .last_activity_at
                .as_deref()
                .or(Some(acc.prompt_at.as_str()))
                .and_then(time::age_ms)
                .map(|a| a > limit)
                .unwrap_or(true);
            if !alive && quiet { "stopped" } else { "running" }
        };
        let needs_input = status == "done" && self.asks(sid, acc);
        (status.to_string(), needs_input)
    }

    /// 작업 중에 보낸 말들을 앞 요청의 상태에 맞춘다 — 앞 요청이 끝나면 그 최종 답을 받는다. 바뀐 게 있으면 true
    fn follow_sides(&self, sid: &str, st: &mut FileState) -> bool {
        let Some(main) = st.open.as_ref() else { return false };
        let (ms, _) = self.status_of(sid, main);
        let finished = FINISHED.contains(&ms.as_str()) || ms == "background";
        let mut any = false;
        for side in st.side.iter_mut() {
            let before = (side.follow.clone(), side.response.clone(), side.stopped_at.clone());
            side.follow = Some(ms.clone());
            if finished {
                settle_side(side, main);
            }
            if before != (side.follow.clone(), side.response.clone(), side.stopped_at.clone()) {
                side.dirty = true;
                any = true;
            }
        }
        any
    }

    /// 응답이 사용자에게 묻고 끝났나(`text::asks_user`) — 같은 요청의 같은 응답이면 메모에서(`ask_cache`)
    fn asks(&self, sid: &str, acc: &TurnAcc) -> bool {
        acc.response.as_deref().is_some_and(|r| self.ask.borrow_mut().asks_user(sid, &acc.uuid, r))
    }

    /// (status, needs_input)
    fn status_of(&self, sid: &str, acc: &TurnAcc) -> (String, bool) {
        if acc.codex {
            return self.codex_status(sid, acc);
        }
        let live = self.live.get(sid).cloned().unwrap_or_default();
        let has_work = acc.api_calls() > 0 || acc.response.is_some();
        let mut status: &str;
        if acc.side && !acc.closed {
            if let Some(f) = acc.follow.as_deref() {
                // 앞 요청을 따라간다 — 끝나면(백그라운드 대기 포함) 끝, 아니면 작업 중
                let done = FINISHED.contains(&f) || f == "background";
                let needs = done && self.asks(sid, acc);
                return (if done { "done" } else { "running" }.into(), needs);
            }
        }
        if acc.side && acc.closed {
            // 작업 중에 보낸 말은 답 글이 없어도 "멈춤"이 아니다 — 앞 요청 안에서 이어졌다
            return ("done".into(), self.asks(sid, acc));
        }
        if acc.closed {
            status = if acc.interrupted_last() {
                "interrupted"
            } else if has_work {
                "done"
            } else {
                "stopped"
            };
        } else if acc.pending_ask.is_some() {
            status = "waiting";
        } else if acc.interrupted_last() {
            status = "interrupted";
        } else if acc.quiet_since_stop() {
            status = if acc.pending_bg > 0 { "background" } else { "done" };
        } else {
            status = "running";
            // 이 요청의 마지막 활동 — 모델이 아직 한 마디도 안 했으면 요청 시각. 그보다 앞선 신호는 앞 요청의 것이다:
            // 세션을 끄기 전에 받은 Stop 훅 · 이어서 띄운 직후의 등록부 idle 을 "끝남"으로 읽으면 전달 스레드가 그 세션을
            // 모델이 움직이기 전에 멈추고 답 없는 요청은 숨김이 됐다(0.10.1 Windows 점검 문제 1 — 0.6.0 부터 있던 결함)
            let since = acc.last_activity_at.as_deref().unwrap_or(acc.prompt_at.as_str());
            // Stop 훅이 마지막 활동 뒤에 왔다 = 모델이 멈췄다
            if live.stop_hook_at.as_deref().is_some_and(|t| t >= since) {
                status = "done";
            }
            // 등록부가 idle = 입력을 기다린다. 앱에서 보낸 말이 아직 아무 활동도 없으면 첫 답 전 유예만큼 기다린다 — 이어서 띄운 세션이
            // 기동하는 동안 등록부가 idle 로 보이면(Windows 의 느린 기동) 5초 만에 끝남·가짜 알림이 됐다(리뷰 필수 2)
            let idle_wait = if acc.from_app() && acc.last_activity_at.is_none() { self.empty_grace_ms } else { 5_000 };
            if live.alive && live.status.as_deref() == Some("idle") && time::age_ms(since).map(|a| a > idle_wait).unwrap_or(true) {
                status = "done";
            }
        }
        if !acc.closed && matches!(status, "running" | "background") {
            // 권한 승인 대기 (Notification 훅)
            if let (Some(at), Some(msg)) = (&live.notify_at, &live.notify_msg) {
                let newer = acc.last_activity_at.as_deref().map(|a| at.as_str() >= a).unwrap_or(true);
                let m = msg.to_lowercase();
                if newer && (m.contains("permission") || m.contains("approve") || m.contains("allow")) {
                    status = "waiting";
                }
            }
        }
        if !acc.closed && matches!(status, "running" | "background" | "waiting") && !live.alive {
            let quiet = acc
                .last_activity_at
                .as_deref()
                .or(Some(acc.prompt_at.as_str()))
                .and_then(time::age_ms)
                .map(|a| a > DEAD_QUIET_MS)
                .unwrap_or(true);
            if quiet {
                status = if has_work { "done" } else { "stopped" };
                if acc.pending_bg > 0 || status == "stopped" {
                    status = "stopped";
                }
            }
        }
        let needs_input = status == "done" && self.asks(sid, acc);
        (status.to_string(), needs_input)
    }

    /// 기록에서 지운 요청인가(지운 뒤에 새 활동이 붙지 않은 것). 줄 위치로 만든 ID(pos-…)는 같은 세션에서만 맞춘다.
    fn deleted_before(&self, sid: &str, acc: &TurnAcc) -> bool {
        let deleted_at: Option<String> = self
            .conn
            .query_row(
                "SELECT MAX(deleted_at) FROM turn_deleted
                  WHERE prompt_uuid = ?1 AND (session_id = ?2 OR prompt_uuid NOT LIKE 'pos-%')",
                params![acc.uuid, sid],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        let Some(d) = deleted_at else { return false };
        !acc.last_activity_at.as_deref().is_some_and(|a| a > d.as_str())
    }

    /// 요청 하나를 DB 에 쓴다. 반환: 이번에 계산된 (status, needs_input)
    fn flush_turn(&self, sid: &str, acc: &mut TurnAcc, rep: &mut Report) -> Option<(String, bool)> {
        // 같은 답 요청에서 확인된 민감 메아리만 가린다. 모든 파생 저장·알림은 이 뒤의 누적값에서 만든다.
        // 값은 이 요청의 보낸 말(대화 기록 줄)에서 읽은 것 — 다시 읽을 때마다 같은 가림이 다시 적용된다(앱 재시작·PARSER_VERSION 재읽기)
        let redact = match (&acc.echo_src, acc.from_app()) {
            (Some(src), true) => src.redactor(sid),
            _ => crate::prompt::EchoRedactor::default(),
        };
        let mut response_changed = false;
        if let Some(t) = &mut acc.response { response_changed = redact.apply(t); }
        for t in [&mut acc.summary, &mut acc.understanding, &mut acc.pending_ask].into_iter().flatten() { redact.apply(t); }
        for p in &mut acc.plan { redact.apply(&mut p.text); }
        for s in &mut acc.steps {
            if redact.apply(&mut s.text) { acc.steps_saved = 0; }
            if let Some(name) = &mut s.name { if redact.apply(name) { acc.steps_saved = 0; } }
        }
        for sub in &mut acc.subs {
            redact.apply(&mut sub.description);
            if let Some(r) = &mut sub.result { redact.apply(r); }
        }
        // 경로에서 만들어지는 태그·표시 값에도 같은 가림을 적용한다.
        acc.files = std::mem::take(&mut acc.files).into_iter().map(|(mut p, n)| { redact.apply(&mut p); (p, n) }).collect();
        acc.touched = std::mem::take(&mut acc.touched).into_iter().map(|mut p| { redact.apply(&mut p); p }).collect();
        let (status, needs_input) = self.status_of(sid, acc);
        // 기록에서 지운 요청 — 원본을 다시 읽어도, 이어서 실행한 복사본 세션에 같은 요청이 있어도 쓰지 않는다.
        // 지운 뒤에 새 활동(백그라운드 작업 완료 등)이 붙었으면 다시 받는다. 상태는 돌려준다 — None 이면
        // 부르는 쪽이 "상태가 바뀌었다"로 보고 틱마다 다시 쓰려 한다.
        if self.deleted_before(sid, acc) {
            return Some((status, needs_input));
        }
        let finished = FINISHED.contains(&status.as_str());
        let t = acc.totals();
        let ended_at = if finished || status == "background" {
            match (&acc.stopped_at, &acc.last_activity_at) {
                (Some(s), Some(a)) => Some(if s > a { s.clone() } else { a.clone() }),
                (Some(s), None) => Some(s.clone()),
                (None, Some(a)) => Some(a.clone()),
                (None, None) => Some(acc.prompt_at.clone()),
            }
        } else {
            None
        };
        let span_end = ended_at.clone().or_else(|| acc.last_activity_at.clone());
        let duration_ms = span_end.as_deref().and_then(|e| time::diff_ms(&acc.prompt_at, e));
        let ttfr = acc.first_reply_at.as_deref().and_then(|f| time::diff_ms(&acc.prompt_at, f));
        // 앱(입력창·예약·폰 답)에서 보낸 말은 답 없이 끝나도 숨기지 않는다 — 숨기면 보낸 말이 화면에서 사라진다(사용자가 "응답 없이 끝남"을 봐야 한다)
        let from_app = acc.from_app();
        // 모델을 부르지 않는 설정 명령(`/model 이름`·`/effort 값` — 세션 설정의 바로 넣기 `session_live` 가 치는 것)은 도는 동안에도 숨긴다.
        // 로컬 명령은 Stop 훅이 없어 등록부 idle 5초 규칙으로 끝나므로, 인자 글이 있으면 그동안 목록에 "진행 중"이 떴다 사라졌다
        let local_setting = acc.slash.as_deref().is_some_and(|s| LOCAL_SETTING_CMDS.contains(&s));
        let hidden = !acc.side
            && !from_app
            && acc.api_calls() == 0
            && acc.response.is_none()
            && (finished || (acc.slash.is_some() && (acc.prompt_text.is_empty() || local_setting)));
        let plan_json = if acc.plan.is_empty() {
            None
        } else {
            Some(
                Value::Array(acc.plan.iter().map(|p| json!({"text": p.text, "status": p.status})).collect())
                    .to_string(),
            )
        };

        // (id, 상태, 알렸나, 답이 없었나)
        let old: Option<(i64, String, i64, bool)> = self
            .conn
            .query_row(
                "SELECT id, status, notified, api_calls = 0 AND TRIM(COALESCE(response_text, '')) = '' FROM turn WHERE session_id = ?1 AND prompt_uuid = ?2",
                params![sid, acc.uuid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .ok()
            .flatten();

        // 설치 전에 끝난 요청은 이미 본 것으로 친다 (백필이 안 읽음 수백 개를 만들지 않게)
        let cutoff = if acc.codex { self.codex_since.as_str() } else { self.installed_at.as_str() };
        let backfilled = finished && ended_at.as_deref().map(|e| e < cutoff).unwrap_or(false);
        let read_at: Option<String> = if backfilled { ended_at.clone() } else { None };

        let res = self.conn.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, origin, prompt_source, peer_name, prompt_at, prompt_text,
                slash_command, understanding, plan_json, summary, response_text, first_reply_at, last_activity_at,
                stopped_at, ended_at, duration_ms, active_ms, ttfr_ms, status, needs_input, hidden, error_count,
                pending_bg, model, effort, api_calls, input_tokens, output_tokens, thinking_tokens, cache_create_5m,
                cache_create_1h, cache_read, web_search, web_fetch, context_tokens, tool_calls, files_changed,
                subagent_count, task_notifications, cwd, git_branch, read_at, notified, updated_at)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM turn WHERE session_id = ?1), ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27,
                ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45)
             ON CONFLICT(session_id, prompt_uuid) DO UPDATE SET
                origin = excluded.origin, prompt_source = excluded.prompt_source, peer_name = excluded.peer_name,
                prompt_at = excluded.prompt_at, prompt_text = excluded.prompt_text, slash_command = excluded.slash_command,
                understanding = excluded.understanding, plan_json = excluded.plan_json, summary = excluded.summary,
                response_text = excluded.response_text, first_reply_at = excluded.first_reply_at,
                last_activity_at = excluded.last_activity_at, stopped_at = excluded.stopped_at,
                ended_at = excluded.ended_at, duration_ms = excluded.duration_ms, active_ms = excluded.active_ms,
                ttfr_ms = excluded.ttfr_ms, status = excluded.status, needs_input = excluded.needs_input,
                hidden = excluded.hidden, error_count = excluded.error_count, pending_bg = excluded.pending_bg,
                model = excluded.model, effort = excluded.effort, api_calls = excluded.api_calls,
                input_tokens = excluded.input_tokens, output_tokens = excluded.output_tokens,
                thinking_tokens = excluded.thinking_tokens, cache_create_5m = excluded.cache_create_5m,
                cache_create_1h = excluded.cache_create_1h, cache_read = excluded.cache_read,
                web_search = excluded.web_search, web_fetch = excluded.web_fetch,
                context_tokens = excluded.context_tokens, tool_calls = excluded.tool_calls,
                files_changed = excluded.files_changed, subagent_count = excluded.subagent_count,
                task_notifications = excluded.task_notifications, cwd = excluded.cwd, git_branch = excluded.git_branch,
                updated_at = excluded.updated_at",
            params![
                sid,
                acc.uuid,
                acc.origin,
                acc.source,
                acc.peer_name,
                acc.prompt_at,
                acc.prompt_text,
                acc.slash,
                acc.understanding,
                plan_json,
                acc.summary,
                acc.response,
                acc.first_reply_at,
                acc.last_activity_at,
                acc.stopped_at,
                ended_at,
                duration_ms,
                acc.active_ms,
                ttfr,
                status,
                needs_input as i64,
                hidden as i64,
                acc.errors,
                acc.pending_bg,
                LocalTop(&acc.models).get(),
                LocalTop(&acc.efforts).get(),
                acc.api_calls(),
                t.input,
                t.output,
                t.thinking,
                t.cc5m,
                t.cc1h,
                t.cache_read,
                t.web_search,
                t.web_fetch,
                acc.context_tokens(),
                acc.tools.values().sum::<i64>(),
                acc.files.len() as i64,
                acc.subs.len() as i64,
                acc.task_notes,
                acc.cwd,
                acc.branch,
                read_at,
                backfilled as i64,
                time::now_iso(),
            ],
        );
        if let Err(err) = res {
            eprintln!("[ai-inbox] 요청 저장 실패 {}: {err}", acc.uuid);
            return None;
        }
        let turn_id: i64 = self
            .conn
            .query_row(
                "SELECT id FROM turn WHERE session_id = ?1 AND prompt_uuid = ?2",
                params![sid, acc.uuid],
                |r| r.get(0),
            )
            .ok()?;

        // 자식 표 — 도구·파일·서브에이전트는 작아서 통째로 바꾼다
        let _ = self.conn.execute("DELETE FROM turn_tool WHERE turn_id = ?1", params![turn_id]);
        for (name, n) in &acc.tools {
            let _ = self.conn.execute(
                "INSERT INTO turn_tool (turn_id, tool_name, calls) VALUES (?1, ?2, ?3)",
                params![turn_id, name, n],
            );
        }
        let _ = self.conn.execute("DELETE FROM turn_file WHERE turn_id = ?1", params![turn_id]);
        for (path, n) in &acc.files {
            let _ = self.conn.execute(
                "INSERT INTO turn_file (turn_id, path, edits) VALUES (?1, ?2, ?3)",
                params![turn_id, path, n],
            );
        }
        crate::tags::save_touched(&self.conn, turn_id, &acc.touched);
        // 요청 시점 훅이 정해 둔 태그가 있으면 잇는다(Codex 는 훅이 없다)
        if !acc.codex && crate::tags::attach_for_turn(&self.conn, sid, turn_id, &acc.prompt_text, &acc.prompt_at) {
            rep.tags_changed = true;
        }
        if response_changed {
            // 원문 지문이 맞더라도 과거 모델 요약에 값이 남아 있을 수 있으므로 지운다.
            let _ = self.conn.execute("UPDATE turn SET digest = NULL WHERE id = ?1", params![turn_id]);
        }
        // 폴더 규칙(0.10.1): 이 요청이 실제로 다룬 경로(위에서 저장한 turn_touch)가 경로 규칙에 들 때만 — 다룬 경로는 작업 중에 늘어나므로 쓸 때마다 본다
        if !acc.codex && !acc.touched.is_empty() && crate::tags::attach_folder(&self.conn, turn_id) {
            rep.tags_changed = true;
        }
        let _ = self.conn.execute("DELETE FROM turn_subagent WHERE turn_id = ?1", params![turn_id]);
        for (i, s) in acc.subs.iter().enumerate() {
            let dur = match (&s.started_at, &s.ended_at) {
                (Some(a), Some(b)) => time::diff_ms(a, b),
                _ => None,
            };
            let _ = self.conn.execute(
                "INSERT INTO turn_subagent (turn_id, seq, agent_type, description, background, started_at, ended_at, duration_ms,
                     agent_key, tool_use_id, status, tokens, result)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![turn_id, i as i64, s.agent_type, s.description, s.background as i64, s.started_at, s.ended_at, dur,
                    s.key, Some(s.tool_id.as_str()).filter(|t| !t.is_empty()), s.status, s.tokens, s.result],
            );
        }
        // 하위 완료 뒤 부모가 자동으로 이어 쓴 횟수 — TURN_COLUMNS 밖 가산 열이라 따로 쓴다
        let _ = self.conn.execute("UPDATE turn SET followups = ?2 WHERE id = ?1 AND followups != ?2", params![turn_id, acc.followups]);
        // 작업 과정은 append-only — 이번 실행에서 처음 쓰는 요청이면 비우고 전부, 아니면 새 것만
        if acc.steps_saved == 0 {
            let _ = self.conn.execute("DELETE FROM turn_step WHERE turn_id = ?1", params![turn_id]);
        }
        for (i, s) in acc.steps.iter().enumerate().skip(acc.steps_saved) {
            let _ = self.conn.execute(
                "INSERT OR REPLACE INTO turn_step (turn_id, seq, at, kind, name, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![turn_id, i as i64, s.at, s.kind, s.name, s.text],
            );
        }
        acc.steps_saved = acc.steps.len();
        acc.dirty = false;
        // 작업 중에 보낸 말은 원래 요청보다 늦게 줄에 오른다 — 이미 뒤 요청이 있으면(다시 읽기 등)
        // 순서 번호를 보낸 시각 순으로 다시 매겨 대화에서 제자리에 오게 한다
        if acc.side && old.is_none() {
            let later: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM turn WHERE session_id = ?1 AND prompt_at > ?2)",
                    params![sid, acc.prompt_at],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if later {
                let _ = self.conn.execute(
                    "UPDATE turn SET seq = (SELECT COUNT(*) FROM turn t2 WHERE t2.session_id = turn.session_id
                         AND (t2.prompt_at < turn.prompt_at OR (t2.prompt_at = turn.prompt_at AND t2.id <= turn.id)))
                      WHERE session_id = ?1",
                    params![sid],
                );
            }
        }

        // 알림 후보: 방금 끝났거나(✅) 사용자를 기다리게 됐다(❓·권한)
        let was = old.as_ref().map(|(_, s, _, _)| s.as_str()).unwrap_or("");
        // 하위 완료로 다시 돈 요청(알림을 이미 냈다)이 승인을 기다리면 그것은 새로 답이 필요한 일이다 — 이미 알렸어도 알린다
        let already = (old.as_ref().map(|(_, _, n, _)| *n != 0).unwrap_or(false) && !(status == "waiting" && acc.rerun_by_sub)) || backfilled;
        let attention = finished || status == "waiting";
        // 알리지 않고 둔 "답 없는 끝남"에 이제 답이 붙었으면 새 끝남이다(그 답으로 알린다)
        let answered_now = old.as_ref().is_some_and(|(_, _, n, empty)| *n == 0 && *empty) && !acc.no_answer();
        let was_attention = (FINISHED.contains(&was) || was == "waiting") && !answered_now;
        // 끝남 알림은 요청당 한 번 — 이 요청이 띄운 백그라운드 하위가 아직 돌면 미룬다(실패·중단·30분 조용·부모 사라짐·다음 요청이면 푼다).
        // 미뤘던 요청(끝났는데 아직 안 알림)은 하위가 다 끝나 다시 끝날 때 한 번 알린다
        let sub_counts = crate::subagent::counts(acc.subs.iter().map(|s| (s.background, s.status)));
        let parent_alive = self.live.get(sid).is_some_and(|l| l.alive);
        let quiet_ms = acc.last_activity_at.as_deref().or(Some(acc.prompt_at.as_str())).and_then(time::age_ms);
        let hold = finished && crate::subagent::hold_finish(&sub_counts, acc.closed, parent_alive, quiet_ms);
        let held_before = sub_counts.total > 0
            && acc.subs.iter().any(|s| s.background)
            && old.as_ref().is_some_and(|(_, s, n, _)| *n == 0 && FINISHED.contains(&s.as_str()));
        // 앱에서 보낸 말이 답 없이 끝남 — 이어서 띄운 직후의 오판일 수 있어 알림은 첫 답 전 유예 뒤로(`notify_deferred`).
        // 숨기지는 않는다(리뷰 필수 2: 느린 기동에서 보낸 말 본문이 "끝남" 알림으로 뜨고 답이 오면 또 왔다)
        let defer = from_app && acc.no_answer() && time::age_ms(&acc.prompt_at).is_some_and(|a| a < self.empty_grace_ms);
        // 사용자가 직접 중단한 앱 발송 말(답 없음)은 알릴 결과가 없다 — 터미널에서 친 말이 답 없이 중단되면 숨겨져 알리지 않는 것과 같게
        let stopped_by_user = from_app && acc.no_answer() && status == "interrupted";
        let recent = ended_at
            .as_deref()
            .or(acc.last_activity_at.as_deref())
            .and_then(time::age_ms)
            .map(|a| a < NOTIFY_WINDOW_MS)
            .unwrap_or(false);
        // 따로 답한 글이 없는 "작업 중에 보낸 말"은 결과가 아니다 — 안 읽음·알림을 만들지 않는다
        let no_result_side = acc.side && acc.closed && acc.response.is_none();
        if no_result_side {
            let _ = self.conn.execute(
                "UPDATE turn SET read_at = COALESCE(read_at, ended_at, prompt_at), notified = 1 WHERE id = ?1",
                params![turn_id],
            );
        }
        if attention && (!was_attention || held_before) && !already && !hidden && recent && !no_result_side && !defer && !stopped_by_user && !hold {
            let body = acc
                .summary
                .clone()
                .or_else(|| acc.response.clone())
                .unwrap_or_else(|| acc.prompt_text.clone());
            // 답이 필요한 결과는 묻는 줄을, 질문 도구로 묻는 중이면 그 물음을, 그 밖엔 결과 요약을(Claude Code 요약 → 규칙 요약 —
            // `digest::summary_line`, 모델 요약은 뒤에 생긴다). 알림 본문을 끈 설정은 lib.rs notify 가 그대로 지킨다
            let ask = if needs_input {
                acc.response.as_deref().and_then(text::ask_line)
            } else if status == "waiting" {
                acc.steps
                    .iter()
                    .rev()
                    .find(|s| s.kind == "tool")
                    .filter(|s| s.name.as_deref() == Some("AskUserQuestion"))
                    .map(|s| text::clip(text::first_line(s.text.trim()).trim(), 140))
                    .filter(|q| !q.is_empty())
            } else {
                None
            };
            let text = if from_app && finished && acc.no_answer() {
                no_answer_text(&body)
            } else {
                ask.unwrap_or_else(|| {
                    let line = crate::digest::summary_line(acc.response.as_deref(), acc.summary.as_deref(), None)
                        .unwrap_or_else(|| text::first_line(&body).to_string());
                    // 백그라운드 하위를 띄운 요청 — "하위 N개 끝남(실패 k · 중단 m) — 결과 첫 줄"
                    if acc.subs.iter().any(|s| s.background) && !needs_input {
                        crate::subagent::finish_text(&sub_counts, &text::clip(&line, 120))
                    } else {
                        text::clip(&line, 140)
                    }
                })
            };
            rep.finished.push(Finished { turn_id, session_id: sid.to_string(), status: status.clone(), needs_input, text });
            let _ = self.conn.execute("UPDATE turn SET notified = 1 WHERE id = ?1", params![turn_id]);
        }
        if status == "waiting" || !finished {
            // 다시 돌기 시작하면 다음 완료 때 또 알릴 수 있게 — 하위 완료 알림으로 부모가 이어 쓰는 것은 같은 요청의 후속 정리라
            // 다시 알리지 않는다(요청당 한 번). 승인 대기는 아래 attention 으로 따로 알린다
            if was_attention && !attention && !acc.rerun_by_sub {
                let _ = self.conn.execute("UPDATE turn SET notified = 0 WHERE id = ?1", params![turn_id]);
            }
        }
        // 보관한 뒤에 새 요청이 오거나 하던 일이 끝나면 목록으로 되돌린다 — 보관 때문에 새 결과를 놓치지 않게.
        // 시각으로 가른다(앱이 꺼져 있던 동안 온 것도 되돌린다). 다시 읽기로 옛 요청을 다시 쓰는 것은 되돌리지 않는다.
        if !backfilled && !hidden {
            let since: Option<Option<String>> = self
                .conn
                .query_row("SELECT archived_at FROM session WHERE id = ?1 AND hidden = 1", params![sid], |r| r.get(0))
                .optional()
                .ok()
                .flatten();
            if let Some(since) = since {
                let since = since.unwrap_or_default();
                let fresh_prompt = old.is_none() && acc.prompt_at.as_str() > since.as_str();
                let done_at = ended_at.as_deref().or(acc.last_activity_at.as_deref()).unwrap_or("");
                let fresh_result = attention && !was_attention && done_at > since.as_str();
                if fresh_prompt || fresh_result {
                    let _ = self
                        .conn
                        .execute("UPDATE session SET hidden = 0, archived_at = NULL WHERE id = ?1", params![sid]);
                }
            }
        }
        rep.changed.insert(sid.to_string());
        Some((status, needs_input))
    }
}

struct LocalTop<'a>(&'a BTreeMap<String, i64>);
impl LocalTop<'_> {
    fn get(&self) -> Option<String> {
        TurnAcc::top(self.0)
    }
}

// ── 줄 해석 ──────────────────────────────────────────────────────────────────

/// 완결된 줄만 읽는다(쓰는 중인 마지막 줄은 다음 번에). 반환: 다음 읽기 위치
const MAX_LINE: usize = 64 * 1024 * 1024;

fn read_lines(path: &Path, start: u64, mut f: impl FnMut(u64, &[u8])) -> std::io::Result<u64> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut rd = BufReader::with_capacity(1 << 20, file);
    let mut pos = start;
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    loop {
        buf.clear();
        // 한 줄이 64MB 를 넘으면(비정상) 메모리에 모으지 않고 줄 끝까지 흘려보낸다
        let mut len = 0usize;
        let mut oversized = false;
        let complete = loop {
            let chunk = rd.fill_buf()?;
            if chunk.is_empty() {
                break false;
            }
            let (take, done) = match chunk.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (chunk.len(), false),
            };
            if !oversized {
                if len + take > MAX_LINE {
                    oversized = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
            len += take;
            rd.consume(take);
            if done {
                break true;
            }
        };
        if !complete {
            break; // 쓰는 중인 마지막 줄 — 다음 번에
        }
        if !oversized {
            f(pos, &buf);
        }
        pos += len as u64;
    }
    Ok(pos)
}

/// 같은 요청과 작업 중 받은 답에서 이어지는 새 모델 글/도구 결과만 가린다.
fn redact_active_value(st: &FileState, value: &mut Value) {
    if let Some(main) = &st.open {
        for src in main.echo_src.iter().chain(main.echo_follow.iter()) {
            src.redactor(&st.session_id).apply_json(value);
        }
    }
}

fn feed(st: &mut FileState, line_start: u64, raw: &[u8], closed: &mut Vec<TurnAcc>, patch: &mut SessionPatch) {
    let Ok(mut line) = serde_json::from_slice::<Line>(raw) else { return };
    // 1회성 판별(`oneshot.rs`): 처음 본 진입점 · 그 뒤 대화형 진입점 줄(sdk 로 시작하지 않는 값)이 이어 붙었나 — 곁가지 줄은 보지 않는다
    if let Some(e) = line.entrypoint.as_deref().filter(|_| !line.is_sidechain) {
        match st.first_entry.as_deref() {
            None => st.first_entry = Some(text::clip(e, 40)),
            Some(f) if f != e && !e.starts_with("sdk") => st.entry_other = true,
            _ => {}
        }
    }
    // 작업 중에 받은 답은 원래 요청과 별도 답 카드 양쪽에 같은 모델 출력이 들어간다.
    // 새 출력만 먼저 가려서 원래 요청의 앞선 정상 글을 덮어쓰지 않는다.
    let model_output = line.typ.as_deref() == Some("assistant") || line.typ.as_deref() == Some("system")
        || (line.typ.as_deref() == Some("user") && line.message.as_ref().and_then(|m| m.content.as_ref()).and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))));
    if model_output {
        if let Some(v) = line.message.as_mut().and_then(|m| m.content.as_mut()) { redact_active_value(st, v); }
        if let Some(v) = &mut line.content { redact_active_value(st, v); }
    }
    let typ = line.typ.as_deref().unwrap_or("");
    let at = line.timestamp.as_deref().and_then(time::normalize);

    match typ {
        "custom-title" => {
            if let Some(t) = line.custom_title.as_ref().filter(|t| !t.trim().is_empty()) {
                patch.title = Some(t.trim().to_string());
            }
            return;
        }
        "agent-name" => {
            if let Some(t) = line.agent_name.as_ref().filter(|t| !t.trim().is_empty()) {
                patch.agent_name = Some(t.trim().to_string());
            }
            return;
        }
        "cost-state" => {
            patch.cost_usd = line.total_cost.or(patch.cost_usd);
            patch.lines_added = line.lines_added.or(patch.lines_added);
            patch.lines_removed = line.lines_removed.or(patch.lines_removed);
            return;
        }
        "user" | "assistant" | "system" | "attachment" => {}
        _ => return,
    }
    if line.is_sidechain {
        return;
    }
    if let Some(a) = &at {
        if patch.first_at.as_deref().map(|f| a.as_str() < f).unwrap_or(true) {
            patch.first_at = Some(a.clone());
        }
        if patch.last_at.as_deref().map(|l| a.as_str() > l).unwrap_or(true) {
            patch.last_at = Some(a.clone());
        }
    }
    if let Some(c) = &line.cwd {
        if patch.cwd.is_none() {
            patch.cwd = Some(c.clone());
        }
    }
    if line.git_branch.is_some() {
        patch.branch = line.git_branch.clone();
    }
    if line.version.is_some() {
        patch.version = line.version.clone();
    }

    match typ {
        "user" => on_user(st, line_start, &line, at, closed),
        "attachment" => on_attachment(st, line_start, &line, at, closed),
        "assistant" => {
            if let Some(acc) = st.open.as_mut() {
                on_assistant(acc, &line, at.clone(), patch);
            }
            answer_side(st, &line, at, closed);
        }
        "system" => {
            if let Some(acc) = st.open.as_mut() {
                on_system(acc, &line, at);
            }
        }
        _ => {}
    }
}

/// 작업 도중 들어온 입력. Claude Code 는 모델이 일하는 동안 보낸 말을 `user` 줄이 아니라
/// `attachment{type: queued_command}` 로 대화에 끼워 넣는다 — 안 읽으면 그 질문이 통째로 사라진다.
fn on_attachment(st: &mut FileState, line_start: u64, line: &Line, at: Option<String>, closed: &mut Vec<TurnAcc>) {
    let Some(a) = &line.attachment else { return };
    if a.get("type").and_then(Value::as_str) != Some("queued_command") {
        return;
    }
    let prompt = a.get("prompt").map(text::text_of).unwrap_or_default();
    if prompt.trim().is_empty() {
        return;
    }
    let mode = a.get("commandMode").and_then(Value::as_str).unwrap_or("prompt");
    let kind = a.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str).unwrap_or("");
    let when = a
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(time::normalize)
        .or(at.clone())
        .unwrap_or_else(time::now_iso);
    let uuid = a
        .get("source_uuid")
        .and_then(Value::as_str)
        .or(line.uuid.as_deref())
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("pos-{line_start}"));
    let rewake = if mode == "task-notification" { text::rewake_message(&prompt) } else { None };
    let echo = rewake.is_some();
    let (mode, kind, prompt) = match rewake {
        Some(msg) => ("prompt", "human", msg),
        None => (mode, kind, prompt),
    };
    match (mode, kind) {
        ("prompt", "human") | ("prompt", "") | ("prompt", "channel") => {
            let c = if kind == "channel" {
                text::clean_prompt(&text::strip_channel_tag(&prompt))
            } else {
                text::clean_prompt(&prompt)
            };
            if c.text.is_empty() && c.slash.is_none() {
                return;
            }
            let (body, origin) = inbox_or(&c.text, if kind == "channel" { "channel" } else { "human" });
            let body = text::redact(&body);
            let Some(main) = st.open.as_mut() else {
                // 돌던 요청이 없으면 평범한 새 요청이다
                let mut acc = TurnAcc::new(uuid, when, line, body, c.slash, origin, None);
                acc.echo = echo;
                start_turn(st, line_start, acc, closed);
                return;
            };
            main.step(&Some(when.clone()), "ask", None, text::clip(&body, 2000));
            main.touch(&at);
            let mut side = TurnAcc::new(uuid, when, line, body, c.slash, origin, None);
            side.source = Some("mid-turn".into());
            side.side = true;
            side.echo = echo;
            side.cwd = side.cwd.clone().or(main.cwd.clone());
            side.branch = side.branch.clone().or(main.branch.clone());
            if let Some(src) = &side.echo_src { main.echo_follow.push(src.clone()); }
            st.side.push(side);
        }
        ("prompt", "peer") => {
            let (peer, body) = text::parse_peer(&prompt);
            let sender = a.get("origin").and_then(|o| o.get("senderTaskId")).and_then(Value::as_str).filter(|s| !s.is_empty());
            if let Some(sender) = sender {
                on_sub_message(st, closed, &Some(when), sender, &text::redact(&body));
                return;
            }
            if let Some(main) = st.open.as_mut() {
                main.step(&Some(when), "ask", Some(peer.unwrap_or_else(|| "다른 세션".into())), text::safe(&body, 2000));
                main.touch(&at);
            }
        }
        ("task-notification", _) if st.open.is_some() => on_task_note(st, closed, &Some(when), &prompt),
        _ => {}
    }
}

/// 작업 도중 보낸 말의 답: **그 말을 받은 직후 모델 응답 하나(같은 requestId)** 안의 글만 답으로 붙인다.
/// 그 응답에 글이 없으면(바로 도구만 부름) 억지로 붙이지 않는다 — 뒤의 진행 안내가 답처럼 보이는 것을 막는다.
/// (Claude Code 는 도구 호출 앞의 짧은 글을 대화 기록에 남기지 않을 때가 있다 — 실측 2026-09-24)
fn answer_side(st: &mut FileState, line: &Line, at: Option<String>, _closed: &mut Vec<TurnAcc>) {
    if line.is_api_error {
        return;
    }
    let rid = line.request_id.clone().unwrap_or_default();
    for side in st.side.iter_mut() {
        if side.answered {
            continue;
        }
        match &side.reply_req {
            None => side.reply_req = Some(rid.clone()),
            Some(r) if *r == rid => {}
            Some(_) => {
                // 다음 응답이 시작됐다 — 이 말에 바로 단 글 모으기는 끝. 요청은 닫지 않는다: 앞 요청이 끝날 때까지
                // "작업 중"이고, 끝나면 그 최종 답을 받는다(09-28 사용자: "앞 요청에 이어졌다가 아니라 각 요청에 맞는 응답을")
                side.answered = true;
                side.dirty = true;
                continue;
            }
        }
        if side.first_reply_at.is_none() {
            side.first_reply_at = at.clone();
        }
        side.touch(&at);
        if let Some(Value::Array(blocks)) = line.message.as_ref().and_then(|m| m.content.as_ref()) {
            for t in blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                let t = if std::mem::take(&mut side.echo) { text::strip_echo(t) } else { t };
                if t.is_empty() {
                    continue;
                }
                let t = text::redact(t);
                // 바로 단 글은 "지금 하는 일"로 보인다 — 최종 답은 앞 요청이 끝날 때(`settle_side`)
                side.understanding = Some(match side.understanding.take() {
                    Some(prev) => text::clip(&format!("{prev}\n\n{t}"), 4000),
                    None => text::clip(&t, 4000),
                });
                side.step(&at, "text", None, text::clip(&t, 12_000));
            }
        }
        return;
    }
}

/// 작업 중에 보낸 말의 답 = 그 말을 받은 뒤 앞 요청이 낸 최종 글(Claude 는 도구 사이의 짧은 글을 기록에 남기지 않을 때가 있어
/// 바로 단 글만으로는 답이 비기 쉽다 — 09-28 실측). 그 뒤에 쓴 글이 없으면 바로 단 글.
fn settle_side(s: &mut TurnAcc, main: &TurnAcc) {
    let wrote_after = main.steps.iter().any(|x| x.kind == "text" && x.at.as_deref().is_some_and(|a| a > s.prompt_at.as_str()));
    let fin = if wrote_after { main.response.clone() } else { None };
    s.response = fin.or_else(|| s.understanding.clone());
    s.stopped_at = main.stopped_at.clone().or_else(|| main.last_activity_at.clone());
}

fn close_sides(st: &mut FileState, closed: &mut Vec<TurnAcc>) {
    for mut s in st.side.drain(..) {
        s.closed = true;
        s.dirty = true;
        closed.push(s);
    }
}

fn start_turn(st: &mut FileState, line_start: u64, acc: TurnAcc, closed: &mut Vec<TurnAcc>) {
    if let Some(prev) = st.open.as_mut() {
        // 모델이 한 마디도 하기 전에 이어서 친 말(대기열 입력 등) → 같은 요청으로 합친다
        let untouched = prev.api_calls() == 0 && prev.response.is_none() && prev.steps.is_empty();
        if untouched && prev.slash.is_none() && acc.slash.is_none() && prev.origin == "human" && acc.origin == "human" && !acc.prompt_text.is_empty() {
            let add = acc.prompt_text.trim();
            if !add.is_empty() && !prev.prompt_text.contains(add) {
                prev.prompt_text = format!("{}\n\n{}", prev.prompt_text.trim_end(), add);
            }
            prev.dirty = true;
            return;
        }
    }
    if let Some(prev) = st.open.as_ref() {
        for side in st.side.iter_mut() {
            settle_side(side, prev);
        }
    }
    if let Some(mut prev) = st.open.take() {
        remember_subs(&mut st.sub_home, &prev);
        prev.closed = true;
        prev.dirty = true;
        closed.push(prev);
    }
    close_sides(st, closed);
    st.open = Some(acc);
    st.offset = line_start;
}

/// 닫히는 요청의 하위 열쇠(`Agent` 호출 ID · agentId)를 기억한다 — 다음 요청 중에 온 완료 알림·하위가 보낸 말을 띄운 요청에 잇는다
fn remember_subs(home: &mut HashMap<String, (String, usize)>, acc: &TurnAcc) {
    for (i, s) in acc.subs.iter().enumerate() {
        home.insert(s.tool_id.clone(), (acc.uuid.clone(), i));
        if let Some(k) = &s.key {
            home.insert(k.clone(), (acc.uuid.clone(), i));
        }
    }
}

/// 하위 줄이 어디 있나 — 열린 요청 · 이번 읽기에서 닫힌 요청 · 이미 저장한 요청(uuid·순번) · 모름
#[derive(Debug, PartialEq, Eq)]
enum SubLoc {
    Open(usize),
    Closed(usize, usize),
    Saved(String, usize),
    Unknown,
}

fn find_sub(st: &FileState, closed: &[TurnAcc], task_id: Option<&str>, tool_id: Option<&str>) -> SubLoc {
    let hit = |acc: &TurnAcc| -> Option<usize> {
        if let Some(i) = tool_id.and_then(|t| acc.sub_by_tool.get(t)) {
            return Some(*i);
        }
        task_id.and_then(|k| acc.subs.iter().position(|s| s.key.as_deref() == Some(k)))
    };
    if let Some(i) = st.open.as_ref().and_then(hit) {
        return SubLoc::Open(i);
    }
    if let Some((ci, i)) = closed.iter().enumerate().rev().find_map(|(ci, a)| hit(a).map(|i| (ci, i))) {
        return SubLoc::Closed(ci, i);
    }
    for k in [task_id, tool_id].into_iter().flatten() {
        if let Some((u, i)) = st.sub_home.get(k) {
            if let Some(ci) = closed.iter().position(|a| &a.uuid == u) {
                return SubLoc::Closed(ci, *i);
            }
            return SubLoc::Saved(u.clone(), *i);
        }
    }
    SubLoc::Unknown
}

/// 작업 알림 — 하위면 **띄운 요청**의 하위 줄을 끝낸다(요청을 넘어). 알림 단계와 활동은 지금처럼 열린 요청에 붙는다
/// (부모가 그 알림을 받아 이어 쓰는 글이 열린 요청에 붙기 때문 — 후속 정리를 따로 모아 보이는 칸은 아직 없다). 하위 완료로 다시 돈 것은 세어 두고
/// 끝남 알림을 다시 내지 않는다(요청당 한 번)
fn on_task_note(st: &mut FileState, closed: &mut [TurnAcc], at: &Option<String>, raw: &str) {
    let n = crate::subagent::parse_note(raw);
    let loc = find_sub(st, closed, n.task_id.as_deref(), n.tool_use_id.as_deref());
    let agent_like = n.task_id.as_deref().is_some_and(crate::subagent::looks_like_agent_id);
    let is_sub = loc != SubLoc::Unknown || agent_like;
    // 부모가 원래 일을 마친 뒤(쉬는 중 · 다른 하위의 완료 소식으로 후속 정리 중 · 다음 요청으로 넘어간 뒤)에 실패한 하위는 부모의
    // 후속 정리와 따로 바로 알린다(`settle_sub_fails`). 부모가 아직 원래 일을 하는 중이면 끝남 알림 본문의 "실패 k" 로 충분하다.
    // 저장한 요청은 `apply_late_subs` 가 SQL 로 가른다
    if crate::subagent::status_of_note(n.status.as_deref()) == "failed" {
        let home = match loc {
            SubLoc::Open(i) => st.open.as_ref().filter(|a| a.past_own_work()).map(|a| (a.uuid.clone(), i)),
            SubLoc::Closed(ci, i) => Some((closed[ci].uuid.clone(), i)),
            _ => None,
        };
        if let Some((uuid, seq)) = home {
            st.fails.push(SubFail { uuid, seq, at: at.clone() });
        }
    }
    match loc {
        SubLoc::Open(i) => {
            if let Some(acc) = st.open.as_mut() {
                acc.subs[i].apply(at, &n);
                acc.dirty = true;
            }
        }
        SubLoc::Closed(ci, i) => {
            closed[ci].subs[i].apply(at, &n);
            closed[ci].dirty = true;
        }
        SubLoc::Saved(u, i) => st.late.push(LateSub { home: Some((u, i)), task_id: n.task_id.clone(), tool_id: n.tool_use_id.clone(), at: at.clone(), note: n.clone() }),
        SubLoc::Unknown if agent_like => {
            st.late.push(LateSub { home: None, task_id: n.task_id.clone(), tool_id: n.tool_use_id.clone(), at: at.clone(), note: n.clone() })
        }
        SubLoc::Unknown => {}
    }
    if let Some(acc) = st.open.as_mut() {
        if is_sub && acc.quiet_since_stop() {
            acc.followups += 1;
            acc.rerun_by_sub = true;
        }
        acc.task_notes += 1;
        acc.step(at, "task", n.status.clone(), text::safe(&n.summary, 1000));
        acc.touch(at);
    }
}

/// 하위가 부모에게 보낸 말 — 새 요청을 만들지 않고 띄운 요청(메모리에 없으면 열린 요청)의 단계 "하위 에이전트 · 설명 이 보냄"
fn on_sub_message(st: &mut FileState, closed: &mut [TurnAcc], at: &Option<String>, sender: &str, body: &str) {
    let loc = find_sub(st, closed, Some(sender), None);
    let label = |s: Option<&Sub>| crate::subagent::sender_label(s.map(|s| s.description.as_str()), s.map(|s| s.agent_type.as_str()));
    let text = text::safe(body, 2000);
    match loc {
        SubLoc::Closed(ci, i) => {
            let name = label(closed[ci].subs.get(i));
            closed[ci].step(at, "ask", Some(name), text);
        }
        SubLoc::Open(i) => {
            if let Some(acc) = st.open.as_mut() {
                let name = label(acc.subs.get(i));
                acc.step(at, "ask", Some(name), text);
                acc.touch(at);
            }
        }
        _ => {
            if let Some(acc) = st.open.as_mut() {
                acc.step(at, "ask", Some(label(None)), text);
                acc.touch(at);
            }
        }
    }
}

/// Conoti AI 입력창에서 보낸 말이면 머리말을 떼고 출처를 `inbox` 로 남긴다. 앱이 보낸 설문 답의 민감 칸 값은 이 앱에 남기지 않는다
/// (세션 기록에는 그대로 있다 — `prompt::mask_secrets`)
fn inbox_or<'a>(body: &str, origin: &'a str) -> (String, &'a str) {
    match crate::conoti::strip_header(body) {
        Some((rest, o)) => (crate::prompt::mask_secrets(rest), o),
        None => (body.to_string(), origin),
    }
}

fn on_user(st: &mut FileState, line_start: u64, line: &Line, at: Option<String>, closed: &mut Vec<TurnAcc>) {
    if line.is_compact_summary {
        return;
    }
    let Some(msg) = &line.message else { return };
    let content = msg.content.clone().unwrap_or(Value::Null);
    let tool_results: Vec<&Value> = content
        .as_array()
        .map(|a| a.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")).collect())
        .unwrap_or_default();

    if !tool_results.is_empty() {
        let Some(acc) = st.open.as_mut() else { return };
        for tr in tool_results {
            let id = tr.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
            if acc.pending_ask.as_deref() == Some(id) {
                acc.pending_ask = None;
            }
            if let Some(&i) = acc.sub_by_tool.get(id) {
                let body = text::text_of(tr.get("content").unwrap_or(&Value::Null));
                if let Some(k) = line.result_agent_id.as_ref().filter(|_| acc.subs[i].key.is_none()) {
                    acc.subs[i].key = Some(k.clone());
                }
                if body.starts_with("Async agent launched") || body.contains("running in the background") {
                    acc.subs[i].background = true;
                } else {
                    // 포그라운드 하위 — 부모가 결과를 받으면 끝(오류 결과면 실패)
                    let failed = tr.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    acc.subs[i].finish(&at, if failed { "failed" } else { "completed" });
                }
            }
        }
        acc.touch(&at);
        return;
    }

    let raw = text::text_of(&content);
    let kind = line.origin.as_ref().and_then(|o| o.kind.clone());
    let uuid = line
        .uuid
        .clone()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| format!("pos-{line_start}"));
    let when = at.clone().unwrap_or_else(time::now_iso);

    match kind.as_deref() {
        Some("human") => {
            let c = text::clean_prompt(&raw);
            let (body, origin) = inbox_or(&c.text, "human");
            let acc = TurnAcc::new(uuid, when, line, text::redact(&body), c.slash, origin, None);
            start_turn(st, line_start, acc, closed);
        }
        Some("channel") => {
            let (body, origin) = inbox_or(&text::strip_channel_tag(&raw), "channel");
            let acc = TurnAcc::new(uuid, when, line, text::redact(&body), None, origin, None);
            start_turn(st, line_start, acc, closed);
        }
        Some("peer") => {
            let (peer, body) = text::parse_peer(&raw);
            if let Some(sender) = line.origin.as_ref().and_then(|o| o.sender_task_id.as_deref()).filter(|s| !s.is_empty()) {
                // 하위가 부모에게 보낸 말 — 새 요청이 아니다
                on_sub_message(st, closed, &at, sender, &text::redact(&body));
                return;
            }
            let acc = TurnAcc::new(uuid, when, line, text::redact(&body), None, "peer", peer);
            start_turn(st, line_start, acc, closed);
        }
        Some("task-notification") if text::rewake_message(&raw).is_some() => {
            // Conoti AI 대기 훅이 쉬던 세션을 깨워 넣은 말 → 새 요청
            let msg = text::rewake_message(&raw).unwrap_or_default();
            let (body, origin) = inbox_or(&msg, "human");
            let mut acc = TurnAcc::new(uuid, when, line, text::redact(&body), None, origin, None);
            acc.echo = true;
            start_turn(st, line_start, acc, closed);
        }
        Some("task-notification") => {
            on_task_note(st, closed, &at, &raw);
        }
        Some(other) => {
            // auto-continuation 등: 같은 요청의 연장(하위 완료로 다시 돈 것이 아니다 — 끝나면 다시 알린다)
            if let Some(acc) = st.open.as_mut() {
                acc.rerun_by_sub = false;
                let label = if other == "auto-continuation" { "사용량 한도가 풀려 이어서 진행".to_string() } else { text::safe(text::first_line(&raw), 200) };
                acc.step(&at, "continue", Some(other.to_string()), label);
                acc.touch(&at);
            }
        }
        None => {
            // 옛 형식(origin 없음): 사람이 친 줄 vs 중단 표시 vs 메타
            if raw.starts_with("[Request interrupted") {
                if let Some(acc) = st.open.as_mut() {
                    acc.interrupted_at = at.clone().or_else(|| Some(time::now_iso()));
                    acc.step(&at, "interrupt", None, "사용자가 중단함".into());
                    acc.dirty = true;
                }
                return;
            }
            if line.is_meta || raw.trim_start().starts_with("<local-command-stdout>") {
                return;
            }
            if raw.trim_start().starts_with("<channel ") {
                let (body, origin) = inbox_or(&text::strip_channel_tag(&raw), "channel");
                let acc = TurnAcc::new(uuid, when, line, text::redact(&body), None, origin, None);
                start_turn(st, line_start, acc, closed);
                return;
            }
            let c = text::clean_prompt(&raw);
            if c.text.is_empty() && c.slash.is_none() {
                return;
            }
            let (body, origin) = inbox_or(&c.text, "human");
            let acc = TurnAcc::new(uuid, when, line, text::redact(&body), c.slash, origin, None);
            start_turn(st, line_start, acc, closed);
        }
    }
}

fn on_assistant(acc: &mut TurnAcc, line: &Line, at: Option<String>, patch: &mut SessionPatch) {
    let Some(msg) = &line.message else { return };
    if acc.first_reply_at.is_none() {
        acc.first_reply_at = at.clone();
    }
    acc.touch(&at);

    if line.is_api_error {
        acc.errors += 1;
        let body = text::text_of(msg.content.as_ref().unwrap_or(&Value::Null));
        acc.step(&at, "error", None, text::safe(&body, 400));
        return;
    }
    if let Some(m) = msg.model.as_ref().filter(|m| !m.starts_with('<')) {
        *acc.models.entry(m.clone()).or_default() += 1;
        patch.model = Some(m.clone());
    }
    if let Some(api) = claude_api_of(line, msg) {
        patch.note_api(api);
    }
    if let Some(e) = &line.effort {
        *acc.efforts.entry(e.clone()).or_default() += 1;
    }
    if let (Some(rid), Some(u)) = (&line.request_id, &msg.usage) {
        let usage = Usage::from(u);
        match acc.calls.get_mut(rid) {
            Some(old) => old.merge(&usage),
            None => {
                acc.calls.insert(rid.clone(), usage);
                acc.call_order.push(rid.clone());
            }
        }
    }

    let Some(Value::Array(blocks)) = &msg.content else { return };
    for b in blocks {
        match b.get("type").and_then(Value::as_str) {
            Some("text") => {
                let t = b.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if t.is_empty() {
                    continue;
                }
                let t = if std::mem::take(&mut acc.echo) { text::strip_echo(t) } else { t };
                if t.is_empty() {
                    continue;
                }
                let t = text::redact(t);
                if !acc.saw_tool && acc.understanding.is_none() {
                    acc.understanding = Some(text::clip(&t, 4000));
                }
                acc.response = Some(text::clip(&t, 120_000));
                acc.step(&at, "text", None, text::clip(&t, 12_000));
            }
            Some("tool_use") => {
                acc.saw_tool = true;
                let name = b.get("name").and_then(Value::as_str).unwrap_or("?").to_string();
                let input = b.get("input").cloned().unwrap_or(Value::Null);
                let id = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                *acc.tools.entry(name.clone()).or_default() += 1;
                crate::tags::collect_touched(&mut acc.touched, &name, &input);
                if matches!(name.as_str(), "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
                    if let Some(p) = input.get("file_path").or_else(|| input.get("notebook_path")).and_then(Value::as_str) {
                        *acc.files.entry(p.to_string()).or_default() += 1;
                    }
                }
                match name.as_str() {
                    "TodoWrite" => {
                        if let Some(todos) = input.get("todos").and_then(Value::as_array) {
                            acc.plan = todos
                                .iter()
                                .filter_map(|t| {
                                    let text = t.get("content").and_then(Value::as_str)?;
                                    Some(PlanItem {
                                        text: text::safe(text, 500),
                                        status: t.get("status").and_then(Value::as_str).unwrap_or("pending").to_string(),
                                    })
                                })
                                .collect();
                        }
                    }
                    "TaskCreate" => {
                        if let Some(s) = input.get("subject").and_then(Value::as_str) {
                            acc.plan.push(PlanItem { text: text::safe(s, 500), status: "pending".into() });
                        }
                    }
                    "Agent" | "Task" => {
                        acc.sub_by_tool.insert(id.clone(), acc.subs.len());
                        acc.subs.push(Sub {
                            agent_type: input
                                .get("subagent_type")
                                .and_then(Value::as_str)
                                .unwrap_or("general-purpose")
                                .to_string(),
                            description: text::safe(input.get("description").and_then(Value::as_str).unwrap_or(""), 300),
                            background: input.get("run_in_background").and_then(Value::as_bool).unwrap_or(false),
                            started_at: at.clone(),
                            ended_at: None,
                            tool_id: id.clone(),
                            key: None,
                            status: "running",
                            tokens: None,
                            result: None,
                        });
                    }
                    "AskUserQuestion" => acc.pending_ask = Some(id.clone()),
                    _ => {}
                }
                let summary = text::tool_summary(&name, &input, acc.cwd.as_deref());
                acc.step(&at, "tool", Some(name), summary);
            }
            _ => {}
        }
    }
}

fn on_system(acc: &mut TurnAcc, line: &Line, at: Option<String>) {
    match line.subtype.as_deref() {
        Some("turn_duration") => {
            acc.active_ms = acc.active_ms.saturating_add(line.duration_ms.unwrap_or(0).clamp(0, 7 * 86_400_000));
            acc.pending_bg = line.pending_bg.unwrap_or(0).max(0);
            acc.stopped_at = at;
            acc.dirty = true;
        }
        Some("away_summary") => {
            if let Some(Value::String(s)) = &line.content {
                let s = text::redact(s.trim());
                acc.summary = Some(s.clone());
                acc.step(&at, "summary", None, s);
            }
        }
        Some("compact_boundary") => acc.step(&at, "compact", None, "대화가 길어 앞부분을 압축함".into()),
        Some("api_error") => {
            acc.errors += 1;
            acc.step(&at, "error", None, "API 오류".into());
        }
        _ => {}
    }
}

// ── 잡동사니 ─────────────────────────────────────────────────────────────────

/// 앱에서 보낸 말이 답 없이 끝났을 때의 알림 글 — "답을 받지 못했습니다 — <보낸 말 첫 줄>"(폰 답 머리말·첨부 목록·답장 줄은 뗀다)
fn no_answer_text(prompt: &str) -> String {
    let p = crate::voice::split_shape(&crate::attach::split_block(prompt).0);
    let p = crate::doc::phone_reply(Some(&p)).map(|x| x.1).unwrap_or(p);
    let line = text::first_line(text::split_quote(&p).1.trim()).to_string();
    text::clip(&format!("답을 받지 못했습니다 — {line}"), 140)
}

/// 앞 실행이 DB 에 남긴 Claude 세션의 "실행 중" 표시를 메모리 지도에 올린다 — 첫 틱의 등록부 대조(`refresh_registry`)가 지금 등록부에 없는
/// 세션을 지운다. 지도가 빈 채 시작하면 앱이 꺼져 있던 동안 끝난 세션이 "실행 중"으로 남았다(유령 — 세션 정리 설계 §1-2 의 4).
/// Codex 는 시작할 때 따로 지운다(잠금 파일로 다시 정한다)
fn live_from_db(conn: &Connection) -> HashMap<String, Live> {
    let mut out = HashMap::new();
    let Ok(mut st) = conn.prepare("SELECT id, live_status, live_pid FROM session WHERE COALESCE(agent, '') <> 'codex' AND live_status IS NOT NULL") else {
        return out;
    };
    let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<i64>>(2)?))) else {
        return out;
    };
    for (id, status, pid) in rows.flatten() {
        out.insert(id, Live { alive: true, status, pid, ..Default::default() });
    }
    out
}

/// 훅이 쓰다 만 임시 파일(.tmp)이 한 시간 넘게, 앱이 안 읽어 간 훅 파일(.json — 요청 글 앞부분이 들어 있다)이 2주 넘게 남아 있으면 지운다.
fn clean_stale_spool() {
    let Ok(rd) = std::fs::read_dir(paths::spool_dir()) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let limit = match p.extension().and_then(|x| x.to_str()) {
            Some("tmp") => 3600,
            Some("json") => 14 * 24 * 3600,
            _ => continue,
        };
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .map(|d| d.as_secs() > limit)
            .unwrap_or(false);
        if old {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// sessions/ 아래 rollout-*.jsonl (연/월/일 폴더 — 깊이 4까지)
pub(crate) fn walk_rollouts(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, u64, i64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if depth < 4 {
                walk_rollouts(&p, depth + 1, out);
            }
            continue;
        }
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let mtime = md.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
        out.push((p, md.len(), mtime));
    }
}

/// Codex 기록 첫 줄(session_meta)의 payload — 첫 줄은 지시문이 들어 있어 크다(8MB 까지만 본다)
/// 기록을 처음부터 다시 읽게 되돌린다(1회성 판정을 미룰 때 · 세션으로 바꿀 때)
fn shot_reset(st: &mut FileState) {
    st.read_pos = 0;
    st.offset = 0;
    st.open = None;
    st.side.clear();
    if st.cx.is_some() {
        st.cx = Some(cx::CxState::default());
    }
    st.first_entry = None;
    st.entry_other = false;
}

/// 숨긴 1회성 기록에 요청이 둘 이상 붙었거나(이어 간 대화 — `codex exec resume`·`claude -p --resume`·터미널에서 다시 연 경우)
/// 대화형 진입점 줄이 붙었다(`claude --resume` 으로 연 대화) — 세션으로 바꾸고 다음 훑기에서 처음부터 다시 읽게 한다.
/// 숨긴 동안 이미 알린 요청은 다시 알리지 않는다(`quiet`). 바꿨으면 true
fn shot_promote(st: &mut FileState, closed: &[TurnAcc]) -> bool {
    for a in closed.iter().chain(st.open.iter()) {
        if !a.side && !st.shot_turns.contains(&a.uuid) {
            st.shot_turns.push(a.uuid.clone());
        }
    }
    if st.shot_turns.len() < 2 && !st.entry_other {
        return false;
    }
    st.quiet = std::mem::take(&mut st.shot_done);
    st.shot_turns.clear();
    st.shot = Shot::No;
    shot_reset(st);
    // 크기를 비워 다음 훑기가 이 파일을 다시 읽게 한다
    st.size = 0;
    true
}

/// 방금 쓴 요청이 다시 알리지 않을 요청이면 이번에 붙은 알림 후보를 뗀다(DB 의 notified 는 그대로 — 다음에도 알리지 않는다)
fn quiet_tail(rep: &mut Report, before: usize, quiet: &[String], uuid: &str) {
    if quiet.iter().any(|q| q == uuid) {
        rep.finished.truncate(before);
    }
}

fn codex_meta(path: &Path) -> Option<Value> {
    use std::io::Read;
    let f = File::open(path).ok()?;
    let mut rd = BufReader::new(f).take(8 * 1024 * 1024);
    let mut line = Vec::new();
    rd.read_until(b'\n', &mut line).ok()?;
    let v = serde_json::from_slice::<Value>(&line).ok()?;
    (v.get("type").and_then(Value::as_str) == Some("session_meta")).then(|| v.get("payload").cloned()).flatten()
}

/// 하위 에이전트 스레드인가
fn codex_subagent_file(path: &Path) -> bool {
    let Some(p) = codex_meta(path) else { return false };
    p.get("source").and_then(|s| s.get("subagent")).is_some() || p.get("thread_source").and_then(Value::as_str) == Some("subagent")
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(unix)]
pub fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: 시그널 0 은 보내지 않고 존재만 확인한다.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub fn pid_alive(pid: i64) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid <= 0 {
        return false;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

#[cfg(test)]
#[path = "codex_notify_tests.rs"]
mod codex_notify_tests;

#[cfg(test)]
#[path = "oneshot_ingest_tests.rs"]
mod oneshot_ingest_tests;

#[cfg(test)]
#[path = "ask_cache_ingest_tests.rs"]
mod ask_cache_ingest_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// 앱이 보낸 설문 답(머리말이 있는 말)의 민감 칸 값은 이 앱의 요청 글에 남기지 않는다 — 사람이 터미널에 친 같은 꼴의 글은 그대로
    #[test]
    fn app_sent_survey_answers_are_stored_with_secrets_masked() {
        let qs = [crate::prompt::Question { text: "비밀번호는?".into(), kind: crate::prompt::QKind::Text, options: vec![], required: true, secret: true }];
        let ans = [crate::prompt::Answer { text: Some("hunter2".into()), ..Default::default() }];
        let body = crate::prompt::compose_answer(&qs, &ans);
        let sent = crate::conoti::wrap_desk(&format!("{}\n\n{body}", text::quote_line(3, "response", "비밀번호는?")));
        let (stored, origin) = inbox_or(&sent, "human");
        assert_eq!(origin, "inbox");
        assert!(!stored.contains("hunter2") && stored.contains(crate::prompt::SECRET_MASKED) && stored.starts_with("답장: #3"));
        let (typed, origin) = inbox_or(&body, "human");
        assert_eq!((typed.as_str(), origin), (body.as_str(), "human"), "앱 머리말이 없는 말은 그대로");
    }

    fn run(lines: &[Value]) -> (Vec<TurnAcc>, Option<TurnAcc>) {
        let (closed, st) = run_state(lines);
        (closed, st.open)
    }

    /// 닫힌 요청 + 읽은 뒤의 상태(열린 요청·아직 앞 요청을 따라가는 "작업 중에 보낸 말")
    fn run_state(lines: &[Value]) -> (Vec<TurnAcc>, FileState) {
        let mut st = FileState::fresh("s".into(), 0, 0, false, false);
        st.primed = true;
        let mut closed = Vec::new();
        let mut patch = SessionPatch::default();
        let mut pos = 0u64;
        for l in lines {
            let raw = serde_json::to_vec(l).unwrap();
            feed(&mut st, pos, &raw, &mut closed, &mut patch);
            pos += raw.len() as u64 + 1;
        }
        (closed, st)
    }

    fn human(uuid: &str, at: &str, text: &str) -> Value {
        json!({"type":"user","uuid":uuid,"timestamp":at,"origin":{"kind":"human"},"promptSource":"typed",
               "message":{"role":"user","content":text}})
    }

    fn said(at: &str, text: &str) -> Value {
        json!({"type":"assistant","timestamp":at,"requestId":format!("r-{at}"),
               "message":{"content":[{"type":"text","text":text}],"usage":{"output_tokens":1}}})
    }

    /// 실제 데이터 폴더를 건드리지 않는 수집기(메모리 DB)
    fn ingestor() -> Ingestor {
        let conn = Connection::open_in_memory().unwrap();
        db::migrate(&conn).unwrap();
        ingestor_with(conn)
    }

    /// 시험용 수집기(마이그레이션한 연결) — 파일 DB 를 다른 연결과 나눠 쓰는 시험(`codex_notify_tests`)도 쓴다
    pub(super) fn ingestor_with(conn: Connection) -> Ingestor {
        Ingestor {
            conn,
            installed_at: "2000-01-01T00:00:00.000Z".into(),
            backfill_days: 7,
            files: HashMap::new(),
            live: HashMap::new(),
            tick_no: 0,
            swept_at: None,
            codex_enabled: true,
            codex_since: "2000-01-01T00:00:00.000Z".into(),
            codex_names: HashMap::new(),
            codex_index_mtime: -1,
            codex_live: Some(HashSet::new()),
            codex_written: HashMap::new(),
            last_clear: None,
            empty_grace_ms: 60_000,
            started_at: "2000-01-01T00:00:00.000Z".into(),
            shot_mode: oneshot::DEFAULT,
            shot_mode_claude: oneshot::DEFAULT,
            sub_fails: Vec::new(),
            end_alerts: HashMap::new(),
            ask: Default::default(),
        }
    }

    /// 앞 실행이 남긴 "실행 중"(앱이 꺼져 있던 동안 끝난 세션)은 새 수집기의 첫 등록부 대조가 지운다 — 이름은 남긴다(세션 정리 설계 §1-2 의 4).
    /// 변이 검사: `live_from_db` 가 아무것도 올리지 않으면 빨개진다(`new` 가 이 함수로 지도를 채우는지는 `new_seeds_the_live_map_from_the_db`)
    #[test]
    fn ghost_live_from_a_previous_run_is_cleared_on_the_first_registry_pass() {
        let mut ing = ingestor();
        ing.conn
            .execute("INSERT INTO session (id, live_status, live_pid, live_name) VALUES ('sess-ghost-000001', 'busy', 2147480000, 'alpha')", [])
            .unwrap();
        ing.conn.execute("INSERT INTO session (id) VALUES ('sess-quiet-000001')", []).unwrap();
        ing.live = live_from_db(&ing.conn);
        assert_eq!(ing.live.len(), 1, "실행 중 표시가 있던 Claude 세션만");
        let mut rep = Report::default();
        ing.refresh_registry(&mut rep);
        let st: (Option<String>, Option<i64>, Option<String>) = ing
            .conn
            .query_row("SELECT live_status, live_pid, live_name FROM session WHERE id = 'sess-ghost-000001'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!(st, (None, None, Some("alpha".into())));
        assert!(rep.changed.contains("sess-ghost-000001"));
        assert!(!rep.changed.contains("sess-quiet-000001"));
    }

    /// 수집기를 새로 만들 때 DB 의 실행 중 표시로 지도를 채운다(소스 대조 — `new` 는 데이터 폴더를 건드려 시험에서 직접 부르지 않는다)
    #[test]
    fn new_seeds_the_live_map_from_the_db() {
        let src = include_str!("ingest.rs");
        let body = &src[src.find("pub fn new(conn: Connection) -> Ingestor {").unwrap()..src.find("pub fn tick(&mut self) -> Report {").unwrap()];
        assert!(body.contains("let live = live_from_db(&conn);") && body.contains("            live,\n"), "Ingestor::new 가 live_from_db 로 시작해야 한다");
    }

    /// 앱이 모델을 부르려고 띄운 세션(작업 폴더 `llm-scratch`)은 사용자 세션으로 모이지 않는다 — 되먹임(가짜 세션·태그·이력 검색 대상) 방지
    #[test]
    fn internal_model_call_transcripts_are_not_collected() {
        let scratch = paths::llm_scratch_dir().join("x");
        let dir = std::env::temp_dir().join(format!("aiinbox-internal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut lines = Vec::new();
        for (sid, cwd) in [("internal-sess-1", scratch.to_string_lossy().to_string()), ("normal-sess-1", "/w/proj".to_string())] {
            let mut u = human("u1", "2026-09-30T01:00:00.000Z", "발췌 질문");
            u["cwd"] = json!(cwd);
            u["sessionId"] = json!(sid);
            let mut a = said("2026-09-30T01:00:05.000Z", "답");
            a["cwd"] = json!(cwd);
            let f = dir.join(format!("{sid}.jsonl"));
            std::fs::write(&f, format!("{}\n{}\n", u, a)).unwrap();
            lines.push((sid, f));
        }
        let mut ing = ingestor();
        let mut rep = Report::default();
        for (sid, f) in &lines {
            let md = std::fs::metadata(f).unwrap();
            ing.files.insert(f.clone(), FileState::fresh(sid.to_string(), 0, 0, false, false));
            ing.process_file(f, md.len(), 0, &mut rep);
        }
        let n = |sid: &str| ing.conn.query_row("SELECT COUNT(*) FROM turn WHERE session_id = ?1", [sid], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(n("internal-sess-1"), 0, "내부 호출 세션의 요청은 모으지 않는다");
        assert_eq!(ing.conn.query_row("SELECT COUNT(*) FROM session WHERE id = 'internal-sess-1'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(n("normal-sess-1"), 1, "보통 세션은 그대로");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// /clear 훅 쌍(SessionEnd reason=clear → SessionStart source=clear)이 옛 세션을 "끝난 대화"로 표시하고 후속 세션을 잇는다
    #[test]
    fn clear_hooks_mark_the_old_session_and_link_the_successor() {
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id, last_at) VALUES ('old-session-1', '2026-09-01T00:00:00.000Z')", []).unwrap();
        ing.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status) VALUES ('old-session-1', 'u1', 1, '2026-09-01T00:00:00.000Z', 'done')",
                [],
            )
            .unwrap();
        let mut rep = Report::default();
        let ms = 1_790_000_000_000i64;
        ing.apply_hook(&json!({"hook_event_name":"SessionEnd","session_id":"old-session-1","reason":"clear","received_at_ms":ms}), &mut rep);
        ing.apply_hook(&json!({"hook_event_name":"SessionStart","session_id":"new-session-1","source":"clear","received_at_ms":ms + 50}), &mut rep);
        let (cleared, state, to): (Option<String>, Option<String>, Option<String>) = ing
            .conn
            .query_row("SELECT cleared_at, clear_state, cleared_to FROM session WHERE id = 'old-session-1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert!(cleared.is_some());
        assert_eq!(state.as_deref(), Some("purge"), "기본은 삭제 예약");
        assert_eq!(to.as_deref(), Some("new-session-1"));
        assert_eq!(rep.cleared, vec!["old-session-1".to_string()]);
        // 새 세션은 끝난 대화가 아니다
        let n: i64 = ing.conn.query_row("SELECT COUNT(*) FROM session WHERE id = 'new-session-1' AND cleared_at IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // clear 가 아닌 종료(prompt_input_exit)는 표시하지 않는다
        ing.conn.execute("INSERT INTO session (id) VALUES ('exit-session-1')", []).unwrap();
        ing.apply_hook(&json!({"hook_event_name":"SessionEnd","session_id":"exit-session-1","reason":"prompt_input_exit","received_at_ms":ms}), &mut rep);
        let n: i64 = ing.conn.query_row("SELECT COUNT(*) FROM session WHERE id = 'exit-session-1' AND cleared_at IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // 화면 목록: 끝난 대화 정보가 실려 나가고, 이력으로 보관하면 전체에서 빠져 이력 탭에만 나온다(폰 목록엔 남는다)
        let all = crate::api::list_sessions_for(&ing.conn, "all", "", false).unwrap();
        let hit = all.iter().find(|s| serde_json::to_value(s).unwrap()["id"] == "old-session-1").unwrap();
        assert_eq!(serde_json::to_value(hit).unwrap()["ended"]["state"], "purge");
        crate::lifecycle::decide(&ing.conn, &["old-session-1".to_string()], "keep").unwrap();
        assert!(crate::api::list_sessions_for(&ing.conn, "all", "", false).unwrap().is_empty());
        assert_eq!(crate::api::list_sessions_for(&ing.conn, "history", "", false).unwrap().len(), 1);
        assert_eq!(crate::api::list_sessions_on(&ing.conn, "all", "").unwrap().len(), 1, "폰 목록엔 이력 보관 세션도 남는다");
        let c = crate::api::counts_of(&ing.conn);
        assert_eq!((c.kept, c.undecided), (1, 0));
    }

    /// 실제 ~/.codex 기록을 메모리 DB 로 읽어 요약만 찍는다(내용은 찍지 않는다).
    /// `cargo test codex_real_ingest -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn codex_real_ingest() {
        let mut ing = ingestor();
        ing.backfill_days = std::env::var("DAYS").ok().and_then(|d| d.parse().ok()).unwrap_or(7);
        for _ in 0..50 {
            let mut rep = Report::default();
            ing.refresh_codex_live();
            ing.scan_codex(&mut rep);
            ing.refresh_codex(&mut rep);
            if !rep.working {
                break;
            }
        }
        let q = |sql: &str| ing.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        println!(
            "codex sessions={} turns={} visible={} running={} unread={} with_title={} live={:?}",
            q("SELECT COUNT(*) FROM session WHERE agent = 'codex'"),
            q("SELECT COUNT(*) FROM turn"),
            q("SELECT COUNT(*) FROM turn WHERE hidden = 0"),
            q("SELECT COUNT(*) FROM turn WHERE status IN ('running','waiting','background')"),
            q("SELECT COUNT(*) FROM turn WHERE hidden = 0 AND read_at IS NULL AND status IN ('done','interrupted','stopped')"),
            q("SELECT COUNT(*) FROM session WHERE agent = 'codex' AND title IS NOT NULL"),
            ing.codex_live.as_ref().map(|l| l.len()),
        );
        let mut st = ing
            .conn
            .prepare(
                "SELECT s.id, s.cc_version, s.model, s.live_status, COUNT(t.id), SUM(t.tool_calls), SUM(t.api_calls), SUM(t.output_tokens),
                        GROUP_CONCAT(t.status), SUM(LENGTH(t.prompt_text) > 0), SUM(t.response_text IS NOT NULL)
                   FROM session s LEFT JOIN turn t ON t.session_id = s.id WHERE s.agent = 'codex' GROUP BY s.id ORDER BY s.last_at",
            )
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok(format!(
                    "{:.8} v{:?} {:?} live={:?} turns={} tools={:?} calls={:?} out={:?} prompts={:?} replies={:?} [{}]",
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<i64>>(9)?,
                    r.get::<_, Option<i64>>(10)?,
                    r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                ))
            })
            .unwrap();
        for r in rows.flatten() {
            println!("  {r}");
        }
    }

    fn at(offset_min: i64) -> String {
        (chrono::Utc::now() + chrono::Duration::minutes(offset_min)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn turns_of(ing: &Ingestor) -> i64 {
        ing.conn.query_row("SELECT COUNT(*) FROM turn WHERE session_id = 's'", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn deleted_requests_stay_deleted_but_new_activity_comes_in() {
        let ing = ingestor();
        let mut rep = Report::default();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let (mut old, _) = run(&[human("u1", &at(-30), "하나"), said(&at(-29), "끝"), human("u2", &at(-20), "둘")]);
        assert!(ing.flush_turn("s", &mut old[0], &mut rep).is_some());
        assert_eq!(turns_of(&ing), 1);

        let out = crate::archive::delete_sessions(&ing.conn, &["s".into()]).unwrap();
        assert_eq!(out.deleted, vec!["s".to_string()]);
        assert_eq!(turns_of(&ing), 0);
        // 원본을 다시 읽어도 쓰지 않는다 — 상태는 돌려준다(None 이면 틱마다 다시 쓰려 한다) · 바뀜도 만들지 않는다
        ing.conn.execute("INSERT OR IGNORE INTO session (id) VALUES ('s')", []).unwrap();
        let mut rep = Report::default();
        assert!(ing.flush_turn("s", &mut old[0], &mut rep).is_some());
        assert_eq!(turns_of(&ing), 0);
        assert!(rep.changed.is_empty());
        // 이어서 실행해 생긴 복사본 세션에 같은 요청이 있어도 되살리지 않는다
        ing.conn.execute("INSERT INTO session (id) VALUES ('copy')", []).unwrap();
        ing.flush_turn("copy", &mut old[0], &mut rep);
        let copied: i64 = ing.conn.query_row("SELECT COUNT(*) FROM turn WHERE session_id = 'copy'", [], |r| r.get(0)).unwrap();
        assert_eq!(copied, 0);

        // 지운 뒤에 새 요청은 들어온다(수집 전에 친 요청도 — 시각이 아니라 ID 로 가린다)
        let (mut new, _) = run(&[human("u3", &at(-25), "셋"), said(&at(-24), "완료"), human("u4", &at(3), "넷")]);
        assert!(ing.flush_turn("s", &mut new[0], &mut rep).is_some());
        assert_eq!(turns_of(&ing), 1);
        // 지운 요청에 새 활동(백그라운드 작업 완료)이 붙으면 다시 받는다
        let (mut cont, _) = run(&[
            human("u1", &at(-30), "하나"),
            said(&at(-29), "끝"),
            json!({"type":"user","timestamp":at(1),"origin":{"kind":"task-notification"},
                   "message":{"role":"user","content":"<task-notification><status>completed</status><summary>셸 끝</summary></task-notification>"}}),
            said(&at(2), "백그라운드 결과"),
            human("u5", &at(4), "다섯"),
        ]);
        assert!(ing.flush_turn("s", &mut cont[0], &mut rep).is_some());
        assert_eq!(turns_of(&ing), 2);
    }

    #[test]
    fn hook_tags_attach_when_the_request_is_read_and_history_is_never_backfilled() {
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let alpha = crate::tags::create_tag(&ing.conn, "알파", "", false).unwrap();
        crate::tags::add_rule(&ing.conn, alpha, "keyword", "알파", "user").unwrap();
        // 옛 요청(훅 기록 없음)과 지금 요청(훅이 먼저 도착) — 같은 낱말이 있어도 옛 요청은 미분류로 남는다
        let (mut closed, _) = run(&[
            human("u0", &at(-4000), "알파 옛 요청"),
            said(&at(-3999), "끝"),
            human("u1", &at(0), "알파 화면 고쳐줘"),
            said(&at(1), "고쳤습니다"),
            human("u2", &at(5), "다음 요청"),
        ]);
        let mut rep = Report::default();
        let entry = crate::hook::spool_entry(
            &json!({"hook_event_name":"UserPromptSubmit","session_id":"s","cwd":"/nowhere","prompt":"알파 화면 고쳐줘"}),
            chrono::Utc::now().timestamp_millis() as u64,
        )
        .unwrap();
        ing.apply_hook(&entry, &mut rep);
        assert!(rep.tags_changed);
        for acc in closed.iter_mut() {
            ing.flush_turn("s", acc, &mut rep);
        }
        let tagged = |uuid: &str| -> Vec<(i64, String, Option<String>)> {
            ing.conn
                .prepare("SELECT x.tag_id, x.state, x.src FROM turn_tag x JOIN turn t ON t.id = x.turn_id WHERE t.prompt_uuid = ?1")
                .unwrap()
                .query_map(params![uuid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .flatten()
                .collect()
        };
        assert!(tagged("u0").is_empty(), "훅이 없던 옛 요청은 백필로 분류하지 않는다");
        assert_eq!(tagged("u1"), vec![(alpha, "auto".into(), Some("hook".into()))]);
        // 다시 읽기(PARSER_VERSION 재파싱·틱마다의 재기록)에도 중복이 없고 옛 요청은 여전히 미분류
        for acc in closed.iter_mut() {
            ing.flush_turn("s", acc, &mut rep);
        }
        assert_eq!(tagged("u1").len(), 1);
        assert!(tagged("u0").is_empty());
        // Ingestor::new 가 파서 버전이 달라 다시 읽게 해도 태그를 붙이지 않는다
        ing.conn.execute("DELETE FROM source_file", []).unwrap();
        assert_eq!(ing.conn.query_row("SELECT COUNT(*) FROM turn_tag", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    #[test]
    fn folder_tags_follow_the_paths_a_request_touched_not_the_session_folder() {
        // 0.10.1 A안: 작업 폴더(git 최상위)의 프로젝트 태그는 그 요청이 실제로 그 폴더 경로를 다뤘을 때만 — 수집기가 다룬 경로를 확정한 뒤 붙인다
        let mut ing = ingestor();
        let base = std::env::temp_dir().join(format!("aiinbox-ingest-folder-{}", std::process::id()));
        let repo = base.join("kappa");
        let other = base.join("lambda");
        for r in [&repo, &other] {
            std::fs::create_dir_all(r.join(".git")).unwrap();
        }
        let cwd = repo.to_string_lossy().into_owned();
        ing.conn.execute("INSERT INTO session (id, project_dir) VALUES ('s', ?1)", params![cwd]).unwrap();
        let tool = |at: &str, id: &str, name: &str, input: Value| {
            json!({"type":"assistant","timestamp":at,"requestId":format!("r-{id}"),
                   "message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}],"usage":{"output_tokens":1}}})
        };
        let (texts, now) = (
            ["오늘 서울 날씨가 어떤지 우산을 챙겨야 하는지 알려 줘", "옆 저장소의 설정 파일을 열어서 무슨 값이 있는지 읽어 줘", "이 저장소의 로그인 화면이 어색하니 코드를 고쳐서 손봐 줘"],
            chrono::Utc::now().timestamp_millis(),
        );
        let mut rep = Report::default();
        for (i, t) in texts.iter().enumerate() {
            let entry = crate::hook::spool_entry(
                &json!({"hook_event_name":"UserPromptSubmit","session_id":"s","cwd":cwd,"prompt":t}),
                (now + i as i64 * 10 * 60_000) as u64,
            )
            .unwrap();
            ing.apply_hook(&entry, &mut rep);
        }
        let (mut closed, _) = run(&[
            human("u1", &at(0), texts[0]),
            said(&at(1), "맑아요"),
            human("u2", &at(10), texts[1]),
            tool(&at(11), "t1", "Read", json!({ "file_path": other.join("conf.toml").to_string_lossy() })),
            said(&at(12), "읽었습니다"),
            human("u3", &at(20), texts[2]),
            tool(&at(21), "t2", "Edit", json!({ "file_path": repo.join("src/login.rs").to_string_lossy() })),
            said(&at(22), "고쳤습니다"),
            human("u4", &at(30), "다음"),
        ]);
        for acc in closed.iter_mut() {
            ing.flush_turn("s", acc, &mut rep);
        }
        let names = |uuid: &str| -> Vec<String> {
            ing.conn
                .prepare("SELECT g.name FROM turn_tag x JOIN tag g ON g.id = x.tag_id JOIN turn t ON t.id = x.turn_id WHERE t.prompt_uuid = ?1 AND x.state = 'auto'")
                .unwrap()
                .query_map(params![uuid], |r| r.get(0))
                .unwrap()
                .flatten()
                .collect()
        };
        assert!(names("u1").is_empty(), "경로를 안 다룬 요청은 미분류");
        assert!(names("u2").is_empty(), "다른 저장소만 다룬 요청엔 작업 폴더 태그가 안 붙는다");
        assert_eq!(names("u3"), vec!["kappa".to_string()]);
        // 다시 써도(틱마다·재수집) 중복 없음
        for acc in closed.iter_mut() {
            ing.flush_turn("s", acc, &mut rep);
        }
        assert_eq!(ing.conn.query_row("SELECT COUNT(*) FROM turn_tag", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn deleted_open_request_does_not_churn_every_tick() {
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let (_, open) = run(&[
            human("u1", &at(-5), "하나"),
            said(&at(-4), "끝"),
            json!({"type":"system","subtype":"turn_duration","timestamp":at(-3),"durationMs":1000,"pendingBackgroundAgentCount":0}),
        ]);
        let mut acc = open.unwrap();
        ing.flush_turn("s", &mut acc, &mut Report::default());
        assert_eq!(crate::archive::delete_sessions(&ing.conn, &["s".into()]).unwrap().deleted.len(), 1);
        acc.dirty = true;
        let mut st = FileState::fresh("s".into(), 0, 0, false, false);
        st.primed = true;
        st.open = Some(acc);
        ing.files.insert(PathBuf::from("/nowhere/s.jsonl"), st);
        let mut first = Report::default();
        ing.recheck_open(&mut first);
        let mut second = Report::default();
        ing.recheck_open(&mut second);
        assert!(second.changed.is_empty(), "지운 요청이 틱마다 '바뀜'을 만들면 안 된다");
        assert_eq!(turns_of(&ing), 0);
    }

    #[test]
    fn pos_ids_are_matched_only_within_their_session() {
        let ing = ingestor();
        let mut rep = Report::default();
        for sid in ["a", "b"] {
            ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
        }
        let mut acc = run(&[human("u1", &at(-5), "x"), said(&at(-4), "y"), human("u2", &at(-3), "z")]).0.remove(0);
        acc.uuid = "pos-100".into();
        ing.flush_turn("a", &mut acc, &mut rep);
        crate::archive::delete_sessions(&ing.conn, &["a".into()]).unwrap();
        // 다른 세션의 같은 줄 위치 ID 는 다른 요청이다
        ing.flush_turn("b", &mut acc, &mut rep);
        let n: i64 = ing.conn.query_row("SELECT COUNT(*) FROM turn WHERE session_id = 'b'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn archived_session_comes_back_on_activity_after_archiving() {
        let ing = ingestor();
        let mut rep = Report::default();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let (mut first, _) = run(&[human("u1", &at(-300), "하나"), said(&at(-299), "끝"), human("u2", &at(-298), "둘")]);
        ing.flush_turn("s", &mut first[0], &mut rep);
        crate::archive::set_archived(&ing.conn, &["s".into()], true).unwrap();
        // 보관 시각을 두 시간 전으로 — 앱이 꺼져 있던 동안 온 결과를 흉내 낸다
        ing.conn.execute("UPDATE session SET archived_at = ?1 WHERE id = 's'", params![at(-120)]).unwrap();
        let hidden = |ing: &Ingestor| -> i64 { ing.conn.query_row("SELECT hidden FROM session WHERE id = 's'", [], |r| r.get(0)).unwrap() };

        // 이미 있던 요청을 다시 써도(재수집) 보관은 그대로
        ing.flush_turn("s", &mut first[0], &mut rep);
        assert_eq!(hidden(&ing), 1);
        // 보관 전에 친 요청이 늦게 들어와도 그대로
        let (mut late, _) = run(&[human("u3", &at(-200), "셋"), said(&at(-199), "끝"), human("u4", &at(-198), "넷")]);
        ing.flush_turn("s", &mut late[0], &mut rep);
        assert_eq!(hidden(&ing), 1);
        // 보관한 뒤에 온 요청(한 시간 전 — "최근" 창 밖)은 목록으로 되돌린다
        let (mut next, _) = run(&[human("u5", &at(-60), "다섯"), said(&at(-59), "완료"), human("u6", &at(-58), "여섯")]);
        ing.flush_turn("s", &mut next[0], &mut rep);
        assert_eq!(hidden(&ing), 0);
        let since: Option<String> = ing.conn.query_row("SELECT archived_at FROM session WHERE id = 's'", [], |r| r.get(0)).unwrap();
        assert!(since.is_none());
    }

    #[test]
    fn tool_targets_become_tag_signals_and_survive_recollection() {
        let ing = ingestor();
        let mut rep = Report::default();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let tool = |at: &str, id: &str, name: &str, input: Value| {
            json!({"type":"assistant","timestamp":at,"requestId":format!("r-{id}"),
                   "message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}],"usage":{"output_tokens":1}}})
        };
        let (mut closed, _) = run(&[
            human("u1", &at(-30), "알파 화면 고쳐줘"),
            tool(&at(-29), "t1", "Read", json!({"file_path": "/w/alpha/lib/main.dart"})),
            tool(&at(-28), "t2", "Bash", json!({"command": "cd /w/alpha && ls /usr/bin /tmp/x /w/beta/notes.md"})),
            tool(&at(-27), "t3", "Grep", json!({"pattern": "x", "path": "/w/alpha/lib"})),
            said(&at(-26), "끝"),
            human("u2", &at(-20), "다음"),
        ]);
        let acc = &mut closed[0];
        assert!(acc.touched.contains("/w/alpha/lib/main.dart"));
        assert!(acc.touched.contains("/w/alpha"), "cd 뒤 경로");
        assert!(acc.touched.contains("/w/beta/notes.md"));
        assert!(!acc.touched.iter().any(|p| p.starts_with("/usr") || p.starts_with("/tmp")), "시스템 경로는 신호가 아니다");
        ing.flush_turn("s", acc, &mut rep);
        let tid: i64 = ing.conn.query_row("SELECT id FROM turn WHERE session_id = 's'", [], |r| r.get(0)).unwrap();
        let saved: String = ing.conn.query_row("SELECT paths FROM turn_touch WHERE turn_id = ?1", [tid], |r| r.get(0)).unwrap();
        assert!(saved.contains("/w/alpha/lib/main.dart"));
        // 사용자가 붙인 태그는 같은 요청을 다시 써도(재수집) 남는다 — 요청 ID 가 그대로라서
        ing.conn.execute("INSERT INTO tag (name, created_at) VALUES ('수동', 't')", []).unwrap();
        ing.conn.execute("INSERT INTO turn_tag (turn_id, tag_id, state, at) VALUES (?1, 1, 'manual', 't')", [tid]).unwrap();
        ing.flush_turn("s", acc, &mut rep);
        let (again, n): (i64, i64) = ing
            .conn
            .query_row("SELECT id, (SELECT COUNT(*) FROM turn_tag WHERE turn_id = turn.id AND state = 'manual') FROM turn WHERE session_id = 's'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((again, n), (tid, 1));
    }

    #[test]
    fn task_notification_extends_turn() {
        let (closed, open) = run(&[
            human("u1", "2026-09-23T01:00:00.000Z", "조사해줘"),
            json!({"type":"assistant","timestamp":"2026-09-23T01:00:05.000Z","requestId":"r1",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"조사를 시작합니다"}],
                   "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100}}}),
            json!({"type":"assistant","timestamp":"2026-09-23T01:00:06.000Z","requestId":"r1",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Agent",
                   "input":{"description":"깃허브 조사","subagent_type":"research","run_in_background":true}}],
                   "usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":100}}}),
            json!({"type":"system","subtype":"turn_duration","timestamp":"2026-09-23T01:00:07.000Z","durationMs":7000,"pendingBackgroundAgentCount":1}),
            json!({"type":"user","timestamp":"2026-09-23T01:05:00.000Z","origin":{"kind":"task-notification"},
                   "message":{"role":"user","content":"<task-notification><tool-use-id>t1</tool-use-id><status>completed</status><summary>Agent \"깃허브 조사\" finished</summary></task-notification>"}}),
            json!({"type":"assistant","timestamp":"2026-09-23T01:05:10.000Z","requestId":"r2",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"결과입니다. 진행할까요?"}],
                   "usage":{"input_tokens":3,"output_tokens":50,"cache_read_input_tokens":300}}}),
            json!({"type":"system","subtype":"turn_duration","timestamp":"2026-09-23T01:05:11.000Z","durationMs":11000,"pendingBackgroundAgentCount":0}),
        ]);
        assert!(closed.is_empty());
        let acc = open.unwrap();
        assert_eq!(acc.api_calls(), 2);
        assert_eq!(acc.totals().output, 70); // r1 은 최댓값 20, r2 50
        assert_eq!(acc.context_tokens(), 303);
        assert_eq!(acc.response.as_deref(), Some("결과입니다. 진행할까요?"));
        assert_eq!(acc.understanding.as_deref(), Some("조사를 시작합니다"));
        assert_eq!(acc.subs.len(), 1);
        assert!(acc.subs[0].ended_at.is_some());
        assert_eq!(acc.task_notes, 1);
        assert_eq!(acc.active_ms, 18000);
        assert_eq!(acc.pending_bg, 0);
        assert!(acc.quiet_since_stop());
    }

    // ── 하위 에이전트 묶음 v0(subagent.rs) — 필드 구조만 흉내 낸 합성 줄(실제 기록 내용 없음) ──

    const AGENT_A: &str = "a0b1c2d3e4f5a6b7c";
    const AGENT_B: &str = "b1c2d3e4f5a6b7c8d";

    fn spawn(at: &str, tool: &str, desc: &str) -> Value {
        json!({"type":"assistant","timestamp":at,"requestId":format!("r-{tool}"),
               "message":{"content":[{"type":"tool_use","id":tool,"name":"Agent",
               "input":{"description":desc,"subagent_type":"research","run_in_background":true}}],"usage":{"output_tokens":1}}})
    }
    fn launched(at: &str, tool: &str, agent: &str) -> Value {
        json!({"type":"user","timestamp":at,"toolUseResult":{"status":"async_launched","agentId":agent,"isAsync":true},
               "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":tool,"content":"Async agent launched successfully."}]}})
    }
    fn stop_line(at: &str, pending: i64) -> Value {
        json!({"type":"system","subtype":"turn_duration","timestamp":at,"durationMs":1000,"pendingBackgroundAgentCount":pending})
    }
    fn note(at: &str, task: &str, tool: &str, status: &str) -> Value {
        json!({"type":"user","timestamp":at,"origin":{"kind":"task-notification"},
               "message":{"role":"user","content":format!("<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{tool}</tool-use-id>\n<status>{status}</status>\n<summary>Agent finished</summary>\n<usage><subagent_tokens>1200</subagent_tokens></usage>\n</task-notification>")}})
    }

    /// 하위가 부모에게 보낸 말(peer + senderTaskId)은 새 요청이 아니라 띄운 요청의 단계 — 다른 세션의 말(senderTaskId 없음)은 그대로 새 요청
    #[test]
    fn subagent_message_is_a_step_not_a_turn() {
        let (closed, st) = run_state(&[
            human("u1", "2026-09-23T01:00:00.000Z", "조사"),
            spawn("2026-09-23T01:00:01.000Z", "t1", "깃허브 조사"),
            launched("2026-09-23T01:00:02.000Z", "t1", AGENT_A),
            stop_line("2026-09-23T01:00:03.000Z", 1),
            json!({"type":"user","uuid":"p1","timestamp":"2026-09-23T01:01:00.000Z","origin":{"kind":"peer","senderTaskId":AGENT_A},
                   "message":{"role":"user","content":"중간 보고입니다"}}),
        ]);
        assert!(closed.is_empty(), "하위가 보낸 말로 요청이 닫히지 않는다");
        let acc = st.open.unwrap();
        assert_eq!(acc.uuid, "u1");
        assert_eq!(acc.subs[0].key.as_deref(), Some(AGENT_A), "도구 결과의 agentId 를 열쇠로");
        let s = acc.steps.iter().find(|s| s.kind == "ask").expect("단계로 붙는다");
        assert_eq!(s.name.as_deref(), Some("하위 에이전트 · 깃허브 조사"));
        assert_eq!(s.text, "중간 보고입니다");
        // 대기열 줄(queued_command)로 온 같은 말도
        let (closed, st) = run_state(&[
            human("u1", "2026-09-23T01:00:00.000Z", "조사"),
            spawn("2026-09-23T01:00:01.000Z", "t1", "깃허브 조사"),
            launched("2026-09-23T01:00:02.000Z", "t1", AGENT_A),
            json!({"type":"attachment","timestamp":"2026-09-23T01:00:30.000Z","attachment":{"type":"queued_command","commandMode":"prompt",
                   "origin":{"kind":"peer","senderTaskId":AGENT_A},"prompt":"대기열로 온 보고"}}),
        ]);
        assert!(closed.is_empty());
        assert!(st.open.unwrap().steps.iter().any(|s| s.kind == "ask" && s.name.as_deref() == Some("하위 에이전트 · 깃허브 조사")));
        // 다른 세션이 보낸 말은 지금처럼 새 요청
        let (closed, open) = run(&[
            human("u1", "2026-09-23T01:00:00.000Z", "조사"),
            json!({"type":"user","uuid":"p2","timestamp":"2026-09-23T01:01:00.000Z","origin":{"kind":"peer"},
                   "message":{"role":"user","content":"<cross-session-message from=\"uds:/tmp/x.sock\" from-name=\"dev-02\">알림</cross-session-message>"}}),
        ]);
        assert_eq!(closed.len(), 1);
        assert_eq!(open.unwrap().peer_name.as_deref(), Some("dev-02"));
    }

    /// 다음 요청 중에 온 완료 알림은 **띄운 요청**의 하위 줄을 끝낸다(메모리의 닫힌 요청) · tool-use-id 가 어긋나도(이어 받은 하위) task-id 로 ·
    /// 셸 작업 알림(짧은 ID)은 하위가 되지 않는다 · 알림 단계는 열린 요청에 남는다
    #[test]
    fn late_notification_finishes_the_spawning_turn() {
        let (closed, st) = run_state(&[
            human("u1", "2026-09-23T01:00:00.000Z", "둘 조사"),
            spawn("2026-09-23T01:00:01.000Z", "t1", "가"),
            launched("2026-09-23T01:00:02.000Z", "t1", AGENT_A),
            spawn("2026-09-23T01:00:03.000Z", "t2", "나"),
            launched("2026-09-23T01:00:04.000Z", "t2", AGENT_B),
            stop_line("2026-09-23T01:00:05.000Z", 2),
            human("u2", "2026-09-23T01:02:00.000Z", "다음 일"),
            note("2026-09-23T01:03:00.000Z", AGENT_A, "t1", "completed"),
            note("2026-09-23T01:04:00.000Z", AGENT_B, "toolu_sendmessage_x", "killed"),
            note("2026-09-23T01:05:00.000Z", "b7x2k9q1z", "toolu_shell", "completed"),
        ]);
        assert_eq!(closed.len(), 1);
        let u1 = &closed[0];
        assert_eq!(u1.uuid, "u1");
        assert_eq!((u1.subs[0].status, u1.subs[0].tokens), ("completed", Some(1200)));
        assert!(u1.subs[0].ended_at.is_some());
        assert_eq!(u1.subs[1].status, "stopped", "tool-use-id 가 어긋나도 agentId 로 같은 하위");
        assert_eq!(u1.subs[0].result.as_deref(), Some("Agent finished"));
        let u2 = st.open.as_ref().unwrap();
        assert!(u2.subs.is_empty(), "다음 요청에 하위 줄이 생기지 않는다");
        assert_eq!(u2.task_notes, 3, "알림 단계는 지금처럼 열린 요청 시간순에");
        assert_eq!(u2.followups, 0, "도는 중에 받은 알림은 후속 정리가 아니다");
        assert!(st.late.is_empty(), "메모리에 있는 요청은 바로 고친다 · 셸 작업은 하위가 아니다");
    }

    /// 이미 저장한 요청(메모리에 없음)의 하위 — 읽은 뒤 SQL 로 끝낸다. 앱 재시작 뒤(열쇠 지도 없음)에도 저장한 agentId 로 찾는다
    #[test]
    fn late_notification_updates_a_saved_turn() {
        let ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let (mut closed, mut st) = run_state(&[
            human("u1", "2026-09-23T01:00:00.000Z", "조사"),
            spawn("2026-09-23T01:00:01.000Z", "t1", "가"),
            launched("2026-09-23T01:00:02.000Z", "t1", AGENT_A),
            spawn("2026-09-23T01:00:03.000Z", "t2", "나"),
            launched("2026-09-23T01:00:04.000Z", "t2", AGENT_B),
            stop_line("2026-09-23T01:00:05.000Z", 2),
            human("u2", "2026-09-23T01:02:00.000Z", "다음 일"),
        ]);
        let mut rep = Report::default();
        for a in closed.iter_mut() {
            ing.flush_turn("s", a, &mut rep);
        }
        ing.flush_turn("s", st.open.as_mut().unwrap(), &mut rep);
        let row = |ing: &Ingestor, seq: i64| -> (Option<String>, Option<String>, Option<i64>, Option<String>) {
            ing.conn
                .query_row(
                    "SELECT ts.status, ts.agent_key, ts.tokens, ts.ended_at FROM turn_subagent ts JOIN turn t ON t.id = ts.turn_id
                      WHERE t.prompt_uuid = 'u1' AND ts.seq = ?1",
                    params![seq],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap()
        };
        assert_eq!(row(&ing, 0).0.as_deref(), Some("running"));
        assert_eq!(row(&ing, 0).1.as_deref(), Some(AGENT_A), "열쇠를 저장한다");
        // 다음 읽기 — u1 은 저장돼 메모리에 없다(열쇠 지도로 위치를 안다)
        let mut closed2 = Vec::new();
        let mut patch = SessionPatch::default();
        let raw = serde_json::to_vec(&note("2026-09-23T01:03:00.000Z", AGENT_A, "t1", "completed")).unwrap();
        feed(&mut st, 10_000, &raw, &mut closed2, &mut patch);
        assert_eq!(st.late.len(), 1);
        assert_eq!(ing.apply_late_subs("s", std::mem::take(&mut st.late), &mut Vec::new()), 1);
        let (status, _, tokens, ended) = row(&ing, 0);
        assert_eq!((status.as_deref(), tokens), (Some("completed"), Some(1200)));
        assert!(ended.is_some());
        // 앱 재시작 뒤 — 새 상태(열쇠 지도 없음)에서 agentId 만으로
        let mut fresh = FileState::fresh("s".into(), 0, 0, false, false);
        fresh.primed = true;
        let raw = serde_json::to_vec(&human("u3", "2026-09-23T01:05:00.000Z", "또 다음")).unwrap();
        feed(&mut fresh, 0, &raw, &mut closed2, &mut patch);
        let raw = serde_json::to_vec(&note("2026-09-23T01:06:00.000Z", AGENT_B, "toolu_other", "failed")).unwrap();
        feed(&mut fresh, 500, &raw, &mut closed2, &mut patch);
        assert_eq!(fresh.late.len(), 1);
        assert!(fresh.late[0].home.is_none());
        assert_eq!(ing.apply_late_subs("s", std::mem::take(&mut fresh.late), &mut Vec::new()), 1);
        assert_eq!(row(&ing, 1).0.as_deref(), Some("failed"));
        // 같은 기록을 두 번 읽어도 줄 수는 그대로(불변식 3) · 하위는 세션 행을 만들지 않는다(불변식 1)
        let n: i64 = ing.conn.query_row("SELECT COUNT(*) FROM turn_subagent", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        let n: i64 = ing.conn.query_row("SELECT COUNT(*) FROM session", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    /// 백그라운드 하위가 돌면 끝남 알림을 미루고, 하위가 끝나 부모가 정리하면 한 번("하위 N개 끝남 — …").
    /// 그 뒤 하위 완료로 다시 돌아도 다시 알리지 않는다 · 후속 정리 횟수를 센다 · 요청 토큰에 하위 토큰을 더하지 않는다
    #[test]
    fn subagent_finish_is_announced_once_per_turn() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
        let base = vec![
            human("u1", &secs(-60), "둘 조사"),
            spawn(&secs(-59), "t1", "가"),
            launched(&secs(-58), "t1", AGENT_A),
            spawn(&secs(-57), "t2", "나"),
            launched(&secs(-56), "t2", AGENT_B),
            said(&secs(-55), "두 하위를 띄웠습니다"),
            stop_line(&secs(-54), 0),
        ];
        let mut rep = Report::default();
        let (_, open) = run(&base);
        let mut a = open.unwrap();
        ing.flush_turn("s", &mut a, &mut rep);
        let status: String = ing.conn.query_row("SELECT status FROM turn WHERE prompt_uuid = 'u1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "done");
        assert!(rep.finished.is_empty(), "백그라운드 하위가 돌면 끝남 알림을 미룬다");
        // 첫 하위 끝 → 부모가 정리 → 둘째가 아직 돌아 여전히 미룸
        let mut l2 = base.clone();
        l2.extend([note(&secs(-40), AGENT_A, "t1", "completed"), said(&secs(-39), "가 정리"), stop_line(&secs(-38), 0)]);
        let (_, open) = run(&l2);
        let mut a = open.unwrap();
        assert_eq!(a.followups, 1);
        ing.flush_turn("s", &mut a, &mut rep);
        assert!(rep.finished.is_empty(), "하위가 남아 있으면 계속 미룬다");
        // 둘째 끝 → 부모 정리 → 한 번 알림
        let mut l3 = l2.clone();
        l3.extend([note(&secs(-20), AGENT_B, "t2", "completed"), said(&secs(-19), "모두 정리했습니다"), stop_line(&secs(-18), 0)]);
        let (_, open) = run(&l3);
        let mut a = open.unwrap();
        assert_eq!(a.followups, 2);
        ing.flush_turn("s", &mut a, &mut rep);
        assert_eq!(rep.finished.len(), 1, "요청당 한 번");
        assert!(rep.finished[0].text.starts_with("하위 2개 끝남"), "{}", rep.finished[0].text);
        let (followups, out): (i64, i64) = ing.conn.query_row("SELECT followups, output_tokens FROM turn WHERE prompt_uuid = 'u1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(followups, 2);
        assert!(out < 1200, "요청 토큰에 하위 토큰(알림의 subagent_tokens)을 더하지 않는다: {out}");
        // 하위 완료 알림으로 다시 돌고 끝나도 다시 알리지 않는다(도는 동안 한 번 저장돼 '작업 중'을 거쳐도)
        let mut l4 = l3.clone();
        l4.push(note(&secs(-10), AGENT_B, "toolu_again", "completed"));
        let (_, open) = run(&l4);
        let mut a = open.unwrap();
        ing.flush_turn("s", &mut a, &mut rep);
        let mut l5 = l4.clone();
        l5.extend([said(&secs(-9), "다시 정리"), stop_line(&secs(-8), 0)]);
        let (_, open) = run(&l5);
        let mut a = open.unwrap();
        ing.flush_turn("s", &mut a, &mut rep);
        assert_eq!(rep.finished.len(), 1, "후속 정리로 다시 끝나도 한 번뿐");
    }

    /// 하위 실패 즉시 알림(갈림길 2) — 기록 파일을 이어 읽으며 실제 순서대로: 띄움 → A 끝 → (부모 정리) → B 실패 → 부모가 후속 정리를 하는 동안.
    /// 실패 알림 줄이 부모를 '작업 중'으로 되돌려도 실패는 유예(3초) 뒤 따로 한 번 · 부모가 정리를 마치면 끝남 한 번(실패 1 포함) ·
    /// 같은 기록을 처음부터 다시 읽어도(앱 재시작) 다시 알리지 않는다 · 유예 안에 부모가 끝나면 끝남 하나로 · 부모가 원래 일을 하는 중의
    /// 실패는 따로 알리지 않는다(끝남 본문이 담는다)
    #[test]
    fn sub_failure_is_announced_promptly_while_the_parent_follows_up() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let dir = std::env::temp_dir().join(format!("aiinbox-subfail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let write = |lines: &[Value]| {
            let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
            std::fs::write(&path, body).unwrap();
        };
        let read = |ing: &mut Ingestor, rep: &mut Report| {
            let md = std::fs::metadata(&path).unwrap();
            ing.process_file(&path, md.len(), 0, rep);
        };
        let kinds = |rep: &Report| rep.finished.iter().map(|f| f.status.clone()).collect::<Vec<_>>();
        let now = || chrono::Utc::now().timestamp_millis();

        let mut ing = ingestor();
        ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
        ing.files.insert(path.clone(), FileState::fresh("s".into(), 0, 0, false, false));
        let mut lines = vec![
            human("u1", &secs(-60), "둘 조사"),
            spawn(&secs(-59), "t1", "README 조사"),
            launched(&secs(-58), "t1", AGENT_A),
            spawn(&secs(-57), "t2", "테스트 정리"),
            launched(&secs(-56), "t2", AGENT_B),
            said(&secs(-55), "두 하위를 띄웠습니다"),
            stop_line(&secs(-54), 2),
            note(&secs(-40), AGENT_A, "t1", "completed"),
            said(&secs(-39), "README 정리"),
            stop_line(&secs(-38), 1),
        ];
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now());
        assert!(rep.finished.is_empty(), "B 가 아직 돌아 끝남을 미룬다: {:?}", kinds(&rep));

        // B 실패 — 알림 줄이 부모를 다시 '작업 중'으로 만든다
        lines.push(note(&secs(-2), AGENT_B, "t2", "failed"));
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        let status: String = ing.conn.query_row("SELECT status FROM turn WHERE prompt_uuid = 'u1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "running", "부모가 실패 소식을 받아 다시 도는 중");
        let t0 = now();
        ing.settle_sub_fails(&mut rep, t0);
        assert!(rep.finished.is_empty(), "유예 안에는 아직: {:?}", kinds(&rep));
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + SUB_FAIL_DEBOUNCE_MS + 10);
        assert_eq!(kinds(&rep), vec![crate::subagent::SUB_FAILED.to_string()], "부모가 정리하는 중이어도 실패는 유예 뒤 바로 한 번");
        assert!(rep.finished[0].text.starts_with("하위 「테스트 정리」 실패"), "{}", rep.finished[0].text);
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + 60_000);
        assert!(rep.finished.is_empty(), "실패 알림은 한 번뿐");

        // 부모가 후속 정리를 마친다 → 끝남 한 번(실패 1 포함)
        lines.extend([said(&secs(-1), "B 실패를 정리했습니다"), stop_line(&secs(0), 0)]);
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now());
        assert_eq!(kinds(&rep), vec!["done".to_string()], "끝남은 요청당 한 번");
        assert!(rep.finished[0].text.starts_with("하위 2개 끝남(실패 1)"), "{}", rep.finished[0].text);

        // 앱 재시작 — 같은 기록을 처음부터 다시 읽어도 실패·끝남 모두 다시 알리지 않는다
        ing.files.insert(path.clone(), FileState::fresh("s".into(), 0, 0, false, false));
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now() + 60_000);
        assert!(rep.finished.is_empty(), "다시 읽은 실패는 알리지 않는다: {:?}", kinds(&rep));

        // 유예 안에 부모가 정리를 마치면 끝남 하나로(본문에 실패 1)
        let mut ing = ingestor();
        ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
        ing.files.insert(path.clone(), FileState::fresh("s".into(), 0, 0, false, false));
        let mut quick = lines[..10].to_vec();
        write(&quick);
        read(&mut ing, &mut Report::default());
        quick.extend([note(&secs(-3), AGENT_B, "t2", "failed"), said(&secs(-2), "B 실패 정리"), stop_line(&secs(-1), 0)]);
        write(&quick);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        let t0 = now();
        ing.settle_sub_fails(&mut rep, t0);
        ing.settle_sub_fails(&mut rep, t0 + SUB_FAIL_DEBOUNCE_MS + 10);
        assert_eq!(kinds(&rep), vec!["done".to_string()], "유예 안의 끝남이 실패를 담는다 — 알림 하나");
        assert!(rep.finished[0].text.contains("실패 1"), "{}", rep.finished[0].text);

        // 부모가 원래 일을 하는 중(아직 멈추지 않음)의 실패는 따로 알리지 않는다
        let mut ing = ingestor();
        ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
        ing.files.insert(path.clone(), FileState::fresh("s".into(), 0, 0, false, false));
        write(&[
            human("u1", &secs(-30), "하나 조사"),
            spawn(&secs(-29), "t1", "README 조사"),
            launched(&secs(-28), "t1", AGENT_A),
            note(&secs(-5), AGENT_A, "t1", "failed"),
        ]);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now() + 60_000);
        assert!(rep.finished.is_empty(), "부모가 아직 일하는 중 — 끝남 본문이 담는다: {:?}", kinds(&rep));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 화면 실측 순서 — 띄움 → (부모 멈춤) → A 끝(그 소식으로 부모가 후속 정리를 시작해 '작업 중', 아직 답 없음) → B 실패 →
    /// 12초 뒤 부모 후속 답. 부모의 원래 일은 이미 끝났으니(멈춘 뒤 후속 정리 중) 실패는 유예(3초) 뒤 따로 한 번, 후속 답이 끝나면
    /// 끝남 한 번(실패 1 포함). 후속 답이 유예 안에 끝나면 끝남 하나가 실패를 담는다
    #[test]
    fn sub_failure_while_parent_follows_up_a_sibling_is_announced_promptly() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let dir = std::env::temp_dir().join(format!("aiinbox-subfail-followup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let write = |lines: &[Value]| {
            let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
            std::fs::write(&path, body).unwrap();
        };
        let read = |ing: &mut Ingestor, rep: &mut Report| {
            let md = std::fs::metadata(&path).unwrap();
            ing.process_file(&path, md.len(), 0, rep);
        };
        let kinds = |rep: &Report| rep.finished.iter().map(|f| f.status.clone()).collect::<Vec<_>>();
        let now = || chrono::Utc::now().timestamp_millis();
        let fresh = |path: &std::path::PathBuf| {
            let mut ing = ingestor();
            ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
            ing.files.insert(path.clone(), FileState::fresh("s".into(), 0, 0, false, false));
            ing
        };

        let base = vec![
            human("u1", &secs(-60), "둘 조사"),
            spawn(&secs(-59), "t1", "README 조사"),
            launched(&secs(-58), "t1", AGENT_A),
            spawn(&secs(-57), "t2", "테스트 정리"),
            launched(&secs(-56), "t2", AGENT_B),
            said(&secs(-55), "두 하위를 띄웠습니다"),
            stop_line(&secs(-54), 2),
            note(&secs(-20), AGENT_A, "t1", "completed"),
        ];
        let mut ing = fresh(&path);
        let mut lines = base.clone();
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now());
        assert!(rep.finished.is_empty(), "B 가 아직 돌아 끝남을 미룬다: {:?}", kinds(&rep));

        // B 실패 — 부모는 A 끝 소식으로 후속 정리 중(답 없음)
        lines.push(note(&secs(-18), AGENT_B, "t2", "failed"));
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        let status: String = ing.conn.query_row("SELECT status FROM turn WHERE prompt_uuid = 'u1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "running", "부모가 후속 정리 중");
        let t0 = now();
        ing.settle_sub_fails(&mut rep, t0);
        assert!(rep.finished.is_empty(), "유예 안에는 아직: {:?}", kinds(&rep));
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + SUB_FAIL_DEBOUNCE_MS + 10);
        assert_eq!(kinds(&rep), vec![crate::subagent::SUB_FAILED.to_string()], "후속 정리 중의 실패도 유예 뒤 따로 한 번");
        assert!(rep.finished[0].text.starts_with("하위 「테스트 정리」 실패"), "{}", rep.finished[0].text);

        // 12초 뒤 후속 답 → 끝남 한 번(실패 1)
        lines.extend([said(&secs(-6), "README 정리·테스트 실패 확인"), stop_line(&secs(-5), 0)]);
        write(&lines);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        ing.settle_sub_fails(&mut rep, now() + 60_000);
        assert_eq!(kinds(&rep), vec!["done".to_string()], "끝남은 요청당 한 번");
        assert!(rep.finished[0].text.starts_with("하위 2개 끝남(실패 1)"), "{}", rep.finished[0].text);

        // 후속 답이 유예 안에 끝나면 끝남 하나가 실패를 담는다
        let mut ing = fresh(&path);
        let mut quick = base.clone();
        write(&quick);
        read(&mut ing, &mut Report::default());
        quick.extend([note(&secs(-4), AGENT_B, "t2", "failed"), said(&secs(-3), "정리"), stop_line(&secs(-2), 0)]);
        write(&quick);
        let mut rep = Report::default();
        read(&mut ing, &mut rep);
        let t0 = now();
        ing.settle_sub_fails(&mut rep, t0);
        ing.settle_sub_fails(&mut rep, t0 + SUB_FAIL_DEBOUNCE_MS + 10);
        assert_eq!(kinds(&rep), vec!["done".to_string()], "유예 안의 끝남이 실패를 담는다 — 알림 하나");
        assert!(rep.finished[0].text.contains("실패 1"), "{}", rep.finished[0].text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 다음 요청으로 넘어간 뒤(이미 저장한 요청) 실패한 하위도 바로 알린다 — 앞 상태가 이미 실패면(다시 읽음) 알리지 않는다
    #[test]
    fn late_sub_failure_on_a_saved_turn_is_announced_once() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let (_, open) = run(&[
            human("u1", &secs(-60), "조사"),
            spawn(&secs(-59), "t1", "깃허브 조사"),
            launched(&secs(-58), "t1", AGENT_A),
            said(&secs(-57), "띄웠습니다"),
            stop_line(&secs(-56), 1),
        ]);
        ing.flush_turn("s", &mut open.unwrap(), &mut Report::default());
        let late = |at: String| LateSub { home: Some(("u1".into(), 0)), task_id: Some(AGENT_A.into()), tool_id: Some("t1".into()), at: Some(at.clone()),
            note: crate::subagent::parse_note(&format!("<task-notification><task-id>{AGENT_A}</task-id><tool-use-id>t1</tool-use-id><status>failed</status><summary>막힘</summary></task-notification>")) };
        let mut failed = Vec::new();
        assert_eq!(ing.apply_late_subs("s", vec![late(secs(-3))], &mut failed), 1);
        ing.queue_sub_fails("s", failed);
        let t0 = chrono::Utc::now().timestamp_millis();
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + SUB_FAIL_DEBOUNCE_MS + 10);
        assert_eq!(rep.finished.len(), 1);
        assert_eq!(rep.finished[0].status, crate::subagent::SUB_FAILED);
        assert_eq!(rep.finished[0].text, "하위 「깃허브 조사」 실패 — 막힘");
        // 같은 알림을 다시 읽음(앞 상태가 이미 실패) — 다시 알리지 않는다
        let mut failed = Vec::new();
        assert_eq!(ing.apply_late_subs("s", vec![late(secs(-3))], &mut failed), 1);
        assert!(failed.is_empty(), "앞 상태가 이미 실패");
        ing.queue_sub_fails("s", failed);
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + 60_000);
        assert!(rep.finished.is_empty());
        // 알림 창(10분)보다 오래된 실패는 알리지 않는다
        ing.conn.execute("UPDATE turn_subagent SET status = 'running'", []).unwrap();
        let mut failed = Vec::new();
        assert_eq!(ing.apply_late_subs("s", vec![late(secs(-11 * 60))], &mut failed), 1);
        assert_eq!(failed.len(), 1);
        ing.queue_sub_fails("s", failed);
        let mut rep = Report::default();
        ing.settle_sub_fails(&mut rep, t0 + 60_000);
        assert!(rep.finished.is_empty());
    }

    /// 미룬 알림을 푸는 경우 — 부모가 끝난 뒤 하위 실패는 바로 · 부모 프로세스가 사라지면 바로
    #[test]
    fn held_finish_is_released_on_failure_or_dead_parent() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        ing.live.insert("s".into(), Live { alive: true, ..Default::default() });
        let base = vec![
            human("u1", &secs(-60), "둘 조사"),
            spawn(&secs(-59), "t1", "가"),
            launched(&secs(-58), "t1", AGENT_A),
            spawn(&secs(-57), "t2", "나"),
            launched(&secs(-56), "t2", AGENT_B),
            said(&secs(-55), "띄웠습니다"),
            stop_line(&secs(-54), 0),
        ];
        let mut rep = Report::default();
        let (_, open) = run(&base);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert!(rep.finished.is_empty());
        // 한 하위가 실패(부모는 아직 정리 전) → 바로 한 번
        let mut l2 = base.clone();
        l2.push(note(&secs(-30), AGENT_A, "t1", "failed"));
        let (_, open) = run(&l2);
        let mut a = open.unwrap();
        // 알림 줄 자체가 활동이라 '작업 중'이 된다 — 부모가 정리하고 멈추면
        let mut l3 = l2.clone();
        l3.extend([said(&secs(-29), "가 실패"), stop_line(&secs(-28), 0)]);
        ing.flush_turn("s", &mut a, &mut rep);
        let (_, open) = run(&l3);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(rep.finished.len(), 1, "실패는 남은 하위를 기다리지 않는다");
        assert!(rep.finished[0].text.contains("실패 1"), "{}", rep.finished[0].text);
        // 다른 요청: 부모 프로세스가 사라지면 미루지 않는다
        let mut rep = Report::default();
        ing.live.get_mut("s").unwrap().alive = false;
        let other: Vec<Value> = vec![
            human("v1", &secs(-50), "하나 조사"),
            spawn(&secs(-49), "t9", "다"),
            launched(&secs(-48), "t9", "c2d3e4f5a6b7c8d9e"),
            said(&secs(-47), "띄웠습니다"),
            stop_line(&secs(-46), 0),
        ];
        let (_, open) = run(&other);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(rep.finished.len(), 1, "부모가 없으면 기다릴 까닭이 없다");
    }

    /// Claude 세션이 어느 API 로 돌았나 — Anthropic 기본 API 표시가 있어야만 `anthropic`(응답 요약 대상)
    #[test]
    fn claude_api_evidence_is_recorded_conservatively() {
        let patch_of = |lines: &[Value]| {
            let mut st = FileState::fresh("s".into(), 0, 0, false, false);
            st.primed = true;
            let (mut closed, mut patch, mut pos) = (Vec::new(), SessionPatch::default(), 0u64);
            for l in lines {
                let raw = serde_json::to_vec(l).unwrap();
                feed(&mut st, pos, &raw, &mut closed, &mut patch);
                pos += raw.len() as u64 + 1;
            }
            patch.provider
        };
        let line = |model: &str, id: &str, req: &str| {
            json!({"type":"assistant","timestamp":"2026-10-03T01:00:05.000Z","requestId":req,
                   "message":{"id":id,"model":model,"content":[{"type":"text","text":"끝"}],"usage":{"output_tokens":1}}})
        };
        let u = human("u1", "2026-10-03T01:00:00.000Z", "해 줘");
        let first = line("claude-opus-5-5", "msg_01AbC", "req_011Xyz");
        assert_eq!(patch_of(&[u.clone(), first.clone()]).as_deref(), Some("anthropic"));
        assert_eq!(patch_of(&[u.clone(), line("claude-opus-5-5", "msg_bdrk_01AbC", "req_1")]).as_deref(), Some("bedrock"));
        assert_eq!(patch_of(&[u.clone(), line("claude-sonnet-5@20260101", "msg_vrtx_01AbC", "req_1")]).as_deref(), Some("vertex"));
        assert_eq!(patch_of(&[u.clone(), line("us.anthropic.claude-opus-5-5-v1:0", "msg_01AbC", "req_1")]).as_deref(), Some("other"), "Bedrock 꼴 모델 이름");
        assert_eq!(patch_of(&[u.clone(), line("glm-4.6", "msg_01AbC", "req_1")]).as_deref(), Some("other"), "ANTHROPIC_BASE_URL 로 다른 회사 모델");
        assert_eq!(patch_of(&[u.clone(), line("claude-opus-5-5", "chatcmpl-1", "req_1")]).as_deref(), Some("other"), "다른 꼴의 메시지 ID");
        assert_eq!(patch_of(&[u.clone(), line("claude-opus-5-5", "msg_01AbC", "")]).as_deref(), Some("other"), "요청 ID 가 없으면 모른다");
        assert_eq!(patch_of(&[u.clone(), line("<synthetic>", "x", "")]), None, "합성 줄은 표시가 아니다");
        // 한 번이라도 기본 API 가 아니면 그것이 남는다(보수적으로)
        assert_eq!(patch_of(&[u.clone(), line("claude-opus-5-5", "msg_bdrk_1", "req_1"), first.clone()]).as_deref(), Some("bedrock"));
        // 저장 — 다음에 읽은 묶음이 anthropic 이어도 앞서 남은 다른 API 표시를 덮지 않는다(Codex 는 마지막 값)
        let ing = ingestor();
        let path = std::path::Path::new("/w/s.jsonl");
        let p = |v: &str| SessionPatch { provider: Some(v.into()), ..Default::default() };
        ing.upsert_session("c", path, &p("bedrock"), false);
        ing.upsert_session("c", path, &p("anthropic"), false);
        ing.upsert_session("x", path, &p("ollama"), true);
        ing.upsert_session("x", path, &p("openai"), true);
        ing.upsert_session("a", path, &p("anthropic"), false);
        ing.upsert_session("a", path, &SessionPatch::default(), false);
        let get = |id: &str| -> Option<String> { ing.conn.query_row("SELECT provider FROM session WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
        assert_eq!((get("c").as_deref(), get("x").as_deref(), get("a").as_deref()), (Some("bedrock"), Some("openai"), Some("anthropic")));
    }

    #[test]
    fn new_prompt_closes_previous() {
        let (closed, open) = run(&[
            human("u1", "2026-09-23T01:00:00.000Z", "하나"),
            json!({"type":"assistant","timestamp":"2026-09-23T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"text","text":"끝"}],"usage":{"output_tokens":1}}}),
            human("u2", "2026-09-23T01:10:00.000Z", "둘"),
        ]);
        assert_eq!(closed.len(), 1);
        assert!(closed[0].closed);
        assert_eq!(open.unwrap().prompt_text, "둘");
    }

    #[test]
    fn interrupt_marks_turn() {
        let (_, open) = run(&[
            human("u1", "2026-09-23T01:00:00.000Z", "하나"),
            json!({"type":"assistant","timestamp":"2026-09-23T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            json!({"type":"user","timestamp":"2026-09-23T01:00:09.000Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]}}),
        ]);
        assert!(open.unwrap().interrupted_last());
    }

    fn queued(at: &str, src: &str, mode: &str, kind: &str, prompt: &str) -> Value {
        json!({"type":"attachment","uuid":format!("att-{src}"),"timestamp":at,
               "attachment":{"type":"queued_command","prompt":prompt,"source_uuid":src,"commandMode":mode,
                             "origin":{"kind":kind},"timestamp":at,"humanTurn":kind == "human"}})
    }

    #[test]
    fn message_sent_while_working_becomes_its_own_pair() {
        let (closed, st) = run_state(&[
            human("u1", "2026-09-24T01:00:00.000Z", "중계 만들어 줘"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],
                   "usage":{"output_tokens":5}}}),
            queued("2026-09-24T01:05:00.000Z", "q1", "prompt", "human", "키체인뭐야? 이게 왜 필요해?"),
            queued("2026-09-24T01:05:30.000Z", "q2", "prompt", "peer", "<cross-session-message from=\"uds:/tmp/x.sock\" from-name=\"session-b\">알려 드려요</cross-session-message>"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:06:00.000Z","requestId":"r2",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"키체인은 macOS 비밀번호 금고입니다."},
                   {"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":9}}}),
            queued("2026-09-24T01:07:00.000Z", "q3", "task-notification", "task-notification",
                   "<task-notification><tool-use-id>t9</tool-use-id><status>completed</status><summary>CI 끝</summary></task-notification>"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:30:00.000Z","requestId":"r3",
                   "message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"중계 완성"}],"usage":{"output_tokens":3}}}),
        ]);
        // 작업 중에 보낸 말 → 따로 한 쌍. 앞 요청이 끝날 때까지 열려 있고(작업 중), 바로 단 글(r2)은 "지금 하는 일"
        assert!(closed.is_empty());
        let side = &st.side[0];
        assert!(side.side && !side.closed && side.answered);
        assert_eq!(side.uuid, "q1");
        assert_eq!(side.prompt_text, "키체인뭐야? 이게 왜 필요해?");
        assert_eq!(side.prompt_at, "2026-09-24T01:05:00.000Z");
        assert_eq!(side.source.as_deref(), Some("mid-turn"));
        assert_eq!(side.understanding.as_deref(), Some("키체인은 macOS 비밀번호 금고입니다."));
        assert_eq!(side.response, None);
        // 원래 요청은 그대로 이어지고, 과정에 끼어든 말이 남는다
        let main = st.open.clone().unwrap();
        assert_eq!(main.response.as_deref(), Some("중계 완성"));
        let asks: Vec<_> = main.steps.iter().filter(|s| s.kind == "ask").collect();
        assert_eq!(asks.len(), 2);
        assert_eq!(asks[1].name.as_deref(), Some("session-b"));
        assert_eq!(main.task_notes, 1);
    }

    #[test]
    fn unanswered_side_closes_with_next_prompt() {
        let (closed, _) = run(&[
            human("u1", "2026-09-24T01:00:00.000Z", "하나"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            queued("2026-09-24T01:01:00.000Z", "q1", "prompt", "human", "그것도 해 줘"),
            human("u2", "2026-09-24T01:10:00.000Z", "둘"),
        ]);
        assert_eq!(closed.len(), 2);
        assert!(closed.iter().any(|c| c.side && c.prompt_text == "그것도 해 줘" && c.closed));
    }

    #[test]
    fn side_answer_is_only_the_immediate_response() {
        // 질문 직후 응답(r2)이 도구만 부르고 글이 없으면 → 답 없음. 뒤 응답(r3)의 진행 안내를 답으로 붙이지 않는다
        let lines = [
            human("u1", "2026-09-24T01:00:00.000Z", "하나"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            queued("2026-09-24T01:01:00.000Z", "q1", "prompt", "human", "키체인뭐야?"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:01:05.000Z","requestId":"r2",
                   "message":{"content":[{"type":"thinking","thinking":""}],"usage":{"output_tokens":1}}}),
            json!({"type":"assistant","timestamp":"2026-09-24T01:01:06.000Z","requestId":"r2",
                   "message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            json!({"type":"assistant","timestamp":"2026-09-24T01:01:30.000Z","requestId":"r3",
                   "message":{"content":[{"type":"text","text":"다시 빌드합니다."}],"usage":{"output_tokens":1}}}),
        ];
        // 바로 단 글이 없다(r2 는 도구만) — 뒤 응답(r3)의 진행 안내를 "바로 단 글"로 붙이지 않는다
        let (closed, st) = run_state(&lines);
        let side = &st.side[0];
        assert!(side.answered && !side.closed);
        assert_eq!(side.understanding, None);
        assert_eq!(closed.iter().filter(|c| c.side).count(), 0, "앞 요청이 끝나기 전에는 닫지 않는다");
    }

    #[test]
    fn side_follows_the_running_request_and_gets_its_final_answer() {
        // 09-28 실기기: 작업 중에 보낸 말이 곧바로 "완료 — 앞 요청 안에서 이어졌어요"로 닫혔다(바로 단 글이 기록에 없었다)
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        // 판정 경계(조용한 2분)에서 멀리 — 초 단위
        let at = |sec: i64| (chrono::Utc::now() + chrono::Duration::seconds(sec)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let lines = vec![
            human("u1", &at(-400), "배포해 줘"),
            json!({"type":"assistant","timestamp":at(-390),"requestId":"r1",
                   "message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            queued(&at(-300), "q1", "prompt", "human", "끝나면 운영도 올려 줘"),
            json!({"type":"assistant","timestamp":at(-290),"requestId":"r2",
                   "message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            json!({"type":"assistant","timestamp":at(-10),"requestId":"r3",
                   "message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
        ];
        let (closed, mut st) = run_state(&lines);
        assert!(closed.is_empty());
        let status = |ing: &Ingestor, uuid: &str| -> (String, Option<String>) {
            ing.conn
                .query_row("SELECT status, response_text FROM turn WHERE prompt_uuid = ?1", params![uuid], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        // 앞 요청이 일하는 동안: 작업 중 — 이 말을 받은 지 5분이 지나 자기 활동은 조용해도(프로세스 정보 없음) 앞 요청을 따른다
        let mut rep = Report::default();
        ing.follow_sides("s", &mut st);
        for acc in st.side.iter_mut() {
            ing.flush_turn("s", acc, &mut rep);
        }
        assert_eq!(status(&ing, "q1"), ("running".into(), None));
        // 앞 요청이 최종 보고를 쓰고 끝남 → 그 보고가 이 말의 답
        let fin = "dev 배포 끝, 운영도 올렸습니다.";
        for l in [said(&at(-5), fin), json!({"type":"system","subtype":"turn_duration","timestamp":at(-4),"durationMs":1000})] {
            let raw = serde_json::to_vec(&l).unwrap();
            let mut closed = Vec::new();
            feed(&mut st, 0, &raw, &mut closed, &mut SessionPatch::default());
        }
        st.open.as_mut().unwrap().dirty = true;
        ing.files.insert(PathBuf::from("/nowhere/s.jsonl"), st);
        ing.recheck_open(&mut Report::default());
        assert_eq!(status(&ing, "q1"), ("done".into(), Some(fin.into())));
    }

    #[test]
    fn queued_when_nothing_runs_is_a_normal_turn() {
        let (_, open) = run(&[queued("2026-09-24T01:01:00.000Z", "q1", "prompt", "human", "새 요청")]);
        let o = open.unwrap();
        assert!(!o.side);
        assert_eq!(o.prompt_text, "새 요청");
    }

    /// 세션 설정의 바로 넣기가 터미널에 친 `/model 이름`·`/effort 값` 은 도는 동안(등록부 idle 5초 규칙 전)에도 숨긴다 — 목록에 "진행 중"이
    /// 잠깐 떴다 사라지지 않게. 모델을 부르는 다른 명령(인자 있는 사용자 명령)은 전처럼 보인다.
    /// 변이 검사: `LOCAL_SETTING_CMDS` 를 빈 목록으로 하면 앞 두 줄이 빨개진다
    #[test]
    fn local_setting_commands_are_hidden_while_they_run() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        ing.live.insert("s".into(), Live { alive: true, status: Some("idle".into()), ..Default::default() });
        for (uuid, name, args, hidden) in [("m1", "model", "haiku", 1), ("e1", "effort", "high", 1), ("r1", "review", "main", 0)] {
            let cmd = format!("<command-name>/{name}</command-name>\n<command-message>{name}</command-message>\n<command-args>{args}</command-args>");
            let (_, open) = run(&[human(uuid, &secs(-1), &cmd)]);
            let mut t = open.unwrap();
            ing.flush_turn("s", &mut t, &mut Report::default());
            let row: (String, i64) =
                ing.conn.query_row("SELECT status, hidden FROM turn WHERE prompt_uuid = ?1", params![uuid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!(row, ("running".into(), hidden), "/{name}");
        }
    }

    /// 꺼진 세션에 입력창으로 보낸 말(`claude --bg --resume`) — 모델이 아직 한 마디도 안 한 동안은 끝난 것이 아니다.
    /// 세션을 끄기 전에 받은 Stop 훅·띄운 직후의 등록부 idle 을 "끝남"으로 읽으면 전달 스레드가 그 백그라운드 세션을
    /// 모델이 움직이기 전에 멈추고(`conoti::link_results`), 답 없는 요청은 숨김이 되어 보낸 말이 화면에서 사라졌다(0.10.1 Windows 점검 문제 1).
    #[test]
    fn resumed_request_is_not_finished_by_an_earlier_stop_hook_or_a_fresh_idle_registry() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let row = |ing: &Ingestor, uuid: &str| -> (String, i64, String) {
            ing.conn
                .query_row("SELECT status, hidden, origin FROM turn WHERE prompt_uuid = ?1", params![uuid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
        };
        // 터미널에서 요청을 처리하고(그 끝의 Stop 훅을 앱이 받았다) /exit 로 끈 세션에, 1초 전 입력창으로 보낸 말
        ing.live.insert("s".into(), Live { stop_hook_at: Some(secs(-60)), ..Default::default() });
        let (_, open) = run(&[
            human("u1", &secs(-120), "앞 요청"),
            said(&secs(-118), "앞 답"),
            json!({"type":"system","subtype":"turn_duration","timestamp":secs(-117),"durationMs":3000}),
            human("u2", &secs(-1), &crate::conoti::wrap_desk("3+3 의 답을 숫자 하나로만")),
        ]);
        let mut sent = open.unwrap();
        let mut rep = Report::default();
        ing.flush_turn("s", &mut sent, &mut rep);
        assert_eq!(row(&ing, "u2"), ("running".into(), 0, "inbox".into()), "그 말보다 앞선 Stop 훅은 이 요청의 끝이 아니다");
        // 이어서 띄운 백그라운드 세션이 등록부에 잠깐 idle 로 올라와도 — 보낸 지 5초가 안 됐으면 아직 작업 중
        let live = ing.live.get_mut("s").unwrap();
        live.alive = true;
        live.status = Some("idle".into());
        ing.flush_turn("s", &mut sent, &mut rep);
        assert_eq!(row(&ing, "u2").0, "running");
        // 그 말 뒤의 Stop 훅은 끝 — 답 없이 끝나도 앱에서 보낸 말은 숨기지 않는다(사용자가 "답 없이 끝남"을 봐야 한다)
        ing.live.get_mut("s").unwrap().stop_hook_at = Some(secs(0));
        ing.flush_turn("s", &mut sent, &mut rep);
        assert_eq!(row(&ing, "u2"), ("done".into(), 0, "inbox".into()));
        // 터미널에서 친 말이 답 없이 끝난 것(로컬 명령 등)은 예전처럼 숨긴다
        let (_, open) = run(&[human("u3", &secs(-30), "터미널에서 친 말")]);
        let mut typed = open.unwrap();
        ing.flush_turn("s", &mut typed, &mut rep);
        assert_eq!(row(&ing, "u3").1, 1);
        // 정말 쉬는 세션(아무 활동 없음 + 등록부 idle)은 끝으로 본다 — 앱에서 보낸 말은 첫 답 전 유예(60초)가 지난 뒤에
        ing.live.get_mut("s").unwrap().stop_hook_at = Some(secs(-600));
        let (_, open) = run(&[human("u4", &secs(-10), &crate::conoti::wrap_desk("하나 더"))]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(row(&ing, "u4").0, "running");
        let (_, open) = run(&[human("u5", &secs(-70), &crate::conoti::wrap_desk("또 하나"))]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(row(&ing, "u5"), ("done".into(), 0, "inbox".into()));
        // 터미널에서 친 말은 예전처럼 5초
        let (_, open) = run(&[human("u6", &secs(-10), "터미널 말")]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(row(&ing, "u6").0, "done");
        // 경계: Stop 훅이 마지막 활동과 같은 밀리초면 끝(그 활동 뒤의 멈춤)
        ing.live.get_mut("s").unwrap().alive = false;
        let t = secs(-3);
        ing.live.get_mut("s").unwrap().stop_hook_at = Some(t.clone());
        let (_, open) = run(&[human("u7", &secs(-8), "경계"), said(&t, "끝")]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(row(&ing, "u7").0, "done", "같은 밀리초의 Stop 훅");
    }

    /// 답 없는 앱 발송 말에 가짜 "끝남" 알림을 내지 않는다(리뷰 필수 2) — 이어서 띄운 세션이 등록부에 idle 로 보여도(Windows 의 느린 기동)
    /// 첫 답 전 유예 안에는 끝남이 아니고, 답 없이 끝났어도 알림은 유예가 지난 뒤 한 번만("답을 받지 못했습니다 — …").
    /// 유예 안에 진짜 답이 오면 그 답으로 한 번만 알린다.
    #[test]
    fn app_message_without_an_answer_is_not_announced_before_the_grace() {
        let secs = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let status = |ing: &Ingestor, uuid: &str| -> String {
            ing.conn.query_row("SELECT status FROM turn WHERE prompt_uuid = ?1", params![uuid], |r| r.get(0)).unwrap()
        };
        // 느린 기동: 등록부 idle, 보낸 지 6초, 아직 답 없음 → 작업 중(끝남도 알림도 없음)
        ing.live.insert("s".into(), Live { alive: true, status: Some("idle".into()), ..Default::default() });
        let (_, open) = run(&[human("u1", &secs(-6), &crate::conoti::wrap_desk("느린 기동"))]);
        let mut a = open.unwrap();
        let mut rep = Report::default();
        ing.flush_turn("s", &mut a, &mut rep);
        assert_eq!(status(&ing, "u1"), "running", "보낸 지 몇 초 안 된 앱 발송 말은 등록부가 idle 이어도 작업 중");
        assert!(rep.finished.is_empty());
        // 그 말 뒤의 Stop 훅 — 답 없이 끝남(API 오류 등). 숨기지 않지만 알림은 유예 뒤로
        ing.live.get_mut("s").unwrap().stop_hook_at = Some(secs(0));
        ing.flush_turn("s", &mut a, &mut rep);
        assert_eq!(status(&ing, "u1"), "done");
        assert!(rep.finished.is_empty(), "답 없는 끝남은 바로 알리지 않는다");
        ing.notify_deferred(&mut rep);
        assert!(rep.finished.is_empty(), "유예 안에는 미룬다");
        // 유예가 지나도 답이 없으면 한 번 알린다
        ing.conn.execute("UPDATE turn SET prompt_at = ?1 WHERE prompt_uuid = 'u1'", [secs(-120)]).unwrap();
        ing.notify_deferred(&mut rep);
        assert_eq!(rep.finished.len(), 1);
        assert!(rep.finished[0].text.starts_with("답을 받지 못했습니다"), "{}", rep.finished[0].text);
        ing.notify_deferred(&mut rep);
        assert_eq!(rep.finished.len(), 1, "한 번만");
        // 사용자가 직접 중단한 앱 발송 말은 유예가 지나도 알리지 않는다
        let (_, open) = run(&[
            human("u9", &secs(-120), &crate::conoti::wrap_desk("멈출 말")),
            json!({"type":"user","timestamp":secs(-119),"message":{"role":"user","content":"[Request interrupted by user]"}}),
        ]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(status(&ing, "u9"), "interrupted");
        ing.notify_deferred(&mut rep);
        assert_eq!(rep.finished.len(), 1, "중단은 알림 없음");
        // 유예 안에 진짜 답이 오면(가짜 끝남 → 답 붙은 끝남) 그 답으로 한 번만
        let mut rep = Report::default();
        ing.live.get_mut("s").unwrap().stop_hook_at = Some(secs(-4));
        let (_, open) = run(&[human("u2", &secs(-5), &crate::conoti::wrap_desk("둘째"))]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(status(&ing, "u2"), "done");
        assert!(rep.finished.is_empty());
        let (_, open) = run(&[
            human("u2", &secs(-5), &crate::conoti::wrap_desk("둘째")),
            said(&secs(-2), "6"),
            json!({"type":"system","subtype":"turn_duration","timestamp":secs(-1),"durationMs":3000}),
        ]);
        ing.flush_turn("s", &mut open.unwrap(), &mut rep);
        assert_eq!(rep.finished.len(), 1, "답이 붙어 끝나면 알린다");
        assert_eq!(rep.finished[0].text, "6");
        ing.notify_deferred(&mut rep);
        assert_eq!(rep.finished.len(), 1);
    }

    /// 실제 claude 로 위 결함을 끝까지: 꺼진 세션(앱이 그 세션의 Stop 훅을 받아 둔 상태 — 터미널에서 요청을 처리하고 끈 세션과 같다)에
    /// 입력창으로 보내 `--bg --resume` 으로 이어서 띄우고, 수집기(이 세션 기록 한 파일만 — 사용자의 다른 기록은 읽지 않는다)와
    /// 전달 스레드를 앱과 같은 주기로 함께 돌린다. 답이 기록에 남고 · 그 요청이 숨김 없이 끝나고 · 보낸 말이 처리됨이 되는가.
    /// 신뢰한 폴더가 필요하다(새 세션 1번 + 보내기 1번). `AI_INBOX_LIVE_SID=<앞서 만든 세션>` 이면 새 세션을 만들지 않는다.
    /// `AI_INBOX_LIVE_DIR=<신뢰한 폴더> cargo test live_ended_session_send -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_ended_session_send() {
        use crate::{conoti, deliver};
        use std::time::{Duration, Instant};
        let dir = PathBuf::from(std::env::var("AI_INBOX_LIVE_DIR").expect("AI_INBOX_LIVE_DIR"));
        let data = std::env::temp_dir().join(format!("aiinbox-live-ended-{}", std::process::id()));
        paths::set_data_dir_override(data.clone());
        let conn = db::open(&paths::db_path()).unwrap();
        db::migrate(&conn).unwrap();
        let transcript = |sid: &str| -> Option<PathBuf> {
            std::fs::read_dir(paths::projects_dir()).ok()?.flatten().map(|d| d.path().join(format!("{sid}.jsonl"))).find(|p| p.is_file())
        };
        let answered_after = |sid: &str, marker: &str| -> bool {
            // 그 말이 처음 나온 줄 뒤의 어시스턴트 줄(파일 끝의 요약 줄에도 같은 글이 있다)
            let body = transcript(sid).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            body.find(marker).is_some_and(|i| body[i..].lines().skip(1).any(|l| l.contains("\"type\":\"assistant\"")))
        };
        let wait = |what: &str, secs: u64, mut ok: Box<dyn FnMut() -> bool + '_>| {
            let until = Instant::now() + Duration::from_secs(secs);
            while !ok() {
                assert!(Instant::now() < until, "시간 초과: {what}");
                std::thread::sleep(Duration::from_secs(1));
            }
        };
        // 1. 세션 하나 — 백그라운드 새 작업으로 만들고 답을 받은 뒤 끈다
        let sid = match std::env::var("AI_INBOX_LIVE_SID") {
            Ok(s) => s,
            Err(_) => {
                let (_, sid) = deliver::start_session(&dir, "ok1", &conoti::wrap_desk("ok1 이라고만 답해")).expect("새 작업");
                let sid = sid.expect("세션 ID");
                wait("첫 답", 150, Box::new(|| answered_after(&sid, "ok1 이라고만 답해")));
                wait("쉬는 상태", 60, Box::new(|| deliver::route(&sid) == deliver::Route::Idle));
                sid
            }
        };
        println!("session {sid}");
        deliver::stop_session(&sid);
        wait("세션 꺼짐", 30, Box::new(|| deliver::route(&sid) == deliver::Route::Ended));
        conn.execute("INSERT OR IGNORE INTO session (id, project_dir) VALUES (?1, ?2)", params![sid, dir.to_string_lossy()]).unwrap();

        // 2. 앱이 이 세션의 마지막 Stop 훅을 받아 둔 상태 — 수집기는 이 세션 기록만 읽는다
        let path = transcript(&sid).expect("대화 기록");
        let mut ing = ingestor();
        ing.conn = db::open(&paths::db_path()).unwrap();
        ing.files.insert(path.clone(), FileState::fresh(sid.clone(), 0, 0, false, false));
        let mut rep = Report::default();
        ing.apply_hook(&json!({"hook_event_name": "Stop", "session_id": sid, "received_at_ms": now_ms()}), &mut rep);
        let step = |ing: &mut Ingestor| {
            let mut rep = Report::default();
            ing.drain_spool(&mut rep);
            ing.refresh_registry(&mut rep);
            let md = std::fs::metadata(&path).unwrap();
            let mtime = md.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
            ing.process_file(&path, md.len(), mtime, &mut rep);
            ing.recheck_open(&mut rep);
        };
        step(&mut ing);

        // 3. 입력창으로 보낸다 — 전달 스레드(2초)·수집기(1.5초)를 번갈아
        let text = format!("{} 더하기 {} 의 답을 숫자 하나로만", chrono::Utc::now().timestamp() % 89 + 10, 3);
        let rid = conoti::accept_desktop(&conn, &sid, &text, &[], None).expect("받기")["rid"].as_str().unwrap().to_string();
        let deliverer = deliver::LocalDeliver { bg_resume: false };
        let mut pipe = conoti::Pipeline::new(db::open(&paths::db_path()).unwrap());
        let until = Instant::now() + Duration::from_secs(150);
        let (mut answered, mut handled) = (false, false);
        while Instant::now() < until && !(answered && handled) {
            pipe.tick(&deliverer);
            step(&mut ing);
            let (st, note): (String, Option<String>) =
                conn.query_row("SELECT state, note FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            let turn: Option<(String, i64, i64)> = conn
                .query_row(
                    "SELECT status, hidden, api_calls FROM turn WHERE session_id = ?1 AND origin = 'inbox' AND prompt_text = ?2 ORDER BY seq DESC LIMIT 1",
                    params![sid, text],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .unwrap();
            let reg = deliver::live_entry(&sid).map(|l| l.status.unwrap_or_default());
            answered = answered_after(&sid, &text);
            handled = st == "handled";
            println!("  reply={st} {note:?} · turn={turn:?} · registry={reg:?} · answered={answered}");
            std::thread::sleep(Duration::from_millis(1500));
        }
        deliver::stop_session(&sid);
        let _ = std::fs::remove_dir_all(&data);
        assert!(answered, "꺼진 세션에 보낸 말의 답이 기록되지 않음");
        assert!(handled, "답이 왔는데 처리됨이 되지 않음");
        println!("ok — {}", path.display());
    }

    #[test]
    fn inbox_messages_lose_header_and_keep_origin() {
        let first = crate::conoti::wrap_desk("테스트 돌려 줘");
        let chan = format!("<channel source=\"ai-inbox\" reply_id=\"dk1\">\n{}\n</channel>", crate::conoti::wrap_desk("하나 더"));
        let (closed, open) = run(&[
            human("u1", "2026-09-24T01:00:00.000Z", &first),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"text","text":"네"}],"usage":{"output_tokens":1}}}),
            json!({"type":"user","uuid":"u2","timestamp":"2026-09-24T01:02:00.000Z","origin":{"kind":"channel"},
                   "message":{"role":"user","content":chan}}),
            json!({"type":"assistant","timestamp":"2026-09-24T01:02:05.000Z","requestId":"r2",
                   "message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"ls"}}],"usage":{"output_tokens":1}}}),
            queued("2026-09-24T01:03:00.000Z", "q1", "prompt", "human", &crate::conoti::wrap_desk("그것도")),
        ]);
        assert_eq!((closed[0].origin.as_str(), closed[0].prompt_text.as_str()), ("inbox", "테스트 돌려 줘"));
        let o = open.unwrap();
        assert_eq!((o.origin.as_str(), o.prompt_text.as_str()), ("inbox", "하나 더"));
        // 작업 중에 보낸 말도 머리말 없이
        let asks: Vec<_> = o.steps.iter().filter(|s| s.kind == "ask").collect();
        assert_eq!(asks[0].text, "그것도");
    }

    #[test]
    fn rewake_from_waiter_is_a_new_inbox_request() {
        let wake = format!(
            "<task-notification>\n<summary>Stop hook feedback</summary>\n</task-notification>\n<system-reminder>\nStop hook blocking error from command \"Stop\": {}\n\n{}\n</system-reminder>",
            crate::wake::NOTE,
            crate::conoti::wrap_desk("이어서 배포해 줘")
        );
        let (closed, open) = run(&[
            human("u1", "2026-09-24T01:00:00.000Z", "빌드해 줘"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"text","text":"빌드했습니다"}],"usage":{"output_tokens":1}}}),
            json!({"type":"user","uuid":"w1","timestamp":"2026-09-24T01:10:00.000Z","origin":{"kind":"task-notification"},
                   "promptSource":"system","message":{"role":"user","content":wake}}),
            // 터미널에 보이라고 답 첫머리에 옮겨 적은 받은 말 — 앱에는 요청이 따로 있으니 뗀다
            json!({"type":"assistant","timestamp":"2026-09-24T01:10:03.000Z","requestId":"r2",
                   "message":{"content":[{"type":"text","text":"> 📥 Conoti AI 앱에서 보낸 사용자 메시지\n>\n> 이어서 배포해 줘\n\n배포합니다."}],"usage":{"output_tokens":1}}}),
            json!({"type":"assistant","timestamp":"2026-09-24T01:10:09.000Z","requestId":"r3",
                   "message":{"content":[{"type":"text","text":"> 📥 인용은 첫 글만 뗀다\n\n배포했습니다"}],"usage":{"output_tokens":1}}}),
        ]);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].response.as_deref(), Some("빌드했습니다"));
        let o = open.unwrap();
        assert_eq!((o.origin.as_str(), o.prompt_text.as_str()), ("inbox", "이어서 배포해 줘"));
        assert_eq!(o.understanding.as_deref(), Some("배포합니다."));
        assert_eq!(o.response.as_deref(), Some("> 📥 인용은 첫 글만 뗀다\n\n배포했습니다"));
    }

    /// 0.11 이하(옛 이름 AI Inbox)가 남긴 기록을 새 판이 다시 읽어도(PARSER_VERSION 17 백필) 새 머리말과 같은 출처·본문으로 —
    /// 입력창·예약 말은 머리말을 떼고 `inbox`·`sched`, 폰 답은 머리말을 남겨 앱 발송으로, 옛 대기 훅 안내로 깨운 말도 새 요청
    #[test]
    fn legacy_ai_inbox_records_read_like_new_ones() {
        use crate::conoti::{LEGACY_INBOX_HEADER, LEGACY_REPLY_HEADER, LEGACY_SCHED_HEADER};
        let legacy_note = "사용자가 AI Inbox(데스크톱 앱·폰)에서 이 세션에 보낸 다음 지시입니다 — 훅 오류가 아닙니다.";
        let wake = format!(
            "<task-notification>\n<summary>Stop hook feedback</summary>\n</task-notification>\n<system-reminder>\nStop hook blocking error from command \"Stop\": {legacy_note}\n\n{LEGACY_INBOX_HEADER}\n\n옛 대기 훅 말\n</system-reminder>"
        );
        let (closed, open) = run(&[
            human("u1", "2026-09-20T01:00:00.000Z", &format!("{LEGACY_INBOX_HEADER}\n\n옛 입력창 말")),
            said("2026-09-20T01:00:05.000Z", "하나"),
            human("u2", "2026-09-20T01:01:00.000Z", &format!("{LEGACY_SCHED_HEADER}\n\n옛 예약 말")),
            said("2026-09-20T01:01:05.000Z", "둘"),
            human("u3", "2026-09-20T01:02:00.000Z", &format!("{LEGACY_REPLY_HEADER}\n요청: 빌드\n\n옛 폰 답")),
            said("2026-09-20T01:02:05.000Z", "셋"),
            json!({"type":"user","uuid":"w1","timestamp":"2026-09-20T01:03:00.000Z","origin":{"kind":"task-notification"},
                   "promptSource":"system","message":{"role":"user","content":wake}}),
            said("2026-09-20T01:03:03.000Z", &format!("> 📥 {LEGACY_INBOX_HEADER}\n>\n> 옛 대기 훅 말\n\n받았습니다.")),
        ]);
        let got: Vec<(&str, &str, bool)> = closed.iter().map(|t| (t.origin.as_str(), t.prompt_text.as_str(), t.from_app())).collect();
        assert_eq!(got[0], ("inbox", "옛 입력창 말", true));
        assert_eq!(got[1], ("sched", "옛 예약 말", true));
        assert!(got[2].1.starts_with(LEGACY_REPLY_HEADER) && got[2].2, "폰 답은 머리말을 남기고(화면·문서가 푼다) 앱 발송으로 본다: {:?}", got[2]);
        let o = open.unwrap();
        assert_eq!((o.origin.as_str(), o.prompt_text.as_str()), ("inbox", "옛 대기 훅 말"));
        assert_eq!(o.understanding.as_deref(), Some("받았습니다."), "옛 머리말 인용도 첫 글에서 뗀다");
    }

    /// 답 없이 끝난 폰 답의 늦은 알림(`notify_deferred` 의 SQL LIKE 두 조건) — 새·옛 머리말 모두, 터미널 말은 아님
    #[test]
    fn unanswered_phone_reply_is_found_with_either_header() {
        let mut ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES ('s')", []).unwrap();
        let at = (chrono::Utc::now() - chrono::Duration::seconds(120)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let prompts = [
            format!("{}\n요청: 빌드\n\n새 답", crate::conoti::REPLY_HEADER),
            format!("{}\n요청: 빌드\n\n옛 답", crate::conoti::LEGACY_REPLY_HEADER),
            "터미널에서 친 말".to_string(),
        ];
        for (i, p) in prompts.iter().enumerate() {
            ing.conn
                .execute(
                    "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES ('s', ?1, ?2, ?3, ?4, 'done', 'human')",
                    params![format!("p{i}"), i as i64 + 1, at, p],
                )
                .unwrap();
        }
        let mut rep = Report::default();
        ing.notify_deferred(&mut rep);
        let mut ids: Vec<i64> = rep.finished.iter().map(|f| f.turn_id).collect();
        ids.sort();
        let want: Vec<i64> = ing.conn.prepare("SELECT id FROM turn WHERE prompt_uuid IN ('p0', 'p1') ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
        assert_eq!(ids, want);
    }

    #[test]
    fn typed_prompt_keeps_echo_like_quote() {
        let (_, open) = run(&[
            human("u1", "2026-09-24T01:00:00.000Z", "인용해 줘"),
            json!({"type":"assistant","timestamp":"2026-09-24T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"text","text":"> 📥 받은 글\n\n끝"}],"usage":{"output_tokens":1}}}),
        ]);
        assert_eq!(open.unwrap().response.as_deref(), Some("> 📥 받은 글\n\n끝"));
    }

    /// 모델이 부탁을 어기고 보낸 민감 값을 응답에 다시 적어도 이 앱의 DB 에는 가린 채로 남는다(값 목록은 메모리에만)
    #[test]
    fn echoed_secret_values_are_masked_before_saving() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        let sid = "t24-secret-echo";
        let ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
        let qs = [Question { text: "계좌 번호는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true }];
        let body = compose_answer(&qs, &[Answer { text: Some("110-234-567890".into()), ..Default::default() }]);
        crate::prompt::remember_secrets(sid, &body);
        let (mut closed, _) = run_state(&[
            human("u1", "2026-10-03T01:00:00.000Z", &crate::conoti::wrap_desk(&body)),
            json!({"type":"assistant","timestamp":"2026-10-03T01:00:05.000Z","requestId":"r1",
                   "message":{"content":[{"type":"text","text":"계좌 110-234-567890 로 정산 설정을 마쳤습니다."}],"usage":{"output_tokens":1}}}),
            human("u2", "2026-10-03T01:05:00.000Z", "다음"),
        ]);
        let mut rep = Report::default();
        for acc in closed.iter_mut() {
            ing.flush_turn(sid, acc, &mut rep);
        }
        let (p, r): (String, String) =
            ing.conn.query_row("SELECT prompt_text, response_text FROM turn WHERE prompt_uuid = 'u1'", [], |x| Ok((x.get(0)?, x.get(1)?))).unwrap();
        assert!(!p.contains("110-234-567890"), "보낸 말: {p}");
        assert!(!r.contains("110-234-567890"), "응답에 다시 적힌 값을 가리지 않았다: {r}");
        assert!(r.contains("정산 설정을 마쳤습니다"), "다른 글은 그대로: {r}");
        let step: String = ing.conn.query_row("SELECT text FROM turn_step WHERE kind = 'text' LIMIT 1", [], |x| x.get(0)).unwrap();
        assert!(!step.contains("110-234-567890"), "과정 절로 민감 값이 새었다: {step}");
    }
    #[test]
    fn queued_sensitive_answer_masks_both_parent_and_reply_without_touching_next_request() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        let sid = "t25-queued-secret";
        let ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
        let qs = [Question { text:"계좌는?".into(), kind:QKind::Text, options:vec![], required:true, secret:true }];
        let body = compose_answer(&qs, &[Answer { text:Some("110-234-567890".into()), ..Default::default() }]);
        crate::prompt::remember_secrets(sid, &body);
        let lines = [
            human("u1", "2026-10-03T01:00:00.000Z", "계속 작업"),
            said("2026-10-03T01:00:01.000Z", "먼저 살펴봅니다."),
            queued("2026-10-03T01:00:02.000Z", "q1", "prompt", "human", &crate::conoti::wrap_desk(&body)),
            json!({"type":"assistant","timestamp":"2026-10-03T01:00:03.000Z","requestId":"t25-after","message":{"content":[{"type":"tool_use","id":"tool-x","name":"Write","input":{"file_path":"/tmp/110-234-567890/result.txt","content":"값 110-234-567890"}}]}}),
            said("2026-10-03T01:00:04.000Z", "계좌 110-234-567890 설정했습니다."),
            human("u2", "2026-10-03T01:01:00.000Z", "이제 다른 조회"),
            said("2026-10-03T01:01:01.000Z", "정상 조회 110-234-567890"),
            human("u3", "2026-10-03T01:02:00.000Z", "끝"),
        ];
        let mut st = FileState::fresh(sid.into(),0,0,false,false); st.primed = true;
        let mut closed = Vec::new(); let mut patch = SessionPatch::default(); let mut pos = 0;
        for line in lines { let raw=serde_json::to_vec(&line).unwrap(); feed(&mut st,pos,&raw,&mut closed,&mut patch); pos+=raw.len() as u64+1; }
        let mut rep = Report::default();
        for acc in &mut closed { ing.flush_turn(sid, acc, &mut rep); }
        let strings: Vec<String> = ing.conn.prepare("SELECT COALESCE(response_text,'') || COALESCE(understanding,'') || prompt_text FROM turn WHERE prompt_uuid IN ('u1','q1')").unwrap()
            .query_map([], |r|r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(strings.len(),2);
        for text in strings { assert!(!text.contains("110-234-567890"), "부모/답 카드 유출: {text}"); }
        let step: Vec<String> = ing.conn.prepare("SELECT COALESCE(s.name,'') || s.text FROM turn_step s JOIN turn t ON s.turn_id=t.id WHERE t.prompt_uuid IN ('u1','q1')").unwrap()
            .query_map([], |r|r.get(0)).unwrap().map(Result::unwrap).collect();
        for text in step { assert!(!text.contains("110-234-567890"), "과정 유출: {text}"); }
        let paths: Vec<String> = ing.conn.prepare("SELECT path FROM turn_file").unwrap().query_map([], |r|r.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(paths.iter().all(|p|!p.contains("110-234-567890")), "태그 재료/경로 유출: {paths:?}");
        let normal: String = ing.conn.query_row("SELECT response_text FROM turn WHERE prompt_uuid='u2'",[],|r|r.get(0)).unwrap();
        assert_eq!(normal,"정상 조회 110-234-567890", "다음 정상 요청은 덮어쓰지 않는다");
    }

    #[test]
    fn identical_masked_answers_keep_separate_echo_values() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        let sid="t25-separate-values"; let ing=ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)",params![sid]).unwrap();
        let qs=[Question { text:"계좌는?".into(),kind:QKind::Text,options:vec![],required:true,secret:true }];
        let a=compose_answer(&qs,&[Answer {text:Some("110-234-567890".into()),..Default::default()}]);
        let b=compose_answer(&qs,&[Answer {text:Some("220-345-678901".into()),..Default::default()}]);
        crate::prompt::remember_secrets(sid,&a); crate::prompt::remember_secrets(sid,&b);
        let lines=[human("a","2026-10-03T01:00:00.000Z",&crate::conoti::wrap_desk(&a)),said("2026-10-03T01:00:01.000Z","110-234-567890 설정"),
            human("b","2026-10-03T01:01:00.000Z",&crate::conoti::wrap_desk(&b)),said("2026-10-03T01:01:01.000Z","이전 조회 110-234-567890 · 이번 계좌 220-345-678901"),human("c","2026-10-03T01:02:00.000Z","끝")];
        let mut st=FileState::fresh(sid.into(),0,0,false,false); st.primed=true; let mut closed=Vec::new(); let mut patch=SessionPatch::default();
        for (i,l) in lines.iter().enumerate() {feed(&mut st,i as u64,&serde_json::to_vec(l).unwrap(),&mut closed,&mut patch);}
        for acc in &mut closed {ing.flush_turn(sid,acc,&mut Report::default());}
        let text:String=ing.conn.query_row("SELECT response_text FROM turn WHERE prompt_uuid='b'",[],|r|r.get(0)).unwrap();
        assert_eq!(text,"이전 조회 110-234-567890 · 이번 계좌 ●●●●");
    }

    #[test]
    fn codex_busy_sensitive_answer_masks_parent_and_reply() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        let sid="t25-codex-echo"; let ing=ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)",params![sid]).unwrap();
        let qs=[Question {text:"계좌는?".into(),kind:QKind::Text,options:vec![],required:true,secret:true}];
        let body=compose_answer(&qs,&[Answer {text:Some("110-234-567890".into()),..Default::default()}]);
        crate::prompt::remember_secrets(sid,&body);
        let event=|ty:&str, msg:&str, sec:i64|json!({"type":"event_msg","timestamp":format!("2026-10-03T01:00:{sec:02}.000Z"),"payload":{"type":ty,"message":msg}});
        let lines=[
            json!({"type":"session_meta","payload":{"id":sid,"cwd":"/tmp/fake","source":"cli"}}),
            json!({"type":"event_msg","timestamp":"2026-10-03T01:00:00.000Z","payload":{"type":"task_started","turn_id":"t1"}}),
            event("user_message","계속 작업",1),event("agent_message","먼저 살펴봅니다.",2),
            event("user_message",&crate::conoti::wrap_desk(&body),3),
            event("agent_message","계좌 110-234-567890 설정했습니다.",4),
            json!({"type":"event_msg","timestamp":"2026-10-03T01:00:05.000Z","payload":{"type":"task_complete","last_agent_message":"계좌 110-234-567890 설정했습니다."}}),
            json!({"type":"event_msg","timestamp":"2026-10-03T01:00:06.000Z","payload":{"type":"task_started","turn_id":"t2"}}),
        ];
        let mut st=FileState::fresh(sid.into(),0,0,false,true); st.primed=true; let mut closed=Vec::new(); let mut patch=SessionPatch::default();
        for (i,l) in lines.iter().enumerate() {cx::feed(&mut st,i as u64,&serde_json::to_vec(l).unwrap(),&mut closed,&mut patch);}
        assert_eq!(closed.len(),2,"부모와 작업 중 답");
        for acc in &mut closed {ing.flush_turn(sid,acc,&mut Report::default());}
        let strings:Vec<String>=ing.conn.prepare("SELECT COALESCE(response_text,'')||COALESCE(understanding,'')||prompt_text FROM turn").unwrap().query_map([],|r|r.get(0)).unwrap().map(Result::unwrap).collect();
        for text in strings {assert!(!text.contains("110-234-567890"),"Codex 부모/답 메아리 유출: {text}");}
        let steps:Vec<String>=ing.conn.prepare("SELECT text FROM turn_step").unwrap().query_map([],|r|r.get(0)).unwrap().map(Result::unwrap).collect();
        for text in steps {assert!(!text.contains("110-234-567890"),"Codex 과정 유출: {text}");}
    }

    // ── 재리뷰 재현(고치기 전에 실패를 확인한 시험) ─────────────────────────

    /// 답 카드에서 민감 답을 보낼 때 앱이 남기는 것(지금의 함수) → 보낸 답 글
    fn echo_send(ing: &Ingestor, sid: &str, qs: &[crate::prompt::Question], ans: &[crate::prompt::Answer]) -> String {
        let body = crate::prompt::compose_answer(qs, ans);
        crate::prompt::save_echo_rule(&ing.conn, sid, &body, qs).unwrap();
        body
    }

    /// 앱을 다시 켠 것처럼 — 메모리 사본을 비우고 수집기를 띄울 때처럼 DB 에서 규칙을 다시 읽는다(`Ingestor::new` 가 하는 일)
    fn echo_restart(ing: &Ingestor, sid: &str) {
        crate::prompt::forget_echo_rules(sid);
        crate::prompt::load_echo_rules(&ing.conn);
    }

    /// 대화 기록 줄을 처음부터 다시 읽어 DB 에 쓴다 — 열린 요청(첫 줄 오프셋부터) 재읽기 · PARSER_VERSION 백필과 같은 길
    fn echo_read(ing: &Ingestor, sid: &str, lines: &[Value]) {
        let mut st = FileState::fresh(sid.into(), 0, 0, false, false);
        st.primed = true;
        let (mut closed, mut patch) = (Vec::new(), SessionPatch::default());
        let mut pos = 0u64;
        for l in lines {
            let raw = serde_json::to_vec(l).unwrap();
            feed(&mut st, pos, &raw, &mut closed, &mut patch);
            pos += raw.len() as u64 + 1;
        }
        let mut rep = Report::default();
        for acc in &mut closed {
            ing.flush_turn(sid, acc, &mut rep);
        }
        if let Some(mut open) = st.open.take() {
            ing.flush_turn(sid, &mut open, &mut rep);
        }
    }

    /// 그 요청의 응답 · 이해 · 과정(이름 + 글) — 메아리가 남을 수 있는 칸 전부
    fn echo_columns(ing: &Ingestor, uuid: &str) -> Vec<String> {
        let (r, u): (Option<String>, Option<String>) = ing
            .conn
            .query_row("SELECT response_text, understanding FROM turn WHERE prompt_uuid = ?1", params![uuid], |x| Ok((x.get(0)?, x.get(1)?)))
            .unwrap();
        let mut out = vec![r.unwrap_or_default(), u.unwrap_or_default()];
        let mut st = ing.conn.prepare("SELECT COALESCE(s.name, '') || ' ' || s.text FROM turn_step s JOIN turn t ON s.turn_id = t.id WHERE t.prompt_uuid = ?1").unwrap();
        out.extend(st.query_map(params![uuid], |x| x.get::<_, String>(0)).unwrap().map(Result::unwrap));
        out
    }

    fn echo_tool(at: &str, id: &str, input: Value) -> Value {
        json!({"type":"assistant","timestamp":at,"requestId":format!("r-{at}"),"message":{"content":[{"type":"tool_use","id":id,"name":"Bash","input":input}],"usage":{"output_tokens":1}}})
    }

    fn echo_result(at: &str, id: &str, text: &str) -> Value {
        json!({"type":"user","timestamp":at,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":text}]}})
    }

    /// 조사가 붙은 메아리 — 응답 · 이해 · 과정(모델 글 · 도구 설명) 어디에도 원값이 남지 않는다(고치기 전에는 "…567890으로"·"…abc123로" 를 그대로 저장했다)
    #[test]
    fn particle_echo_is_masked_in_every_saved_column() {
        use crate::prompt::{Answer, QKind, Question};
        let sid = "t26-josa-db";
        let ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
        let qs = [
            Question { text: "계좌는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true },
            Question { text: "배포 키는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true },
        ];
        let ans = [Answer { text: Some("110-234-567890".into()), ..Default::default() }, Answer { text: Some("sk-live-abc123".into()), ..Default::default() }];
        let body = echo_send(&ing, sid, &qs, &ans);
        let lines = vec![
            human("u1", "2026-10-03T01:00:00.000Z", &crate::conoti::wrap_desk(&body)),
            said("2026-10-03T01:00:01.000Z", "계좌 110-234-567890으로 확인하겠습니다."),
            echo_tool("2026-10-03T01:00:02.000Z", "toolu_k", json!({"command":"deploy --key sk-live-abc123","description":"키 sk-live-abc123로 배포"})),
            echo_result("2026-10-03T01:00:03.000Z", "toolu_k", "sk-live-abc123을 썼습니다"),
            said("2026-10-03T01:00:04.000Z", "계좌 110-234-567890으로 설정했습니다. 키는 sk-live-abc123입니다."),
            human("u2", "2026-10-03T01:05:00.000Z", "다음"),
        ];
        echo_read(&ing, sid, &lines);
        let cols = echo_columns(&ing, "u1");
        let leaks: Vec<&String> = cols.iter().filter(|t| t.contains("110-234-567890") || t.contains("sk-live-abc123")).collect();
        assert!(leaks.is_empty(), "원값이 남은 칸: {leaks:?}");
        assert!(cols[0].contains("계좌 ●●●●으로 설정했습니다") && cols[0].contains("키는 ●●●●입니다"), "{}", cols[0]);
        assert!(cols[1].contains("●●●●으로 확인하겠습니다"), "이해: {}", cols[1]);
    }

    /// 세션의 마지막 요청은 다음 요청이 올 때까지 열린 채로 남아, 앱을 다시 켜면(`source_file.offset` = 그 요청의 첫 줄) 처음부터 다시 읽힌다.
    /// 고치기 전에는 기억(메모리)이 빈 채로 다시 써 이미 가린 응답·이해·과정을 원값으로 되돌렸다. `PARSER_VERSION` 을 올려 닫힌 요청을 다시 읽을 때도 같다
    #[test]
    fn reread_after_restart_keeps_echo_masked() {
        use crate::prompt::{Answer, QKind, Question};
        let sid = "t26-reread";
        let ing = ingestor();
        ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
        let qs = [Question { text: "계좌는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true }];
        let ans = [Answer { text: Some("110-234-567890".into()), ..Default::default() }];
        let body = echo_send(&ing, sid, &qs, &ans);
        let mut lines = vec![
            human("u1", "2026-10-03T01:00:00.000Z", &crate::conoti::wrap_desk(&body)),
            said("2026-10-03T01:00:01.000Z", "계좌 110-234-567890 로 확인하겠습니다."),
            echo_tool("2026-10-03T01:00:02.000Z", "toolu_e", json!({"command":"echo 110-234-567890"})),
            echo_result("2026-10-03T01:00:03.000Z", "toolu_e", "110-234-567890"),
            said("2026-10-03T01:00:04.000Z", "계좌 110-234-567890 로 정산을 설정했습니다."),
        ];
        let leak = |ing: &Ingestor| echo_columns(ing, "u1").into_iter().filter(|t| t.contains("110-234-567890")).collect::<Vec<_>>();
        // 처음 읽기 — 열린 요청(이 세션의 마지막 요청)
        echo_read(&ing, sid, &lines);
        assert!(leak(&ing).is_empty(), "처음 읽기: {:?}", leak(&ing));
        assert!(echo_columns(&ing, "u1")[0].contains("●●●●"));
        // 앱 재시작 — 기억이 빈 채로 열린 요청의 첫 줄부터 다시 읽는다
        echo_restart(&ing, sid);
        echo_read(&ing, sid, &lines);
        assert!(leak(&ing).is_empty(), "앱을 다시 켜고 열린 요청을 다시 읽어 원값으로 되돌렸다: {:?}", leak(&ing));
        // 재시작 뒤에 붙은 응답도 가린다
        lines.push(said("2026-10-03T01:00:09.000Z", "다시 확인: 110-234-567890 입니다."));
        echo_restart(&ing, sid);
        echo_read(&ing, sid, &lines);
        assert!(leak(&ing).is_empty(), "재시작 뒤 새 응답: {:?}", leak(&ing));
        // PARSER_VERSION 을 올린 뒤의 백필 — 닫힌 요청도 처음부터 다시 읽는다. 다음 정상 요청은 건드리지 않는다
        lines.push(human("u2", "2026-10-03T01:05:00.000Z", "다른 조회"));
        lines.push(said("2026-10-03T01:05:01.000Z", "정상 조회 110-234-567890"));
        lines.push(human("u3", "2026-10-03T01:06:00.000Z", "끝"));
        echo_restart(&ing, sid);
        echo_read(&ing, sid, &lines);
        assert!(leak(&ing).is_empty(), "다시 읽기(백필): {:?}", leak(&ing));
        let normal: String = ing.conn.query_row("SELECT response_text FROM turn WHERE prompt_uuid = 'u2'", [], |r| r.get(0)).unwrap();
        assert_eq!(normal, "정상 조회 110-234-567890", "관련 없는 다음 요청은 가리지 않는다");
    }

    /// 앱을 다시 켤 때(`Ingestor::new`) — 수집 규칙 판이 바뀌었으면 처음부터 다시 읽게(source_file 비움) 하고, DB 의 가림 규칙을
    /// 메모리 사본으로 읽는다. 규칙을 못 읽으면 `[민감]` 답 전부를 가리는 대체 동작이 되므로, 선택형 민감 답이 그대로 남는 것으로 규칙을 읽었음을 본다
    #[test]
    fn ingestor_start_loads_echo_rules_and_rereads_on_parser_bump() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        paths::set_data_dir_override(std::env::temp_dir().join(format!("aiinbox-t26-start-{}", std::process::id())));
        assert!(paths::has_data_dir_override(), "실제 데이터 폴더를 건드리지 않는다");
        let conn = Connection::open_in_memory().unwrap();
        db::migrate(&conn).unwrap();
        let sid = "t26-start";
        let qs = [
            Question { text: "계좌는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true },
            Question { text: "민감 선택은?".into(), kind: QKind::Single, options: vec!["옵션-123456".into(), "B".into()], required: true, secret: true },
        ];
        let ans = [Answer { text: Some("110-234-567890".into()), ..Default::default() }, Answer { choice: vec!["옵션-123456".into()], ..Default::default() }];
        let body = compose_answer(&qs, &ans);
        crate::prompt::save_echo_rule(&conn, sid, &body, &qs).unwrap();
        let stored: String = conn.query_row("SELECT numbers FROM echo_rule WHERE session_id = ?1", params![sid], |r| r.get(0)).unwrap();
        assert_eq!(stored, "[1]", "질문 번호만 — 값·답 글은 DB 에 없다");
        let dump: String = conn.query_row("SELECT session_id || body_key || numbers || created_at FROM echo_rule", [], |r| r.get(0)).unwrap();
        assert!(!dump.contains("110-234-567890") && !dump.contains("123456"));
        conn.execute("INSERT INTO source_file (path, session_id, size, mtime_ms, offset, skipped) VALUES ('/tmp/t26-none.jsonl', ?1, 10, 1, 5, 0)", params![sid]).unwrap();
        db::set_meta(&conn, "parser_version", "22").unwrap();
        crate::prompt::forget_echo_rules(sid); // 앱을 다시 켬 — 메모리 사본 없음
        let ing = Ingestor::new(conn);
        assert_eq!(db::get_meta(&ing.conn, "parser_version").as_deref(), Some(PARSER_VERSION));
        assert_eq!(ing.conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM source_file", [], |r| r.get(0)).unwrap(), 0, "처음부터 다시 읽는다");
        let mut t = "계좌 110-234-567890으로, 옵션-123456을 골랐습니다".to_string();
        crate::prompt::echo_source(&body).unwrap().redactor(sid).apply(&mut t);
        assert_eq!(t, "계좌 ●●●●으로, 옵션-123456을 골랐습니다", "규칙을 DB 에서 다시 읽었다");
    }

    /// Codex 기록도 다시 읽을 때 가림이 유지된다. 규칙이 없는 답 글(옛 판이 보냈거나 세션을 지운 뒤)은 `[민감]` 답 전부(선택형 포함)를,
    /// 규칙이 있으면 민감 표시를 켠 자유 입력 칸의 답만 가린다
    #[test]
    fn codex_reread_and_ruleless_answers_stay_masked() {
        use crate::prompt::{compose_answer, Answer, QKind, Question};
        let qs = [
            Question { text: "계좌는?".into(), kind: QKind::Text, options: vec![], required: true, secret: true },
            Question { text: "민감 선택은?".into(), kind: QKind::Single, options: vec!["옵션-123456".into(), "B".into()], required: true, secret: true },
        ];
        let ans = [Answer { text: Some("110-234-567890".into()), ..Default::default() }, Answer { choice: vec!["옵션-123456".into()], ..Default::default() }];
        let body = compose_answer(&qs, &ans);
        let event = |ty: &str, msg: &str, sec: i64| json!({"type":"event_msg","timestamp":format!("2026-10-03T01:00:{sec:02}.000Z"),"payload":{"type":ty,"message":msg}});
        let echo = "계좌 110-234-567890으로, 옵션-123456을 골랐습니다.";
        for (sid, with_rule, want) in [
            ("t26-codex-norule", false, "계좌 ●●●●으로, ●●●●을 골랐습니다."),
            ("t26-codex-rule", true, "계좌 ●●●●으로, 옵션-123456을 골랐습니다."),
        ] {
            let ing = ingestor();
            ing.conn.execute("INSERT INTO session (id) VALUES (?1)", params![sid]).unwrap();
            if with_rule {
                crate::prompt::save_echo_rule(&ing.conn, sid, &body, &qs).unwrap();
            }
            let lines = [
                json!({"type":"session_meta","payload":{"id":sid,"cwd":"/tmp/fake","source":"cli"}}),
                json!({"type":"event_msg","timestamp":"2026-10-03T01:00:00.000Z","payload":{"type":"task_started","turn_id":"t1"}}),
                event("user_message", &crate::conoti::wrap_desk(&body), 1),
                event("agent_message", echo, 2),
                json!({"type":"event_msg","timestamp":"2026-10-03T01:00:03.000Z","payload":{"type":"task_complete","last_agent_message":echo}}),
            ];
            for round in 0..2 {
                // 두 번째는 앱을 다시 켠 뒤 같은 줄을 처음부터 다시 읽는다(열린 Codex 요청)
                crate::prompt::forget_echo_rules(sid);
                crate::prompt::load_echo_rules(&ing.conn);
                let mut st = FileState::fresh(sid.into(), 0, 0, false, true);
                st.primed = true;
                let (mut closed, mut patch) = (Vec::new(), SessionPatch::default());
                for (i, l) in lines.iter().enumerate() {
                    cx::feed(&mut st, i as u64, &serde_json::to_vec(l).unwrap(), &mut closed, &mut patch);
                }
                for acc in closed.iter_mut().chain(st.open.as_mut()) {
                    ing.flush_turn(sid, acc, &mut Report::default());
                }
                let r: String = ing.conn.query_row("SELECT response_text FROM turn", [], |x| x.get(0)).unwrap();
                assert_eq!(r, want, "{sid} {round}회");
                let steps: Vec<String> = ing.conn.prepare("SELECT text FROM turn_step").unwrap().query_map([], |x| x.get(0)).unwrap().map(Result::unwrap).collect();
                assert!(steps.iter().all(|t| !t.contains("110-234-567890")), "{sid} {round}회 과정: {steps:?}");
            }
        }
    }

}
