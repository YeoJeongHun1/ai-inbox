//! 세션 스킬 CLI 시험 — 이름 묶음·대표, 목록 칸(개인 흔적 없음), 이름 해석, 정리·되돌리기(안전 조건·묶음만), 화면 옮기기(대상 기기·한도·읽음),
//! 명령 스풀, 호출한 세션 찾기. 이름·경로는 모두 가짜다.

use super::*;
use std::cell::RefCell;

const NOW: i64 = 1_790_000_000_000;
const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;

fn row(id: &str, agent: &'static str, name: Option<&str>, last_ago: i64) -> Row {
    Row { id: id.into(), agent, name: name.map(str::to_string), dir: Some(format!("/work/{id}")), first_ms: Some(NOW - last_ago - 3_600_000), last_ms: NOW - last_ago, busy: false }
}

fn live(status: &str) -> Probe {
    Probe { life: Life::Live, status: Some(status.into()) }
}

fn ended() -> Probe {
    Probe::ended()
}

fn maybe() -> Probe {
    Probe { life: Life::Maybe, status: Some("idle".into()) }
}

/// 같은 이름 세 줄(실행 중 하나) + 표기만 다른 같은 이름 + 다른 이름 + 이름 없는 세션 + Codex
fn sample() -> View {
    let rows = vec![
        row("sess-alpha2-old1", "claude", Some("alpha-02"), 3 * DAY),
        row("sess-alpha2-live", "claude", Some("alpha-02"), MIN),
        row("sess-alpha2-old2", "claude", Some("Alpha 02"), 40 * MIN),
        row("sess-beta-0000001", "claude", Some("beta"), 2 * DAY),
        row("sess-noname-00001", "claude", None, 5 * DAY),
        row("thread-gamma-0001", "codex", Some("gamma"), 10 * MIN),
    ];
    let probes = vec![ended(), live("busy"), ended(), ended(), ended(), live("idle")];
    build_with(rows, probes)
}

#[test]
fn same_name_rows_are_grouped_and_the_running_one_is_the_pick() {
    let v = sample();
    assert_eq!(group_key("alpha-02"), group_key("Alpha 02"));
    assert_eq!(group_key("ａｌｐｈａ＿02"), group_key("alpha2"), "NFKC·구분자·숫자 앞 0");
    assert_ne!(group_key("alpha-02"), group_key("alpha-12"));
    let alpha = v.groups.iter().find(|g| g.key == group_key("alpha-02")).unwrap();
    assert_eq!(alpha.members.len(), 3);
    assert_eq!(v.rows[alpha.members[0]].id, "sess-alpha2-live", "실행 중이 대표");
    assert_eq!(v.rows[alpha.members[1]].id, "sess-alpha2-old2", "그다음 최근 순");
    // 이름 없는 세션은 묶지 않는다
    assert!(v.groups.iter().all(|g| g.members.iter().all(|i| v.rows[*i].name.is_some())));
    // 실행 중인 묶음이 앞(일하는 중 > 쉬는 중)
    assert_eq!(v.groups[0].key, group_key("alpha-02"));
    assert_eq!(v.groups[1].agent, "codex");
}

#[test]
fn two_running_sessions_with_the_same_name_are_both_listed() {
    let rows = vec![row("sess-dup-aaaaaa01", "claude", Some("alpha"), MIN), row("sess-dup-bbbbbb02", "claude", Some("alpha"), 5 * MIN)];
    let v = build_with(rows, vec![live("idle"), maybe()]);
    let out = list_json(&v, None, false, NOW);
    let g = &out["groups"][0];
    assert_eq!(g["live"].as_array().unwrap().len(), 2);
    assert_eq!(g["live"][1]["sure"], json!(false), "시작 시각을 대조 못 한 것은 표시");
    // 전환은 되묻는다 — 같은 도구 안에서만 폴더 끝 이름
    let r = resolve_target(&v, "alpha", Some("claude"), None, NOW).unwrap_err();
    assert_eq!(r["result"], "ambiguous");
    assert_eq!(r["live_cands"].as_array().unwrap().len(), 2);
    assert_eq!(r["live_cands"][0]["dir"], "sess-dup-aaaaaa01");
    let r = resolve_target(&v, "alpha", Some("codex"), None, NOW);
    // 다른 도구에서 부르면 정확 일치는 되지만 폴더는 싣지 않는다
    let r = r.unwrap_err();
    assert!(r["live_cands"][0].get("dir").is_none());
    // --pick 으로 고른다
    let (_, i) = resolve_target(&v, "alpha", Some("claude"), Some("sess-dup-b"), NOW).unwrap();
    assert_eq!(v.rows[i].id, "sess-dup-bbbbbb02");
    assert_eq!(resolve_target(&v, "alpha", Some("claude"), Some("nope"), NOW).unwrap_err()["result"], "pick_not_found");
}

