//! 폰 연결 — 코노티 중계를 통한 종단간 암호화 통로 (규격: docs/RELAY.md).
//!
//! 켜야만 네트워크를 쓴다. 서버로 가는 것은 방 번호·암호문·푸시 티켓뿐이다.
//! 비밀값(PC 정적 개인키 · 방 비밀 · 기기별 psk)은 앱 데이터 폴더의 `relay-identity.json`(본인만 읽기 600)에 둔다.
//! 키체인을 쓰지 않는 이유: 서명 없는 앱은 업데이트마다 서명이 바뀌어 키체인 허용 창이 뜨고, 그동안 연결 스레드가 멈춘다.
//! 대화 내용이 담긴 DB 가 이미 같은 폴더·같은 보호 아래 있으므로 보호 수준은 같다.
//!
//! **서버는 빌드가 정한다.** 기본(공개 릴리스) 빌드는 운영 서버([`PROD_HOST`])에만 붙는다 — 개발 서버 주소·선택 분기는 빌드 기능
//! `dev-server`(내부 시험 빌드 `scripts/build-app.sh --dev-server`)에만 컴파일된다. 꺼진 빌드에서 [`env_of`] 는 DB 의 `relay.env` 와
//! 무관하게 늘 `prod`, 설정 저장은 `prod` 밖을 거절하고([`env_allowed`]), 앱이 켤 때 남은 값을 지운다([`forget_dev_env`]).
//! 산출물(바이너리·화면 묶음)에 개발 서버 흔적이 없는지는 `scripts/assert-no-dev.py` 가 릴리스 빌드마다 본다.

pub mod account;
pub mod approve;
pub mod awake;
pub mod client;
pub mod clock;
pub mod crypto;
pub mod dlg_rpc;
pub mod grants;
pub mod img_rpc;
pub mod mirror;
pub mod names;
pub mod p2p;
pub mod perm_rpc;
pub mod cmd_rpc;
pub mod ctl_rpc;
pub mod permit;
pub mod remote_text;
pub mod rpc;
pub mod sess_rpc;
pub mod transport;
pub mod usage_rpc;
pub mod voice_rpc;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db;

pub const PROD_HOST: &str = "conoti.app";
/// 개발 서버 — 빌드 기능 `dev-server` 에만 있다(기본 빌드에는 이 문자열이 없다 — `scripts/assert-no-dev.py` 가 이 줄에서 값을 읽어 산출물을 검사한다)
#[cfg(feature = "dev-server")]
pub const DEV_HOST: &str = "dev.conoti.app";
/// 이 빌드가 개발 서버를 고를 수 있나(내부 시험 빌드만 참)
pub const DEV_SERVER_BUILD: bool = cfg!(feature = "dev-server");
const IDENTITY_FILE: &str = "relay-identity.json";
const ENV_META: &str = "relay.env";
pub const OFFER_TTL: Duration = Duration::from_secs(5 * 60);
pub const APPROVAL_TTL: Duration = Duration::from_secs(120);

/// 중계·계정 서버 주소. 기본 빌드는 무엇을 받든 운영 서버다(개발 분기가 컴파일되지 않는다)
pub fn host(env: &str) -> &'static str {
    #[cfg(feature = "dev-server")]
    if env == "dev" {
        return DEV_HOST;
    }
    let _ = env;
    PROD_HOST
}

/// 지금 붙을 서버(`prod`·`dev`). 기본 빌드는 DB 값과 무관하게 늘 `prod` — 개발 빌드가 남긴 `relay.env=dev` 를 따르지 않는다
pub fn env_of(conn: &Connection) -> String {
    #[cfg(feature = "dev-server")]
    if db::get_meta(conn, ENV_META).as_deref() == Some("dev") {
        return "dev".into();
    }
    let _ = conn;
    "prod".into()
}

/// 이 빌드가 받는 서버 값(설정 저장·계정 API) — 기본 빌드는 `prod` 하나
pub fn env_allowed(v: &str) -> bool {
    v == "prod" || (DEV_SERVER_BUILD && v == "dev")
}

/// 앱이 켤 때 — 기본 빌드는 DB 에 남은 서버 선택(`relay.env` 가 `prod` 가 아님 — 개발 빌드가 쓴 값)을 지운다. 폰 연결 켜짐·기기·
/// 연결 비밀·계정 연결 파일은 건드리지 않는다(어차피 운영 서버로만 붙고, 다른 서버의 계정은 `account` 가 `other_server` 로 쓰지 않는다).
/// 지웠으면 참. 개발 빌드는 아무것도 하지 않는다
pub fn forget_dev_env(conn: &Connection) -> bool {
    if DEV_SERVER_BUILD {
        return false;
    }
    match db::get_meta(conn, ENV_META) {
        Some(v) if v != "prod" => {
            let gone = conn.execute("DELETE FROM meta WHERE key = ?1", params![ENV_META]).map(|n| n > 0).unwrap_or(false);
            if gone {
                client::diag("폰 연결 서버 설정이 운영이 아니어서 지웠다 — 이 빌드는 운영 서버에만 연결한다");
            }
            gone
        }
        _ => false,
    }
}

/// 시험 — 서버 이름표: 기능 `dev-server` 를 켠 구성은 `dev`(옛 시험 그대로), 기본 구성은 `prod`. 어느 쪽이든 가짜 서버·가짜 연결만 쓴다
#[cfg(test)]
pub(crate) const TEST_ENV: &str = if cfg!(feature = "dev-server") { "dev" } else { "prod" };
/// 시험 — 연결 스레드(`Runner`)에 주는 주소. 실제로 풀리지 않는 이름(RFC 6761 `.invalid`)이라 시험 중 푸시 등이 실제 서버로 가지 않는다
#[cfg(test)]
pub(crate) const TEST_HOST: &str = "relay.invalid";

pub fn enabled(conn: &Connection) -> bool {
    db::get_meta(conn, "relay.enabled").as_deref() == Some("1")
}

/// 연결 스레드가 중계에 붙을 것인가 — 폰 연결이 켜져 있고 오프라인 스위치(`net_gate`)가 꺼져 있을 때만.
/// 스위치가 켜져 있으면 설정(`relay.enabled`)은 그대로 두고 붙지만 않는다(끄면 다시 지금처럼)
pub fn wanted(conn: &Connection) -> bool {
    enabled(conn) && crate::net_gate::allowed()
}

