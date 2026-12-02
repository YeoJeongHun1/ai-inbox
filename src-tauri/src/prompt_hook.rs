//! `ai-inbox permit` — Claude Code `PermissionRequest` 훅(0.12.0). 허용 확인 창과 질문 도구(AskUserQuestion) 창이 뜨는 순간 불린다.
//!
//! 하는 일: 요청 파일 `prompts/<id>.req.json`(id · nonce · digest · 인자 원문, 600)을 쓰고, 앱이 사람의 결정을 응답 파일로 줄 때까지 기다린다.
//! 결정이 오면 nonce·digest 가 맞을 때만 Claude Code 에 답을 출력한다:
//! ```json
//! {"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}
//! {"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"…"}}}
//! {"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow","updatedInput":{<원래 칸 바이트 그대로>,"answers":{"질문 문구":"답"}}}}}
//! {"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow","updatedPermissions":<입력 permission_suggestions 바이트 그대로>}}}
//! ```
//! [답하지 않겠습니다](앱 응답 `decision: "decline"`)는 허용 확인·질문 도구 모두 위 deny 꼴에 `must::DECLINE_NOTE` 를 싣는다.
//! 🚨 **그 밖의 모든 경우엔 아무것도 출력하지 않고 0 으로 끝난다** — 앱이 꺼져 있음 · 설정 대기 시간 0 · 시간 초과 · 세션 종료 ·
//! 터미널에서 먼저 답함 · 업데이트 중 · 깨지거나 꾸민 응답 · 모르는 입력 · 패닉. 빈 출력은 Claude Code 가 "훅이 결정하지 않음"으로 보고
//! 기존 확인 창을 그대로 띄운다(공식 문서 hooks · PermissionRequest). 그래서 **자동 허용 경로가 없다** — 허용은 사람이 누른 응답 파일에서만 나온다.
//! `interrupt`·명령 고쳐 쓰기는 만들지 않는다. 질문 도구의 `questions` 는 받은 바이트를 그대로 되돌린다
//! (Claude Code 가 원래 질문과 다르면 거절한다 — 실행 파일 2.1.288 의 `changed_shown_field`).
//! **"항상 허용"(0.14.0, `prompt_always`)**: `updatedPermissions` 는 앱이 짓지 않는다 — 이 훅이 입력으로 받은 `permission_suggestions`
//! 바이트(터미널 확인 창의 "Yes, and don't ask again" 줄이 적용하는 목록)를 요청 파일에 싣고, 응답의 `always` 가 **그 바이트의 digest** 이고
//! 꼴(`prompt_always::parse`)이 맞고 인자를 읽을 수 있을 때만 그 바이트를 그대로 낸다. 모드 바꾸기도 그 목록에 setMode 가 있을 때만(앱이 더하지 않는다).
//! 위험 등급 C 도 낸다(0.14.0 — 앱이 경고 · 한 번 더 확인 · 폰은 범위 3 으로 가른 뒤 사람이 고른 것).
//! **[허용하고 모드 바꾸기](세션 제어, 0.14.0 — `session_ctl`)**: 응답의 `mode`(권한 모드 이름 하나)를 닫힌 목록에서 확인한 뒤 이 훅이
//! `{"behavior":"allow","updatedPermissions":[{"type":"setMode","mode":"<이름>","destination":"session"}]}` 를 짓는다(앱·폰은 규칙 글을 싣지 않는다).
//!
//! 기다리는 시간은 앱이 `prompts/app.json` 에 적어 둔 설정(`prompt::AppBeat::hook_wait`): 본 에이전트의 요청은 모드와 상관없이 길게(1~12시간, 기본 12시간 —
//! 2.1.296 실측: default·acceptEdits·bypassPermissions 모두 확인 창이 터미널에 함께 떠 있다). 하위 에이전트의 요청도 기본("앱·폰 먼저")은 같은 긴 대기 —
//! 비동기 하위 에이전트는 그동안 터미널 창이 뜨지 않으므로 카드가 그렇게 안내하고([터미널에서 답하기]를 누르면 이 훅이 빈 출력으로 끝나 창이 뜬다)
//! 재알림이 이어진다. "터미널 먼저"로 두면 비동기·모르는 하위 에이전트는 짧게(0~2분, 기본 30초), 자리 비움이면 30분. 기다리는 동안 10초마다 설정을 다시 읽어
//! 줄어든 대기를 따른다. 네트워크·DB 를 쓰지 않는다(파일만). 앱이 띄운 모델 호출(`AI_INBOX_INTERNAL=1`·`llm-scratch/`)에서는 즉시 끝난다.
//!
//! 독립 리뷰 반영: (1) 인자는 앱과 **같은 함수**(`prompt::read_canonical`)로 같은 표준 바이트를 읽을 수 있을 때만 받는다 — `RawValue` 로는
//! 받아지지만 앱이 읽지 못하는 인자(짝 없는 서로게이트·깊이 초과)가 카드에 `null` 로 보이고 [허용]이 되던 일. (2) 대화형이 확실한 진입점(`cli`)에서만
//! 기다린다(`entry::classify` — 대기 훅과 같은 판별) — `-p`·SDK 는 훅 결과를 기다린 뒤 거부하므로 최대 12시간 멈췄다. `--bg`·데몬·모르는 모드는 30초까지.
//! (9) 이 요청의 번호·nonce·digest 를 아는 응답인데 받을 수 없는 답이면 기다리지 않고 끝내며 `rejected` 를 남긴다(앱이 "전달되지 않음"으로 고친다).
//!
//! 2.1.288 실행 파일과 대조: 실제 PermissionRequest 입력은 공통 칸(session_id · transcript_path · cwd · permission_mode · agent_id ·
//! agent_type …) + tool_name · tool_input · permission_suggestions · mcp_server 뿐이고 **`tool_use_id` 가 없다** — 터미널 선처리는 대화 기록에서
//! 같은 도구·같은 인자의 호출을 찾아 판정한다(`prompt::transcript_snapshot`·`terminal_check`). 훅 환경에서 `CLAUDE_CODE_SESSION_KIND` 는 지워지고
//! `CLAUDE_CODE_SESSION_ATTENDED`·`CLAUDE_PID` 가 남는다(`suspect`). 입력 어디에든 중복 키가 있거나 요청 파일이 앱의 읽기 상한을 넘으면 받지 않는다.
//!
//! 2.1.289 실행 파일과 대조: 2.1.289 는 권한 확인·훅에 보정된 입력(zod 로 다시 읽은 값 + Read·Edit·Write·NotebookEdit 경로를 작업 폴더 기준
//! 절대 경로로 — `backfillObservableInput`)을 넘긴다 — 기록의 호출과는 `prompt::same_call` 로 맞춘다. 기다리는 동안의 판정은 새로 붙은 줄만 읽는
//! `prompt::TerminalWatch`, 같은 인자의 미처리 호출이 둘 이상이면(늦게 기록된 형제 호출 포함) 판정하지 않는다. 하위 에이전트 요청은 그 하위
//! 에이전트의 기록(`<세션 폴더>/subagents/agent-<id>.jsonl`)으로 같은 판정을 한다(동기 하위 에이전트는 터미널 창이 함께 떠 있다).
//! 2.1.296 실행 파일: 비동기(`isAsync`) 하위 에이전트만 확인 창을 띄우기 전에 이 훅을 끝까지 기다린다(`awaitAutomatedChecksBeforeDialog`).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{json, Value};

