//! Codex 요청자 확인(기록 대조, 0.14.0) — 작업 위임 결과 알림의 "이 요청 = 이 Codex 대화" 묶기.
//!
//! Codex 는 MCP 서버에 대화(스레드) ID 를 넘기지 않는다(실측). 대신 대화 기록(rollout)에 MCP 호출이 **끝난 순간**
//! `event_msg`/`item_completed`/`McpToolCall` 한 줄을 남기고, 그 줄에 `thread_id`·서버·도구·결과 글·끝난 시각이 함께 있다.
//! 수집기(`ingest_codex`)가 읽은 그 줄을 넘기면 여기서 **여섯 조건이 모두 맞을 때만** 묶는다:
//! 1. 서버가 이 앱(`mcp::SERVER`, 밑줄 꼴도 같게) · 도구 `delegate_task` · 완료이고 오류 아님
//! 2. 결과 글이 JSON 이고 `id` 가 요청 ID 꼴 · 그 요청이 있고 Codex 가 낸 것 — **요청을 만든 호출만** 근거다
//!    (`task_status` 는 인자에 남의 ID 를 넣을 수 있어 근거로 쓰지 않는다). 결과의 `state` 로는 거르지 않는다 — 허용이 빠르면 `delegate_task` 가
//!    바로 `done` 으로 돌아온다(실측 — 그때는 도구가 결과를 가져가 넣을 일이 없지만 묶음은 같다)
//! 3. 시각: 호출 시작 − 5초 ≤ MCP 서버가 요청 파일을 쓴 시각 ≤ 호출 끝 + 5초(시작 칸이 없는 줄은 끝 − 걸린 시간)
//! 4. 작업 폴더: 요청에 실린 MCP 서버의 작업 폴더(전체 경로) = 그 턴의 작업 폴더
//! 5. 하위 에이전트·앱 내부 실행 스레드가 아니고, 줄의 스레드 = 그 기록 파일의 스레드(포크로 복사된 줄 제외)
//! 6. 유일: 같은 ID 를 다른 스레드에서 보면 묶음을 충돌로 바꾸고(다시 묶지 않음) 알림을 넣지 않는다
//!
//! 묶음 파일 `<데이터>/delegate-jobs/<id>.bind.json` 은 배타 생성(완성된 임시 파일을 하드 링크)이고 앱(수집기)만 쓴다 — MCP 서버·모델이 쓰는 길이 없다.
//! **묶음은 결과 알림에만 쓴다**: 허용 창의 "확인 안 됨" 표시 · 폰 · 항상 허용 판단은 그대로다(묶기는 요청이 끝난 뒤에야 되므로 허용 시점에 없다).
//! "받았는지"(`seen`)는 그 스레드 기록에 작업 위임 머리말과 `#<id>` 가 든 사용자 말이 생겼는지로 본다 — Codex 가 그 글로 **턴을 시작했다**는 것까지만 증명한다.
//! `~/.codex` 에는 쓰지 않는다(이미 수집 중인 기록만 읽는다). 감사 기록에는 ID · 스레드 앞 6자 · 사유 코드만 남긴다(글·경로 없음).

use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::delegate_job::{self, Job};
use crate::image_job::notify;

pub const SUFFIX: &str = ".bind.json";
/// 시각 대조 여유(양쪽)
pub const SLACK_MS: i64 = 5_000;
/// 묶기 근거가 되는 도구(요청을 만든 호출)
pub const TOOL: &str = "delegate_task";
/// Codex 터미널(TUI)의 `session_meta.originator`(0.152~0.160 실측) — 결과 알림은 이 대화에만 넣는다.
/// 데스크톱 앱 대화(`Codex Desktop`)·`codex exec`·모르는 값은 대기열을 가져가는지 확인 전이라 넣지 않는다
pub const ORIGIN_TUI: &str = "codex-tui";
pub const BOUND: &str = "bound";
pub const CONFLICT: &str = "conflict";
/// 한 번 읽기에서 모아 둘 최대 수(기록 하나가 비정상적으로 많아도 메모리를 쓰지 않게)
pub const MAX_PER_READ: usize = 32;
/// 첫 줄(session_meta)을 읽을 최대 바이트 — 기본 지침이 들어 있어 길다
const META_MAX: u64 = 4 * 1024 * 1024;

