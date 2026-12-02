//! 새 기기 승인 경로의 PC 쪽 상태(docs/RELAY.md §7-3) — 모두 기존 페어링(mode 0x01)을 다시 쓴다.
//!
//! - 방법 A(QR)·B(PC 화면의 12자 코드): 계정에 등록한 PC 는 페어링 비밀 `s` 를 코드 `K` 에서 PBKDF2 로 만든다 — QR 과 코드가 같은 제안이다.
//!   서버가 PC 에 직접 붙어 받은 msg2 로 `K` 를 대입하려면 2^60 × 10만 회 — 제안 수명 5분·1회 안에 불가능.
//! - 방법 C: 기기 관리 권한이 살아 있는 기기(D)가 새 기기의 QR 을 찍어 **묶인 제안**(새 기기 키 고정, 120초, PC 전체 3개)을 받는다.
//!   들어온 기기는 늘 보기만 · 종류 미확정 · `approved_by = D`(D 를 해제·보류하면 연쇄로 낮춘다).
//! - claim: 옛 QR 기기를 계정 기기로 — PC 허용 창에서 사람이 종류를 확정하고 단계를 고른다(자동 처리 없음).
//!
//! 허가증 검증·계정 연결은 이 모듈 밖(`PermitCheck` 를 구현하는 쪽)이 한다. 네트워크 호출은 여기 없다.

// 연결 스레드·계정 연결이 부르는 인터페이스 — 그 연결이 붙기 전 판의 본 빌드에서는 쓰이지 않는 것이 있다(시험은 모두 쓴다)
#![cfg_attr(not(test), allow(dead_code))]

use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::grants::{self, Grant, Kind, Level, Origin, RpcErr};
use crate::db;

// ── 코드 K(방법 B) ──────────────────────────────────────────────────────────

/// Crockford base32 12자 = 60비트
pub const CODE_LEN: usize = 12;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_SALT: &[u8] = b"conoti-ai-offer/1";
pub const CODE_ROUNDS: u32 = 100_000;

pub fn new_code() -> String {
    let b: [u8; 8] = super::random();
    let v = u64::from_be_bytes(b) >> 4; // 60비트
    (0..CODE_LEN).rev().map(|i| ALPHABET[((v >> (i * 5)) & 31) as usize] as char).collect()
}

