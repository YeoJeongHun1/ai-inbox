//! 계정 파일·끊기·jti 잊기 — 독립 리뷰 지적의 회귀 시험(번호 = 지적 번호). 실제 파일 I/O·가짜 코노티 서버·실제 Ed25519 허가증으로(빌드 기능 `p2p` 켬·끔 모두).
//!
//! 1. account.json 을 **읽지 못함**(권한·일시 I/O — 파일 없음이 아닌 읽기 오류)은 손상이 아니다 — 메모리 값·meta·검증기를 지키고 다시 읽는다
//! 2. 메모리에 계정이 없고 디스크에만 있어도 [연결 끊기]는 디스크 값으로 서버에 해제를 알린다(못 알리면 `UNLINKED_SERVER_FAIL`)
//! 3. 다른 인스턴스가 끊거나 바꾼 계정을 받아들일 때 지난 오류(`ALREADY_LINKED`)를 남기지 않는다(화면 모순)
//! 4. jti 잊기 기한 — 받은 시각의 소수부·오프셋 재보정 여유. 벽시계 점프 + 재보정에도 같은 허가증이 다시 통과하지 않는다
//! 5. 빌드 환경 변수에 `test` 로 시작하는 kid 를 넣으면 빌드 실패(const 단언이 쓰는 `env_clean`)
//! 6. 잠금 파일: 다른 인스턴스가 쥠(WouldBlock)만 `LOCKED` — 열기 실패는 `LOCK_FAIL`, 잠금 미지원은 잠금 없이 진행
//! 7. 허용 창의 계정 일치 — 기기가 알린 계정이 이 PC 계정과 다르면 거짓(경고가 뜬다)

use std::sync::atomic::AtomicBool;

use super::account_tests::{tmpdir, Fake};
use super::net_tests::{bind_env, hooks, runner_fixture, ACCT};
use super::device_guard_tests::{pair_hello, runner};
use super::*;
use crate::relay::account::{self, Loaded};
use crate::relay::approve::Purpose;
use crate::relay::clock::{Clock, FakeClock};
use crate::relay::permit::{self, b64url, epk_of, Check, KeyRing, PermitCtx, Reject, TestSigner, Verifier};
use crate::relay::{crypto, remote_text};

const OTHER_ACCT: &str = "fedcba9876543210";

/// 계정 연결 시험용 PC(데이터 폴더 · DB · 시험 신원) — 끝나면 폴더를 지운다
struct Pc7 {
    dir: PathBuf,
    db_path: PathBuf,
    conn: Connection,
    shared: Arc<Shared>,
}