#[test]
fn list_shows_only_the_callers_tool_and_never_paths_or_prompts() {
    let v = sample();
    let me = Caller { id: "sess-alpha2-live".into(), agent: "claude" };
    let out = list_json(&v, Some(&me), false, NOW);
    let text = out.to_string();
    assert!(!text.contains("/work/"), "경로를 싣지 않는다: {text}");
    assert!(!text.contains("gamma"), "다른 도구의 이름은 싣지 않는다");
    assert_eq!(out["other_agents"]["codex"], 1, "개수만");
    assert_eq!(out["me"], json!({"name": "alpha-02", "agent": "claude"}));
    let g = &out["groups"][0];
    assert_eq!(g["name"], "alpha-02");
    assert_eq!(g["pick"], "sess-a");
    assert_eq!(g["ended"], 2);
    assert_eq!(g["me"], true);
    assert_eq!(g["live"][0], json!({"h": "sess-a", "st": "busy", "ago": "방금"}));
    assert_eq!(out["groups"][1]["ago"], "2일", "끝난 묶음은 마지막 활동");
    assert_eq!(out["unnamed"], json!({"live": 0, "ended": 1}));
    // 사용자가 다른 도구도 보여 달라고 할 때만
    let all = list_json(&v, Some(&me), true, NOW);
    assert!(all.to_string().contains("gamma") && all.get("other_agents").is_none());
}

#[test]
fn resolve_keeps_other_tool_names_out_unless_said_exactly() {
    let v = sample();
    // 같은 도구 — 받아쓰기 꼴도 정확 일치
    let (gi, i) = resolve_target(&v, "alpha 02로", Some("claude"), None, NOW).unwrap();
    assert_eq!((v.groups[gi].agent, v.rows[i].id.as_str()), ("claude", "sess-alpha2-live"));
    // 다른 도구의 이름을 정확히 말하면 옮긴다
    let (gi, _) = resolve_target(&v, "gamma", Some("claude"), None, NOW).unwrap();
    assert_eq!(v.groups[gi].agent, "codex");
    // 다른 도구의 이름과 비슷하기만 하면 후보로도 보이지 않는다
    let r = resolve_target(&v, "gamm", Some("claude"), None, NOW).unwrap_err();
    assert_eq!(r["result"], "not_found");
    assert!(!r.to_string().contains("gamma"), "{r}");
    // 퍼지 하나는 되묻기(옮기지 않는다)
    let r = resolve_target(&v, "bet", Some("claude"), None, NOW).unwrap_err();
    assert_eq!(r["result"], "confirm");
    assert_eq!(r["name"], "beta");
}

#[test]
fn tidy_plan_takes_only_ended_quiet_duplicates_or_old_sessions() {
    let v = sample();
    let ids: Vec<&str> = tidy_plan(&v, NOW, 1).into_iter().map(|i| v.rows[i].id.as_str()).collect();
    // 같은 이름의 옛 세션 둘 + 끝난 지 하루 넘은 beta·이름 없는 세션. 실행 중·Codex(실행 중)는 아니다
    assert_eq!(ids, vec!["sess-alpha2-old1", "sess-alpha2-old2", "sess-beta-0000001", "sess-noname-00001"]);
    // 막 꺼진 세션(30분 안)은 기다린다
    let rows = vec![row("sess-fresh-000001", "claude", Some("x"), 10 * MIN), row("sess-fresh-000002", "claude", Some("x"), 5 * MIN)];
    let v2 = build_with(rows, vec![ended(), live("idle")]);
    assert!(tidy_plan(&v2, NOW, 1).is_empty());
    // live?·unknown 은 정리하지 않는다
    let rows = vec![row("sess-maybe-000001", "claude", Some("y"), 9 * DAY), row("thread-unknown-01", "codex", Some("z"), 9 * DAY)];
    let v3 = build_with(rows, vec![maybe(), Probe { life: Life::Unknown, status: None }]);
    assert!(tidy_plan(&v3, NOW, 1).is_empty(), "확인 못 한 실행 중·알 수 없음은 남긴다");
    // 기간 설정: 7일이면 이틀 된 beta 는 남는다(같은 이름의 옛 세션은 기간과 무관)
    let ids7: Vec<&str> = tidy_plan(&v, NOW, 7).into_iter().map(|i| v.rows[i].id.as_str()).collect();
    assert_eq!(ids7, vec!["sess-alpha2-old1", "sess-alpha2-old2"]);
}

