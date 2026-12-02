//! `ai-inbox session <동사>` — Claude Code·Codex 세션 스킬(`conoti-sessions`, 설치는 `skill.rs`)이 부르는 명령과, 그 명령을 받는 앱 쪽 처리.
//! 규격·보안 판단은 `docs/SESSION-SKILL.md`.
//!
//! | 동사 | 하는 일 | 쓰기 |
//! |---|---|---|
//! | `list [--all-agents]` | 같은 이름끼리 묶은 세션 목록(살아 있는 것·끝난 수·대표) | 없음(DB 읽기 전용) |
//! | `resolve "<말>"` | 이름 해석만(진단) | 없음 |
//! | `focus --to "<말>" [--pick <h>] [--from <id>]` | 그 말을 보낸 폰 **하나**의 화면을 대상 세션으로(`{"ev":"focus"}`) | 명령 스풀 한 장(앱이 처리) |
//! | `tidy [--dry-run]` | 끝난 세션 **보관**(지우지 않는다 — 새 활동이 오면 목록으로 돌아온다) | 보관 표시 + 되돌리기 묶음(meta) |
//! | `undo` | 마지막 정리 묶음을 보관 해제(7일 안) | 보관 표시 |
//!
//! `tidy`(실행)·`undo` 는 폰 답 기원(끝나지 않은 요청을 시작한 폰 답 · 아직 요청과 이어지지 않은 최근 폰 답)이 있으면 그 기기들의 "기록 관리 허용"과
//! "폰 답 받기 멈춤"을 본다(`phone_manage_check` — 폰 rpc 와 같은 조건, 아니면 `{"result":"not_allowed","why":…}`). 호출 세션은 등록부로 확인한 것만 믿고,
//! 확인하지 못하면 모든 세션을 본다. 폰 답 기원이 없으면(터미널·세션에서 직접 부름) 예전 그대로.
//!
//! - 출력은 JSON 한 줄 — 모델에게 갈 칸만: 세션 이름(사용자가 붙인 이름만 — 첫 요청 글로 만든 이름은 싣지 않는다)·상태·상대 시각·ID 앞 6자.
//!   **요청·응답 글·경로는 싣지 않는다**(같은 도구 안의 동명 충돌을 가를 때만 폴더의 끝 이름). 기본은 호출한 세션과 같은 도구의 이름만, 다른 도구는 개수만.
//! - 살아 있음은 DB 의 `live_status` 가 아니라 **지금 다시 잰다**(`live.rs` — 등록부·프로세스 시작 시각·Codex 잠금).
//! - 정리는 기존 안전 조건(`archive::safe_to_tidy_ids` — 고정·이력 보관·진행 중·안 읽음·전달 대기·걸린 예약·DB 상 실행 중)과 반드시 답해야 할
//!   사항(`must::open_sessions`)을 `BEGIN IMMEDIATE` 안에서 다시 보고 `archive::archive_at` 으로만 보관한다.
//! - 폰 화면 옮기기는 앱이 쥔 중계 연결로만 갈 수 있어 **명령 스풀**(`<데이터 폴더>/spool/cmd/<nonce>.json`, 700/600, 4 KiB)로 앱에 건네고
//!   `spool/ack/<nonce>.json` 응답을 3초까지 기다린다. 대상 기기는 모델을 거치지 않고 앱이 정한다 — 그 세션에 10분 안에 전달된 폰 답 가운데
//!   마지막 것의 기기(예약에서 온 줄 제외). 없으면 `not_phone`(터미널에서 친 명령은 폰 화면을 옮기지 않는다).
//! - `AI_INBOX_INTERNAL=1`(앱의 모델 호출)·내부 작업 폴더에서는 아무것도 하지 않는다. 진단 로그에 세션 이름을 남기지 않는다(남기지도 않는다 — 로그 없음).
//! - 폰의 같은 일(`session_list`·`session_tidy`·`session_undo` — `relay/sess_rpc.rs`, RELAY.md §4-6)은 이 파일의 함수
//!   (`load_rows`·`build`·`tidy_candidates`·`tidy_preview`·`tidy_apply`·`undo_apply`·`undo_status`)를 그대로 부른다 — 규칙을 바꾸면 둘이 함께 바뀐다.
//! - 데스크톱 "세션 정리"(`session_tidy.rs`, SESSION-SKILL §6-2)도 `build`·`World`·`tidy_apply_in`(`Scope::Any` — 요청 없는 세션까지)·`undo_apply` 를
//!   함께 쓴다. 그 고르기 규칙은 그 파일에만 있고, 여기의 `tidy_candidates`·`tidy_apply`(폰·스킬)는 그대로다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};

use crate::live::{self, Life, Probe, Procs};
use crate::name_match::{self, Entry, Kind};
use crate::relay::FocusEvent;
use crate::{archive, db, paths, time};

/// 막 꺼진 세션은 이어서 실행될 수 있어 이만큼 기다린 뒤에만 정리한다
pub const TIDY_GRACE_MS: i64 = 30 * 60_000;
/// 정리 되돌리기가 되는 기간
pub const UNDO_MS: i64 = 7 * 86_400_000;
/// 폰 화면 옮기기 — 이 안에 그 세션에 전달된 폰 답만 본다
pub const PHONE_WINDOW_MS: i64 = 10 * 60_000;
/// 화면 옮기기 사이 최소 간격(같은 사용자의 다른 프로세스가 마구 불러도)
pub const FOCUS_GAP_MS: i64 = 1_000;
pub const ACK_WAIT: Duration = Duration::from_secs(3);
pub const CMD_MAX_BYTES: u64 = 4 * 1024;
/// 명령 스풀 한 장이 유효한 시간(앱이 꺼져 있던 동안 쌓인 것은 버린다)
const CMD_FRESH_MS: i64 = 30_000;
const LAST_TIDY_KEY: &str = "session_cli.last_tidy";
/// 끝난 세션을 정리하는 기간(일, 설정 `setting.session_tidy_days`) — 같은 이름의 옛 세션은 이 기간과 무관하게 정리한다
pub const ENDED_DAYS_SETTING: &str = "session_tidy_days";
pub const MAX_GROUPS: usize = 40;
const NAME_MAX: usize = 60;

const USAGE: &str = "session list [--all-agents] | resolve \"<이름>\" | focus --to \"<이름>\" [--pick <h>] | tidy [--dry-run] | undo";

// ── 실행 ──────────────────────────────────────────────────────────────

#[derive(Default, Debug)]
struct Opts {
    to: Option<String>,
    from: Option<String>,
    pick: Option<String>,
    all_agents: bool,
    dry_run: bool,
    rest: Vec<String>,
}

