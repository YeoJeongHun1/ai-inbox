//! 폰의 세션 명령(`cmd_rpc` — RELAY §4-12) — digest 기준값 · 설정 기본값 · 검사 순서(설정 → 자격 → 세션 → 멈춤·막기 → 상태 → digest → 횟수) ·
//! 비우기는 따로 켜야 함 · 같은 세션 2분 · 하루 20회 · 진단 기록. 실제 요청 경로(Noise 통로 · hello caps · xid)는 `client::cmd_phone_tests`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::slash::{ExecOut, LiveInfo, Probe, RunErr};

const PID: &str = "00112233445566778899aabbccddeeff";
const NOW: i64 = 1_790_000_000_000;
static N: AtomicUsize = AtomicUsize::new(0);

fn sid() -> String {
    format!("c0c0c0c0-0000-4000-8000-{:012x}", N.fetch_add(1, Ordering::SeqCst) + 1)
}

fn folder() -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-cmdrpc-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mem(sid: &str) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c.execute("INSERT INTO session (id, project_dir, live_name) VALUES (?1, '/w/app', '압축 시험')", params![sid]).unwrap();
    c
}

/// 기기 관리 권한이 살아 있는 QR 기기
fn admin(c: &Connection, pid: &str) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, last_seen)
         VALUES (?1, '내 폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', '2026-10-11T00:00:00Z')",
        params![pid],
    )
    .unwrap();
}

/// 답만 보내는 기기(기기 관리 권한 없음)
fn reply_only(c: &Connection, pid: &str) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, last_seen)
         VALUES (?1, '보조 폰', 'cd', 1, 0, 0, 'phone', 1, 0, 't', '2026-10-11T00:00:00Z')",
        params![pid],
    )
    .unwrap();
}

struct Fake {
    probe: Probe,
    out: Mutex<Option<ExecOut>>,
    ran: AtomicUsize,
}

impl Fake {
    fn arc(probe: Probe) -> Arc<Fake> {
        Arc::new(Fake { probe, out: Mutex::new(Some(Ok((Some(0), Vec::new())))), ran: AtomicUsize::new(0) })
    }
}

impl Env for Fake {
    fn probe(&self, _: &Connection, _: &str) -> Probe {
        self.probe.clone()
    }
    fn stop_bg(&self, _: &str) -> bool {
        true
    }
    fn quiet(&self, _: &str) -> bool {
        true
    }
    fn exec(&self, _: &Path, _: &[String], _: Duration) -> ExecOut {
        self.ran.fetch_add(1, Ordering::SeqCst);
        self.out.lock().unwrap().take().unwrap_or(Err(RunErr::Spawn))
    }
}

fn ended(f: &Path, last: &str) -> Probe {
    Probe { exists: true, folder: Some(f.to_path_buf()), last: last.into(), name: "압축 시험".into(), ..Default::default() }
}

fn call_at(c: &Connection, m: &str, p: Value, env: Arc<Fake>, limit: &Mutex<Limit>, now: Instant) -> Result<Value, SchedRej> {
    call(c, m, &p, PID, limit, env, Path::new("/nonexistent/inbox.db"), NOW, now).0
}

fn code(r: &Result<Value, SchedRej>) -> (&'static str, Option<&'static str>) {
    match r {
        Err(SchedRej(c, _, rc)) => (c, *rc),
        Ok(_) => ("ok", None),
    }
}

