//! 폰의 세션 목록·정리·되돌리기 — `session_list` · `session_tidy` · `session_undo`(0.13.0, caps `sess1`, 규격 docs/RELAY.md §4-6).
//!
//! 세션 스킬 CLI(`session_cli.rs`)와 **같은 함수**로 계산한다 — 이름 묶음·대표(`build`), 다시 잰 살아 있음(`World`), 정리 후보(`tidy_candidates`),
//! 안전 조건(`tidy_preview` → `archive::safe_to_tidy_ids` · `must::open_sessions`), 보관(`tidy_apply` → `archive::archive_at` — 지우기 없음),
//! 되돌리기(`undo_apply`). 여기서는 폰이 그릴 모양으로만 줄인다: **사용자가 붙인 이름 · 도구 · 상태 · 시각(ISO) · 세션 ID · 개수**뿐 —
//! 요청·응답 글, 경로·폴더 이름·파일 이름은 싣지 않는다.
//!
//! | 요청 | 부를 수 있는 기기 | 쓰기 |
//! |---|---|---|
//! | `session_list {}` | 페어링된 기기(보기만 이상) — 보관 수·되돌리기 상태는 기록 관리 허용 기기에만 | 없음 |
//! | `session_tidy {dry:true}` | 기록 관리 허용(`can_manage`) ∧ PC 의 "폰 답 받기 멈춤" 아님(`rpc::check_manage`) | 없음 — 미리보기 + `plan` |
//! | `session_tidy {plan}` | 같음 | 보관만 — 지금 다시 고른 결과가 미리보기(`plan`)와 같을 때만, 아니면 `conflict` |
//! | `session_undo {}` | 같음 | 직전 정리 묶음의 보관 해제(7일 안 · 그 정리가 매긴 보관 시각 그대로인 것만) |
//!
//! 한도: 요청 본문(`p`) 512바이트 · 기기마다 10초에 12건 · 보관·되돌리기는 PC 전체에서 2초에 한 번 · 목록 40묶음(묶음마다 실행 중 8개) ·
//! 미리보기 100줄. 오류 글(`msg`)은 고정 문구다 — 세션 이름·ID·DB 오류 글을 싣지 않는다.
//!
//! **가산 필드**(새 caps 없음 — 요청이 청할 때만 싣는다, RELAY §4-6 "가산 필드"): 요청 `detail: true` 면 데스크톱 세션 정리 분석
//! (`session_tidy.rs` — 규칙만)의 분류·남는 까닭을 `session_list` 의 세션 줄(`tidy`)과 미리보기(`groups` · 줄마다 `kind`·`keep`)에 더한다.
//! `session_tidy` 의 `scope: "recommended"` 는 데스크톱 [권장대로 한 번에 정리]와 같은 고르기(끝난 중복 + 이름 없음 + 빈 세션)로 미리보기·실행한다
//! (실행은 `session_tidy::apply` — 같은 안전 조건 재검사). 청하지 않은 요청(옛 폰)의 응답은 바이트까지 예전 그대로다.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};

use super::rpc::{self, Caller, RpcResult};
use crate::live::{Life, Probe};
use crate::session_cli::{self, View, World};
use crate::session_tidy::{self, Kind};
use crate::time;

/// 이 모듈이 받는 요청 이름(caps `sess1` 을 알린 통로에서만 — 아니면 연결 스레드가 `unknown_method`)
pub const METHODS: [&str; 3] = ["session_list", "session_tidy", "session_undo"];
/// 요청 본문(`p`) 직렬화 바이트 상한
pub const P_MAX: usize = 512;
/// 기기마다 이 창에 [`PER_WINDOW`] 건까지(목록 계산은 등록부·프로세스를 다시 잰다)
pub const WINDOW: Duration = Duration::from_secs(10);
pub const PER_WINDOW: usize = 12;
/// 보관·되돌리기(쓰기)는 PC 전체에서 이 간격에 한 번
pub const WRITE_GAP: Duration = Duration::from_secs(2);
/// 목록 묶음 하나에 싣는 실행 중 세션 수(넘으면 `live_more`)
pub const LIVE_MAX: usize = 8;
/// 정리 미리보기에 싣는 줄 수(넘으면 `more`)
pub const ITEMS_MAX: usize = 100;