/// 화면 표시 "ABCD-EFGH-JKMN"
pub fn display_code(code: &str) -> String {
    code.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// 사람이 친 코드 → 정규형(대문자 · I/L→1 · O→0 · 하이픈·공백 제거). 12자 Crockford 가 아니면 None
pub fn normalize_code(s: &str) -> Option<String> {
    let mut out = String::with_capacity(CODE_LEN);
    for ch in s.chars() {
        if !ch.is_ascii() {
            return None;
        }
        let c = match ch.to_ascii_uppercase() {
            '-' | ' ' => continue,
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        if !ALPHABET.contains(&(c as u8)) {
            return None;
        }
        out.push(c);
        if out.len() > CODE_LEN {
            return None;
        }
    }
    (out.len() == CODE_LEN).then_some(out)
}

/// 코드 → 페어링 비밀 `s` = PBKDF2-HMAC-SHA256(정규형, "conoti-ai-offer/1", 100,000회, 32B)
pub fn code_psk(code: &str) -> Option<[u8; 32]> {
    let n = normalize_code(code)?;
    let mut out = [0u8; 32];
    pbkdf2_sha256(n.as_bytes(), CODE_SALT, CODE_ROUNDS, &mut out);
    Some(out)
}

/// PBKDF2-HMAC-SHA256(RFC 8018) — 새 의존성 없이 sha2 로
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) {
    let mut key = [0u8; 64];
    if password.len() > 64 {
        key[..32].copy_from_slice(&Sha256::digest(password));
    } else {
        key[..password.len()].copy_from_slice(password);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner0 = Sha256::new();
    inner0.update(ipad);
    let mut outer0 = Sha256::new();
    outer0.update(opad);
    let mac = |parts: &[&[u8]]| -> [u8; 32] {
        let mut h = inner0.clone();
        for p in parts {
            h.update(p);
        }
        let mut o = outer0.clone();
        o.update(h.finalize());
        o.finalize().into()
    };
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let mut u = mac(&[salt, &(i as u32 + 1).to_be_bytes()]);
        let mut t = u;
        for _ in 1..rounds {
            u = mac(&[&u]);
            for k in 0..32 {
                t[k] ^= u[k];
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// 이 PC 가 계정에 등록한 환경 id(ULID) — 계정 연결 쪽이 `remote.env_id` 에 남긴다. 없으면 단독 PC
pub fn account_env(conn: &Connection) -> Option<String> {
    db::get_meta(conn, "remote.env_id").filter(|e| e.len() == 26 && e.bytes().all(|b| ALPHABET.contains(&b.to_ascii_uppercase())))
}

// ── 허가증(검증은 밖에서) ────────────────────────────────────────────────────

#[allow(dead_code)] // 연결 스레드·계정 연결이 부르는 인터페이스(아직 연결 전)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Link,
    Connect,
    Claim,
}

/// 검증을 통과한 허가증에서 PC 가 쓰는 값
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PermitInfo {
    pub cid: String,
    /// 허가증의 계정(hex16) — 검증한 쪽이 PC 가 묶인 계정과 같은지 이미 보았다. 여기서도 한 번 더 본다
    pub acct: String,
    /// 서버 상한(낮추기 전용)
    pub cap: Level,
    pub p2p: bool,
    /// 서버가 알린 종류 — 힌트(미리 고르지 않는다)
    pub ck: Option<Kind>,
    /// 서버가 알린 나라·이름 — "서버가 알린 값"으로만 표시
    pub cc: Option<String>,
    pub nm: Option<String>,
}

/// 허가증 검증(서명·수명·대상·용도·jti — 설계 §6-4). 용도별 cid: Link 는 보지 않음(승인 때 저장) · **Claim 은 기기 cid 가 없어야**
/// (QR 기기만) · Connect 는 기기 cid 와 같아야. 실패해도 `server_hold` 는 바꾸지 않는다(R2)
pub trait PermitCheck {
    fn check(&self, raw: &str, purpose: Purpose, remote_static: &[u8; 32], device_cid: Option<&str>) -> Result<PermitInfo, String>;
    /// 서버 시각 오프셋(`ready.now` − 이 PC 시각, 초) — 시계 창을 서버 시각으로 맞춘다(실제 검증기 `permit::Verifier` 만 쓴다)
    fn observe_server_time(&self, _offset_s: Option<i64>) {}
}

/// 계정 연결 전 — 모든 허가증 거절
#[allow(dead_code)] // 연결 스레드·계정 연결이 부르는 인터페이스(아직 연결 전)
pub struct NoAccount;

impl PermitCheck for NoAccount {
    fn check(&self, _: &str, _: Purpose, _: &[u8; 32], _: Option<&str>) -> Result<PermitInfo, String> {
        Err("이 PC 는 코노티 계정에 연결돼 있지 않습니다".into())
    }
}

/// 시험 전용 허가증 검증기 — `tp1.<cid>.<cap>.<p2p 0|1>.<acct>` 꼴만 통과(서명 없음). 실제 형식(`cp1.`)·서명·jti·시계는 d3.
/// 용도별 cid 규칙(§6-4)은 실제와 같이 본다: connect 는 기기 cid 와 같아야, claim 은 기기 cid 가 없어야
#[cfg(test)]
pub(crate) struct TestPermits;

#[cfg(test)]
impl PermitCheck for TestPermits {
    fn check(&self, raw: &str, purpose: Purpose, _: &[u8; 32], device_cid: Option<&str>) -> Result<PermitInfo, String> {
        let f: Vec<&str> = raw.split('.').collect();
        if f.len() != 5 || f[0] != "tp1" {
            return Err("허가증 형식".into());
        }
        match purpose {
            Purpose::Connect if device_cid != Some(f[1]) => return Err("허가증의 기기가 다름".into()),
            Purpose::Claim if device_cid.is_some() => return Err("이미 계정 기기".into()),
            _ => {}
        }
        Ok(PermitInfo { cid: f[1].into(), acct: f[4].into(), cap: Level::parse(f[2]).ok_or("cap")?, p2p: f[3] == "1", ck: None, cc: None, nm: None })
    }
}

/// 시험 허가증 하나(시험 계정 `grants::tests::ACCT`)
#[cfg(test)]
pub(crate) fn test_permit(cid: &str, cap: &str, p2p: bool) -> String {
    format!("tp1.{cid}.{cap}.{}.{}", p2p as u8, grants::tests::ACCT)
}

/// 페어링 hello(방법 A·B)의 출처를 정한다. 허가증이 없으면 QR 기기. 계정 PC 에서 허가증이 있는데 검증에 실패하면
/// **`permit` 으로 거절**(조용히 QR 기기로 낮추지 않는다 — 클라이언트가 사람에게 묻고 허가증 없이 다시 온다).
/// 단독 PC 는 허가증을 보지 않는다(QR 기기).
pub fn pair_origin(conn: &Connection, hello: &Value, remote_static: &[u8; 32], permits: &dyn PermitCheck) -> Result<Option<PermitInfo>, RpcErr> {
    let Some(raw) = hello.get("permit").and_then(Value::as_str) else { return Ok(None) };
    if account_env(conn).is_none() {
        return Ok(None);
    }
    let info = permits.check(raw, Purpose::Link, remote_static, None).map_err(|e| ("permit", e))?;
    // 계정 기기로 들어와도 접속할 수 없는 경우는 지금 거절한다(사람이 QR 기기로 다시 고르게 — R5)
    if !grants::switch_on(conn, grants::ACCOUNT_SWITCH) {
        return Err(("permit", "PC 에서 계정 기기 접속을 꺼 두었습니다".into()));
    }
    if grants::bound_acct(conn).as_deref() != Some(info.acct.as_str()) {
        return Err(("permit", "이 PC 의 계정이 아닌 허가증입니다".into()));
    }
    // 같은 계정 클라이언트가 이미 연결돼 있으면 두 번째 행을 만들지 않는다 — 허용 창을 띄우기 전에 알린다
    if grants::cid_taken(conn, &info.cid, None) {
        return Err(("permit", grants::CID_TAKEN.into()));
    }
    Ok(Some(info))
}

/// 허용 창의 "계정 일치"(`PairContext::account_match`) — 기기가 알린 계정(hello `acct`, 폰이 스스로 알리는 값)과 이 PC 가 묶인 계정(meta).
/// 둘 다 알면 같은지(허가증이 통과했어도 기기가 다른 계정을 알리면 거짓 — 경고가 뜬다), 하나라도 모르면 통과한 허가증이 있을 때만 참
/// (서버가 이 PC 계정임을 서명했다), 그 밖은 None(모름 — 경고 없음). 표시용이다: 권한 판단에 쓰지 않는다
pub fn account_match(device: Option<&str>, pc: Option<&str>, permit_ok: bool) -> Option<bool> {
    match (device, pc) {
        (Some(d), Some(p)) => Some(d.eq_ignore_ascii_case(p)),
        _ => permit_ok.then_some(true),
    }
}

/// 허용 창에 보일 연결 요청의 사정(연결 스레드가 채운다). 힌트는 표시만 하고 미리 고르지 않는다
#[derive(Clone, Debug, Default, Serialize)]
pub struct PairContext {
    pub sas: String,
    /// qr · account
    pub origin: String,
    /// 기기가 알린 값(hello.app) · 서버가 알린 값(허가증 ck)
    pub kind_hint_device: Option<Kind>,
    pub kind_hint_server: Option<Kind>,
    pub app: Option<String>,
    pub country: Option<String>,
    pub server_name: Option<String>,
    /// 기기가 알린 계정이 이 PC 의 계정과 같은가(모르면 None)
    pub account_match: Option<bool>,
    /// 이름에 보이지 않는 글자가 있어 지웠나
    pub name_altered: bool,
    /// 통과한 허가증(계정 기기로 들어올 때) — 새 기기 행에 cid·검증된 계정을 남길 때 쓴다. 화면에는 보내지 않는다
    #[serde(skip)]
    #[allow(dead_code)] // 연결 스레드가 새 기기 행을 만들 때 읽는다(아직 연결 전)
    pub permit: Option<PermitInfo>,
}

// ── 묶인 제안(방법 C) ────────────────────────────────────────────────────────

pub const BOUND_TTL: Duration = Duration::from_secs(120);
/// PC 전체에 동시에 있을 수 있는 묶인 제안 수
pub const BOUND_MAX: usize = 3;

#[allow(dead_code)] // 연결 스레드·계정 연결이 부르는 인터페이스(아직 연결 전)
#[derive(Clone, Debug)]
pub struct BoundOffer {
    /// mode 0x01 의 pid 자리에 오는 번호(0 이 아님)
    pub id: [u8; 16],
    pub s: [u8; 32],
    /// 새 기기의 Noise 정적 공개키 — 핸드셰이크 뒤 상대 키가 이것이어야 한다
    pub cpk: [u8; 32],
    pub kind_hint: Option<Kind>,
    pub name: String,
    pub want_reply: bool,
    /// 제안을 받은 기기(D)
    pub by: String,
    pub expires: Instant,
}

fn bad(m: &str) -> RpcErr {
    ("bad_request", m.to_string())
}

/// rpc `offer_bind {cpk, kind?, name, want_reply?}` → `{offer_id, s, exp}`. 기기 관리 권한이 살아 있는 기기만 · `remote.link` 켬 ·
/// 폰 답 받기 멈춤 아님 · PC 전체 3개까지. 들어올 기기는 늘 보기만이고 `want_reply` 는 PC 대기 요청으로만 남는다
pub fn offer_bind(conn: &Connection, shared: &super::Shared, caller: &str, p: &Value, now: Instant, wall: DateTime<Utc>) -> Result<Value, RpcErr> {
    let me = grants::admin_caller(conn, caller)?;
    if !grants::switch_on(conn, grants::LINK_SWITCH) {
        return Err(("rejected", "PC 에서 원격으로 새 기기 들이기를 꺼 두었습니다".into()));
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(("rejected", "PC 에서 폰 답 받기를 멈춤 — 새 기기 들이기도 멈춘다".into()));
    }
    let cpk: [u8; 32] = p
        .get("cpk")
        .and_then(Value::as_str)
        .and_then(super::unb64)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| bad("cpk"))?;
    let name = super::names::standardize(p.get("name").and_then(Value::as_str).unwrap_or(""));
    let kind_hint = Kind::chosen(p.get("kind").and_then(Value::as_str));
    let want_reply = p.get("want_reply").and_then(Value::as_bool).unwrap_or(false);
    let mut list = shared.bound.lock().map_err(|_| ("internal", "잠금".to_string()))?;
    list.retain(|b| b.expires > now);
    if list.iter().any(|b| b.cpk == cpk) {
        return Err(("rejected", "이 기기에 대한 제안이 이미 있습니다".into()));
    }
    if list.len() >= BOUND_MAX {
        return Err(("rejected", "새 기기 제안이 이미 3개 있습니다 — 잠시 뒤 다시".into()));
    }
    let mut id: [u8; 16] = super::random();
    if id == [0u8; 16] {
        id[15] = 1;
    }
    let s: [u8; 32] = super::random();
    list.push(BoundOffer { id, s, cpk, kind_hint, name, want_reply, by: me.pid.clone(), expires: now + BOUND_TTL });
    drop(list);
    shared.notify_ui("relay-remote-admin", json!({"by": me.name, "op": "offer_bind"}));
    Ok(json!({"offer_id": super::b64(&id), "s": super::b64(&s), "exp": wall.timestamp() + BOUND_TTL.as_secs() as i64}))
}

/// 연결 스레드: mode 0x01 의 pid 가 0 이 아니면 묶인 제안을 **꺼내지 않고** 본다 — 첫 메시지를 풀어 상대 정적키가 `cpk` 인지
/// 확인한 뒤에만 `take_bound` 로 꺼낸다(방 번호를 아는 누구나 엉터리 첫 메시지로 제안을 없애지 못하게)
pub fn peek_bound(shared: &super::Shared, id: &[u8; 16], now: Instant) -> Option<BoundOffer> {
    let mut list = shared.bound.lock().ok()?;
    list.retain(|b| b.expires > now);
    list.iter().find(|b| &b.id == id).cloned()
}

/// 연결 스레드: mode 0x01 의 pid 가 0 이 아니면 묶인 제안을 찾는다(한 번만 — 꺼내면 사라진다)
pub fn take_bound(shared: &super::Shared, id: &[u8; 16], now: Instant) -> Option<BoundOffer> {
    let mut list = shared.bound.lock().ok()?;
    list.retain(|b| b.expires > now);
    let i = list.iter().position(|b| &b.id == id)?;
    Some(list.remove(i))
}

/// 연결 스레드: 묶인 제안으로 핸드셰이크·hello 가 끝났다 → 자동 승인(보기만). 확인하는 것: 상대 키 == 제안의 `cpk` ·
/// 승인한 기기가 **지금도** 기기 관리 권한이 있음 · `remote.link` 켬 · 허가증(link) 통과. 새 pid·psk 는 부르는 쪽이 만든다
pub fn admit_bound(
    conn: &Connection,
    shared: &super::Shared,
    offer: &BoundOffer,
    pid_hex: &str,
    remote_static: &[u8; 32],
    hello: &Value,
    permit: Option<&PermitInfo>,
    wall: DateTime<Utc>,
) -> Result<Grant, RpcErr> {
    if remote_static != &offer.cpk {
        return Err(("denied", "제안에 묶인 기기 키가 아닙니다".into()));
    }
    let approver = grants::load(conn, &offer.by).filter(|g| grants::approve_ok(conn, g));
    let Some(approver) = approver else { return Err(("denied", "새 기기를 들인 기기가 더 이상 권한이 없습니다".into())) };
    if !grants::switch_on(conn, grants::LINK_SWITCH) {
        return Err(("denied", "PC 에서 원격으로 새 기기 들이기를 꺼 두었습니다".into()));
    }
    // 제안을 받은 뒤(최대 120초) PC 에서 계정 기기 접속을 끄거나 폰 답 받기를 멈췄으면 들이지 않는다(offer_bind 와 같은 겹)
    if !grants::switch_on(conn, grants::ACCOUNT_SWITCH) {
        return Err(("denied", "PC 에서 계정 기기 접속을 꺼 두었습니다".into()));
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(("denied", "PC 에서 폰 답 받기를 멈춤 — 새 기기 들이기도 멈춘다".into()));
    }
    let Some(permit) = permit else { return Err(("permit", "계정 허가증이 필요합니다".into())) };
    if grants::bound_acct(conn).as_deref() != Some(permit.acct.as_str()) {
        return Err(("permit", "이 PC 의 계정이 아닌 허가증입니다".into()));
    }
    // 같은 계정 클라이언트가 이미 있으면 거절(교체하면 원격 승인이 기존 기기를 해제·낮추는 길이 된다)
    if grants::cid_taken(conn, &permit.cid, None) {
        return Err(("denied", grants::CID_TAKEN.into()));
    }
    let raw_name = hello.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(&offer.name);
    let g = grants::insert_device(
        conn,
        &grants::NewDevice {
            pid: pid_hex,
            name: raw_name,
            phone_pub: &super::hex(remote_static),
            ticket: None,
            acct: hello.get("acct").and_then(Value::as_str).filter(|a| a.len() == 16 && a.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_string),
            app: hello.get("app").and_then(Value::as_str).map(str::to_string),
            origin: Origin::Account,
            cid: Some(permit.cid.clone()),
            permit_acct: Some(permit.acct.clone()),
            kind: None,
            level: Level::View,
            approved_by: Some(offer.by.clone()),
            reply_requested: offer.want_reply,
        },
        wall,
    )
    .map_err(|e| ("internal", e))?;
    grants::record_permit_ok(conn, pid_hex, permit.cap, permit.p2p, &permit.acct, wall).map_err(|e| ("internal", e))?;
    shared.bump_changed();
    // 힌트(기기가 알린 값 · 승인한 기기가 알린 값 · 서버가 알린 값)는 알림 글로만 — 종류는 PC 사람이 나중에 고른다
    shared.notify_ui(
        "relay-device-added",
        json!({"name": g.name, "by": approver.name, "reply_requested": g.reply_requested_at.is_some(),
               "hint_device": g.kind_hint(), "hint_approver": offer.kind_hint, "hint_server": permit.ck}),
    );
    Ok(g)
}

// ── claim(QR 기기 → 계정 기기) ───────────────────────────────────────────────

pub const CLAIM_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Debug)]
pub struct PendingClaim {
    pub pid: String,
    pub name: String,
    pub permit: PermitInfo,
    /// 미리 채울 단계 = 지금 세 열의 내림(예약은 답+예약일 때만, 관리는 셋 다일 때만)
    pub prefill: Level,
    /// 지금 세 열이 단계로 딱 맞지 않아(예: 답 0·관리 1) 미리 채운 단계가 무언가를 끈다 — 허용 창이 "기록 관리는 꺼져요"를 보인다
    pub drops: bool,
    pub requested: Instant,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClaimView {
    pub pid: String,
    pub name: String,
    pub prefill: Level,
    pub cap: Level,
    pub kind_hint: Option<Kind>,
    pub country: Option<String>,
    /// 지금 세 열이 단계로 딱 맞지 않아(예: 답 0·관리 1) 미리 채운 단계가 무언가를 끈다
    pub drops_flags: bool,
    pub waited_sec: u64,
}

/// rpc `claim {permit}` — QR 기기(새 앱)가 계정 기기로 바꾸기를 청한다. PC 허용 창을 띄우고 `{}` (결과는 changed 뒤 hello 로)
pub fn claim(conn: &Connection, shared: &super::Shared, caller: &str, p: &Value, permits: &dyn PermitCheck, now: Instant) -> Result<Value, RpcErr> {
    let g = grants::load(conn, caller).ok_or(("unpaired", "PC 에서 연결이 해제됐습니다".to_string()))?;
    // QR 기기만(cid 가 없어야 — 설계 §6-4)
    if g.origin == Origin::Account || g.cid.is_some() {
        return Err(("rejected", "이미 계정 기기입니다".into()));
    }
    if account_env(conn).is_none() {
        return Err(("rejected", "이 PC 는 코노티 계정에 연결돼 있지 않습니다".into()));
    }
    let raw = p.get("permit").and_then(Value::as_str).ok_or_else(|| bad("permit"))?;
    let remote: [u8; 32] = super::unhex(&g.phone_pub).and_then(|v| v.try_into().ok()).ok_or(("internal", "기기 키".to_string()))?;
    let permit = permits.check(raw, Purpose::Claim, &remote, None).map_err(|e| ("permit", e))?;
    if grants::bound_acct(conn).as_deref() != Some(permit.acct.as_str()) {
        return Err(("permit", "이 PC 의 계정이 아닌 허가증입니다".into()));
    }
    if grants::cid_taken(conn, &permit.cid, Some(&g.pid)) {
        return Err(("rejected", grants::CID_TAKEN.into()));
    }
    {
        let mut c = shared.claim.lock().map_err(|_| ("internal", "잠금".to_string()))?;
        if c.as_ref().is_some_and(|x| now.saturating_duration_since(x.requested) < CLAIM_TTL) {
            return Err(("busy", "다른 요청이 PC 허용을 기다리는 중".into()));
        }
        if !shared.windows.lock().map(|mut w| w.admit(now)).unwrap_or(false) {
            return Err(("rejected", "PC 허용 창을 너무 자주 열었습니다 — 한 시간 뒤 다시".into()));
        }
        let prefill = Level::floor(g.stored);
        *c = Some(PendingClaim { pid: g.pid.clone(), name: g.name.clone(), permit, prefill, drops: prefill.flags() != g.stored, requested: now });
    }
    if let Some(v) = claim_view(shared, now) {
        shared.notify_ui("relay-claim", serde_json::to_value(v).unwrap_or(Value::Null));
    }
    Ok(json!({}))
}

pub fn claim_view(shared: &super::Shared, now: Instant) -> Option<ClaimView> {
    let c = shared.claim.lock().ok()?;
    let x = c.as_ref().filter(|x| now.saturating_duration_since(x.requested) < CLAIM_TTL)?;
    Some(ClaimView {
        pid: x.pid.clone(),
        name: x.name.clone(),
        prefill: x.prefill,
        cap: x.permit.cap,
        kind_hint: x.permit.ck,
        country: x.permit.cc.clone(),
        drops_flags: x.drops,
        waited_sec: now.saturating_duration_since(x.requested).as_secs(),
    })
}

/// PC 허용 창의 결정. 허용하려면 종류를 사람이 골라야 한다(폰·웹·데스크톱). 단계는 미리 채운 값과 달라도 된다(PC 사람)
#[allow(clippy::too_many_arguments)]
pub fn decide_claim(conn: &Connection, shared: &super::Shared, pid: &str, approve: bool, level: Level, kind: Option<Kind>, now: Instant, wall: DateTime<Utc>) -> Result<(), String> {
    // 종류는 사람이 골라야 한다 — 고르지 않은 채 누른 허용은 요청을 남겨 둔 채 되묻는다
    let kind = kind.filter(|k| *k != Kind::Unknown);
    if approve && kind.is_none() {
        return Err("종류(폰·웹·데스크톱)를 고르세요".into());
    }
    let pending = {
        let mut c = shared.claim.lock().map_err(|_| "잠금".to_string())?;
        match c.as_ref() {
            Some(x) if x.pid == pid && now.saturating_duration_since(x.requested) < CLAIM_TTL => c.take(),
            Some(x) if x.pid == pid => {
                *c = None;
                return Err("허용 시간이 지났습니다".into());
            }
            _ => return Err("기다리는 계정 전환 요청이 없습니다".into()),
        }
    };
    let Some(pc) = pending else { return Err("기다리는 계정 전환 요청이 없습니다".into()) };
    if !approve {
        shared.bump_changed();
        return Ok(());
    }
    let Some(kind) = kind else { return Err("종류(폰·웹·데스크톱)를 고르세요".into()) };
    // 그사이 같은 계정 클라이언트가 다른 행으로 들어왔으면 두 행이 되지 않게 거절(인덱스도 막지만 문구를 분명히)
    if grants::cid_taken(conn, &pc.permit.cid, Some(pid)) {
        return Err(grants::CID_TAKEN.into());
    }
    let f = level.flags();
    let n = conn
        .execute(
            "UPDATE relay_device SET origin = 'account', cid = ?2, permit_acct = ?3, kind = ?4, kind_confirmed = 1,
                    can_reply = ?5, can_schedule = ?6, can_manage = ?7, can_approve = 0
              WHERE pid = ?1 AND origin = 'qr' AND cid IS NULL",
            params![pid, pc.permit.cid, pc.permit.acct, kind.name(), f.reply as i64, f.schedule as i64, f.manage as i64],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("그 기기가 없거나 이미 계정 기기입니다".into());
    }
    grants::record_permit_ok(conn, pid, pc.permit.cap, pc.permit.p2p, &pc.permit.acct, wall)?;
    shared.bump_changed();
    Ok(())
}

// ── 폰 경유 환경 등록(env_enroll) ────────────────────────────────────────────

#[allow(dead_code)] // 연결 스레드·계정 연결이 부르는 인터페이스(아직 연결 전)
#[derive(Clone, Debug)]
pub struct PendingEnroll {
    pub code: String,
    pub by: String,
    pub by_name: String,
    pub requested: Instant,
}

/// rpc `env_enroll {code}` — 기기 관리 권한 기기가 계정 등록 코드를 넘긴다. PC 확인 창("이 PC 를 계정에 등록할까요?")을 띄우고 `{}`.
/// 실제 등록은 계정 연결 쪽이 `take_enroll` 로 코드를 받아 한다. **이미 계정에 연결된 PC 는 `already_linked`** — 확인 창 하나로 다른 계정으로
/// 바뀌지 않게. 계정을 바꾸는 길은 PC 화면의 [연결 끊기] 하나뿐이다
pub fn env_enroll(conn: &Connection, shared: &super::Shared, caller: &str, p: &Value, now: Instant) -> Result<Value, RpcErr> {
    let me = grants::admin_caller(conn, caller)?;
    // 이 DB 의 환경 id(이 서버의 계정) 또는 계정 파일(어느 서버든)이 있으면 연결된 PC
    if account_env(conn).is_some() || shared.account().is_some_and(|a| a.is_linked()) {
        return Err(("already_linked", super::remote_text::ALREADY_LINKED.into()));
    }
    if crate::conoti::flag(conn, "conoti.paused") {
        return Err(("rejected", "PC 에서 폰 답 받기를 멈춤".into()));
    }
    let code = p
        .get("code")
        .and_then(Value::as_str)
        .filter(|c| (4..=64).contains(&c.len()) && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-'))
        .ok_or_else(|| bad("code"))?;
    let mut e = shared.enroll.lock().map_err(|_| ("internal", "잠금".to_string()))?;
    if e.as_ref().is_some_and(|x| now.saturating_duration_since(x.requested) < CLAIM_TTL) {
        return Err(("busy", "다른 요청이 PC 확인을 기다리는 중".into()));
    }
    if !shared.windows.lock().map(|mut w| w.admit(now)).unwrap_or(false) {
        return Err(("rejected", "PC 허용 창을 너무 자주 열었습니다 — 한 시간 뒤 다시".into()));
    }
    *e = Some(PendingEnroll { code: code.to_string(), by: me.pid.clone(), by_name: me.name.clone(), requested: now });
    drop(e);
    // 확인 창의 문구·단추는 한 곳(remote_text)에서 — 화면은 그대로 그린다(허용하면 account::decide_enroll 이 take_enroll 로 코드를 받아 등록)
    let t = super::remote_text::enroll_confirm(&me.name);
    shared.notify_ui("relay-enroll", json!({"by": me.name, "kind": "enroll", "title": t.title, "body": t.body, "actions": t.actions}));
    Ok(json!({}))
}

/// PC 확인 창이 허용하면 코드를 꺼낸다(한 번만). 거절이면 버린다
pub fn take_enroll(shared: &super::Shared, approve: bool, now: Instant) -> Option<PendingEnroll> {
    let mut e = shared.enroll.lock().ok()?;
    let x = e.take()?;
    (approve && now.saturating_duration_since(x.requested) < CLAIM_TTL).then_some(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::grants::tests::{mem, now as wall_now, put, test_shared, ACCT};

    fn hexs(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn pbkdf2_matches_rfc_vectors() {
        // RFC 7914 §11 · 널리 쓰는 PBKDF2-HMAC-SHA256 벡터
        let mut o = [0u8; 32];
        pbkdf2_sha256(b"password", b"salt", 1, &mut o);
        assert_eq!(hexs(&o), "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
        pbkdf2_sha256(b"password", b"salt", 2, &mut o);
        assert_eq!(hexs(&o), "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43");
        pbkdf2_sha256(b"password", b"salt", 4096, &mut o);
        assert_eq!(hexs(&o), "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a");
        let mut long = [0u8; 40];
        pbkdf2_sha256(b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, &mut long);
        assert_eq!(hexs(&long), "348c89dbcbd32b2f32d814b8116e84cf2b17347ebc1800181c4e2a1fb8dd53e1c635518c7dac47e9");
    }

    #[test]
    fn code_is_12_crockford_and_normalizes() {
        for _ in 0..50 {
            let c = new_code();
            assert_eq!(c.len(), CODE_LEN);
            assert_eq!(normalize_code(&c).as_deref(), Some(c.as_str()));
            assert_eq!(normalize_code(&display_code(&c).to_lowercase()).as_deref(), Some(c.as_str()));
        }
        assert_eq!(display_code("ABCDEFGHJKMN"), "ABCD-EFGH-JKMN");
        assert_eq!(normalize_code("abcd-efgh-jkmn").as_deref(), Some("ABCDEFGHJKMN"));
        assert_eq!(normalize_code("ILO0-0000-0000").as_deref(), Some("110000000000"));
        assert!(normalize_code("ABCD-EFGH-JKMU").is_none(), "U 는 Crockford 에 없다");
        assert!(normalize_code("ABCD-EFGH-JKM").is_none(), "11자");
        assert!(normalize_code("ABCD-EFGH-JKMNP").is_none(), "13자");
        assert!(normalize_code("ＡBCD-EFGH-JKMN").is_none(), "전각");
        // 같은 코드면 같은 s, 다른 표기도 같은 s
        assert_eq!(code_psk("abcd efgh jkmn"), code_psk("ABCD-EFGH-JKMN"));
        assert_ne!(code_psk("ABCD-EFGH-JKMN"), code_psk("ABCD-EFGH-JKMP"));
    }

    #[test]
    fn account_env_must_be_ulid() {
        let c = mem();
        assert!(account_env(&c).is_none());
        db::set_meta(&c, "remote.env_id", "x&s=evil").unwrap();
        assert!(account_env(&c).is_none(), "QR 주소에 끼워 넣지 못하게");
        db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        assert!(account_env(&c).is_some());
    }

    struct Fake(Result<PermitInfo, String>);
    impl PermitCheck for Fake {
        fn check(&self, _: &str, purpose: Purpose, _: &[u8; 32], device_cid: Option<&str>) -> Result<PermitInfo, String> {
            if purpose == Purpose::Claim {
                assert!(device_cid.is_none(), "claim 은 cid 를 대조하지 않는다");
            }
            self.0.clone()
        }
    }

    fn permit(cap: Level, ck: Option<Kind>) -> PermitInfo {
        PermitInfo { cid: "CID1".into(), acct: ACCT.into(), cap, p2p: true, ck, cc: Some("KR".into()), nm: None }
    }

    fn admin(c: &Connection, pid: &str) {
        put(c, pid, "qr", (1, 1, 1), "phone", 1);
        c.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = ?1", params![pid]).unwrap();
    }

    #[test]
    fn pairing_hello_with_bad_permit_is_rejected_not_downgraded() {
        let c = mem();
        let k = [7u8; 32];
        let hello = json!({"name": "새 폰", "permit": "cp1.x.y"});
        // 단독 PC: 허가증은 보지 않는다(QR 기기)
        assert_eq!(pair_origin(&c, &hello, &k, &Fake(Err("서명".into()))).unwrap(), None);
        db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        assert_eq!(pair_origin(&c, &hello, &k, &Fake(Err("서명".into()))).unwrap_err().0, "permit");
        assert_eq!(pair_origin(&c, &json!({"name": "옛 폰"}), &k, &Fake(Err("x".into()))).unwrap(), None, "허가증 없는 옛 폰은 그대로");
        assert!(pair_origin(&c, &hello, &k, &Fake(Ok(permit(Level::Manage, Some(Kind::Phone))))).unwrap().is_some());
    }

    #[test]
    fn method_c_bound_offer_rules() {
        let c = mem();
        let shared = test_shared();
        let t0 = Instant::now();
        let cpk = [9u8; 32];
        let body = |k: [u8; 32]| json!({"cpk": crate::relay::b64(&k), "kind": "phone", "name": "\u{202E}새 기기", "want_reply": true});
        // 기기 관리 권한 없는 manage 기기 → 거절
        put(&c, "m", "qr", (1, 1, 1), "phone", 1);
        assert_eq!(offer_bind(&c, &shared, "m", &body(cpk), t0, wall_now()).unwrap_err().0, "rejected");
        admin(&c, "d");
        // 스위치·멈춤
        db::set_meta(&c, grants::LINK_SWITCH, "0").unwrap();
        assert_eq!(offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap_err().0, "rejected");
        db::set_meta(&c, grants::LINK_SWITCH, "1").unwrap();
        db::set_meta(&c, "conoti.paused", "1").unwrap();
        assert_eq!(offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap_err().0, "rejected");
        db::set_meta(&c, "conoti.paused", "0").unwrap();
        let r = offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap();
        let id: [u8; 16] = crate::relay::unb64(r["offer_id"].as_str().unwrap()).unwrap().try_into().unwrap();
        assert_ne!(id, [0u8; 16]);
        // 같은 키 두 번 · PC 전체 3개
        assert_eq!(offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap_err().0, "rejected");
        admin(&c, "d2");
        offer_bind(&c, &shared, "d2", &body([1; 32]), t0, wall_now()).unwrap();
        offer_bind(&c, &shared, "d", &body([2; 32]), t0, wall_now()).unwrap();
        assert_eq!(offer_bind(&c, &shared, "d2", &body([3; 32]), t0, wall_now()).unwrap_err().0, "rejected", "PC 전체 3개");
        // 120초 지나면 자리가 난다
        assert!(offer_bind(&c, &shared, "d2", &body([3; 32]), t0 + Duration::from_secs(121), wall_now()).is_ok());
        let shared = test_shared();
        offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap();
        let o = shared.bound.lock().unwrap()[0].clone();
        assert!(take_bound(&shared, &o.id, t0 + Duration::from_secs(121)).is_none(), "만료");
        offer_bind(&c, &shared, "d", &body(cpk), t0, wall_now()).unwrap();
        let o = shared.bound.lock().unwrap()[0].clone();
        let taken = take_bound(&shared, &o.id, t0).unwrap();
        assert!(take_bound(&shared, &o.id, t0).is_none(), "한 번만");
        let hello = json!({"name": "", "app": "conoti/1.7.0+web"});
        // 다른 키로 온 기기
        assert_eq!(admit_bound(&c, &shared, &taken, "p1", &[8u8; 32], &hello, Some(&permit(Level::Manage, Some(Kind::Phone))), wall_now()).unwrap_err().0, "denied");
        // 허가증 없음
        assert_eq!(admit_bound(&c, &shared, &taken, "p1", &cpk, &hello, None, wall_now()).unwrap_err().0, "permit");
        // 다른 계정의 허가증
        let mut other = permit(Level::Manage, None);
        other.acct = "ffffffffffffffff".into();
        assert_eq!(admit_bound(&c, &shared, &taken, "p1", &cpk, &hello, Some(&other), wall_now()).unwrap_err().0, "permit");
        // 승인한 기기가 그사이 권한을 잃음
        c.execute("UPDATE relay_device SET can_approve = 0 WHERE pid = 'd'", []).unwrap();
        assert_eq!(admit_bound(&c, &shared, &taken, "p1", &cpk, &hello, Some(&permit(Level::Manage, None)), wall_now()).unwrap_err().0, "denied");
        c.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
        let g = admit_bound(&c, &shared, &taken, "p1", &cpk, &hello, Some(&permit(Level::Manage, Some(Kind::Phone))), wall_now()).unwrap();
        // 무엇을 청해도 보기만 · 종류 미확정(힌트만) · 승인자 기록 · 답하기 요청 대기 · 이름 표준화
        assert_eq!((Level::floor(g.stored), g.kind_confirmed, g.kind_hint(), g.approved_by.as_deref(), g.name.as_str()), (Level::View, false, Some(Kind::Web), Some("d"), "새 기기"));
        assert_eq!(g.permit_acct.as_deref(), Some(ACCT));
        assert!(g.reply_requested_at.is_some() && g.origin == Origin::Account && g.cid.as_deref() == Some("CID1"));
        assert_eq!(grants::effective_level(&c, &g), Level::View);
        // 들어온 기기는 다른 기기를 들일 수 없다
        assert_eq!(offer_bind(&c, &shared, "p1", &body([4; 32]), t0, wall_now()).unwrap_err().0, "rejected");
        // 승인자 D 가 보류되면 D 가 들인 기기는 보기만 + PC 확인 대기(연쇄)
        c.execute("UPDATE relay_device SET cid = 'CD' WHERE pid = 'd'", []).unwrap();
        c.execute("UPDATE relay_device SET origin = 'account' WHERE pid = 'd'", []).unwrap();
        grants::hold_by_cid(&c, &shared, "CD", grants::HoldCause::ClientRevoked).unwrap();
        let all = grants::load_all(&c);
        let p1 = grants::load(&c, "p1").unwrap();
        assert_eq!((p1.stored, grants::approver_state(&all, &p1)), (grants::Flags::NONE, Some("held")));
    }

    #[test]
    fn claim_needs_pc_window_and_kind() {
        let c = mem();
        let shared = test_shared();
        let t0 = Instant::now();
        put(&c, "q", "qr", (0, 0, 1), "unknown", 0); // 옛 조합 — 답 0·관리 1
        c.execute("UPDATE relay_device SET phone_pub = ?1 WHERE pid = 'q'", params![hexs(&[5u8; 32])]).unwrap();
        let ok = Fake(Ok(permit(Level::Manage, Some(Kind::Web))));
        assert_eq!(claim(&c, &shared, "q", &json!({"permit": "cp1.a.b"}), &ok, t0).unwrap_err().0, "rejected", "단독 PC");
        db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        assert_eq!(claim(&c, &shared, "q", &json!({"permit": "cp1.a.b"}), &Fake(Err("만료".into())), t0).unwrap_err().0, "permit");
        claim(&c, &shared, "q", &json!({"permit": "cp1.a.b"}), &ok, t0).unwrap();
        let v = claim_view(&shared, t0).unwrap();
        assert_eq!((v.prefill, v.kind_hint), (Level::View, Some(Kind::Web)), "미리 채움 = 내림(관리 1·답 0 → 보기만)");
        // 자동 처리 없음 — 사람이 결정하기 전엔 그대로
        assert_eq!(grants::load(&c, "q").unwrap().origin, Origin::Qr);
        assert_eq!(claim(&c, &shared, "q", &json!({"permit": "cp1.a.b"}), &ok, t0).unwrap_err().0, "busy");
        // 종류를 고르지 않으면 허용 안 됨(힌트로 미리 고르지 않는다) — 요청은 남는다
        assert!(decide_claim(&c, &shared, "q", true, Level::Reply, None, t0, wall_now()).is_err());
        assert!(claim_view(&shared, t0).is_some_and(|v| v.drops_flags));
        decide_claim(&c, &shared, "q", true, Level::Reply, Some(Kind::Phone), t0 + Duration::from_secs(2), wall_now()).unwrap();
        let g = grants::load(&c, "q").unwrap();
        assert_eq!((g.origin, g.kind, g.kind_confirmed, Level::floor(g.stored), g.cid.as_deref()), (Origin::Account, Kind::Phone, true, Level::Reply, Some("CID1")));
        assert!(!g.stored.manage, "관리는 단계에 따라 꺼진다");
        assert_eq!(grants::effective_level(&c, &g), Level::Reply);
        assert_eq!(claim(&c, &shared, "q", &json!({"permit": "cp1.a.b"}), &ok, t0).unwrap_err().0, "rejected", "이미 계정 기기");
        // cid 가 이미 있는 기기(손상·위조 행)는 QR 이라도 claim 불가(설계 §6-4 — cid 가 없어야)
        put(&c, "q2", "qr", (1, 0, 0), "unknown", 0);
        c.execute("UPDATE relay_device SET cid = 'X', phone_pub = ?1 WHERE pid = 'q2'", params![hexs(&[6u8; 32])]).unwrap();
        assert_eq!(claim(&c, &shared, "q2", &json!({"permit": "cp1.a.b"}), &ok, t0 + Duration::from_secs(300)).unwrap_err().0, "rejected");
        // 다른 계정의 허가증
        let mut other = permit(Level::Manage, None);
        other.acct = "ffffffffffffffff".into();
        put(&c, "q3", "qr", (1, 0, 0), "unknown", 0);
        c.execute("UPDATE relay_device SET phone_pub = ?1 WHERE pid = 'q3'", params![hexs(&[7u8; 32])]).unwrap();
        assert_eq!(claim(&c, &shared, "q3", &json!({"permit": "cp1.a.b"}), &Fake(Ok(other)), t0 + Duration::from_secs(300)).unwrap_err().0, "permit");
    }

    #[test]
    fn claim_window_expires_and_is_rate_limited() {
        let c = mem();
        let shared = test_shared();
        db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
        c.execute("UPDATE relay_device SET phone_pub = ?1 WHERE pid = 'q'", params![hexs(&[5u8; 32])]).unwrap();
        let ok = Fake(Ok(permit(Level::Manage, None)));
        let t0 = Instant::now();
        claim(&c, &shared, "q", &json!({"permit": "p"}), &ok, t0).unwrap();
        assert!(decide_claim(&c, &shared, "q", true, Level::Reply, Some(Kind::Phone), t0 + Duration::from_secs(121), wall_now()).is_err(), "2분 지남");
        assert_eq!(grants::load(&c, "q").unwrap().origin, Origin::Qr);
        for i in 1..10 {
            claim(&c, &shared, "q", &json!({"permit": "p"}), &ok, t0 + Duration::from_secs(200 * i)).unwrap();
            decide_claim(&c, &shared, "q", false, Level::View, None, t0 + Duration::from_secs(200 * i + 1), wall_now()).unwrap();
        }
        assert_eq!(claim(&c, &shared, "q", &json!({"permit": "p"}), &ok, t0 + Duration::from_secs(2100)).unwrap_err().0, "rejected", "시간당 10번");
    }

    #[test]
    fn env_enroll_only_for_admins_and_needs_pc() {
        let c = mem();
        let shared = test_shared();
        let t0 = Instant::now();
        put(&c, "m", "qr", (1, 1, 1), "phone", 1);
        assert_eq!(env_enroll(&c, &shared, "m", &json!({"code": "ABCD-1234"}), t0).unwrap_err().0, "rejected");
        admin(&c, "d");
        assert_eq!(env_enroll(&c, &shared, "d", &json!({"code": "a b"}), t0).unwrap_err().0, "bad_request");
        env_enroll(&c, &shared, "d", &json!({"code": "ABCD-1234"}), t0).unwrap();
        assert!(take_enroll(&shared, false, t0).is_none(), "거절하면 버린다");
        env_enroll(&c, &shared, "d", &json!({"code": "ABCD-1234"}), t0).unwrap();
        assert_eq!(take_enroll(&shared, true, t0).unwrap().code, "ABCD-1234");
    }
}
