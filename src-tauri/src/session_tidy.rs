//! 세션 정리 분석·적용 — 데스크톱의 "세션 정리" 버튼과 하루 한 번 자동 확인(0.13.0). **규칙만 쓴다**(앱은 모델을 부르지 않는다 —
//! 앱 AI·잉크·에너지 없음). 규격은 `docs/SESSION-SKILL.md` §6-2.
//!
//! | 분류 | 조건(살아 있음은 지금 다시 잰다 — `live.rs`) | 기본 |
//! |---|---|---|
//! | `dup` 끝난 중복 | 끝남 ∧ 마지막 활동 뒤 30분 ∧ 요청 있음 ∧ 같은 묶음(`session_cli::build`)의 **요청 있는** 다른 세션이 실행 중이거나 더 최근 | 정리(보관) |
//! | `unnamed` 이름 없는 세션 | 끝남 ∧ 30분 ∧ 이름 없음 ∧ 요청 1건 이상 ∧ 마지막 활동 뒤 N일(기본 7) | 정리(보관) |
//! | `old` 이름 있는 오래된 세션 | 끝남 ∧ 30분 ∧ 이름 있음 ∧ 요청 1건 이상 ∧ 마지막 활동 뒤 N일(기본 14) | 남기기(사용자가 고르면 정리) |
//! | `idle` 오래 쉬는 실행 중 세션 | 실행 중(`live`·`live?`) ∧ 쉬는 중 ∧ 요청 있음 ∧ 마지막 활동 뒤 N일(기본 3) | 보이기만 — 정리 선택지 없음 |
//! | `empty` 기록 없는 빈 세션 | 끝남 ∧ 30분 ∧ 요청 0건(이름 유무와 무관) — 세션 목록·폰 목록에 나오지 않는다(목록은 요청이 있는 세션만) | 정리(보관) — 배지·요약 수에는 넣지 않는다 |
//!
//! - **배지·요약의 "정리 권장" 수는 목록에 보이는 세션(dup·unnamed)만** 센다(`Analysis::badge`). 빈 세션은 따로 세고, [권장대로 한 번에 정리]와
//!   자동 보관에는 함께 든다(`Analysis::recommended`). 같은 이름 묶음 판정도 목록에 보이는(요청 있는) 세션끼리만 — 폰·스킬의 묶음(`load_rows`)과 같다.
//! - 정리할 수 있는 분류(dup·unnamed·old·empty)는 기존 안전 조건(`archive::SAFE_TO_TIDY` — 고정·이력 보관·DB 상 실행 중·진행 중·
//!   안 읽은 결과·전달 대기·걸린 예약)과 반드시 답해야 할 사항(`must::open_sessions`)을 통과한 것만 싣는다. `live?`·`unknown` 은 정리하지 않는다.
//! - 적용은 **다시 고른** 결과에 든 것만 `session_cli::tidy_apply_in`(`BEGIN IMMEDIATE` 안에서 같은 조건을 다시 보고 `archive::archive_at`)
//!   으로 보관한다 — 지우지 않는다. 한 번 = 한 묶음(meta `session_cli.last_tidy` — 폰·스킬과 같은 기록, 되돌리기는 `session_cli::undo_apply` 7일).
//! - 요청이 하나도 없는 세션(훅만 온 세션 — 목록에는 안 나오지만 쌓인다)도 본다. 마지막 활동 = 요청·세션 기록·훅 시각 가운데 가장 늦은 것.
//! - 폰(`relay/sess_rpc.rs`)·스킬(`session_cli` `tidy`)의 고르기·안전 조건 범위는 그대로다 — 이 규칙은 데스크톱 분석·적용·자동 정리에만.
//! - 자동(설정 `setting.session_tidy_auto`): 0 끄기 · 1 제안만(기본 — 하루 한 번 분석해 버튼 배지만) · 2 권장 항목 자동 보관(dup·unnamed·empty —
//!   old·idle 은 넣지 않는다). 자동 보관 알림은 보이는 세션 수와 빈 세션 수를 나눠 적는다.
//!   로그에는 개수만 남긴다(세션 이름·경로·글 없음).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{Emitter, Manager, State};

use crate::live::Life;
use crate::session_cli::{self, Row, Scope, View, World};
use crate::{archive, db, time, AppState};

/// 자동 정리 방식(설정 `setting.session_tidy_auto`) — 0 끄기 · 1 제안만 · 2 권장 항목 자동 보관
pub const MODE_SETTING: &str = "session_tidy_auto";
pub const UNNAMED_DAYS_SETTING: &str = "session_tidy_unnamed_days";
pub const OLD_DAYS_SETTING: &str = "session_tidy_old_days";
pub const IDLE_DAYS_SETTING: &str = "session_tidy_idle_days";
pub const MODE_OFF: i64 = 0;
pub const MODE_SUGGEST: i64 = 1;
pub const MODE_AUTO: i64 = 2;
/// 기본은 제안만 — 자동 보관은 사용자가 켜야 돈다
pub const DEFAULT_MODE: i64 = MODE_SUGGEST;
pub const DAY_MS: i64 = 86_400_000;
/// 자동 확인 주기(앱이 켜져 있을 때 하루 한 번 — 마지막 확인 시각은 meta)
pub const DAILY_MS: i64 = DAY_MS;
/// 수집 스레드가 "하루가 지났나"를 보는 간격 · 앱을 켠 뒤 첫 확인까지(첫 수집이 자리 잡게)
pub const CHECK_EVERY: Duration = Duration::from_secs(600);
pub const FIRST_CHECK: Duration = Duration::from_secs(120);
/// 한 번에 고를 수 있는 세션 수
pub const APPLY_MAX: usize = 5_000;

