//! 폰의 허용 확인·질문 답 — `prompt_list`·`prompt_decide`(caps `perm1`, 규격 docs/RELAY.md §4-11). 요청·상태 기계는 `crate::prompt`
//! (훅 `ai-inbox permit` 이 쓴 요청 파일 → 앱 대기열 → 응답 파일). 이미지 위임(`img_rpc` · §4-9)과 같은 틀이다.
//!
//! - **`hello.p.caps` 에 `perm1` 을 실은 통로에서만** 받는다(아니면 연결 스레드가 예전과 같은 `unknown_method`). PC 는 그 클라이언트의
//!   `hello.r.caps` 에 **PC 설정 "폰에서도 허용 확인 받기"(`setting.prompt_phone`, **기본 켬** — 저장값이 없을 때만 켬 · 설정에서 끌 수 있다) ∧ 그 기기의 기기 관리 권한이 지금 살아 있을 때**
//!   (`grants::approve_ok` — 저장값 · 종류 확정 · 서버 보류 아님 · 실효 단계 manage) 만 `perm1` 을 되돌려 싣는다. 요청마다 같은 판정을 다시 한다.
//! - 답은 PC 화면과 **같은 함수**(`prompt::answer_by` — 상태 한 번 바꾸기 · 응답 파일 · nonce·표준 바이트 digest)로 쓴다. 먼저 답한 쪽만 적용되고
//!   늦은 쪽은 `perm_closed`. 훅은 응답 파일만 본다 — 폰 답이 터미널로 가는 길은 PC 답과 바이트까지 같다(새 전달 장치 없음).
//! - [허용]·[답 보내기]는 폰이 **자기가 그린 원문**(도구 · 작업 폴더 · 인자 원문 글)으로 계산한 digest 가 맞아야 하고, "폰 답 받기 멈춤" ·
//!   그 세션의 폰 답 막기 · 폰에서 허용할 수 없는 요청(`phone_ok` 거짓 — 인자를 읽을 수 없음 · 원문이 잘림)을 통과해야 한다.
//!   **거부·답하지 않겠습니다는 자격 있는 기기면 늘 된다**(digest 와 무관 — 실행되지 않는 쪽).
//! - 검사 순서: 크기 → 횟수(`busy`) → 형식(`bad_request` — 칸 이름만) → 설정(`perm_off`) → 기기 자격(`no_permission`) → 요청(`not_found`·
//!   `perm_closed`·`perm_expired`) → (허용·답만) `paused` · `session_blocked` · `perm_pc_only` · `perm_digest` → 답 검사(`perm_answer`).
//! - `prompt_list` 는 읽기(재전송 기억 안 함), `prompt_decide` 는 `xid1` 재전송 기억에 든다(`transport::XID_METHODS`).
//! - 응답·오류에 nonce·표준 바이트 digest·요청 파일 경로가 없다. 진단 기록에는 메서드·결정만(요청 ID·인자·digest 는 적지 않는다).
//! - 푸시(내용 없음): 새 대기 요청 `k:"allow"` · 재알림 `k:"allow_long"`(이미지·작업 위임과 같은 서버 값) — **`perm1` 을 알린 적 있는 자격 기기**의
//!   티켓에만, 20초에 한 번 · 하루 30번([`img_rpc::PushGate`](super::img_rpc::PushGate) 를 따로 하나 둔다).
//! - **"항상 허용"(가산 caps `perm2`, RELAY §4-11-1)**: `hello.p.caps` 에 `perm2` 를 실은 통로에서만 `items[].always`(Claude Code 의 제안 목록 원문 +
//!   표시용 칸 + 이 폰의 가능 여부) · `recent[].always` 를 싣고 `prompt_decide` 의 `always`(perm2 digest)를 받는다 — 알리지 않은 폰의 응답 바이트는 그대로.
//!   새 caps 이름을 쓴 까닭: 옛 PC 는 `prompt_decide` 의 모르는 칸을 무시하므로(한 번 허용으로 조용히 바뀜) 폰이 PC 가 아는지를 응답 caps 로 알아야 하고,
//!   기기마다 범위(`prompt_always::phone_scope` — 0 끔 · 1 이 세션만 · 2 저장까지 · 3 모두, 저장값이 없으면 3)를 caps 로도 거둘 수 있어야 한다.
//!   판정은 PC 화면과 같은 함수(`prompt_always::for_req`·`phone_allows` · `prompt::answer_by`) — 폰이 보낸 것은 digest 뿐이고 규칙은 훅이
//!   자기가 받은 원문에서 낸다. `always.scope`(가산)는 그 폰의 지금 범위 — 옛 폰은 `need:"pc"` 를 늘 고를 수 없는 것으로 그린다.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::grants;
use super::rpc::SchedRej;
use crate::prompt::{self, AnswerErr, AnsweredBy, AskAnswer, Grade, Req};
use crate::{db, text, time};