// ── DB 가 걸린 시험 ───────────────────────────────────────────────────

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

fn iso(ms: i64) -> String {
    time::iso_from_ms(ms)
}

fn add_session(c: &Connection, id: &str, name: &str, last: i64, status: &str, read: bool) {
    c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, '/work/x', ?2)", params![id, name]).unwrap();
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, ended_at, read_at, origin)
         VALUES (?1, 'u1', 1, ?2, '요청 글', ?3, ?2, ?4, 'human')",
        params![id, iso(last), status, read.then(|| iso(last))],
    )
    .unwrap();
}

fn hidden(c: &Connection, id: &str) -> (i64, Option<String>) {
    c.query_row("SELECT hidden, archived_at FROM session WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

#[test]
fn tidy_archives_only_safe_sessions_and_undo_restores_exactly_that_batch() {
    let c = db();
    let now = chrono::Utc::now().timestamp_millis();
    add_session(&c, "sess-ok-00000001", "alpha", now - 2 * DAY, "done", true);
    add_session(&c, "sess-ok-00000002", "alpha", now - 3 * DAY, "done", true);
    add_session(&c, "sess-pinned-0001", "beta", now - 3 * DAY, "done", true);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'sess-pinned-0001'", []).unwrap();
    add_session(&c, "sess-unread-0001", "gamma", now - 3 * DAY, "done", false);
    add_session(&c, "sess-running-001", "delta", now - 3 * DAY, "running", false);
    add_session(&c, "sess-pending-001", "eps", now - 3 * DAY, "done", true);
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('rid-p1', 'sess-pending-001', 'text', 'x', ?1, 'delivering', 'ab')",
        [iso(now)],
    )
    .unwrap();
    add_session(&c, "sess-history-01", "zeta", now - 3 * DAY, "done", true);
    c.execute("UPDATE session SET clear_state = 'keep' WHERE id = 'sess-history-01'", []).unwrap();
    let ids: Vec<String> = load_rows(&c).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids.len(), 7, "보관 안 한 세션 전부가 행이다");
    let (ok, kept, batch) = tidy_apply(&c, &ids, now).unwrap();
    let mut ok_sorted = ok.clone();
    ok_sorted.sort();
    assert_eq!(ok_sorted, vec!["sess-ok-00000001", "sess-ok-00000002"]);
    assert_eq!(kept, archive::Kept { unread: 1, pinned: 1, active: 1, pending: 1, sched: 0, history: 1, must: 0 });
    let batch = batch.unwrap();
    let (h1, at1) = hidden(&c, "sess-ok-00000001");
    assert_eq!(h1, 1);
    assert_eq!(hidden(&c, "sess-pinned-0001").0, 0);
    // 묶음 뒤에 사람이 따로 보관한 세션 · 이미 돌아온 세션은 되돌리기가 건드리지 않는다
    archive::set_archived(&c, &["sess-pinned-0001".to_string()], true).unwrap();
    c.execute("UPDATE session SET hidden = 0, archived_at = NULL WHERE id = 'sess-ok-00000002'", []).unwrap();
    c.execute("UPDATE session SET hidden = 1, archived_at = '2099-01-01T00:00:00.000Z' WHERE id = 'sess-ok-00000002'", []).unwrap();
    let r = undo_apply(&c, now + MIN).unwrap();
    assert_eq!(r["restored"], 1);
    assert_eq!(r["batch"], json!(batch));
    assert_eq!(hidden(&c, "sess-ok-00000001"), (0, None));
    assert_eq!(hidden(&c, "sess-ok-00000002").0, 1, "다른 때 보관한 것은 그대로");
    assert_eq!(hidden(&c, "sess-pinned-0001").0, 1, "사람이 보관한 것은 그대로");
    // 되돌리기는 한 번 — 묶음 기록이 사라진다
    assert_eq!(undo_apply(&c, now + MIN).unwrap()["result"], "nothing");
    assert!(at1.is_some());
}