use crate::prompt::{self, AppBeat, Req, Res};

/// 입력 상한 — 넘으면 다루지 않는다(기존 창)
const MAX_INPUT: u64 = 8 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(250);
/// 거부할 때 Claude 에게 보이는 말
pub const DENY_MESSAGE: &str = "사용자가 Conoti AI 앱에서 거부했습니다.";

#[derive(Deserialize)]
struct Input {
    hook_event_name: String,
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    permission_mode: Option<String>,
    tool_name: String,
    tool_input: Box<RawValue>,
    #[serde(default)]
    transcript_path: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    agent_type: Option<String>,
    /// Claude Code 가 준 "항상 허용" 제안 목록(2.1.296 — 터미널 창의 "Yes, and don't ask again" 줄이 적용하는 것) — 바이트 그대로
    #[serde(default)]
    permission_suggestions: Option<Box<RawValue>>,
}

/// 객체의 칸을 순서대로, 값은 받은 바이트 그대로
struct RawFields(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for RawFields {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = RawFields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("객체")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<RawFields, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, Box<RawValue>>()? {
                    out.push((k, v));
                }
                Ok(RawFields(out))
            }
        }
        d.deserialize_map(V)
    }
}

fn raw_fields(raw: &str) -> Option<Vec<(String, Box<RawValue>)>> {
    serde_json::from_str::<RawFields>(raw).ok().map(|f| f.0)
}

