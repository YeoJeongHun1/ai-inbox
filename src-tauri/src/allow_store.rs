//! 항상 허용·제한 풀기 저장소(0.13.0) — 켜 둔 항상 허용(이미지 `image_auto` · 작업 `delegate_auto`)과 기능별 제한 풀기([`Limits`])를
//! 데이터 폴더의 [`FILE`](600)에 두고, 앱을 다시 켜면 그대로 복원한다([`restore`]).
//!
//! - 파일에는 **옵션 값만** — 범위(모든 세션/세션 ID)·기간 이름·끝 시각·상한·끈 검사·멈춤 까닭. 요청 글·경로·세션 이름은 없다(세션 이름은 복원 때 DB 에서 다시 찾는다).
//! - **변조 검사**: 본문 글(`body`)의 HMAC-SHA256(`mac`). 키는 32바이트 무작위 값이고 **OS 보안 저장소**(macOS 키체인 · Windows 자격 증명 관리자,
//!   서비스 [`VAULT_SERVICE`])에 둔다 — 데이터 폴더의 키 파일을 쓰지 않는 까닭: 같은 사용자의 다른 프로그램이 데이터 폴더에 쓸 수 있으면
//!   같은 폴더의 키 파일도 읽어 서명을 만들 수 있다. macOS 키체인 항목은 만든 앱(같은 서명)만 창 없이 읽고, 다른 프로그램이 읽으려 하면 사용자에게
//!   허용 창이 뜬다. Windows 자격 증명은 같은 사용자의 프로그램이 읽을 수 있어 막는 힘이 키 파일과 비슷하다. OS 보안 저장소가 없는 곳(리눅스 등)은
//!   데이터 폴더의 키 파일([`KEY_FILE`], 600)이다.
//! - 서명이 틀리거나 · 키가 없거나 · 파일을 믿을 수 없으면(600 아님·다른 소유자·링크) 복원하지 않고(꺼짐으로 시작) 파일을 지운 뒤 화면·알림에
//!   [`NOTE_TAMPER`] 를 보인다. 키를 읽지 못했으면(키체인 거절 등) 복원하지 않고 파일은 남긴다([`NOTE_UNREAD`]).
//! - 저장하지 못하면(키를 만들거나 쓰지 못함) 예전처럼 메모리에만 두고 화면에 [`NOTE_NOSAVE`].
//! - 복원: 기간이 남았으면 그 끝 시각 그대로, 무기한이면 계속, 이미 지났으면 꺼짐(감사 기록 `auto_end`/`expired_offline`). 기능을 꺼 두었으면 복원하지 않는다.
//! - 이 파일이 없으면 키 저장소를 건드리지 않는다(한 번도 켜지 않은 사용자에게 키체인 창이 뜰 일이 없다).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::account_login::secret::Secret;
use crate::account_login::store::{read_private_max, StoreErr, StoreKind, Vault};

/// 저장 파일 — 데이터 폴더 바로 아래(600)
pub const FILE: &str = "auto-allow.json";
/// OS 보안 저장소가 없는 곳의 키 파일(600)
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
pub const KEY_FILE: &str = "auto-allow.key";
/// OS 보안 저장소의 서비스 · 칸 이름
#[cfg_attr(test, allow(dead_code))]
pub const VAULT_SERVICE: &str = "conoti-ai-allow";
pub const VAULT_KEY: &str = "hmac.v1";
/// 저장 파일 크기 상한
pub const FILE_MAX: u64 = 16 * 1024;
const KEY_LEN: usize = 32;
/// 서명 머리(다른 용도의 서명과 섞이지 않게)
const MAC_HEAD: &[u8] = b"conoti-ai-allow/1\n";

pub const NOTE_TAMPER: &str = "저장된 항상 허용 설정이 바뀐 흔적이 있어 꺼 두었습니다 — 필요하면 다시 켜세요";
pub const NOTE_UNREAD: &str = "저장된 항상 허용 설정을 확인하지 못해(키체인을 읽지 못함) 꺼 두었습니다 — 필요하면 다시 켜세요";
pub const NOTE_NOSAVE: &str = "켜 둔 상태를 저장하지 못했습니다(키체인을 쓰지 못함) — 앱을 다시 켜면 꺼집니다";

/// 위임 깊이 고르기 값 — 1(기본: 위임받은 쪽은 다시 맡기지 못함) · 2 · 3 · 0(무제한)
pub const DEPTHS: [u8; 4] = [1, 2, 3, 0];