pub fn push_enabled(conn: &Connection) -> bool {
    db::get_meta(conn, "relay.push").as_deref() != Some("0")
}

pub fn b64(b: &[u8]) -> String {
    B64.encode(b)
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    B64.decode(s.trim_end_matches('=')).ok()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    // ASCII 가 아니면 글자 경계가 2바이트 단위가 아니다 — 자르다 멈추지 않게 먼저 거른다(바깥에서 온 글: 저장 파일의 서명 칸 등)
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("OS 난수를 얻지 못함");
    b
}

/// 방 번호 = b64url(SHA-256("conoti-relay-room/1" ‖ secret)[0..16]) — 서버와 같은 계산
pub fn room_of(secret: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"conoti-relay-room/1");
    h.update(secret);
    b64(&h.finalize()[..16])
}

// ── 비밀값(데이터 폴더의 본인 전용 파일) ────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Default)]
struct IdentityJson {
    v: u32,
    key: String,
    secret: String,
    #[serde(default)]
    psks: HashMap<String, String>,
}

#[derive(Clone)]
pub struct Identity {
    pub key: [u8; 32],
    pub public: [u8; 32],
    pub secret: [u8; 32],
    pub psks: HashMap<String, [u8; 32]>,
}

fn identity_path() -> std::path::PathBuf {
    crate::paths::data_dir().join(IDENTITY_FILE)
}

fn arr32(v: &[u8]) -> Option<[u8; 32]> {
    v.try_into().ok()
}

impl Identity {
    /// 파일에서 읽고, 없으면 새로 만들어 저장한다.
    pub fn load_or_create() -> Result<Identity, String> {
        match std::fs::read_to_string(identity_path()) {
            Ok(raw) => {
                let j: IdentityJson = serde_json::from_str(&raw).map_err(|_| "폰 연결 정보 파일이 손상됨".to_string())?;
                let key = unb64(&j.key).and_then(|v| arr32(&v)).ok_or("키 형식 오류")?;
                let secret = unb64(&j.secret).and_then(|v| arr32(&v)).ok_or("비밀 형식 오류")?;
                let psks = j
                    .psks
                    .iter()
                    .filter_map(|(pid, p)| Some((pid.clone(), unb64(p).and_then(|v| arr32(&v))?)))
                    .collect();
                Ok(Identity { public: crypto::public_of(&key)?, key, secret, psks })
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let kp = crypto::generate_keypair()?;
                let id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
                id.save()?;
                Ok(id)
            }
            Err(err) => Err(format!("폰 연결 정보를 읽지 못함: {err}")),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if cfg!(test) {
            return Ok(()); // 시험은 실제 데이터 폴더를 건드리지 않는다
        }
        let j = IdentityJson {
            v: 1,
            key: b64(&self.key),
            secret: b64(&self.secret),
            psks: self.psks.iter().map(|(k, v)| (k.clone(), b64(v))).collect(),
        };
        let body = serde_json::to_string(&j).map_err(|e| e.to_string())?;
        let path = identity_path();
        if let Some(dir) = path.parent() {
            crate::paths::ensure_private_dir(dir);
        }
        // 임시 파일을 처음부터 600 으로 만들어 쓰고 바꿔 끼운다(쓰는 도중 남이 읽을 틈 없음)
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).map_err(|e| format!("폰 연결 정보를 저장하지 못함: {e}"))?;
            f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().ok();
        }
        crate::paths::make_private_file(&tmp);
        std::fs::rename(&tmp, &path).map_err(|e| format!("폰 연결 정보를 저장하지 못함: {e}"))
    }

    pub fn room(&self) -> String {
        room_of(&self.secret)
    }
}

// ── 기기 ─────────────────────────────────────────────────────────────────────

/// 기기 한 대. `can_reply`·`can_manage`·`can_schedule` 는 **실효 권한**(접속 중 rpc·hello 가 쓰는 값, 요청마다 다시 계산)이다 —
/// QR 기기는 저장한 열 그대로, 계정 기기는 허가증 상한·종류 확정·서버 보류·스위치로 더 낮아진다(`grants::effective`).
/// 저장한 값(PC 사람이 정한 것)은 `stored`·`level`.
#[derive(Serialize, Clone, Debug)]
pub struct Device {
    pub pid: String,
    pub name: String,
    #[serde(skip)]
    pub phone_pub: String,
    pub can_reply: bool,
    /// 폰에서 세션 관리(보관함 보기·보관·고정·기록에서 지우기) 허용
    pub can_manage: bool,
    /// 폰에서 예약 전송을 만들기·고치기·취소·처리(0.10.0, 기본 끔)
    pub can_schedule: bool,
    pub created_at: String,
    pub last_seen: Option<String>,
    #[serde(skip)]
    pub ticket: Option<String>,
    #[serde(skip)]
    pub acct: Option<String>,
    // ── v15(0.12.0) — 화면 표시용 ──
    /// 저장한 세 열
    pub stored: grants::Flags,
    /// 저장한 단계(세 열의 내림)
    pub level: grants::Level,
    /// 세 열이 단계로 딱 맞지 않는 옛 조합(예: 답 0·관리 1)
    pub custom: bool,
    /// 실효 단계
    pub eff_level: grants::Level,
    pub origin: grants::Origin,
    pub kind: grants::Kind,
    pub kind_confirmed: bool,
    /// 기기·서버가 알린 종류(표시만 — 미리 고르지 않는다)
    pub kind_hint: Option<grants::Kind>,
    pub can_approve: bool,
    /// 기기 관리 권한을 지금 쓸 수 있나(종류 확정·실효 manage·보류 아님)
    pub approve_active: bool,
    pub approved_by: Option<String>,
    pub approved_by_name: Option<String>,
    /// 승인한 기기의 상태: held(보류) · removed(해제됨) — 그래서 이 기기를 보기만으로 낮췄다(PC 확인 대기)
    pub approver_state: Option<&'static str>,
    /// 이 기기가 원격 승인으로 들인 기기 수(해제 때 "함께 해제할까요?")
    pub children: usize,
    pub server_hold: bool,
    pub hold_reason: Option<String>,
    pub hold_at: Option<String>,
    /// 마지막 경로(relay · direct · lan) — 아직 없으면 null
    pub path: Option<String>,
    /// 지금 연결된 경로(relay · direct · lan — 전송 쪽 메모리, `relay_paths`). 연결돼 있지 않으면 null. 화면 명령이 채운다
    pub live_path: Option<String>,
    pub app: Option<String>,
    pub reply_requested_at: Option<String>,
    /// 계정 기기의 "전권 세션 바로 전달"(기본 끔 = 전권·확인 불가 세션이면 PC 확인)
    pub bypass_direct: bool,
    /// 미사용 만료(일) — QR 기기는 없음
    pub expires_days: Option<i64>,
    /// 0.14.0 으로 올라오기 전부터 기기 관리 권한이 있던 기기 — 넓어진 뜻을 아직 확인하지 않음(`grants::widen_pending`)
    pub approve_widened: bool,
}

