//! 세션 정리 분석·적용 시험 — 분류 경계(N일 직전·직후·정확히, 요청 0건 vs 1건), 빈 세션(배지·요약 수에서 빠짐), 실행 중·live?·unknown,
//! 안전 조건 전부, 적용 직전 재검사, 되돌리기 왕복, 자동 정리 기본값·하루 한 번, 폰·스킬 규칙 불변. 시각은 모두 지금 기준 상대 시각이고 이름·경로는 가짜다.

use super::*;
use crate::live::Probe;
use rusqlite::params;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn live(status: &str) -> Probe {
    Probe { life: Life::Live, status: Some(status.into()) }
}

fn maybe(status: &str) -> Probe {
    Probe { life: Life::Maybe, status: Some(status.into()) }
}

fn unknown() -> Probe {
    Probe { life: Life::Unknown, status: None }
}

/// (행, 덧붙임, 판정) — `last_ago` None = 기록 없음
fn r(id: &str, agent: &'static str, name: Option<&str>, turns: i64, last_ago: Option<i64>, now: i64, p: Probe) -> (Row, Extra, Probe) {
    let last = last_ago.map(|a| now - a);
    (
        Row { id: id.into(), agent, name: name.map(str::to_string), dir: Some(format!("/work/{id}")), first_ms: last, last_ms: last.unwrap_or(0), busy: false },
        Extra { turns, last, label: name.map(str::to_string), project: Some(id.into()) },
        p,
    )
}

fn view(list: Vec<(Row, Extra, Probe)>) -> (View, Vec<Extra>) {
    let mut rows = Vec::new();
    let mut extra = Vec::new();
    let mut probes = Vec::new();
    for (a, b, c) in list {
        rows.push(a);
        extra.push(b);
        probes.push(c);
    }
    (session_cli::build_with(rows, probes), extra)
}