fn one() -> u8 {
    1
}

/// 기능 하나(이미지 · 작업 위임)의 제한 풀기 — 허용 창으로 처리하든 항상 허용이든 늘 적용된다. 기본은 모두 예전 그대로(풀지 않음)
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 하루 실행 상한(이미지 30 · 작업 20)을 보지 않는다
    #[serde(default)]
    pub daily_off: bool,
    /// 열린 요청 상한(이미지 세션당 3·전체 10 · 작업 2·6)을 보지 않는다
    #[serde(default)]
    pub open_off: bool,
    /// API 키 과금 허용 — 구독 로그인 게이트를 끄고, 실행 환경의 API 키·공급자 변수를 지우지 않는다(값은 앱이 읽지 않는다 — 상속뿐)
    #[serde(default)]
    pub api_key: bool,
    /// 작업 위임 깊이 — [`DEPTHS`] 중 하나(0 = 무제한). 이미지는 늘 1
    #[serde(default = "one")]
    pub depth: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { daily_off: false, open_off: false, api_key: false, depth: 1 }
    }
}

impl Limits {
    /// 모두 푼 값(프리셋 "모두 제한 없음")
    pub const ALL_OFF: Limits = Limits { daily_off: true, open_off: true, api_key: true, depth: 0 };

    pub fn valid(&self) -> bool {
        DEPTHS.contains(&self.depth)
    }

    /// 하나라도 풀었나
    pub fn loose(&self) -> bool {
        self.daily_off || self.open_off || self.api_key || self.depth != 1
    }

    /// 깊이 `depth`(1 = 세션이 낸 요청)의 요청을 받나
    pub fn depth_ok(&self, depth: u32) -> bool {
        self.depth == 0 || depth.max(1) <= u32::from(self.depth)
    }

    /// 깊이 `depth` 로 실행 중인 위임이 다시 맡길 수 있나(다음 요청은 `depth + 1`)
    pub fn nest_ok(&self, depth: u32) -> bool {
        self.depth_ok(depth.max(1) + 1)
    }

    /// 깊이 글 — "1단계(다시 맡기지 못함)" · "2단계" · "무제한"
    pub fn depth_label(d: u8) -> String {
        match d {
            0 => "무제한".into(),
            1 => "1단계(다시 맡기지 못함)".into(),
            n => format!("{n}단계"),
        }
    }
}

/// 기능
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Image,
    Task,
}

impl Feature {
    pub fn parse(s: &str) -> Option<Feature> {
        match s {
            "image" => Some(Feature::Image),
            "task" => Some(Feature::Task),
            _ => None,
        }
    }
}

/// 켜기 창에서 고른 값(다음에 켤 때 미리 채운다) — 확인 문구는 없다
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Pick {
    pub all: bool,
    /// 세션 하나일 때 그 세션 ID(모든 세션이면 빈 글)
    #[serde(default)]
    pub session_id: String,
    pub span: String,
    /// 오늘 자동 상한 — None 이면 무제한
    #[serde(default)]
    pub cap: Option<usize>,
    #[serde(default)]
    pub rate_off: bool,
    /// 개인정보·경로·주소 꼴 검사 끔
    #[serde(default)]
    pub screen_off: bool,
    /// 세션 확인이 안 된 요청도
    #[serde(default)]
    pub unverified_in: bool,
    /// (작업) 파일 첨부 범위까지
    #[serde(default)]
    pub files: bool,
    /// (작업) 쓰기 범위까지
    #[serde(default)]
    pub write_in: bool,
    /// (작업) Codex 가 낸 요청(Codex → Claude)까지
    #[serde(default)]
    pub codex_in: bool,
}

/// 켜 둔 항상 허용 하나(복원용)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Rec {
    #[serde(flatten)]
    pub pick: Pick,
    pub since_ms: i64,
    /// 끝 시각 — None 이면 무기한
    #[serde(default)]
    pub until_ms: Option<i64>,
    /// 멈춘 까닭(`burst` · `cap`)
    #[serde(default)]
    pub paused: Option<String>,
    #[serde(default)]
    pub paused_ms: i64,
}