const LAST_RUN_KEY: &str = "session_tidy.last_run";
const BADGE_KEY: &str = "session_tidy.badge";
const LAST_AUTO_KEY: &str = "session_tidy.last_auto";
/// 화면에 알리는 이벤트(상태 [`Status`]) · 자동 보관 결과(`{n}`)
pub const EVENT: &str = "session-tidy";
pub const EVENT_AUTO: &str = "session-tidy-auto";

/// 설정 값 검사(`api::check_setting` 이 부른다) — 이 파일의 키가 아니면 None
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    match key {
        MODE_SETTING => Some((MODE_OFF..=MODE_AUTO).contains(&value)),
        UNNAMED_DAYS_SETTING | OLD_DAYS_SETTING | IDLE_DAYS_SETTING => Some((1..=365).contains(&value)),
        _ => None,
    }
}

pub fn mode(conn: &Connection) -> i64 {
    let m = db::setting_i64(conn, MODE_SETTING, DEFAULT_MODE);
    if (MODE_OFF..=MODE_AUTO).contains(&m) {
        m
    } else {
        DEFAULT_MODE
    }
}

/// 기준 일수
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Cfg {
    pub unnamed_days: i64,
    pub old_days: i64,
    pub idle_days: i64,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg { unnamed_days: 7, old_days: 14, idle_days: 3 }
    }
}

impl Cfg {
    pub fn load(conn: &Connection) -> Cfg {
        let d = Cfg::default();
        let get = |k: &str, v: i64| db::setting_i64(conn, k, v).clamp(1, 365);
        Cfg { unnamed_days: get(UNNAMED_DAYS_SETTING, d.unnamed_days), old_days: get(OLD_DAYS_SETTING, d.old_days), idle_days: get(IDLE_DAYS_SETTING, d.idle_days) }
    }
}

// ── 세션 행 ──────────────────────────────────────────────────────────

/// 분석에 쓰는 덧붙임(행 번호는 `View::rows` 와 같다)
#[derive(Clone, Debug, Default)]
pub struct Extra {
    /// 보이는 요청 수
    pub turns: i64,
    /// 마지막 활동 — 요청·세션 기록·훅 시각 가운데 가장 늦은 것. 기록이 전혀 없으면 None
    pub last: Option<i64>,
    /// 화면용 — 목록에 보이는 이름(이름 없는 세션은 첫 요청 첫 줄·폴더 이름)
    pub label: Option<String>,
    pub project: Option<String>,
}

/// 보관 안 한 세션 **전부**(요청이 없는 세션 포함) — `session_cli::Row` 꼴 + 덧붙임
pub fn load(conn: &Connection) -> rusqlite::Result<(Vec<Row>, Vec<Extra>)> {
    let mut st = conn.prepare(
        "SELECT s.id, s.live_name, s.title, s.agent_name, s.agent, s.project_dir, a.first_at, a.last_at, COALESCE(a.active, 0), COALESCE(a.n, 0),
                s.last_at, (SELECT MAX(h.at) FROM hook_event h WHERE h.session_id = s.id), s.first_at,
                CASE WHEN TRIM(COALESCE(s.live_name, s.title, s.agent_name, '')) = ''
                     THEN (SELECT prompt_text FROM turn t0 WHERE t0.session_id = s.id AND t0.hidden = 0 ORDER BY seq LIMIT 1) END
           FROM session s
           LEFT JOIN (SELECT session_id, COUNT(*) AS n, MIN(prompt_at) AS first_at, MAX(COALESCE(ended_at, last_activity_at, prompt_at)) AS last_at,
                             SUM(status IN ('running','background','waiting')) AS active
                        FROM turn WHERE hidden = 0 GROUP BY session_id) a ON a.session_id = s.id
          WHERE s.hidden = 0",
    )?;
    let mut rows = Vec::new();
    let mut extra = Vec::new();
    let it = st.query_map([], |r| {
        let ms = |v: Option<String>| v.as_deref().and_then(time::ms_of_iso);
        let name = session_cli::user_name([r.get(1)?, r.get(2)?, r.get(3)?]);
        let dir: Option<String> = r.get(5)?;
        let turn_last = ms(r.get(7)?);
        let last = [turn_last, ms(r.get(10)?), ms(r.get(11)?), ms(r.get(12)?)].into_iter().flatten().max();
        let first_prompt: Option<String> = r.get(13)?;
        let label = if name.is_some() {
            name.clone()
        } else {
            let (n, _) = crate::api::display_name(None, None, None, first_prompt, &dir);
            Some(n)
        };
        let row = Row {
            id: r.get(0)?,
            agent: crate::api::agent_of(r.get(4)?),
            name,
            dir: dir.clone(),
            first_ms: ms(r.get(6)?),
            last_ms: last.unwrap_or(0),
            busy: r.get::<_, i64>(8)? > 0,
        };
        Ok((row, Extra { turns: r.get(9)?, last, label, project: crate::api::project_name(&dir) }))
    })?;
    for (row, x) in it.flatten() {
        rows.push(row);
        extra.push(x);
    }
    Ok((rows, extra))
}

