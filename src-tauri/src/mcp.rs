//! `ai-inbox mcp` — Claude Code 가 띄우는 MCP stdio 서버(사용자 범위 등록 이름 [`SERVER`]). 도구 둘:
//! - `delegate_image{prompt, size?, out_name?, wait_sec?}` — 이미지 생성을 Conoti AI 앱을 거쳐 Codex 에 맡긴다(앱의 허용 창에서 사람이 허용해야 만든다 —
//!   사람이 PC 화면에서 켠 "항상 허용"(`image_auto`) 범위 안이면 허용 창 없이. 이 서버는 그 모드를 읽지도 켜지도 않는다).
//!   `wait_sec`(기본 110 · 최대 900 — 120초를 넘기면 Claude Code 가 그 호출을 백그라운드로 돌린다) 안에 끝나면 결과 파일 경로를 바로 돌려주고, 아니면 요청 ID 를 돌려준다 — 그 뒤 끝나면 앱이 이 세션에 결과 메시지를 넣는다.
//! - `image_status{id}` — 이 세션이 낸 요청만.
//!
//! 지키는 것
//! - 호출 세션은 **이 서버의 부모 프로세스(Claude Code)의 등록부**로 정한다(`session_cli::verified_caller` — 시작 시각 대조, 못 하면 `detect_caller`).
//!   모델이 넘기는 값으로 세션을 고르지 않는다 — 결과는 부탁한 그 세션에만 간다. Codex 가 띄운 경우는 받지 않는다(Codex 는 자체 이미지 도구가 있다).
//! - 앱이 꺼져 있으면(`prompts/app.json` 박동) 요청을 남기지 않고 바로 알린다.
//! - 이 서버는 요청 파일만 쓰고 결과 파일·세션 입력에는 손대지 않는다. 앱 내부 호출(`AI_INBOX_INTERNAL=1`)에서는 도구를 내놓지 않는다.
//!
//! 작업 위임(0.13.0 · `delegate_mcp`): 같은 서버가 `delegate_task`·`task_status`·`recommend_delegate` 를 **켠 방향에서만** 내놓는다 —
//! Claude Code 클라이언트는 Claude → Codex 가 켜져 있을 때, Codex 클라이언트(`clientInfo.name = codex-mcp-client`)는 Codex → Claude 가 켜져 있을 때.
//! Codex 클라이언트에는 이미지 도구를 내놓지 않는다(Codex 는 자체 이미지 도구가 있다).
//!
//! 등록·스킬: [`install_all`] 이 `claude mcp add --scope user` 로 등록(설정 파일을 직접 고치지 않는다 — Claude Code 가 수시로 다시 쓰는 파일)하고
//! Claude Code 스킬 `conoti-delegate-image`(원본 `src-tauri/skills/conoti-delegate-image/`, 표식 `.conoti-ai-skill`)를 둔다. 훅 설치·제거가 함께 부른다.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::image_job::{self, state};

pub const SERVER: &str = "conoti-ai";
/// 동기 대기 기본값 — Claude Code(2.1.296 실측)는 120초 넘게 도는 MCP 도구 호출을 백그라운드 작업으로 돌리고 턴을 끝낸다.
/// 그 안에서 끝나면 도구 응답으로, 아니면 pending 으로 돌아오고 결과는 앱이 그 세션에 넣는다(한 가지 길)
pub const WAIT_DEFAULT: u64 = 110;
pub const WAIT_MAX: u64 = 900;
/// 요청 파일을 앱이 이 안에 가져가지 않으면 거두고 실패로
const PICKUP_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(500);

const INSTRUCTIONS: &str = "Conoti AI 데스크톱 앱의 도구입니다. delegate_image 는 이미지(사진·일러스트·아이콘·목업 같은 비트맵) 생성을 \
앱을 거쳐 Codex(사용자의 ChatGPT 구독)에 맡깁니다. 사용자가 PC 의 Conoti AI 앱 허용 창에서 요청마다 허용해야 만들어지며, \
사용자가 PC 앱에서 '항상 허용'을 켜 둔 동안에는 그 범위의 요청이 허용 창 없이 진행될 수 있습니다(이 도구로는 그 모드를 켜거나 바꿀 수 없습니다). \
결과는 앱 데이터 폴더의 PNG 파일 경로로 옵니다. SVG·HTML·코드로 그릴 수 있는 것은 이 도구를 쓰지 마세요. 거절되면 같은 요청을 되풀이하지 마세요.";