/// 저장 본문
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Doc {
    pub v: u32,
    pub saved_ms: i64,
    #[serde(default)]
    pub image_limits: Limits,
    #[serde(default)]
    pub task_limits: Limits,
    #[serde(default)]
    pub image: Option<Rec>,
    #[serde(default)]
    pub task: Option<Rec>,
    #[serde(default)]
    pub image_last: Option<Pick>,
    #[serde(default)]
    pub task_last: Option<Pick>,
}

impl Doc {
    /// 남길 것이 없다(모두 기본 · 꺼짐 · 고른 값 없음) — 파일을 두지 않는다
    pub fn empty(&self) -> bool {
        !self.image_limits.loose() && !self.task_limits.loose() && self.image.is_none() && self.task.is_none() && self.image_last.is_none() && self.task_last.is_none()
    }
}

// ── 메모리 상태 ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
struct State {
    image: Limits,
    task: Limits,
    image_last: Option<Pick>,
    task_last: Option<Pick>,
    /// 화면 안내(복원 거절 · 저장 실패) — 사용자가 다시 켜거나 닫을 때까지
    note: Option<String>,
    /// 마지막 저장 결과 — None 이면 아직 저장한 적 없음
    saved: Option<Result<&'static str, String>>,
}

#[cfg(not(test))]
static STATE: std::sync::Mutex<Option<State>> = std::sync::Mutex::new(None);
#[cfg(test)]
thread_local! {
    static STATE_T: std::cell::RefCell<State> = std::cell::RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    #[cfg(not(test))]
    {
        let mut g = STATE.lock().unwrap_or_else(|p| p.into_inner());
        f(g.get_or_insert_with(State::default))
    }
    #[cfg(test)]
    {
        STATE_T.with(|c| f(&mut c.borrow_mut()))
    }
}

/// 이 기능의 제한 풀기(지금 값)
pub fn limits(f: Feature) -> Limits {
    with(|s| match f {
        Feature::Image => s.image,
        Feature::Task => s.task,
    })
}

pub fn image() -> Limits {
    limits(Feature::Image)
}

pub fn task() -> Limits {
    limits(Feature::Task)
}

/// 제한 풀기를 바꾼다(검사는 부르는 쪽 — [`Limits::valid`]). 이미지는 깊이를 늘 1 로
pub fn set_limits(f: Feature, l: Limits) {
    with(|s| match f {
        Feature::Image => s.image = Limits { depth: 1, ..l },
        Feature::Task => s.task = l,
    })
}

pub fn last(f: Feature) -> Option<Pick> {
    with(|s| match f {
        Feature::Image => s.image_last.clone(),
        Feature::Task => s.task_last.clone(),
    })
}