/// 질문 도구가 이 훅이 답할 수 있는 꼴인가 — 질문 1~12개 · 문구(서로 다름) · 선택지 라벨(답 값 상한 `prompt::ask_value_ok` 안) · 선택형만
/// (확장 폼의 글·숫자 칸은 터미널로). 이미 답이 실린 입력(`answers` 등)이면 다루지 않는다(Claude Code 가 덮어쓰기를 거절한다).
/// 선택지가 답 값 상한보다 길면 앱이 그 값을 보내도 `decide` 가 버리므로 처음부터 받지 않는다
fn ask_shape_ok(fields: &[(String, Box<RawValue>)]) -> bool {
    if fields.iter().any(|(k, _)| matches!(k.as_str(), "answers" | "annotations" | "response" | "followUp")) {
        return false;
    }
    let Some((_, qs)) = fields.iter().find(|(k, _)| k == "questions") else { return false };
    let Ok(Value::Array(qs)) = serde_json::from_str::<Value>(qs.get()) else { return false };
    if qs.is_empty() || qs.len() > prompt::MAX_QUESTIONS {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    qs.iter().all(|q| {
        let text = q.get("question").and_then(Value::as_str).unwrap_or("");
        let kind_ok = q.get("kind").is_none_or(|k| k.as_str() == Some("choice"));
        let opts = q.get("options").and_then(Value::as_array);
        let opts_ok = opts.is_some_and(|o| !o.is_empty() && o.len() <= prompt::MAX_OPTIONS && o.iter().all(|x| x.get("label").and_then(Value::as_str).is_some_and(prompt::ask_value_ok)));
        !text.trim().is_empty() && kind_ok && opts_ok && seen.insert(text.to_string())
    })
}

/// 이 요청을 앱이 받을까 — `allow`(허용 확인) · `choice`(질문 도구) · None(기존 창 — 계획 승인 등)
fn classify(tool_name: &str, raw_input: &str) -> Option<&'static str> {
    match tool_name {
        "AskUserQuestion" => raw_fields(raw_input).filter(|f| ask_shape_ok(f)).map(|_| "choice"),
        // 계획 승인은 updatedInput 과 함께여야 하고(문서) 지원 범위 밖 — 터미널에서
        "ExitPlanMode" => None,
        "" => None,
        _ => Some("allow"),
    }
}

fn output(decision: Value) -> String {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}}).to_string()
}

/// 질문 도구의 `updatedInput` — 원래 칸을 받은 바이트·순서 그대로 + `answers`
fn updated_input(raw_input: &str, answers: &serde_json::Map<String, Value>) -> Option<String> {
    let fields = raw_fields(raw_input)?;
    let mut s = String::from("{");
    for (k, v) in &fields {
        s.push_str(&serde_json::to_string(k).ok()?);
        s.push(':');
        s.push_str(v.get());
        s.push(',');
    }
    s.push_str("\"answers\":");
    s.push_str(&serde_json::to_string(answers).ok()?);
    s.push('}');
    Some(s)
}