impl Opts {
    fn parse(args: &[String]) -> Result<Opts, ()> {
        let mut o = Opts::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--to" => o.to = Some(it.next().ok_or(())?.clone()),
                "--from" => o.from = Some(it.next().ok_or(())?.clone()),
                "--pick" => o.pick = Some(it.next().ok_or(())?.clone()),
                "--all-agents" => o.all_agents = true,
                "--dry-run" => o.dry_run = true,
                s if s.starts_with("--") => return Err(()),
                s => o.rest.push(s.to_string()),
            }
        }
        Ok(o)
    }
}

fn print(v: &Value) {
    println!("{v}");
}

/// 앱이 모델을 부르려고 띄운 세션(내부 표식·내부 작업 폴더)인가 — 그때는 아무것도 하지 않는다
fn internal_call() -> bool {
    std::env::var("AI_INBOX_INTERNAL").is_ok_and(|v| v.trim() == "1")
        || std::env::current_dir().ok().is_some_and(|d| paths::is_internal_cwd(&d.to_string_lossy()))
}

/// `ai-inbox session …` — 종료 코드: 0(결과 JSON) · 2(인자 오류)
pub fn run(args: &[String]) -> i32 {
    if internal_call() {
        print(&json!({"result": "internal"}));
        return 0;
    }
    let (Some(verb), Ok(o)) = (args.first(), Opts::parse(args.get(1..).unwrap_or(&[]))) else {
        print(&json!({"result": "bad_args", "usage": USAGE}));
        return 2;
    };
    let now = chrono::Utc::now().timestamp_millis();
    let res = match verb.as_str() {
        "list" => cmd_list(&o, now),
        "resolve" => cmd_resolve(&o, now),
        "focus" => cmd_focus(&o, now),
        "tidy" => cmd_tidy(&o, now),
        "undo" => cmd_undo(now),
        _ => {
            print(&json!({"result": "bad_args", "usage": USAGE}));
            return 2;
        }
    };
    match res {
        Ok(v) => print(&v),
        Err(code) => print(&json!({"result": code})),
    }
    0
}

fn open_ro() -> Result<Connection, &'static str> {
    let p = paths::db_path();
    if !p.exists() {
        return Err("no_data");
    }
    let c = Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|_| "db_error")?;
    let _ = c.busy_timeout(Duration::from_secs(3));
    Ok(c)
}

/// 읽기 전용 DB(MCP 서버의 작업 위임 추천이 사용량 표시 설정을 본다 — `delegate_mcp::rec_now`)
pub(crate) fn open_ro_conn() -> Result<Connection, &'static str> {
    open_ro()
}

fn open_rw() -> Result<Connection, &'static str> {
    let p = paths::db_path();
    if !p.exists() {
        return Err("no_data");
    }
    db::open(&p).map_err(|_| "db_error")
}

// ── 세션 행·묶음 ───────────────────────────────────────────────────────

/// 폰 목록에 나오는 세션 한 줄(보관 안 함 · 보이는 요청이 있음)
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    /// claude | codex
    pub agent: &'static str,
    /// 사용자가 붙인 이름(`live_name → title → agent_name`) — 없으면 None(첫 요청 글로 만든 이름은 쓰지 않는다)
    pub name: Option<String>,
    pub dir: Option<String>,
    pub first_ms: Option<i64>,
    pub last_ms: i64,
    /// 마지막 요청이 도는 중(Codex 의 일하는 중 판정)
    pub busy: bool,
}

pub fn load_rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    load_rows_where(conn, "s.hidden = 0")
}

/// 보관한 세션의 같은 꼴 행 — 폰 목록의 묶음별 보관 수(`relay/sess_rpc.rs`)에만 쓴다. 폰의 보관함(`sessions{filter:"archived"}`)·
/// 보관 수(`archive::stats_phone`)와 같은 `hidden = 1`(보관 시각이 없던 옛 보관 포함)
pub fn load_archived_rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    load_rows_where(conn, "s.hidden = 1")
}

