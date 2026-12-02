//! 항상 허용·제한 풀기 저장소 — 저장 → (새 프로세스) 읽기 · 서명 대조 · 변조 거절 · 키 없음 · 키를 못 읽음 · 권한 · 기간 지남 · 무기한 ·
//! 기능 꺼짐 · 빈 본문(키 저장소를 건드리지 않음) · 제한 풀기 값 · 트레이 비트 · "모두 제한 없음". 실제 키체인·데이터 폴더는 쓰지 않는다(메모리·임시 파일 키).

use super::*;
use crate::image_job::SessionInfo;
use std::cell::{Cell, RefCell};

const SID: &str = "sess-store-000001";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-allow-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn lookup(sid: &str) -> Option<SessionInfo> {
    (sid == SID).then(|| SessionInfo { name: "디자인 세션".into(), codex: false })
}

/// 메모리 키 — 읽은 수를 센다 · 거절을 흉내 낸다
#[derive(Default)]
struct MemKey {
    key: RefCell<Option<Vec<u8>>>,
    gets: Cell<usize>,
    deny: Cell<bool>,
}

impl KeyStore for MemKey {
    fn kind(&self) -> &'static str {
        "keychain"
    }
    fn get(&self) -> Result<Option<Vec<u8>>, StoreErr> {
        self.gets.set(self.gets.get() + 1);
        if self.deny.get() {
            return Err(StoreErr::Denied);
        }
        Ok(self.key.borrow().clone())
    }
    fn put(&self, key: &[u8]) -> Result<(), StoreErr> {
        if self.deny.get() {
            return Err(StoreErr::Denied);
        }
        *self.key.borrow_mut() = Some(key.to_vec());
        Ok(())
    }
}

fn image_rec(span: &str, until: Option<i64>) -> Rec {
    Rec {
        pick: Pick { all: true, span: span.into(), cap: None, rate_off: true, screen_off: true, unverified_in: true, ..Default::default() },
        since_ms: now() - 1000,
        until_ms: until,
        ..Default::default()
    }
}

fn task_rec(until: Option<i64>) -> Rec {
    Rec {
        pick: Pick { all: false, session_id: SID.into(), span: "8h".into(), cap: Some(5), files: true, write_in: true, ..Default::default() },
        since_ms: now() - 1000,
        until_ms: until,
        ..Default::default()
    }
}

fn doc(image: Option<Rec>, task: Option<Rec>) -> Doc {
    Doc {
        v: 1,
        saved_ms: now(),
        image_limits: Limits { daily_off: true, open_off: true, api_key: false, depth: 1 },
        task_limits: Limits { daily_off: false, open_off: true, api_key: true, depth: 0 },
        image,
        task,
        image_last: Some(loosest_pick(false)),
        task_last: None,
    }
}