// ── 분류 ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Dup,
    Unnamed,
    Old,
    Idle,
    /// 요청이 하나도 없는 끝난 세션 — 목록에 나오지 않는다(배지·요약 수에서 뺀다)
    Empty,
}

impl Kind {
    /// 고정 코드(직렬화 이름과 같다 — 폰 계약 RELAY §4-6 의 `tidy.kind`·`groups`)
    pub fn code(self) -> &'static str {
        match self {
            Kind::Dup => "dup",
            Kind::Unnamed => "unnamed",
            Kind::Old => "old",
            Kind::Idle => "idle",
            Kind::Empty => "empty",
        }
    }
}

/// 분류된 까닭(화면이 한 줄로 옮긴다)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// 같은 이름의 세션이 실행 중
    DupRunning,
    /// 같은 이름의 더 최근 세션이 있다
    DupNewer,
    /// 요청 기록이 없다(목록에 나오지 않는 빈 세션)
    Empty,
    /// 이름 없이 N일 넘게 조용
    Quiet,
    /// 이름 있는 세션이 N일 넘게 조용
    Old,
    /// 실행 중인데 N일 넘게 쉬는 중
    Idle,
}

/// 분류 하나(안전 조건을 보기 전) — `i` 는 `View::rows` 의 행 번호
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cand {
    pub i: usize,
    pub kind: Kind,
    pub why: Why,
}

/// 같은 이름 묶음 번호(행 번호 → 묶음 번호)
fn groups_of(v: &View) -> HashMap<usize, usize> {
    let mut group_of: HashMap<usize, usize> = HashMap::new();
    for (gi, g) in v.groups.iter().enumerate() {
        for m in &g.members {
            group_of.insert(*m, gi);
        }
    }
    group_of
}

/// 이 세션이 **끝난 세션이라면** 받을 분류 — 살아 있음은 부르는 쪽이 본다. 30분 유예 안이거나 어느 규칙에도 안 들면 None
fn ended_rule(v: &View, extra: &[Extra], i: usize, now: i64, cfg: &Cfg, group_of: &HashMap<usize, usize>) -> Option<(Kind, Why)> {
    let r = &v.rows[i];
    let last = extra.get(i).and_then(|x| x.last);
    let turns = extra.get(i).map(|x| x.turns).unwrap_or(0);
    let quiet_for = |days: i64| last.is_none_or(|l| now - l >= days * DAY_MS);
    // 막 꺼진 세션은 이어서 실행될 수 있다 — 30분 기다린다(기록이 전혀 없으면 기다릴 시각도 없다)
    if in_grace(last, now) {
        return None;
    }
    // 요청이 없는 세션은 목록에 나오지 않는다 — 이름이 있어도 빈 세션으로만 센다
    if turns == 0 {
        return Some((Kind::Empty, Why::Empty));
    }
    if let Some(gi) = group_of.get(&i) {
        // 같은 이름의 다른 세션도 목록에 보이는 것(요청 있음)만 — 폰·스킬의 묶음(`load_rows`)과 같다
        let others: Vec<usize> = v.groups[*gi].members.iter().copied().filter(|j| *j != i && extra.get(*j).is_some_and(|x| x.turns > 0)).collect();
        if others.iter().any(|j| v.probes[*j].life.running()) {
            return Some((Kind::Dup, Why::DupRunning));
        }
        if others.iter().any(|j| v.rows[*j].last_ms > r.last_ms) {
            return Some((Kind::Dup, Why::DupNewer));
        }
    }
    if r.name.is_none() {
        return quiet_for(cfg.unnamed_days).then_some((Kind::Unnamed, Why::Quiet));
    }
    quiet_for(cfg.old_days).then_some((Kind::Old, Why::Old))
}

fn in_grace(last: Option<i64>, now: i64) -> bool {
    last.is_some_and(|l| now - l < session_cli::TIDY_GRACE_MS)
}

/// 규칙 분류(DB 없음) — 분석과 적용이 같은 이 함수로 고른다
pub fn classify(v: &View, extra: &[Extra], now: i64, cfg: &Cfg) -> Vec<Cand> {
    let group_of = groups_of(v);
    let mut out = Vec::new();
    for i in 0..v.rows.len() {
        let p = &v.probes[i];
        let last = extra.get(i).and_then(|x| x.last);
        let turns = extra.get(i).map(|x| x.turns).unwrap_or(0);
        if p.life.running() {
            // 쉬는 중(일하는 중·허락 대기 아님)이고 오래 조용하다 — 보이기만 한다(DB 상 실행 중인 세션은 보관할 수 없다).
            // 요청이 없는 실행 중 세션은 목록에 없으니 안내하지 않는다
            let resting = !matches!(p.status.as_deref(), Some("busy") | Some("waiting"));
            if resting && turns > 0 && last.is_some_and(|l| now - l >= cfg.idle_days * DAY_MS) {
                out.push(Cand { i, kind: Kind::Idle, why: Why::Idle });
            }
            continue;
        }
        // 알 수 없음(Windows Codex 등)은 정리하지 않는다
        if p.life != Life::Ended {
            continue;
        }
        if let Some((kind, why)) = ended_rule(v, extra, i, now, cfg, &group_of) {
            out.push(Cand { i, kind, why });
        }
    }
    out
}