pub fn devices(conn: &Connection) -> Vec<Device> {
    let all = grants::load_all(conn);
    let widened = grants::widen_pending(conn);
    all.iter()
        .map(|g| {
            let eff = grants::effective(conn, g);
            let level = grants::Level::floor(g.stored);
            Device {
                pid: g.pid.clone(),
                name: g.name.clone(),
                phone_pub: g.phone_pub.clone(),
                can_reply: eff.reply,
                can_manage: eff.manage,
                can_schedule: eff.schedule,
                created_at: g.created_at.clone(),
                last_seen: g.last_seen.clone(),
                ticket: g.ticket.clone(),
                acct: g.acct.clone(),
                stored: g.stored,
                level,
                custom: level.flags() != g.stored,
                eff_level: grants::Level::floor(eff),
                origin: g.origin,
                kind: g.kind,
                kind_confirmed: g.kind_confirmed,
                kind_hint: g.kind_hint(),
                can_approve: g.can_approve,
                approve_active: grants::approve_ok(conn, g),
                approved_by: g.approved_by.clone(),
                approved_by_name: g.approved_by.as_ref().and_then(|b| all.iter().find(|x| &x.pid == b).map(|x| x.name.clone())),
                approver_state: grants::approver_state(&all, g),
                children: all.iter().filter(|x| x.approved_by.as_deref() == Some(g.pid.as_str())).count(),
                server_hold: g.server_hold,
                hold_reason: g.hold_reason.clone(),
                hold_at: g.hold_at.clone(),
                path: g.path.clone(),
                live_path: None,
                app: g.app.clone(),
                reply_requested_at: g.reply_requested_at.clone(),
                bypass_direct: g.origin == grants::Origin::Account && grants::bypass_direct(conn, &g.pid),
                expires_days: grants::idle_limit_days(g),
                approve_widened: widened.contains(&g.pid),
            }
        })
        .collect()
}

/// 기기 하나(실효 권한 포함) — 연결 스레드가 요청마다 부른다
pub fn device(conn: &Connection, pid: &str) -> Option<Device> {
    devices(conn).into_iter().find(|d| d.pid == pid)
}

/// 기기·환경 이름 표준화(`names::standardize` — 허용 창·기기 목록·알림이 같은 규칙)
pub fn clean_name(s: &str) -> String {
    names::standardize(s)
}

/// 기기를 지운다(비밀 파일의 psk 와 DB 행). 그 기기가 보낸 답 기록은 남긴다.
pub fn remove_device(conn: &Connection, shared: &Shared, pid: &str) -> Result<(), String> {
    shared.update_identity(|id| {
        id.psks.remove(pid);
    })?;
    // 이 기기가 걸어 둔 예약은 거둔다 — 연결이 해제된 폰이 만든 무인 실행이 남지 않게
    crate::sched::cancel_device(conn, pid);
    conn.execute("DELETE FROM relay_device WHERE pid = ?1", params![pid]).map_err(|e| e.to_string())?;
    // 기기별 설정(전권 세션 바로 전달)도 남기지 않는다 — 같은 pid 가 다시 생겨도 이어받지 않게
    let _ = conn.execute("DELETE FROM meta WHERE key = ?1", params![format!("remote.bypass_direct.{pid}")]);
    shared.dropped.lock().unwrap_or_else(|e| e.into_inner()).push(pid.to_string());
    shared.wake(); // 중계·직접 통로를 곧바로 닫게
    shared.poke_mirror(); // 계정 기기였으면 서버 미러에 revoked 를 한 번
    Ok(())
}

// ── 페어링 제안 · 허용 대기 ───────────────────────────────────────────────────

pub struct Offer {
    pub s: [u8; 32],
    pub expires: Instant,
    pub used: bool,
    pub uri: String,
    /// 계정에 등록한 PC 의 12자 코드(방법 B) — `s` 를 이 코드에서 만들었다. 단독 PC 는 None(`s` 무작위)
    pub code: Option<String>,
    /// 이 제안에 들어온 시도 수(핸드셰이크 실패·두 번째 hello 등) — 화면이 "다른 기기가 N번 시도했어요"를 보인다.
    /// 자동 폐기는 하지 않는다(방 번호를 아는 누구나 제안을 없앨 수 있게 되므로). 연결 스레드가 올린다
    pub attempts: u32,
}

pub struct Pending {
    pub name: String,
    /// 페어링 확인 코드 — PC 창과 폰 화면에 같은 숫자가 떠야 한다
    pub sas: String,
    /// 이 요청을 한 통로(통로가 사라지면 요청도 치운다)
    pub ch: i64,
    pub requested: Instant,
    /// (허용?, 답 보내기 허용?)
    pub decision: Option<(bool, bool)>,
}

#[derive(Serialize, Clone, Default)]
pub struct Status {
    /// off · connecting · online · error
    pub state: String,
    pub error: Option<String>,
    pub since: Option<String>,
    pub phones_online: usize,
    /// 정상(off·online)에서 벗어난 단조 시각 — 트레이의 끊김 유예(`tray::OFFLINE_AFTER`)를 여기서부터 잰다(`client::set_status` 가 남긴다).
    /// 화면에는 보내지 않는다(단조 시각은 직렬화할 수 없고 필요도 없다).
    #[serde(skip)]
    pub down_since: Option<Instant>,
}