fn load_rows_where(conn: &Connection, filter: &'static str) -> rusqlite::Result<Vec<Row>> {
    let mut st = conn.prepare(&format!(
        "SELECT s.id, s.live_name, s.title, s.agent_name, s.agent, s.project_dir, a.first_at, a.last_at, a.active
           FROM session s
           JOIN (SELECT session_id, MIN(prompt_at) AS first_at, MAX(COALESCE(ended_at, last_activity_at, prompt_at)) AS last_at,
                        SUM(status IN ('running','background','waiting')) AS active
                   FROM turn WHERE hidden = 0 GROUP BY session_id) a ON a.session_id = s.id
          WHERE {filter}"
    ))?;
    let rows = st.query_map([], |r| {
        let name = user_name([r.get(1)?, r.get(2)?, r.get(3)?]);
        let ms = |v: Option<String>| v.as_deref().and_then(time::ms_of_iso);
        Ok(Row {
            id: r.get(0)?,
            agent: crate::api::agent_of(r.get(4)?),
            name,
            dir: r.get(5)?,
            first_ms: ms(r.get(6)?),
            last_ms: ms(r.get(7)?).unwrap_or(0),
            busy: r.get::<_, Option<i64>>(8)?.unwrap_or(0) > 0,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// 사용자가 붙인 이름(`live_name → title → agent_name`, 앞뒤 공백 뗌·60자) — 없으면 None(첫 요청 글로 만든 이름은 쓰지 않는다)
pub(crate) fn user_name(cands: [Option<String>; 3]) -> Option<String> {
    cands.into_iter().flatten().map(|n| n.trim().chars().take(NAME_MAX).collect::<String>()).find(|n| !n.is_empty())
}

/// 지금 잰 살아 있음(등록부·잠금 — 한 번 읽어 둔다)
pub struct World {
    pub claude: HashMap<String, Probe>,
    pub codex_locks: Option<HashSet<String>>,
}

impl World {
    pub fn now() -> World {
        World { claude: live::claude(&live::read_registry(&paths::registry_dir()), &live::OsProcs), codex_locks: live::codex_locks() }
    }

    pub fn probe(&self, r: &Row) -> Probe {
        if r.agent == "codex" {
            live::codex(&r.id, self.codex_locks.as_ref(), r.busy)
        } else {
            self.claude.get(&r.id).cloned().unwrap_or_else(Probe::ended)
        }
    }
}

/// 같은 도구·같은 이름(정규화 키)의 세션 묶음. `members` 는 대표가 맨 앞
#[derive(Clone, Debug)]
pub struct Group {
    pub agent: &'static str,
    pub key: String,
    pub members: Vec<usize>,
}

pub struct View {
    pub rows: Vec<Row>,
    pub probes: Vec<Probe>,
    pub groups: Vec<Group>,
}

/// 묶음 키 — NFKC → 소문자 → 기호를 공백으로 → 공백·`-`·`_`·`.` 제거 → 숫자 앞 0 제거(이름 해석의 정확 일치와 같은 키)
pub fn group_key(name: &str) -> String {
    let nfkc = icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(name);
    name_match::key0(&name_match::clean_text(&nfkc).replace(' ', ""))
}

/// 대표 순서 — 일하는 중 > 권한 대기 > 쉬는 중 > 확인 못 한 실행 중 > 끝남·알 수 없음
fn rank(p: &Probe) -> u8 {
    match (p.life, p.status.as_deref()) {
        (Life::Live, Some("busy")) => 0,
        (Life::Live, Some("waiting")) => 1,
        (Life::Live, _) => 2,
        (Life::Maybe, _) => 3,
        _ => 4,
    }
}

pub fn build(rows: Vec<Row>, world: &World) -> View {
    let probes: Vec<Probe> = rows.iter().map(|r| world.probe(r)).collect();
    build_with(rows, probes)
}

pub fn build_with(rows: Vec<Row>, probes: Vec<Probe>) -> View {
    let mut by: BTreeMap<(&'static str, String), Vec<usize>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        let Some(n) = &r.name else { continue };
        let key = group_key(n);
        if key.is_empty() {
            continue;
        }
        by.entry((r.agent, key)).or_default().push(i);
    }
    let order = |i: &usize| (rank(&probes[*i]), std::cmp::Reverse(rows[*i].last_ms), rows[*i].id.clone());
    let mut groups: Vec<Group> = by
        .into_iter()
        .map(|((agent, key), mut members)| {
            members.sort_by_key(order);
            Group { agent, key, members }
        })
        .collect();
    groups.sort_by_key(|g| (rank(&probes[g.members[0]]), std::cmp::Reverse(rows[g.members[0]].last_ms), g.key.clone()));
    View { rows, probes, groups }
}

fn h(id: &str) -> String {
    id.chars().take(6).collect()
}

/// 상대 시각(모델이 그대로 옮겨 말하기 쉬운 짧은 꼴)
pub fn ago(then_ms: i64, now_ms: i64) -> String {
    let m = (now_ms - then_ms).max(0) / 60_000;
    match m {
        0..=1 => "방금".into(),
        2..=59 => format!("{m}분"),
        60..=2879 => format!("{}시간", m / 60),
        _ => format!("{}일", m / 1440),
    }
}

fn dir_tail(dir: &Option<String>) -> Option<String> {
    crate::api::project_name(dir)
}

// ── 호출한 세션 ────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub id: String,
    pub agent: &'static str,
}

pub fn detect_caller() -> Option<Caller> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    detect_with(&env, &paths::registry_dir(), &live::OsProcs, &crate::channel::parent_of, std::process::id())
}

/// 1) Codex 가 셸에 넘기는 `CODEX_THREAD_ID` 2) Claude Code 가 넘기는 `CLAUDE_PID` 의 등록부(시작 시각 대조 — 못 하면 PID 만)와
/// `CLAUDE_CODE_SESSION_ID` 3) 조상 프로세스(12단계)의 등록부. 셋 다 아니면 None(터미널에서 직접 부름)
fn detect_with(env: &dyn Fn(&str) -> Option<String>, reg: &Path, procs: &dyn Procs, parent: &dyn Fn(u32) -> Option<u32>, me: u32) -> Option<Caller> {
    let valid = |s: &String| crate::channel::valid_session_id(s);
    if let Some(t) = env("CODEX_THREAD_ID").filter(valid) {
        return Some(Caller { id: t, agent: "codex" });
    }
    let claude_at = |pid: i64| {
        let e = live::registry_entry(reg, pid)?;
        live::entry_life(&e, procs)?;
        Some(Caller { id: e.session_id, agent: "claude" })
    };
    if let Some(pid) = env("CLAUDE_PID").and_then(|p| p.trim().parse::<i64>().ok()) {
        if let Some(c) = claude_at(pid) {
            return Some(c);
        }
        if procs.alive(pid) {
            if let Some(s) = env("CLAUDE_CODE_SESSION_ID").filter(valid) {
                return Some(Caller { id: s, agent: "claude" });
            }
        }
    }
    let mut pid = me;
    for _ in 0..12 {
        pid = parent(pid)?;
        if pid <= 1 {
            return None;
        }
        if let Some(c) = claude_at(pid as i64) {
            return Some(c);
        }
    }
    None
}

// ── list ──────────────────────────────────────────────────────────────

fn cmd_list(o: &Opts, now: i64) -> Result<Value, &'static str> {
    let rows = load_rows(&open_ro()?).map_err(|_| "db_error")?;
    let caller = detect_caller();
    Ok(list_json(&build(rows, &World::now()), caller.as_ref(), o.all_agents, now))
}

pub fn list_json(v: &View, caller: Option<&Caller>, all_agents: bool, now: i64) -> Value {
    let mine = caller.map(|c| c.agent);
    let shown = |a: &str| all_agents || mine.is_none_or(|m| m == a);
    let me = caller.map(|c| {
        let name = v.rows.iter().find(|r| r.id == c.id).and_then(|r| r.name.clone());
        json!({"name": name, "agent": c.agent})
    });
    let mut groups = Vec::new();
    let mut more = 0usize;
    let mut other: BTreeMap<&str, usize> = BTreeMap::new();
    for g in &v.groups {
        if !shown(g.agent) {
            *other.entry(g.agent).or_default() += 1;
            continue;
        }
        if groups.len() >= MAX_GROUPS {
            more += 1;
            continue;
        }
        let pick = g.members[0];
        let live: Vec<Value> = g
            .members
            .iter()
            .filter(|i| v.probes[**i].life.running())
            .map(|i| {
                let p = &v.probes[*i];
                let st = p.status.clone().unwrap_or_else(|| "live".into());
                let mut x = json!({"h": h(&v.rows[*i].id), "st": st, "ago": ago(v.rows[*i].last_ms, now)});
                if p.life == Life::Maybe {
                    x["sure"] = json!(false);
                }
                x
            })
            .collect();
        let mut x = json!({
            "name": v.rows[pick].name,
            "agent": g.agent,
            "ended": g.members.len() - live.len(),
            "live": live,
            "pick": h(&v.rows[pick].id),
        });
        if !v.probes[pick].life.running() {
            x["ago"] = json!(ago(v.rows[pick].last_ms, now));
        }
        if caller.is_some_and(|c| g.members.iter().any(|i| v.rows[*i].id == c.id)) {
            x["me"] = json!(true);
        }
        groups.push(x);
    }
    let (mut ul, mut ue) = (0, 0);
    for (r, p) in v.rows.iter().zip(&v.probes) {
        if r.name.is_none() && shown(r.agent) {
            if p.life.running() {
                ul += 1;
            } else {
                ue += 1;
            }
        }
    }
    let mut out = json!({"me": me, "groups": groups, "unnamed": {"live": ul, "ended": ue}});
    if more > 0 {
        out["more"] = json!(more);
    }
    if !other.is_empty() {
        out["other_agents"] = json!(other);
    }
    out
}

// ── 이름 해석 ─────────────────────────────────────────────────────────

/// 해석 결과 — Ok(묶음 번호, 행 번호) 또는 모델에게 돌려줄 결과(되묻기·없음)
pub fn resolve_target(v: &View, spoken: &str, agent: Option<&str>, pick: Option<&str>, now: i64) -> Result<(usize, usize), Value> {
    let entries = |same: bool| -> Vec<Entry> {
        v.groups
            .iter()
            .enumerate()
            .filter(|(_, g)| agent.is_none_or(|a| (g.agent == a) == same))
            .map(|(gi, g)| {
                let r = &v.rows[g.members[0]];
                Entry { idx: gi, name: r.name.clone().unwrap_or_default(), dir: r.dir.clone(), named: true, last_ms: Some(r.last_ms) }
            })
            .collect()
    };
    let mut r = name_match::resolve(spoken, &entries(true), now);
    // 같은 도구에 없으면 다른 도구는 **정확 일치만**(다른 도구의 이름을 후보로 모델에게 보이지 않는다)
    if r.kind == Kind::NotFound && agent.is_some() {
        let r2 = name_match::resolve(spoken, &entries(false), now);
        if r2.kind == Kind::Exact {
            r = r2;
        }
    }
    let gi = match r.kind {
        Kind::Exact => r.pick.as_ref().map(|p| p.idx).unwrap_or(0),
        Kind::Confirm => {
            let gi = r.pick.as_ref().map(|p| p.idx).unwrap_or(0);
            return Err(json!({"result": "confirm", "name": r.pick.map(|p| p.name), "agent": v.groups[gi].agent}));
        }
        Kind::Ambiguous => return Err(json!({"result": "ambiguous", "cands": r.candidates.into_iter().map(|c| c.name).collect::<Vec<_>>()})),
        Kind::NotFound => return Err(json!({"result": "not_found", "similar": r.similar})),
    };
    let g = &v.groups[gi];
    let name = v.rows[g.members[0]].name.clone();
    if let Some(p) = pick.filter(|p| !p.is_empty()) {
        let hit: Vec<usize> = g.members.iter().copied().filter(|i| v.rows[*i].id.starts_with(p)).collect();
        return match hit.as_slice() {
            [one] => Ok((gi, *one)),
            _ => Err(json!({"result": "pick_not_found", "name": name, "agent": g.agent})),
        };
    }
    let running: Vec<usize> = g.members.iter().copied().filter(|i| v.probes[*i].life.running()).collect();
    if running.len() > 1 {
        // 같은 이름이 둘 이상 실행 중 — 진짜 충돌. 같은 도구 안에서만 폴더 끝 이름과 시작 시각으로 가른다
        let same = agent.is_none_or(|a| a == g.agent);
        let cands: Vec<Value> = running
            .iter()
            .map(|i| {
                let r = &v.rows[*i];
                let mut x = json!({"h": h(&r.id), "since": r.first_ms.map(|f| ago(f, now))});
                if same {
                    x["dir"] = json!(dir_tail(&r.dir));
                }
                x
            })
            .collect();
        return Err(json!({"result": "ambiguous", "name": name, "agent": g.agent, "live_cands": cands}));
    }
    Ok((gi, g.members[0]))
}

fn cmd_resolve(o: &Opts, now: i64) -> Result<Value, &'static str> {
    let spoken = o.rest.first().or(o.to.as_ref()).filter(|s| !s.trim().is_empty()).ok_or("bad_args")?;
    let rows = load_rows(&open_ro()?).map_err(|_| "db_error")?;
    let caller = detect_caller();
    let v = build(rows, &World::now());
    Ok(match resolve_target(&v, spoken, caller.as_ref().map(|c| c.agent), o.pick.as_deref(), now) {
        Ok((gi, i)) => json!({"result": "ok", "name": v.rows[i].name, "agent": v.groups[gi].agent, "h": h(&v.rows[i].id)}),
        Err(x) => x,
    })
}

// ── focus ─────────────────────────────────────────────────────────────

fn cmd_focus(o: &Opts, now: i64) -> Result<Value, &'static str> {
    let to = o.to.as_deref().filter(|s| !s.trim().is_empty()).ok_or("bad_args")?;
    let caller = detect_caller();
    if let (Some(f), Some(c)) = (o.from.as_deref(), caller.as_ref()) {
        if f != c.id {
            return Err("from_mismatch");
        }
    }
    let from = caller.as_ref().map(|c| c.id.clone()).or_else(|| o.from.clone().filter(|f| crate::channel::valid_session_id(f))).ok_or("no_caller")?;
    let rows = load_rows(&open_ro()?).map_err(|_| "db_error")?;
    let v = build(rows, &World::now());
    let (gi, i) = match resolve_target(&v, to, caller.as_ref().map(|c| c.agent), o.pick.as_deref(), now) {
        Ok(x) => x,
        Err(x) => return Ok(x),
    };
    let (name, agent) = (v.rows[i].name.clone(), v.groups[gi].agent);
    if !app_alive() {
        return Ok(json!({"result": "app_off", "name": name, "agent": agent}));
    }
    let ack = send_cmd(json!({"op": "focus", "from": from, "to": v.rows[i].id}), ACK_WAIT);
    let result = ack.as_ref().and_then(|a| a["result"].as_str()).filter(|r| FOCUS_RESULTS.contains(r)).unwrap_or("app_off");
    Ok(json!({"result": result, "name": name, "agent": agent}))
}