// ── 남는 까닭 ──────────────────────────────────────────────────────────

/// 정리하지 않고 남는 까닭(화면이 짧은 배지 문구로 옮긴다 — `src/sessionTidy.ts` `REASON_LABEL`).
/// **선언 순서가 중요도 순**이다(앞이 먼저 보인다 · 화면은 둘까지)
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// 고정됨
    Pinned,
    /// 실행 중(다시 잰 결과 — 등록부·시작 시각 대조)
    Running,
    /// 실행 중인지 확인할 수 없음(`live?` — 시작 시각을 대조하지 못하는 OS 등)
    Unsure,
    /// 실행 여부를 판정할 수 없음(`unknown` — Windows 의 Codex 등)
    Unknown,
    /// 진행 중인 요청
    Active,
    /// 앱 기록에는 아직 실행 중(DB `live_status`)
    DbLive,
    /// 반드시 답해야 할 사항
    Must,
    /// 전달 대기 말
    Pending,
    /// 걸린 예약
    Sched,
    /// 안 읽은 결과
    Unread,
    /// /clear 뒤 이력으로 보관
    History,
    /// 최근 30분 안 활동
    Recent,
    /// 같은 이름 묶음에서 가장 최근 세션
    Latest,
    /// 이름 있는 오래된 세션 — 기본 해제(체크하면 정리)
    OldDefault,
}

impl Reason {
    /// 고정 코드(직렬화 이름과 같다 — 화면 `REASON_LABEL` · 폰 계약 RELAY §4-6 의 `tidy.keep`)
    pub fn code(self) -> &'static str {
        match self {
            Reason::Pinned => "pinned",
            Reason::Running => "running",
            Reason::Unsure => "unsure",
            Reason::Unknown => "unknown",
            Reason::Active => "active",
            Reason::DbLive => "db_live",
            Reason::Must => "must",
            Reason::Pending => "pending",
            Reason::Sched => "sched",
            Reason::Unread => "unread",
            Reason::History => "history",
            Reason::Recent => "recent",
            Reason::Latest => "latest",
            Reason::OldDefault => "old_default",
        }
    }

    /// 모든 까닭(중요도 순) — 시험이 직렬화 이름·순서를 대조한다
    #[cfg(test)]
    pub const ALL: [Reason; 14] = [
        Reason::Pinned,
        Reason::Running,
        Reason::Unsure,
        Reason::Unknown,
        Reason::Active,
        Reason::DbLive,
        Reason::Must,
        Reason::Pending,
        Reason::Sched,
        Reason::Unread,
        Reason::History,
        Reason::Recent,
        Reason::Latest,
        Reason::OldDefault,
    ];
}

/// 남는 까닭은 둘까지(중요한 것부터)
pub const REASONS_MAX: usize = 2;

fn top(mut r: Vec<Reason>) -> Vec<Reason> {
    r.sort_unstable();
    r.dedup();
    r.truncate(REASONS_MAX);
    r
}

fn life_reason(l: Life) -> Option<Reason> {
    match l {
        Life::Live => Some(Reason::Running),
        Life::Maybe => Some(Reason::Unsure),
        Life::Unknown => Some(Reason::Unknown),
        Life::Ended => None,
    }
}

/// 안전 조건 표시 → 까닭(반드시 답해야 할 사항 포함)
fn flag_reasons(f: Option<&archive::TidyFlags>, must: bool) -> Vec<Reason> {
    let mut r = Vec::new();
    if let Some(f) = f {
        for (on, why) in [
            (f.pinned, Reason::Pinned),
            (f.active, Reason::Active),
            (f.live, Reason::DbLive),
            (f.pending, Reason::Pending),
            (f.sched, Reason::Sched),
            (f.unread, Reason::Unread),
            (f.history, Reason::History),
        ] {
            if on {
                r.push(why);
            }
        }
    }
    if must {
        r.push(Reason::Must);
    }
    r
}

// ── 분석 ──────────────────────────────────────────────────────────────

/// 화면에 싣는 한 줄
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: String,
    /// 사용자가 붙인 이름 — 없으면 null("이름 없음")
    pub name: Option<String>,
    /// 목록에 보이는 이름(이름 없는 세션은 첫 요청 첫 줄·폴더 이름 — 알아보기용)
    pub label: Option<String>,
    pub project: Option<String>,
    pub agent: &'static str,
    pub last_at: Option<String>,
    pub turns: i64,
    pub kind: Kind,
    pub why: Why,
    /// 권장대로면 보관한다(미리 체크) — dup·unnamed·empty
    pub recommend: bool,
    /// 보관을 고를 수 있나 — 실행 중(`idle`)은 false
    pub can_tidy: bool,
    /// live · live? · ended
    pub life: &'static str,
    /// 기본으로 남는 까닭(`old` = 기본 해제 · `idle` = 실행 중) — 그 밖은 빈 배열
    pub reasons: Vec<Reason>,
}