/// UI·수집 스레드와 중계 스레드가 함께 보는 것
pub struct Shared {
    pub status: Mutex<Status>,
    pub offer: Mutex<Option<Offer>>,
    pub pending: Mutex<Option<Pending>>,
    /// 무언가 바뀌었다(폰에 changed 알림) — 올리기만 한다
    pub changed: AtomicU64,
    /// 새 결과(푸시 후보) — 올리기만 한다
    pub finished: AtomicU64,
    /// 예약이 전달되지 못했다는 알림(푸시 후보, 0.10.0) — 올리기만 한다. 푸시는 내용 없이 종류(`k`: sched_held·sched_ready·sched_missed)만 싣는다
    pub sched_alert: AtomicU64,
    /// 그 알림들의 푸시 종류 `k`(sched::PUSH_*) — 푸시가 나갈 때 비운다
    pub sched_kinds: Mutex<Vec<&'static str>>,
    /// 설정이 바뀌었으니 다시 붙어라
    pub kick: AtomicBool,
    /// 지금 중계 연결이 자동 다시 붙기인가(끊긴 뒤·자동 다시 묶기·서버 신호 `env_reactivated` 뒤 — 앱 시작·사람이 건 다시 붙기 `kick` 은 아님). 연결 스레드가 붙기 전에
    /// 적고, 계정에 묶이면 첫 권한 미러를 흩을지 정하는 데만 쓴다([`Shared::mirror_bound`])
    redial_auto: AtomicBool,
    /// 지운 기기·서버 보류한 기기 — 열린 통로(중계·직접)를 닫는다
    pub dropped: Mutex<Vec<String>>,
    /// 파일에서 한 번만 읽어 둔다
    identity: Mutex<Option<Identity>>,
    // ── 0.12.0 승인·권한(grants · approve) ──
    /// 허용 창 결정의 나머지(단계·종류). `pending.decision` 튜플은 옛 모양 그대로 두고, 연결 스레드가 새 기기 행을 만들 때 이것을 쓴다
    pub pair_grant: Mutex<Option<grants::PairGrant>>,
    /// 허용 창에 보일 연결 요청의 사정(힌트·출처·나라) — 연결 스레드가 채운다
    pub pair_ctx: Mutex<Option<approve::PairContext>>,
    /// 허용 창(페어링·claim·환경 등록) 시간당 10번
    pub windows: Mutex<grants::WindowLog>,
    /// 방법 C 의 묶인 제안(PC 전체 3개, 120초)
    pub bound: Mutex<Vec<approve::BoundOffer>>,
    /// claim 허용 대기(한 번에 하나)
    pub claim: Mutex<Option<approve::PendingClaim>>,
    /// 폰 경유 환경 등록 확인 대기
    pub enroll: Mutex<Option<approve::PendingEnroll>>,
    /// 단계가 낮아진 기기 — 전송 쪽이 그 기기의 **직접 통로**를 닫는다(R6). 중계 통로는 요청마다 실효 권한을 다시 계산하므로 그대로 둔다
    pub demoted: Mutex<Vec<String>>,
    /// 화면에 알릴 일(허용 창 띄우기·원격 기기 관리 알림) — 앱이 켤 때 건다
    ui: Mutex<Option<UiHook>>,
    /// 중계 스레드의 사건 채널(연결돼 있을 때만) — 값을 올린 뒤 [`Shared::wake`] 로 깨운다(설계 §7-2, 0.5초 폴링 대신)
    inbound: Mutex<Option<std::sync::mpsc::Sender<transport::Inbound>>>,
    /// 전송 계층 상태 — 기기별 경로(`relay_paths`)·서버 정보·재전송 기억·직접 연결 시도
    pub net: Mutex<transport::Net>,
    /// 허가증 검증(설계 §6-4) — **계정 연결이 바꿔 끼운다**. 기본은 모든 허가증 거절(`approve::NoAccount`):
    /// 페어링 hello 의 허가증 · 계정 기기 접속 hello · `permit_refresh` · `claim` · 묶인 제안(방법 C)이 모두 이것만 부른다
    permits: Mutex<Arc<dyn approve::PermitCheck + Send + Sync>>,
    /// 코노티 계정 연결(`account.json`·환경 토큰·host `env_auth`). 앱이 켤 때 건다 — 없으면(시험·단독) 중계는 v1 바이트 그대로
    account: Mutex<Option<Arc<account::Account>>>,
    /// PC → 서버 권한 미러(`mirror.rs`). 앱이 켤 때 건다 — 없으면(시험·단독) 깨우기는 아무 일도 하지 않는다
    mirror: Mutex<Option<Arc<mirror::Mirror>>>,
    // ── 세션 스킬의 화면 옮기기(`session_cli.rs` — RELAY.md §4-5) ──
    /// 지금 인사를 마친 기기(pid) → 그 기기가 `focus1` 능력을 알렸나. 연결 스레드가 채우고(바뀔 때만) 연결이 끝나면 비운다
    pub phones: Mutex<HashMap<String, bool>>,
    /// 보낼 `{"ev":"focus"}` — 명령 스풀 처리(수집 스레드)가 넣고 연결 스레드가 그 기기 통로로만 보낸다
    pub focus_out: Mutex<Vec<FocusEvent>>,
    /// 폰의 세션 목록·정리·되돌리기(`sess_rpc` — RELAY.md §4-6) 요청 횟수 기억(기기마다 10초 12건 · 쓰기는 PC 전체 2초에 한 번)
    pub sess_limit: Mutex<sess_rpc::Limit>,
    /// 폰의 음성 대화 받아쓰기(`voice_rpc` — RELAY.md §4-7) 요청 횟수 기억(기기마다 10초 40건)
    pub voice_limit: Mutex<voice_rpc::Limit>,
    // ── 폰의 이미지 위임 허용·거부(`img_rpc` — RELAY.md §4-9) ──
    /// 이미지 요청 푸시 후보(새 대기 · 만료 5분 전) — 올리기만 한다. 이미지 스레드가 올리고 연결 스레드가 받을 기기·간격·하루 상한을 정한다
    pub img_alert: AtomicU64,
    /// 그 푸시 종류(`img_rpc::PUSH_NEW`·`PUSH_REMIND`) — 연결 스레드가 가져갈 때 비운다
    pub img_kinds: Mutex<Vec<&'static str>>,
    /// 요청 횟수 기억(기기마다 10초 20건)
    pub img_limit: Mutex<img_rpc::Limit>,
    // ── 폰의 작업 위임 허용·거부(`dlg_rpc` — RELAY.md §4-10) ──
    /// 작업 위임 요청 푸시 후보 — 위임 스레드가 올리고 연결 스레드가 받을 기기·간격·하루 상한을 정한다
    pub dlg_alert: AtomicU64,
    pub dlg_kinds: Mutex<Vec<&'static str>>,
    pub dlg_limit: Mutex<dlg_rpc::Limit>,
    // ── 폰의 허용 확인·질문 답(`perm_rpc` — RELAY.md §4-11) ──
    /// 허용 확인 푸시 후보(새 대기 · 재알림) — 요청 스레드(`lib.rs` spawn_prompts)가 올리고 연결 스레드가 받을 기기·간격·하루 상한을 정한다
    pub perm_alert: AtomicU64,
    pub perm_kinds: Mutex<Vec<&'static str>>,
    pub perm_limit: Mutex<perm_rpc::Limit>,
    /// 폰이 답한 허용 확인 수 — 요청 스레드가 보고 PC 화면(`prompts-changed`)·배지를 다시 그린다
    pub perm_decided: AtomicU64,
    // ── 폰의 세션 명령(`cmd_rpc` — RELAY.md §4-12) ──
    pub cmd_limit: Mutex<cmd_rpc::Limit>,
    /// 폰의 세션 설정(`ctl_rpc`) 요청 횟수
    pub ctl_limit: Mutex<ctl_rpc::Limit>,
    /// 세션 명령 실행 환경 — 없으면 실제(`slash::RealEnv`). 시험이 가짜로 바꿔 끼운다(실제 claude 를 띄우지 않게)
    pub slash_env: Mutex<Option<Arc<dyn crate::slash::Env>>>,
}