/// 앱의 응답 → 출력. `Ok(None)` = 아무것도 출력하지 않음(터미널에서 답하기). `Err` = 받지 않는 응답(버리고 계속 기다린다):
/// 번호·nonce·digest 불일치 · 모르는 결정 · 허용 확인에 답 · 질문에 답 없음 · 원래 질문에 없는 문구 · 글/배열이 아닌 값 · 한 개 고름에 배열
pub fn decide(req: &Req, res: &Res, raw_input: &str) -> Result<Option<String>, &'static str> {
    if res.v != 1 || res.id != req.id {
        return Err("번호");
    }
    if res.nonce != req.nonce {
        return Err("nonce");
    }
    if res.digest != req.digest {
        return Err("digest");
    }
    if let Some(m) = &res.mode {
        return mode_output(req, res, m);
    }
    if let Some(d) = &res.always {
        return always_output(req, res, d);
    }
    match (req.kind.as_str(), res.decision.as_str(), &res.answers) {
        (_, "pass", None) => Ok(None),
        ("allow", "allow", None) => Ok(Some(output(json!({"behavior": "allow"})))),
        ("allow", "deny", None) => Ok(Some(output(json!({"behavior": "deny", "message": DENY_MESSAGE})))),
        // [답하지 않겠습니다] — 허용 확인·질문 도구 모두 거부로, 고정 문구 한 줄(`must::DECLINE_NOTE` — 본문 물음에 보내는 말과 같은 글)
        ("allow" | "choice", "decline", None) => Ok(Some(output(json!({"behavior": "deny", "message": crate::must::DECLINE_NOTE})))),
        ("choice", "allow", Some(answers)) if !answers.is_empty() => {
            let fields = raw_fields(raw_input).ok_or("입력")?;
            let qs = fields.iter().find(|(k, _)| k == "questions").and_then(|(_, v)| serde_json::from_str::<Value>(v.get()).ok()).ok_or("입력")?;
            let qs = qs.as_array().ok_or("입력")?;
            for (text, v) in answers {
                let q = qs.iter().find(|q| q.get("question").and_then(Value::as_str) == Some(text.as_str())).ok_or("없는 질문")?;
                let multi = q.get("multiSelect").and_then(Value::as_bool) == Some(true);
                let n_opts = q.get("options").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                let ok = match v {
                    Value::String(s) => prompt::ask_value_ok(s),
                    Value::Array(a) => multi && !a.is_empty() && a.len() <= n_opts + 1 && a.iter().all(|x| x.as_str().is_some_and(prompt::ask_value_ok)),
                    _ => false,
                };
                if !ok {
                    return Err("답 형식");
                }
            }
            let ui = updated_input(raw_input, answers).ok_or("입력")?;
            Ok(Some(format!(
                "{{\"hookSpecificOutput\":{{\"hookEventName\":\"PermissionRequest\",\"decision\":{{\"behavior\":\"allow\",\"updatedInput\":{ui}}}}}}}"
            )))
        }
        _ => Err("결정"),
    }
}

/// "항상 허용" 응답 → 출력. `req` 는 **이 훅이 메모리에 쥔 요청**(요청 파일을 다시 읽지 않는다) — 그 `suggestions` 는 이 훅이 표준입력으로 받은
/// 바이트다. 응답이 고를 수 있는 것은 그 바이트 전체를 쓸지뿐(digest 일치)이고, 규칙·모드는 앱이 보탤 수 없다. 허용 확인 · 허용 결정 · 답 없음 ·
/// 꼴이 맞음 · 인자를 읽을 수 있음일 때만(위험 등급은 앱이 가른다 — 등급 C 는 경고와 함께 사람이 고른다)
fn always_output(req: &Req, res: &Res, d: &str) -> Result<Option<String>, &'static str> {
    if req.kind != "allow" || res.decision != "allow" || res.answers.is_some() {
        return Err("항상 허용");
    }
    let raw = req.suggestions.as_deref().ok_or("항상 허용")?;
    if crate::prompt_always::parse(raw).is_none() || d != crate::prompt_always::digest(raw) {
        return Err("항상 허용");
    }
    prompt::read_canonical(&req.canonical).ok_or("항상 허용")?;
    Ok(Some(format!(
        "{{\"hookSpecificOutput\":{{\"hookEventName\":\"PermissionRequest\",\"decision\":{{\"behavior\":\"allow\",\"updatedPermissions\":{raw}}}}}}}"
    )))
}