pub fn set_last(f: Feature, p: Pick) {
    with(|s| match f {
        Feature::Image => s.image_last = Some(p),
        Feature::Task => s.task_last = Some(p),
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn note() -> Option<String> {
    with(|s| s.note.clone())
}

pub fn set_note(n: Option<String>) {
    with(|s| s.note = n)
}

/// 시험: 새 프로세스처럼 비운다
#[cfg(test)]
pub fn reset() {
    with(|s| *s = State::default());
}

/// 화면의 저장 상태
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PersistView {
    /// 마지막 저장이 됐나(아직 저장할 일이 없었으면 참)
    pub ok: bool,
    /// keychain · credential · file · "" (모름)
    pub kind: &'static str,
    /// 안내 한 줄(복원 거절 · 저장 실패) — 없으면 null
    pub note: Option<String>,
}

pub fn persist_view() -> PersistView {
    with(|s| {
        let (ok, kind) = match &s.saved {
            None => (true, ""),
            Some(Ok(k)) => (true, *k),
            Some(Err(_)) => (false, ""),
        };
        let note = s.note.clone().or_else(|| (!ok).then(|| NOTE_NOSAVE.to_string()));
        PersistView { ok, kind, note }
    })
}

// ── 키 ─────────────────────────────────────────────────────────────────────

/// 서명 키 저장소 — 시험은 메모리·임시 파일
pub trait KeyStore {
    fn kind(&self) -> &'static str;
    fn get(&self) -> Result<Option<Vec<u8>>, StoreErr>;
    fn put(&self, key: &[u8]) -> Result<(), StoreErr>;
}

fn parse_key(s: &str) -> Result<Vec<u8>, StoreErr> {
    crate::relay::unhex(s.trim()).filter(|k| k.len() == KEY_LEN).ok_or(StoreErr::Broken)
}

/// OS 보안 저장소의 키(값은 hex 글)
pub struct VaultKey<V: Vault>(pub V);

impl<V: Vault> KeyStore for VaultKey<V> {
    fn kind(&self) -> &'static str {
        match self.0.kind() {
            StoreKind::MacosKeychain => "keychain",
            StoreKind::WindowsCredential => "credential",
            _ => "file",
        }
    }
    fn get(&self) -> Result<Option<Vec<u8>>, StoreErr> {
        match self.0.get(VAULT_KEY)? {
            None => Ok(None),
            Some(s) => parse_key(s.expose()).map(Some),
        }
    }
    fn put(&self, key: &[u8]) -> Result<(), StoreErr> {
        self.0.set(VAULT_KEY, &Secret::new(crate::relay::hex(key)))
    }
}

/// 데이터 폴더의 키 파일(600) — OS 보안 저장소가 없는 곳
#[cfg_attr(all(not(test), any(target_os = "macos", windows)), allow(dead_code))]
pub struct FileKey(pub PathBuf);

impl KeyStore for FileKey {
    fn kind(&self) -> &'static str {
        "file"
    }
    fn get(&self) -> Result<Option<Vec<u8>>, StoreErr> {
        match read_private_max(&self.0, 256)? {
            None => Ok(None),
            Some(raw) => parse_key(std::str::from_utf8(&raw).map_err(|_| StoreErr::Broken)?).map(Some),
        }
    }
    fn put(&self, key: &[u8]) -> Result<(), StoreErr> {
        if let Some(d) = self.0.parent() {
            crate::paths::ensure_private_dir(d);
        }
        crate::prompt::write_atomic(&self.0, format!("{}\n", crate::relay::hex(key)).as_bytes()).map_err(|e| StoreErr::Fail(format!("{:?}", e.kind())))
    }
}

/// 이 PC 의 키 저장소 — macOS·Windows 는 OS 보안 저장소, 그 밖은 데이터 폴더 키 파일
#[cfg(not(test))]
pub fn key_store() -> Box<dyn KeyStore> {
    #[cfg(any(target_os = "macos", windows))]
    {
        Box::new(VaultKey(crate::account_login::store::OsVault::new(VAULT_SERVICE)))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Box::new(FileKey(crate::paths::data_dir().join(KEY_FILE)))
    }
}

fn mac_key(key: &[u8]) -> ring::hmac::Key {
    ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key)
}

fn signed(body: &str) -> Vec<u8> {
    let mut v = MAC_HEAD.to_vec();
    v.extend_from_slice(body.as_bytes());
    v
}

pub fn mac_hex(key: &[u8], body: &str) -> String {
    crate::relay::hex(ring::hmac::sign(&mac_key(key), &signed(body)).as_ref())
}

/// 서명 대조(시간 일정)
pub fn mac_ok(key: &[u8], body: &str, mac: &str) -> bool {
    crate::relay::unhex(mac).is_some_and(|tag| ring::hmac::verify(&mac_key(key), &signed(body), &tag).is_ok())
}

// ── 쓰기 · 읽기 ──────────────────────────────────────────────────────────────

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// 저장 — 남길 것이 없으면 파일을 지운다. 저장한 키 저장소 종류.
///
/// **저장할 때마다 서명 키를 새로 만든다(세대)** — 옛 파일(모두 끄기 전의 것 · 범위를 좁히기 전의 더 넓던 것)의 사본을 되돌려 놓아도
/// 서명이 맞지 않아 되살리지 않고 "바뀐 흔적" 안내로 거절한다(재생 막기). 지울 때도 파일이 있었으면 키를 바꾼다
/// (쓴 적이 없는 사람은 키 저장소를 건드리지 않는다 — 키체인 창이 뜰 일이 없다). 키를 먼저 바꾸고 파일을 쓰므로, 그 사이에 멈추면
/// 다음 시작은 옛 파일을 "바뀐 흔적"으로 보고 꺼 둔다(안전한 쪽).
pub fn save_to(dir: &Path, key: &dyn KeyStore, doc: &Doc) -> Result<&'static str, String> {
    let p = path_in(dir);
    if doc.empty() {
        let existed = std::fs::symlink_metadata(&p).is_ok();
        return match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{:?}", e.kind())),
            _ => {
                if existed {
                    // 세대 바꾸기 — 지운 파일의 사본을 되돌려 놓아도 서명이 맞지 않게(못 바꾸면 알린다)
                    key.put(&crate::relay::random::<KEY_LEN>()).map_err(|e| crate::account_login::store::err_label(&e))?;
                }
                Ok(key.kind())
            }
        };
    }
    let k = crate::relay::random::<KEY_LEN>().to_vec();
    key.put(&k).map_err(|e| crate::account_login::store::err_label(&e))?;
    // 쓴 값을 다시 읽어 같은지 본다(쓰기만 되고 읽히지 않는 저장소면 저장하지 않는다)
    match key.get() {
        Ok(Some(back)) if back == k => {}
        _ => return Err("키를 다시 읽지 못함".into()),
    }
    let body = serde_json::to_string(doc).map_err(|_| "encode".to_string())?;
    let outer = json!({"v": 1, "body": body, "mac": mac_hex(&k, &body)});
    crate::paths::ensure_private_dir(dir);
    crate::prompt::write_atomic(&p, outer.to_string().as_bytes()).map_err(|e| format!("{:?}", e.kind()))?;
    Ok(key.kind())
}