/// 정리할 수 없는(남는) 세션 한 줄 — 목록에 보이는 세션만. 체크할 수 없다
#[derive(Clone, Debug, Serialize)]
pub struct Held {
    pub id: String,
    pub name: Option<String>,
    pub label: Option<String>,
    pub project: Option<String>,
    pub agent: &'static str,
    pub last_at: Option<String>,
    pub turns: i64,
    /// 같은 이름 묶음(목록에 보이는 세션이 둘 이상)의 이름 — 대표의 이름. 묶음이 아니면 null
    pub group: Option<String>,
    /// 그 묶음의 대표(실행 중 > … > 가장 최근)
    pub rep: bool,
    /// 남는 까닭 — 중요한 것부터 둘까지
    pub reasons: Vec<Reason>,
    pub life: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Analysis {
    pub items: Vec<Item>,
    /// 남는 세션과 그 까닭 — ① 규칙엔 들었지만 안전 조건에 걸린 것 ② 같은 이름 묶음에서 정리 대상이 아닌 것(대표 포함)
    /// ③ 실행 중인지 확인할 수 없어 보류한 것(`live?`·`unknown`). 같은 이름 묶음끼리 모아 묶음 순서대로
    pub held: Vec<Held>,
    /// 분류에는 들었지만 안전 조건으로 뺀 세션의 까닭별 수(한 세션이 여러 까닭에 들 수 있다)
    pub kept: archive::Kept,
    /// 그렇게 뺀 세션 수
    pub excluded: usize,
    pub cfg: Cfg,
    pub at: String,
}

impl Analysis {
    /// 권장대로 보관할 세션(dup·unnamed·empty) — [권장대로 한 번에 정리]·자동 보관
    pub fn recommended(&self) -> Vec<String> {
        self.items.iter().filter(|i| i.recommend && i.can_tidy).map(|i| i.id.clone()).collect()
    }

    /// 버튼 배지·요약의 "정리 권장" 수 — 목록에 보이는 세션만(빈 세션 제외)
    pub fn badge(&self) -> usize {
        self.items.iter().filter(|i| i.recommend && i.can_tidy && i.kind != Kind::Empty).count()
    }

    /// 목록에 나오지 않는 빈 세션 수(정리할 수 있는 것) — 화면은 줄에서 센다(`src/sessionTidy.ts` `countsOf`)
    #[cfg(test)]
    pub fn empty(&self) -> usize {
        self.items.iter().filter(|i| i.kind == Kind::Empty && i.can_tidy).count()
    }
}

fn is_tidy(k: Kind) -> bool {
    k != Kind::Idle
}

pub fn analyze(conn: &Connection, world: &World, now: i64, cfg: &Cfg) -> Result<Analysis, &'static str> {
    let (rows, extra) = load(conn).map_err(|_| "db_error")?;
    let v = session_cli::build(rows, world);
    analyze_view(conn, &v, &extra, now, cfg)
}