/// 세션 스킬의 화면 옮기기 알림 하나 — **그 말을 보낸 기기 하나에만** 간다(RELAY.md §4-5)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusEvent {
    /// 받을 기기(`relay_device.pid`)
    pub pid: String,
    /// 옮겨 갈 세션
    pub sid: String,
    /// 그 기기가 방금 보낸 답의 `rid` — 폰은 자기가 보낸 말일 때만 화면을 옮긴다
    pub rid: String,
}

impl FocusEvent {
    /// 통로에 싣는 글(키 순서 고정: ev · sid · rid)
    pub fn frame(&self) -> String {
        serde_json::json!({"ev": "focus", "sid": self.sid, "rid": self.rid}).to_string()
    }
}

type UiHook = Box<dyn Fn(&str, serde_json::Value) + Send>;

impl Shared {
    pub fn new() -> Arc<Shared> {
        Arc::new(Shared {
            status: Mutex::new(Status { state: "off".into(), ..Default::default() }),
            offer: Mutex::new(None),
            pending: Mutex::new(None),
            changed: AtomicU64::new(0),
            finished: AtomicU64::new(0),
            sched_alert: AtomicU64::new(0),
            sched_kinds: Mutex::new(Vec::new()),
            kick: AtomicBool::new(false),
            redial_auto: AtomicBool::new(false),
            dropped: Mutex::new(Vec::new()),
            identity: Mutex::new(None),
            pair_grant: Mutex::new(None),
            pair_ctx: Mutex::new(None),
            windows: Mutex::new(grants::WindowLog::default()),
            bound: Mutex::new(Vec::new()),
            claim: Mutex::new(None),
            enroll: Mutex::new(None),
            demoted: Mutex::new(Vec::new()),
            ui: Mutex::new(None),
            inbound: Mutex::new(None),
            net: Mutex::new(transport::Net::default()),
            permits: Mutex::new(Arc::new(approve::NoAccount)),
            account: Mutex::new(None),
            mirror: Mutex::new(None),
            phones: Mutex::new(HashMap::new()),
            focus_out: Mutex::new(Vec::new()),
            sess_limit: Mutex::new(sess_rpc::Limit::default()),
            voice_limit: Mutex::new(voice_rpc::Limit::default()),
            img_alert: AtomicU64::new(0),
            img_kinds: Mutex::new(Vec::new()),
            img_limit: Mutex::new(img_rpc::Limit::default()),
            dlg_alert: AtomicU64::new(0),
            dlg_kinds: Mutex::new(Vec::new()),
            dlg_limit: Mutex::new(dlg_rpc::Limit::default()),
            perm_alert: AtomicU64::new(0),
            perm_kinds: Mutex::new(Vec::new()),
            perm_limit: Mutex::new(perm_rpc::Limit::default()),
            perm_decided: AtomicU64::new(0),
            cmd_limit: Mutex::new(cmd_rpc::Limit::default()),
            ctl_limit: Mutex::new(ctl_rpc::Limit::default()),
            slash_env: Mutex::new(None),
        })
    }

    /// 지금 연결된 기기들(연결 스레드 — 바뀔 때만 부른다. 연결이 끝나면 빈 표로)
    pub fn set_phones(&self, phones: HashMap<String, bool>) {
        if let Ok(mut g) = self.phones.lock() {
            *g = phones;
        }
    }

    /// 그 기기가 지금 연결돼 있으면 Some(`focus1` 을 알렸나), 아니면 None
    pub fn phone_focus(&self, pid: &str) -> Option<bool> {
        self.phones.lock().ok().and_then(|g| g.get(pid).copied())
    }

    /// 화면 옮기기 알림을 걸고 연결 스레드를 깨운다(연결이 없으면 다음 연결 때 버린다 — [`Shared::take_focus`])
    pub fn push_focus(&self, ev: FocusEvent) {
        if let Ok(mut g) = self.focus_out.lock() {
            // 쌓이지 않게(초당 1회 제한이 앞에 있다) — 오래된 것부터 버린다
            if g.len() >= 8 {
                g.remove(0);
            }
            g.push(ev);
        }
        self.wake();
    }