/// 앱이 돌려줄 수 있는 결과(그 밖의 글은 믿지 않는다)
const FOCUS_RESULTS: [&str; 7] = ["ok", "old_phone", "not_phone", "phone_offline", "not_found", "busy", "bad_args"];

/// 앱이 떠 있나 — 앱이 3초마다 쓰는 표시(`prompt::heartbeat`)
fn app_alive() -> bool {
    crate::prompt::read_app(&crate::prompt::dir())
        .is_some_and(|b| chrono::Utc::now().timestamp_millis() - b.at_ms < crate::prompt::APP_STALE_MS && crate::ingest::pid_alive(b.pid as i64))
}

pub fn cmd_dir() -> PathBuf {
    paths::spool_dir().join("cmd")
}

pub fn ack_dir() -> PathBuf {
    paths::spool_dir().join("ack")
}

fn valid_nonce(n: &str) -> bool {
    (16..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 명령 한 장을 스풀에 두고 앱의 응답을 `wait` 까지 기다린다(응답 없으면 내 명령을 거두고 None)
fn send_cmd(mut body: Value, wait: Duration) -> Option<Value> {
    let nonce = crate::relay::hex(&crate::relay::random::<16>());
    body["nonce"] = json!(nonce);
    body["at"] = json!(chrono::Utc::now().timestamp_millis());
    let (cmd, ack) = (cmd_dir(), ack_dir());
    paths::ensure_private_dir(&paths::spool_dir());
    paths::ensure_private_dir(&cmd);
    paths::ensure_private_dir(&ack);
    let path = cmd.join(format!("{nonce}.json"));
    crate::prompt::write_atomic(&path, body.to_string().as_bytes()).ok()?;
    if wait.is_zero() {
        return None;
    }
    let want = ack.join(format!("{nonce}.json"));
    let until = std::time::Instant::now() + wait;
    while std::time::Instant::now() < until {
        if let Ok(b) = std::fs::read(&want) {
            let _ = std::fs::remove_file(&want);
            return serde_json::from_slice(&b).ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&path);
    None
}

/// 정리·되돌리기 뒤 — 앱이 떠 있으면 목록·폰을 새로 고치게 한 장 둔다(기다리지 않는다)
fn notify_changed(ids: &[String]) {
    if app_alive() {
        let _ = send_cmd(json!({"op": "changed", "sessions": ids}), Duration::ZERO);
    }
}

// ── tidy · undo ───────────────────────────────────────────────────────

/// 정리 후보(행 번호) — 다시 잰 결과가 끝남 ∧ 마지막 활동 뒤 30분 ∧ (같은 묶음에 더 최근이거나 실행 중인 세션 ∨ 끝난 지 `ended_days` 일).
/// 안전 조건은 부르는 쪽이 트랜잭션 안에서 다시 본다
pub fn tidy_plan(v: &View, now: i64, ended_days: i64) -> Vec<usize> {
    tidy_plan_why(v, now, ended_days).into_iter().map(|(i, _)| i).collect()
}

/// 정리 후보가 된 까닭(폰 미리보기가 보여 준다 — 같은 이름의 더 최근·실행 중 세션이 있으면 `Dup`, 아니면 기간이 지나 `Old`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Dup,
    Old,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Dup => "dup",
            Why::Old => "old",
        }
    }
}