const BUSY: &str = "잠시 뒤 다시 시도해 주세요";
const TOO_BIG: &str = "요청이 너무 큽니다";
const DB_FAIL: &str = "PC 의 기록을 읽지 못했습니다";
const STALE: &str = "미리보기 뒤에 정리할 세션이 바뀌었습니다 — 미리보기를 다시 받아 주세요";

/// 요청 횟수 기억(연결 스레드 하나 — `Shared::sess_limit`)
#[derive(Default)]
pub struct Limit {
    by_pid: HashMap<String, VecDeque<Instant>>,
    last_write: Option<Instant>,
}

impl Limit {
    /// 기기마다 [`WINDOW`] 에 [`PER_WINDOW`] 건 — 넘으면 거절(센 것만 남긴다 · 오래된 기기 줄은 버린다)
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

    /// 쓰기는 PC 전체에서 [`WRITE_GAP`] 에 한 번
    fn admit_write(&mut self, now: Instant) -> bool {
        if self.last_write.is_some_and(|t| now.saturating_duration_since(t) < WRITE_GAP) {
            return false;
        }
        self.last_write = Some(now);
        true
    }
}

fn busy() -> (&'static str, String) {
    ("busy", BUSY.into())
}

fn db_fail() -> (&'static str, String) {
    ("internal", DB_FAIL.into())
}

/// `session_cli` 의 오류 코드 → 폰 오류(글은 고정 문구)
fn from_cli(code: &'static str) -> (&'static str, String) {
    if code == "db_busy" {
        busy()
    } else {
        db_fail()
    }
}

/// 읽기만 하는 요청인가 — 재전송 기억(xid)은 쓰기 요청만 둔다(미리보기는 늘 새로 계산)
pub fn read_only(m: &str, p: &Value) -> bool {
    m == "session_list" || (m == "session_tidy" && p.get("dry").and_then(Value::as_bool) == Some(true))
}

/// 요청 하나 — (결과, PC 화면·다른 폰을 새로 고칠 일이 생겼나). `world` 는 살아 있음을 다시 잰다(앱 = `World::now`, 시험 = 가짜)
#[allow(clippy::too_many_arguments)]
pub fn call(conn: &Connection, m: &str, p: &Value, caller: &Caller, world: &dyn Fn() -> World, limit: &Mutex<Limit>, now_ms: i64, now: Instant) -> (RpcResult, bool) {
    if !(p.is_null() || p.is_object()) {
        return (Err(("bad_request", "p".into())), false);
    }
    if !serde_json::to_vec(p).is_ok_and(|b| b.len() <= P_MAX) {
        return (Err(("bad_request", TOO_BIG.into())), false);
    }
    if !limit.lock().map(|mut l| l.admit(caller.pid, now)).unwrap_or(false) {
        return (Err(busy()), false);
    }
    match m {
        "session_list" => (list_with(conn, caller, &world(), now_ms, wants_detail(p)), false),
        "session_tidy" => tidy(conn, p, caller, world, limit, now_ms, now),
        "session_undo" => undo(conn, caller, limit, now_ms, now),
        _ => (Err(("unknown_method", "모르는 요청".into())), false),
    }
}

// ── 가산 필드(데스크톱 분석) ───────────────────────────────────────────

/// 요청 `detail: true` — 데스크톱 분석의 분류·남는 까닭을 함께(옛 폰은 보내지 않는다)
fn wants_detail(p: &Value) -> bool {
    p.get("detail").and_then(Value::as_bool) == Some(true)
}