    pub fn take_focus(&self) -> Vec<FocusEvent> {
        self.focus_out.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }

    /// 권한 미러를 건다(앱 시작 때 한 번 — `mirror::spawn`)
    pub fn set_mirror(&self, m: Arc<mirror::Mirror>) {
        if let Ok(mut g) = self.mirror.lock() {
            *g = Some(m);
        }
    }

    pub fn mirror(&self) -> Option<Arc<mirror::Mirror>> {
        self.mirror.lock().ok().and_then(|g| g.clone())
    }

    /// 권한 미러를 깨운다(기기 지우기·경로 바뀜·계정 연결·묶임) — 막지 않는다(표시 하나 켜고 신호만). 보낼지는 미러 스레드가 정한다
    pub fn poke_mirror(&self) {
        if let Some(m) = self.mirror() {
            m.poke();
        }
    }

    /// 이번 중계 연결이 자동 다시 붙기인지 적는다(연결 스레드 — 붙기 전에)
    pub fn set_redial_auto(&self, auto: bool) {
        self.redial_auto.store(auto, Ordering::SeqCst);
    }

    /// 계정에 묶였다(`ready` — 이 PC 의 env). 자동 다시 붙기로 묶였으면 첫 미러를 디바운스 + 0~10초 뒤로 흩고(서버 재시작 뒤 몰림 방지),
    /// 앱 시작·사람이 건 다시 붙기(설정·계정 연결·켜기)면 예전처럼 곧바로 깨운다 — 사람의 동작에는 지연을 넣지 않는다
    pub fn mirror_bound(&self) {
        if let Some(m) = self.mirror() {
            if self.redial_auto.load(Ordering::SeqCst) {
                m.bound_after_redial();
            } else {
                m.poke();
            }
        }
    }

    /// 계정 연결을 건다(앱 시작 때 한 번 — `account::Account::install` 이 검증기·meta 를 맞춘다)
    pub fn set_account(&self, a: Arc<account::Account>) {
        if let Ok(mut g) = self.account.lock() {
            *g = Some(a);
        }
    }

    pub fn account(&self) -> Option<Arc<account::Account>> {
        self.account.lock().ok().and_then(|g| g.clone())
    }

    /// 허가증 검증기를 바꿔 끼운다(계정 연결 — 서버 공개키 고정·jti·시계 보정을 가진 `permit::Verifier`, 끊으면 `NoAccount`)
    pub fn set_permit_check(&self, p: Arc<dyn approve::PermitCheck + Send + Sync>) {
        if let Ok(mut g) = self.permits.lock() {
            *g = p;
        }
    }

    /// 지금 허가증 검증기(기본 `NoAccount` — 모두 거절)
    pub fn permit_check(&self) -> Arc<dyn approve::PermitCheck + Send + Sync> {
        self.permits.lock().map(|g| g.clone()).unwrap_or_else(|_| Arc::new(approve::NoAccount))
    }

    /// 단계가 낮아진 기기를 적어 둔다(직접 통로 닫기용) — 중계 스레드를 깨워 곧바로 닫게 한다
    pub fn note_demoted(&self, pids: &[String]) {
        if pids.is_empty() {
            return;
        }
        if let Ok(mut d) = self.demoted.lock() {
            d.extend(pids.iter().cloned());
        }
        self.wake();
    }

    /// 화면 알림 통로를 건다(앱 시작 때 한 번)
    pub fn set_ui(&self, f: UiHook) {
        if let Ok(mut g) = self.ui.lock() {
            *g = Some(f);
        }
    }

    /// 화면에 알린다(통로가 없으면 조용히 넘어간다 — 시험·화면 없는 실행)
    pub fn notify_ui(&self, event: &str, payload: serde_json::Value) {
        if let Ok(g) = self.ui.lock() {
            if let Some(f) = g.as_ref() {
                f(event, payload);
            }
        }
    }

