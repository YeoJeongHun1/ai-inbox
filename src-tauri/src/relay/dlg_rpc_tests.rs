//! 폰의 작업 위임 허용·거부 — digest 기준값 · 설정·자격 · 목록 모양(세션 ID·결과 없음 · 첨부 앞부분만) · 답의 검사 순서(쓰기는 PC 만) · 푸시 간격.
//! 실제 Codex·Claude·모델·네트워크는 부르지 않는다.

use super::*;
use crate::delegate_job::{set_flag_in, Attach, ON_CLAUDE, ON_CODEX};

const SID: &str = "sess-dlgp-000001";

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-dlgrpc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn admin(c: &Connection, pid: &str, ticket: Option<&str>) {
    c.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, kind, kind_confirmed, can_approve, created_at, ticket, last_seen)
         VALUES (?1, '폰', 'ab', 1, 1, 1, 'phone', 1, 1, 't', ?2, 't')",
        params![pid, ticket],
    )
    .unwrap();
}

fn pending(dir: &std::path::Path, id: &str, from: &str, scope: &str, t: i64) -> Job {
    let j = Job {
        v: 1,
        id: id.into(),
        from: from.into(),
        to: if from == "claude" { "codex" } else { "claude" }.into(),
        session_id: if from == "claude" { SID.into() } else { String::new() },
        session_name: "세션".into(),
        kind: "review".into(),
        scope: scope.into(),
        task: "검토해 줘".into(),
        files: if scope == "text" { vec![] } else { vec![Attach { path: "src/a.rs".into(), bytes: 3, sha256: "b".repeat(64), text: "가".repeat(FILE_HEAD + 10) }] },
        effort: "medium".into(),
        limit_min: 10,
        state: "pending".into(),
        created_ms: t,
        ..Job::default()
    };
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec(&j).unwrap()).unwrap();
    j
}

fn ok(_: Agent) -> Result<(), String> {
    Ok(())
}

#[test]
fn digest_matches_independent_vectors() {
    // 기준값은 파이썬 hashlib 로 따로 계산했다(규격 §4-10)
    let mut j = Job {
        id: "0123456789abcdef".into(),
        from: "claude".into(),
        to: "codex".into(),
        kind: "review".into(),
        scope: "files".into(),
        effort: "medium".into(),
        limit_min: 10,
        task: "검토해 줘\n둘째 줄".into(),
        context: "자료".into(),
        files: vec![Attach { path: "src/a.rs".into(), bytes: 1, sha256: "a".repeat(64), text: "무시됨".into() }],
        ..Job::default()
    };
    assert_eq!(digest(&j), "4ef5cf38156b411566903dd4f1c753f4a12cb30f0201b36891f828a64fcd1a66");
    let k = Job { from: "codex".into(), to: "claude".into(), kind: "plan".into(), scope: "text".into(), effort: "low".into(), limit_min: 3, task: "계획".into(), context: String::new(), files: vec![], ..j.clone() };
    assert_eq!(digest(&k), "bb47227552992a3d99568d5ccbe02b455b4b4832a8af3b5b6e1334b3c50db9ec");
    // 첨부 내용은 sha256 으로만 들어간다 — 내용이 바뀌면 sha 가 바뀌어야 다르다
    j.files[0].text = "다른 글".into();
    assert_eq!(digest(&j), "4ef5cf38156b411566903dd4f1c753f4a12cb30f0201b36891f828a64fcd1a66");
    // 줄바꿈이 든 칸끼리 경계를 옮겨도 같은 값이 되지 않는다(길이 접두)
    let a = Job { task: "a\nb".into(), context: String::new(), files: vec![], ..k.clone() };
    let b = Job { task: "a".into(), context: "b".into(), files: vec![], ..k.clone() };
    assert_ne!(digest(&a), digest(&b));
}