/// 요청 `scope: "recommended"` — 데스크톱 "권장대로"와 같은 고르기. 그 밖의 값·없음은 예전 고르기
fn scope_recommended(p: &Value) -> bool {
    p.get("scope").and_then(Value::as_str) == Some("recommended")
}

fn desktop_analysis(conn: &Connection, world: &World, now_ms: i64) -> Option<session_tidy::Analysis> {
    session_tidy::analyze(conn, world, now_ms, &session_tidy::Cfg::load(conn)).ok()
}

/// 세션 ID → `{kind, keep}` — 정리 후보(`kind`: dup·unnamed·empty·old, 실행 중 쉬는 세션은 null)와 남는 세션(`kind` null)의 가장 중요한 까닭.
/// 둘 다 아닌 세션은 없다(필드를 싣지 않는다)
fn tidy_marks(a: &session_tidy::Analysis) -> HashMap<String, Value> {
    let mut m = HashMap::new();
    for i in &a.items {
        let kind = if i.can_tidy { json!(i.kind.code()) } else { Value::Null };
        m.insert(i.id.clone(), json!({"kind": kind, "keep": i.reasons.first().map(|r| r.code())}));
    }
    for h in &a.held {
        m.insert(h.id.clone(), json!({"kind": Value::Null, "keep": h.reasons.first().map(|r| r.code())}));
    }
    m
}

/// 미리보기의 분류별 수 — 정리할 수 있는(안전 조건 통과) 후보만. `visible` = 목록에 보이는 후보(dup·unnamed·old) · `hidden_empty` = 목록에 안 나오는 빈 세션
fn kind_counts(a: &session_tidy::Analysis) -> Value {
    let n = |k: Kind| a.items.iter().filter(|i| i.can_tidy && i.kind == k).count();
    let (dup, unnamed, empty, old) = (n(Kind::Dup), n(Kind::Unnamed), n(Kind::Empty), n(Kind::Old));
    json!({"dup": dup, "unnamed": unnamed, "empty": empty, "old": old, "visible": dup + unnamed + old, "hidden_empty": empty})
}

// ── 목록 ──────────────────────────────────────────────────────────────

/// 폰에 싣는 상태 — busy · waiting · idle · live(실행 중, 상태 모름) · ended · unknown(이 플랫폼에서 알 수 없음). 등록부의 다른 글은 싣지 않는다
fn st(p: &Probe) -> &'static str {
    match p.life {
        Life::Live | Life::Maybe => match p.status.as_deref() {
            Some("busy") => "busy",
            Some("waiting") => "waiting",
            Some("idle") => "idle",
            _ => "live",
        },
        Life::Ended => "ended",
        Life::Unknown => "unknown",
    }
}

fn iso(ms: i64) -> String {
    time::iso_from_ms(ms)
}

fn member(v: &View, i: usize) -> Value {
    let mut x = json!({"sid": v.rows[i].id, "st": st(&v.probes[i]), "last_at": iso(v.rows[i].last_ms)});
    if v.probes[i].life == Life::Maybe {
        x["sure"] = json!(false);
    }
    x
}

/// 되돌리기 상태 — `{n, at, until}` 또는 null(없음·7일 지남·되돌릴 세션이 남지 않음)
fn undo_json(conn: &Connection, now_ms: i64) -> Value {
    match session_cli::undo_status(conn, now_ms) {
        Some(u) if u.n > 0 => json!({"n": u.n, "at": iso(u.at_ms), "until": iso(u.at_ms + session_cli::UNDO_MS)}),
        _ => Value::Null,
    }
}