/// 읽은 결과
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// 파일 없음
    Absent,
    Ok(Box<Doc>),
    /// 바뀐 흔적(서명 틀림 · 키 없음 · 꼴 틀림 · 믿을 수 없는 파일) — 까닭 코드
    Tampered(&'static str),
    /// 확인하지 못함(키 저장소를 읽지 못함 · 파일을 읽지 못함) — 까닭 코드
    Unread(&'static str),
}

/// 읽고 서명을 대조한다. 파일이 없으면 키 저장소를 건드리지 않는다
pub fn load_from(dir: &Path, key: &dyn KeyStore) -> Loaded {
    let raw = match read_private_max(&path_in(dir), FILE_MAX) {
        Ok(None) => return Loaded::Absent,
        Ok(Some(r)) => r,
        Err(StoreErr::Untrusted) => return Loaded::Tampered("file"),
        Err(StoreErr::Broken) => return Loaded::Tampered("size"),
        Err(_) => return Loaded::Unread("read"),
    };
    let Ok(outer) = serde_json::from_slice::<Value>(&raw) else { return Loaded::Tampered("form") };
    let (Some(1), Some(body), Some(mac)) = (outer.get("v").and_then(Value::as_u64), outer.get("body").and_then(Value::as_str), outer.get("mac").and_then(Value::as_str)) else {
        return Loaded::Tampered("form");
    };
    let k = match key.get() {
        Ok(Some(k)) => k,
        Ok(None) => return Loaded::Tampered("nokey"),
        Err(StoreErr::Broken) => return Loaded::Tampered("key"),
        Err(_) => return Loaded::Unread("key"),
    };
    if !mac_ok(&k, body, mac) {
        return Loaded::Tampered("mac");
    }
    match serde_json::from_str::<Doc>(body) {
        Ok(d) if d.v == 1 && d.image_limits.valid() && d.task_limits.valid() => Loaded::Ok(Box::new(d)),
        _ => Loaded::Tampered("form"),
    }
}

/// 거절한 파일을 지운다(바뀐 흔적일 때만 — 키를 못 읽었으면 남긴다)
pub fn discard(dir: &Path) {
    let _ = std::fs::remove_file(path_in(dir));
}

// ── 지금 상태 → 저장 · 저장 → 복원 ─────────────────────────────────────────────

/// 지금 메모리 상태(두 항상 허용 · 제한 풀기 · 고른 값)를 본문으로
pub fn doc_now(now: i64) -> Doc {
    let (image_limits, task_limits, image_last, task_last) = with(|s| (s.image, s.task, s.image_last.clone(), s.task_last.clone()));
    Doc {
        v: 1,
        saved_ms: now,
        image_limits,
        task_limits,
        image: crate::image_auto::snapshot().as_ref().map(crate::image_auto::rec_of),
        task: crate::delegate_auto::snapshot().as_ref().map(crate::delegate_auto::rec_of),
        image_last,
        task_last,
    }
}

/// 지금 상태를 저장한다 — 결과를 화면용으로 남긴다
pub fn sync_to(dir: &Path, key: &dyn KeyStore, now: i64) -> Result<&'static str, String> {
    let r = save_to(dir, key, &doc_now(now));
    with(|s| s.saved = Some(r.clone()));
    r
}