fn wait_done(s: &str) {
    let until = Instant::now() + Duration::from_secs(10);
    while crate::slash::running(s) {
        assert!(Instant::now() < until, "끝나지 않음");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn digest_matches_the_spec_vectors() {
    // RELAY §4-12 의 기준값 — 폰 구현이 그대로 대조한다
    let s = "11111111-2222-4333-8444-555555555555";
    assert_eq!(digest(s, "compact", "42"), "05de38697790ef1203f0b5751bc6c8fb21c5e035d7afad89af9fc1aada5e866e");
    assert_eq!(digest(s, "clear", ""), "a4b448b3c17c3c31256d93f5e4c883e3e7701c50cc43c4268ae7c5ed4edff2a1");
    // 길이를 앞에 붙여 칸 경계가 섞이지 않는다
    assert_ne!(digest("a", "bc", ""), digest("ab", "c", ""));
}

#[test]
fn defaults_compact_on_clear_on_and_only_managers() {
    let s = sid();
    let c = mem(&s);
    assert!(phone_on(&c), "압축은 기본 켬");
    assert!(clear_on(&c), "비우기도 기본 켬(0.14.0 — 저장값 없을 때)");
    db::set_meta(&c, &format!("setting.{SETTING_CLEAR}"), "0").unwrap();
    assert!(!clear_on(&c), "사용자가 끈 값(0)은 기본으로 덮어쓰지 않는다");
    db::set_meta(&c, &format!("setting.{SETTING_CLEAR}"), "1").unwrap();
    assert_eq!(setting_ok(SETTING, 1), Some(true));
    assert_eq!(setting_ok(SETTING_CLEAR, 2), Some(false));
    assert_eq!(setting_ok("prompt_phone", 1), None);
    reply_only(&c, "aa");
    admin(&c, PID);
    assert!(!eligible(&c, "aa"), "기기 관리 권한이 없으면 안 된다");
    assert!(eligible(&c, PID));
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert!(!eligible(&c, PID), "PC 에서 끄면 안 된다");
}

#[test]
fn checks_run_in_the_documented_order() {
    let s = sid();
    let f = folder();
    let c = mem(&s);
    let lim = Mutex::new(Limit::default());
    let env = Fake::arc(ended(&f, "7"));
    let t0 = Instant::now();
    // 자격 없음
    reply_only(&c, PID);
    assert_eq!(code(&call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0)), ("rejected", Some("no_permission")));
    c.execute("DELETE FROM relay_device", []).unwrap();
    admin(&c, PID);
    // 설정 끔 → cmd_off(자격보다 먼저)
    db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert_eq!(code(&call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0)), ("rejected", Some("cmd_off")));
    db::set_meta(&c, &format!("setting.{SETTING}"), "1").unwrap();
    // 형식
    assert_eq!(code(&call_at(&c, LIST, json!({}), env.clone(), &lim, t0)), ("bad_request", None));
    assert_eq!(code(&call_at(&c, LIST, json!({"sid": "../x"}), env.clone(), &lim, t0)), ("bad_request", None));
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "model", "digest": digest(&s, "model", "7")}), env.clone(), &lim, t0)), ("bad_request", None));
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "compact"}), env.clone(), &lim, t0)), ("bad_request", None), "digest 없음");
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "/compact", "digest": "0".repeat(64)}), env.clone(), &lim, t0)), ("bad_request", None));
    let big = json!({"sid": s, "x": "가".repeat(P_MAX)});
    assert_eq!(code(&call_at(&c, LIST, big, env.clone(), &lim, t0)), ("bad_request", None));
    // 없는 세션
    let none = Fake::arc(Probe::default());
    assert_eq!(code(&call_at(&c, LIST, json!({"sid": sid()}), none, &lim, t0)), ("rejected", Some("not_found")));
    // 목록: 압축 가능 · 비우기는 사용자가 끈 설정(기본은 켬 — `defaults_compact_on_clear_on_and_only_managers`)
    db::set_meta(&c, &format!("setting.{SETTING_CLEAR}"), "0").unwrap();
    let l = call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0).unwrap();
    assert_eq!(l["cmds"][0], json!({"cmd": "compact", "ok": true}));
    assert_eq!(l["cmds"][1]["why"], "cmd_off");
    assert_eq!(l["last"], "7");
    assert_eq!(env.ran.load(Ordering::SeqCst), 0, "목록은 아무것도 돌리지 않는다");
    // 비우기 — 설정이 꺼져 있으면 digest 가 맞아도 거절
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "clear", "digest": digest(&s, "clear", "7")}), env.clone(), &lim, t0)), ("rejected", Some("cmd_off")));
    // 멈춤 · 세션 막기
    db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "7")}), env.clone(), &lim, t0)), ("rejected", Some("paused")));
    db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![s]).unwrap();
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "7")}), env.clone(), &lim, t0)), ("rejected", Some("session_blocked")));
    c.execute("DELETE FROM conoti_session", []).unwrap();
    // 터미널 세션
    let tui = Fake::arc(Probe { live: Some(LiveInfo { background: false, idle: true, ..Default::default() }), ..ended(&f, "7") });
    let r = call_at(&c, RUN, json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "7")}), tui.clone(), &lim, t0);
    assert_eq!(code(&r), ("rejected", Some("cmd_terminal")));
    assert!(matches!(&r, Err(SchedRej(_, msg, _)) if msg.contains("직접 입력")));
    assert_eq!(tui.ran.load(Ordering::SeqCst), 0);
    // 폰이 본 뒤 새 요청 → cmd_stale
    assert_eq!(code(&call_at(&c, RUN, json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "6")}), env.clone(), &lim, t0)), ("rejected", Some("cmd_stale")));
    assert_eq!(env.ran.load(Ordering::SeqCst), 0);
    // 통과 → 시작
    let (r, started) = call(&c, RUN, &json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "7")}), PID, &lim, env.clone(), Path::new("/nonexistent/inbox.db"), NOW, t0);
    assert!(started);
    assert_eq!(r.unwrap(), json!({"sid": s, "cmd": "compact", "state": "running"}));
    wait_done(&s);
    assert_eq!(env.ran.load(Ordering::SeqCst), 1);
    assert_eq!(today_count(&c, NOW), 1);
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn clear_needs_its_own_setting_and_cooldown_and_daily_cap_apply() {
    let s = sid();
    let f = folder();
    let c = mem(&s);
    admin(&c, PID);
    db::set_meta(&c, &format!("setting.{SETTING_CLEAR}"), "1").unwrap();
    let lim = Mutex::new(Limit::default());
    let env = Fake::arc(ended(&f, ""));
    let t0 = Instant::now();
    let l = call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0).unwrap();
    assert_eq!(l["cmds"][1], json!({"cmd": "clear", "ok": true}), "켜면 비우기도 된다");
    // 출력이 비어 비우기는 실패로 끝나지만 시작은 된다
    let r = call_at(&c, RUN, json!({"sid": s, "cmd": "clear", "digest": digest(&s, "clear", "")}), env.clone(), &lim, t0);
    assert!(r.is_ok(), "{:?}", code(&r));
    wait_done(&s);
    // 같은 세션 — 끝난 지 2분 안이면 다시 못 한다(목록에도 그 까닭)
    let now = chrono::Utc::now().timestamp_millis();
    let r = call(&c, RUN, &json!({"sid": s, "cmd": "compact", "digest": digest(&s, "compact", "")}), PID, &lim, env.clone(), Path::new("/x"), now, t0).0;
    assert_eq!(code(&r), ("rejected", Some("cmd_limit")));
    let l = call(&c, LIST, &json!({"sid": s}), PID, &lim, env.clone(), Path::new("/x"), now, t0).0.unwrap();
    assert_eq!(l["cmds"][0]["why"], "cmd_limit");
    assert_eq!(l["job"]["by"], "phone");
    assert_eq!(l["job"]["mine"], true);
    assert_eq!(l["job"]["phase"], "failed");
    // 하루 20회
    let other = sid();
    c.execute("INSERT INTO session (id, project_dir) VALUES (?1, '/w/b')", params![other]).unwrap();
    db::set_meta(&c, &day_key(NOW), &DAILY_MAX.to_string()).unwrap();
    let r = call_at(&c, RUN, json!({"sid": other, "cmd": "compact", "digest": digest(&other, "compact", "")}), Fake::arc(ended(&f, "")), &lim, t0);
    assert_eq!(code(&r), ("rejected", Some("cmd_limit")));
    assert!(matches!(&r, Err(SchedRej(_, msg, _)) if msg.contains("20회")));
    let _ = std::fs::remove_dir_all(&f);
}

#[test]
fn per_device_window_and_log_line_without_ids() {
    let s = sid();
    let f = folder();
    let c = mem(&s);
    admin(&c, PID);
    let lim = Mutex::new(Limit::default());
    let env = Fake::arc(ended(&f, "1"));
    let t0 = Instant::now();
    for _ in 0..PER_WINDOW {
        assert!(call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0).is_ok());
    }
    assert_eq!(code(&call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0)), ("busy", None));
    assert!(call_at(&c, LIST, json!({"sid": s}), env.clone(), &lim, t0 + WINDOW).is_ok(), "창이 지나면 다시");
    let line = log_line(RUN, &json!({"sid": s, "cmd": "clear", "digest": "f".repeat(64)}));
    assert_eq!(line, "cmd_run clear");
    assert_eq!(log_line(RUN, &json!({"cmd": "evil\nline"})), "cmd_run ?");
    assert_eq!(log_line(LIST, &json!({"sid": s})), "cmd_list");
    assert!(run_text("clear").contains("/clear") && run_text("compact").contains("/compact"));
    for r in REASON_CODES {
        assert!(crate::slash::Why::ALL.iter().any(|w| w.code() == r), "{r}");
    }
    let _ = std::fs::remove_dir_all(&f);
}