/// [허용하고 모드 바꾸기](세션 제어, 0.14.0) 응답 → 출력. 앱이 보낸 것은 모드 **이름 하나**뿐이고, 이 훅이 닫힌 목록
/// (`session_ctl::CLAUDE_MODES`)에서 고른 이름으로 `[{"type":"setMode","mode":…,"destination":"session"}]` 를 **스스로 짓는다** —
/// 저장 위치는 늘 이 세션(설정 파일에 남지 않음) · 규칙(addRules 등)은 이 길로 낼 수 없다. 허용 확인 · 허용 결정 · 답 없음 ·
/// "항상 허용" 없음 · 인자를 읽을 수 있음일 때만. bypassPermissions 는 Claude Code 가 그 세션에서 쓸 수 있을 때만 받는다(아니면 무시하고 허용만)
fn mode_output(req: &Req, res: &Res, mode: &str) -> Result<Option<String>, &'static str> {
    if req.kind != "allow" || res.decision != "allow" || res.answers.is_some() || res.always.is_some() {
        return Err("모드");
    }
    let m = crate::session_ctl::CLAUDE_MODES.iter().find(|x| **x == mode).ok_or("모드")?;
    prompt::read_canonical(&req.canonical).ok_or("모드")?;
    Ok(Some(output(json!({
        "behavior": "allow",
        "updatedPermissions": [{"type": "setMode", "mode": m, "destination": "session"}],
    }))))
}

/// 훅이 쓰는 바깥 세계(시험이 바꾼다)
pub struct Env<'a> {
    pub dir: PathBuf,
    /// Claude Code 프로세스(`CLAUDE_PID`) — 사라지면 세션이 끝난 것
    pub claude_pid: Option<i64>,
    pub alive: &'a dyn Fn(i64) -> bool,
    pub now_ms: &'a dyn Fn() -> i64,
    pub sleep: &'a dyn Fn(Duration),
    /// 앱 업데이트 중(대기 훅과 같은 멈춤 표식 — 실행 파일을 쥐지 않게)
    pub paused: &'a dyn Fn() -> bool,
    pub hook_pid: u32,
    /// `CLAUDE_CODE_ENTRYPOINT` — 대화형이 확실한 값(`cli`)에서만 기다린다(`entry::classify`)
    pub entry: Option<String>,
    /// `CLAUDE_CODE_SESSION_ATTENDED` — Claude Code 가 훅마다 넣는다("0" = `--bg`·데몬·데몬 작업자·팀원 에이전트)
    pub attended: Option<String>,
    /// CLAUDE_PID에 해당하는 등록부. 시험은 가짜 등록부만 읽는다.
    pub registry_dir: PathBuf,
}

/// 확인 창을 띄울 수 없는 실행일 수 있는 신호 — `--bg`·데몬 세션 · 모르는 권한 모드(하위 에이전트의 대기는 `AppBeat::hook_wait` 가 따로 다룬다).
/// `--bg`·데몬은 훅 환경의 `CLAUDE_CODE_SESSION_ATTENDED=0`(2.1.288 — 지워지는 SESSION_KIND 대신) 또는 `CLAUDE_PID` 의 세션 등록부 kind 로 안다.
/// 하위 에이전트가 동기인지 비동기인지는 입력에 없다 — 그 하위 에이전트의 메타 파일(`prompt::agent_shape`)로 안다(백그라운드 하위 에이전트는
/// 이 훅이 끝나야 확인 창이 뜬다 · `AppBeat::hook_wait`). 표준입력이 터미널인지는 쓰지 않는다(훅은 늘 파이프다)
fn suspect(env: &Env, input: &Input) -> bool {
    if crate::entry::unattended(env.attended.as_deref()) {
        return true;
    }
    let background = env.claude_pid.filter(|p| *p > 0 && (env.alive)(*p)).and_then(|pid| {
        let bytes = std::fs::read(env.registry_dir.join(format!("{pid}.json"))).ok()?;
        let v = prompt::unique_json(&bytes)?;
        if v.get("pid").and_then(Value::as_i64) != Some(pid) || v.get("sessionId").and_then(Value::as_str) != Some(input.session_id.as_str()) { return None; }
        Some(crate::entry::background_kind(v.get("kind").and_then(Value::as_str)))
    }).unwrap_or(false);
    // 하위 에이전트는 여기서 가르지 않는다 — `AppBeat::hook_wait` 가 짧은 대기(자리 비움이면 30분)로 따로 다룬다
    background || !prompt::known_mode(input.permission_mode.as_deref())
}