fn tools() -> Value {
    json!([
        {
            "name": "delegate_image",
            "description": "Conoti AI 앱을 거쳐 Codex(ChatGPT 구독 사용량)에 이미지 생성을 맡긴다. PC 의 Conoti AI 앱에서 사용자가 이 요청을 허용해야 만든다 \
(사용자가 PC 앱에서 '항상 허용'을 켜 둔 동안에는 허용 창 없이 진행될 수 있다 — 이 도구에는 그 모드를 켜거나 우회하는 인자가 없다). \
wait_sec 안에 끝나면 결과 파일 경로(files)를 돌려주고, 아니면 id 를 돌려준다 — 끝나면 앱이 이 세션에 'Conoti AI 이미지 위임 결과' 메시지를 넣는다(image_status 로도 확인).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "만들 이미지 설명 — 대상·스타일·구도·색·글자 유무를 구체적으로. 비밀·개인정보 금지. 2,000자까지"},
                    "size": {"type": "string", "enum": image_job::SIZES, "description": "기본 auto"},
                    "out_name": {"type": "string", "description": "파일 이름(확장자 없이 · 영문·숫자·-·_ 40자). 기본 image"},
                    "wait_sec": {"type": "integer", "minimum": 0, "maximum": WAIT_MAX, "description": "결과를 기다릴 최대 초(기본 110 — 120초를 넘기면 Claude Code 가 이 호출을 백그라운드로 돌린다). 0 이면 요청만 하고 바로 돌아온다"}
                },
                "required": ["prompt"],
                "additionalProperties": false
            }
        },
        {
            "name": "image_status",
            "description": "delegate_image 로 낸 요청의 상태(pending·approved·running·done·failed·denied·expired)와 결과 파일. 이 세션이 낸 요청만 볼 수 있다.",
            "inputSchema": {
                "type": "object",
                "properties": {"id": {"type": "string", "description": "delegate_image 가 돌려준 요청 ID(16자)"}},
                "required": ["id"],
                "additionalProperties": false
            }
        }
    ])
}

// ── 호출 세션 · 앱 ────────────────────────────────────────────────────────────

/// (세션 ID, 확인됨) — Claude Code 세션만
pub fn caller() -> Option<(String, bool)> {
    use crate::session_cli::{detect_caller, verified_caller, Who};
    if let Who::Verified(s) = verified_caller() {
        return Some((s, true));
    }
    detect_caller().filter(|c| c.agent == "claude").map(|c| (c.id, false))
}

