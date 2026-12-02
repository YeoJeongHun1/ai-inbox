//! 폰의 세션 목록·정리·되돌리기(`sess_rpc` — RELAY §4-6) 단위 시험. 살아 있음은 가짜 `World`, DB 는 메모리. 이름·경로·글은 모두 가짜다.
//!
//! 못 박는 것: 목록 모양·칸(내용·경로 없음 · 시각 ISO · 상태 낱말 제한) · 보관 수·되돌리기 상태는 기록 관리 기기에만 ·
//! 미리보기 → 실행 → 되돌리기 왕복(지우지 않음) · 본 것만 보관(`plan` 대조 — 바뀌면 `conflict`) · 허용 단계별 허용/거절 · 멈춤 ·
//! 본문 크기·형식·요청 횟수·쓰기 간격 · CLI 와 같은 고르기 · 오류 글에 이름·ID 없음 · 되돌리기 상태 = 실제 되돌린 수.

use super::*;
use crate::live::Probe;
use crate::{archive, db};
use rusqlite::params;

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

/// 세션 하나 + 끝난 요청 하나(읽음). 이름은 사용자가 붙인 이름(`title`), 글·경로는 응답에 나오면 안 되는 가짜 값
fn add(c: &Connection, id: &str, name: Option<&str>, last: i64, agent: Option<&str>) {
    c.execute(
        "INSERT INTO session (id, project_dir, title, agent) VALUES (?1, '/work/secret-proj', ?2, ?3)",
        params![id, name, agent],
    )
    .unwrap();
    let at = time::iso_from_ms(last);
    c.execute(
        "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status, ended_at, read_at, origin)
         VALUES (?1, 'u1', 1, ?2, '비밀 요청 글', '응답 본문 글', 'done', ?2, ?2, 'human')",
        params![id, at],
    )
    .unwrap();
}

fn world(live: &[(&str, &str)]) -> World {
    World {
        claude: live.iter().map(|(id, st)| (id.to_string(), Probe { life: Life::Live, status: Some(st.to_string()) })).collect(),
        codex_locks: Some(HashSet::new()),
    }
}

fn caller(pid: &str, reply: bool, manage: bool) -> Caller<'_> {
    Caller { pid, can_reply: reply, can_manage: manage, can_schedule: false }
}

fn hidden(c: &Connection, id: &str) -> i64 {
    c.query_row("SELECT hidden FROM session WHERE id = ?1", [id], |r| r.get(0)).unwrap()
}

/// 같은 이름 셋(하나 실행 중) · 다른 이름 하나(오래됨) · 이름 없는 것 하나(오래됨) · 최근에 끝난 것 하나(30분 안 — 정리 안 함)
fn fixture(c: &Connection) -> i64 {
    let now = now_ms();
    add(c, "sess-alpha-live01", Some("alpha-02"), now - MIN, None);
    add(c, "sess-alpha-old001", Some("Alpha 02"), now - 2 * DAY, None);
    add(c, "sess-alpha-old002", Some("alpha 2"), now - 3 * DAY, None);
    add(c, "sess-beta-0000001", Some("beta"), now - 4 * DAY, None);
    add(c, "sess-noname-00001", None, now - 5 * DAY, None);
    add(c, "sess-fresh-000001", Some("fresh"), now - 10 * MIN, None);
    now
}

fn w() -> World {
    world(&[("sess-alpha-live01", "busy")])
}

fn run(c: &Connection, m: &str, p: Value, who: &Caller, lim: &Mutex<Limit>, at: Instant) -> (RpcResult, bool) {
    call(c, m, &p, who, &w, lim, now_ms(), at)
}

#[test]
fn list_groups_names_with_iso_times_and_no_content_paths_or_extra_fields() {
    let c = db();
    fixture(&c);
    let lim = Mutex::new(Limit::default());
    let view = caller("dev-view", false, false);
    let (r, changed) = run(&c, "session_list", json!({}), &view, &lim, Instant::now());
    let out = r.unwrap();
    assert!(!changed);
    let text = out.to_string();
    for bad in ["/work/", "secret-proj", "비밀 요청", "응답 본문"] {
        assert!(!text.contains(bad), "{bad} 가 실렸다: {text}");
    }
    // 보기만 기기에는 보관 수·되돌리기 상태·정리 단추가 없다
    assert!(out.get("archived").is_none() && out.get("undo").is_none(), "{out}");
    assert_eq!(out["can_tidy"], false);
    let g = &out["groups"][0];
    assert_eq!(g["name"], "alpha-02", "실행 중 묶음이 앞 · 대표의 이름");
    assert_eq!(g["pick"], "sess-alpha-live01");
    assert_eq!(g["st"], "busy");
    assert_eq!(g["ended"], 2);
    assert_eq!(g["live"].as_array().unwrap().len(), 1);
    assert_eq!(g["live"][0]["sid"], "sess-alpha-live01");
    assert!(g["last_at"].as_str().unwrap().ends_with('Z'), "시각은 ISO(폰이 언어대로 그린다)");
    // 묶음 칸은 정해진 것만(직렬화 호환 — 칸을 더하면 계약서·이 시험을 함께 고친다)
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(g), vec!["agent", "ended", "last_at", "live", "name", "pick", "st"]);
    assert_eq!(keys(&g["live"][0]), vec!["last_at", "sid", "st"]);
    assert_eq!(keys(&out), vec!["can_tidy", "groups", "unnamed"]);
    let beta = out["groups"].as_array().unwrap().iter().find(|g| g["name"] == "beta").unwrap();
    assert_eq!((beta["st"].as_str(), beta["live"].as_array().unwrap().len(), beta["ended"].as_i64()), (Some("ended"), 0, Some(1)));
    assert_eq!(out["unnamed"], json!({"live": 0, "ended": 1}), "이름 없는 세션은 수만");
}