fn app_alive(beat: &AppBeat, now_ms: i64, alive: &dyn Fn(i64) -> bool) -> bool {
    now_ms - beat.at_ms <= prompt::APP_STALE_MS && now_ms + 5_000 >= beat.at_ms && alive(beat.pid as i64)
}

fn end(dir: &Path, id: &str, reason: &str) {
    for k in ["req", "res"] {
        let _ = std::fs::remove_file(prompt::file(dir, id, k));
    }
    let e = prompt::End { v: 1, id: id.to_string(), reason: reason.to_string() };
    if let Ok(b) = serde_json::to_vec(&e) {
        let _ = prompt::write_atomic(&prompt::file(dir, id, "end"), &b);
    }
}

/// 훅 한 번 — 입력 바이트 → 출력(없으면 None = 기존 창)
pub fn handle(raw: &[u8], env: &Env) -> Option<String> {
    if raw.len() as u64 > MAX_INPUT { return None; }
    prompt::unique_json(raw)?;
    let input: Input = serde_json::from_slice(raw).ok()?;
    if input.hook_event_name != "PermissionRequest" || !crate::channel::valid_session_id(&input.session_id) {
        return None;
    }
    if crate::paths::is_internal_cwd(&input.cwd) || (env.paused)() {
        return None;
    }
    // 확인 창을 띄울 수 없는 실행(`-p`·SDK 등)이거나 그런지 모르는 진입점이면 기다리지 않는다 — Claude Code 는 그 경로에서
    // 훅 결과를 기다린 뒤에야 거부하므로 앱이 켜져 있으면 최대 대기 시간만큼 멈췄다. 대기 훅(`wake`)과 같은 판별 함수
    if crate::entry::classify(env.entry.as_deref()) != crate::entry::Entry::Interactive {
        return None;
    }
    let raw_input = input.tool_input.get();
    let kind = classify(&input.tool_name, raw_input)?;
    // 앱이 카드에 보일 인자는 이 표준 바이트를 앱과 **같은 함수**로 읽은 것이다 — 읽지 못하면(짝 없는 서로게이트 · 깊이 초과 · 객체 아님 · 중복 키)
    // 카드가 실제 명령을 보일 수 없으니 받지 않는다(`null` 로 보이는 카드에서 허용되던 일)
    let parsed = prompt::read_canonical(&prompt::canonical(kind, &input.tool_name, raw_input, &input.cwd, &input.session_id, ""))?;
    // 앱이 떠 있어야 기다린다 — 꺼져 있으면 바로 기존 창(auto 모드에서도 터미널이 늦어지지 않는다 · 대화 기록도 읽지 않는다)
    let beat = prompt::read_app(&env.dir)?;
    let now = (env.now_ms)();
    if !app_alive(&beat, now, env.alive) {
        return None;
    }
    let sus = suspect(env, &input);
    // 하위 에이전트: 입력의 `transcript_path` 는 부모 기록이다 — 그 하위 에이전트의 기록·메타 파일(동기·비동기)을 옆 폴더에서 찾는다.
    // 꼴이 다르면 기록 없음(터미널 선답을 판정하지 않음) · 모름(막는 쪽)
    let (transcript, agent_shape) = match input.agent_id.as_deref() {
        None => (input.transcript_path.clone(), None),
        Some(a) => match input.transcript_path.as_deref().and_then(|t| prompt::agent_files(t, &input.session_id, a)) {
            Some((log, meta)) => (Some(log.to_string_lossy().into_owned()), prompt::agent_shape(&meta)),
            None => (None, None),
        },
    };
    let asker = prompt::Asker::of(input.agent_id.as_deref(), agent_shape.as_deref());
    let wait = beat.hook_wait(sus, asker);
    if wait <= 0 {
        return None;
    }
    // 터미널에서 먼저 답했는지 볼 기준 — 실제 입력에 `tool_use_id` 가 없어 대화 기록에서 같은 도구·같은 인자의 호출을 찾는다.
    // 하위 에이전트의 기록이 아직 없으면(막 시작한 하위 에이전트) 이후 줄은 모두 요청 뒤의 것이다 — 길이 0 에서 본다
    let (transcript_start, tool_use_id) =
        match prompt::transcript_snapshot(transcript.as_deref(), &input.session_id, input.agent_id.as_deref(), &input.tool_name, &parsed.input, &parsed.cwd, now) {
            (None, _) if input.agent_id.is_some() && transcript.as_deref().is_some_and(|p| !Path::new(p).exists()) => (Some(0), String::new()),
            s => s,
        };
    let canonical = prompt::canonical(kind, &input.tool_name, raw_input, &input.cwd, &input.session_id, &tool_use_id);
    prompt::read_canonical(&canonical)?;
    // "항상 허용" 제안 — 허용 확인이고 앱이 받는 꼴일 때만 바이트 그대로 싣는다(아니면 카드에 선택지가 없다 · 허용·거부는 그대로)
    let suggestions = input
        .permission_suggestions
        .as_deref()
        .map(RawValue::get)
        .filter(|r| kind == "allow" && crate::prompt_always::parse(r).is_some())
        .map(str::to_string);
    let id = crate::relay::hex(&crate::relay::random::<16>());
    let nonce = crate::relay::hex(&crate::relay::random::<32>());
    let mut req = Req {
        v: 1,
        digest: prompt::digest_of(&canonical),
        id: id.clone(),
        nonce,
        canonical,
        kind: kind.to_string(),
        session_id: input.session_id.clone(),
        tool_name: input.tool_name.clone(),
        tool_use_id,
        mode: input.permission_mode.clone(),
        cwd: input.cwd.clone(),
        transcript_path: transcript,
        transcript_start,
        agent_id: input.agent_id.clone(),
        agent_type: input.agent_type.clone(),
        agent_shape,
        hook_pid: env.hook_pid,
        claude_pid: env.claude_pid,
        created_ms: now,
        expires_ms: now + wait * 1000,
        suggestions,
    };
    if let Some(parent) = env.dir.parent() {
        crate::paths::ensure_private_dir(parent);
    }
    crate::paths::ensure_private_dir(&env.dir);
    let bytes = serde_json::to_vec(&req).ok()?;
    if bytes.len() > prompt::MAX_REQUEST_BYTES { return None; }
    prompt::write_atomic(&prompt::file(&env.dir, &id, "req"), &bytes).ok()?;
    let (out, reason) = wait_for(&mut req, raw_input, sus, env);
    end(&env.dir, &id, reason);
    out
}