/// 보관한 세션 수 — (전체, 같은 도구·같은 이름 키별)
fn archived_counts(conn: &Connection) -> Result<(usize, HashMap<(&'static str, String), usize>), (&'static str, String)> {
    let rows = session_cli::load_archived_rows(conn).map_err(|_| db_fail())?;
    let mut by: HashMap<(&'static str, String), usize> = HashMap::new();
    for r in &rows {
        if let Some(n) = &r.name {
            let k = session_cli::group_key(n);
            if !k.is_empty() {
                *by.entry((r.agent, k)).or_default() += 1;
            }
        }
    }
    Ok((rows.len(), by))
}

/// `session_list {}` — 같은 이름끼리 묶은 세션(대표 = 일하는 중 > 권한 대기 > 쉬는 중 > 확인 못 한 실행 중 > 끝남, 그다음 최근).
/// 모든 도구(폰은 이미 `sessions` 로 모든 도구의 이름을 본다). 이름 없는 세션은 수만
#[allow(dead_code)] // 시험·예전 호출 모양 — 요청 경로는 `list_with`
pub fn list(conn: &Connection, caller: &Caller, world: &World, now_ms: i64) -> RpcResult {
    list_with(conn, caller, world, now_ms, false)
}

/// [`list`] + (요청 `detail: true` 면) 묶음의 대표·실행 중 줄에 `tidy: {kind, keep}`(가산 — 해당하는 세션만)
pub fn list_with(conn: &Connection, caller: &Caller, world: &World, now_ms: i64, detail: bool) -> RpcResult {
    let marks = if detail { desktop_analysis(conn, world, now_ms).map(|a| tidy_marks(&a)) } else { None };
    let mark = |sid: &str, x: &mut Value| {
        if let Some(t) = marks.as_ref().and_then(|m| m.get(sid)) {
            x["tidy"] = t.clone();
        }
    };
    let rows = session_cli::load_rows(conn).map_err(|_| db_fail())?;
    let v = session_cli::build(rows, world);
    let archived = if caller.can_manage { Some(archived_counts(conn)?) } else { None };
    let mut groups = Vec::new();
    let mut more = 0usize;
    for g in &v.groups {
        if groups.len() >= session_cli::MAX_GROUPS {
            more += 1;
            continue;
        }
        let pick = g.members[0];
        let running: Vec<usize> = g.members.iter().copied().filter(|i| v.probes[*i].life.running()).collect();
        let mut x = json!({
            "name": v.rows[pick].name,
            "agent": g.agent,
            "pick": v.rows[pick].id,
            "st": st(&v.probes[pick]),
            "last_at": iso(v.rows[pick].last_ms),
            "live": running
                .iter()
                .take(LIVE_MAX)
                .map(|i| {
                    let mut x = member(&v, *i);
                    mark(&v.rows[*i].id, &mut x);
                    x
                })
                .collect::<Vec<_>>(),
            "ended": g.members.len() - running.len(),
        });
        if running.len() > LIVE_MAX {
            x["live_more"] = json!(running.len() - LIVE_MAX);
        }
        if v.probes[pick].life == Life::Maybe {
            x["sure"] = json!(false);
        }
        if let Some((_, by)) = &archived {
            x["archived"] = json!(by.get(&(g.agent, g.key.clone())).copied().unwrap_or(0));
        }
        mark(&v.rows[pick].id, &mut x);
        groups.push(x);
    }
    let (mut ul, mut ue) = (0usize, 0usize);
    for (r, p) in v.rows.iter().zip(&v.probes) {
        if r.name.is_none() {
            if p.life.running() {
                ul += 1;
            } else {
                ue += 1;
            }
        }
    }
    let mut out = json!({
        "groups": groups,
        "unnamed": {"live": ul, "ended": ue},
        "can_tidy": rpc::check_manage(conn, caller).is_ok(),
    });
    if more > 0 {
        out["more"] = json!(more);
    }
    if let Some((total, _)) = archived {
        out["archived"] = json!(total);
        out["undo"] = undo_json(conn, now_ms);
    }
    Ok(out)
}

// ── 정리 ──────────────────────────────────────────────────────────────

/// 미리보기 표지 — 보관할 세션 id 묶음의 SHA-256 앞 16자(순서 무관). 비밀이 아니라 "본 것만 보관"의 대조값
pub fn plan_token(ids: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut v: Vec<&str> = ids.iter().map(String::as_str).collect();
    v.sort_unstable();
    v.dedup();
    let mut h = Sha256::new();
    h.update(b"conoti-sess-plan/1");
    for id in v {
        h.update(b"\n");
        h.update(id.as_bytes());
    }
    super::hex(&h.finalize()[..8])
}

fn valid_plan(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn tidy(conn: &Connection, p: &Value, caller: &Caller, world: &dyn Fn() -> World, limit: &Mutex<Limit>, now_ms: i64, now: Instant) -> (RpcResult, bool) {
    if let Err(e) = rpc::check_manage(conn, caller) {
        return (Err(e), false);
    }
    let dry = p.get("dry").and_then(Value::as_bool) == Some(true);
    let plan = p.get("plan").and_then(Value::as_str);
    if !dry && !plan.is_some_and(valid_plan) {
        return (Err(("bad_request", "plan".into())), false);
    }
    let w = world();
    if scope_recommended(p) {
        return tidy_recommended(conn, dry, plan, &w, limit, now_ms, now);
    }
    let detail = wants_detail(p);
    let (v, cand) = match session_cli::tidy_candidates(conn, &w, now_ms) {
        Ok(x) => x,
        Err(c) => return (Err(from_cli(c)), false),
    };
    let ids: Vec<String> = cand.iter().map(|(i, _)| v.rows[*i].id.clone()).collect();
    let pv = match session_cli::tidy_preview(conn, ids, now_ms) {
        Ok(x) => x,
        Err(c) => return (Err(from_cli(c)), false),
    };
    let token = plan_token(&pv.ok);
    if dry {
        let ok: HashSet<&str> = pv.ok.iter().map(String::as_str).collect();
        let a = if detail { desktop_analysis(conn, &w, now_ms) } else { None };
        let marks = a.as_ref().map(tidy_marks);
        let mut items: Vec<(i64, Value)> = cand
            .iter()
            .filter(|(i, _)| ok.contains(v.rows[*i].id.as_str()))
            .map(|(i, why)| {
                let r = &v.rows[*i];
                let mut x = json!({"sid": r.id, "name": r.name, "agent": r.agent, "last_at": iso(r.last_ms), "why": why.name()});
                if let Some(m) = &marks {
                    let t = m.get(&r.id);
                    x["kind"] = t.map(|t| t["kind"].clone()).unwrap_or(Value::Null);
                    x["keep"] = t.map(|t| t["keep"].clone()).unwrap_or(Value::Null);
                }
                (r.last_ms, x)
            })
            .collect();
        items.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
        let more = items.len().saturating_sub(ITEMS_MAX);
        let mut out = json!({
            "dry": true,
            "n": pv.ok.len(),
            "items": items.into_iter().take(ITEMS_MAX).map(|(_, x)| x).collect::<Vec<_>>(),
            "kept": pv.kept,
            "plan": token,
        });
        if more > 0 {
            out["more"] = json!(more);
        }
        if let Some(a) = &a {
            out["groups"] = kind_counts(a);
        }
        return (Ok(out), false);
    }
    if plan != Some(token.as_str()) {
        return (Err(("conflict", STALE.into())), false);
    }
    if pv.ok.is_empty() {
        return (Ok(json!({"n": 0, "skipped": 0, "undo": undo_json(conn, now_ms)})), false);
    }
    if !limit.lock().map(|mut l| l.admit_write(now)).unwrap_or(false) {
        return (Err(busy()), false);
    }
    match session_cli::tidy_apply(conn, &pv.ok, now_ms) {
        Ok((done, _, _)) => {
            let n = done.len();
            (Ok(json!({"n": n, "skipped": pv.ok.len() - n, "undo": undo_json(conn, now_ms)})), n > 0)
        }
        Err(c) => (Err(from_cli(c)), false),
    }
}

/// `session_tidy {scope:"recommended"}` — 데스크톱 [권장대로 한 번에 정리]와 같은 고르기(끝난 중복 + 이름 없음 + 빈 세션 — 안전 조건 통과분).
/// 미리보기는 그 묶음의 `plan` 과 줄(`kind`·`keep`, 빈 세션은 `last_at` 이 null 일 수 있다)·분류별 수(`groups`)·`scope` 를 싣고, 실행은 다시 고른 묶음이
/// `plan` 과 같을 때만 `session_tidy::apply`(다시 잰 살아 있음·같은 안전 조건을 트랜잭션 안에서 재검사)로 보관한다 — 응답에 빈 세션 수 `empty` 를 더한다
#[allow(clippy::too_many_arguments)]
fn tidy_recommended(conn: &Connection, dry: bool, plan: Option<&str>, w: &World, limit: &Mutex<Limit>, now_ms: i64, now: Instant) -> (RpcResult, bool) {
    let cfg = session_tidy::Cfg::load(conn);
    let a = match session_tidy::analyze(conn, w, now_ms, &cfg) {
        Ok(a) => a,
        Err(c) => return (Err(from_cli(c)), false),
    };
    let ids = a.recommended();
    let token = plan_token(&ids);
    if dry {
        let mut items: Vec<(Option<String>, Value)> = a
            .items
            .iter()
            .filter(|i| i.recommend && i.can_tidy)
            .map(|i| {
                let why = if i.kind == Kind::Dup { "dup" } else { "old" };
                (
                    i.last_at.clone(),
                    json!({"sid": i.id, "name": i.name, "agent": i.agent, "last_at": i.last_at, "why": why, "kind": i.kind.code(),
                           "keep": i.reasons.first().map(|r| r.code())}),
                )
            })
            .collect();
        // 최근 것부터(기록 없는 빈 세션은 뒤)
        items.sort_by(|x, y| y.0.cmp(&x.0));
        let more = items.len().saturating_sub(ITEMS_MAX);
        let mut out = json!({
            "dry": true,
            "n": ids.len(),
            "items": items.into_iter().take(ITEMS_MAX).map(|(_, x)| x).collect::<Vec<_>>(),
            "kept": a.kept,
            "plan": token,
            "scope": "recommended",
            "groups": kind_counts(&a),
        });
        if more > 0 {
            out["more"] = json!(more);
        }
        return (Ok(out), false);
    }
    if plan != Some(token.as_str()) {
        return (Err(("conflict", STALE.into())), false);
    }
    if ids.is_empty() {
        return (Ok(json!({"n": 0, "skipped": 0, "undo": undo_json(conn, now_ms), "empty": 0})), false);
    }
    if !limit.lock().map(|mut l| l.admit_write(now)).unwrap_or(false) {
        return (Err(busy()), false);
    }
    match session_tidy::apply(conn, w, &ids, now_ms, &cfg) {
        Ok(out) => {
            let n = out.archived;
            (Ok(json!({"n": n, "skipped": ids.len() - n, "undo": undo_json(conn, now_ms), "empty": out.empty})), n > 0)
        }
        Err(c) => (Err(from_cli(c)), false),
    }
}

// ── 되돌리기 ───────────────────────────────────────────────────────────

fn undo(conn: &Connection, caller: &Caller, limit: &Mutex<Limit>, now_ms: i64, now: Instant) -> (RpcResult, bool) {
    if let Err(e) = rpc::check_manage(conn, caller) {
        return (Err(e), false);
    }
    if !limit.lock().map(|mut l| l.admit_write(now)).unwrap_or(false) {
        return (Err(busy()), false);
    }
    match session_cli::undo_apply(conn, now_ms) {
        Ok(v) => {
            let n = v["restored"].as_u64().unwrap_or(0);
            let result = match v["result"].as_str() {
                Some("nothing") => "nothing",
                Some("expired") => "expired",
                _ => "ok",
            };
            (Ok(json!({"n": n, "result": result})), n > 0)
        }
        Err(c) => (Err(from_cli(c)), false),
    }
}

#[cfg(test)]
#[path = "sess_rpc_tests.rs"]
mod tests;