fn picked(v: &View, x: &[Extra], now: i64, cfg: &Cfg) -> Vec<(String, Kind, Why)> {
    let mut out: Vec<(String, Kind, Why)> = classify(v, x, now, cfg).into_iter().map(|c| (v.rows[c.i].id.clone(), c.kind, c.why)).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn rules_sort_sessions_into_five_kinds_with_day_boundaries() {
    let now = now();
    let cfg = Cfg::default();
    assert_eq!(cfg, Cfg { unnamed_days: 7, old_days: 14, idle_days: 3 });
    let e = Probe::ended;
    let (v, x) = view(vec![
        // 같은 이름 — 옛 것만 끝난 중복
        r("a-dup-old", "claude", Some("alpha"), 2, Some(2 * DAY_MS), now, e()),
        r("a-dup-new", "claude", Some("Alpha"), 2, Some(HOUR), now, e()),
        // 같은 이름이 실행 중
        r("b-dup-old", "claude", Some("beta"), 1, Some(2 * DAY_MS), now, e()),
        r("b-dup-live", "claude", Some("beta"), 1, Some(10 * MIN), now, live("idle")),
        // 빈 세션(요청 0건) — 기록 없음(시각도 없음) · 2시간 전(N일 필요 없음) · 이름이 있어도 · 막 꺼진 것은 30분 기다림
        r("n-empty", "claude", None, 0, None, now, e()),
        r("n-zero-recent", "claude", None, 0, Some(2 * HOUR), now, e()),
        r("e-named-empty", "claude", Some("nu"), 0, Some(2 * DAY_MS), now, e()),
        r("n-empty-fresh", "claude", None, 0, Some(10 * MIN), now, e()),
        // 이름 없음(요청 1건 이상) — 1건 · N일 직전·정확히·직후
        r("n-one-before", "claude", None, 1, Some(7 * DAY_MS - MIN), now, e()),
        r("n-one-after", "claude", None, 1, Some(7 * DAY_MS + MIN), now, e()),
        r("n-quiet-before", "claude", None, 3, Some(7 * DAY_MS - MIN), now, e()),
        r("n-quiet-exact", "claude", None, 3, Some(7 * DAY_MS), now, e()),
        r("n-quiet-after", "claude", None, 3, Some(7 * DAY_MS + MIN), now, e()),
        // 이름 있는 오래된 세션 — 14일 직전·직후
        r("o-before", "claude", Some("gamma"), 4, Some(14 * DAY_MS - MIN), now, e()),
        r("o-after", "claude", Some("delta"), 4, Some(14 * DAY_MS + MIN), now, e()),
        // 실행 중 — 쉬는 중 3일 직전·직후 · 일하는 중·허락 대기는 오래돼도 아님 · live? 도 보이기만 · 기록 없는 실행 중은 아님
        r("i-before", "claude", Some("eps"), 1, Some(3 * DAY_MS - MIN), now, live("idle")),
        r("i-after", "claude", Some("zeta"), 1, Some(3 * DAY_MS + MIN), now, live("idle")),
        r("i-busy", "claude", Some("eta"), 1, Some(5 * DAY_MS), now, live("busy")),
        r("i-waiting", "claude", Some("theta"), 1, Some(5 * DAY_MS), now, live("waiting")),
        r("i-maybe", "claude", None, 1, Some(30 * DAY_MS), now, maybe("idle")),
        r("i-norecord", "claude", None, 0, None, now, live("idle")),
        // 요청 없는 실행 중 세션은 목록에 없다 — 오래 쉬어도 안내하지 않는다
        r("i-empty-live", "claude", Some("xi"), 0, Some(5 * DAY_MS), now, live("idle")),
        // 같은 이름이라도 목록에 없는 빈 세션(더 최근 · 실행 중)은 묶음 판정에 들지 않는다
        r("c-vis", "claude", Some("omega"), 2, Some(2 * DAY_MS), now, e()),
        r("c-empty-new", "claude", Some("omega"), 0, Some(HOUR), now, e()),
        r("d-vis", "claude", Some("psi"), 2, Some(2 * DAY_MS), now, e()),
        r("d-empty-live", "claude", Some("psi"), 0, Some(HOUR), now, live("idle")),
        // 알 수 없음(Windows Codex 등)은 아무리 오래돼도 손대지 않는다
        r("u-codex", "codex", None, 2, Some(30 * DAY_MS), now, unknown()),
        r("u-codex-named", "codex", Some("iota"), 2, Some(30 * DAY_MS), now, unknown()),
    ]);
    assert_eq!(
        picked(&v, &x, now, &cfg),
        vec![
            ("a-dup-old".into(), Kind::Dup, Why::DupNewer),
            ("b-dup-old".into(), Kind::Dup, Why::DupRunning),
            ("c-empty-new".into(), Kind::Empty, Why::Empty),
            ("e-named-empty".into(), Kind::Empty, Why::Empty),
            ("i-after".into(), Kind::Idle, Why::Idle),
            ("i-maybe".into(), Kind::Idle, Why::Idle),
            ("n-empty".into(), Kind::Empty, Why::Empty),
            ("n-one-after".into(), Kind::Unnamed, Why::Quiet),
            ("n-quiet-after".into(), Kind::Unnamed, Why::Quiet),
            ("n-quiet-exact".into(), Kind::Unnamed, Why::Quiet),
            ("n-zero-recent".into(), Kind::Empty, Why::Empty),
            ("o-after".into(), Kind::Old, Why::Old),
        ]
    );
}

#[test]
fn day_settings_move_the_boundaries() {
    let now = now();
    let cfg = Cfg { unnamed_days: 1, old_days: 30, idle_days: 10 };
    let (v, x) = view(vec![
        r("n-two-days", "claude", None, 2, Some(2 * DAY_MS), now, Probe::ended()),
        r("o-twenty", "claude", Some("kappa"), 2, Some(20 * DAY_MS), now, Probe::ended()),
        r("i-five", "claude", Some("lambda"), 1, Some(5 * DAY_MS), now, live("idle")),
    ]);
    assert_eq!(picked(&v, &x, now, &cfg), vec![("n-two-days".into(), Kind::Unnamed, Why::Quiet)]);
}

// ── DB ────────────────────────────────────────────────────────────────

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

fn iso(ms: i64) -> String {
    time::iso_from_ms(ms)
}

/// 세션 + (있으면) 끝난 요청 하나. `read` 거짓이면 안 읽은 결과
fn add(c: &Connection, id: &str, name: Option<&str>, last: Option<i64>, status: &str, read: bool) {
    c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, '/work/x', ?2)", params![id, name]).unwrap();
    if let Some(t) = last {
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, ended_at, read_at, origin)
             VALUES (?1, 'u1', 1, ?2, '요청 글', ?3, ?2, ?4, 'human')",
            params![id, iso(t), status, read.then(|| iso(t))],
        )
        .unwrap();
    }
}