/// 앱: 바뀔 때마다(켜기·끄기·멈춤·만료·제한 풀기) 저장한다. 시험 빌드에서는 아무것도 하지 않는다(실제 데이터 폴더·키체인을 건드리지 않게)
pub fn sync() {
    #[cfg(not(test))]
    {
        let now = chrono::Utc::now().timestamp_millis();
        if let Err(e) = sync_to(&crate::paths::data_dir(), &*key_store(), now) {
            eprintln!("[allow_store] 저장 실패({e}) — 메모리에만");
        }
    }
}

/// 복원 결과(설치는 부르는 쪽)
#[derive(Debug, Default)]
pub struct Restored {
    pub image: Option<crate::image_auto::Grant>,
    pub task: Option<crate::delegate_auto::Grant>,
    /// 꺼진 동안 기간이 지나 복원하지 않은 기능
    pub expired: Vec<Feature>,
    /// 거절 안내(있으면 화면·알림)
    pub note: Option<&'static str>,
}

/// 저장 파일 → 메모리. 제한 풀기·고른 값은 늘 복원하고, 항상 허용은 기능이 켜져 있고 기간이 남았을 때만.
/// `image_on` · `task_on` = 그 기능이 켜져 있나, `lookup` = 세션 이름 찾기
pub fn restore_from(
    dir: &Path,
    key: &dyn KeyStore,
    now: i64,
    image_on: bool,
    task_on: bool,
    lookup: &dyn Fn(&str) -> Option<crate::image_job::SessionInfo>,
) -> Restored {
    let mut out = Restored::default();
    let doc = match load_from(dir, key) {
        Loaded::Absent => return out,
        Loaded::Ok(d) => d,
        Loaded::Tampered(_) => {
            discard(dir);
            out.note = Some(NOTE_TAMPER);
            set_note(Some(NOTE_TAMPER.into()));
            return out;
        }
        Loaded::Unread(_) => {
            out.note = Some(NOTE_UNREAD);
            set_note(Some(NOTE_UNREAD.into()));
            return out;
        }
    };
    set_limits(Feature::Image, doc.image_limits);
    set_limits(Feature::Task, doc.task_limits);
    with(|s| {
        s.image_last = doc.image_last.clone();
        s.task_last = doc.task_last.clone();
    });
    if let Some(r) = &doc.image {
        match crate::image_auto::from_rec(r, now, image_on, lookup, crate::image_auto::next_serial()) {
            Ok(g) => out.image = Some(g),
            Err("expired") => out.expired.push(Feature::Image),
            Err(_) => {}
        }
    }
    if let Some(r) = &doc.task {
        match crate::delegate_auto::from_rec(r, now, task_on, lookup, crate::delegate_auto::next_serial()) {
            Ok(g) => out.task = Some(g),
            Err("expired") => out.expired.push(Feature::Task),
            Err(_) => {}
        }
    }
    out
}

/// 복원 알림 본문 — "무기한 · 모든 세션" · "오늘 18:30까지 · 디자인 세션"
pub fn restored_body(until_ms: Option<i64>, scope: &str) -> String {
    let period = until_ms.map_or_else(|| "무기한".to_string(), |u| format!("{}까지", crate::image_auto::local_time(u)));
    format!("{period} · {scope} — 앱을 다시 켜기 전 설정 그대로입니다. 끄려면 메뉴 막대의 Conoti AI")
}