#[test]
fn settings_and_eligibility() {
    let c = mem();
    assert!(phone_on(&c), "기본 켬");
    assert_eq!(setting_ok(crate::delegate_job::PHONE_SETTING, 1), Some(true));
    assert_eq!(setting_ok(crate::delegate_job::PHONE_SETTING, 5), Some(false));
    assert_eq!(setting_ok("image_phone", 1), None);
    admin(&c, "a1", None);
    assert!(eligible(&c, "a1"));
    c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('r1', '폰', 'ab', 1, 't')", []).unwrap();
    assert!(!eligible(&c, "r1"), "답 보내기만 있는 기기는 안 된다");
    db::set_meta(&c, &format!("setting.{}", crate::delegate_job::PHONE_SETTING), "0").unwrap();
    assert!(!eligible(&c, "a1"));
}

#[test]
fn list_shows_what_is_sent_without_ids_or_results() {
    let dir = tmp("list");
    set_flag_in(&dir, ON_CLAUDE, true).unwrap();
    let t = now();
    pending(&dir, "0000000000000001", "claude", "files", t);
    pending(&dir, "0000000000000002", "codex", "write", t);
    let v = list_with(&dir, "pidx", t, None);
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let a = &items[0];
    assert_eq!((a["from"].as_str(), a["to"].as_str(), a["scope"].as_str(), a["pc_only"].as_bool()), (Some("claude"), Some("codex"), Some("files"), Some(false)));
    assert_eq!(a["task"], "검토해 줘");
    assert_eq!(a["files"][0]["path"], "src/a.rs");
    assert_eq!(a["files"][0]["head"].as_str().unwrap().chars().count(), FILE_HEAD + 1, "앞 2,000자(+ 줄임표)만");
    assert!(a.get("session_id").is_none() && !v.to_string().contains(SID), "세션 ID 없음");
    assert!(a["privacy"].as_str().unwrap().contains("OpenAI"));
    assert_eq!(a["digest"].as_str().unwrap().len(), 64);
    let b = &items[1];
    assert_eq!(b["pc_only"], true);
    assert_eq!(b["gate"]["code"], "off", "Codex → Claude 가 꺼져 있다");
    assert!(v.get("auto_allow").is_none(), "항상 허용이 없으면 칸이 없다");
    assert_eq!(v["enabled"], json!({"claude": true, "codex": false}));
}

#[test]
fn decide_checks_digest_pc_only_pause_block_and_gate_but_deny_always_works() {
    let dir = tmp("decide");
    set_flag_in(&dir, ON_CLAUDE, true).unwrap();
    set_flag_in(&dir, ON_CODEX, true).unwrap();
    let c = mem();
    let t = now();
    let a = pending(&dir, "0000000000000101", "claude", "text", t);
    let w = pending(&dir, "0000000000000102", "codex", "write", t);
    let x = pending(&dir, "0000000000000103", "codex", "text", t);
    let call = |p: Value, g: &dyn Fn(Agent) -> Result<(), String>| decide(&c, &dir, &p, "pid1", t, g);
    assert_eq!(call(json!({"id": a.id, "allow": true}), &ok).unwrap_err().0, "bad_request", "허용에는 digest 가 있어야");
    assert_eq!(call(json!({"id": a.id, "allow": true, "digest": "0".repeat(64)}), &ok).unwrap_err().2, Some("dlg_digest"));
    assert_eq!(call(json!({"id": w.id, "allow": true, "digest": digest(&w)}), &ok).unwrap_err().2, Some("dlg_pc_only"), "쓰기 범위는 폰에서 허용 못 함");
    crate::db::set_meta(&c, "conoti.paused", "1").unwrap();
    assert_eq!(call(json!({"id": a.id, "allow": true, "digest": digest(&a)}), &ok).unwrap_err().2, Some("paused"));
    crate::db::set_meta(&c, "conoti.paused", "0").unwrap();
    c.execute("INSERT INTO conoti_session (session_id, mode) VALUES (?1, 1)", params![SID]).unwrap();
    assert_eq!(call(json!({"id": a.id, "allow": true, "digest": digest(&a)}), &ok).unwrap_err().2, Some("session_blocked"));
    assert_eq!(call(json!({"id": x.id, "allow": true, "digest": digest(&x)}), &|_| Err("Claude 구독 아님".into())).unwrap_err().2, Some("dlg_gate"));
    // Codex 요청은 세션 막기와 무관(세션이 없다) · 통과하면 허용
    assert_eq!(call(json!({"id": x.id, "allow": true, "digest": digest(&x)}), &ok).unwrap()["state"], "approved");
    assert_eq!(call(json!({"id": x.id, "allow": false}), &ok).unwrap_err().2, Some("dlg_closed"));
    // 거부는 늘 된다(쓰기 · 막힌 세션 포함)
    assert_eq!(call(json!({"id": w.id, "allow": false}), &ok).unwrap()["state"], "denied");
    assert_eq!(call(json!({"id": a.id, "allow": false}), &ok).unwrap()["state"], "denied");
    assert_eq!(call(json!({"id": "0000000000000999", "allow": false}), &ok).unwrap_err().2, Some("not_found"));
    let j = crate::delegate_job::read_job(&dir, &w.id).unwrap();
    assert_eq!((j.decided_by.as_deref(), j.decided_dev.as_deref()), (Some("phone"), Some("pid1")));
}