#[test]
fn undo_expires_after_seven_days_and_empty_tidy_keeps_the_previous_batch() {
    let c = db();
    let now = chrono::Utc::now().timestamp_millis();
    add_session(&c, "sess-old-0000001", "alpha", now - 2 * DAY, "done", true);
    let (ok, _, batch) = tidy_apply(&c, &["sess-old-0000001".to_string()], now).unwrap();
    assert_eq!(ok.len(), 1);
    // 아무것도 정리하지 않은 정리는 앞 묶음을 지우지 않는다
    let (none, _, b2) = tidy_apply(&c, &["sess-old-0000001".to_string()], now).unwrap();
    assert!(none.is_empty() && b2.is_none());
    assert_eq!(serde_json::from_str::<Value>(&db::get_meta(&c, LAST_TIDY_KEY).unwrap()).unwrap()["batch"], json!(batch));
    assert_eq!(undo_apply(&c, now + 8 * DAY).unwrap()["result"], "expired");
    assert_eq!(hidden(&c, "sess-old-0000001").0, 1);
}

#[test]
fn must_answer_sessions_are_kept_by_the_shared_rule() {
    // 반드시 답해야 할 사항이 남은 세션은 `must::open_sessions` 가 가린다 — 여기선 판정 결과만 흉내 낼 수 없어
    // 같은 집합을 받는 까닭 세기를 본다(정리 쪽은 tidy_apply 가 그 집합을 뺀다)
    let c = db();
    let now = chrono::Utc::now().timestamp_millis();
    add_session(&c, "sess-must-000001", "alpha", now - 2 * DAY, "done", true);
    let must: HashSet<String> = ["sess-must-000001".to_string()].into_iter().collect();
    assert_eq!(archive::kept_reasons(&c, &["sess-must-000001".to_string()], &must).must, 1);
}

#[test]
fn archived_session_returns_to_the_phone_list_rows_only_after_undo() {
    let c = db();
    let now = chrono::Utc::now().timestamp_millis();
    add_session(&c, "sess-back-000001", "alpha", now - 2 * DAY, "done", true);
    tidy_apply(&c, &["sess-back-000001".to_string()], now).unwrap();
    assert!(load_rows(&c).unwrap().is_empty(), "보관하면 폰 목록 행에서 빠진다");
    undo_apply(&c, now).unwrap();
    assert_eq!(load_rows(&c).unwrap().len(), 1);
}

// ── 화면 옮기기 ───────────────────────────────────────────────────────

#[derive(Default)]
struct Gate {
    phones: HashMap<String, bool>,
    sent: RefCell<Vec<FocusEvent>>,
}

impl FocusGate for Gate {
    fn phone(&self, pid: &str) -> Option<bool> {
        self.phones.get(pid).copied()
    }
    fn send(&self, ev: FocusEvent) {
        self.sent.borrow_mut().push(ev);
    }
}

fn reply(c: &Connection, rid: &str, sid: &str, device: &str, state: &str, delivered: i64, sched: Option<&str>) {
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device, delivered_at, sched)
         VALUES (?1, ?2, 'text', '세션 전환 알파', ?3, ?4, ?5, ?3, ?6)",
        params![rid, sid, iso(delivered), state, device, sched],
    )
    .unwrap();
}