/// 수집기가 본 이 앱의 `delegate_task` 호출 한 줄 — 묶기에 필요한 칸만(인자·결과 글 전문은 들고 다니지 않는다)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// `payload.thread_id`
    pub thread: String,
    pub turn: String,
    pub server: String,
    pub tool: String,
    /// `status = completed` ∧ `result.isError = false`
    pub ok: bool,
    /// 결과 글(JSON)의 `id` — 요청 ID 꼴일 때만
    pub result_id: Option<String>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    /// 그 턴의 작업 폴더(`turn_context.cwd` — 수집기가 채운다)
    pub cwd: Option<String>,
}

/// 기록 파일 첫 줄(`session_meta`)에서 본 것
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub id: Option<String>,
    pub originator: Option<String>,
    pub subagent: bool,
    pub cwd: Option<String>,
}

/// 묶음 파일
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Bind {
    pub v: u32,
    pub id: String,
    /// `bound` · `conflict`(같은 ID 를 다른 스레드에서 봄 — 넣지 않음)
    pub state: String,
    #[serde(default)]
    pub thread: String,
    #[serde(default)]
    pub turn: String,
    #[serde(default)]
    pub originator: String,
    /// 묶은 시각
    pub at: i64,
    /// 근거 — 지금은 `rollout`(기록 대조)뿐
    pub how: String,
}

impl Bind {
    /// 결과 알림을 넣을 수 있는 묶음인가 — 묶였고 Codex 터미널 대화
    pub fn pushable(&self) -> bool {
        self.state == BOUND && self.originator == ORIGIN_TUI && crate::channel::valid_session_id(&self.thread)
    }

    /// 넣지 않는 까닭(`push_note` 코드) — 넣을 수 있으면 None
    pub fn hold_reason(&self) -> Option<&'static str> {
        if self.state != BOUND {
            Some("conflict")
        } else if self.originator != ORIGIN_TUI {
            Some(if self.originator == "Codex Desktop" { "desktop" } else { "origin" })
        } else if !crate::channel::valid_session_id(&self.thread) {
            Some("thread")
        } else {
            None
        }
    }
}

/// 이 앱의 MCP 서버 이름인가 — 기록의 `item.server` 는 등록 이름(하이픈) 그대로다(0.162.1 실측). 밑줄 꼴은 코드 모드 JS 안 이름에만 나오고
/// 기록에 남는다는 근거는 없다 — 다른 판 대비로만 같게 본다(해롭지 않다: 같은 앱의 이름)
pub fn ours(server: &str) -> bool {
    server == crate::mcp::SERVER || server == crate::mcp::SERVER.replace('-', "_")
}

fn i64_of(v: &Value, k: &str) -> Option<i64> {
    v.get(k).and_then(Value::as_i64).filter(|x| *x > 0)
}