/// [`tidy_plan`] 과 같은 판정 + 까닭(판정은 여기 한 곳)
pub fn tidy_plan_why(v: &View, now: i64, ended_days: i64) -> Vec<(usize, Why)> {
    let mut group_of: HashMap<usize, usize> = HashMap::new();
    for (gi, g) in v.groups.iter().enumerate() {
        for m in &g.members {
            group_of.insert(*m, gi);
        }
    }
    let mut out = Vec::new();
    for (i, r) in v.rows.iter().enumerate() {
        if v.probes[i].life != Life::Ended || now - r.last_ms < TIDY_GRACE_MS {
            continue;
        }
        let dup = group_of
            .get(&i)
            .is_some_and(|gi| v.groups[*gi].members.iter().any(|j| *j != i && (v.probes[*j].life.running() || v.rows[*j].last_ms > r.last_ms)));
        let old = now - r.last_ms > ended_days * 86_400_000;
        if dup {
            out.push((i, Why::Dup));
        } else if old {
            out.push((i, Why::Old));
        }
    }
    out
}

/// 정리 기간(일, 설정 `setting.session_tidy_days` — 1~365, 기본 1)
pub fn tidy_days(conn: &Connection) -> i64 {
    db::setting_i64(conn, ENDED_DAYS_SETTING, 1).clamp(1, 365)
}

/// 지금 묶음·살아 있음·정리 후보 — CLI `tidy` 와 폰 `session_tidy` 가 같은 이 함수로 고른다
pub fn tidy_candidates(conn: &Connection, world: &World, now: i64) -> Result<(View, Vec<(usize, Why)>), &'static str> {
    let days = tidy_days(conn);
    let rows = load_rows(conn).map_err(|_| "db_error")?;
    let v = build(rows, world);
    let plan = tidy_plan_why(&v, now, days);
    Ok((v, plan))
}

/// 정리 미리보기 — 후보 가운데 지금 안전 조건(`archive::safe_to_tidy_ids`)·반드시 답해야 할 사항(`must::open_sessions`)을 통과하는 것(`ok`)과
/// 남길 까닭 수(`kept`). 실행(`tidy_apply`)은 트랜잭션 안에서 같은 검사를 다시 한다
pub struct Preview {
    pub ok: Vec<String>,
    pub kept: archive::Kept,
}

pub fn tidy_preview(conn: &Connection, ids: Vec<String>, now: i64) -> Result<Preview, &'static str> {
    let safe = archive::safe_to_tidy_ids(conn).map_err(|_| "db_error")?;
    let must = crate::must::open_sessions(conn, now);
    let (ok, blocked): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| safe.contains(id) && !must.contains(id));
    let kept = archive::kept_reasons(conn, &blocked, &must);
    Ok(Preview { ok, kept })
}

/// 안전 조건을 볼 세션 범위 — `Listed`: 목록에 나오는(보이는 요청이 있는) 세션(폰·스킬, 예전 그대로) ·
/// `Any`: 요청이 없는 세션까지(데스크톱 세션 정리 — `session_tidy.rs`). 조건 자체(`archive::SAFE_TO_TIDY` + 반드시 답해야 할 사항)는 같다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Listed,
    Any,
}

/// 정리 실행(트랜잭션 안에서 안전 조건을 다시 보고 보관만) — (보관한 id, 남긴 까닭, 묶음 id)
pub fn tidy_apply(conn: &Connection, ids: &[String], now: i64) -> Result<(Vec<String>, archive::Kept, Option<String>), &'static str> {
    tidy_apply_in(conn, ids, now, Scope::Listed)
}