#[test]
fn focus_goes_to_the_phone_that_just_spoke_and_quiets_only_that_request() {
    let c = db();
    let now = NOW;
    add_session(&c, "sess-from-000001", "alpha", now - 20 * MIN, "running", false);
    add_session(&c, "sess-to-00000001", "beta", now - 2 * DAY, "done", true);
    // 앞서 돌던 다른 요청(그 폰 답보다 먼저 시작) — 건드리면 안 된다
    c.execute("UPDATE turn SET prompt_at = ?1, origin = 'human' WHERE session_id = 'sess-from-000001'", [iso(now - 20 * MIN)]).unwrap();
    // 폰 답으로 시작된 요청
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES ('sess-from-000001', 'u2', 2, ?1, '세션 전환 베타', 'running', 'inbox')",
        [iso(now - 30_000)],
    )
    .unwrap();
    let mut st = CmdState::default();
    let mut gate = Gate::default();
    // 폰 답 없음 → not_phone
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now), "not_phone");
    // 데스크톱에서 보낸 말 · 예약에서 온 줄 · 10분 넘은 줄은 폰 답이 아니다
    reply(&c, "dk-1", "sess-from-000001", "desktop", "delivered", now - MIN, None);
    reply(&c, "ps_1", "sess-from-000001", "aa11", "delivered", now - MIN, Some("sc1_1"));
    reply(&c, "rid-old", "sess-from-000001", "aa11", "handled", now - 11 * MIN, None);
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now), "not_phone");
    // 방금 보낸 폰 답(두 기기 중 나중 것)
    reply(&c, "rid-first", "sess-from-000001", "aa11", "delivered", now - 3 * MIN, None);
    reply(&c, "rid-last", "sess-from-000001", "bb22", "delivered", now - 40_000, None);
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now), "phone_offline");
    gate.phones.insert("bb22".into(), false);
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now), "old_phone");
    gate.phones.insert("bb22".into(), true);
    gate.phones.insert("aa11".into(), true);
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now), "ok");
    assert_eq!(*gate.sent.borrow(), vec![FocusEvent { pid: "bb22".into(), sid: "sess-to-00000001".into(), rid: "rid-last".into() }], "마지막으로 말한 기기 하나에만");
    // 1초에 한 번
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now + 500), "busy");
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now + 1_500), "ok");
    // 읽음·알림 완료: 폰 답으로 시작된 요청만
    let q = |u: &str| c.query_row("SELECT read_at IS NOT NULL, notified FROM turn WHERE session_id = 'sess-from-000001' AND prompt_uuid = ?1", [u], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, i64>(1)?))).unwrap();
    assert_eq!(q("u2"), (true, 1));
    assert_eq!(q("u1"), (false, 0), "앞서 돌던 요청의 알림은 그대로");
    // 대상이 없거나 보관됐으면 not_found · 형식 오류
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-none-000001", now + 5_000), "not_found");
    archive::set_archived(&c, &["sess-to-00000001".to_string()], true).unwrap();
    assert_eq!(focus_apply(&c, &gate, &mut st, "sess-from-000001", "sess-to-00000001", now + 9_000), "not_found");
    assert_eq!(focus_apply(&c, &gate, &mut st, "-bad", "sess-to-00000001", now + 9_000), "bad_args");
}

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-scli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn command_spool_answers_focus_ignores_junk_and_collects_changes() {
    let root = tmpdir("spool");
    let (cmd, ack) = (root.join("cmd"), root.join("ack"));
    std::fs::create_dir_all(&cmd).unwrap();
    let c = db();
    let now = NOW;
    add_session(&c, "sess-from-000001", "alpha", now - MIN, "running", false);
    add_session(&c, "sess-to-00000001", "beta", now - DAY, "done", true);
    reply(&c, "rid-last", "sess-from-000001", "bb22", "delivered", now - 30_000, None);
    let gate = Gate { phones: [("bb22".to_string(), true)].into_iter().collect(), ..Default::default() };
    let nonce = "0123456789abcdef0123456789abcdef";
    let w = |name: &str, v: Value| std::fs::write(cmd.join(name), v.to_string()).unwrap();
    w("a.json", json!({"op": "focus", "from": "sess-from-000001", "to": "sess-to-00000001", "nonce": nonce, "at": now - 1_000}));
    w("b.json", json!({"op": "changed", "sessions": ["sess-x-00000001", "-bad"], "at": now}));
    w("c.json", json!({"op": "rm", "at": now}));
    w("d.json", json!({"op": "focus", "from": "sess-from-000001", "to": "sess-to-00000001", "nonce": "fedcba9876543210fedcba9876543210", "at": now - 60_000}));
    std::fs::write(cmd.join("e.json"), vec![b' '; (CMD_MAX_BYTES + 1) as usize]).unwrap();
    std::fs::write(cmd.join("f.txt"), "x").unwrap();
    let d = drain_in(&cmd, &ack, &c, &gate, &mut CmdState::default(), now);
    assert!(d.changed);
    assert_eq!(d.sessions, vec!["sess-from-000001".to_string(), "sess-x-00000001".to_string()]);
    assert_eq!(gate.sent.borrow().len(), 1, "오래된 명령은 처리하지 않는다");
    let a: Value = serde_json::from_slice(&std::fs::read(ack.join(format!("{nonce}.json"))).unwrap()).unwrap();
    assert_eq!(a, json!({"result": "ok"}));
    assert!(!ack.join("fedcba9876543210fedcba9876543210.json").exists());
    let left: Vec<String> = std::fs::read_dir(&cmd).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, vec!["f.txt".to_string()], "읽은 명령·큰 파일은 지운다(모르는 확장자는 그대로)");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn caller_is_found_from_env_registry_or_ancestors() {
    let root = tmpdir("caller");
    let reg = root.join("sessions");
    std::fs::create_dir_all(&reg).unwrap();
    std::fs::write(reg.join("500.json"), json!({"pid": 500, "sessionId": "sess-claude-0001", "procStart": "Wed Oct  7 01:02:03 2026"}).to_string()).unwrap();
    std::fs::write(reg.join("700.json"), json!({"pid": 700, "sessionId": "sess-anc-000001", "procStart": "Wed Oct  7 01:02:03 2026"}).to_string()).unwrap();
    struct P;
    impl Procs for P {
        fn alive(&self, pid: i64) -> bool {
            matches!(pid, 500 | 600 | 700)
        }
        fn start_of(&self, pid: i64) -> Option<String> {
            match pid {
                500 | 700 => Some("Wed Oct 7 01:02:03 2026".into()),
                _ => None,
            }
        }
    }
    let parent = |p: u32| match p {
        42 => Some(41),
        41 => Some(700),
        _ => None,
    };
    let env_of = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
    // Codex 가 넘기는 스레드 ID
    let e = env_of(&[("CODEX_THREAD_ID", "thread-cx-000001")]);
    assert_eq!(detect_with(&e, &reg, &P, &parent, 42), Some(Caller { id: "thread-cx-000001".into(), agent: "codex" }));
    // Claude Code 의 CLAUDE_PID → 등록부(시작 시각 같음)
    let e = env_of(&[("CLAUDE_PID", "500"), ("CLAUDE_CODE_SESSION_ID", "sess-env-0000001")]);
    assert_eq!(detect_with(&e, &reg, &P, &parent, 42).unwrap().id, "sess-claude-0001", "등록부가 먼저(/clear 뒤 바뀐 ID)");
    // 등록부가 없으면 살아 있는 CLAUDE_PID 의 환경변수 ID
    let e = env_of(&[("CLAUDE_PID", "600"), ("CLAUDE_CODE_SESSION_ID", "sess-env-0000001")]);
    assert_eq!(detect_with(&e, &reg, &P, &parent, 42).unwrap().id, "sess-env-0000001");
    // 환경변수가 없으면 조상 프로세스의 등록부
    let e = env_of(&[]);
    assert_eq!(detect_with(&e, &reg, &P, &parent, 42).unwrap().id, "sess-anc-000001");
    // 아무것도 없으면 None(터미널에서 직접)
    assert_eq!(detect_with(&e, &reg, &P, &|_| None, 42), None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn relative_times_are_short() {
    assert_eq!(ago(NOW - 30_000, NOW), "방금");
    assert_eq!(ago(NOW - 5 * MIN, NOW), "5분");
    assert_eq!(ago(NOW - 3 * 3_600_000, NOW), "3시간");
    assert_eq!(ago(NOW - 3 * DAY, NOW), "3일");
    assert_eq!(ago(NOW + MIN, NOW), "방금");
}

#[test]
fn args_parse_and_reject_unknown_flags() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let o = Opts::parse(&s(&["--to", "알파 영이", "--pick", "3f9a1c", "--all-agents"])).unwrap();
    assert_eq!((o.to.as_deref(), o.pick.as_deref(), o.all_agents), (Some("알파 영이"), Some("3f9a1c"), true));
    assert!(Opts::parse(&s(&["--rm"])).is_err());
    assert!(Opts::parse(&s(&["--to"])).is_err());
}

// ── 폰 답으로 시작된 정리·되돌리기의 권한(폰 rpc 와 같은 조건) ─────────────────────

fn device_row(c: &Connection, pid: &str, manage: bool) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_manage, created_at) VALUES (?1, '시험 폰', ?2, 1, ?3, '2026-01-01T00:00:00.000Z')",
        params![pid, format!("pub-{pid}"), manage as i64],
    )
    .unwrap();
}