pub fn app_alive() -> bool {
    crate::prompt::read_app(&crate::prompt::dir())
        .is_some_and(|b| chrono::Utc::now().timestamp_millis() - b.at_ms < crate::prompt::APP_STALE_MS && crate::ingest::pid_alive(b.pid as i64))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ── 도구 ────────────────────────────────────────────────────────────────────

/// 도구가 쓰는 바깥 세계 — 시험은 임시 폴더·가짜 세션·가짜 앱을 넣는다
pub struct Ctx {
    pub dir: PathBuf,
    pub caller: Option<(String, bool)>,
    pub app_alive: bool,
}

fn text_result(v: Value, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": v.to_string()}], "isError": is_error})
}

fn err(msg: &str) -> Value {
    text_result(json!({"error": msg}), true)
}

/// 요청을 내고 기다린다. `cancel` 이 참이 되면(도구 호출 취소) 바로 돌아온다
pub fn delegate(ctx: &Ctx, args: &Value, cancel: &AtomicBool) -> Value {
    let prompt = args.get("prompt").and_then(Value::as_str).unwrap_or("");
    if let Err(e) = image_job::check_prompt(prompt) {
        return err(e);
    }
    let size = match image_job::check_size(args.get("size").and_then(Value::as_str)) {
        Ok(s) => s,
        Err(e) => return err(e),
    };
    let out_name = match image_job::clean_name(args.get("out_name").and_then(Value::as_str)) {
        Ok(s) => s,
        Err(e) => return err(e),
    };
    let wait = Duration::from_secs(args.get("wait_sec").and_then(Value::as_u64).unwrap_or(WAIT_DEFAULT).min(WAIT_MAX));
    let Some((sid, verified)) = ctx.caller.clone() else {
        return err("이 도구를 부른 Claude Code 세션을 확인하지 못했습니다");
    };
    if !ctx.app_alive {
        return err("Conoti AI 앱이 꺼져 있어 요청할 수 없습니다 — 앱을 켠 뒤 다시 요청하세요");
    }
    if !image_job::enabled_in(&ctx.dir) {
        return err("Conoti AI 설정에서 이미지 위임을 꺼 두었습니다");
    }
    let id = image_job::new_id();
    let req = image_job::Req { v: 1, id: id.clone(), session_id: sid, verified, prompt: prompt.trim().to_string(), size, out_name, at: now_ms() };
    if let Err(e) = image_job::submit(&ctx.dir, &req) {
        let _ = e;
        return err("요청 파일을 쓰지 못했습니다");
    }
    wait_for(ctx, &id, wait, cancel)
}

fn wait_for(ctx: &Ctx, id: &str, wait: Duration, cancel: &AtomicBool) -> Value {
    let start = Instant::now();
    let mut picked = false;
    loop {
        if let Some(j) = image_job::read_job(&ctx.dir, id) {
            picked = true;
            if state::terminal(&j.state) {
                let mut v = image_job::tool_result(&j);
                if image_job::claim(&ctx.dir, id, "tool") {
                    // 이 응답이 결과 전달이다 — 앱은 세션에 따로 넣지 않는다
                } else {
                    v["note"] = json!("결과 메시지도 이 세션에 따로 전달됩니다");
                }
                return text_result(v, j.state != state::DONE);
            }
            if start.elapsed() >= wait || cancel.load(Ordering::SeqCst) {
                let mut v = image_job::tool_result(&j);
                v["note"] = json!(if j.state == state::PENDING {
                    "PC 의 Conoti AI 앱에서 사용자의 허용을 기다리는 중입니다. 끝나면 앱이 이 세션에 결과 메시지를 넣습니다(세션이 꺼져 있으면 앱 알림). image_status 로도 확인할 수 있습니다"
                } else {
                    "만드는 중입니다. 끝나면 앱이 이 세션에 결과 메시지를 넣습니다. image_status 로도 확인할 수 있습니다"
                });
                return text_result(v, false);
            }
        } else if !picked && start.elapsed() >= PICKUP_WAIT.min(wait.max(PICKUP_WAIT)) {
            // 앱이 가져가지 않았다 — 내 요청을 거둔다(이미 가져갔으면 지우기가 실패하고 계속 기다린다)
            if std::fs::remove_file(image_job::req_path(&ctx.dir, id)).is_ok() {
                return err("Conoti AI 앱이 요청을 받지 못했습니다 — 앱이 켜져 있는지 확인하세요");
            }
            picked = true;
        }
        if cancel.load(Ordering::SeqCst) && !picked {
            let _ = std::fs::remove_file(image_job::req_path(&ctx.dir, id));
            return err("취소됨");
        }
        std::thread::sleep(POLL);
    }
}

pub fn image_status(ctx: &Ctx, args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_str).unwrap_or("");
    if !image_job::valid_id(id) {
        return err("요청 ID 형식 오류");
    }
    let Some((sid, _)) = ctx.caller.clone() else {
        return err("이 도구를 부른 Claude Code 세션을 확인하지 못했습니다");
    };
    match image_job::read_job(&ctx.dir, id) {
        Some(j) if j.session_id == sid => {
            let mut v = image_job::tool_result(&j);
            // 끝난 결과를 여기서 받았으면 앱이 세션에 따로 넣지 않게 잡는다(이미 넣었으면 알린다)
            if state::terminal(&j.state) && !image_job::claim(&ctx.dir, id, "tool") && image_job::claimed_by(&ctx.dir, id).as_deref() == Some("push") {
                v["note"] = json!("결과 메시지도 이 세션에 따로 전달됩니다");
            }
            text_result(v, false)
        }
        _ => err("이 세션의 요청이 아닙니다"),
    }
}

// ── stdio JSON-RPC ─────────────────────────────────────────────────────────────

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, msg: &Value) {
    if let Ok(mut o) = out.lock() {
        let _ = writeln!(o, "{msg}");
        let _ = o.flush();
    }
}