/// [`tidy_apply`] 와 같은 일을 고른 범위의 안전 조건으로 — 한 번 = 한 묶음(meta `session_cli.last_tidy`, 되돌리기는 [`undo_apply`])
pub fn tidy_apply_in(conn: &Connection, ids: &[String], now: i64, scope: Scope) -> Result<(Vec<String>, archive::Kept, Option<String>), &'static str> {
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|_| "db_busy")?;
    let res = (|| -> Result<(Vec<String>, archive::Kept, Option<String>), &'static str> {
        let safe = match scope {
            Scope::Listed => archive::safe_to_tidy_ids(conn),
            Scope::Any => archive::safe_to_tidy_ids_any(conn),
        }
        .map_err(|_| "db_error")?;
        let must = crate::must::open_sessions(conn, now);
        let (ok, blocked): (Vec<String>, Vec<String>) = ids.iter().cloned().partition(|id| safe.contains(id) && !must.contains(id));
        let kept = match scope {
            Scope::Listed => archive::kept_reasons(conn, &blocked, &must),
            Scope::Any => archive::kept_reasons_any(conn, &blocked, &must),
        };
        if ok.is_empty() {
            return Ok((ok, kept, None));
        }
        let at = time::iso_from_ms(now);
        archive::archive_at(conn, &ok, &at).map_err(|_| "db_error")?;
        let batch = crate::relay::hex(&crate::relay::random::<6>());
        db::set_meta(conn, LAST_TIDY_KEY, &json!({"batch": batch, "at": at, "ids": ok}).to_string()).map_err(|_| "db_error")?;
        Ok((ok, kept, Some(batch)))
    })();
    match &res {
        Ok(_) => {
            if conn.execute_batch("COMMIT").is_err() {
                let _ = conn.execute_batch("ROLLBACK");
                return Err("db_error");
            }
        }
        Err(_) => {
            let _ = conn.execute_batch("ROLLBACK");
        }
    }
    res
}

// ── 폰 답으로 시작된 정리·되돌리기의 권한 ─────────────────────────────────

/// 권한 판정에 쓰는 호출 세션 — **조상 프로세스의 Claude 등록부(PID · 프로세스 시작 시각 대조 = `live`)로 확인한 세션만** `Verified`.
/// 환경변수(`CODEX_THREAD_ID`·`CLAUDE_PID`·`CLAUDE_CODE_SESSION_ID`)는 명령 앞에 붙여 바꿀 수 있어 여기서는 믿지 않는다(`Unverified` —
/// Codex 세션·Windows(시작 시각을 대조하지 못함)·터미널에서 직접 부름도 여기). 목록·화면 옮기기의 호출 세션 찾기([`detect_caller`])는 그대로다
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    Verified(String),
    Unverified,
}

pub fn verified_caller() -> Who {
    verified_with(&paths::registry_dir(), &live::OsProcs, &crate::channel::parent_of, std::process::id())
}

fn verified_with(reg: &Path, procs: &dyn Procs, parent: &dyn Fn(u32) -> Option<u32>, me: u32) -> Who {
    let mut pid = me;
    for _ in 0..12 {
        let Some(p) = parent(pid) else { break };
        if p <= 1 {
            break;
        }
        pid = p;
        if let Some(e) = live::registry_entry(reg, pid as i64) {
            if live::entry_life(&e, procs) == Some(Life::Live) {
                return Who::Verified(e.session_id);
            }
        }
    }
    Who::Unverified
}

/// 정리·되돌리기를 막은 까닭(`{"result":"not_allowed","why":…}` — 스킬 안내문이 까닭대로 말한다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deny {
    /// 이 세션에 기록 관리 허용이 없는 폰의 답으로 시작된(또는 방금 들어온) 작업이 있다
    PhoneWork,
    /// PC 의 "폰 답 받기 멈춤" 중인데 폰 답으로 시작된 작업이 있다
    Paused,
    /// 호출한 세션을 확인하지 못했는데 어느 세션엔가 기록 관리 허용이 없는 폰의 작업이 있다
    UnverifiedCaller,
}

impl Deny {
    pub fn code(self) -> &'static str {
        match self {
            Deny::PhoneWork => "phone_work",
            Deny::Paused => "paused",
            Deny::UnverifiedCaller => "unverified_caller",
        }
    }
}

/// 폰 답 기원이 지금 이어지는 기기 — 폰 답(전달 중·전달됨·처리됨, 예약에서 온 줄 포함, 3일 안) 가운데
/// ① 그 답으로 시작된 요청(`result_turn`)이 **아직 끝나지 않은** 것(긴 작업 뒤 "끝나면 정리해" — 시간 창으로는 못 막는다)
/// ② 아직 요청과 이어지지 않은 답(`result_turn` 없음) 가운데 10분 안에 들어왔거나, 그 세션의 끝나지 않은 요청이 시작되기 1분 전 이후에 들어온 것
/// ③ (확인한 세션만) 아직 이어지지 않은 10분 안의 다른 세션 답인데 이 세션이 그 뒤에 생긴 것 — 꺼진 세션을 이어서 실행해 새 세션 ID 가 생긴 경우.
/// `scope` = 확인한 호출 세션(없으면 모든 세션). 끝난 요청과 이어진 폰 답은 보지 않는다(그 뒤 터미널에서 직접 부른 정리를 막지 않게)
fn phone_devices(conn: &Connection, scope: Option<&str>, now: i64) -> rusqlite::Result<Vec<String>> {
    const OPEN: &str = "('running', 'background', 'waiting')";
    let at = "COALESCE(r.delivered_at, r.received_at)";
    let sql = match scope {
        Some(_) => format!(
            "SELECT DISTINCT r.device FROM conoti_reply r
              WHERE r.device IS NOT NULL AND r.device <> 'desktop' AND r.state IN ('delivering', 'delivered', 'handled') AND {at} >= ?3
                AND ( r.result_turn IN (SELECT t.id FROM turn t WHERE t.session_id = ?1 AND t.status IN {OPEN})
                   OR (r.result_turn IS NULL AND r.session_id = ?1 AND ({at} >= ?2
                         OR {at} >= (SELECT strftime('%Y-%m-%dT%H:%M:%fZ', MIN(t.prompt_at), '-60 seconds') FROM turn t WHERE t.session_id = ?1 AND t.status IN {OPEN})))
                   OR (r.result_turn IS NULL AND r.session_id <> ?1 AND {at} >= ?2
                         AND (SELECT first_at FROM session WHERE id = ?1) >= strftime('%Y-%m-%dT%H:%M:%fZ', {at}, '-5 seconds')) )"
        ),
        None => format!(
            "SELECT DISTINCT r.device FROM conoti_reply r
              WHERE r.device IS NOT NULL AND r.device <> 'desktop' AND r.state IN ('delivering', 'delivered', 'handled') AND {at} >= ?3
                AND ( r.result_turn IN (SELECT t.id FROM turn t WHERE t.status IN {OPEN})
                   OR (r.result_turn IS NULL AND ({at} >= ?2
                         OR {at} >= (SELECT strftime('%Y-%m-%dT%H:%M:%fZ', MIN(t.prompt_at), '-60 seconds') FROM turn t
                                      WHERE t.session_id = r.session_id AND t.status IN {OPEN}))) ) AND ?1 IS NULL"
        ),
    };
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map(
        params![scope, time::iso_from_ms(now - PHONE_WINDOW_MS), time::iso_from_ms(now - 3 * 86_400_000)],
        |r| r.get::<_, String>(0),
    )?;
    rows.collect()
}