pub const LIST: &str = "prompt_list";
pub const DECIDE: &str = "prompt_decide";
pub const METHODS: [&str; 2] = [LIST, DECIDE];
/// PC 설정 "폰에서도 허용 확인 받기"(`setting.prompt_phone` — 0 끔 · 1 켬, **저장값이 없으면 켬**(0.14.0 부터 · 끈 값은 그대로 존중)). 켜도 기기 관리 권한이 있는 기기만 된다
pub const SETTING: &str = "prompt_phone";
/// 저장값이 없을 때의 값(1 켬). 저장값(사용자가 끈 0 포함)이 있으면 그것을 따른다
pub const DEFAULT_ON: i64 = 1;
/// 요청 본문(`p`) 직렬화 바이트 상한 — 질문 12개 × 직접 입력 2,000자가 들어간다
pub const P_MAX: usize = 128 * 1024;
/// 폰에 보내는 인자 원문 상한(바이트) — 넘으면 앞부분만 보내고(`args_cut`) 폰에서는 거부만
pub const ARGS_MAX: usize = 64 * 1024;
/// 목록 상한 — 대기 · 최근 닫힘 · 터미널 창
pub const ITEMS_MAX: usize = 20;
pub const RECENT_MS: i64 = 30 * 60_000;
pub const RECENT_MAX: usize = 20;
pub const TERMINAL_MAX: usize = 10;
/// 기기마다 이 창에 [`PER_WINDOW`] 건까지(목록·답 합쳐서)
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 20;
/// 푸시 종류(서버가 이미 아는 값 — 응답 대기 알림 통): 새 허용 대기 · 오래 기다림 재알림
pub const PUSH_NEW: &str = "allow";
pub const PUSH_REMIND: &str = "allow_long";
/// 폰이 보낼 수 있는 결정 — allow·deny 는 허용 확인, answer 는 질문, decline(답하지 않겠습니다 — 거부로 전달)은 둘 다
pub const DECISIONS: [&str; 4] = ["allow", "deny", "decline", "answer"];
/// 기기가 `perm1` 을 알렸다는 표시(meta `perm.caps.<pid>` = 1) — 푸시는 이 기기들에만
const CAPS_META: &str = "perm.caps.";
/// digest 머리(규격 §4-11)
const DIGEST_TAG: &str = "perm1";
/// "항상 허용" digest 머리(규격 §4-11-1) — perm1 칸 + 제안 목록 원문
const ALWAYS_TAG: &str = "perm2";

/// 거절 사유 코드(오류 프레임 최상위 `reason_code`) — 폰은 모르는 값이면 `msg` 를 그대로 보인다
pub const REASON_CODES: [&str; 12] = [
    "perm_off",
    "no_permission",
    "not_found",
    "perm_closed",
    "perm_expired",
    "perm_digest",
    "perm_pc_only",
    "perm_answer",
    "paused",
    "session_blocked",
    // perm2 통로에서만 — "항상 허용"을 적용할 수 없음(설정 끔 · 이 폰의 범위 밖 · 제안 없음)
    "perm_always",
    // ctl1 통로에서만 — [허용하고 모드 바꾸기]를 할 수 없음(세션 설정 끔 · 기기 자격)
    "perm_mode",
];

const TOO_BIG: &str = "요청이 너무 큽니다";
const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const OFF: &str = "PC 에서 폰의 허용 확인 답을 꺼 둠";
const NO_PERMISSION: &str = "이 기기에는 기기 관리 권한이 없습니다 — PC 에서 허용해 주세요";
const NOT_FOUND: &str = "요청이 없습니다";
const CLOSED: &str = "이미 처리된 요청입니다";
const EXPIRED: &str = "대기 시간이 끝나 터미널로 넘어간 요청입니다 — PC 의 터미널에서 답하세요";
const DIGEST: &str = "PC 의 요청과 내용이 다릅니다 — 목록을 새로 받아 주세요";
const PC_ONLY: &str = "이 요청은 폰에서 허용·답할 수 없습니다 — 거부하거나 PC 에서 답하세요";
const PAUSED: &str = "PC 에서 폰 답 받기를 멈춤 — 거부만 할 수 있습니다";
const SESSION_BLOCKED: &str = "PC 에서 이 세션의 폰 답을 막아 둠 — 거부만 할 수 있습니다";
const ALWAYS_OFF: &str = "PC 에서 이 폰의 '항상 허용'을 꺼 두었습니다 — 허용·거부는 됩니다";
const MODE_OFF: &str = "PC 에서 폰의 세션 설정 바꾸기를 꺼 두었습니다 — 허용·거부는 됩니다";
/// 원문을 잘라 보낼 때의 경고
const CUT_WARN: &str = "인자 원문이 64 KiB 를 넘어 앞부분만 보입니다 — 폰에서는 거부만 할 수 있습니다";

/// 이 통로가 알린 가산 능력 — `perm2`("항상 허용" 칸) · `ctl1`(세션 설정 — `items[].modes` · `prompt_decide` 의 `mode`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ext {
    pub perm2: bool,
    pub ctl1: bool,
}

fn bad(field: &'static str) -> SchedRej {
    SchedRej("bad_request", field.into(), None)
}

fn rejected(msg: impl Into<String>, reason: &'static str) -> SchedRej {
    debug_assert!(REASON_CODES.contains(&reason), "모르는 사유 코드 {reason}");
    SchedRej("rejected", msg.into(), Some(reason))
}

// ── 설정 · 자격 ──────────────────────────────────────────────────────────────

pub fn phone_on(conn: &Connection) -> bool {
    db::setting_i64(conn, SETTING, DEFAULT_ON) != 0
}

/// PC 화면의 숫자 설정 허용 목록(api.rs)이 부른다 — 이 모듈의 키면 Some(값이 맞나). 폰 rpc 에는 설정을 바꾸는 길이 없다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING).then_some(value == 0 || value == 1)
}