/// 요청 하나 → 바로 낼 응답(도구 호출은 None — 스레드가 따로 낸다)
pub fn handle_simple(msg: &Value, internal: bool) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let id = msg.get("id").cloned()?;
    Some(match method {
        "initialize" => {
            let version = msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18").to_string();
            json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS
            }})
        }
        "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
        "tools/list" => json!({"jsonrpc": "2.0", "id": id, "result": {"tools": if internal { json!([]) } else { tools() }}}),
        "tools/call" => return None,
        _ => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}),
    })
}

/// 이 클라이언트에 보일 도구 — 내부 호출이면 없음. Codex 클라이언트는 Codex → Claude 작업 위임만(켜져 있을 때),
/// Claude Code 는 (이미지 위임이 켜져 있으면) 이미지 도구 + (Claude → Codex 가 켜져 있으면) 작업 위임 도구 — 같은 등록을 둘이 쓰므로 꺼진 쪽은 싣지 않는다
pub fn tools_for(internal: bool, codex_client: bool, flags: &crate::delegate_job::Flags, image_on: bool) -> Value {
    tools_for_nest(internal, false, codex_client, flags, image_on)
}

/// [`tools_for`] — 위임받은 실행이 다시 맡길 수 있게 앱이 이 서버를 붙였으면(`nest`) 내부 호출이라도 그 방향의 위임 도구만(이미지 도구 없음)
pub fn tools_for_nest(internal: bool, nest: bool, codex_client: bool, flags: &crate::delegate_job::Flags, image_on: bool) -> Value {
    use crate::delegate_policy::Agent;
    if internal && nest {
        let from = if codex_client { Agent::Codex } else { Agent::Claude };
        return json!(if flags.on_for(from) { crate::delegate_mcp::tools(from) } else { Vec::new() });
    }
    if internal {
        return json!([]);
    }
    if codex_client {
        return json!(if flags.codex { crate::delegate_mcp::tools(Agent::Codex) } else { Vec::new() });
    }
    let mut v = if image_on { tools().as_array().cloned().unwrap_or_default() } else { Vec::new() };
    if flags.claude {
        v.extend(crate::delegate_mcp::tools(Agent::Claude));
    }
    Value::Array(v)
}