    /// 중계 스레드를 깨운다(바뀜 알림·푸시·기기 해제를 기다리지 않고 처리). 연결돼 있지 않으면 아무 일도 없다
    pub fn wake(&self) {
        if let Ok(g) = self.inbound.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(transport::Inbound::Kick);
            }
        }
    }

    pub(crate) fn set_inbound(&self, tx: Option<std::sync::mpsc::Sender<transport::Inbound>>) {
        if let Ok(mut g) = self.inbound.lock() {
            *g = tx;
        }
    }

    #[cfg_attr(not(feature = "p2p"), allow(dead_code))]
    pub(crate) fn inbound(&self) -> Option<std::sync::mpsc::Sender<transport::Inbound>> {
        self.inbound.lock().ok().and_then(|g| g.clone())
    }

    /// 기기 출처·허가증·보류 판정을 바꿔 끼운다(기본은 v15 기기 행으로 판정하는 [`p2p::GrantGate`])
    #[allow(dead_code)]
    pub fn set_device_gate(&self, gate: Arc<dyn p2p::DeviceGate>) {
        if let Ok(mut n) = self.net.lock() {
            n.gate = gate;
        }
    }

    /// 기기별 지금 연결 경로(기기 목록 배지)
    pub fn paths(&self) -> Vec<transport::PathInfo> {
        self.net.lock().map(|n| n.paths.snapshot()).unwrap_or_default()
    }

    pub fn identity(&self) -> Result<Identity, String> {
        let mut g = self.identity.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(Identity::load_or_create()?);
        }
        Ok(g.clone().unwrap())
    }

    pub fn update_identity(&self, f: impl FnOnce(&mut Identity)) -> Result<Identity, String> {
        let mut g = self.identity.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(Identity::load_or_create()?);
        }
        let id = g.as_mut().unwrap();
        f(id);
        id.save()?;
        Ok(id.clone())
    }

    #[cfg(test)]
    pub fn set_identity_for_test(&self, id: Identity) {
        *self.identity.lock().unwrap() = Some(id);
    }

    pub fn bump_changed(&self) {
        self.changed.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    pub fn bump_finished(&self) {
        self.finished.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    pub fn bump_sched_alert(&self, kinds: Vec<&'static str>) {
        if let Ok(mut k) = self.sched_kinds.lock() {
            k.extend(kinds);
        }
        self.sched_alert.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    /// 이미지 요청 푸시 후보(내용 없음 — 종류만). 쌓이지 않게 같은 종류는 한 번만 간직한다
    pub fn bump_img_alert(&self, kinds: Vec<&'static str>) {
        if let Ok(mut k) = self.img_kinds.lock() {
            for kind in kinds {
                if !k.contains(&kind) {
                    k.push(kind);
                }
            }
        }
        self.img_alert.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    /// 연결 스레드: 모인 이미지 요청 푸시 종류를 가져간다
    pub fn take_img_kinds(&self) -> Vec<&'static str> {
        self.img_kinds.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }

    /// 작업 위임 요청 푸시 후보(내용 없음 — 종류만)
    pub fn bump_dlg_alert(&self, kind: &'static str) {
        if let Ok(mut k) = self.dlg_kinds.lock() {
            if !k.contains(&kind) {
                k.push(kind);
            }
        }
        self.dlg_alert.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    /// 연결 스레드: 모인 작업 위임 푸시 종류를 가져간다
    pub fn take_dlg_kinds(&self) -> Vec<&'static str> {
        self.dlg_kinds.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }

    /// 허용 확인 푸시 후보(내용 없음 — 종류만)
    pub fn bump_perm_alert(&self, kind: &'static str) {
        if let Ok(mut k) = self.perm_kinds.lock() {
            if !k.contains(&kind) {
                k.push(kind);
            }
        }
        self.perm_alert.fetch_add(1, Ordering::SeqCst);
        self.wake();
    }

    /// 연결 스레드: 모인 허용 확인 푸시 종류를 가져간다
    pub fn take_perm_kinds(&self) -> Vec<&'static str> {
        self.perm_kinds.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }
}

/// 기기별 연결 경로 — `[{pid, path: direct|lan|relay|offline, since, last_path?, last_direct_at?}]`.
/// 기기 목록이 `relay_status.devices[].pid` 와 맞춰 경로 배지를 그린다. 앱이 켜진 동안의 기록(메모리)이다.
#[tauri::command]
pub fn relay_paths(shared: tauri::State<'_, Arc<Shared>>) -> Vec<transport::PathInfo> {
    shared.paths()
}

/// 새 페어링 제안을 만든다(앞 제안은 버린다). 돌려주는 값은 QR 에 담을 주소. 단독 PC 모양(화면은 계정 여부를 보고 `new_offer_with`)
#[cfg_attr(not(test), allow(dead_code))]
pub fn new_offer(shared: &Shared, env: &str, id: &Identity) -> String {
    new_offer_with(shared, env, id, None)
}

/// `eid` = 계정에 등록한 환경 id(`approve::account_env`). 있으면 12자 코드 `K` 를 만들어 `s = PBKDF2(K)`(방법 A·B 가 같은 제안)이고
/// QR 에 선택 인자 `&eid=` 를 붙인다(옛 앱은 모르는 인자를 무시한다). 없으면 지금처럼 `s` 무작위.
pub fn new_offer_with(shared: &Shared, env: &str, id: &Identity, eid: Option<&str>) -> String {
    let (s, code) = match eid {
        Some(_) => {
            let k = approve::new_code();
            (approve::code_psk(&k).expect("만든 코드는 늘 정규형"), Some(k))
        }
        None => (random(), None),
    };
    let mut uri = format!("conoti-ai://pair?v=1&e={env}&r={}&k={}&s={}", id.room(), b64(&id.public), b64(&s));
    if let Some(e) = eid {
        uri.push_str("&eid=");
        uri.push_str(e);
    }
    *shared.offer.lock().unwrap_or_else(|e| e.into_inner()) = Some(Offer { s, expires: Instant::now() + OFFER_TTL, used: false, uri: uri.clone(), code, attempts: 0 });
    uri
}

/// QR 을 SVG 로(화면이 그대로 그린다 — 외부 라이브러리·네트워크 없음)
pub fn qr_svg(data: &str) -> Result<String, String> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::M).map_err(|e| e.to_string())?;
    Ok(code.render::<svg::Color>().min_dimensions(240, 240).quiet_zone(true).build())
}