impl Drop for Pc7 {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn pc7(tag: &str) -> Pc7 {
    let dir = tmpdir(tag);
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    Pc7 { dir, db_path, conn, shared }
}

/// 같은 데이터 폴더를 쓰는 두 번째 인스턴스의 `Shared`(같은 신원)
fn second_shared(b: &Pc7) -> Arc<Shared> {
    let s = Shared::new();
    s.set_identity_for_test(b.shared.identity().unwrap());
    s
}

fn token_calls(fake: &Fake) -> usize {
    fake.st.lock().unwrap().log.iter().filter(|l| *l == "POST /v1/remote/env-token").count()
}

fn env_meta(conn: &Connection) -> Option<String> {
    db::get_meta(conn, "remote.env_id")
}

/// account.json 을 "있는데 읽지 못하는" 상태로 — 같은 이름의 폴더(권한·일시 I/O 와 같은 갈래: 파일 없음이 아닌 읽기 오류). 본 내용을 돌려준다
fn make_unreadable(dir: &std::path::Path) -> Vec<u8> {
    let p = dir.join(account::ACCOUNT_FILE);
    let raw = std::fs::read(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    raw
}

fn make_readable(dir: &std::path::Path, raw: &[u8]) {
    let p = dir.join(account::ACCOUNT_FILE);
    std::fs::remove_dir(&p).unwrap();
    std::fs::write(&p, raw).unwrap();
}

// ── 1. 읽지 못함 ≠ 손상 ─────────────────────────────────────────────────────────

/// 탐침: 연결된 PC 가 토큰을 받으려다 account.json 을 **읽지 못하면**(파일은 있다) 손상으로 확정해 메모리 값·meta 를 지우고
/// 단계가 broken 에 갇혔다(계정 기기 전부 끊김). 이제: 메모리 값·meta 를 지키고, 옛 메모리 값으로 회전하지도 않으며(재사용 감지 방지),
/// 다시 읽히면 그대로 이어 간다
#[test]
fn unreadable_account_file_keeps_memory_and_meta_then_recovers() {
    let fake = Fake::start();
    let b = pc7("t7-unread");
    let a = fake.account(&b.dir);
    b.shared.set_account(a.clone());
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = a.file().unwrap().env_id;
    assert_eq!(env_meta(&b.conn).as_deref(), Some(env.as_str()));
    let raw = make_unreadable(&b.dir);
    let calls = token_calls(&fake);
    a.clear_token_for_test();
    let e = a.env_token(&b.shared, &b.conn).unwrap_err();
    let st = a.status(&b.conn);
    assert_ne!(st.phase, "broken", "읽기 오류를 손상으로 확정하지 않는다");
    assert_eq!(a.file().map(|f| f.env_id), Some(env.clone()), "메모리 값을 지킨다");
    assert_eq!(env_meta(&b.conn).as_deref(), Some(env.as_str()), "meta 를 지우지 않는다(계정 기기가 끊기지 않게)");
    assert_eq!(grants::bound_acct(&b.conn).as_deref(), Some(ACCT));
    assert_eq!(token_calls(&fake), calls, "디스크를 못 읽으면 메모리의 옛 값으로 회전하지 않는다");
    assert_eq!((e.code.as_str(), st.phase.as_str()), ("FILE_READ", "unreadable"));
    // 다시 읽히면 이어 간다(같은 계정·회전)
    make_readable(&b.dir, &raw);
    a.clear_token_for_test();
    assert!(a.env_token(&b.shared, &b.conn).is_ok());
    assert_eq!(a.status(&b.conn).phase, "linked");
    assert_eq!(token_calls(&fake), calls + 1);
}

/// 탐침: 앱을 켤 때 account.json 을 읽지 못하면 broken 으로 시작하고 meta 를 지웠다. 이제: 단계 `unreadable`·meta 유지·새 등록 거절
/// (연결돼 있지 않다고 확신할 수 없다 — 파일을 덮지 않는다), 다시 읽히면 틱이 그 값을 들여 다시 붙기를 청한다
#[test]
fn unreadable_at_startup_keeps_meta_refuses_enroll_and_rereads() {
    let fake = Fake::start();
    let b = pc7("t7-unread-start");
    let first = fake.account(&b.dir);
    first.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = first.file().unwrap().env_id;
    let raw = make_unreadable(&b.dir);
    // 앱을 다시 켬 — 읽지 못한 채로
    let shared = second_shared(&b);
    let a = fake.account(&b.dir);
    shared.set_account(a.clone());
    a.install(&shared, &b.conn);
    assert_eq!(a.status(&b.conn).phase, "unreadable");
    assert_eq!(env_meta(&b.conn).as_deref(), Some(env.as_str()), "meta 를 지우지 않는다");
    assert!(a.is_linked(), "연결돼 있지 않다고 확신할 수 없다 — 폰 경유 새 등록도 받지 않는다");
    let enrolls = fake.st.lock().unwrap().log.iter().filter(|l| l.contains("/envs/challenge")).count();
    let e = a.enroll(&shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap_err();
    assert_eq!(e, remote_text::enroll_error("FILE_READ", None, None));
    let opened = AtomicBool::new(false);
    let e = a
        .link_with_browser(&shared, &b.db_path, &|_: &str| {
            opened.store(true, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
    assert_eq!((e, opened.load(Ordering::SeqCst)), (remote_text::enroll_error("FILE_READ", None, None), false), "브라우저를 열지 않는다");
    assert_eq!(a.status(&b.conn).last_error.map(|x| x.code), Some("FILE_READ".to_string()));
    assert_eq!(fake.st.lock().unwrap().log.iter().filter(|l| l.contains("/envs/challenge")).count(), enrolls, "서버에 등록을 시도하지 않는다");
    // 다시 읽히면 그 값으로 — 틱이 다시 읽고 다시 붙기(env 묶음)를 청한다
    make_readable(&b.dir, &raw);
    assert!(a.rebind_due(2), "계정이 돌아오면 다시 붙어 env 로 묶는다");
    a.install(&shared, &b.conn);
    let st = a.status(&b.conn);
    assert_eq!((st.phase.as_str(), st.last_error.is_none()), ("linked", true), "읽지 못하던 때의 FILE_READ 는 지운다");
    assert_eq!(a.file().map(|f| f.env_id), Some(env));
    assert!(!a.rebind_due(2), "한 번 들였으면 다시 읽지 않는다");
}

/// 실제 I/O 오류의 갈래: 본 파일을 읽지 못함 → `Unreadable`(형식 오류만 `Broken`). 본 파일이 없고 임시 파일을 읽지 못하면(끝까지 쓴 첫 등록일 수 있다)
/// 지우지 않고 `Unreadable` — 다시 읽을 수 있게 되면 그것을 본 파일로 삼는다
#[test]
fn load_file_separates_read_errors_from_corruption() {
    let d = tmpdir("t7-load");
    let f = account::AccountFile {
        v: 1,
        server: crate::relay::TEST_ENV.into(),
        env_id: ENV_ID.into(),
        acct: ACCT.into(),
        cred: format!("ec1.{}", b64url(&[5u8; 32])),
        cred_expires_at: None,
        linked_at: "2026-10-02T00:00:00.000Z".into(),
    };
    account::save_file(&d, &f).unwrap();
    let raw = make_unreadable(&d);
    assert_eq!(account::load_file(&d), Loaded::Unreadable);
    make_readable(&d, b"not json");
    assert_eq!(account::load_file(&d), Loaded::Broken, "형식 오류는 손상으로 확정");
    std::fs::remove_file(d.join(account::ACCOUNT_FILE)).unwrap();
    // 첫 등록을 저장하다 rename 직전에 꺼짐 + 그 임시 파일을 지금은 못 읽음
    let tmp = d.join("account.json.tmp7-aa");
    std::fs::create_dir(&tmp).unwrap();
    assert_eq!(account::load_file(&d), Loaded::Unreadable);
    assert!(tmp.exists(), "읽지 못한 임시 파일은 지우지 않는다");
    std::fs::remove_dir(&tmp).unwrap();
    std::fs::write(&tmp, &raw).unwrap();
    assert_eq!(account::load_file(&d), Loaded::Ok(f));
    let _ = std::fs::remove_dir_all(&d);
}

/// 잠금의 갈래(`acquire_with` — `try_lock` 을 바꿔 끼움): WouldBlock 이 계속되면 `LOCKED` · 파일 시스템이 잠금을 지원하지 않으면 잠금 없이 진행 ·
/// 그 밖의 잠금 오류는 `LOCK_FAIL`
#[test]
fn lock_errors_split_into_locked_unsupported_and_fail() {
    use std::fs::TryLockError;
    let d = tmpdir("t7-lock-kinds");
    let path = d.join(account::LOCK_FILE);
    let code = |r: Result<account::CredFileLock, account::ApiErr>| r.err().map(|e| e.code);
    assert_eq!(code(account::CredFileLock::acquire_with(&path, Duration::from_millis(60), |_| Err(TryLockError::WouldBlock))), Some("LOCKED".to_string()));
    let unsupported = || std::io::Error::new(std::io::ErrorKind::Unsupported, "flock");
    assert_eq!(code(account::CredFileLock::acquire_with(&path, Duration::ZERO, |_| Err(TryLockError::Error(unsupported())))), None, "미지원 — 잠금 없이 진행");
    #[cfg(unix)]
    for errno in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOLCK] {
        let r = account::CredFileLock::acquire_with(&path, Duration::ZERO, |_| Err(TryLockError::Error(std::io::Error::from_raw_os_error(errno))));
        assert_eq!(code(r), None, "errno {errno}");
    }
    let other = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "x");
    assert_eq!(code(account::CredFileLock::acquire_with(&path, Duration::from_secs(5), |_| Err(TryLockError::Error(other())))), Some("LOCK_FAIL".to_string()), "기다리지 않고 곧바로");
    // WouldBlock 뒤 풀리면 잡는다
    let mut n = 0;
    assert_eq!(
        code(account::CredFileLock::acquire_with(&path, Duration::from_secs(5), |_| {
            n += 1;
            if n < 3 {
                Err(TryLockError::WouldBlock)
            } else {
                Ok(())
            }
        })),
        None
    );
    let _ = std::fs::remove_dir_all(&d);
}

// ── 2. 디스크에만 있는 계정 끊기 ─────────────────────────────────────────────────

/// 탐침: 메모리에 계정이 없고 디스크에만 있으면(다른 인스턴스가 연결) [연결 끊기]가 서버에 알리지 않고 파일만 지운 뒤
/// UNLINKED_OK 라고 했다(서버엔 환경이 남는다). 이제 디스크 값으로 해제를 알린다. 이 PC 의 [연결]은 ALREADY_LINKED 로 거절되고
/// 화면은 [연결 끊기]를 보인다(막다른 길이 아니다)
#[test]
fn unlink_tells_server_when_only_disk_has_the_account() {
    let fake = Fake::start();
    let b = pc7("t7-unlink-disk");
    let mine = fake.account(&b.dir);
    b.shared.set_account(mine.clone());
    mine.install(&b.shared, &b.conn);
    assert_eq!(mine.status(&b.conn).phase, "none");
    // 다른 인스턴스(같은 데이터 폴더)가 연결
    let other = fake.account(&b.dir);
    other.enroll(&second_shared(&b), &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = other.file().unwrap().env_id;
    let opened = AtomicBool::new(false);
    let e = mine
        .link_with_browser(&b.shared, &b.db_path, &|_: &str| {
            opened.store(true, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
    assert_eq!((e.as_str(), opened.load(Ordering::SeqCst)), (remote_text::ALREADY_LINKED, false));
    // [연결 끊기] — 디스크 값으로 서버에 알린다
    let msg = mine.unlink(&b.shared, &b.conn);
    assert!(fake.st.lock().unwrap().log.iter().any(|l| *l == format!("POST /v1/remote/envs/{env}/unlink")), "서버에 해제를 알린다");
    assert_eq!(fake.st.lock().unwrap().envs[&env].1, "removed");
    assert_eq!(msg, remote_text::UNLINKED_OK);
    assert_eq!(account::load_file(&b.dir), Loaded::None);
    let st = mine.status(&b.conn);
    assert_eq!((st.phase.as_str(), st.last_error.is_none()), ("none", true), "끊은 뒤 지난 ALREADY_LINKED 가 남지 않는다");
}

/// 손상된(형식이 틀린) 파일만 있으면 알릴 값이 없다 — 지우되 "서버에 알리지 못했다"고 말한다(서버에 환경이 남았을 수 있다)
#[test]
fn unlink_with_only_a_broken_file_says_server_was_not_told() {
    let fake = Fake::start();
    let b = pc7("t7-unlink-broken");
    std::fs::write(b.dir.join(account::ACCOUNT_FILE), b"{\"v\":1,").unwrap();
    let a = fake.account(&b.dir);
    a.install(&b.shared, &b.conn);
    assert_eq!(a.status(&b.conn).phase, "broken", "형식 오류는 손상으로 확정");
    assert_eq!(a.unlink(&b.shared, &b.conn), remote_text::UNLINKED_SERVER_FAIL);
    assert!(!b.dir.join(account::ACCOUNT_FILE).exists());
    assert_eq!(a.status(&b.conn).phase, "none");
}

// ── 3. 다른 인스턴스의 끊기를 받아들일 때 지난 오류 ─────────────────────────────────────

/// 탐침: 이 인스턴스의 [연결]이 ALREADY_LINKED 를 남긴 뒤 다른 인스턴스가 끊으면, 디스크를 따를 때 단계는 none 인데
/// 지난 ALREADY_LINKED 가 남아 화면이 "연결 안 됨 + 이미 연결됨"으로 어긋났다
#[test]
fn adopting_another_instances_unlink_drops_the_stale_already_linked() {
    let fake = Fake::start();
    let b = pc7("t7-stale");
    let a = fake.account(&b.dir);
    b.shared.set_account(a.clone());
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let _ = a.link_with_browser(&b.shared, &b.db_path, &|_: &str| Ok(()));
    assert_eq!(a.status(&b.conn).last_error.map(|e| e.code), Some("ALREADY_LINKED".to_string()));
    let other = fake.account(&b.dir);
    assert_eq!(other.unlink(&second_shared(&b), &b.conn), remote_text::UNLINKED_OK);
    a.clear_token_for_test();
    assert_eq!(a.env_token(&b.shared, &b.conn).unwrap_err().code, "RELOAD");
    let st = a.status(&b.conn);
    assert_eq!(st.phase, "none");
    assert!(st.last_error.is_none(), "끊긴 연결의 지난 오류를 남기지 않는다: {:?}", st.last_error.map(|e| e.code));
}

// ── 4. jti 잊기 경계 ───────────────────────────────────────────────────────────

const IAT: i64 = 1_800_000_000;
const ENV_ID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D";
const CID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4E";

fn signed_connect(s: &TestSigner, jti: u8) -> String {
    let p = json!({"v": 1, "kid": s.kid, "jti": b64url(&[jti; 16]), "iat": IAT, "exp": IAT + 60, "acct": ACCT, "env": ENV_ID,
                   "epk": b64url(&epk_of(&[0x11; 32])), "cid": CID, "cpk": b64url(&[0x22; 32]), "pur": "connect", "cap": "reply", "p2p": 1});
    s.sign_bytes(p.to_string().as_bytes())
}

fn connect(v: &Verifier, raw: &str) -> Result<permit::Permit, Reject> {
    v.verify(raw, &Check { purpose: Purpose::Connect, remote_static: &[0x22; 32], device_cid: Some(CID), device_permit_acct: None })
}

/// 탐침: jti 를 잊는 잠자기 포함 단조 시계 기한이 "exp + 여유"와 정확히 같았다 — 받은 시각의 소수부(초 단위 내림)를 버려
/// 최대 1초 일찍 잊었고, 벽시계가 앞으로 튄 뒤 오프셋을 다시 맞추면(정수 초) 창 끝 직전에 같은 허가증이 다시 통과했다.
/// 받은 시각의 소수부 0·500·999ms × 재보정 반올림 0·1초 모두, 창이 닫힐 때까지 1ms 씩 다시 보내도 한 번도 통과하지 않는다
#[test]
fn jti_never_passes_again_after_wall_jump_and_offset_recalibration() {
    let s = TestSigner::labeled("t1", "t7-jti-edge");
    let mut n = 0u8;
    for frac in [0i64, 500, 999] {
        for round in [0i64, 1] {
            n += 1;
            let c = FakeClock::new((IAT + 10) * 1000 + frac);
            let ctx = PermitCtx { env_id: ENV_ID.into(), env_pub: [0x11; 32], acct: ACCT.into() };
            let v = Verifier::new(KeyRing::new(vec![(s.kid.clone(), s.public())]), ctx).with_clock_source(c.clone());
            v.set_offset(Some(0));
            let p = signed_connect(&s, n);
            assert!(connect(&v, &p).is_ok());
            assert_eq!(connect(&v, &p), Err(Reject::Replay));
            // 벽시계가 한 시간 앞으로 튀고, 다음 ready 가 오프셋을 다시 맞춘다(정수 초 — 내림 차이로 1초 작을 수 있다)
            c.jump_wall(3_600_000);
            v.set_offset(Some(-3600 - round));
            // 실제 시각(= 튀기 전 PC 벽시계, 서버 시각과 같다)으로 창 끝(exp + 30초 = IAT+90) 앞뒤는 1ms 씩
            let real = |c: &FakeClock| c.wall_ms() - 3_600_000;
            let mut again = Vec::new();
            while real(&c) < (IAT + 96) * 1000 {
                if connect(&v, &p).is_ok() {
                    again.push(real(&c) - (IAT + 90) * 1000);
                }
                let t = real(&c);
                c.run(if ((IAT + 90) * 1000..(IAT + 92) * 1000).contains(&t) { 1 } else { 250 });
            }
            assert!(again.is_empty(), "소수부 {frac}ms · 반올림 {round}초: 창 끝 기준 {:?}ms 에 다시 통과({}번)", &again[..again.len().min(3)], again.len());
            assert_eq!(connect(&v, &p), Err(Reject::Expired));
        }
    }
}

// ── 5. 빌드 환경 변수의 test kid ────────────────────────────────────────────────

/// 탐침: REMOTE.md §2-5 는 "test 로 시작하는 kid 를 빌드 환경 변수에 넣으면 빌드 실패"라는데 `env_clean` 은 시험 공개키만 걸렀다.
/// 이제 항목마다(앞 공백 무시 · 대소문자 무시) kid 를 본다 — `KeyRing::parse_list` 가 읽을 kid 와 같은 기준
#[test]
fn build_env_keys_with_a_test_kid_fail_the_build_guard() {
    let k = b64url(&[7u8; 32]);
    for bad in [format!("test-1:{k}"), format!("p1:{k},test-2:{k}"), format!("p1:{k}, test-2:{k}"), format!("\u{3000}test:{k}"), format!("TEST-9:{k}"), format!("p1:{k},\tTest:{k}")] {
        assert!(!permit::env_clean(Some(&bad)), "{bad:?}");
        assert!(KeyRing::parse_list(&bad).iter().any(|(kid, _)| kid.to_ascii_lowercase().starts_with("test")), "시험 자체 확인 — KeyRing 이 test kid 를 읽는 값: {bad:?}");
    }
    for good in [format!("p1:{k}"), format!("p1:{k},p2:{k}"), format!("prod-test:{k}"), format!("k2026a:{k}, k2026b:{k}")] {
        assert!(permit::env_clean(Some(&good)), "{good:?}");
        assert!(KeyRing::parse_list(&good).iter().all(|(kid, _)| !kid.to_ascii_lowercase().starts_with("test")));
    }
    assert!(!permit::slots_clean(&[Some(("Test-1", "AAAA")), None]), "고정 자리도 대소문자 무시");
}

// ── 6. 잠금 파일 오류 구분 ─────────────────────────────────────────────────────────

/// 탐침: 잠금 파일을 열지 못해도(권한·디스크) "다른 Conoti AI 가 쓰는 중"(LOCKED)이라고 했다. 이제 LOCK_FAIL(다른 문구) —
/// 서버에 묻지 않고 연결도 지우지 않는다
#[test]
fn lock_file_open_failure_is_not_reported_as_another_instance() {
    let fake = Fake::start();
    let b = pc7("t7-lock");
    let a = fake.account(&b.dir);
    a.enroll(&b.shared, &b.db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    // 잠금 파일 자리에 폴더 — 열기 실패(권한·디스크와 같은 갈래)
    let lock = b.dir.join(account::LOCK_FILE);
    let _ = std::fs::remove_file(&lock);
    std::fs::create_dir(&lock).unwrap();
    assert_eq!(account::CredFileLock::acquire(&b.dir, Duration::from_millis(50)).err().map(|e| e.code), Some("LOCK_FAIL".to_string()));
    *a.test_lock_wait.lock().unwrap() = Some(Duration::from_millis(100));
    let before = token_calls(&fake);
    a.clear_token_for_test();
    assert_eq!(a.env_token(&b.shared, &b.conn).unwrap_err().code, "LOCK_FAIL");
    assert_eq!(token_calls(&fake), before, "서버에 묻지 않는다");
    assert!(a.is_linked(), "잠금 오류로 연결을 지우지 않는다");
    let (fail, locked) = (remote_text::enroll_error("LOCK_FAIL", None, None), remote_text::enroll_error("LOCKED", None, None));
    assert!(fail != locked && !fail.contains("다른 Conoti AI") && !fail.contains("다른 AI Inbox") && !fail.contains("LOCK_FAIL"), "{fail}");
}

// ── 7. 허용 창의 계정 일치 ───────────────────────────────────────────────────────

/// 탐침: 허용 창 사정의 `account_match` 가 허가증이 통과했을 때의 참 말고는 늘 None 이라 "기기가 알린 계정이 다릅니다" 경고가
/// 뜰 수 없었다. 이제 계정에 연결된 PC 에서 기기가 알린 계정(hello.acct)을 이 PC 계정과 대조한다(모르면 None)
#[test]
fn pair_window_flags_a_device_announcing_another_account() {
    let (shared, c, id) = runner_fixture();
    shared.set_identity_for_test(id.clone());
    let h = hooks();
    let mut r = runner(&shared, &c, &h, &id);
    let mut ch = 40;
    let mut window = |r: &mut Runner, acct: Option<&str>| {
        ch += 1;
        let p = match acct {
            Some(a) => json!({"name": "새 폰", "acct": a}),
            None => json!({"name": "새 폰"}),
        };
        assert!(pair_hello(r, &shared, &id, ch, &json!({"id": 1, "m": "hello", "p": p}).to_string()).is_none(), "허용 창으로");
        let m = shared.pair_ctx.lock().unwrap().take().map(|x| x.account_match);
        *shared.pending.lock().unwrap() = None;
        m.expect("허용 창 사정")
    };
    assert_eq!(window(&mut r, Some(OTHER_ACCT)), None, "계정에 연결되지 않은 PC — 대조할 값이 없다");
    bind_env(&c);
    assert_eq!(window(&mut r, Some(OTHER_ACCT)), Some(false), "다른 계정을 알린 기기");
    assert_eq!(window(&mut r, Some(ACCT)), Some(true));
    assert_eq!(window(&mut r, Some(&ACCT.to_ascii_uppercase())), Some(true), "hex 대소문자");
    assert_eq!(window(&mut r, None), None, "알리지 않은 기기(옛 폰)");
}

/// 계정 일치 판정표 — 허가증이 통과해도 기기가 다른 계정을 알리면 거짓, 모르면 허가증 여부만
#[test]
fn account_match_table() {
    use crate::relay::approve::account_match;
    assert_eq!(account_match(Some(ACCT), Some(ACCT), false), Some(true));
    assert_eq!(account_match(Some(OTHER_ACCT), Some(ACCT), false), Some(false));
    assert_eq!(account_match(Some(OTHER_ACCT), Some(ACCT), true), Some(false), "허가증 계정과 기기가 알린 계정이 다르다 — 경고");
    assert_eq!(account_match(None, Some(ACCT), true), Some(true), "서버가 서명한 허가증");
    assert_eq!(account_match(None, Some(ACCT), false), None);
    assert_eq!(account_match(Some(ACCT), None, false), None, "계정에 연결되지 않은 PC");
}