/// 기록 한 줄이 이 앱의 `delegate_task` 호출이면 그 칸들(아니면 None — 다른 서버·도구·형식은 보지 않는다)
pub fn call_of(line: &Value) -> Option<Call> {
    if line.get("type").and_then(Value::as_str) != Some("event_msg") {
        return None;
    }
    let p = line.get("payload")?;
    if p.get("type").and_then(Value::as_str) != Some("item_completed") {
        return None;
    }
    let item = p.get("item")?;
    if item.get("type").and_then(Value::as_str) != Some("McpToolCall") {
        return None;
    }
    let server = item.get("server").and_then(Value::as_str)?;
    let tool = item.get("tool").and_then(Value::as_str)?;
    if !ours(server) || tool != TOOL {
        return None;
    }
    let result = item.get("result");
    let is_error = result.and_then(|r| r.get("isError")).and_then(Value::as_bool).unwrap_or(true);
    let ok = item.get("status").and_then(Value::as_str) == Some("completed") && !is_error;
    let text = result
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|c| c.get("type").and_then(Value::as_str) == Some("text")))
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str);
    let result_id = text
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        .filter(|id| delegate_job::valid_id(id));
    let end_ms = i64_of(p, "completed_at_ms");
    // 시작 칸은 판에 따라 없다(옛 기록 82건 중 4건에만 · 0.162.1 은 있음) — 없으면 끝 − 걸린 시간(`duration{secs,nanos}`, 늘 있음)
    let dur_ms = item.get("duration").and_then(|d| {
        let s = d.get("secs").and_then(Value::as_i64)?;
        let n = d.get("nanos").and_then(Value::as_i64).unwrap_or(0);
        (s >= 0 && (0..1_000_000_000).contains(&n)).then_some(s.saturating_mul(1000).saturating_add(n / 1_000_000))
    });
    let start_ms = i64_of(p, "started_at_ms").or_else(|| Some(end_ms? - dur_ms?));
    Some(Call {
        thread: p.get("thread_id").and_then(Value::as_str).unwrap_or("").to_string(),
        turn: p.get("turn_id").and_then(Value::as_str).unwrap_or("").to_string(),
        server: server.to_string(),
        tool: tool.to_string(),
        ok,
        result_id,
        start_ms,
        end_ms,
        cwd: None,
    })
}

/// 사용자 말(머리말을 뗀 작업 위임 결과 본문)에 든 `#<요청 ID>` — 받았는지 판정용(최대 4개)
pub fn ids_in(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, _) in body.match_indices('#') {
        let Some(cand) = body.get(i + 1..i + 17) else { continue };
        let after = body.as_bytes().get(i + 17).copied();
        if delegate_job::valid_id(cand) && !after.is_some_and(|b| b.is_ascii_alphanumeric()) && !out.iter().any(|x| x == cand) {
            out.push(cand.to_string());
            if out.len() >= 4 {
                break;
            }
        }
    }
    out
}

/// 기록 파일 첫 줄 — 수집기가 앞부분을 이미 지나 읽는 중이어도(앱을 다시 켠 뒤 이어 읽기) 대화 종류를 알 수 있게 파일에서 직접
pub fn meta_of(path: &Path) -> Meta {
    let Ok(f) = std::fs::File::open(path) else { return Meta::default() };
    let mut line = Vec::new();
    if std::io::BufReader::new(f.take(META_MAX)).read_until(b'\n', &mut line).is_err() {
        return Meta::default();
    }
    let Ok(v) = serde_json::from_slice::<Value>(&line) else { return Meta::default() };
    if v.get("type").and_then(Value::as_str) != Some("session_meta") {
        return Meta::default();
    }
    let p = v.get("payload").cloned().unwrap_or(Value::Null);
    let s = |k: &str| p.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_string);
    Meta {
        id: s("id"),
        originator: s("originator"),
        subagent: p.get("source").and_then(|x| x.get("subagent")).is_some() || s("thread_source").as_deref() == Some("subagent"),
        cwd: s("cwd"),
    }
}

fn bind_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}{SUFFIX}"))
}

pub fn read(dir: &Path, id: &str) -> Option<Bind> {
    if !delegate_job::valid_id(id) {
        return None;
    }
    let p = bind_path(dir, id);
    if std::fs::metadata(&p).ok()?.len() > 16 * 1024 {
        return None;
    }
    let b: Bind = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
    (b.id == id && matches!(b.state.as_str(), BOUND | CONFLICT)).then_some(b)
}