pub fn run() {
    let internal = crate::llm::is_internal_env();
    // 위임받은 실행이 다시 맡길 수 있게 앱이 붙인 서버인가(내부 호출 + 깊이·작업 ID 환경)
    let nest = if internal { crate::delegate_mcp::nest_from_env() } else { None };
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let calls: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> = Arc::new(Mutex::new(HashMap::new()));
    // 작업 위임: 클라이언트가 Codex 인가(initialize 에서) · 이 서버 프로세스의 표 · 이 서버가 낸 요청 ID(Codex 의 상태 조회 묶음)
    let codex_client = Arc::new(AtomicBool::new(false));
    let owner = crate::relay::hex(&crate::relay::random::<8>());
    let owned: Arc<Mutex<std::collections::HashSet<String>>> = Arc::new(Mutex::new(std::collections::HashSet::new()));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "initialize" {
            let name = msg.pointer("/params/clientInfo/name").and_then(Value::as_str);
            codex_client.store(name == Some(crate::delegate_mcp::CODEX_CLIENT), Ordering::SeqCst);
        }
        if method == "tools/list" {
            if let Some(id) = msg.get("id").cloned() {
                let flags = crate::delegate_job::flags_in(&crate::delegate_job::jobs_dir());
                let list = tools_for_nest(internal, nest.is_some(), codex_client.load(Ordering::SeqCst), &flags, image_job::enabled_in(&image_job::jobs_dir()));
                send(&out, &json!({"jsonrpc": "2.0", "id": id, "result": {"tools": list}}));
                continue;
            }
        }
        if msg.get("method").and_then(Value::as_str) == Some("notifications/cancelled") {
            if let Some(rid) = msg.pointer("/params/requestId") {
                if let Some(f) = calls.lock().ok().and_then(|m| m.get(&rid.to_string()).cloned()) {
                    f.store(true, Ordering::SeqCst);
                }
            }
            continue;
        }
        if let Some(mut reply) = handle_simple(&msg, internal && nest.is_none()) {
            if method == "initialize" && codex_client.load(Ordering::SeqCst) {
                reply["result"]["instructions"] = json!(crate::delegate_mcp::INSTRUCTIONS_CODEX);
            }
            send(&out, &reply);
            continue;
        }
        let Some(id) = msg.get("id").cloned() else { continue };
        if msg.get("method").and_then(Value::as_str) != Some("tools/call") {
            continue;
        }
        let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("").to_string();
        let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = calls.lock() {
            m.insert(id.to_string(), flag.clone());
        }
        let (out2, calls2) = (out.clone(), calls.clone());
        let (codex, owner2, owned2, nest2) = (codex_client.load(Ordering::SeqCst), owner.clone(), owned.clone(), nest.clone());
        std::thread::spawn(move || {
            let result = if internal && (nest2.is_none() || !crate::delegate_mcp::is_task_tool(&name)) {
                err("앱 내부 호출에서는 쓸 수 없습니다")
            } else if crate::delegate_mcp::is_task_tool(&name) {
                use crate::delegate_mcp as dm;
                let dir = crate::delegate_job::jobs_dir();
                let cwd = std::env::current_dir().unwrap_or_default();
                let caller = if nest2.is_some() {
                    dm::nest_caller(codex, dm::parent_name().as_deref())
                } else {
                    dm::resolve_caller(codex, dm::parent_name().as_deref(), if codex { None } else { caller() })
                };
                let ctx = dm::Ctx {
                    flags: crate::delegate_job::flags_in(&dir),
                    dir,
                    caller,
                    app_alive: app_alive(),
                    internal_cwd: crate::paths::is_internal_cwd(&cwd.to_string_lossy()),
                    cwd,
                    home: dirs::home_dir(),
                    owner: owner2,
                    rec: &dm::rec_now,
                    nest: nest2,
                };
                match name.as_str() {
                    "delegate_task" => dm::delegate_task(&ctx, &args, &flag, &owned2),
                    "task_status" => dm::task_status(&ctx, &args, &owned2, &flag),
                    _ => dm::recommend(&ctx, &args),
                }
            } else if codex {
                // Codex 클라이언트에는 이미지 도구를 내놓지 않는다(목록에도 없다) — 부모 사슬로 Claude 세션을 잘못 잡지 않게 여기서 거절
                err("Codex 세션에서는 이 도구를 쓸 수 없습니다")
            } else {
                let ctx = Ctx { dir: image_job::jobs_dir(), caller: caller(), app_alive: app_alive() };
                match name.as_str() {
                    "delegate_image" => delegate(&ctx, &args, &flag),
                    "image_status" => image_status(&ctx, &args),
                    _ => err("모르는 도구"),
                }
            };
            if let Ok(mut m) = calls2.lock() {
                m.remove(&id.to_string());
            }
            // 취소된 호출에는 응답하지 않는다(규격)
            if !flag.load(Ordering::SeqCst) {
                send(&out2, &json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
        });
    }
}

// ── 등록(Claude Code 사용자 범위) ───────────────────────────────────────────────

/// Claude Code 의 사용자 범위 MCP 등록 파일 — `CLAUDE_CONFIG_DIR` 가 있으면 그 안, 아니면 홈의 `.claude.json`(`rename.rs` 와 같은 규칙)
pub fn claude_json_path() -> PathBuf {
    match std::env::var("CLAUDE_CONFIG_DIR") {
        Ok(d) if !d.trim().is_empty() => PathBuf::from(d).join(".claude.json"),
        _ => dirs::home_dir().unwrap_or_default().join(".claude.json"),
    }
}

/// 실행 파일 이름이 이 앱의 것인가(경로는 달라도)
fn is_our_exe(cmd: &str) -> bool {
    let base = cmd.rsplit(['/', '\\']).next().unwrap_or(cmd).to_ascii_lowercase();
    base == "ai-inbox" || base == "ai-inbox.exe"
}

/// 등록 상태: installed(지금 실행 파일) · stale(이 앱의 다른 경로) · foreign(같은 이름의 남의 것) · absent · error(파일을 못 읽음)
pub fn reg_status_at(path: &Path, exe: &str) -> &'static str {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return "absent",
        Err(_) => return "error",
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { return "error" };
    let Some(e) = v.get("mcpServers").and_then(|m| m.get(SERVER)) else { return "absent" };
    let cmd = e.get("command").and_then(Value::as_str).unwrap_or("");
    let ours_args = e.get("args").and_then(Value::as_array).is_some_and(|a| a.len() == 1 && a[0].as_str() == Some("mcp"));
    if !(ours_args && is_our_exe(cmd)) {
        return "foreign";
    }
    let same = if cfg!(windows) { cmd.replace('\\', "/").eq_ignore_ascii_case(&exe.replace('\\', "/")) } else { cmd == exe };
    if same {
        "installed"
    } else {
        "stale"
    }
}