fn open_turn(c: &Connection, sid: &str, uuid: &str, at: i64, status: &str) -> i64 {
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM turn WHERE session_id = ?1), ?3, '폰에서 온 요청', ?4, 'inbox')",
        params![sid, uuid, iso(at), status],
    )
    .unwrap();
    c.last_insert_rowid()
}

fn link(c: &Connection, rid: &str, turn: i64) {
    c.execute("UPDATE conoti_reply SET result_turn = ?2 WHERE reply_id = ?1", params![rid, turn]).unwrap();
}

#[test]
fn phone_started_work_needs_the_phones_manage_permission_even_long_after_delivery() {
    let c = db();
    let now = chrono::Utc::now().timestamp_millis();
    let sid = "sess-caller-00001";
    add_session(&c, sid, "alpha", now - DAY, "done", true);
    add_session(&c, "sess-other-000001", "beta", now - DAY, "done", true);
    device_row(&c, "pid-manage", true);
    device_row(&c, "pid-replyonly", false);
    let me = Who::Verified(sid.into());
    let check = |w: &Who| phone_manage_check(&c, w, now);
    // 폰 답이 없으면(터미널·세션에서 직접) 예전 그대로 · 데스크톱 입력창의 말은 폰이 아니다
    assert_eq!(check(&me), Ok(()));
    assert_eq!(check(&Who::Unverified), Ok(()));
    reply(&c, "rid-desk-0001", sid, "desktop", "delivered", now - MIN, None);
    assert_eq!(check(&me), Ok(()));

    // [우회 재현] 답만 허용한 폰이 31분 전에 "긴 작업 하고 끝나면 정리해" — 그 작업(요청)이 아직 끝나지 않았으면 시간이 지나도 막는다
    let t1 = open_turn(&c, sid, "u-long", now - 30 * MIN, "running");
    reply(&c, "rid-long00001", sid, "pid-replyonly", "delivered", now - 30 * MIN - 2_000, None);
    link(&c, "rid-long00001", t1);
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    // 아직 요청과 이어지지 않았어도 끝나지 않은 요청이 시작되기 1분 안쪽에 들어온 폰 답이면 막는다
    link_none(&c, "rid-long00001");
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    c.execute("UPDATE conoti_reply SET delivered_at = ?1, received_at = ?1 WHERE reply_id = 'rid-long00001'", [iso(now - 32 * MIN)]).unwrap();
    assert_eq!(check(&me), Ok(()), "끝나지 않은 요청보다 2분 앞서 들어온, 이어지지 않은 답은 그 요청의 기원이 아니다");
    link(&c, "rid-long00001", t1);
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    // 그 작업이 끝났으면 — 5분 전에 들어온 답이어도 — 그 뒤 터미널에서 직접 부른 정리는 막지 않는다(오탐 줄이기)
    c.execute("UPDATE turn SET status = 'done' WHERE id = ?1", [t1]).unwrap();
    c.execute("UPDATE conoti_reply SET delivered_at = ?1, received_at = ?1 WHERE reply_id = 'rid-long00001'", [iso(now - 5 * MIN)]).unwrap();
    assert_eq!(check(&me), Ok(()));
    // 막 들어와 아직 이어지지 않은 답(10분 안)은 막는다 · 11분이 지난, 이어지지 않은 답은 보지 않는다
    reply(&c, "rid-new000001", sid, "pid-replyonly", "delivered", now - 2 * MIN, None);
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    c.execute("UPDATE conoti_reply SET delivered_at = ?1, received_at = ?1 WHERE reply_id = 'rid-new000001'", [iso(now - 11 * MIN)]).unwrap();
    assert_eq!(check(&me), Ok(()));
    // 끝나지 않은 요청이 도는 동안 들어온(이어지지 않은) 답은 그 작업에 끼어든 말로 본다 — 11분 전이어도
    let t0 = open_turn(&c, sid, "u-mid", now - 15 * MIN, "running");
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    c.execute("UPDATE turn SET status = 'done' WHERE id = ?1", [t0]).unwrap();
    c.execute("DELETE FROM conoti_reply WHERE reply_id = 'rid-new000001'", []).unwrap();
    // 지금 넣는 중인 줄(전달 시각 없음 — 받은 시각으로)도 센다
    c.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('rid-dlv-00001', ?1, 'text', '세션 정리', ?2, 'delivering', 'pid-replyonly')",
        params![sid, iso(now - MIN)],
    )
    .unwrap();
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    c.execute("DELETE FROM conoti_reply WHERE reply_id = 'rid-dlv-00001'", []).unwrap();
    // 그 폰이 만든 예약에서 온 줄로 시작된 작업도 폰 답 기원이다
    let t2 = open_turn(&c, sid, "u-sched", now - 20 * MIN, "running");
    reply(&c, "rid-sched0001", sid, "pid-replyonly", "delivered", now - 20 * MIN, Some("sc1_1"));
    link(&c, "rid-sched0001", t2);
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    // 기록 관리를 허용한 기기의 작업이면 된다
    c.execute("UPDATE conoti_reply SET device = 'pid-manage' WHERE reply_id = 'rid-sched0001'", []).unwrap();
    assert_eq!(check(&me), Ok(()));
    // PC 의 "폰 답 받기 멈춤" — 폰 답 기원이 있으면 관리 기기라도 막고, 없으면 예전 그대로
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(check(&me), Err(Deny::Paused));
    assert_eq!(check(&Who::Verified("sess-other-000001".into())), Ok(()));
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    // 지운(연결 해제한) 기기의 작업 → 막는다
    c.execute("UPDATE conoti_reply SET device = 'pid-removed' WHERE reply_id = 'rid-sched0001'", []).unwrap();
    assert_eq!(check(&me), Err(Deny::PhoneWork));
    c.execute("UPDATE turn SET status = 'done' WHERE id = ?1", [t2]).unwrap();
    assert_eq!(check(&me), Ok(()));

    // 꺼진 세션을 이어서 실행해 새 세션 ID 가 생긴 경우 — 아직 이어지지 않은 옛 세션의 폰 답 뒤에 생긴 세션이면 막는다
    reply(&c, "rid-resume001", "sess-other-000001", "pid-replyonly", "delivered", now - 3 * MIN, None);
    c.execute("INSERT INTO session (id, first_at) VALUES ('sess-resumed-0001', ?1), ('sess-older-000001', ?2)", params![iso(now - 2 * MIN), iso(now - DAY)]).unwrap();
    assert_eq!(check(&Who::Verified("sess-resumed-0001".into())), Err(Deny::PhoneWork));
    assert_eq!(check(&Who::Verified("sess-older-000001".into())), Ok(()), "그 전부터 있던 다른 세션은 상관없다");
    assert_eq!(check(&me), Ok(()), "다른 세션의 폰 답은 상관없다");
    // [위조 재현] 호출 세션을 확인하지 못하면(환경변수만 — 다른 세션 ID 를 대도) 모든 세션을 본다
    assert_eq!(check(&Who::Unverified), Err(Deny::UnverifiedCaller));
    c.execute("DELETE FROM conoti_reply WHERE reply_id = 'rid-resume001'", []).unwrap();
    assert_eq!(check(&Who::Unverified), Ok(()));
    let codes: Vec<&str> = [Deny::PhoneWork, Deny::Paused, Deny::UnverifiedCaller].iter().map(|d| d.code()).collect();
    assert_eq!(codes, vec!["phone_work", "paused", "unverified_caller"]);
}