#[test]
fn save_then_load_restores_grants_limits_and_last_picks() {
    reset();
    let dir = tmp("roundtrip");
    let key = MemKey::default();
    let t = now();
    let d = doc(Some(image_rec("forever", None)), Some(task_rec(Some(t + 3_600_000))));
    assert_eq!(save_to(&dir, &key, &d), Ok("keychain"));
    assert!(key.key.borrow().as_ref().is_some_and(|k| k.len() == 32), "키는 32바이트 무작위 값으로 새로 만든다");
    // 파일: 600 · 옵션 값만(세션 이름·경로·요청 글 없음)
    let p = path_in(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let raw = std::fs::read_to_string(&p).unwrap();
    assert!(!raw.contains("디자인 세션") && !raw.contains("/Users/") && !raw.contains("prompt"), "{raw}");
    assert_eq!(load_from(&dir, &key), Loaded::Ok(Box::new(d.clone())));

    // 새 프로세스처럼 메모리를 비운 뒤 복원
    reset();
    let r = restore_from(&dir, &key, t, true, true, &lookup);
    assert!(r.note.is_none() && r.expired.is_empty());
    let g = r.image.expect("이미지 항상 허용 복원");
    assert!(g.all && g.until_ms.is_none() && g.span == crate::image_auto::FOREVER && g.cap.is_none() && g.rate_off && g.screen_off && g.unverified_in);
    assert_eq!(g.count_from_ms, t, "과속 방지 수는 복원한 때부터 센다");
    let tg = r.task.expect("작업 항상 허용 복원");
    assert_eq!((tg.session_id.as_str(), tg.session_name.as_str(), tg.until_ms, tg.cap), (SID, "디자인 세션", Some(t + 3_600_000), Some(5)), "남은 시각 그대로 · 세션 이름은 DB 에서");
    assert!(tg.files && tg.write_in && !tg.codex_in);
    assert_eq!(image(), d.image_limits);
    assert_eq!(task(), d.task_limits);
    assert_eq!(last(Feature::Image), Some(loosest_pick(false)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tampered_file_is_refused_deleted_and_noted() {
    reset();
    let dir = tmp("tamper");
    let key = MemKey::default();
    save_to(&dir, &key, &doc(Some(image_rec("1h", Some(now() + 3_600_000))), None)).unwrap();
    // 같은 사용자의 다른 프로그램이 본문을 고쳤다(서명은 그대로) — 무기한으로 바꾸려 함
    let raw = std::fs::read_to_string(path_in(&dir)).unwrap();
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    let body = v["body"].as_str().unwrap().replace("\"span\":\"1h\"", "\"span\":\"forever\"");
    v["body"] = json!(body);
    crate::prompt::write_atomic(&path_in(&dir), v.to_string().as_bytes()).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("mac"));
    let r = restore_from(&dir, &key, now(), true, true, &lookup);
    assert!(r.image.is_none() && r.task.is_none());
    assert_eq!(r.note, Some(NOTE_TAMPER));
    assert!(NOTE_TAMPER.contains("바뀐 흔적이 있어 꺼 두었습니다"));
    assert_eq!(persist_view().note.as_deref(), Some(NOTE_TAMPER), "화면 안내");
    assert_eq!(note().as_deref(), Some(NOTE_TAMPER));
    assert!(!path_in(&dir).exists(), "바뀐 파일은 지운다");
    assert_eq!(image(), Limits::default(), "제한 풀기도 복원하지 않는다");

    // 남이 만든 키로 서명한 파일(키 저장소의 키와 다름)
    let other = MemKey::default();
    *other.key.borrow_mut() = Some(vec![7u8; 32]);
    save_to(&dir, &other, &doc(None, None)).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("mac"));
    // 서명 칸을 지운 파일 · 꼴이 틀린 파일
    crate::prompt::write_atomic(&path_in(&dir), br#"{"v":1,"body":"{}"}"#).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("form"));
    crate::prompt::write_atomic(&path_in(&dir), b"not json").unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("form"));
    // 서명은 맞지만 깊이 값이 틀림
    let mut bad = doc(None, None);
    bad.task_limits.depth = 9;
    let body = serde_json::to_string(&bad).unwrap();
    let k = key.key.borrow().clone().unwrap();
    crate::prompt::write_atomic(&path_in(&dir), json!({"v": 1, "body": body, "mac": mac_hex(&k, &body)}).to_string().as_bytes()).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("form"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_key_untrusted_file_and_unreadable_key() {
    reset();
    let dir = tmp("nokey");
    let key = MemKey::default();
    save_to(&dir, &key, &doc(None, None)).unwrap();
    // 키 저장소에 키가 없다(누군가 파일만 놓음) → 바뀐 흔적
    assert_eq!(load_from(&dir, &MemKey::default()), Loaded::Tampered("nokey"));
    // 키를 읽지 못함(키체인 거절) → 확인 못 함 · 파일은 남긴다
    key.deny.set(true);
    let r = restore_from(&dir, &key, now(), true, true, &lookup);
    assert_eq!(r.note, Some(NOTE_UNREAD));
    assert!(path_in(&dir).exists(), "키를 못 읽었으면 파일을 지우지 않는다");
    key.deny.set(false);
    // 600 이 아닌 파일은 믿지 않는다
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path_in(&dir), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(load_from(&dir, &key), Loaded::Tampered("file"));
        std::fs::set_permissions(path_in(&dir), std::fs::Permissions::from_mode(0o600)).unwrap();
        // 링크도 믿지 않는다
        let real = dir.join("real.json");
        std::fs::rename(path_in(&dir), &real).unwrap();
        std::os::unix::fs::symlink(&real, path_in(&dir)).unwrap();
        assert_eq!(load_from(&dir, &key), Loaded::Tampered("file"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn expired_and_feature_off_are_not_restored_but_forever_is() {
    reset();
    let dir = tmp("expire");
    let key = MemKey::default();
    let t = now();
    // 꺼진 동안 기간이 지남
    save_to(&dir, &key, &doc(Some(image_rec("1h", Some(t - 1))), Some(task_rec(Some(t - 1))))).unwrap();
    let r = restore_from(&dir, &key, t, true, true, &lookup);
    assert!(r.image.is_none() && r.task.is_none());
    assert_eq!(r.expired, vec![Feature::Image, Feature::Task]);
    assert_eq!(task().depth, 0, "제한 풀기는 그대로 복원");
    // 무기한은 몇 날이 지나도
    save_to(&dir, &key, &doc(Some(image_rec("forever", None)), None)).unwrap();
    let r = restore_from(&dir, &key, t + 30 * 86_400_000, true, true, &lookup);
    assert!(r.image.is_some_and(|g| g.until_ms.is_none()));
    // 기능을 꺼 두었으면 복원하지 않는다
    let r = restore_from(&dir, &key, t, false, false, &lookup);
    assert!(r.image.is_none() && r.expired.is_empty());
    // 멈춤도 그대로
    let mut paused = image_rec("forever", None);
    paused.paused = Some("cap".into());
    paused.paused_ms = t - 5;
    save_to(&dir, &key, &doc(Some(paused), None)).unwrap();
    let g = restore_from(&dir, &key, t, true, true, &lookup).image.unwrap();
    assert_eq!(g.paused.map(|p| (p.why, p.at_ms)), Some(("cap", t - 5)));
    // 끝 시각이 없는데 무기한이 아님(손댄 값) → 복원하지 않음
    save_to(&dir, &key, &doc(Some(image_rec("1h", None)), None)).unwrap();
    assert!(restore_from(&dir, &key, t, true, true, &lookup).image.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_doc_removes_file_without_touching_the_key_store() {
    reset();
    let dir = tmp("empty");
    let key = MemKey::default();
    assert_eq!(load_from(&dir, &key), Loaded::Absent);
    assert_eq!(key.gets.get(), 0, "파일이 없으면 키 저장소를 읽지 않는다(키체인 창이 뜰 일이 없다)");
    assert!(Doc { v: 1, ..Default::default() }.empty());
    save_to(&dir, &key, &doc(None, None)).unwrap();
    assert!(path_in(&dir).exists());
    let gets = key.gets.get();
    let k0 = key.key.borrow().clone();
    save_to(&dir, &key, &Doc { v: 1, ..Default::default() }).unwrap();
    assert!(!path_in(&dir).exists(), "남길 것이 없으면 지운다");
    assert_eq!(key.gets.get(), gets, "지울 때 키 저장소를 읽지 않는다");
    assert_ne!(*key.key.borrow(), k0, "지운 파일이 있었으면 세대(키)를 바꾼다");
    // 파일이 없는데 또 지우기 — 키 저장소를 건드리지 않는다
    let k1 = key.key.borrow().clone();
    let fresh = MemKey::default();
    save_to(&dir, &fresh, &Doc { v: 1, ..Default::default() }).unwrap();
    assert!(fresh.key.borrow().is_none() && fresh.gets.get() == 0, "쓴 적 없는 사람은 키 저장소를 건드리지 않는다");
    assert_eq!(*key.key.borrow(), k1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 재생 막기 — 옛 서명 파일의 사본을 되돌려 놓아도 되살리지 않는다(모두 끈 뒤 · 범위를 좁힌 뒤). 저장할 때마다 서명 키(세대)를 바꾼다
#[test]
fn replayed_old_signed_file_is_refused_after_off_and_after_narrowing() {
    reset();
    let dir = tmp("replay");
    let key = MemKey::default();
    let t = now();
    // 1) 한때 무기한·모든 세션·제한 없음으로 켰다 → 같은 사용자 프로그램(또는 백업)이 사본을 남김
    let mut wide = doc(Some(image_rec("forever", None)), None);
    wide.image_limits = Limits::ALL_OFF;
    wide.task_limits = Limits::ALL_OFF;
    save_to(&dir, &key, &wide).unwrap();
    let old = std::fs::read(path_in(&dir)).unwrap();
    // 2) 모두 끔 → 파일 지움 · 3) 옛 바이트를 되돌려 놓음 → 4) 90일 뒤 재시작
    save_to(&dir, &key, &Doc { v: 1, ..Default::default() }).unwrap();
    crate::prompt::write_atomic(&path_in(&dir), &old).unwrap();
    reset();
    let r = restore_from(&dir, &key, t + 90 * 86_400_000, true, true, &lookup);
    assert!(r.image.is_none() && r.task.is_none(), "옛 파일을 되살리지 않는다");
    assert_eq!(r.note, Some(NOTE_TAMPER), "바뀐 흔적 안내");
    assert_eq!(image(), Limits::default());
    assert_eq!(task(), Limits::default());
    assert!(!path_in(&dir).exists(), "되돌려 놓은 파일은 지운다");
    // 범위를 좁힌 뒤 더 넓던 옛 파일을 되돌려 놓아도
    reset();
    save_to(&dir, &key, &wide).unwrap();
    let old = std::fs::read(path_in(&dir)).unwrap();
    let narrow = doc(Some(image_rec("1h", Some(t + 3_600_000))), None);
    save_to(&dir, &key, &narrow).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Ok(Box::new(narrow)), "지금 파일은 그대로 읽힌다");
    crate::prompt::write_atomic(&path_in(&dir), &old).unwrap();
    assert_eq!(load_from(&dir, &key), Loaded::Tampered("mac"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_failure_is_shown_and_sync_to_writes_current_state() {
    reset();
    let dir = tmp("nosave");
    let key = MemKey::default();
    key.deny.set(true);
    set_limits(Feature::Image, Limits { daily_off: true, ..Limits::default() });
    assert!(sync_to(&dir, &key, now()).is_err());
    let v = persist_view();
    assert!(!v.ok && v.note.as_deref() == Some(NOTE_NOSAVE), "{v:?}");
    key.deny.set(false);
    assert_eq!(sync_to(&dir, &key, now()), Ok("keychain"));
    assert!(persist_view().ok && persist_view().note.is_none());
    match load_from(&dir, &key) {
        Loaded::Ok(d) => assert!(d.image_limits.daily_off && d.image.is_none() && !d.task_limits.loose()),
        x => panic!("{x:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_key_roundtrip_and_refuses_open_permissions() {
    let dir = tmp("filekey");
    let k = FileKey(dir.join(KEY_FILE));
    assert_eq!(k.get(), Ok(None));
    let d = doc(None, None);
    save_to(&dir, &k, &d).unwrap();
    assert_eq!(load_from(&dir, &k), Loaded::Ok(Box::new(d)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(KEY_FILE), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(load_from(&dir, &k), Loaded::Unread(_) | Loaded::Tampered(_)), "남이 읽을 수 있는 키 파일은 믿지 않는다");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 저장 → **새 프로세스**(이 시험 실행 파일을 다시 띄움)가 읽는다 — 메모리를 공유하지 않는 실제 재시작과 같은 길
#[test]
fn a_new_process_restores_what_this_process_saved() {
    let dir = tmp("child");
    let k = FileKey(dir.join(KEY_FILE));
    save_to(&dir, &k, &doc(Some(image_rec("forever", None)), Some(task_rec(Some(now() + 3_600_000))))).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "allow_store::tests::child_restores_saved_file", "--ignored", "--nocapture", "--test-threads=1"])
        .env("ALLOW_STORE_CHILD_DIR", &dir)
        .output()
        .unwrap();
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && so.contains("1 passed"), "{so}\n{}", String::from_utf8_lossy(&out.stderr));
    // 바꾼 파일은 새 프로세스도 거절한다
    let raw = std::fs::read_to_string(path_in(&dir)).unwrap().replace("8h", "1h");
    crate::prompt::write_atomic(&path_in(&dir), raw.as_bytes()).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "allow_store::tests::child_restores_saved_file", "--ignored", "--nocapture", "--test-threads=1"])
        .env("ALLOW_STORE_CHILD_DIR", &dir)
        .env("ALLOW_STORE_CHILD_EXPECT", "tamper")
        .output()
        .unwrap();
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && so.contains("1 passed"), "{so}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// [`a_new_process_restores_what_this_process_saved`] 가 띄우는 쪽 — 환경이 없으면 아무것도 하지 않는다
#[test]
#[ignore]
fn child_restores_saved_file() {
    let Ok(dir) = std::env::var("ALLOW_STORE_CHILD_DIR") else { return };
    let dir = PathBuf::from(dir);
    let k = FileKey(dir.join(KEY_FILE));
    let r = restore_from(&dir, &k, now(), true, true, &lookup);
    if std::env::var("ALLOW_STORE_CHILD_EXPECT").as_deref() == Ok("tamper") {
        assert_eq!(r.note, Some(NOTE_TAMPER));
        assert!(r.image.is_none() && r.task.is_none());
        return;
    }
    assert!(r.note.is_none(), "{:?}", r.note);
    assert!(r.image.is_some_and(|g| g.until_ms.is_none() && g.all));
    assert!(r.task.is_some_and(|g| g.session_id == SID && g.write_in));
    assert_eq!(task(), Limits { daily_off: false, open_off: true, api_key: true, depth: 0 });
}

#[test]
fn limits_values_depth_rules_and_labels() {
    let d = Limits::default();
    assert!(!d.loose() && d.valid() && d.depth == 1);
    assert!(d.depth_ok(1) && !d.depth_ok(2) && !d.nest_ok(1), "기본: 위임받은 쪽은 다시 맡기지 못한다");
    let two = Limits { depth: 2, ..d };
    assert!(two.depth_ok(2) && !two.depth_ok(3) && two.nest_ok(1) && !two.nest_ok(2));
    let three = Limits { depth: 3, ..d };
    assert!(three.nest_ok(2) && !three.nest_ok(3));
    let free = Limits { depth: 0, ..d };
    assert!(free.depth_ok(500) && free.nest_ok(500));
    assert!(!Limits { depth: 4, ..d }.valid() && !Limits { depth: 9, ..d }.valid());
    assert!(Limits::ALL_OFF.loose() && Limits::ALL_OFF.valid());
    assert_eq!(Limits::depth_label(0), "무제한");
    assert_eq!(Limits::depth_label(2), "2단계");
    // 옛 파일·화면(칸 없음)은 기본값
    let l: Limits = serde_json::from_str("{}").unwrap();
    assert_eq!(l, d);
    // 이미지는 깊이를 늘 1 로
    reset();
    set_limits(Feature::Image, Limits::ALL_OFF);
    assert_eq!(image(), Limits { depth: 1, ..Limits::ALL_OFF });
}

#[test]
fn tray_marks_and_text() {
    assert_eq!(mark(false, false, true, true, true, true), 0);
    assert_eq!(mark_text(0), None);
    assert_eq!(mark_text(mark(true, false, false, false, false, false)).as_deref(), Some("켜짐"));
    assert_eq!(mark_text(mark(true, true, false, false, false, false)).as_deref(), Some("멈춤"));
    assert_eq!(mark_text(mark(true, false, true, false, false, false)).as_deref(), Some("켜짐 · 무기한"));
    assert_eq!(mark_text(mark(true, false, true, true, true, true)).as_deref(), Some("켜짐 · 무기한 · 제한 없음"));
    assert_eq!(mark_text(mark(true, false, false, true, true, false)).as_deref(), Some("켜짐 · 상한 없음 · 과속 방지 꺼짐"));
    assert_eq!(mark_text(mark(true, false, false, false, true, false)).as_deref(), Some("켜짐 · 과속 방지 꺼짐"));
}

#[test]
fn hmac_is_keyed_and_constant_shape() {
    let (a, b) = (vec![1u8; 32], vec![2u8; 32]);
    let m = mac_hex(&a, "본문");
    assert_eq!(m.len(), 64);
    assert!(mac_ok(&a, "본문", &m));
    assert!(!mac_ok(&b, "본문", &m), "다른 키");
    assert!(!mac_ok(&a, "본문 ", &m), "한 글자라도 다르면");
    assert!(!mac_ok(&a, "본문", "zz"), "꼴이 틀린 서명");
}

/// OS 보안 저장소 흉내 — 칸 이름·값 꼴을 본다
#[derive(Default)]
struct FakeVault(std::sync::Mutex<Vec<(String, String)>>);

impl Vault for FakeVault {
    fn kind(&self) -> StoreKind {
        StoreKind::MacosKeychain
    }
    fn get(&self, key: &str) -> Result<Option<Secret>, StoreErr> {
        Ok(self.0.lock().unwrap().iter().find(|(k, _)| k == key).map(|(_, v)| Secret::new(v.clone())))
    }
    fn set(&self, key: &str, value: &Secret) -> Result<(), StoreErr> {
        let mut v = self.0.lock().unwrap();
        v.retain(|(k, _)| k != key);
        v.push((key.to_string(), value.expose().to_string()));
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), StoreErr> {
        self.0.lock().unwrap().retain(|(k, _)| k != key);
        Ok(())
    }
}

#[test]
fn vault_key_keeps_one_hex_entry_and_rejects_a_broken_value() {
    let dir = tmp("vault");
    let k = VaultKey(FakeVault::default());
    assert_eq!(k.kind(), "keychain");
    let d = doc(None, None);
    save_to(&dir, &k, &d).unwrap();
    {
        let items = k.0 .0.lock().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].0, VAULT_KEY);
        assert!(items[0].1.len() == 64 && items[0].1.bytes().all(|b| b.is_ascii_hexdigit()), "값은 32바이트 hex");
    }
    assert_eq!(load_from(&dir, &k), Loaded::Ok(Box::new(d)));
    k.0.set(VAULT_KEY, &Secret::new("짧은 값".into())).unwrap();
    assert_eq!(load_from(&dir, &k), Loaded::Tampered("key"), "꼴이 틀린 키는 바뀐 흔적");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restored_grants_install_and_save_back_the_same_values() {
    reset();
    let dir = tmp("reinstall");
    let key = MemKey::default();
    let t = now();
    let d = doc(Some(image_rec("forever", None)), Some(task_rec(Some(t + 3_600_000))));
    save_to(&dir, &key, &d).unwrap();
    reset();
    let r = restore_from(&dir, &key, t, true, true, &lookup);
    let (gi, gt) = (r.image.unwrap(), r.task.unwrap());
    assert!(crate::image_auto::install_restored(gi.clone()) && crate::delegate_auto::install_restored(gt));
    assert!(!crate::image_auto::install_restored(gi), "그사이 켠 것이 있으면 덮지 않는다");
    // 지금 메모리 → 본문: 저장했던 값 그대로(세션 이름 없이)
    let back = doc_now(t);
    assert_eq!((back.image, back.task), (d.image.clone(), d.task.clone()));
    assert_eq!((back.image_limits, back.task_limits, back.image_last), (d.image_limits, d.task_limits, d.image_last));
    assert_eq!(restored_body(None, "모든 세션"), "무기한 · 모든 세션 — 앱을 다시 켜기 전 설정 그대로입니다. 끄려면 메뉴 막대의 Conoti AI");
    assert!(restored_body(Some(t + 60_000), "디자인 세션").contains("까지 · 디자인 세션"));
    let _ = crate::image_auto::turn_off(&dir, "t", t);
    let _ = crate::delegate_auto::turn_off(&dir, "t", t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preset_all_lifts_every_limit_keeps_scope_and_remembers_the_loosest_pick() {
    reset();
    let dir = tmp("preset");
    let t = now();
    // 세션 하나 · 1시간 · 상한 5 · 과속 방지 켬으로 켜 둔 작업 항상 허용
    let g = crate::delegate_auto::from_rec(&task_rec(Some(t + 3_600_000)), t, true, &lookup, 1).unwrap();
    crate::delegate_auto::install_restored(g);
    assert!(preset_all(Feature::Task, "preset", t), "켜져 있던 것을 풀었다");
    assert_eq!(task(), Limits::ALL_OFF);
    let g = crate::delegate_auto::snapshot().unwrap();
    assert!(!g.all && g.session_id == SID, "범위는 넓히지 않는다(켜기 창에서만)");
    assert!(g.until_ms.is_none() && g.cap.is_none() && g.rate_off && g.files && g.screen_off && g.unverified_in && g.write_in && g.codex_in && g.paused.is_none());
    assert!(crate::delegate_auto::all_loose(&g, &task()));
    assert_ne!(crate::delegate_auto::mark_of(Some(&g), &task()) & bits::ALL_LOOSE, 0, "트레이: 제한 없음");
    assert_eq!(crate::delegate_auto::mark_of(None, &task()), 0);
    assert_eq!(last(Feature::Task), Some(loosest_pick(true)));
    // 꺼져 있으면 제한 풀기·고른 값만
    let _ = crate::image_auto::turn_off(&dir, "t", t);
    assert!(!preset_all(Feature::Image, "preset", t));
    assert_eq!(image(), Limits { depth: 1, ..Limits::ALL_OFF });
    assert_eq!(last(Feature::Image), Some(loosest_pick(false)));
    let _ = crate::delegate_auto::turn_off(&dir, "t", t);
    let _ = std::fs::remove_dir_all(&dir);
}