#[test]
fn call_gates_setting_permission_size_and_rate() {
    let dir = tmp("call");
    let c = mem();
    let lim = Mutex::new(Limit::default());
    let t = Instant::now();
    let run = |m: &str, p: Value, pid: &str| call(&c, m, &p, pid, &lim, &dir, now(), t, &ok).0;
    assert_eq!(run(LIST, json!({}), "nobody").unwrap_err().2, Some("no_permission"));
    admin(&c, "a1", None);
    assert!(run(LIST, json!({}), "a1").is_ok());
    assert_eq!(run(LIST, json!({"pad": "x".repeat(P_MAX)}), "a1").unwrap_err().0, "bad_request");
    db::set_meta(&c, &format!("setting.{}", crate::delegate_job::PHONE_SETTING), "0").unwrap();
    assert_eq!(run(LIST, json!({}), "a1").unwrap_err().2, Some("dlg_off"));
    db::set_meta(&c, &format!("setting.{}", crate::delegate_job::PHONE_SETTING), "1").unwrap();
    let mut busy = false;
    for _ in 0..PER_WINDOW + 1 {
        if run(LIST, json!({}), "a1").is_err_and(|e| e.0 == "busy") {
            busy = true;
        }
    }
    assert!(busy, "기기마다 10초 20건");
    assert_eq!(log_line(DECIDE, &json!({"allow": true, "id": "secret"})), "dlg_decide allow");
}

#[test]
fn push_targets_only_announced_admin_devices_and_gate_spacing() {
    let c = mem();
    admin(&c, "a1", Some("t1"));
    admin(&c, "a2", Some("t2"));
    let none = HashSet::new();
    assert!(push_targets(&c, &none).is_empty(), "dlgreq1 을 알린 기기가 없으면 아무에게도");
    note_caps(&c, "a1", true);
    let got = push_targets(&c, &none);
    if super::super::push_enabled(&c) {
        assert_eq!(got, vec!["t1".to_string()]);
        assert!(push_targets(&c, &HashSet::from(["a1".to_string()])).is_empty(), "연결돼 있으면 보내지 않는다");
    }
    let mut g = PushGate::default();
    let t0 = Instant::now();
    assert!(g.ready(t0));
    assert_eq!(g.take(&[PUSH_REMIND, PUSH_NEW], t0, "d"), Some(PUSH_NEW));
    assert!(!g.ready(t0 + Duration::from_secs(5)));
    for _ in 1..PUSH_DAILY {
        g.take(&[PUSH_REMIND], t0, "d");
    }
    assert_eq!(g.take(&[PUSH_NEW], t0, "d"), None, "하루 상한");
    assert_eq!(g.take(&[PUSH_NEW], t0, "e"), Some(PUSH_NEW), "날이 바뀌면 다시");
}