fn link_none(c: &Connection, rid: &str) {
    c.execute("UPDATE conoti_reply SET result_turn = NULL WHERE reply_id = ?1", [rid]).unwrap();
}

#[test]
fn only_a_registry_checked_ancestor_is_a_verified_caller() {
    // 권한 판정의 호출 세션은 조상 프로세스의 등록부(PID · 시작 시각 같음)로 확인한 것만 — 환경변수는 보지 않는다
    let root = tmpdir("verified");
    let reg = root.join("sessions");
    std::fs::create_dir_all(&reg).unwrap();
    std::fs::write(reg.join("700.json"), json!({"pid": 700, "sessionId": "sess-anc-000001", "procStart": "Wed Oct  7 01:02:03 2026"}).to_string()).unwrap();
    std::fs::write(reg.join("800.json"), json!({"pid": 800, "sessionId": "sess-nostart-001"}).to_string()).unwrap();
    std::fs::write(reg.join("900.json"), json!({"pid": 900, "sessionId": "sess-reused-0001", "procStart": "Mon Oct  5 09:00:00 2026"}).to_string()).unwrap();
    struct P;
    impl Procs for P {
        fn alive(&self, pid: i64) -> bool {
            matches!(pid, 700 | 800 | 900)
        }
        fn start_of(&self, pid: i64) -> Option<String> {
            matches!(pid, 700 | 900).then(|| "Wed Oct 7 01:02:03 2026".into())
        }
    }
    let chain = |top: u32| move |p: u32| match p {
        42 => Some(41),
        41 => Some(top),
        _ => None,
    };
    assert_eq!(verified_with(&reg, &P, &chain(700), 42), Who::Verified("sess-anc-000001".into()));
    assert_eq!(verified_with(&reg, &P, &chain(800), 42), Who::Unverified, "시작 시각을 대조하지 못한 등록부(live?)는 확인이 아니다");
    assert_eq!(verified_with(&reg, &P, &chain(900), 42), Who::Unverified, "시작 시각이 다르면 PID 재사용");
    assert_eq!(verified_with(&reg, &P, &|_| None, 42), Who::Unverified, "터미널에서 직접");
    let _ = std::fs::remove_dir_all(&root);
}