/// 같은 폴더인가 — 글자 그대로 같거나(끝 `/` 무시 · Windows 는 구분자·대소문자 무시) 둘 다 있으면 실제 경로가 같을 때
pub fn same_dir(a: &str, b: &str) -> bool {
    let fold = |x: &str| {
        let t = x.trim();
        let t = if t.len() > 1 { t.trim_end_matches(['/', '\\']) } else { t };
        if cfg!(windows) {
            t.replace('\\', "/").to_lowercase()
        } else {
            t.to_string()
        }
    };
    let (fa, fb) = (fold(a), fold(b));
    if fa.is_empty() || fb.is_empty() {
        return false;
    }
    if fa == fb {
        return true;
    }
    match (std::fs::canonicalize(a.trim()), std::fs::canonicalize(b.trim())) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// 묶기 결과
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 새로 묶었다
    Bound,
    /// 이미 같은 스레드로 묶여 있다(같은 줄을 다시 읽음)
    Again,
    /// 다른 스레드로 묶여 있던 것을 봤다(또는 이미 충돌) — 넣지 않는다
    Conflict,
    /// 이 앱의 요청이지만 조건이 맞지 않는다(사유 코드)
    Refused(&'static str),
    /// 볼 것이 없다(오류 결과 · 요청 ID 없음 · 이 PC 의 요청이 아님)
    Ignored,
}

/// 조건 2~5 — 통과하면 None, 아니면 사유 코드
pub fn check(j: &Job, file_thread: &str, meta: &Meta, c: &Call) -> Option<&'static str> {
    if j.from != "codex" {
        return Some("from");
    }
    if c.thread.is_empty() || c.thread != file_thread || !crate::channel::valid_session_id(&c.thread) {
        return Some("thread");
    }
    if meta.subagent {
        return Some("subagent");
    }
    if meta.id.as_deref().is_some_and(|m| m != c.thread) {
        return Some("thread");
    }
    let (Some(start), Some(end)) = (c.start_ms, c.end_ms) else { return Some("time") };
    if j.req_at <= 0 || start > end || j.req_at < start - SLACK_MS || j.req_at > end + SLACK_MS {
        return Some("time");
    }
    let turn_cwd = c.cwd.as_deref().or(meta.cwd.as_deref()).unwrap_or("");
    if j.cwd.is_empty() || !same_dir(&j.cwd, turn_cwd) {
        return Some("cwd");
    }
    if crate::paths::is_internal_cwd(turn_cwd) {
        return Some("internal");
    }
    None
}

fn origin_class(o: &str) -> &'static str {
    match o {
        ORIGIN_TUI => "tui",
        "Codex Desktop" => "desktop",
        "codex_exec" => "exec",
        "" => "none",
        _ => "other",
    }
}

fn short(s: &str) -> String {
    s.chars().take(6).collect()
}