/// 응답이 이 요청의 것인가(번호·nonce·digest) — 아니면 남이 꾸민 것으로 보고 버린 뒤 계속 기다린다
fn ours(req: &Req, res: &Res) -> bool {
    res.id == req.id && res.nonce == req.nonce && res.digest == req.digest
}

/// 앱의 결정을 기다린다 → (출력, 끝난 까닭). 10초마다 앱의 설정을 다시 읽어 대기 끝 시각을 앞당긴다(늘리지는 않는다)
fn wait_for(req: &mut Req, raw_input: &str, sus: bool, env: &Env) -> (Option<String>, &'static str) {
    // 대화 기록은 처음에 꼬리를, 그 뒤엔 새로 붙은 줄만 읽는다(매초 1 MiB 를 다시 풀지 않게)
    let mut watch = prompt::TerminalWatch::default();
    // 다시 쓸 때도 앱의 읽기 상한 안에서만(넘으면 앱이 꾸민 요청으로 보고 지운다 — 처음 쓸 때와 같은 검사)
    let rewrite = |req: &Req| {
        if let Ok(b) = serde_json::to_vec(req).map_err(drop).and_then(|b| if b.len() <= prompt::MAX_REQUEST_BYTES { Ok(b) } else { Err(()) }) {
            let _ = prompt::write_atomic(&prompt::file(&env.dir, &req.id, "req"), &b);
        }
    };
    let mut last_look = i64::MIN;
    let mut last_reread = req.created_ms;
    loop {
        if let Some(r) = prompt::read_res(&env.dir, &req.id) {
            match r {
                Ok(res) if ours(req, &res) => match decide(req, &res, raw_input) {
                    Ok(out) => {
                        // 내보내기 직전 — 터미널에서 이미 답했으면(manual 모드는 창이 함께 떠 있다) 늦은 답을 내지 않는다
                        if watch.check(req).0 {
                            return (None, "elsewhere");
                        }
                        return (out, if res.decision == "pass" { "pass" } else { "answered" });
                    }
                    // 이 요청의 번호·nonce·digest 를 아는 쪽(앱)이 보냈는데 받을 수 없는 답 — 내지 않고 끝낸다. 앱은 "답이 전달되지 않았습니다"로
                    // 고친다(`prompt::finalize` — 화면만 "처리됨"이 되고 훅은 계속 기다리던 일)
                    Err(_) => return (None, "rejected"),
                },
                // 깨졌거나 꾸민 응답 — 버리고 계속 기다린다(사람이 다시 누를 수 있다)
                _ => {
                    let _ = std::fs::remove_file(prompt::file(&env.dir, &req.id, "res"));
                }
            }
        }
        let now = (env.now_ms)();
        let Some(beat) = prompt::read_app(&env.dir).filter(|b| app_alive(b, now, env.alive)) else {
            return (None, "app_gone");
        };
        if now.saturating_sub(last_reread) >= prompt::REREAD_MS {
            last_reread = now;
            // 자리 비움을 끄거나 대기 시간을 줄였으면 이미 기다리는 훅도 따른다
            let until = req.created_ms + beat.hook_wait(sus, req.asker()) * 1000;
            if until < req.expires_ms {
                req.expires_ms = until;
                rewrite(req);
            }
        }
        if env.claude_pid.is_some_and(|p| !(env.alive)(p)) {
            return (None, "gone");
        }
        if (env.paused)() {
            return (None, "paused");
        }
        if now.saturating_sub(last_look) >= 1000 {
            last_look = now;
            let (done, call) = watch.check(req);
            if done {
                return (None, "elsewhere");
            }
            // 요청 뒤에 기록된 호출을 찾았으면 요청 파일에 남긴다 — 앱이 "터미널 답을 확인할 수 없음" 안내를 거두고(`PromptView.terminal_untracked`),
            // 훅이 먼저 죽어도 앱이 같은 호출로 판정한다
            if req.tool_use_id.is_empty() {
                if let Some(id) = call {
                    req.tool_use_id = id;
                    rewrite(req);
                }
            }
        }
        if now >= req.expires_ms {
            return (None, "expired");
        }
        (env.sleep)(POLL);
    }
}