/// 앱 시작(창·스레드를 띄우기 전): 저장 파일을 읽어 복원하고 PC 에 한 번 알린다
#[cfg(not(test))]
pub fn restore(app: &tauri::AppHandle) {
    use tauri::Manager;
    use tauri_plugin_notification::NotificationExt;
    let now = chrono::Utc::now().timestamp_millis();
    let dir = crate::paths::data_dir();
    let image_on = crate::image_job::enabled_in(&crate::image_job::jobs_dir());
    let flags = crate::delegate_job::flags_in(&crate::delegate_job::jobs_dir());
    let st = app.state::<crate::AppState>();
    let lookup = |sid: &str| st.conn.lock().ok().and_then(|c| crate::image_job::session_info(&c, sid));
    let r = restore_from(&dir, &*key_store(), now, image_on, flags.claude || flags.codex, &lookup);
    if let Some(n) = r.note {
        crate::image_auto::audit_grant(&crate::image_job::jobs_dir(), "restore_rejected", None, if n == NOTE_TAMPER { "tamper" } else { "unread" }, now);
        let _ = app.notification().builder().title("⚠ 항상 허용을 복원하지 않았습니다").body(n).show();
        return;
    }
    for f in &r.expired {
        match f {
            Feature::Image => crate::image_auto::audit_grant(&crate::image_job::jobs_dir(), "auto_end", None, "expired_offline", now),
            Feature::Task => crate::delegate_auto::audit_grant(&crate::delegate_job::jobs_dir(), "auto_end", None, "expired_offline", now),
        }
    }
    if let Some(g) = r.image {
        let body = restored_body(g.until_ms, &if g.all { "모든 세션".to_string() } else { crate::text::clip(&g.session_name, 40) });
        if crate::image_auto::install_restored(g.clone()) {
            crate::image_auto::audit_grant(&crate::image_job::jobs_dir(), "auto_restore", Some(&g), "restart", now);
            let _ = app.notification().builder().title("🖼 이미지 항상 허용이 복원됐습니다").body(body).show();
        }
    }
    if let Some(g) = r.task {
        let body = restored_body(g.until_ms, &if g.all { "모든 세션".to_string() } else { crate::text::clip(&g.session_name, 40) });
        if crate::delegate_auto::install_restored(g.clone()) {
            crate::delegate_auto::audit_grant(&crate::delegate_job::jobs_dir(), "auto_restore", Some(&g), "restart", now);
            let _ = app.notification().builder().title("🤝 작업 항상 허용이 복원됐습니다").body(body).show();
        }
    }
    // 화면(설정·띠)과 폰 목록에 알린다
    {
        use tauri::Emitter;
        let _ = app.emit(crate::image_auto::CHANGED_EVENT, ());
        let _ = app.emit(crate::delegate_auto::CHANGED_EVENT, ());
        app.state::<std::sync::Arc<crate::relay::Shared>>().bump_changed();
    }
    // 기간이 지나 꺼진 것을 반영해 다시 적는다(복원한 것은 그대로)
    sync();
}

/// 시험 빌드: 실제 데이터 폴더·키 저장소를 건드리지 않는다
#[cfg(test)]
pub fn restore(_app: &tauri::AppHandle) {}

// ── 트레이 ───────────────────────────────────────────────────────────────────

/// 트레이 표시 비트(기능 하나 8비트) — 0~1 상태(0 꺼짐 · 1 켜짐 · 2 멈춤) · 2 무기한 · 3 자동 상한 없음 · 4 과속 방지 꺼짐 · 5 모두 제한 없음
pub mod bits {
    pub const ON: u8 = 1;
    pub const PAUSED: u8 = 2;
    pub const STATE: u8 = 3;
    pub const FOREVER: u8 = 1 << 2;
    pub const UNLIMITED: u8 = 1 << 3;
    pub const RATE_OFF: u8 = 1 << 4;
    pub const ALL_LOOSE: u8 = 1 << 5;
}

/// 비트 한 벌을 짓는다
pub fn mark(on: bool, paused: bool, forever: bool, unlimited: bool, rate_off: bool, all_loose: bool) -> u8 {
    if !on {
        return 0;
    }
    let mut m = if paused { bits::PAUSED } else { bits::ON };
    if forever {
        m |= bits::FOREVER;
    }
    if unlimited {
        m |= bits::UNLIMITED;
    }
    if rate_off {
        m |= bits::RATE_OFF;
    }
    if all_loose {
        m |= bits::ALL_LOOSE;
    }
    m
}

/// 트레이 글 — "켜짐 · 무기한 · 제한 없음" · "멈춤" · "켜짐 · 상한 없음 · 과속 방지 꺼짐"(꺼짐이면 None)
pub fn mark_text(m: u8) -> Option<String> {
    let state = match m & bits::STATE {
        bits::ON => "켜짐",
        bits::PAUSED => "멈춤",
        _ => return None,
    };
    let mut v = vec![state.to_string()];
    if m & bits::FOREVER != 0 {
        v.push("무기한".into());
    }
    if m & bits::ALL_LOOSE != 0 {
        v.push("제한 없음".into());
    } else {
        if m & bits::UNLIMITED != 0 {
            v.push("상한 없음".into());
        }
        if m & bits::RATE_OFF != 0 {
            v.push("과속 방지 꺼짐".into());
        }
    }
    Some(v.join(" · "))
}