/// 완성된 파일을 배타로 놓는다(임시 파일 → 하드 링크 — 이미 있으면 실패). 임시 이름은 `.tmp` 로 끝나 위임 스레드가 오래된 것을 치운다
fn create_exclusive(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".bind-{}-{}.tmp", std::process::id(), crate::image_job::new_id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    {
        use std::io::Write;
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    let r = std::fs::hard_link(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    r
}

/// 한 호출을 대조해 묶는다(조건 1~6)
pub fn observe(dir: &Path, file_thread: &str, meta: &Meta, c: &Call, now: i64) -> Outcome {
    if !ours(&c.server) || c.tool != TOOL || !c.ok {
        return Outcome::Ignored;
    }
    let Some(id) = c.result_id.as_deref() else { return Outcome::Ignored };
    let Some(j) = delegate_job::read_job(dir, id) else { return Outcome::Ignored };
    if let Some(why) = check(&j, file_thread, meta, c) {
        // 같은 줄을 다시 읽을 때 되풀이해 남지 않게 — 이미 묶음 파일이 있으면 남기지 않는다
        if read(dir, id).is_none() {
            delegate_job::append_line(dir, &json!({"at": now, "ev": "bind_refused", "id": id, "thread": short(&c.thread), "why": why}));
        }
        return Outcome::Refused(why);
    }
    let originator = meta.originator.clone().unwrap_or_default();
    let b = Bind { v: 1, id: id.to_string(), state: BOUND.into(), thread: c.thread.clone(), turn: c.turn.clone(), originator, at: now, how: "rollout".into() };
    let Ok(bytes) = serde_json::to_vec(&b) else { return Outcome::Ignored };
    crate::paths::ensure_private_dir(dir);
    match create_exclusive(&bind_path(dir, id), &bytes) {
        Ok(()) => {
            delegate_job::append_line(dir, &json!({"at": now, "ev": "bind", "id": id, "thread": short(&c.thread), "how": "rollout", "origin": origin_class(&b.originator)}));
            Outcome::Bound
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match read(dir, id) {
            Some(old) if old.state == CONFLICT => Outcome::Conflict,
            Some(old) if old.thread == c.thread => Outcome::Again,
            other => {
                // 같은 요청 ID 를 다른 스레드에서 봤다 — 어느 쪽인지 정할 수 없다. 충돌로 바꿔 두고(다시 묶지 않음) 넣지 않는다
                let tomb = Bind { v: 1, id: id.to_string(), state: CONFLICT.into(), at: now, how: "rollout".into(), ..Bind::default() };
                if let Ok(t) = serde_json::to_vec(&tomb) {
                    let _ = crate::prompt::write_atomic(&bind_path(dir, id), &t);
                }
                delegate_job::append_line(
                    dir,
                    &json!({"at": now, "ev": "bind_conflict", "id": id, "thread": short(&c.thread), "other": other.map(|o| short(&o.thread)).unwrap_or_default()}),
                );
                Outcome::Conflict
            }
        },
        Err(_) => Outcome::Ignored,
    }
}

/// 받았는지: 묶인 스레드에 그 요청의 결과 알림(머리말 + `#<id>`)이 사용자 말로 들어왔다 → `seen`. 대기열에 넣은 요청만(사람이 옮겨 친 글은 바꾸지 않는다)
pub fn mark_seen(dir: &Path, thread: &str, ids: &[String], now: i64) -> Vec<Job> {
    let mut out = Vec::new();
    for id in ids.iter().take(4) {
        let Some(b) = read(dir, id).filter(|b| b.state == BOUND && b.thread == thread) else { continue };
        let mut changed = false;
        let Some(n) = delegate_job::update(dir, &b.id, |x| {
            if x.from != "codex" || !matches!(x.notify.as_str(), notify::QUEUED | notify::DELIVERED | delegate_job::NOTIFY_LEFT) {
                return false;
            }
            x.notify = delegate_job::NOTIFY_SEEN.into();
            changed = true;
            true
        }) else {
            continue;
        };
        if changed {
            delegate_job::audit(dir, &n, "seen", now);
            out.push(n);
        }
    }
    out
}

// 시험: 이 스레드의 묶음 폴더 — 정하지 않으면 시험에서는 아무것도 하지 않는다(실제 데이터 폴더를 건드리지 않게)
#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_dir(d: Option<PathBuf>) {
    TEST_DIR.with(|t| *t.borrow_mut() = d);
}

fn dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        TEST_DIR.with(|t| t.borrow().clone())
    }
    #[cfg(not(test))]
    {
        Some(delegate_job::jobs_dir())
    }
}

/// 수집기 갈고리 — 기록 파일 하나를 읽은 뒤 그 안에서 본 이 앱의 호출·결과 알림 말을 처리한다(작업 위임을 쓴 적이 없으면 아무것도)
pub fn after_read(path: &Path, thread: &str, calls: &[Call], seen: &[String]) {
    let Some(dir) = dir().filter(|d| d.is_dir()) else { return };
    apply(&dir, path, thread, calls, seen, chrono::Utc::now().timestamp_millis());
}

pub fn apply(dir: &Path, path: &Path, thread: &str, calls: &[Call], seen: &[String], now: i64) {
    if !calls.is_empty() {
        let meta = meta_of(path);
        for c in calls.iter().take(MAX_PER_READ) {
            observe(dir, thread, &meta, c, now);
        }
    }
    if !seen.is_empty() {
        mark_seen(dir, thread, seen, now);
    }
}

#[cfg(test)]
#[path = "codex_bind_tests.rs"]
mod tests;