/// 훅 진입점 — 늘 0 으로 끝난다(PermissionRequest 는 종료 코드 2 를 따르지 않는다 · 0 아닌 종료도 "결정 안 함"이지만 깔끔하게)
pub fn run() -> i32 {
    if crate::llm::is_internal_env() {
        return 0;
    }
    // 패닉이면 메시지 없이 0 — 확인 창이 그대로 뜬다(hook.rs 와 같다)
    std::panic::set_hook(Box::new(|_| std::process::exit(0)));
    let mut raw = Vec::new();
    if std::io::stdin().take(MAX_INPUT + 1).read_to_end(&mut raw).is_err() || raw.len() as u64 > MAX_INPUT {
        return 0;
    }
    let claude_pid = std::env::var("CLAUDE_PID").ok().and_then(|p| p.trim().parse::<i64>().ok()).filter(|p| *p > 0);
    let now = || chrono::Utc::now().timestamp_millis();
    let sleep = |d: Duration| std::thread::sleep(d);
    let (entry, attended) = crate::entry::from_env();
    let env = Env {
        dir: prompt::dir(),
        claude_pid,
        alive: &crate::ingest::pid_alive,
        now_ms: &now,
        sleep: &sleep,
        paused: &crate::wake::update_paused,
        hook_pid: std::process::id(),
        entry,
        attended,
        registry_dir: crate::paths::registry_dir(),
    };
    if let Some(out) = handle(&raw, &env) {
        let mut so = std::io::stdout().lock();
        let _ = so.write_all(out.as_bytes());
        let _ = so.write_all(b"\n");
        let _ = so.flush();
    }
    0
}

#[cfg(test)]
#[path = "prompt_hook_tests.rs"]
mod tests;