/// "모두 제한 없음"의 고른 값 — 모든 세션 · 무기한 · 무제한 · 과속 방지·개인정보 검사 끔 · 확인 안 된 세션 포함(작업: 파일·쓰기·Codex 요청 포함)
pub fn loosest_pick(task: bool) -> Pick {
    Pick {
        all: true,
        session_id: String::new(),
        span: "forever".into(),
        cap: None,
        rate_off: true,
        screen_off: true,
        unverified_in: true,
        files: task,
        write_in: task,
        codex_in: task,
    }
}

/// 제한 풀기를 바꾸고 감사 기록·트레이 비트를 맞춘다(저장은 부르는 쪽이 [`sync`])
pub fn apply_limits(f: Feature, l: Limits, by: &str, now: i64) {
    set_limits(f, l);
    let cur = limits(f);
    match f {
        Feature::Image => {
            crate::image_auto::audit_limits(&crate::image_job::jobs_dir(), &cur, by, now);
            crate::image_auto::refresh_mark();
        }
        Feature::Task => {
            crate::image_auto::audit_limits(&crate::delegate_job::jobs_dir(), &cur, by, now);
            crate::delegate_auto::refresh_mark();
        }
    }
}

/// "모두 제한 없음" — 그 기능의 제한 풀기를 모두 풀고, 켜져 있는 항상 허용의 옵션도 모두 풀며(범위는 그대로 — 넓히려면 켜기 창에서 다시 켠다),
/// 다음 켜기 창에 미리 채울 값도 모두 푼 값으로. 켜져 있던 항상 허용을 풀었나
pub fn preset_all(f: Feature, by: &str, now: i64) -> bool {
    apply_limits(f, Limits::ALL_OFF, by, now);
    match f {
        Feature::Image => {
            set_last(f, loosest_pick(false));
            crate::image_auto::loosen_all(&crate::image_job::jobs_dir(), now)
        }
        Feature::Task => {
            set_last(f, loosest_pick(true));
            crate::delegate_auto::loosen_all(&crate::delegate_job::jobs_dir(), now)
        }
    }
}

// ── 화면 명령 ─────────────────────────────────────────────────────────────────

fn emit_changed(app: &tauri::AppHandle, f: Feature) {
    use tauri::{Emitter, Manager};
    match f {
        Feature::Image => {
            let _ = app.emit(crate::image_auto::CHANGED_EVENT, ());
            let _ = app.emit(crate::image_job::CHANGED_EVENT, ());
        }
        Feature::Task => {
            let _ = app.emit(crate::delegate_auto::CHANGED_EVENT, ());
            let _ = app.emit(crate::delegate_job::CHANGED_EVENT, ());
        }
    }
    app.state::<std::sync::Arc<crate::relay::Shared>>().bump_changed();
}

/// 제한 풀기 바꾸기(설정 › 이미지 위임 · 작업 위임) — **메인 창에서만**. `feature` = image · task. 값 검사는 여기서 다시 한다
#[tauri::command]
pub fn allow_limits_set(app: tauri::AppHandle, window: tauri::Window, feature: String, limits: Limits) -> Result<Limits, String> {
    if window.label() != "main" {
        return Err("제한 풀기는 Conoti AI 메인 창에서만 바꿀 수 있습니다".into());
    }
    let f = Feature::parse(&feature).ok_or("기능 이름이 맞지 않습니다")?;
    if !limits.valid() {
        return Err("위임 깊이는 1 · 2 · 3 · 무제한 중 하나입니다".into());
    }
    apply_limits(f, limits, "desktop", chrono::Utc::now().timestamp_millis());
    sync();
    emit_changed(&app, f);
    Ok(self::limits(f))
}

/// 설정의 [모두 제한 없음] — **메인 창에서만**([`preset_all`])
#[tauri::command]
pub fn allow_preset_all(app: tauri::AppHandle, window: tauri::Window, feature: String) -> Result<Limits, String> {
    if window.label() != "main" {
        return Err("제한 풀기는 Conoti AI 메인 창에서만 바꿀 수 있습니다".into());
    }
    let f = Feature::parse(&feature).ok_or("기능 이름이 맞지 않습니다")?;
    preset_all(f, "preset", chrono::Utc::now().timestamp_millis());
    sync();
    emit_changed(&app, f);
    Ok(self::limits(f))
}

/// 복원 거절·저장 실패 안내를 닫는다
#[tauri::command]
pub fn allow_note_clear() {
    set_note(None);
}

#[cfg(test)]
#[path = "allow_store_tests.rs"]
mod tests;