/// 정리(실행)·되돌리기를 해도 되나 — 폰 답 기원([`phone_devices`])이 있으면 그 기기 전부가 실효 "기록 관리 허용"(`relay::device` — 지운 기기는 거절)이고
/// PC 의 "폰 답 받기 멈춤"이 아닐 때만(폰 rpc `rpc::check_manage` 와 같은 조건). 폰 답 기원이 없으면(터미널·세션에서 직접 부름) 예전 그대로.
/// 호출한 세션을 확인하지 못하면 모든 세션의 폰 답 기원을 본다(환경변수로 다른 세션 ID 를 대도 비켜 가지 못한다). DB 를 못 읽으면 막는다.
/// 한계: 세션의 AI 는 그 세션의 권한으로 셸 명령을 돌리므로(DB 를 직접 고치는 등) 이 검사는 정상 경로의 방어다 — 최종 경계는 그 세션의 권한 설정
pub fn phone_manage_check(conn: &Connection, who: &Who, now: i64) -> Result<(), Deny> {
    let scope = match who {
        Who::Verified(sid) => Some(sid.as_str()),
        Who::Unverified => None,
    };
    let fail = if scope.is_some() { Deny::PhoneWork } else { Deny::UnverifiedCaller };
    let devices = phone_devices(conn, scope, now).map_err(|_| fail)?;
    if devices.is_empty() {
        return Ok(());
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(Deny::Paused);
    }
    if devices.iter().all(|pid| crate::relay::device(conn, pid).is_some_and(|d| d.can_manage)) {
        Ok(())
    } else {
        Err(fail)
    }
}

fn not_allowed(d: Deny) -> Value {
    json!({"result": "not_allowed", "why": d.code()})
}

fn cmd_tidy(o: &Opts, now: i64) -> Result<Value, &'static str> {
    let conn = open_rw()?;
    // 미리보기(--dry-run)는 쓰지 않으므로 막지 않는다
    if !o.dry_run {
        if let Err(d) = phone_manage_check(&conn, &verified_caller(), now) {
            return Ok(not_allowed(d));
        }
    }
    let (v, plan) = tidy_candidates(&conn, &World::now(), now)?;
    let ids: Vec<String> = plan.into_iter().map(|(i, _)| v.rows[i].id.clone()).collect();
    if o.dry_run {
        let pv = tidy_preview(&conn, ids, now)?;
        return Ok(json!({"archived": pv.ok.len(), "dry_run": true, "kept": pv.kept}));
    }
    let (ok, kept, batch) = tidy_apply(&conn, &ids, now)?;
    if !ok.is_empty() {
        notify_changed(&ok);
    }
    Ok(json!({"archived": ok.len(), "kept": kept, "batch": batch}))
}

/// 마지막 정리 묶음(meta `session_cli.last_tidy`) — (원문 JSON, 보관 시각, 세션 id 들). 없으면 None
fn last_batch(conn: &Connection) -> Option<(Value, String, Vec<String>)> {
    let raw = db::get_meta(conn, LAST_TIDY_KEY)?;
    let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let at = v["at"].as_str().unwrap_or("").to_string();
    let ids: Vec<String> = v["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
    Some((v, at, ids))
}

/// 되돌리기가 다시 목록으로 돌릴 세션의 조건 — 그 정리가 매긴 보관 시각 그대로(되돌리기·상태 보기가 같은 이 조건을 쓴다)
const UNDO_MATCH: &str = "id = ?1 AND hidden = 1 AND archived_at = ?2";

/// 지금 되돌릴 수 있는 정리 — 되돌리면 돌아올 세션 수와 그 정리 시각(7일이 지났거나 묶음이 없으면 None). 쓰지 않는다
pub struct UndoStatus {
    pub n: usize,
    pub at_ms: i64,
}

pub fn undo_status(conn: &Connection, now: i64) -> Option<UndoStatus> {
    let (_, at, ids) = last_batch(conn)?;
    let at_ms = time::ms_of_iso(&at).filter(|t| now - t <= UNDO_MS)?;
    let sql = format!("SELECT 1 FROM session WHERE {UNDO_MATCH}");
    let n = ids.iter().filter(|id| conn.query_row(&sql, params![id, at], |_| Ok(())).optional().ok().flatten().is_some()).count();
    Some(UndoStatus { n, at_ms })
}

/// 마지막 정리 묶음을 보관 해제 — 그 정리가 매긴 보관 시각 그대로인 세션만(그 뒤 사람이 다시 보관한 것·이미 돌아온 것은 그대로)
pub fn undo_apply(conn: &Connection, now: i64) -> Result<Value, &'static str> {
    let Some((v, at, ids)) = last_batch(conn) else { return Ok(json!({"restored": 0, "result": "nothing"})) };
    if time::ms_of_iso(&at).is_none_or(|t| now - t > UNDO_MS) {
        return Ok(json!({"restored": 0, "result": "expired"}));
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|_| "db_busy")?;
    let mut back = Vec::new();
    let res = (|| -> rusqlite::Result<()> {
        let sql = format!("UPDATE session SET hidden = 0, archived_at = NULL WHERE {UNDO_MATCH}");
        for id in &ids {
            if conn.execute(&sql, params![id, at])? > 0 {
                back.push(id.clone());
            }
        }
        conn.execute("DELETE FROM meta WHERE key = ?1", params![LAST_TIDY_KEY])?;
        Ok(())
    })();
    if res.is_err() || conn.execute_batch("COMMIT").is_err() {
        let _ = conn.execute_batch("ROLLBACK");
        return Err("db_error");
    }
    Ok(json!({"restored": back.len(), "batch": v["batch"], "ids": back}))
}