/// 분류 + 안전 조건(지금 값 — 적용은 트랜잭션 안에서 다시 본다) + 남는 세션의 까닭
pub fn analyze_view(conn: &Connection, v: &View, extra: &[Extra], now: i64, cfg: &Cfg) -> Result<Analysis, &'static str> {
    let cands = classify(v, extra, now, cfg);
    let safe = archive::safe_to_tidy_ids_any(conn).map_err(|_| "db_error")?;
    let flags = archive::tidy_flags_any(conn).map_err(|_| "db_error")?;
    let must = crate::must::open_sessions(conn, now);
    let blocked: Vec<String> = cands
        .iter()
        .filter(|c| is_tidy(c.kind))
        .map(|c| v.rows[c.i].id.clone())
        .filter(|id| !safe.contains(id) || must.contains(id))
        .collect();
    // 까닭별 수 — `archive::kept_reasons_any` 와 같은 셈(실행 중 = 진행 중 ∨ DB 상 실행 중)을 한 번 읽은 표시로
    let mut kept = archive::Kept::default();
    for id in &blocked {
        if let Some(f) = flags.get(id) {
            kept.pinned += f.pinned as i64;
            kept.unread += f.unread as i64;
            kept.active += (f.active || f.live) as i64;
            kept.pending += f.pending as i64;
            kept.sched += f.sched as i64;
            kept.history += f.history as i64;
            kept.must += must.contains(id) as i64;
        }
    }
    let blocked_set: HashSet<&str> = blocked.iter().map(String::as_str).collect();
    let row_of = |i: usize| {
        let r = &v.rows[i];
        let x = extra.get(i).cloned().unwrap_or_default();
        (r, x)
    };
    let mut items: Vec<Item> = cands
        .iter()
        .filter(|c| !is_tidy(c.kind) || !blocked_set.contains(v.rows[c.i].id.as_str()))
        .map(|c| {
            let (r, x) = row_of(c.i);
            let reasons = match c.kind {
                Kind::Old => vec![Reason::OldDefault],
                Kind::Idle => life_reason(v.probes[c.i].life).into_iter().collect(),
                _ => Vec::new(),
            };
            Item {
                id: r.id.clone(),
                name: r.name.clone(),
                label: x.label,
                project: x.project,
                agent: r.agent,
                last_at: x.last.map(time::iso_from_ms),
                turns: x.turns,
                kind: c.kind,
                why: c.why,
                recommend: matches!(c.kind, Kind::Dup | Kind::Unnamed | Kind::Empty),
                can_tidy: is_tidy(c.kind),
                life: v.probes[c.i].life.label(),
                reasons,
            }
        })
        .collect();
    // 분류 순 → 최근 활동 순(기록 없음은 뒤로)
    items.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| b.last_at.cmp(&a.last_at)).then_with(|| a.id.cmp(&b.id)));

    // ── 남는 세션 — 목록에 보이는(요청 있는) 것만 ──
    let shown: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let group_of = groups_of(v);
    let visible = |i: usize| extra.get(i).is_some_and(|x| x.turns > 0);
    // 목록에 보이는 세션이 둘 이상인 같은 이름 묶음
    let multi: HashSet<usize> = v.groups.iter().enumerate().filter(|(_, g)| g.members.iter().filter(|m| visible(**m)).count() >= 2).map(|(gi, _)| gi).collect();
    let mut why_of: HashMap<usize, Vec<Reason>> = HashMap::new();
    for (i, row) in v.rows.iter().enumerate() {
        if !visible(i) || shown.contains(row.id.as_str()) {
            continue;
        }
        let life = v.probes[i].life;
        let in_multi = group_of.get(&i).is_some_and(|gi| multi.contains(gi));
        let mut r = Vec::new();
        if blocked_set.contains(row.id.as_str()) {
            // ① 규칙엔 들었지만 안전 조건에 걸림
            r = flag_reasons(flags.get(&row.id), must.contains(&row.id));
        } else if in_multi {
            // ② 같은 이름 묶음에서 정리 대상이 아님 — 실행 중·확인 불가·30분 안·가장 최근
            match life_reason(life) {
                Some(l) => r.push(l),
                None if in_grace(extra[i].last, now) => r.push(Reason::Recent),
                None => r.push(Reason::Latest),
            }
            r.extend(flag_reasons(flags.get(&row.id), must.contains(&row.id)));
        } else if matches!(life, Life::Maybe | Life::Unknown) {
            // ③ 끝났다면 규칙에 들었을 세션 — 실행 중인지 몰라 보류(Windows 등)
            if ended_rule(v, extra, i, now, cfg, &group_of).is_some_and(|(k, _)| k != Kind::Empty) {
                r.extend(life_reason(life));
                r.extend(flag_reasons(flags.get(&row.id), must.contains(&row.id)));
            }
        }
        if !r.is_empty() {
            why_of.insert(i, top(r));
        }
    }
    let held_of = |i: usize, group: Option<String>, rep: bool, reasons: Vec<Reason>| {
        let (r, x) = row_of(i);
        Held {
            id: r.id.clone(),
            name: r.name.clone(),
            label: x.label,
            project: x.project,
            agent: r.agent,
            last_at: x.last.map(time::iso_from_ms),
            turns: x.turns,
            group,
            rep,
            reasons,
            life: v.probes[i].life.label(),
        }
    };
    let mut held = Vec::new();
    // 같은 이름 묶음끼리 — 묶음 순서(대표가 실행 중인 묶음부터)·묶음 안은 대표부터
    for (gi, g) in v.groups.iter().enumerate() {
        if !multi.contains(&gi) {
            continue;
        }
        let name = v.rows[g.members[0]].name.clone();
        for (k, m) in g.members.iter().enumerate() {
            if let Some(r) = why_of.remove(m) {
                held.push(held_of(*m, name.clone(), k == 0, r));
            }
        }
    }
    // 묶음이 아닌 것 — 최근 활동 순
    let mut rest: Vec<(usize, Vec<Reason>)> = why_of.into_iter().collect();
    rest.sort_by(|a, b| v.rows[b.0].last_ms.cmp(&v.rows[a.0].last_ms).then_with(|| v.rows[a.0].id.cmp(&v.rows[b.0].id)));
    for (i, r) in rest {
        held.push(held_of(i, None, false, r));
    }
    Ok(Analysis { items, held, kept, excluded: blocked.len(), cfg: *cfg, at: time::iso_from_ms(now) })
}

// ── 적용 ──────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct Applied {
    /// 보관한 수(빈 세션 포함)
    pub archived: usize,
    /// 그 가운데 목록에 나오지 않는 빈 세션 수
    pub empty: usize,
    /// 고른 것 가운데 보관하지 않은 수(= 바뀜 + 안전 조건으로 남김)
    pub skipped: usize,
    /// 분석 뒤 상태가 바뀌어(다시 켜짐·새 활동·이미 보관됨·실행 중 등) 이번 정리 대상이 아니게 된 수
    pub changed: usize,
    /// 안전 조건으로 남긴 까닭별 수(트랜잭션 안에서 다시 본 결과)
    pub kept: archive::Kept,
    pub batch: Option<String>,
    /// 보관한 세션 id(화면이 보던 세션을 닫는 데 쓴다)
    pub ids: Vec<String>,
    /// 되돌리기 — `{n, at, until}` 또는 null
    pub undo: Value,
}

pub fn apply(conn: &Connection, world: &World, ids: &[String], now: i64, cfg: &Cfg) -> Result<Applied, &'static str> {
    let (rows, extra) = load(conn).map_err(|_| "db_error")?;
    let v = session_cli::build(rows, world);
    apply_view(conn, &v, &extra, ids, now, cfg)
}

