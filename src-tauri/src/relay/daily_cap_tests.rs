//! 모델 호출 하루 상한(`setting.llm_daily_cap` · `setting.digest_daily_cap`)은 **이 PC 의 설정 화면에서만** 바꾼다.
//! 폰(중계·직접 통로)의 rpc 에는 이 설정을 쓰는 길이 없다 — 원격에서 구독 사용량을 늘리거나 한도를 풀지 못하게.
//!
//! 1. 실제 요청 경로(Runner)로: 가장 넓은 권한의 기기가 설정처럼 보이는 이름·인자를 보내도 모르는 요청이고,
//!    아는 요청에 상한 키·값을 실어도 상한은 그대로다(PC 가 정한 값도 되돌리거나 풀지 못한다)
//! 2. 소스 울타리: relay/ 아래 어느 실행 코드도 상한을 쓰는 함수·키를 부르지 않는다 — 폰 rpc 에 붙이려면 이 시험을 고쳐야 한다

use super::net_tests::{add_dev, hooks, open, rpc, runner_fixture, ACCT};
use super::device_guard_tests::runner;
use super::*;

type Caps = (Option<i64>, Option<i64>, Option<String>, Option<String>);

fn caps(c: &Connection) -> Caps {
    (
        crate::llm::daily_cap(c),
        crate::digest::daily_cap(c),
        db::get_meta(c, crate::llm::CAP_KEY),
        db::get_meta(c, crate::digest::CAP_KEY),
    )
}

/// 상한을 바꾸려는 듯한 인자들
fn payloads() -> Vec<Value> {
    vec![
        json!({"key": "llm_daily_cap", "value": "unlimited"}),
        json!({"key": "digest_daily_cap", "value": "unlimited"}),
        json!({"key": "daily_cap", "value": "5000"}),
        json!({"key": "setting.llm_daily_cap", "value": "0"}),
        json!({
            "llm_daily_cap": "unlimited",
            "digest_daily_cap": "unlimited",
            "daily_cap": 5000,
            "setting.llm_daily_cap": "unlimited",
            "setting.digest_daily_cap": "unlimited",
            "cap": "unlimited"
        }),
    ]
}

/// 설정처럼 보이는 rpc 이름 — 어느 것도 폰 rpc 에 없다
const SETTING_LIKE: &[&str] = &[
    "set_setting",
    "setting",
    "settings",
    "set",
    "config",
    "history_set",
    "digest_set",
    "digest_set_cap",
    "llm_set",
    "set_cap",
    "daily_cap",
    "cap",
    "llm_daily_cap",
    "digest_daily_cap",
    "tag_ai_set",
    "sched_set_setting",
];

/// 폰 rpc 가 아는 요청(연결을 닫는 hello·unpair 는 빼고) — 상한 키를 실어 보낸다
const KNOWN: &[&str] = &[
    "sessions",
    "chat",
    "turn",
    "read",
    "reply",
    "att",
    "att_get",
    "manage",
    "tidy",
    "sched_list",
    "sched_add",
    "sched_edit",
    "sched_cancel",
    "sched_act",
    "sched_warn_off",
    "tag_list",
    "tag_set",
    "devices",
    "device_set",
    "permit_refresh",
];

/// 통로 하나를 새로 열어(통로마다 10초 200건 상한) 설정처럼 보이는 요청과 아는 요청에 상한 키를 실어 모두 보낸다
fn try_all(r: &mut Runner, d: &super::net_tests::Dev, ch: i64) {
    let mut s = open(r, ch, d);
    assert_eq!(rpc(r, ch, &mut s, json!({"id": 1, "m": "hello", "p": {"acct": ACCT}}))["ok"], true);
    let mut n = 1;
    for &m in SETTING_LIKE {
        for p in payloads() {
            n += 1;
            let f = rpc(r, ch, &mut s, json!({"id": n, "m": m, "p": p}));
            assert_eq!((f["ok"].as_bool(), f["err"].as_str()), (Some(false), Some("unknown_method")), "{m}: {f}");
        }
    }
    for &m in KNOWN {
        for p in payloads() {
            n += 1;
            let f = rpc(r, ch, &mut s, json!({"id": n, "m": m, "p": p}));
            assert!(f["ok"].is_boolean(), "{m}: 응답이 와야 한다(통로가 살아 있다) — {f}");
        }
    }
    assert!(n < 200, "한 통로의 요청 수가 상한 안이어야 시험이 뜻대로 돈다: {n}");
}

#[test]
fn phone_rpc_cannot_change_daily_caps() {
    let (shared, c, mut id) = runner_fixture();
    let d = add_dev(&c, &mut id, true);
    // 가장 넓은 권한 — 답 · 기록 관리 · 예약 모두
    c.execute("UPDATE relay_device SET can_reply = 1, can_manage = 1, can_schedule = 1 WHERE pid = ?1", [d.hex()]).unwrap();
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    // 1) 기본값 — 폰이 무엇을 보내도 그대로
    let base: Caps = (Some(crate::llm::DAILY_CAP), Some(crate::digest::DAILY_CAP), None, None);
    assert_eq!(caps(&c), base);
    try_all(&mut r, &d, 1);
    assert_eq!(caps(&c), base, "폰 rpc 가 하루 상한을 바꿨다");
    // 2) PC 가 정한 값 — 폰이 되돌리거나 풀지 못한다
    crate::llm::store_cap(&c, crate::llm::CAP_KEY, "7").unwrap();
    crate::digest::set_cap(&c, "9").unwrap();
    let pc: Caps = (Some(7), Some(9), Some("7".into()), Some("9".into()));
    try_all(&mut r, &d, 2);
    assert_eq!(caps(&c), pc, "폰 rpc 가 PC 에서 정한 하루 상한을 바꿨다");
    // 3) PC 에서 제한 없음으로 둔 것도 폰이 다시 걸거나 바꾸지 않는다(설정은 PC 의 것)
    crate::llm::store_cap(&c, crate::llm::CAP_KEY, crate::llm::CAP_UNLIMITED).unwrap();
    try_all(&mut r, &d, 3);
    assert_eq!((caps(&c).0, caps(&c).1), (None, Some(9)));
}

/// 소스 울타리 — relay/ 아래의 실행 코드(시험 파일 빼고)는 하루 상한을 쓰는 함수·설정 키·숫자 설정 명령을 부르지 않는다.
/// 폰 rpc 에 상한 설정을 붙이면 여기서 깨진다 — 원격에서 구독 사용량을 늘리는 길이므로 붙이지 마라
#[test]
fn relay_sources_never_touch_daily_caps() {
    const NEEDLES: &[&str] = &[
        "store_cap",
        "set_cap",
        "CAP_KEY",
        "CAP_UNLIMITED",
        "llm_daily_cap",
        "digest_daily_cap",
        "history::set",
        "digest::set",
        "llm::set",
        "tags::ai_set",
        "set_setting",
        "check_setting",
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/relay");
    let mut stack = vec![root];
    let mut seen = Vec::new();
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            for w in NEEDLES {
                assert!(!src.contains(w), "relay/{name} 에 `{w}` — 폰 rpc 가 하루 상한을 바꿀 길이 생긴다");
            }
            seen.push(name);
        }
    }
    for must in ["client.rs", "rpc.rs", "mod.rs", "grants.rs"] {
        assert!(seen.iter().any(|n| n == must), "{must} 를 읽지 않았다: {seen:?}");
    }
}