#[test]
fn registry_status_words_are_reduced_to_known_values() {
    assert_eq!(st(&Probe { life: Life::Live, status: Some("weird /path/x".into()) }), "live");
    assert_eq!(st(&Probe { life: Life::Maybe, status: Some("idle".into()) }), "idle");
    assert_eq!(st(&Probe { life: Life::Unknown, status: None }), "unknown");
    assert_eq!(st(&Probe::ended()), "ended");
}

#[test]
fn dry_run_then_plan_then_undo_round_trip_never_deletes() {
    let c = db();
    fixture(&c);
    let turns = |c: &Connection| c.query_row("SELECT COUNT(*) FROM turn", [], |r| r.get::<_, i64>(0)).unwrap();
    let before = turns(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let t0 = Instant::now();
    // 1) 미리보기 — 쓰지 않는다
    let (r, changed) = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0);
    let pv = r.unwrap();
    assert!(!changed);
    assert_eq!(pv["n"], 4, "{pv}");
    let sids: Vec<&str> = pv["items"].as_array().unwrap().iter().map(|x| x["sid"].as_str().unwrap()).collect();
    assert_eq!(sids, vec!["sess-alpha-old001", "sess-alpha-old002", "sess-beta-0000001", "sess-noname-00001"], "최근 것부터");
    let why: Vec<&str> = pv["items"].as_array().unwrap().iter().map(|x| x["why"].as_str().unwrap()).collect();
    assert_eq!(why, vec!["dup", "dup", "old", "old"]);
    assert_eq!(pv["items"][3]["name"], Value::Null, "이름 없는 세션은 null — 첫 요청 글로 이름을 만들지 않는다");
    assert!(!pv.to_string().contains("/work/") && !pv.to_string().contains("비밀"));
    assert_eq!(pv["kept"], json!({"unread": 0, "pinned": 0, "active": 0, "pending": 0, "sched": 0, "history": 0, "must": 0}));
    let plan = pv["plan"].as_str().unwrap().to_string();
    assert!(valid_plan(&plan));
    assert_eq!(hidden(&c, "sess-alpha-old001"), 0, "미리보기는 쓰지 않는다");
    // 2) 실행 — 본 것만 보관
    let (r, changed) = run(&c, "session_tidy", json!({"plan": plan}), &mgr, &lim, t0);
    let done = r.unwrap();
    assert!(changed);
    assert_eq!((done["n"].as_i64(), done["skipped"].as_i64()), (Some(4), Some(0)), "{done}");
    assert_eq!(done["undo"]["n"], 4);
    for id in sids.iter() {
        assert_eq!(hidden(&c, id), 1);
    }
    assert_eq!(hidden(&c, "sess-alpha-live01"), 0);
    assert_eq!(hidden(&c, "sess-fresh-000001"), 0, "막 끝난 세션(30분 안)은 남긴다");
    assert_eq!(turns(&c), before, "지우지 않는다 — 보관만");
    // 목록: 기록 관리 기기는 묶음별 보관 수·되돌리기 상태를 본다
    let (r, _) = run(&c, "session_list", json!({}), &mgr, &lim, t0);
    let out = r.unwrap();
    assert_eq!(out["groups"][0]["archived"], 2);
    assert_eq!(out["archived"], 4);
    assert_eq!(out["undo"]["n"], 4);
    assert_eq!(out["can_tidy"], true);
    // 같은 plan 을 다시 보내면 지금 고른 결과(빈 묶음)와 달라 conflict — 더 보관하지 않는다
    let (r, changed) = run(&c, "session_tidy", json!({"plan": plan}), &mgr, &lim, t0 + Duration::from_secs(3));
    assert_eq!(r.unwrap_err().0, "conflict");
    assert!(!changed);
    // 3) 되돌리기 — 쓰기 간격(2초) 안이면 busy, 지나면 그 묶음 그대로
    let (r, _) = run(&c, "session_undo", json!({}), &mgr, &lim, t0 + Duration::from_millis(500));
    assert_eq!(r.unwrap_err().0, "busy");
    let (r, changed) = run(&c, "session_undo", json!({}), &mgr, &lim, t0 + Duration::from_secs(3));
    assert_eq!(r.unwrap(), json!({"n": 4, "result": "ok"}));
    assert!(changed);
    for id in sids.iter() {
        assert_eq!(hidden(&c, id), 0);
    }
    let (r, changed) = run(&c, "session_undo", json!({}), &mgr, &lim, t0 + Duration::from_secs(6));
    assert_eq!(r.unwrap(), json!({"n": 0, "result": "nothing"}), "되돌리기는 한 번");
    assert!(!changed);
}