/// 이 기기가 지금 허용 확인에 답할 수 있나 — 설정 켬 ∧ 기기 관리 권한(`grants::approve_ok`)
pub fn eligible(conn: &Connection, pid: &str) -> bool {
    phone_on(conn) && grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g))
}

/// 이 기기에 `perm2`("항상 허용")를 되돌려 알릴까 — [`eligible`] ∧ PC 설정 "'항상 허용' 선택지 보이기" ∧ 그 폰의 범위가 끔이 아님
pub fn always_eligible(conn: &Connection, pid: &str) -> bool {
    eligible(conn, pid) && crate::prompt_always::enabled(conn) && crate::prompt_always::phone_scope(conn, pid) > 0
}

/// 인사(caps 를 보낸 클라이언트)마다 — 이 기기가 `perm1` 을 알렸는지 적는다(바뀔 때만 쓴다). 푸시 대상 고르기에만 쓴다
pub fn note_caps(conn: &Connection, pid: &str, announced: bool) {
    let key = format!("{CAPS_META}{pid}");
    let was = db::get_meta(conn, &key).as_deref() == Some("1");
    if was != announced {
        let _ = db::set_meta(conn, &key, if announced { "1" } else { "0" });
    }
}

fn announced(conn: &Connection, pid: &str) -> bool {
    db::get_meta(conn, &format!("{CAPS_META}{pid}")).as_deref() == Some("1")
}

/// 요청 파일이 있는 폴더(데이터 폴더 `prompts/`) — 시험은 바꿔 끼운다
pub fn dir() -> PathBuf {
    #[cfg(test)]
    if let Some(d) = TEST_DIR.with(|d| d.borrow().clone()) {
        return d;
    }
    prompt::dir()
}