/// 고른 세션 가운데 **지금 다시 고른** 정리 대상(dup·unnamed·old)에 든 것만 보관 — 안전 조건은 `tidy_apply_in` 이 트랜잭션 안에서 다시 본다
pub fn apply_view(conn: &Connection, v: &View, extra: &[Extra], ids: &[String], now: i64, cfg: &Cfg) -> Result<Applied, &'static str> {
    if ids.len() > APPLY_MAX {
        return Err("too_many");
    }
    let want: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let cands: Vec<Cand> = classify(v, extra, now, cfg).into_iter().filter(|c| is_tidy(c.kind) && want.contains(v.rows[c.i].id.as_str())).collect();
    let eligible: Vec<String> = cands.iter().map(|c| v.rows[c.i].id.clone()).collect();
    let empty_ids: HashSet<&str> = cands.iter().filter(|c| c.kind == Kind::Empty).map(|c| v.rows[c.i].id.as_str()).collect();
    let changed = want.len() - eligible.len();
    let (ok, kept, batch) = if eligible.is_empty() { (Vec::new(), archive::Kept::default(), None) } else { session_cli::tidy_apply_in(conn, &eligible, now, Scope::Any)? };
    let empty = ok.iter().filter(|id| empty_ids.contains(id.as_str())).count();
    Ok(Applied { archived: ok.len(), empty, skipped: want.len() - ok.len(), changed, kept, batch, ids: ok, undo: undo_json(conn, now) })
}

/// 되돌리기 상태 — `{n, at, until}` 또는 null(없음·7일 지남·되돌릴 세션이 남지 않음)
pub fn undo_json(conn: &Connection, now: i64) -> Value {
    match session_cli::undo_status(conn, now) {
        Some(u) if u.n > 0 => json!({"n": u.n, "at": time::iso_from_ms(u.at_ms), "until": time::iso_from_ms(u.at_ms + session_cli::UNDO_MS)}),
        _ => Value::Null,
    }
}

// ── 배지 · 하루 한 번 ──────────────────────────────────────────────────

/// 자동 보관 알림 한 줄(개수만) — 목록에 보이는 세션과 목록에 나오지 않는 빈 세션을 나눠 적는다(화면 `src/sessionTidy.ts` `autoLine` 과 같은 꼴)
pub fn auto_line(visible: usize, empty: usize) -> String {
    let mut parts = Vec::new();
    if visible > 0 {
        parts.push(format!("목록의 세션 {visible}개"));
    }
    if empty > 0 {
        parts.push(format!("목록에 나오지 않는 빈 세션 {empty}개"));
    }
    format!("세션 정리 규칙으로 {}를 보관했습니다 — 7일 안에 되돌릴 수 있습니다", parts.join(" · "))
}

fn set_badge(conn: &Connection, n: usize, now: i64) {
    let _ = db::set_meta(conn, BADGE_KEY, &json!({"n": n, "at": time::iso_from_ms(now)}).to_string());
}

fn meta_json(conn: &Connection, key: &str) -> Option<Value> {
    db::get_meta(conn, key).and_then(|s| serde_json::from_str::<Value>(&s).ok())
}

/// 하루 한 번 확인한 결과
#[derive(Debug, PartialEq, Eq)]
pub struct Daily {
    pub mode: i64,
    /// 남은 정리 권장 수(버튼 배지 — 목록에 보이는 세션만)
    pub badge: usize,
    /// 자동 보관한 세션(제안만이면 비어 있다 — 빈 세션 포함)
    pub archived: Vec<String>,
    /// 그 가운데 목록에 나오지 않는 빈 세션 수
    pub empty: usize,
}

/// 하루 한 번(앱이 켜져 있을 때 — 수집 스레드가 부른다). 꺼짐이면 아무것도 하지 않고, 마지막 확인 뒤 하루가 안 지났으면 None.
/// 제안만이면 배지 수만 남기고 아무것도 보관하지 않는다. 자동이면 권장 항목(dup·unnamed·empty)만 [`apply`](안전 조건 재검사)로 보관한다
pub fn daily(conn: &Connection, world: &dyn Fn() -> World, now: i64) -> Option<Daily> {
    let mode = mode(conn);
    if mode == MODE_OFF {
        return None;
    }
    let last = db::get_meta(conn, LAST_RUN_KEY).and_then(|v| v.parse::<i64>().ok());
    // 시계가 크게 뒤로 간 경우(마지막 확인이 미래)는 다시 센다
    if last.is_some_and(|t| t <= now + 60_000 && now - t < DAILY_MS) {
        return None;
    }
    // 실패해도 틱마다 다시 돌지 않게 먼저 적는다
    let _ = db::set_meta(conn, LAST_RUN_KEY, &now.to_string());
    let cfg = Cfg::load(conn);
    let a = analyze(conn, &world(), now, &cfg).ok()?;
    let rec = a.recommended();
    let mut archived = Vec::new();
    let mut empty = 0;
    if mode == MODE_AUTO && !rec.is_empty() {
        if let Ok(out) = apply(conn, &world(), &rec, now, &cfg) {
            archived = out.ids;
            empty = out.empty;
            if !archived.is_empty() {
                let _ = db::set_meta(conn, LAST_AUTO_KEY, &json!({"n": archived.len(), "empty": empty, "at": time::iso_from_ms(now)}).to_string());
            }
        }
    }
    // 배지 = 남은 "보이는" 정리 권장 수(빈 세션은 세지 않는다)
    let done: HashSet<&str> = archived.iter().map(String::as_str).collect();
    let badge = a.items.iter().filter(|i| i.recommend && i.can_tidy && i.kind != Kind::Empty && !done.contains(i.id.as_str())).count();
    set_badge(conn, badge, now);
    Some(Daily { mode, badge, archived, empty })
}