#[test]
fn a_plan_is_refused_when_the_selection_changed_after_the_preview() {
    let c = db();
    fixture(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let t0 = Instant::now();
    let plan = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap()["plan"].as_str().unwrap().to_string();
    // 미리보기 뒤 사람이 하나를 고정 — 안전 조건이 빼므로 고른 결과가 달라진다
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'sess-beta-0000001'", []).unwrap();
    let (r, changed) = run(&c, "session_tidy", json!({"plan": plan}), &mgr, &lim, t0);
    let e = r.unwrap_err();
    assert_eq!(e.0, "conflict");
    assert!(!changed);
    for id in ["sess-alpha-old001", "sess-alpha-old002", "sess-noname-00001"] {
        assert_eq!(hidden(&c, id), 0, "미리보기와 다르면 아무것도 보관하지 않는다");
    }
    // 새 미리보기는 고정한 것을 빼고 남긴 까닭에 센다
    let pv = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap();
    assert_eq!((pv["n"].as_i64(), pv["kept"]["pinned"].as_i64()), (Some(3), Some(1)));
    // 형식 밖 plan · plan 없음은 bad_request
    for p in [json!({}), json!({"plan": "XYZ"}), json!({"plan": "0123456789ABCDEF"}), json!({"plan": 5}), json!({"dry": "yes"})] {
        assert_eq!(run(&c, "session_tidy", p.clone(), &mgr, &lim, t0).0.unwrap_err().0, "bad_request", "{p}");
    }
}

#[test]
fn permission_levels_view_reply_manage_and_the_pause_switch() {
    let c = db();
    fixture(&c);
    let t0 = Instant::now();
    for (who, can) in [(caller("dev-view", false, false), false), (caller("dev-reply", true, false), false), (caller("dev-mgr", true, true), true)] {
        let lim = Mutex::new(Limit::default());
        let (r, _) = run(&c, "session_list", json!({}), &who, &lim, t0);
        assert_eq!(r.unwrap()["can_tidy"], can, "{}", who.pid);
        for (m, p) in [("session_tidy", json!({"dry": true})), ("session_tidy", json!({"plan": "0000000000000000"})), ("session_undo", json!({}))] {
            let (r, changed) = run(&c, m, p, &who, &lim, t0);
            if can {
                assert!(r.is_ok() || r.as_ref().unwrap_err().0 == "conflict", "{}: {m} {r:?}", who.pid);
            } else {
                assert_eq!(r.unwrap_err().0, "rejected", "{}: {m}", who.pid);
                assert!(!changed);
            }
        }
    }
    // PC 의 "폰 답 받기 멈춤" — 기록 관리 기기도 정리·되돌리기는 거절, 목록은 된다(정리 단추는 꺼짐)
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    assert_eq!(run(&c, "session_list", json!({}), &mgr, &lim, t0).0.unwrap()["can_tidy"], false);
    assert_eq!(run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap_err().0, "rejected");
    assert_eq!(run(&c, "session_undo", json!({}), &mgr, &lim, t0).0.unwrap_err().0, "rejected");
    for id in ["sess-alpha-old001", "sess-beta-0000001"] {
        assert_eq!(hidden(&c, id), 0);
    }
}

#[test]
fn body_size_shape_request_rate_and_write_gap_are_limited() {
    let c = db();
    fixture(&c);
    let mgr = caller("dev-mgr", true, true);
    let other = caller("dev-two", true, true);
    let t0 = Instant::now();
    let lim = Mutex::new(Limit::default());
    // 본문: 객체(또는 없음)만 · 512바이트까지
    let big = json!({"dry": true, "pad": "x".repeat(P_MAX)});
    assert_eq!(run(&c, "session_tidy", big, &mgr, &lim, t0).0.unwrap_err(), ("bad_request", TOO_BIG.to_string()));
    for p in [json!([1, 2]), json!("list"), json!(3)] {
        assert_eq!(run(&c, "session_list", p, &mgr, &lim, t0).0.unwrap_err().0, "bad_request");
    }
    assert!(run(&c, "session_list", Value::Null, &mgr, &lim, t0).0.is_ok(), "p 없음은 빈 요청");
    // 기기마다 10초에 12건(거절한 요청은 세지 않는다 — 위 4건은 크기·형식 거절 전에 끝났다)
    let lim = Mutex::new(Limit::default());
    for i in 0..PER_WINDOW {
        assert!(run(&c, "session_list", json!({}), &mgr, &lim, t0 + Duration::from_millis(i as u64)).0.is_ok(), "{i}");
    }
    let (r, _) = run(&c, "session_list", json!({}), &mgr, &lim, t0 + Duration::from_millis(50));
    assert_eq!(r.unwrap_err(), ("busy", BUSY.to_string()));
    assert!(run(&c, "session_list", json!({}), &other, &lim, t0 + Duration::from_millis(60)).0.is_ok(), "다른 기기는 따로 센다");
    assert!(run(&c, "session_list", json!({}), &mgr, &lim, t0 + WINDOW + Duration::from_millis(20)).0.is_ok(), "창이 지나면 다시");
    // 쓰기는 PC 전체에서 2초에 한 번(기기가 달라도)
    let lim = Mutex::new(Limit::default());
    let plan = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap()["plan"].as_str().unwrap().to_string();
    assert!(run(&c, "session_tidy", json!({"plan": plan}), &mgr, &lim, t0).0.is_ok());
    assert_eq!(run(&c, "session_undo", json!({}), &other, &lim, t0 + Duration::from_secs(1)).0.unwrap_err().0, "busy");
    assert_eq!(run(&c, "session_undo", json!({}), &other, &lim, t0 + WRITE_GAP).0.unwrap()["n"], 4);
}

#[test]
fn errors_carry_fixed_text_without_names_or_ids() {
    let c = db();
    fixture(&c);
    let lim = Mutex::new(Limit::default());
    let t0 = Instant::now();
    let mut errs = Vec::new();
    errs.push(run(&c, "session_tidy", json!({"dry": true}), &caller("dev-view", false, false), &lim, t0).0.unwrap_err());
    errs.push(run(&c, "session_tidy", json!({"plan": "0000000000000000"}), &caller("dev-mgr", true, true), &lim, t0).0.unwrap_err());
    errs.push(run(&c, "session_tidy", json!({"pad": "y".repeat(600)}), &caller("dev-mgr", true, true), &lim, t0).0.unwrap_err());
    errs.push(run(&c, "session_nope", json!({}), &caller("dev-mgr", true, true), &lim, t0).0.unwrap_err());
    assert_eq!(errs.iter().map(|e| e.0).collect::<Vec<_>>(), vec!["rejected", "conflict", "bad_request", "unknown_method"]);
    for (_, msg) in &errs {
        for bad in ["sess-", "alpha", "beta", "/work", "비밀"] {
            assert!(!msg.contains(bad), "{msg}");
        }
    }
}

#[test]
fn phone_preview_selects_exactly_what_the_cli_selects() {
    let c = db();
    let now = fixture(&c);
    // 안 읽은 결과가 있는 세션 하나 — CLI·폰 모두 안전 조건으로 남긴다
    add(&c, "sess-unread-00001", Some("gamma"), now - 6 * DAY, None);
    c.execute("UPDATE turn SET read_at = NULL WHERE session_id = 'sess-unread-00001'", []).unwrap();
    let wd = w();
    let (v, cand) = session_cli::tidy_candidates(&c, &wd, now).unwrap();
    let ids: Vec<String> = cand.iter().map(|(i, _)| v.rows[*i].id.clone()).collect();
    assert_eq!(session_cli::tidy_plan(&v, now, session_cli::tidy_days(&c)).len(), ids.len(), "까닭을 다는 판정과 CLI 판정이 같다");
    let cli = session_cli::tidy_preview(&c, ids, now).unwrap();
    let lim = Mutex::new(Limit::default());
    let pv = call(&c, "session_tidy", &json!({"dry": true}), &caller("dev-mgr", true, true), &|| world(&[("sess-alpha-live01", "busy")]), &lim, now, Instant::now()).0.unwrap();
    let mut phone: Vec<String> = pv["items"].as_array().unwrap().iter().map(|x| x["sid"].as_str().unwrap().to_string()).collect();
    let mut want = cli.ok.clone();
    phone.sort();
    want.sort();
    assert_eq!(phone, want);
    assert_eq!(pv["kept"]["unread"], 1);
    assert_eq!(serde_json::to_value(&cli.kept).unwrap(), pv["kept"]);
    assert_eq!(pv["plan"], json!(plan_token(&cli.ok)));
}

#[test]
fn undo_state_counts_exactly_what_undo_restores() {
    let c = db();
    fixture(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let t0 = Instant::now();
    let plan = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap()["plan"].as_str().unwrap().to_string();
    run(&c, "session_tidy", json!({"plan": plan}), &mgr, &lim, t0).0.unwrap();
    // 묶음 뒤에 사람이 하나를 따로 다시 보관(다른 시각) · 하나는 새 활동으로 돌아옴 — 되돌리기는 나머지 둘만
    c.execute("UPDATE session SET archived_at = '2099-01-01T00:00:00.000Z' WHERE id = 'sess-alpha-old001'", []).unwrap();
    archive::set_archived(&c, &["sess-beta-0000001".to_string()], false).unwrap();
    let list = run(&c, "session_list", json!({}), &mgr, &lim, t0).0.unwrap();
    assert_eq!(list["undo"]["n"], 2);
    let (r, _) = run(&c, "session_undo", json!({}), &mgr, &lim, t0 + WRITE_GAP);
    assert_eq!(r.unwrap()["n"], 2);
    assert_eq!(hidden(&c, "sess-alpha-old001"), 1, "사람이 다시 보관한 것은 그대로");
    let list = run(&c, "session_list", json!({}), &mgr, &lim, t0 + WRITE_GAP).0.unwrap();
    assert_eq!(list["undo"], Value::Null, "되돌린 뒤엔 없음");
}

#[test]
fn undo_is_gone_after_seven_days() {
    let c = db();
    let now = fixture(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let w = || world(&[("sess-alpha-live01", "busy")]);
    let t0 = Instant::now();
    let plan = call(&c, "session_tidy", &json!({"dry": true}), &mgr, &w, &lim, now, t0).0.unwrap()["plan"].as_str().unwrap().to_string();
    call(&c, "session_tidy", &json!({"plan": plan}), &mgr, &w, &lim, now, t0).0.unwrap();
    let later = now + session_cli::UNDO_MS + MIN;
    let list = call(&c, "session_list", &json!({}), &mgr, &w, &lim, later, t0).0.unwrap();
    assert_eq!(list["undo"], Value::Null);
    let (r, changed) = call(&c, "session_undo", &json!({}), &mgr, &w, &lim, later, t0 + WRITE_GAP);
    assert_eq!(r.unwrap(), json!({"n": 0, "result": "expired"}));
    assert!(!changed);
    assert_eq!(hidden(&c, "sess-beta-0000001"), 1);
}

#[test]
fn list_and_preview_are_capped() {
    let c = db();
    let now = now_ms();
    // 같은 이름 실행 중 10개 → 8개 + live_more 2
    let mut live = Vec::new();
    for i in 0..10 {
        let id = format!("sess-many-live-{i:02}");
        add(&c, &id, Some("many"), now - MIN, None);
        live.push(id);
    }
    // 이름이 다른 오래된 세션 110개 → 묶음 40 + more, 미리보기 100 + more
    for i in 0..110 {
        add(&c, &format!("sess-old-{i:04}-xx"), Some(&format!("old {i}")), now - 3 * DAY - i as i64 * MIN, None);
    }
    let wd = World { claude: live.iter().map(|id| (id.clone(), Probe { life: Life::Live, status: Some("idle".into()) })).collect(), codex_locks: None };
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let out = call(&c, "session_list", &json!({}), &mgr, &|| World { claude: wd.claude.clone(), codex_locks: None }, &lim, now, Instant::now()).0.unwrap();
    assert_eq!(out["groups"].as_array().unwrap().len(), session_cli::MAX_GROUPS);
    assert_eq!(out["more"], 111 - session_cli::MAX_GROUPS);
    let g = &out["groups"][0];
    assert_eq!((g["live"].as_array().unwrap().len(), g["live_more"].as_i64(), g["ended"].as_i64()), (LIVE_MAX, Some(2), Some(0)));
    let pv = call(&c, "session_tidy", &json!({"dry": true}), &mgr, &|| World { claude: wd.claude.clone(), codex_locks: None }, &lim, now, Instant::now()).0.unwrap();
    assert_eq!((pv["n"].as_i64(), pv["items"].as_array().unwrap().len(), pv["more"].as_i64()), (Some(110), ITEMS_MAX, Some(10)));
    assert!(pv.to_string().len() < 32 * 1024, "미리보기 응답이 작다: {}", pv.to_string().len());
}

#[test]
fn codex_unknown_life_is_shown_but_never_tidied() {
    let c = db();
    let now = now_ms();
    add(&c, "thread-codex-00001", Some("delta"), now - 9 * DAY, Some("codex"));
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    // 잠금을 볼 수 없는 플랫폼(locks = None) → unknown
    let w = || World { claude: HashMap::new(), codex_locks: None };
    let out = call(&c, "session_list", &json!({}), &mgr, &w, &lim, now, Instant::now()).0.unwrap();
    assert_eq!((out["groups"][0]["agent"].as_str(), out["groups"][0]["st"].as_str()), (Some("codex"), Some("unknown")));
    let pv = call(&c, "session_tidy", &json!({"dry": true}), &mgr, &w, &lim, now, Instant::now()).0.unwrap();
    assert_eq!(pv["n"], 0, "알 수 없음은 정리하지 않는다");
}

#[test]
fn plan_token_is_order_free_hex16_and_read_only_marks_previews() {
    let a = plan_token(&["b".into(), "a".into()]);
    assert_eq!(a, plan_token(&["a".into(), "b".into(), "a".into()]));
    assert_ne!(a, plan_token(&["a".into()]));
    assert!(valid_plan(&a) && valid_plan(&plan_token(&[])));
    assert!(read_only("session_list", &json!({})));
    assert!(read_only("session_tidy", &json!({"dry": true})));
    assert!(!read_only("session_tidy", &json!({"plan": a})));
    assert!(!read_only("session_undo", &json!({})));
}

// ── 가산 필드(요청 `detail` · `scope:"recommended"` — 새 caps 없음) ─────────────────────

/// 데스크톱 분석이 갈리는 세션들 — 같은 이름 셋(하나 실행 중) · 같은 이름 둘(최근 것 · 고정한 옛 것) · 이름 있는 20일 ·
/// 이름 없는 8일(데스크톱도 정리) · 이름 없는 2일(예전 고르기만 정리) · 요청 없는 빈 세션
fn fixture2(c: &Connection) -> i64 {
    let now = now_ms();
    add(c, "sess-alpha-live01", Some("alpha-02"), now - MIN, None);
    add(c, "sess-alpha-old001", Some("Alpha 02"), now - 2 * DAY, None);
    add(c, "sess-alpha-old002", Some("alpha 2"), now - 3 * DAY, None);
    add(c, "sess-delta-new001", Some("delta"), now - 120 * MIN, None);
    add(c, "sess-delta-pin001", Some("delta"), now - 3 * DAY, None);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'sess-delta-pin001'", []).unwrap();
    add(c, "sess-gamma-old001", Some("gamma"), now - 20 * DAY, None);
    add(c, "sess-noname-8days", None, now - 8 * DAY, None);
    add(c, "sess-noname-2days", None, now - 2 * DAY, None);
    c.execute("INSERT INTO session (id, project_dir) VALUES ('sess-empty-000001', '/work/secret-proj')", []).unwrap();
    // 같은 이름 둘 — 고정한 최근 것(까닭 둘: 고정 · 가장 최근) · 안 읽은 결과가 있는 옛 것(정리 후보지만 안전 조건에 걸림)
    add(c, "sess-eps-new0001", Some("eps"), now - 60 * MIN, None);
    add(c, "sess-eps-old0001", Some("eps"), now - 2 * DAY, None);
    c.execute("UPDATE session SET pinned = 1 WHERE id = 'sess-eps-new0001'", []).unwrap();
    c.execute("UPDATE turn SET read_at = NULL WHERE session_id = 'sess-eps-old0001'", []).unwrap();
    now
}

fn sorted_keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

fn sids(v: &Value) -> Vec<String> {
    let mut s: Vec<String> = v["items"].as_array().unwrap().iter().map(|x| x["sid"].as_str().unwrap().to_string()).collect();
    s.sort();
    s
}

#[test]
fn old_requests_keep_the_exact_shape_and_bytes() {
    // 가산 필드를 청하지 않은 요청(옛 폰)은 칸도 바이트도 예전 그대로 — `detail:false`·모르는 scope 도 같다
    let c = db();
    fixture2(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let t0 = Instant::now();
    let plain = run(&c, "session_list", json!({}), &mgr, &lim, t0).0.unwrap();
    for p in [json!({"detail": false}), json!({"scope": "everything"}), json!(null)] {
        assert_eq!(run(&c, "session_list", p, &mgr, &lim, t0).0.unwrap().to_string(), plain.to_string());
    }
    let text = plain.to_string();
    assert!(!text.contains("\"tidy\"") && !text.contains("\"kind\"") && !text.contains("\"keep\""), "{text}");
    for g in plain["groups"].as_array().unwrap() {
        assert!(sorted_keys(g).iter().all(|k| ["agent", "archived", "ended", "last_at", "live", "name", "pick", "st", "sure", "live_more"].contains(&k.as_str())), "{g}");
    }
    let pv = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap();
    assert_eq!(sorted_keys(&pv), vec!["dry", "items", "kept", "n", "plan"]);
    for it in pv["items"].as_array().unwrap() {
        assert_eq!(sorted_keys(it), vec!["agent", "last_at", "name", "sid", "why"]);
    }
    let pv2 = run(&c, "session_tidy", json!({"dry": true, "scope": "visible"}), &mgr, &lim, t0).0.unwrap();
    assert_eq!(pv2.to_string(), pv.to_string(), "모르는 scope 는 예전 고르기");
    // 예전 고르기: 끝난 중복 + 끝난 지 1일(PC 설정) — 빈 세션은 없다
    assert_eq!(sids(&pv), vec!["sess-alpha-old001", "sess-alpha-old002", "sess-gamma-old001", "sess-noname-2days", "sess-noname-8days"]);
}

#[test]
fn detail_marks_sessions_with_the_desktop_kind_and_keep() {
    let c = db();
    fixture2(&c);
    let lim = Mutex::new(Limit::default());
    let view = caller("dev-view", false, false);
    let t0 = Instant::now();
    // 목록은 보기만 기기도 — 대표·실행 중 줄에 tidy(해당하는 세션만)
    let out = run(&c, "session_list", json!({"detail": true}), &view, &lim, t0).0.unwrap();
    let group = |name: &str| out["groups"].as_array().unwrap().iter().find(|g| g["name"] == name).unwrap().clone();
    let alpha = group("alpha-02");
    assert_eq!(alpha["tidy"], json!({"kind": null, "keep": "running"}));
    assert_eq!(alpha["live"][0]["tidy"], json!({"kind": null, "keep": "running"}));
    assert_eq!(group("delta")["tidy"], json!({"kind": null, "keep": "latest"}));
    assert_eq!(group("gamma")["tidy"], json!({"kind": "old", "keep": "old_default"}));
    assert_eq!(group("eps")["tidy"], json!({"kind": null, "keep": "pinned"}), "까닭이 둘이면 가장 중요한 것(고정 > 가장 최근)");
    let text = out.to_string();
    for bad in ["/work/", "secret-proj", "비밀 요청", "응답 본문"] {
        assert!(!text.contains(bad), "{bad}: {text}");
    }
    // 가산 필드를 빼면 예전 응답과 같다
    let mut stripped = out.clone();
    for g in stripped["groups"].as_array_mut().unwrap() {
        g.as_object_mut().unwrap().remove("tidy");
        for l in g["live"].as_array_mut().unwrap() {
            l.as_object_mut().unwrap().remove("tidy");
        }
    }
    assert_eq!(stripped, run(&c, "session_list", json!({}), &view, &lim, t0).0.unwrap());
    // 미리보기 + detail: 고르기·plan 은 그대로, 분류별 수와 줄마다 kind·keep
    let mgr = caller("dev-mgr", true, true);
    let plain = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap();
    let pv = run(&c, "session_tidy", json!({"dry": true, "detail": true}), &mgr, &lim, t0).0.unwrap();
    assert_eq!(pv["plan"], plain["plan"]);
    assert_eq!(pv["n"], plain["n"]);
    assert_eq!(pv["groups"], json!({"dup": 2, "unnamed": 1, "empty": 1, "old": 1, "visible": 4, "hidden_empty": 1}));
    let item = |sid: &str| pv["items"].as_array().unwrap().iter().find(|i| i["sid"] == sid).unwrap().clone();
    assert_eq!((item("sess-alpha-old001")["kind"].clone(), item("sess-alpha-old001")["keep"].clone()), (json!("dup"), Value::Null));
    assert_eq!((item("sess-gamma-old001")["kind"].clone(), item("sess-gamma-old001")["keep"].clone()), (json!("old"), json!("old_default")));
    assert_eq!(item("sess-noname-8days")["kind"], "unnamed");
    assert_eq!((item("sess-noname-2days")["kind"].clone(), item("sess-noname-2days")["keep"].clone()), (Value::Null, Value::Null), "예전 고르기에만 드는 세션");
}

#[test]
fn scope_recommended_tidies_like_the_desktop_button() {
    let c = db();
    fixture2(&c);
    let lim = Mutex::new(Limit::default());
    let mgr = caller("dev-mgr", true, true);
    let t0 = Instant::now();
    let plain = run(&c, "session_tidy", json!({"dry": true}), &mgr, &lim, t0).0.unwrap();
    let (r, changed) = run(&c, "session_tidy", json!({"dry": true, "scope": "recommended"}), &mgr, &lim, t0);
    let pv = r.unwrap();
    assert!(!changed);
    assert_eq!(pv["scope"], "recommended", "알아들었다는 표시(옛 PC 는 싣지 않는다)");
    // 권장 = 끝난 중복 + 이름 없음(7일) + 빈 세션 — 이름 있는 20일·이름 없는 2일은 아니다
    assert_eq!(sids(&pv), vec!["sess-alpha-old001", "sess-alpha-old002", "sess-empty-000001", "sess-noname-8days"]);
    assert_eq!(pv["n"], 4);
    assert_ne!(pv["plan"], plain["plan"]);
    assert_eq!(pv["groups"], json!({"dup": 2, "unnamed": 1, "empty": 1, "old": 1, "visible": 4, "hidden_empty": 1}));
    assert_eq!(pv["kept"]["pinned"], 1, "고정한 같은 이름 옛 세션");
    let empty = pv["items"].as_array().unwrap().iter().find(|i| i["sid"] == "sess-empty-000001").unwrap();
    assert_eq!((empty["kind"].clone(), empty["last_at"].clone(), empty["name"].clone()), (json!("empty"), Value::Null, Value::Null));
    assert!(!pv.to_string().contains("secret-proj"));
    // 미리보기끼리 plan 을 바꿔 쓰면 conflict(아무것도 보관하지 않음)
    let wrong = run(&c, "session_tidy", json!({"plan": plain["plan"], "scope": "recommended"}), &mgr, &lim, t0).0;
    assert_eq!(wrong.unwrap_err().0, "conflict");
    assert_eq!(run(&c, "session_tidy", json!({"plan": pv["plan"]}), &mgr, &lim, t0).0.unwrap_err().0, "conflict");
    // 실행 — 같은 안전 조건 재검사 뒤 보관(빈 세션 수를 더 싣는다)
    let (r, changed) = run(&c, "session_tidy", json!({"plan": pv["plan"], "scope": "recommended"}), &mgr, &lim, t0);
    let done = r.unwrap();
    assert!(changed);
    assert_eq!((done["n"].as_u64(), done["skipped"].as_u64(), done["empty"].as_u64()), (Some(4), Some(0), Some(1)));
    assert_eq!(done["undo"]["n"], 4);
    for id in ["sess-alpha-old001", "sess-alpha-old002", "sess-empty-000001", "sess-noname-8days"] {
        assert_eq!(hidden(&c, id), 1, "{id}");
    }
    for id in ["sess-gamma-old001", "sess-noname-2days", "sess-delta-pin001", "sess-delta-new001", "sess-alpha-live01", "sess-eps-new0001", "sess-eps-old0001"] {
        assert_eq!(hidden(&c, id), 0, "{id}");
    }
    // 쓰기 간격(PC 전체 2초)은 같다 — 되돌리기가 곧바로 오면 busy, 지나면 그 묶음만 되돌린다
    assert_eq!(run(&c, "session_undo", json!({}), &mgr, &lim, t0 + Duration::from_millis(500)).0.unwrap_err().0, "busy");
    let (r, _) = run(&c, "session_undo", json!({}), &mgr, &lim, t0 + Duration::from_secs(3));
    assert_eq!(r.unwrap(), json!({"n": 4, "result": "ok"}));
    assert_eq!(hidden(&c, "sess-empty-000001"), 0);
}

#[test]
fn scope_recommended_keeps_the_permission_steps_and_limits() {
    let c = db();
    fixture2(&c);
    let t0 = Instant::now();
    for who in [caller("dev-view", false, false), caller("dev-reply", true, false)] {
        let lim = Mutex::new(Limit::default());
        for p in [json!({"dry": true, "scope": "recommended"}), json!({"plan": "0000000000000000", "scope": "recommended"})] {
            let (r, changed) = run(&c, "session_tidy", p, &who, &lim, t0);
            assert_eq!(r.unwrap_err().0, "rejected", "{}", who.pid);
            assert!(!changed);
        }
    }
    let mgr = caller("dev-mgr", true, true);
    let lim = Mutex::new(Limit::default());
    // 형식: 실행엔 plan 이 있어야 한다
    assert_eq!(run(&c, "session_tidy", json!({"scope": "recommended"}), &mgr, &lim, t0).0.unwrap_err().0, "bad_request");
    // 미리보기는 읽기(재전송 기억 없음) · 실행은 쓰기
    assert!(read_only("session_tidy", &json!({"dry": true, "scope": "recommended"})));
    assert!(!read_only("session_tidy", &json!({"plan": "0000000000000000", "scope": "recommended"})));
    // 멈춤이면 거절
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(run(&c, "session_tidy", json!({"dry": true, "scope": "recommended"}), &mgr, &lim, t0).0.unwrap_err().0, "rejected");
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    // 기기마다 10초에 12건 — scope 요청도 같은 셈
    let lim = Mutex::new(Limit::default());
    for i in 0..PER_WINDOW {
        assert!(run(&c, "session_tidy", json!({"dry": true, "scope": "recommended"}), &mgr, &lim, t0 + Duration::from_millis(i as u64)).0.is_ok(), "{i}");
    }
    assert_eq!(run(&c, "session_tidy", json!({"dry": true, "scope": "recommended"}), &mgr, &lim, t0 + Duration::from_millis(50)).0.unwrap_err().0, "busy");
    for id in ["sess-alpha-old001", "sess-empty-000001"] {
        assert_eq!(hidden(&c, id), 0);
    }
}

#[test]
fn a_resting_running_session_is_marked_keep_running_without_a_kind() {
    // 실행 중 쉬는 세션(데스크톱 `idle`)은 정리 후보가 아니다 — kind 는 null, keep 은 running
    let c = db();
    add(&c, "sess-iota-idle01", Some("iota"), now_ms() - 5 * DAY, None);
    let lim = Mutex::new(Limit::default());
    let who = caller("dev-view", false, false);
    let w = || world(&[("sess-iota-idle01", "idle")]);
    let (r, _) = call(&c, "session_list", &json!({"detail": true}), &who, &w, &lim, now_ms(), Instant::now());
    let out = r.unwrap();
    assert_eq!(out["groups"][0]["tidy"], json!({"kind": null, "keep": "running"}));
    assert_eq!(out["groups"][0]["live"][0]["tidy"], json!({"kind": null, "keep": "running"}));
}