#[cfg(test)]
thread_local! {
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_dir(d: Option<PathBuf>) {
    TEST_DIR.with(|t| *t.borrow_mut() = d);
}

// ── digest ────────────────────────────────────────────────────────────────────

/// 폰이 본 요청의 digest — SHA-256(UTF-8 `"perm1\n"` ‖ 칸마다 `<UTF-8 바이트 길이(10진)>:<칸>,`) 소문자 16진 64자.
/// 칸 순서: id · kind · tool · cwd · args(인자 원문 글 — 폰에 보낸 그대로). 길이를 앞에 붙여 줄바꿈이 든 칸끼리 경계가 섞이지 않는다(§4-10 과 같은 방식).
/// 폰은 **자기가 그린 칸으로 다시 계산해** `prompt_decide{allow|answer}` 에 싣는다(PC 가 준 `digest` 를 그대로 되돌리지 않는다)
pub fn digest(id: &str, kind: &str, tool: &str, cwd: &str, args: &str) -> String {
    let mut h = Sha256::new();
    h.update(DIGEST_TAG.as_bytes());
    h.update(b"\n");
    for part in [id, kind, tool, cwd, args] {
        h.update(part.len().to_string().as_bytes());
        h.update(b":");
        h.update(part.as_bytes());
        h.update(b",");
    }
    super::hex(&h.finalize())
}

/// "항상 허용" digest(규격 §4-11-1) — [`digest`] 와 같은 방식에 머리 `perm2` · 칸 순서 id · kind · tool · cwd · args · sugg(제안 목록 원문 — 폰에 보낸 그대로)
pub fn always_digest(id: &str, kind: &str, tool: &str, cwd: &str, args: &str, sugg: &str) -> String {
    let mut h = Sha256::new();
    h.update(ALWAYS_TAG.as_bytes());
    h.update(b"\n");
    for part in [id, kind, tool, cwd, args, sugg] {
        h.update(part.len().to_string().as_bytes());
        h.update(b":");
        h.update(part.as_bytes());
        h.update(b",");
    }
    super::hex(&h.finalize())
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ── 요청 횟수 ─────────────────────────────────────────────────────────────────

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::perm_limit`)
#[derive(Default)]
pub struct Limit {
    by_pid: HashMap<String, VecDeque<Instant>>,
}

impl Limit {
    fn admit(&mut self, pid: &str, now: Instant) -> bool {
        self.by_pid.retain(|_, q| q.back().is_some_and(|t| now.saturating_duration_since(*t) < WINDOW));
        let q = self.by_pid.entry(pid.to_string()).or_default();
        while q.front().is_some_and(|t| now.saturating_duration_since(*t) >= WINDOW) {
            q.pop_front();
        }
        if q.len() >= PER_WINDOW {
            return false;
        }
        q.push_back(now);
        true
    }
}

// ── 폰에 보이는 요청 ──────────────────────────────────────────────────────────

/// 폰에 보이는 요청 하나 — 칸은 digest 를 낸 표준 바이트(`prompt::read_canonical`·`raw_input`)에서만 나온다
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub tool: String,
    pub cwd: String,
    /// 인자 원문 글(잘렸으면 앞부분)
    pub args: String,
    pub args_cut: bool,
    pub grade: Grade,
    /// PC 가 지은 경고(등급 까닭 · 숨은 글자 · 읽을 수 없음 · 잘림)
    pub warn: Vec<String>,
    /// 폰에서 허용·답할 수 있나 — 인자를 읽을 수 없거나 원문이 잘렸으면 거짓(거부·답하지 않겠습니다만)
    pub phone_ok: bool,
}

impl View {
    pub fn digest(&self, id: &str, kind: &str) -> String {
        digest(id, kind, &self.tool, &self.cwd, &self.args)
    }
}

/// 숨은 글자(`prompt::reveal` 이 드러내는 것)의 코드 포인트 — 키·값 어디든(중첩 포함)
fn hidden_points(v: &Value, out: &mut Vec<u32>) {
    match v {
        Value::String(s) => hidden_in(s, out),
        Value::Array(a) => a.iter().for_each(|x| hidden_points(x, out)),
        Value::Object(o) => {
            for (k, x) in o {
                hidden_in(k, out);
                hidden_points(x, out);
            }
        }
        _ => {}
    }
}

fn hidden_in(s: &str, out: &mut Vec<u32>) {
    out.extend(s.chars().filter(|c| prompt::hidden_char(*c)).map(|c| c as u32));
}

/// 숨은 글자 경고 한 줄 — "숨은 글자 U+202E ×1 · U+00A0 ×3 — 폰 화면에 ⟨U+…⟩ 로 드러냅니다"(종류 8개까지)
fn hidden_warn(points: &[u32]) -> Option<String> {
    if points.is_empty() {
        return None;
    }
    let mut kinds: Vec<(u32, usize)> = Vec::new();
    for p in points {
        match kinds.iter_mut().find(|(k, _)| k == p) {
            Some(e) => e.1 += 1,
            None => kinds.push((*p, 1)),
        }
    }
    let more = kinds.len() > 8;
    kinds.truncate(8);
    let list = kinds.iter().map(|(k, n)| format!("U+{k:04X} ×{n}")).collect::<Vec<_>>().join(" · ");
    Some(format!("숨은 글자 {list}{} — 폰 화면에 ⟨U+…⟩ 로 드러냅니다", if more { " 외" } else { "" }))
}

/// 요청 파일 → 폰에 보이는 칸
pub fn view(r: &Req) -> View {
    let canon = prompt::read_canonical(&r.canonical);
    let raw = prompt::raw_input(&r.canonical).unwrap_or("");
    let (tool, cwd) = match &canon {
        Some(c) => (c.tool_name.clone(), c.cwd.clone()),
        None => (r.tool_name.clone(), r.cwd.clone()),
    };
    let mut warn = Vec::new();
    let mut phone_ok = true;
    let grade = match (&canon, r.kind.as_str()) {
        (Some(c), "allow") => {
            let (g, why) = prompt::grade(&c.tool_name, &c.input);
            warn.extend(why);
            g
        }
        (Some(_), _) => Grade::A,
        (None, _) => {
            phone_ok = false;
            warn.push(prompt::UNREADABLE.to_string());
            Grade::C
        }
    };
    let mut points = Vec::new();
    if let Some(c) = &canon {
        hidden_points(&c.input, &mut points);
    }
    for s in [tool.as_str(), cwd.as_str(), r.agent_type.as_deref().unwrap_or("")] {
        hidden_in(s, &mut points);
    }
    warn.extend(hidden_warn(&points));
    let (args, args_cut) = if raw.len() > ARGS_MAX {
        let mut end = ARGS_MAX;
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        phone_ok = false;
        warn.push(CUT_WARN.into());
        (raw[..end].to_string(), true)
    } else {
        (raw.to_string(), false)
    };
    View { tool, cwd, args, args_cut, grade, warn, phone_ok }
}

/// 대기 중인 요청 파일 — 대기열의 digest 와 같고 아직 끝나지 않은 것만
fn waiting_req(dir: &Path, id: &str, row_digest: Option<&str>, now: i64) -> Option<Req> {
    prompt::read_req(dir, id).filter(|r| prompt::req_ok(r, id) && Some(r.digest.as_str()) == row_digest && now < r.expires_ms)
}

/// 폰에 보이는 "항상 허용" 칸(perm2 통로에서만) — 선택지가 없거나 폰의 `phone_ok`(perm1)가 거짓이면 None
fn always_item(conn: &Connection, pid: &str, r: &Req, v: &View) -> Option<Value> {
    if !v.phone_ok || !crate::prompt_always::enabled(conn) {
        return None;
    }
    let offer = crate::prompt_always::for_req(conn, r)?;
    let scope = crate::prompt_always::phone_scope(conn, pid);
    let ok = crate::prompt_always::phone_allows(conn, pid, &offer);
    let entries: Vec<Value> = offer
        .lines
        .iter()
        .map(|l| match l.ty {
            "addRules" => json!({"type": l.ty, "behavior": l.behavior, "dest": l.dest, "rules": l.items, "broad": l.broad}),
            "addDirectories" => json!({"type": l.ty, "dest": l.dest, "dirs": l.items, "broad": l.broad}),
            _ => json!({"type": l.ty, "dest": l.dest, "mode": l.items.first()}),
        })
        .collect();
    let mut o = json!({
        "sugg": offer.raw,
        "entries": entries,
        "need": offer.need.key(),
        "phone_ok": ok.is_ok(),
        // 이 세션 동안만인 규칙·폴더 = 보통 확인, 그 밖(저장 · 모드 바꾸기 · 넓은 단계) = 원문 전체 + 3초
        "confirm": if offer.need == crate::prompt_always::Need::Session { "normal" } else { "strong" },
        // 가산(0.14.0): 이 폰의 지금 범위 0~3 — 새 폰은 3 이면 need "pc"(넓은 단계)도 phone_ok 를 따르고, 안내를 범위에 맞춰 그린다(옛 폰은 모르는 칸이라 버린다)
        "scope": scope,
    });
    if !offer.warn.is_empty() {
        o["warn"] = json!(offer.warn);
    }
    if let Err(why) = ok {
        o["why"] = json!(why);
    }
    Some(o)
}

fn item(conn: &Connection, id: &str, sid: &str, r: &Req, now: i64, always_for: Option<&str>, modes: Option<bool>) -> Value {
    let v = view(r);
    let mut o = json!({
        "id": id,
        "sid": sid,
        "session": text::clip(&prompt::session_name(conn, sid), 40),
        "kind": r.kind,
        "tool": v.tool,
        "args": v.args,
        "cwd": v.cwd,
        "mode": r.mode,
        "grade": v.grade.as_str(),
        "warn": v.warn,
        "phone_ok": v.phone_ok,
        "created_at": time::iso_from_ms(r.created_ms),
        "expires_at": time::iso_from_ms(r.expires_ms),
        "ttl_s": ((r.expires_ms - now).max(0)) / 1000,
        "digest": v.digest(id, &r.kind),
    });
    if v.args_cut {
        o["args_cut"] = json!(true);
    }
    if let Some(a) = &r.agent_type {
        o["agent_type"] = json!(text::clip(a, 60));
    }
    if let Some(a) = always_for.and_then(|pid| always_item(conn, pid, r, &v)) {
        o["always"] = a;
    }
    // [허용하고 모드 바꾸기](ctl1) — 폰에서 허용할 수 있는 본 대화의 허용 확인에만(하위 에이전트 요청은 적용 범위 미실측), 고를 수 있는 권한 모드 이름
    // 넓은 모드(auto · dontAsk · 전부 허용)는 이 폰의 "항상 허용" 범위가 "모두"일 때만 싣는다(`prompt_always::phone_wide_ok`)
    if let Some(wide_ok) = modes.filter(|_| r.kind == "allow" && v.phone_ok && r.agent_id.is_none()) {
        let list: Vec<&str> = crate::session_ctl::CLAUDE_MODES.iter().copied().filter(|m| wide_ok || !crate::prompt_always::wide_mode(m)).collect();
        o["modes"] = json!(list);
    }
    o
}

/// 답한 곳(`prompt.answered_by` — desktop · phone:<pid>) → (by, mine)
fn answered(by: Option<&str>, pid: &str) -> (Option<&'static str>, bool) {
    match by {
        Some("desktop") => (Some("desktop"), false),
        Some(b) if b.starts_with("phone") => (Some("phone"), b.strip_prefix("phone:") == Some(pid)),
        _ => (None, false),
    }
}

/// `prompt_list` 응답(perm1 통로 그대로 — 시험이 쓴다 · 연결 스레드는 [`list_with`]) — 지금 대기(오래된 것부터) + 최근 30분 안에 닫힌 것(최근 것부터, 인자 없음) + 앱이 받을 수 없는 터미널 창(안내만)
#[cfg(test)]
pub fn list(conn: &Connection, dir: &Path, pid: &str, now: i64, hook_ready: bool) -> Value {
    list_with(conn, dir, pid, now, hook_ready, false)
}

/// `prompt_list` — `perm2`(이 통로가 "항상 허용"을 알림)이면 `items[].always`·`recent[].always` 를 더 싣는다(아니면 바이트 그대로)
#[cfg(test)]
pub fn list_with(conn: &Connection, dir: &Path, pid: &str, now: i64, hook_ready: bool, perm2: bool) -> Value {
    list_ext(conn, dir, pid, now, hook_ready, Ext { perm2, ctl1: false })
}

/// `prompt_list` — 가산 능력(`Ext`)마다 칸을 더한다: perm2 = `items[].always`·`recent[].always` · ctl1 = `items[].modes`·`recent[].mode_set`
/// (알리지 않은 통로의 응답은 바이트 그대로)
pub fn list_ext(conn: &Connection, dir: &Path, pid: &str, now: i64, hook_ready: bool, ext: Ext) -> Value {
    let perm2 = ext.perm2;
    type Row = (String, String, String, String, Option<String>, Option<String>, String, Option<String>, Option<String>, (Option<String>, Option<String>, Option<String>));
    let since = time::iso_from_ms(now - RECENT_MS);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT id, session_id, kind, state, decision, tool_name, created_at, answered_at, answered_by, digest, always, ctl_mode FROM prompt
              WHERE source = 'hook' AND (state = 'waiting' OR COALESCE(answered_at, created_at) >= ?1)
              ORDER BY created_at LIMIT 200",
        )
        .and_then(|mut st| {
            st.query_map(params![since], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, (r.get(9)?, r.get(10)?, r.get(11)?)))
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    let mut items = Vec::new();
    let mut recent: Vec<(String, Value)> = Vec::new();
    // "항상 허용" 칸은 perm2 통로이고 이 기기가 지금 그 자격(설정 · 범위)일 때만
    let always_for = (perm2 && always_eligible(conn, pid)).then_some(pid);
    // 모드 바꾸기 칸은 ctl1 통로이고 이 기기가 지금 세션 설정 자격일 때만
    let modes = (ext.ctl1 && super::ctl_rpc::eligible(conn, pid)).then(|| crate::prompt_always::phone_wide_ok(conn, pid));
    for (id, sid, kind, state, decision, tool, created, answered_at, by, (row_digest, always_audit, ctl_mode)) in rows {
        if state == "waiting" {
            if items.len() < ITEMS_MAX {
                if let Some(r) = waiting_req(dir, &id, row_digest.as_deref(), now) {
                    items.push(item(conn, &id, &sid, &r, now, always_for, modes));
                }
            }
            continue;
        }
        let at = answered_at.unwrap_or(created);
        let (by, mine) = answered(by.as_deref(), pid);
        let decision = match (kind.as_str(), decision.as_deref()) {
            ("choice", Some("allow")) => Some("answer".to_string()),
            (_, d) => d.map(str::to_string),
        };
        let mut one = json!({"id": id, "sid": sid, "kind": kind, "tool": tool, "state": state, "decision": decision, "by": by, "mine": mine, "at": at});
        if perm2 && always_audit.is_some() {
            one["always"] = json!(true);
        }
        if ext.ctl1 {
            if let Some(m) = ctl_mode.filter(|m| crate::session_ctl::CLAUDE_MODES.contains(&m.as_str())) {
                one["mode_set"] = json!(m);
            }
        }
        recent.push((at.clone(), one));
    }
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    recent.truncate(RECENT_MAX);
    let terminal: Vec<Value> = crate::must::open_items(conn, now)
        .into_iter()
        .filter(|it| it.kind == "wait")
        .take(TERMINAL_MAX)
        .map(|it| {
            let cause = it.cause.unwrap_or("unknown");
            let what = it.summary.rsplit_once(" — ").map(|(w, _)| w.to_string()).unwrap_or_else(|| it.summary.clone());
            json!({
                "sid": it.session_id,
                "session": text::clip(&it.session_name, 40),
                "what": what,
                "cause": cause,
                "note": crate::wait_cause::note(cause),
                "since": it.since,
            })
        })
        .collect();
    json!({
        "now": time::iso_from_ms(now),
        "hook": hook_ready,
        "items": items,
        "recent": recent.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "terminal": terminal,
    })
}

// ── 답 ────────────────────────────────────────────────────────────────────────

/// 그 세션의 폰 답을 막아 두었나(`conoti_session.mode = 1` — PC 화면의 세션별 막기)
fn session_blocked(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT mode FROM conoti_session WHERE session_id = ?1", params![sid], |r| r.get::<_, i64>(0)).optional().ok().flatten() == Some(1)
}

/// `prompt_decide {id, decision, answers?, digest?}` — 성공 `{id, state:"answered"}`
#[cfg(test)]
pub fn decide(conn: &Connection, dir: &Path, p: &Value, pid: &str, now: i64) -> Result<Value, SchedRej> {
    decide_with(conn, dir, p, pid, now, false)
}

/// `prompt_decide` — `perm2` 통로면 `always`(perm2 digest)도 받는다: 허용에만 · 그 요청의 지금 선택지 · 이 폰의 범위 · 폰이 그린 칸의 digest 가 맞을 때만
#[cfg(test)]
pub fn decide_with(conn: &Connection, dir: &Path, p: &Value, pid: &str, now: i64, perm2: bool) -> Result<Value, SchedRej> {
    decide_ext(conn, dir, p, pid, now, Ext { perm2, ctl1: false })
}

/// `prompt_decide` — 가산 능력마다: perm2 = `always` · ctl1 = `mode`([허용하고 모드 바꾸기] — 허용에만 · `always` 와 함께는 안 됨 ·
/// 권한 모드 이름 하나 · 세션 설정 자격. 검사(digest · 멈춤 · 세션 막기 · 폰에서 허용 가능)는 허용과 같다)
pub fn decide_ext(conn: &Connection, dir: &Path, p: &Value, pid: &str, now: i64, ext: Ext) -> Result<Value, SchedRej> {
    let perm2 = ext.perm2;
    let o = p.as_object().ok_or_else(|| bad("p"))?;
    let id = o.get("id").and_then(Value::as_str).filter(|s| prompt::valid_id(s)).ok_or_else(|| bad("id"))?;
    let decision = o.get("decision").and_then(Value::as_str).filter(|d| DECISIONS.contains(d)).ok_or_else(|| bad("decision"))?;
    let seen = match o.get("digest") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if valid_hex64(s) => Some(s.as_str()),
        Some(_) => return Err(bad("digest")),
    };
    let answers: Option<Vec<AskAnswer>> = match o.get("answers") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Array(a)) if a.len() <= prompt::MAX_QUESTIONS => Some(serde_json::from_value(v.clone()).map_err(|_| bad("answers"))?),
        Some(_) => return Err(bad("answers")),
    };
    let always_seen = match o.get("always") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if perm2 && valid_hex64(s) && decision == "allow" => Some(s.as_str()),
        Some(_) => return Err(bad("always")),
    };
    let mode = match o.get("mode") {
        None | Some(Value::Null) => None,
        Some(Value::String(m)) if ext.ctl1 && decision == "allow" && always_seen.is_none() && crate::session_ctl::CLAUDE_MODES.contains(&m.as_str()) => Some(m.as_str()),
        Some(_) => return Err(bad("mode")),
    };
    let runs = matches!(decision, "allow" | "answer");
    if runs && seen.is_none() {
        return Err(bad("digest"));
    }
    match (decision, answers.as_ref().is_some_and(|a| !a.is_empty())) {
        ("answer", false) => return Err(bad("answers")),
        ("allow" | "deny" | "decline", true) => return Err(bad("answers")),
        _ => {}
    }
    let row: Option<(String, String, String, Option<String>, String)> = conn
        .query_row("SELECT kind, source, state, digest, session_id FROM prompt WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .optional()
        .ok()
        .flatten();
    let Some((kind, _, state, row_digest, sid)) = row.filter(|r| r.1 == "hook") else {
        return Err(rejected(NOT_FOUND, "not_found"));
    };
    let fits = match decision {
        "allow" | "deny" => kind == "allow",
        "answer" => kind == "choice",
        _ => true,
    };
    if !fits {
        return Err(bad("decision"));
    }
    if state != "waiting" {
        return Err(if state == "expired" { rejected(EXPIRED, "perm_expired") } else { rejected(CLOSED, "perm_closed") });
    }
    let Some(req) = waiting_req(dir, id, row_digest.as_deref(), now) else {
        return Err(rejected(EXPIRED, "perm_expired"));
    };
    if runs {
        if crate::conoti::flag(conn, "conoti.paused") {
            return Err(rejected(PAUSED, "paused"));
        }
        if session_blocked(conn, &sid) {
            return Err(rejected(SESSION_BLOCKED, "session_blocked"));
        }
        let v = view(&req);
        if !v.phone_ok {
            return Err(rejected(PC_ONLY, "perm_pc_only"));
        }
        if seen != Some(v.digest(id, &kind).as_str()) {
            return Err(rejected(DIGEST, "perm_digest"));
        }
    }
    // "항상 허용" — 설정 · 이 폰의 범위 · 지금 선택지(PC 화면과 같은 함수) · 폰이 그린 칸(제안 목록 원문 포함)의 digest
    let always_pc = match always_seen {
        None => None,
        Some(seen2) => {
            if !always_eligible(conn, pid) {
                return Err(rejected(ALWAYS_OFF, "perm_always"));
            }
            let offer = crate::prompt_always::for_req(conn, &req).ok_or_else(|| rejected(prompt::ALWAYS_NONE, "perm_always"))?;
            crate::prompt_always::phone_allows(conn, pid, &offer).map_err(|why| rejected(why, "perm_always"))?;
            let v = view(&req);
            if seen2 != always_digest(id, &kind, &v.tool, &v.cwd, &v.args, &offer.raw) {
                return Err(rejected(DIGEST, "perm_digest"));
            }
            Some(offer.digest)
        }
    };
    if mode.is_some() && !super::ctl_rpc::eligible(conn, pid) {
        return Err(rejected(MODE_OFF, "perm_mode"));
    }
    // 범위를 좁혀 둔 폰은 넓은 모드로 바꾸지 못한다 — "항상 허용"의 모드 바꾸기와 같은 범위(`prompt_always::phone_wide_ok`)
    if mode.is_some_and(crate::prompt_always::wide_mode) && !crate::prompt_always::phone_wide_ok(conn, pid) {
        return Err(rejected(crate::prompt_always::WIDE_SCOPE_MSG, "perm_mode"));
    }
    // 폰의 answer = PC 화면의 "답 보내기"(허용 + 답) — 응답 파일 규격은 그대로
    let internal = if decision == "answer" { "allow" } else { decision };
    let digest = row_digest.unwrap_or_default();
    let answered = match mode {
        Some(m) => prompt::answer_mode_by(conn, dir, id, &digest, m, now, AnsweredBy::Phone(pid)),
        None => prompt::answer_by(conn, dir, id, &digest, internal, answers.as_deref(), always_pc.as_deref(), now, AnsweredBy::Phone(pid)),
    };
    match answered {
        Ok(_) => Ok(json!({"id": id, "state": "answered"})),
        Err(AnswerErr::BadId | AnswerErr::NotFound) => Err(rejected(NOT_FOUND, "not_found")),
        Err(AnswerErr::Closed) => Err(rejected(CLOSED, "perm_closed")),
        Err(AnswerErr::Mismatch) => Err(rejected(DIGEST, "perm_digest")),
        Err(AnswerErr::Ended) => Err(rejected(EXPIRED, "perm_expired")),
        Err(AnswerErr::Unreadable(_)) => Err(rejected(PC_ONLY, "perm_pc_only")),
        Err(AnswerErr::Bad(msg)) if always_pc.is_some() => Err(rejected(msg, "perm_always")),
        Err(AnswerErr::Bad(msg)) if mode.is_some() => Err(rejected(msg, "perm_mode")),
        Err(AnswerErr::Bad(msg)) => Err(rejected(msg, "perm_answer")),
        Err(AnswerErr::Io(_)) => Err(SchedRej("busy", BUSY.into(), None)),
    }
}

/// 요청 하나 — (결과, 대기열을 바꿨나). `m` 은 [`METHODS`] 중 하나(연결 스레드가 `perm1` 통로에서만 부른다).
/// `hook_ready` = 허용 확인 훅이 지금 실행 파일로 걸려 있나(목록에만 — settings.json 읽기)
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn call(
    conn: &Connection,
    m: &str,
    p: &Value,
    pid: &str,
    limit: &Mutex<Limit>,
    dir: &Path,
    now_ms: i64,
    now: Instant,
    hook_ready: &dyn Fn() -> bool,
) -> (Result<Value, SchedRej>, bool) {
    call_with(conn, m, p, pid, limit, dir, now_ms, now, hook_ready, false)
}

/// 요청 하나(연결 스레드가 `perm1` 통로에서 부른다 — 시험용 `call` 은 perm2 없이 이것을 부른다). `perm2` = 이 통로의 클라이언트가 `hello.p.caps` 에 `perm2` 를 알렸다("항상 허용" 칸·결정을 쓴다)
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn call_with(
    conn: &Connection,
    m: &str,
    p: &Value,
    pid: &str,
    limit: &Mutex<Limit>,
    dir: &Path,
    now_ms: i64,
    now: Instant,
    hook_ready: &dyn Fn() -> bool,
    perm2: bool,
) -> (Result<Value, SchedRej>, bool) {
    call_ext(conn, m, p, pid, limit, dir, now_ms, now, hook_ready, Ext { perm2, ctl1: false })
}

/// 요청 하나 — 가산 능력(`Ext` — perm2 · ctl1)을 실어서(연결 스레드가 부른다)
#[allow(clippy::too_many_arguments)]
pub fn call_ext(
    conn: &Connection,
    m: &str,
    p: &Value,
    pid: &str,
    limit: &Mutex<Limit>,
    dir: &Path,
    now_ms: i64,
    now: Instant,
    hook_ready: &dyn Fn() -> bool,
    ext: Ext,
) -> (Result<Value, SchedRej>, bool) {
    if !serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX) {
        return (Err(SchedRej("bad_request", TOO_BIG.into(), None)), false);
    }
    if !limit.lock().map(|mut l| l.admit(pid, now)).unwrap_or(false) {
        return (Err(SchedRej("busy", BUSY.into(), None)), false);
    }
    if !(p.is_null() || p.is_object()) {
        return (Err(bad("p")), false);
    }
    if !phone_on(conn) {
        return (Err(rejected(OFF, "perm_off")), false);
    }
    if !grants::load(conn, pid).is_some_and(|g| grants::approve_ok(conn, &g)) {
        return (Err(rejected(NO_PERMISSION, "no_permission")), false);
    }
    match m {
        LIST => (Ok(list_ext(conn, dir, pid, now_ms, hook_ready(), ext)), false),
        DECIDE => {
            let r = decide_ext(conn, dir, p, pid, now_ms, ext);
            let changed = r.is_ok();
            (r, changed)
        }
        _ => (Err(("unknown_method", "모르는 요청".to_string()).into()), false),
    }
}

/// 진단 기록 한 줄 — 메서드·결정만(요청 ID·인자·답·digest 는 적지 않는다)
pub fn log_line(m: &str, p: &Value) -> String {
    match (m, p["decision"].as_str()) {
        (DECIDE, Some("allow")) if p["always"].is_string() => "prompt_decide allow+always".into(),
        (DECIDE, Some("allow")) if p["mode"].is_string() => "prompt_decide allow+mode".into(),
        (DECIDE, Some(d)) if DECISIONS.contains(&d) => format!("prompt_decide {d}"),
        (DECIDE, _) => "prompt_decide ?".into(),
        _ => m.to_string(),
    }
}

/// PC 의 OS 알림 한 줄(폰이 답했을 때) — 결정 이름만(명령·질문·답 글 없음). "항상 허용"은 규칙이 저장될 수 있어 따로 적는다
pub fn decided_text_of(p: &Value) -> &'static str {
    match p["decision"].as_str().unwrap_or("") {
        "allow" if p["always"].is_string() => "항상 허용(Claude Code 의 제안 적용)",
        "allow" if p["mode"].is_string() => "허용하고 권한 모드 바꾸기",
        d => decided_text(d),
    }
}

/// PC 의 OS 알림 한 줄(폰이 답했을 때) — 결정 이름만(명령·질문·답 글 없음)
pub fn decided_text(decision: &str) -> &'static str {
    match decision {
        "allow" => "허용",
        "deny" => "거부",
        "answer" => "질문에 답",
        _ => "답하지 않음",
    }
}

// ── 푸시 ──────────────────────────────────────────────────────────────────────

/// 허용 확인 푸시를 받을 티켓 — `perm1` 을 알린 적 있는 **자격 기기**(설정 켬 · 기기 관리 권한)만, 계정마다 가장 최근에 본 기기 하나.
/// 그 계정의 자격 기기가 지금 연결돼 있으면 그 계정에는 보내지 않는다(열린 앱은 `{"ev":"changed"}` 로 안다). PC 의 푸시 설정이 꺼져 있으면 없음
pub fn push_targets(conn: &Connection, connected: &HashSet<String>) -> Vec<String> {
    if !phone_on(conn) || !super::push_enabled(conn) {
        return Vec::new();
    }
    let mut by_acct: HashMap<String, (String, String)> = HashMap::new();
    let mut live: HashSet<String> = HashSet::new();
    for g in grants::load_all(conn) {
        if !announced(conn, &g.pid) || !grants::approve_ok(conn, &g) {
            continue;
        }
        let key = g.acct.clone().unwrap_or_else(|| g.pid.clone());
        if connected.contains(&g.pid) {
            live.insert(key);
            continue;
        }
        let Some(t) = g.ticket.clone() else { continue };
        let seen = g.last_seen.clone().unwrap_or_default();
        match by_acct.get(&key) {
            Some((s, _)) if *s >= seen => {}
            _ => {
                by_acct.insert(key, (seen, t));
            }
        }
    }
    let mut out: Vec<(String, String)> = by_acct.into_iter().filter(|(k, _)| !live.contains(k)).map(|(k, (_, t))| (k, t)).collect();
    out.sort();
    out.into_iter().map(|(_, t)| t).collect()
}

#[cfg(test)]
#[path = "perm_rpc_tests.rs"]
mod tests;