/// 화면 상태
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub mode: i64,
    pub cfg: Cfg,
    /// 정리 권장 수(끄기면 0)
    pub badge: usize,
    pub badge_at: Option<String>,
    pub last_run: Option<String>,
    /// 마지막 자동 보관 `{n, empty, at}`
    pub last_auto: Value,
    pub undo: Value,
}

pub fn status(conn: &Connection, now: i64) -> Status {
    let mode = mode(conn);
    let b = meta_json(conn, BADGE_KEY).unwrap_or(Value::Null);
    Status {
        mode,
        cfg: Cfg::load(conn),
        badge: if mode == MODE_OFF { 0 } else { b["n"].as_u64().unwrap_or(0) as usize },
        badge_at: b["at"].as_str().map(str::to_string),
        last_run: db::get_meta(conn, LAST_RUN_KEY).and_then(|v| v.parse::<i64>().ok()).map(time::iso_from_ms),
        last_auto: meta_json(conn, LAST_AUTO_KEY).unwrap_or(Value::Null),
        undo: undo_json(conn, now),
    }
}

// ── 화면 명령 ──────────────────────────────────────────────────────────

type R<T> = Result<T, String>;

/// 오류 코드 → 화면 글(세션 이름·DB 오류 글을 싣지 않는다)
fn err(code: &'static str) -> String {
    match code {
        "db_busy" => "기록을 다른 작업이 쓰는 중입니다 — 잠시 뒤 다시 시도해 주세요".into(),
        "too_many" => "한 번에 고를 수 있는 세션 수를 넘었습니다".into(),
        _ => "기록을 읽지 못했습니다".into(),
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 상태를 화면에 알린다(버튼 배지)
pub fn emit_status(app: &tauri::AppHandle) {
    let st = {
        let state = app.state::<AppState>();
        let Ok(conn) = state.conn.lock() else { return };
        status(&conn, now_ms())
    };
    let _ = app.emit(EVENT, st);
}

/// "세션 정리" 대화상자 — 규칙으로 분석한다(쓰지 않는다 · 배지 수만 새로 적는다)
#[tauri::command]
pub async fn session_tidy_analyze(app: tauri::AppHandle, state: State<'_, AppState>) -> R<Analysis> {
    let world = World::now();
    let now = now_ms();
    let a = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let a = analyze(&conn, &world, now, &Cfg::load(&conn)).map_err(err)?;
        set_badge(&conn, a.badge(), now);
        a
    };
    emit_status(&app);
    Ok(a)
}

/// 고른 세션 보관 — 화면의 "권장대로 한 번에 정리"(권장 id 전부)·"선택한 것만 정리"
#[tauri::command]
pub async fn session_tidy_apply(app: tauri::AppHandle, state: State<'_, AppState>, ids: Vec<String>) -> R<Applied> {
    let world = World::now();
    let now = now_ms();
    let out = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let cfg = Cfg::load(&conn);
        let out = apply(&conn, &world, &ids, now, &cfg).map_err(err)?;
        if let Ok(a) = analyze(&conn, &world, now, &cfg) {
            set_badge(&conn, a.badge(), now);
        }
        out
    };
    if !out.ids.is_empty() {
        crate::sessions_changed(&app, out.ids.clone());
    }
    emit_status(&app);
    Ok(out)
}

/// 마지막 정리 묶음 되돌리기(7일 — 폰·스킬과 같은 묶음 기록) — `{restored, result}`
#[tauri::command]
pub async fn session_tidy_undo(app: tauri::AppHandle, state: State<'_, AppState>) -> R<Value> {
    let world = World::now();
    let now = now_ms();
    let (v, ids) = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let v = session_cli::undo_apply(&conn, now).map_err(err)?;
        let ids: Vec<String> = v["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
        if let Ok(a) = analyze(&conn, &world, now, &Cfg::load(&conn)) {
            set_badge(&conn, a.badge(), now);
        }
        (v, ids)
    };
    if !ids.is_empty() {
        crate::sessions_changed(&app, ids.clone());
    }
    emit_status(&app);
    let result = match v["result"].as_str() {
        Some("nothing") => "nothing",
        Some("expired") => "expired",
        _ => "ok",
    };
    Ok(json!({"restored": ids.len(), "result": result}))
}

/// 상태(배지·설정·되돌리기). `refresh` 면 지금 다시 분석해 배지 수를 새로 적는다(설정을 바꾼 뒤)
#[tauri::command]
pub async fn session_tidy_status(app: tauri::AppHandle, state: State<'_, AppState>, refresh: Option<bool>) -> R<Status> {
    let refresh = refresh.unwrap_or(false);
    let world = refresh.then(World::now);
    let now = now_ms();
    let st = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        if let Some(w) = &world {
            if let Ok(a) = analyze(&conn, w, now, &Cfg::load(&conn)) {
                set_badge(&conn, a.badge(), now);
            }
        }
        status(&conn, now)
    };
    if refresh {
        let _ = app.emit(EVENT, &st);
    }
    Ok(st)
}

#[cfg(test)]
#[path = "session_tidy_tests.rs"]
mod tests;