fn cmd_undo(now: i64) -> Result<Value, &'static str> {
    let conn = open_rw()?;
    if let Err(d) = phone_manage_check(&conn, &verified_caller(), now) {
        return Ok(not_allowed(d));
    }
    let mut out = undo_apply(&conn, now)?;
    let ids: Vec<String> = out.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
    if !ids.is_empty() {
        notify_changed(&ids);
    }
    if let Some(o) = out.as_object_mut() {
        o.remove("ids"); // 세션 ID 전체는 모델에게 주지 않는다
    }
    Ok(out)
}

// ── 앱 쪽: 명령 스풀 처리(수집 스레드 — `lib.rs`) ─────────────────────────────

/// 화면 옮기기가 묻고 거는 곳(앱은 중계 공유 상태 — 시험은 가짜)
pub trait FocusGate {
    /// 그 기기가 지금 연결돼 있으면 Some(`focus1` 을 알렸나), 아니면 None
    fn phone(&self, pid: &str) -> Option<bool>;
    fn send(&self, ev: FocusEvent);
}

impl FocusGate for crate::relay::Shared {
    fn phone(&self, pid: &str) -> Option<bool> {
        self.phone_focus(pid)
    }
    fn send(&self, ev: FocusEvent) {
        self.push_focus(ev)
    }
}

#[derive(Default)]
pub struct CmdState {
    last_focus_ms: i64,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Drained {
    /// 목록·폰을 새로 고칠 일이 있었다(정리·되돌리기·화면 옮기기의 읽음 표시)
    pub changed: bool,
    pub sessions: Vec<String>,
}

pub fn drain(conn: &Connection, gate: &dyn FocusGate, st: &mut CmdState, now: i64) -> Drained {
    drain_in(&cmd_dir(), &ack_dir(), conn, gate, st, now)
}

fn older_than(p: &Path, ms: i64) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|d| d.as_millis() as i64 > ms)
}

pub fn drain_in(cmd: &Path, ack: &Path, conn: &Connection, gate: &dyn FocusGate, st: &mut CmdState, now: i64) -> Drained {
    let mut d = Drained::default();
    if let Ok(rd) = std::fs::read_dir(ack) {
        // 아무도 가져가지 않은 응답(부른 쪽이 먼저 끝남)
        for e in rd.flatten() {
            if older_than(&e.path(), 60_000) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let Ok(rd) = std::fs::read_dir(cmd) else { return d };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    files.sort();
    for p in files {
        match p.extension().and_then(|x| x.to_str()) {
            Some("json") => {}
            Some("tmp") => {
                if older_than(&p, 60_000) {
                    let _ = std::fs::remove_file(&p);
                }
                continue;
            }
            _ => continue,
        }
        let big = std::fs::metadata(&p).map(|m| m.len() > CMD_MAX_BYTES).unwrap_or(true);
        let bytes = if big { None } else { std::fs::read(&p).ok() };
        let _ = std::fs::remove_file(&p);
        let Some(v) = bytes.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        let at = v["at"].as_i64().unwrap_or(0);
        if now - at > CMD_FRESH_MS || at - now > 5_000 {
            continue;
        }
        match v["op"].as_str() {
            Some("changed") => {
                d.changed = true;
                for s in v["sessions"].as_array().into_iter().flatten().take(500).filter_map(Value::as_str) {
                    if crate::channel::valid_session_id(s) {
                        d.sessions.push(s.to_string());
                    }
                }
            }
            Some("focus") => {
                let (from, to) = (v["from"].as_str().unwrap_or(""), v["to"].as_str().unwrap_or(""));
                let result = focus_apply(conn, gate, st, from, to, now);
                if result == "ok" {
                    d.changed = true;
                    d.sessions.push(from.to_string());
                }
                if let Some(n) = v["nonce"].as_str().filter(|n| valid_nonce(n)) {
                    paths::ensure_private_dir(ack);
                    let _ = crate::prompt::write_atomic(&ack.join(format!("{n}.json")), json!({"result": result}).to_string().as_bytes());
                }
            }
            // 모르는 명령은 버린다(다음 판의 명령을 옛 앱이 받아도 무해)
            _ => {}
        }
    }
    d
}

/// 화면 옮기기 하나 — 대상 기기는 `from` 세션에 10분 안에 전달된 폰 답 가운데 마지막 것의 기기(예약에서 온 줄 제외)
pub fn focus_apply(conn: &Connection, gate: &dyn FocusGate, st: &mut CmdState, from: &str, to: &str, now: i64) -> &'static str {
    let valid = crate::channel::valid_session_id;
    if !valid(from) || !valid(to) {
        return "bad_args";
    }
    let visible = conn
        .query_row("SELECT 1 FROM session WHERE id = ?1 AND hidden = 0", params![to], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some();
    if !visible {
        return "not_found";
    }
    let reply: Option<(String, String, String)> = conn
        .query_row(
            "SELECT r.reply_id, r.device, r.delivered_at FROM conoti_reply r
              WHERE r.session_id = ?1 AND r.device IS NOT NULL AND r.device <> 'desktop'
                AND r.state IN ('delivered', 'handled') AND r.delivered_at >= ?2
                AND r.sched IS NULL AND NOT EXISTS (SELECT 1 FROM schedule_run x WHERE x.reply_id = r.reply_id)
              ORDER BY r.delivered_at DESC LIMIT 1",
            params![from, time::iso_from_ms(now - PHONE_WINDOW_MS)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    let Some((rid, device, delivered_at)) = reply else { return "not_phone" };
    match gate.phone(&device) {
        None => return "phone_offline",
        Some(false) => return "old_phone",
        Some(true) => {}
    }
    if now - st.last_focus_ms < FOCUS_GAP_MS {
        return "busy";
    }
    st.last_focus_ms = now;
    gate.send(FocusEvent { pid: device, sid: to.to_string(), rid });
    // 이 명령을 실은 요청(그 폰 답으로 시작된 요청)은 읽음·알림 완료로 — 확인 답("옮겼어요")으로 "새 결과" 푸시가 울리지 않게.
    // 그 답보다 앞서 돌던 다른 요청은 건드리지 않는다(앱에서 온 말 · 전달 시각 이후에 시작한 것만)
    let since = time::ms_of_iso(&delivered_at).map(|t| time::iso_from_ms(t - 5_000)).unwrap_or(delivered_at);
    let _ = conn.execute(
        "UPDATE turn SET read_at = COALESCE(read_at, ?3), notified = 1
          WHERE session_id = ?1 AND hidden = 0 AND origin = 'inbox' AND prompt_at >= ?2",
        params![from, since, time::iso_from_ms(now)],
    );
    "ok"
}

#[cfg(test)]
#[path = "session_cli_tests.rs"]
mod tests;