/// `claude` CLI 를 부르는 쪽 — 시험은 가짜
pub trait Cli {
    /// 성공 여부. None = CLI 없음·시간 초과
    fn run(&self, args: &[String]) -> Option<bool>;
}

pub struct ClaudeCli;

impl Cli for ClaudeCli {
    fn run(&self, args: &[String]) -> Option<bool> {
        let mut c = crate::deliver::claude_cmd().ok()?;
        c.args(args).env(crate::llm::INTERNAL_ENV, "1");
        c.stdin(std::process::Stdio::null());
        crate::deliver::output_within(c, Duration::from_secs(40)).map(|o| o.status.success())
    }
}

fn add_args(exe: &str) -> Vec<String> {
    ["mcp", "add", "--scope", "user", SERVER, "--", exe, "mcp"].map(String::from).to_vec()
}

fn remove_args() -> Vec<String> {
    ["mcp", "remove", "--scope", "user", SERVER].map(String::from).to_vec()
}

/// 등록한다(이미 지금 경로면 그대로 · 이 앱의 옛 경로면 지우고 다시 · 남의 것이면 손대지 않음)
pub fn register_with(path: &Path, exe: &str, cli: &dyn Cli) -> &'static str {
    match reg_status_at(path, exe) {
        "installed" => return "installed",
        "foreign" => return "foreign",
        "error" => return "error",
        "stale" if cli.run(&remove_args()).is_none() => return "no_tool",
        _ => {}
    }
    match cli.run(&add_args(exe)) {
        None => "no_tool",
        Some(_) => match reg_status_at(path, exe) {
            "installed" => "installed",
            _ => "error",
        },
    }
}

/// 이 앱의 등록만 지운다(지금 경로 · 이 앱의 다른 경로)
pub fn unregister_with(path: &Path, exe: &str, cli: &dyn Cli) -> &'static str {
    match reg_status_at(path, exe) {
        "installed" | "stale" => match cli.run(&remove_args()) {
            None => "no_tool",
            Some(_) => match reg_status_at(path, exe) {
                "absent" => "absent",
                _ => "error",
            },
        },
        s => s,
    }
}

// ── 스킬(Claude Code 전용) ──────────────────────────────────────────────────────

pub const SKILL_NAME: &str = "conoti-delegate-image";
/// 원본을 바꾸면 올린다(설치한 사람의 사본을 다시 쓴다)
pub const SKILL_VERSION: u32 = 3;
const SKILL_MD: &str = include_str!("../skills/conoti-delegate-image/SKILL.md");

fn skill_dir(claude_dir: &Path) -> PathBuf {
    claude_dir.join("skills").join(SKILL_NAME)
}

pub fn skill_status_at(claude_dir: Option<&Path>) -> &'static str {
    let Some(c) = claude_dir else { return "no_tool" };
    match crate::skill::owned(&skill_dir(c)) {
        None => "absent",
        Some(true) => "installed",
        Some(false) => "foreign",
    }
}

pub fn skill_install_at(claude_dir: Option<&Path>) -> &'static str {
    let Some(c) = claude_dir else { return "no_tool" };
    let dir = skill_dir(c);
    if crate::skill::owned(&dir) == Some(false) {
        return "foreign";
    }
    let md = SKILL_MD.replace("{{SERVER}}", SERVER);
    if crate::skill::write_if_changed(&dir.join("SKILL.md"), &md, false).is_err()
        || crate::skill::write_if_changed(&dir.join(crate::skill::MARKER), &format!("{SKILL_VERSION}\n"), false).is_err()
    {
        return "error";
    }
    "installed"
}

pub fn skill_remove_at(claude_dir: Option<&Path>) -> &'static str {
    let Some(c) = claude_dir else { return "no_tool" };
    let dir = skill_dir(c);
    match crate::skill::owned(&dir) {
        None => "absent",
        Some(false) => "foreign",
        Some(true) => {
            for rel in ["SKILL.md", crate::skill::MARKER] {
                let _ = std::fs::remove_file(dir.join(rel));
            }
            let _ = std::fs::remove_dir(&dir);
            "absent"
        }
    }
}