fn hidden(c: &Connection, id: &str) -> (i64, Option<String>) {
    c.query_row("SELECT hidden, archived_at FROM session WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

fn world(list: &[(&str, Probe)]) -> World {
    World { claude: list.iter().map(|(id, p)| (id.to_string(), p.clone())).collect(), codex_locks: Some(Default::default()) }
}

fn ids_of(a: &Analysis) -> Vec<(String, Kind, bool, bool)> {
    let mut v: Vec<(String, Kind, bool, bool)> = a.items.iter().map(|i| (i.id.clone(), i.kind, i.recommend, i.can_tidy)).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// 정리할 만한 세션 다섯 + 실행 중 쉬는 세션 하나
fn base(c: &Connection, now: i64) {
    add(c, "s-unnamed-old", None, Some(now - 10 * DAY_MS), "done", true);
    add(c, "s-empty", None, None, "done", true);
    add(c, "s-dup-old", Some("alpha"), Some(now - 2 * DAY_MS), "done", true);
    add(c, "s-dup-new", Some("alpha"), Some(now - HOUR), "done", true);
    add(c, "s-old-named", Some("old-proj"), Some(now - 20 * DAY_MS), "done", true);
    add(c, "s-live-idle", Some("busyish"), Some(now - 5 * DAY_MS), "done", true);
}

fn base_world() -> World {
    world(&[("s-live-idle", live("idle"))])
}

#[test]
fn analysis_marks_defaults_and_drops_every_safety_case() {
    let c = db();
    let now = now();
    base(&c, now);
    // 막 훅만 온 빈 세션은 30분 기다린다
    add(&c, "s-empty-fresh", None, None, "done", true);
    c.execute("INSERT INTO hook_event (session_id, event, at) VALUES ('s-empty-fresh', 'SessionStart', ?1)", [iso(now - 5 * MIN)]).unwrap();
    // 안전 조건 — 모두 "이름 없는 10일" 이라 규칙으로는 정리 대상이다
    let old = Some(now - 10 * DAY_MS);
    add(&c, "x-pinned", None, old, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'x-pinned'", []).unwrap();
    add(&c, "x-empty-pinned", None, None, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'x-empty-pinned'", []).unwrap();
    add(&c, "x-unread", None, old, "done", false);
    add(&c, "x-running", None, old, "running", true);
    add(&c, "x-db-live", None, old, "done", true);
    c.execute("UPDATE session SET live_status = 'idle' WHERE id = 'x-db-live'", []).unwrap();
    add(&c, "x-pending", None, old, "done", true);
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('rid-x1', 'x-pending', 'text', 'x', ?1, 'delivering', 'pid-x')",
        [iso(now)],
    )
    .unwrap();
    add(&c, "x-sched", None, old, "done", true);
    c.execute(
        "INSERT INTO schedule (id, session_id, text, created_by, created_at, updated_at, kind, tz, next_due_at, on_missed, state)
         VALUES ('sc-1', 'x-sched', 'x', 'desktop', ?1, ?1, 'once', 'UTC', ?2, 'skip', 'active')",
        params![iso(now), iso(now + DAY_MS)],
    )
    .unwrap();
    add(&c, "x-history", None, old, "done", true);
    c.execute("UPDATE session SET clear_state = 'keep' WHERE id = 'x-history'", []).unwrap();
    add(&c, "x-must", None, old, "done", true);
    c.execute("INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p-x1', 'x-must', 'allow', 'hook', 'waiting', ?1)", [iso(now)]).unwrap();
    // 보관한 세션은 보지 않는다
    add(&c, "x-archived", None, old, "done", true);
    c.execute("UPDATE session SET hidden = 1, archived_at = ?1 WHERE id = 'x-archived'", [iso(now - DAY_MS)]).unwrap();

    let a = analyze(&c, &base_world(), now, &Cfg::default()).unwrap();
    assert_eq!(
        ids_of(&a),
        vec![
            ("s-dup-old".into(), Kind::Dup, true, true),
            ("s-empty".into(), Kind::Empty, true, true),
            ("s-live-idle".into(), Kind::Idle, false, false),
            ("s-old-named".into(), Kind::Old, false, true),
            ("s-unnamed-old".into(), Kind::Unnamed, true, true),
        ]
    );
    assert_eq!(a.excluded, 9);
    assert_eq!(a.kept, archive::Kept { unread: 1, pinned: 2, active: 2, pending: 1, sched: 1, history: 1, must: 1 });
    let mut rec = a.recommended();
    rec.sort();
    assert_eq!(rec, vec!["s-dup-old", "s-empty", "s-unnamed-old"], "권장대로 한 번에 정리에는 빈 세션도 든다");
    assert_eq!((a.badge(), a.empty()), (2, 1), "배지는 목록에 보이는 것만 — 빈 세션은 따로");
    // 기록 없는 세션은 마지막 활동이 없다 · 이름 없는 세션의 이름은 null(화면은 "이름 없음") · 실행 중 표시
    let empty = a.items.iter().find(|i| i.id == "s-empty").unwrap();
    assert!(empty.last_at.is_none() && empty.name.is_none() && empty.turns == 0 && empty.why == Why::Empty);
    assert_eq!(a.items.iter().find(|i| i.id == "s-live-idle").unwrap().life, "live");
    // 분석은 쓰지 않는다
    assert_eq!(hidden(&c, "s-empty").0, 0);
    // 분류 순서: 끝난 중복 → 이름 없음 → 오래됨 → 실행 중 → 빈 세션(맨 아래)
    let kinds: Vec<Kind> = a.items.iter().map(|i| i.kind).collect();
    assert!(kinds.windows(2).all(|w| w[0] <= w[1]), "{kinds:?}");
}

#[test]
fn apply_rechecks_right_before_writing_and_undo_restores_the_batch() {
    let c = db();
    let now = now();
    base(&c, now);
    let a = analyze(&c, &base_world(), now, &Cfg::default()).unwrap();
    let mut ids: Vec<String> = a.items.iter().map(|i| i.id.clone()).collect();
    ids.push("no-such-session".into());
    // 분석 뒤에 사람이 고정 · 반드시 답해야 할 사항이 생김 → 트랜잭션 안의 재검사가 남긴다
    c.execute("UPDATE session SET pinned = 1 WHERE id = 's-dup-old'", []).unwrap();
    c.execute("INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p-late', 's-old-named', 'allow', 'hook', 'waiting', ?1)", [iso(now)]).unwrap();
    let out = apply(&c, &base_world(), &ids, now + MIN, &Cfg::default()).unwrap();
    let mut done = out.ids.clone();
    done.sort();
    assert_eq!(done, vec!["s-empty", "s-unnamed-old"]);
    assert_eq!((out.archived, out.empty), (2, 1), "보관 2 가운데 빈 세션 1");
    assert_eq!(out.changed, 2, "실행 중(보관 불가)·없는 세션");
    assert_eq!(out.skipped, 4);
    assert_eq!(out.kept, archive::Kept { pinned: 1, must: 1, ..Default::default() });
    assert!(out.batch.is_some());
    assert_eq!(out.undo["n"], 2);
    let (h, at) = hidden(&c, "s-empty");
    assert_eq!(h, 1, "요청 없는 세션도 보관한다");
    assert_eq!(hidden(&c, "s-unnamed-old").1, at, "한 정리의 보관 시각은 같다");
    assert_eq!(hidden(&c, "s-live-idle").0, 0, "실행 중 세션은 건드리지 않는다");
    assert_eq!(hidden(&c, "s-dup-old").0, 0);
    // 되돌리기 — 그 묶음만, 한 번
    let back = session_cli::undo_apply(&c, now + 2 * MIN).unwrap();
    assert_eq!(back["restored"], 2);
    assert_eq!(hidden(&c, "s-empty"), (0, None));
    assert_eq!(hidden(&c, "s-unnamed-old"), (0, None));
    assert_eq!(session_cli::undo_apply(&c, now + 2 * MIN).unwrap()["result"], "nothing");
    assert!(undo_json(&c, now).is_null());
}

#[test]
fn a_session_that_came_back_or_is_running_is_never_archived() {
    let c = db();
    let now = now();
    base(&c, now);
    let a = analyze(&c, &base_world(), now, &Cfg::default()).unwrap();
    let ids: Vec<String> = a.items.iter().map(|i| i.id.clone()).collect();
    // 분석 뒤 다시 켜졌다(live) · 확인 못 한 실행 중(live?) — 적용이 다시 재서 뺀다
    let w = world(&[("s-live-idle", live("idle")), ("s-unnamed-old", live("idle")), ("s-empty", maybe("idle"))]);
    let out = apply(&c, &w, &ids, now, &Cfg::default()).unwrap();
    let mut done = out.ids.clone();
    done.sort();
    assert_eq!(done, vec!["s-dup-old", "s-old-named"]);
    assert_eq!(out.changed, 3);
    for id in ["s-unnamed-old", "s-empty", "s-live-idle"] {
        assert_eq!(hidden(&c, id).0, 0, "{id}");
    }
    // 실행 중 세션만 골라도 아무것도 하지 않고 앞 묶음도 지우지 않는다
    let only_live = apply(&c, &base_world(), &["s-live-idle".to_string()], now, &Cfg::default()).unwrap();
    assert_eq!((only_live.archived, only_live.changed), (0, 1));
    assert!(only_live.batch.is_none());
    assert_eq!(session_cli::undo_status(&c, now).unwrap().n, 2, "앞 정리 묶음은 그대로");
    // 너무 많이 고르면 거절
    let many: Vec<String> = (0..=APPLY_MAX).map(|i| format!("s-{i}")).collect();
    assert_eq!(apply(&c, &base_world(), &many, now, &Cfg::default()).unwrap_err(), "too_many");
}

#[test]
fn new_activity_after_archiving_keeps_the_existing_return_rule() {
    // 보관한 세션에 그 뒤의 활동이 오면 목록으로 돌아온다(기존 규칙 — 여기선 보관 시각이 그대로 남는지만)
    let c = db();
    let now = now();
    base(&c, now);
    let out = apply(&c, &base_world(), &["s-empty".to_string()], now, &Cfg::default()).unwrap();
    assert_eq!(out.archived, 1);
    assert_eq!(hidden(&c, "s-empty").1, Some(iso(now)));
}

#[test]
fn phone_and_skill_choices_are_unchanged() {
    let c = db();
    let now = now();
    add(&c, "s-empty", None, None, "done", true);
    add(&c, "s-unnamed-2d", None, Some(now - 2 * DAY_MS), "done", true);
    add(&c, "s-named-2d", Some("mu"), Some(now - 2 * DAY_MS), "done", true);
    // 폰·스킬은 보이는 요청이 있는 세션만, 기존 규칙(끝난 지 1일)으로
    let w = world(&[]);
    let (v, plan) = session_cli::tidy_candidates(&c, &w, now).unwrap();
    let mut ids: Vec<&str> = plan.iter().map(|(i, _)| v.rows[*i].id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["s-named-2d", "s-unnamed-2d"]);
    assert!(session_cli::load_rows(&c).unwrap().iter().all(|r| r.id != "s-empty"));
    // 기존 안전 조건 범위는 그대로(요청 없는 세션 없음) · 데스크톱 범위만 넓다
    assert!(!archive::safe_to_tidy_ids(&c).unwrap().contains("s-empty"));
    assert!(archive::safe_to_tidy_ids_any(&c).unwrap().contains("s-empty"));
    let (ok, _, batch) = session_cli::tidy_apply(&c, &["s-empty".to_string()], now).unwrap();
    assert!(ok.is_empty() && batch.is_none(), "폰·스킬의 정리는 요청 없는 세션을 보관하지 않는다");
    // 같은 세션들에 대한 기존 안전 조건 판정은 두 범위가 같다
    let listed = archive::safe_to_tidy_ids(&c).unwrap();
    let any = archive::safe_to_tidy_ids_any(&c).unwrap();
    assert!(listed.iter().all(|id| any.contains(id)));
}

#[test]
fn auto_tidy_defaults_to_suggest_only_and_runs_once_a_day() {
    let c = db();
    let now = now();
    base(&c, now);
    assert_eq!(mode(&c), MODE_SUGGEST, "기본은 제안만(자동 보관 꺼짐)");
    assert_eq!(Cfg::load(&c), Cfg::default());
    let w = || base_world();
    // 제안만: 배지 수만 — 아무것도 보관하지 않는다
    let d = daily(&c, &w, now).unwrap();
    assert_eq!(d, Daily { mode: MODE_SUGGEST, badge: 2, archived: vec![], empty: 0 }, "배지는 빈 세션을 빼고 2");
    for id in ["s-empty", "s-unnamed-old", "s-dup-old", "s-old-named"] {
        assert_eq!(hidden(&c, id).0, 0, "{id}");
    }
    let st = status(&c, now);
    assert_eq!((st.mode, st.badge), (MODE_SUGGEST, 2));
    assert!(st.last_auto.is_null() && st.undo.is_null());
    // 하루에 한 번
    assert!(daily(&c, &w, now + HOUR).is_none());
    assert!(daily(&c, &w, now + DAILY_MS - MIN).is_none());
    // 마지막 확인이 미래(시계가 뒤로 감)면 다시 센다
    assert!(daily(&c, &w, now - 2 * HOUR).is_some());
    let t2 = now + DAILY_MS + MIN;
    assert!(daily(&c, &w, t2).is_some());
    // 자동: 권장 항목(끝난 중복·이름 없음·빈 세션)만 보관 — 이름 있는 오래된 세션·실행 중은 남는다
    db::set_meta(&c, &format!("setting.{MODE_SETTING}"), "2").unwrap();
    let t3 = t2 + DAILY_MS + MIN;
    let d = daily(&c, &w, t3).unwrap();
    let mut done = d.archived.clone();
    done.sort();
    assert_eq!(done, vec!["s-dup-old", "s-empty", "s-unnamed-old"]);
    assert_eq!((d.badge, d.empty), (0, 1));
    assert_eq!(hidden(&c, "s-old-named").0, 0);
    assert_eq!(hidden(&c, "s-live-idle").0, 0);
    let st = status(&c, t3);
    assert_eq!((st.last_auto["n"].as_u64(), st.last_auto["empty"].as_u64()), (Some(3), Some(1)));
    assert_eq!(st.undo["n"], 3);
    assert_eq!(session_cli::undo_apply(&c, t3 + MIN).unwrap()["restored"], 3);
    // 끄기: 아무것도 하지 않고 배지도 0
    db::set_meta(&c, &format!("setting.{MODE_SETTING}"), "0").unwrap();
    assert!(daily(&c, &w, t3 + 3 * DAILY_MS).is_none());
    assert_eq!(status(&c, t3).badge, 0);
    // 잘못 적힌 값은 기본(제안만)
    db::set_meta(&c, &format!("setting.{MODE_SETTING}"), "9").unwrap();
    assert_eq!(mode(&c), MODE_SUGGEST);
}

#[test]
fn settings_are_checked() {
    assert_eq!(setting_ok(MODE_SETTING, 0), Some(true));
    assert_eq!(setting_ok(MODE_SETTING, 2), Some(true));
    assert_eq!(setting_ok(MODE_SETTING, 3), Some(false));
    assert_eq!(setting_ok(MODE_SETTING, -1), Some(false));
    for k in [UNNAMED_DAYS_SETTING, OLD_DAYS_SETTING, IDLE_DAYS_SETTING] {
        assert_eq!(setting_ok(k, 1), Some(true));
        assert_eq!(setting_ok(k, 365), Some(true));
        assert_eq!(setting_ok(k, 0), Some(false));
        assert_eq!(setting_ok(k, 366), Some(false));
    }
    assert_eq!(setting_ok("notify", 1), None);
    // 저장값이 범위를 벗어나도 1~365 로
    let c = db();
    db::set_meta(&c, &format!("setting.{OLD_DAYS_SETTING}"), "0").unwrap();
    db::set_meta(&c, &format!("setting.{IDLE_DAYS_SETTING}"), "9999").unwrap();
    assert_eq!(Cfg::load(&c), Cfg { unnamed_days: 7, old_days: 1, idle_days: 365 });
}

#[test]
fn nothing_in_the_analysis_is_text_or_a_path_beyond_the_local_label() {
    // 화면에만 가는 값 — 요청·응답 본문은 싣지 않는다(이름 없는 세션의 알아보기용 이름은 목록과 같은 28자 첫 줄)
    let c = db();
    let now = now();
    c.execute("INSERT INTO session (id, project_dir) VALUES ('s-long', '/work/proj-a')", []).unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status, ended_at, read_at, origin)
         VALUES ('s-long', 'u1', 1, ?1, '첫 줄 요청입니다 아주 길게 이어지는 요청 글이 계속됩니다
둘째 줄 비밀 같은 내용', '응답 본문 내용', 'done', ?1, ?1, 'human')",
        [iso(now - 10 * DAY_MS)],
    )
    .unwrap();
    let a = analyze(&c, &world(&[]), now, &Cfg::default()).unwrap();
    let text = serde_json::to_string(&a).unwrap();
    assert!(!text.contains("둘째 줄") && !text.contains("응답 본문") && !text.contains("/work/"), "{text}");
    assert_eq!(a.items[0].project.as_deref(), Some("proj-a"));
    assert!(a.items[0].label.as_deref().is_some_and(|l| l.starts_with("첫 줄") && l.chars().count() <= 29));
}

#[test]
fn empty_sessions_are_counted_apart_from_the_badge() {
    // 목록에 나오지 않는 빈 세션이 많아도 배지·요약의 "정리 권장"은 보이는 것만 — 빈 세션은 따로 세고, 권장대로 정리·자동 보관에는 함께 든다
    let c = db();
    let now = now();
    for i in 0..4 {
        add(&c, &format!("e-unnamed-{i}"), None, None, "done", true);
    }
    add(&c, "e-named", Some("subagent-x"), None, "done", true);
    add(&c, "e-hook-old", None, None, "done", true);
    c.execute("INSERT INTO hook_event (session_id, event, at) VALUES ('e-hook-old', 'SessionStart', ?1)", [iso(now - 2 * HOUR)]).unwrap();
    add(&c, "e-hook-fresh", None, None, "done", true);
    c.execute("INSERT INTO hook_event (session_id, event, at) VALUES ('e-hook-fresh', 'SessionStart', ?1)", [iso(now - 5 * MIN)]).unwrap();
    add(&c, "e-pinned", None, None, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'e-pinned'", []).unwrap();
    // 요청 1건 — 이름 없는 세션(보이는 것) · 같은 기간의 요청 0건과 갈린다
    add(&c, "v-unnamed-one", None, Some(now - 8 * DAY_MS), "done", true);
    add(&c, "v-named-old", Some("rho"), Some(now - 20 * DAY_MS), "done", true);
    let a = analyze(&c, &world(&[]), now, &Cfg::default()).unwrap();
    assert_eq!(a.badge(), 1, "보이는 정리 권장은 v-unnamed-one 하나");
    assert_eq!(a.empty(), 6, "빈 세션 6(막 온 것·고정은 뺌)");
    assert_eq!(a.recommended().len(), 7);
    assert_eq!(a.items.iter().find(|i| i.id == "v-unnamed-one").unwrap().kind, Kind::Unnamed);
    assert_eq!(a.items.iter().find(|i| i.id == "e-named").unwrap().kind, Kind::Empty, "이름이 있어도 요청이 없으면 빈 세션");
    assert!(a.items.iter().all(|i| i.id != "e-hook-fresh" && i.id != "e-pinned"));
    assert_eq!(a.items.last().unwrap().kind, Kind::Empty, "빈 세션은 맨 아래");
    // 제안만: 배지 1
    let d = daily(&c, &|| world(&[]), now).unwrap();
    assert_eq!((d.badge, d.archived.len(), d.empty), (1, 0, 0));
    assert_eq!(status(&c, now).badge, 1);
    // 자동: 빈 세션도 함께 — 알림은 둘을 나눠 적는다
    db::set_meta(&c, &format!("setting.{MODE_SETTING}"), "2").unwrap();
    let t = now + DAILY_MS + MIN;
    let d = daily(&c, &|| world(&[]), t).unwrap();
    // 하루 뒤라 5분 전에 왔던 빈 세션도 30분 유예가 지났다 — 함께(고정한 것은 그대로)
    assert_eq!((d.archived.len(), d.empty, d.badge), (8, 7, 0));
    assert_eq!(hidden(&c, "e-hook-fresh").0, 1);
    assert_eq!(hidden(&c, "v-named-old").0, 0, "이름 있는 오래된 세션은 자동 보관하지 않는다");
    assert_eq!(hidden(&c, "e-pinned").0, 0);
    assert_eq!(auto_line(1, 6), "세션 정리 규칙으로 목록의 세션 1개 · 목록에 나오지 않는 빈 세션 6개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
    assert_eq!(auto_line(0, 6), "세션 정리 규칙으로 목록에 나오지 않는 빈 세션 6개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
    assert_eq!(auto_line(2, 0), "세션 정리 규칙으로 목록의 세션 2개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
}

// ── 남는 세션과 그 까닭 ──────────────────────────────────────────────

fn add_codex(c: &Connection, id: &str, name: Option<&str>, last: i64) {
    add(c, id, name, Some(last), "done", true);
    c.execute("UPDATE session SET agent = ?2 WHERE id = ?1", params![id, crate::codex::AGENT]).unwrap();
}

#[test]
fn held_sessions_carry_the_reason_they_stay() {
    let c = db();
    let now = now();
    let old = Some(now - 10 * DAY_MS);
    // 같은 이름 묶음 — 대표·실행 중·확인 불가·30분 직전/직후·안전 조건
    add(&c, "a-live", Some("alpha"), Some(now - HOUR), "done", true);
    add(&c, "a-old", Some("alpha"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "b-new", Some("beta"), Some(now - 2 * HOUR), "done", true);
    add(&c, "b-old", Some("beta"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "b-pinned", Some("beta"), Some(now - 3 * DAY_MS), "done", true);
    add(&c, "g-recent", Some("gamma"), Some(now - (30 * MIN - MIN)), "done", true);
    add(&c, "g-old", Some("gamma"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "z-new", Some("zeta"), Some(now - (30 * MIN + MIN)), "done", true);
    add(&c, "z-old", Some("zeta"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "d-maybe", Some("delta"), Some(now - HOUR), "done", true);
    add(&c, "d-old", Some("delta"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "p-live-pinned", Some("pi"), Some(now - HOUR), "done", true);
    add(&c, "p-old", Some("pi"), Some(now - 2 * DAY_MS), "done", true);
    // 목록에 보이는 것이 하나뿐인 이름(빈 세션 하나가 같은 이름) — 묶음으로 보지 않는다
    add(&c, "s-solo", Some("solo"), Some(now - 2 * DAY_MS), "done", true);
    add(&c, "s-solo-empty", Some("solo"), None, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id IN ('b-pinned', 'p-live-pinned')", []).unwrap();
    // 안전 조건 — 모두 "이름 없는 10일"(규칙으로는 정리 대상)
    for id in ["x-unread", "x-pin-unread", "x-three"] {
        add(&c, id, None, old, "done", false);
    }
    add(&c, "x-active", None, old, "running", true);
    for id in ["x-dblive", "x-pending", "x-sched", "x-history", "x-must"] {
        add(&c, id, None, old, "done", true);
    }
    c.execute("UPDATE session SET pinned = 1 WHERE id IN ('x-pin-unread', 'x-three')", []).unwrap();
    c.execute("UPDATE session SET live_status = 'idle' WHERE id = 'x-dblive'", []).unwrap();
    c.execute("UPDATE session SET clear_state = 'keep' WHERE id = 'x-history'", []).unwrap();
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('rid-h1', 'x-pending', 'text', 'x', ?1, 'confirm', 'pid-h')",
        [iso(now)],
    )
    .unwrap();
    for (sc, sid) in [("sc-h1", "x-sched"), ("sc-h2", "x-three")] {
        c.execute(
            "INSERT INTO schedule (id, session_id, text, created_by, created_at, updated_at, kind, tz, next_due_at, on_missed, state)
             VALUES (?1, ?2, 'x', 'desktop', ?3, ?3, 'once', 'UTC', ?4, 'skip', 'active')",
            params![sc, sid, iso(now), iso(now + DAY_MS)],
        )
        .unwrap();
    }
    c.execute("INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p-h1', 'x-must', 'allow', 'hook', 'waiting', ?1)", [iso(now)]).unwrap();
    // 기본 해제(오래됨) · 실행 중 쉬는 세션 — 정리 목록 쪽 줄에 까닭이 붙는다
    add(&c, "o-old", Some("omicron"), Some(now - 20 * DAY_MS), "done", true);
    add(&c, "i-idle", Some("iota"), Some(now - 5 * DAY_MS), "done", true);
    // 묶음 아닌 최근 실행 중 — 설명할 것 없음
    add(&c, "r-live", Some("rho"), Some(now - HOUR), "done", true);
    // Codex — 실행 여부를 판정할 수 없는 OS(잠금 폴더 없음 = unknown)
    add_codex(&c, "c-un-1", Some("kappa"), now - 19 * DAY_MS);
    add_codex(&c, "c-un-2", Some("kappa"), now - 20 * DAY_MS);
    add_codex(&c, "c-un-solo", None, now - 10 * DAY_MS);
    add_codex(&c, "c-un-recent", None, now - HOUR);
    // 고정한 빈 세션 — 목록에 안 보이므로 남는 목록에도 없다
    add(&c, "e-pinned", None, None, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'e-pinned'", []).unwrap();

    let w = World {
        claude: [("a-live", live("idle")), ("d-maybe", maybe("idle")), ("p-live-pinned", live("busy")), ("i-idle", live("idle")), ("r-live", live("idle"))]
            .into_iter()
            .map(|(k, p)| (k.to_string(), p))
            .collect(),
        codex_locks: None,
    };
    let a = analyze(&c, &w, now, &Cfg::default()).unwrap();
    let got: HashMap<&str, (Option<&str>, bool, Vec<Reason>)> =
        a.held.iter().map(|h| (h.id.as_str(), (h.group.as_deref(), h.rep, h.reasons.clone()))).collect();
    use Reason::*;
    let want: HashMap<&str, (Option<&str>, bool, Vec<Reason>)> = [
        ("a-live", (Some("alpha"), true, vec![Running])),
        ("b-new", (Some("beta"), true, vec![Latest])),
        ("b-pinned", (Some("beta"), false, vec![Pinned])),
        ("g-recent", (Some("gamma"), true, vec![Recent])),
        ("z-new", (Some("zeta"), true, vec![Latest])),
        ("d-maybe", (Some("delta"), true, vec![Unsure])),
        ("p-live-pinned", (Some("pi"), true, vec![Pinned, Running])),
        ("c-un-1", (Some("kappa"), true, vec![Unknown])),
        ("c-un-2", (Some("kappa"), false, vec![Unknown])),
        ("c-un-solo", (None, false, vec![Unknown])),
        ("x-unread", (None, false, vec![Unread])),
        ("x-active", (None, false, vec![Active])),
        ("x-dblive", (None, false, vec![DbLive])),
        ("x-pending", (None, false, vec![Pending])),
        ("x-sched", (None, false, vec![Sched])),
        ("x-history", (None, false, vec![History])),
        ("x-must", (None, false, vec![Must])),
        ("x-pin-unread", (None, false, vec![Pinned, Unread])),
        ("x-three", (None, false, vec![Pinned, Sched])),
    ]
    .into_iter()
    .collect();
    assert_eq!(got, want);
    // 정리 대상(끝난 중복)은 남는 목록에 없다 · 기본 해제·실행 중 쉬는 세션은 정리 목록 줄에 까닭
    for id in ["a-old", "b-old", "g-old", "z-old", "d-old", "p-old"] {
        assert_eq!(a.items.iter().find(|i| i.id == id).map(|i| i.kind), Some(Kind::Dup), "{id}");
    }
    assert_eq!(a.items.iter().find(|i| i.id == "o-old").unwrap().reasons, vec![OldDefault]);
    assert_eq!(a.items.iter().find(|i| i.id == "i-idle").unwrap().reasons, vec![Running]);
    assert!(a.items.iter().filter(|i| !matches!(i.kind, Kind::Old | Kind::Idle)).all(|i| i.reasons.is_empty()));
    // 묶음끼리 붙어 있고 대표가 먼저 · 묶음 아닌 것은 뒤
    let mut seen: Vec<Option<&str>> = Vec::new();
    for h in &a.held {
        let g = h.group.as_deref();
        if seen.last() != Some(&g) {
            assert!(!seen.contains(&g), "묶음 {g:?} 가 흩어졌다");
            assert!(g.is_none() || h.rep, "묶음의 첫 줄은 대표: {}", h.id);
            seen.push(g);
        }
    }
    assert_eq!(seen.last(), Some(&None));
    // 까닭별 수는 예전 셈(`kept_reasons_any`)과 같다
    let blocked: Vec<String> =
        ["b-pinned", "x-unread", "x-pin-unread", "x-three", "x-active", "x-dblive", "x-pending", "x-sched", "x-history", "x-must", "e-pinned"].map(String::from).to_vec();
    assert_eq!(a.excluded, blocked.len());
    assert_eq!(a.kept, archive::kept_reasons_any(&c, &blocked, &crate::must::open_sessions(&c, now)));
    assert_eq!(a.kept, archive::Kept { unread: 3, pinned: 4, active: 2, pending: 1, sched: 2, history: 1, must: 1 });
}

#[test]
fn reasons_keep_the_two_most_important() {
    assert_eq!(top(vec![Reason::Latest, Reason::Unread, Reason::Pinned, Reason::Sched]), vec![Reason::Pinned, Reason::Sched]);
    assert_eq!(top(vec![Reason::Recent, Reason::Recent]), vec![Reason::Recent]);
    assert_eq!(top(vec![]), Vec::<Reason>::new());
    // 문구가 기대는 이름(화면 `REASON_LABEL`)
    let names: Vec<String> = [Reason::Pinned, Reason::Unsure, Reason::DbLive, Reason::OldDefault].iter().map(|r| serde_json::to_string(r).unwrap()).collect();
    assert_eq!(names, vec!["\"pinned\"", "\"unsure\"", "\"db_live\"", "\"old_default\""]);
}

#[test]
fn codes_match_the_serialized_names() {
    // 폰 계약(`tidy.kind`·`tidy.keep`)과 화면 문구가 기대는 이름 — 직렬화 이름과 고정 코드가 같아야 한다
    for r in Reason::ALL {
        assert_eq!(serde_json::to_value(r).unwrap(), json!(r.code()));
    }
    let mut sorted = Reason::ALL.to_vec();
    sorted.sort();
    assert_eq!(sorted, Reason::ALL.to_vec(), "ALL 은 중요도(선언) 순");
    for k in [Kind::Dup, Kind::Unnamed, Kind::Old, Kind::Idle, Kind::Empty] {
        assert_eq!(serde_json::to_value(k).unwrap(), json!(k.code()));
    }
}