// 계정 연결·허가증 기준값(docs/remote-vectors.json — 서버·폰·웹이 바이트 단위로 대조)
#[cfg(test)]
mod remote_vectors;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_matches_server_derivation() {
        // 서버 tests/test_relay.py 와 같은 계산: sha256(tag ‖ secret)[:16] → b64url(패딩 없음) 22자
        let r = room_of(&[7u8; 32]);
        assert_eq!(r, "wdZ6NJrbdduohAJEELbRqA"); // python: b64url(sha256(b'conoti-relay-room/1'+bytes([7]*32))[:16])
        assert_eq!(r, room_of(&[7u8; 32]));
        assert_ne!(r, room_of(&[8u8; 32]));
    }

    #[test]
    fn hex_roundtrip_and_names() {
        assert_eq!(unhex(&hex(&[0, 255, 16])).unwrap(), vec![0, 255, 16]);
        assert!(unhex("abc").is_none());
        assert!(unhex("짧은").is_none() && unhex("é0").is_none(), "ASCII 가 아니면 None(멈추지 않음)");
        assert_eq!(clean_name("  iPhone\u{0}\n 15 "), "iPhone 15");
        assert_eq!(clean_name(""), names::UNNAMED);
        assert_eq!(clean_name("\u{202E}iPhone"), "iPhone");
    }

    #[test]
    fn account_pc_offer_derives_s_from_code_and_adds_eid() {
        let shared = Shared::new();
        let id = Identity { key: [1; 32], public: [2; 32], secret: [3; 32], psks: HashMap::new() };
        let plain = new_offer(&shared, TEST_ENV, &id);
        assert!(!plain.contains("eid="), "단독 PC 는 지금 모양 그대로");
        assert!(shared.offer.lock().unwrap().as_ref().unwrap().code.is_none());
        let uri = new_offer_with(&shared, "prod", &id, Some("01HZY0000000000000000000AB"));
        assert!(uri.ends_with("&eid=01HZY0000000000000000000AB"));
        let o = shared.offer.lock().unwrap();
        let o = o.as_ref().unwrap();
        let k = o.code.clone().unwrap();
        assert_eq!(approve::code_psk(&approve::display_code(&k)), Some(o.s), "QR 의 s 와 코드가 같은 제안");
        // 옛 앱의 QR 파서가 읽는 값(s 32바이트)은 그대로
        let s_param = uri.split('&').find_map(|kv| kv.strip_prefix("s=")).unwrap();
        assert_eq!(unb64(s_param).unwrap().len(), 32);
    }

    #[test]
    fn relay_vectors_file_is_byte_identical() {
        // 폰 구현이 바이트 단위로 대조하는 기준값(docs/RELAY.md) — 한 바이트라도 바뀌면 옛 폰과 어긋난다. 새 벡터는 새 파일에.
        // Windows CI 체크아웃의 줄바꿈 변환(CRLF)은 내용 변경이 아니므로 LF 로 맞춰 센다(crypto.rs 의 같은 시험과 같은 방식)
        let text = include_str!("../../../docs/relay-vectors.json").replace("\r\n", "\n");
        assert_eq!(hex(&Sha256::digest(text.as_bytes())), "2a56b4fbd07ba170755ec91b87fdc9a13cf5f7219a4d3a4e6e185c2b40e0dfdf");
        // CRLF 로 바뀐 사본도 같은 값으로 센다(Windows 체크아웃 재현)
        let crlf = text.replace('\n', "\r\n");
        assert_ne!(hex(&Sha256::digest(crlf.as_bytes())), "2a56b4fbd07ba170755ec91b87fdc9a13cf5f7219a4d3a4e6e185c2b40e0dfdf");
        assert_eq!(hex(&Sha256::digest(crlf.replace("\r\n", "\n").as_bytes())), "2a56b4fbd07ba170755ec91b87fdc9a13cf5f7219a4d3a4e6e185c2b40e0dfdf");
    }

    fn env_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        c
    }

    /// 오프라인 스위치가 켜져 있으면 폰 연결이 켜져 있어도 연결 스레드가 붙지 않는다 — 설정은 그대로(스위치를 끄면 다시 붙는다)
    #[test]
    fn offline_switch_keeps_relay_thread_off_and_setting_intact() {
        let c = env_db();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        {
            let _off = crate::net_gate::force(true);
            assert!(enabled(&c), "설정은 켜짐 그대로");
            assert!(!wanted(&c), "오프라인 — 붙지 않는다");
        }
        let _on = crate::net_gate::force(false);
        assert!(wanted(&c), "스위치가 꺼져 있으면 지금처럼 붙는다");
        db::set_meta(&c, "relay.enabled", "0").unwrap();
        assert!(!wanted(&c));
        assert_eq!(db::get_meta(&c, "relay.enabled").as_deref(), Some("0"));
    }

    /// 운영 빌드 규칙: 운영 빌드는 어떤 경로로도 개발 서버를 고르지 못한다 — 개발 빌드가 DB 에 남긴 `relay.env=dev` 도 따르지 않고,
    /// 켤 때 그 값만 지운다(폰 연결 켜짐·기기·다른 설정은 그대로)
    #[cfg(not(feature = "dev-server"))]
    #[test]
    fn release_build_never_selects_dev_server() {
        let c = env_db();
        db::set_meta(&c, ENV_META, "dev").unwrap();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        db::set_meta(&c, "relay.push", "0").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('ab', '폰', 'ff', 1, 't')", []).unwrap();
        const { assert!(!DEV_SERVER_BUILD) };
        assert_eq!(env_of(&c), "prod", "meta 가 dev 여도 운영");
        assert_eq!(host("dev"), PROD_HOST, "개발 이름을 받아도 운영 주소");
        assert_eq!(host(&env_of(&c)), PROD_HOST);
        assert!(env_allowed("prod") && !env_allowed("dev") && !env_allowed("DEV") && !env_allowed(""));
        assert!(forget_dev_env(&c), "남은 개발 서버 선택을 지운다");
        assert_eq!(db::get_meta(&c, ENV_META), None);
        assert_eq!(db::get_meta(&c, "relay.enabled").as_deref(), Some("1"), "폰 연결 켜짐은 그대로");
        assert_eq!(db::get_meta(&c, "relay.push").as_deref(), Some("0"));
        assert_eq!(devices(&c).len(), 1, "연결한 기기는 그대로");
        assert!(!forget_dev_env(&c), "두 번째는 할 일이 없다");
        // 운영 값·낯선 값
        db::set_meta(&c, ENV_META, "prod").unwrap();
        assert!(!forget_dev_env(&c));
        assert_eq!(db::get_meta(&c, ENV_META).as_deref(), Some("prod"));
        db::set_meta(&c, ENV_META, "staging").unwrap();
        assert_eq!(env_of(&c), "prod");
        assert!(forget_dev_env(&c));
        // 페어링 QR 도 운영 이름표(화면은 env_of 를 넘긴다)
        let shared = Shared::new();
        let id = Identity { key: [1; 32], public: [2; 32], secret: [3; 32], psks: HashMap::new() };
        assert!(new_offer(&shared, &env_of(&c), &id).contains("&e=prod&"));
    }

    /// 내부 시험 빌드(`--features dev-server`)는 지금처럼 DB 값을 따라 개발 서버로 붙고, 켤 때 지우지 않는다
    #[cfg(feature = "dev-server")]
    #[test]
    fn dev_server_build_follows_saved_choice() {
        let c = env_db();
        const { assert!(DEV_SERVER_BUILD) };
        assert_eq!(env_of(&c), "prod", "기본은 운영");
        db::set_meta(&c, ENV_META, "dev").unwrap();
        assert_eq!(env_of(&c), "dev");
        assert_eq!(host("dev"), DEV_HOST);
        assert_eq!(host("prod"), PROD_HOST);
        assert!(env_allowed("dev") && env_allowed("prod") && !env_allowed("staging"));
        assert!(!forget_dev_env(&c));
        assert_eq!(env_of(&c), "dev");
    }

    #[test]
    fn qr_renders() {
        let svg = qr_svg("conoti-ai://pair?v=1&e=dev&r=AAAA&k=BBBB&s=CCCC").unwrap();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"));
    }
}