// ── 묶음(훅 설치·제거·설정 켜기/끄기가 부른다) ─────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ImageInstall {
    /// MCP 등록: installed · stale · foreign · absent · no_tool · error
    pub mcp: &'static str,
    pub skill: &'static str,
    /// 설정에서 켜 두었나
    pub enabled: bool,
}

fn claude_dir_present() -> Option<PathBuf> {
    Some(crate::paths::claude_dir()).filter(|d| d.is_dir())
}

pub fn status() -> ImageInstall {
    ImageInstall {
        mcp: reg_status_at(&claude_json_path(), &crate::install::exe_string()),
        skill: skill_status_at(claude_dir_present().as_deref()),
        enabled: image_job::enabled_in(&image_job::jobs_dir()),
    }
}

/// 등록 + 스킬(Claude Code 가 있을 때만 · 설정에서 꺼 두었으면 하지 않는다)
pub fn install_all() -> ImageInstall {
    let Some(c) = claude_dir_present() else { return status() };
    if !image_job::enabled_in(&image_job::jobs_dir()) {
        return status();
    }
    let _ = register_with(&claude_json_path(), &crate::install::exe_string(), &ClaudeCli);
    let _ = skill_install_at(Some(&c));
    status()
}

pub fn uninstall_all() -> ImageInstall {
    // 같은 서버를 작업 위임(Claude → Codex)도 쓴다 — 그쪽이 켜져 있으면 등록은 두고 이미지 스킬만 뺀다
    if !crate::delegate_job::flags_in(&crate::delegate_job::jobs_dir()).claude {
        let _ = unregister_with(&claude_json_path(), &crate::install::exe_string(), &ClaudeCli);
    }
    let _ = skill_remove_at(claude_dir_present().as_deref());
    status()
}

/// 훅 제거·앱 제거 때 — 이미지·작업 위임의 이 앱 등록·스킬을 모두 뺀다(Claude Code 등록 · 두 스킬 · Codex 등록·스킬)
/// 작업 위임의 두 방향 표식도 끈다(다시 켜려면 설정에서 — 앱이 저절로 다시 등록하지 않는다)
pub fn uninstall_everything() -> ImageInstall {
    let dir = crate::delegate_job::jobs_dir();
    for f in [crate::delegate_job::ON_CLAUDE, crate::delegate_job::ON_CODEX] {
        let _ = crate::delegate_job::set_flag_in(&dir, f, false);
    }
    crate::delegate_mcp::uninstall_claude();
    crate::delegate_mcp::uninstall_codex();
    uninstall_all()
}

/// 등록된 실행 파일 경로(우리 등록이든 아니든)
pub fn registered_command(path: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.get("mcpServers")?.get(SERVER)?.get("command")?.as_str().map(str::to_string)
}

/// 앱이 켜질 때 — 훅을 설치해 둔 사람에게 **한 번만** 등록·스킬을 더한다(표식 `image-jobs/.installed-once`; 그 뒤 사용자가 지웠으면 다시 넣지 않는다).
/// 이 앱의 옛 경로 등록은 **그 실행 파일이 사라졌을 때만** 지금 경로로 옮긴다(훅 경로 이행 M2 와 같은 정책 — 다른 위치의 살아 있는 사본에서 빼앗지 않는다).
/// 개발 빌드·데이터 폴더를 바꾼 진단 실행은 아무것도 하지 않는다(`rename::startup_fixes` 와 같은 조건)
pub fn startup(hooks_installed: bool) {
    if cfg!(debug_assertions) || crate::paths::has_data_dir_override() {
        return;
    }
    let dir = image_job::jobs_dir();
    let mark = dir.join(".installed-once");
    let path = claude_json_path();
    let exe = crate::install::exe_string();
    let dead = registered_command(&path).is_some_and(|c| !Path::new(&c).exists());
    if reg_status_at(&path, &exe) == "stale" && dead && image_job::enabled_in(&dir) {
        let _ = register_with(&path, &exe, &ClaudeCli);
    }
    if crate::skill::owned(&claude_dir_present().map(|c| skill_dir(&c)).unwrap_or_default()) == Some(true) {
        let _ = skill_install_at(claude_dir_present().as_deref());
    }
    if hooks_installed && !mark.exists() && image_job::enabled_in(&dir) {
        let st = install_all();
        if st.mcp == "installed" {
            crate::paths::ensure_private_dir(&dir);
            let _ = crate::prompt::write_atomic(&mark, b"1\n");
        }
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
