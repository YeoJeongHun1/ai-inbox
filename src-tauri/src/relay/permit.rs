//! 접속 허가증 — PC 쪽 검증(docs/REMOTE.md §2 · 기준값 `docs/remote-vectors.json`).
//!
//! 서버는 "이 계정의 이 클라이언트 키가 이 환경에 지금 접속을 청한다"는 **필요조건**만 Ed25519 로 서명한다.
//! 기기를 들일지·무엇을 시킬지는 PC 가 자기 허용 목록으로 정한다(`grants`) — 허가증의 `cap`·`p2p` 는 **낮추기에만** 쓴다.
//!
//! ```text
//! permit = "cp1." ‖ b64url(payload) ‖ "." ‖ b64url(Ed25519(sk[kid], "conoti-remote-permit/1" ‖ 0x00 ‖ payload))
//! ```
//! - **받은 바이트 그대로** 검증한다(다시 직렬화하지 않는다). b64url 은 RFC 4648 §5, 패딩 없음 — `=`·`+`·`/`·남는 비트가 0 이 아닌
//!   비정규 인코딩은 거절. payload 는 JSON 객체: 모르는 필드는 무시, **중복 키·타입 틀림·필수 누락은 거절**.
//! - 서버 공개키는 바이너리에 고정(현재 + 회전용 다음 `kid`) — 서버에서 받지 않는다([`KeyRing`]).
//! - 상한은 **payload 768바이트 하나**([`MAX_PAYLOAD`]) — 허가증 전체 글자 상한([`MAX_PERMIT`] = 1,115)은 거기서 도출한다(예전의
//!   전체 1,024자 상한 때문에 payload 는 699바이트까지만 닿았다). 서버는 payload 를 **공백 없는 UTF-8 원문**으로 직렬화한다
//!   (`\u` 이스케이프 금지 — 이모지 40자 이름이 480바이트로 불어난다, docs/REMOTE.md 맨 위 "서버와 맞출 상수").
//! - 시계: 서버 `ready.now` 로 구한 오프셋이 있으면 여유 30초, 없으면 120초. `jti` 는 메모리에 `exp` + 여유까지(최대 4,096개,
//!   가득 차면 거절) — **벽시계와 잠자기 포함 단조 시계가 둘 다 지났을 때만 잊는다**(PC 시계가 앞으로 튀고 오프셋이 다시
//!   맞춰지면 같은 허가증이 다시 통과했다 — `clock.rs`). **PC 를 다시 켜면 비워진다**(그 사이 같은 허가증은 같은 기기 키·환경에 묶여 있어
//!   다른 곳에 못 쓴다 — 설계 T11).
//! - 실패해도 `server_hold` 는 바꾸지 않는다(R2) — 부르는 쪽이 `permit` 오류로 거절·닫기만 한다.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::approve::{PermitCheck, PermitInfo, Purpose};
use super::clock::{Clock, SystemClock};
use super::grants::{Kind, Level};

pub const TAG: &str = "cp1";
/// 서명 입력의 앞머리(뒤에 0x00 한 바이트, 그 뒤 payload 바이트)
pub const SIGN_CONTEXT: &[u8] = b"conoti-remote-permit/1";
/// payload(b64url 을 푼 바이트) 상한 — **정의는 이것 하나**(서버와 바이트 단위로 같다 — docs/REMOTE.md "서버와 맞출 상수")
pub const MAX_PAYLOAD: usize = 768;
/// Ed25519 서명 길이
pub const SIG_LEN: usize = 64;

/// 패딩 없는 b64url 글자 수 = ⌈4n/3⌉
pub const fn b64url_len(n: usize) -> usize {
    (n * 4).div_ceil(3)
}

/// 허가증 전체 글자 상한 — `cp1` + `.` + b64url(768B) + `.` + b64url(64B) = 3 + 1 + 1,024 + 1 + 86 = **1,115**(도출값 — 따로 정하지 않는다).
/// 768바이트 payload 는 통과하고 769바이트는 이 길이 검사(또는 payload 검사)에서 `format` 으로 거절된다
pub const MAX_PERMIT: usize = TAG.len() + 1 + b64url_len(MAX_PAYLOAD) + 1 + b64url_len(SIG_LEN);
const _: () = assert!(MAX_PERMIT == 1115);
pub const MAX_LIFETIME: i64 = 60;
/// 서버 시각 오프셋을 알 때의 시계 여유(초)
pub const SKEW_WITH_OFFSET: i64 = 30;
/// 오프셋을 모를 때(아직 env host `ready.now` 를 못 받음)
pub const SKEW_NO_OFFSET: i64 = 120;
pub const JTI_MAX: usize = 4096;
/// jti 를 잊는 기한에 더하는 여유(창 끝 뒤) — 오프셋 재보정의 정수 초 어긋남(1초)보다 넉넉히
pub const JTI_FORGET_MARGIN_MS: i64 = 2000;
/// 오프셋이 이보다 크면 "이 PC 시계가 틀렸어요"(허가증은 계속 됨)
pub const WRONG_CLOCK_S: i64 = 3600;

/// 거절 사유 — 코드는 rpc 오류 `permit` 의 `msg` 앞머리(`<코드>: …`)·`remote-vectors.json` 의 `expect.reject` 와 같다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    /// 길이·구분·b64url 정규성·JSON(중복 키·타입·필수·값 범위)
    Format,
    /// `v != 1`
    Version,
    /// 고정 공개키에 없는 `kid`
    Kid,
    /// 서명 불일치(변조·다른 키)
    Sig,
    /// `0 < exp − iat ≤ 60` 아님
    Lifetime,
    /// 시계 창 밖(만료·미래 `iat`)
    Expired,
    /// 다른 환경
    Env,
    /// 환경 공개키 해시(`epk`)가 이 PC 의 키가 아님
    EnvKey,
    /// 다른 계정
    Account,
    /// `cpk` 가 Noise 상대 정적키가 아님
    ClientKey,
    /// 용도(`pur`)가 이 자리와 다름
    Purpose,
    /// 용도별 클라이언트 대조 실패(connect: 기기 cid 와 다름 · claim: 이미 cid 가 있는 기기)
    Client,
    /// 이미 본 `jti`(재전송) · `jti` 기억이 가득 참
    Replay,
}

impl Reject {
    pub fn code(self) -> &'static str {
        match self {
            Reject::Format => "format",
            Reject::Version => "version",
            Reject::Kid => "kid",
            Reject::Sig => "sig",
            Reject::Lifetime => "lifetime",
            Reject::Expired => "expired",
            Reject::Env => "env",
            Reject::EnvKey => "env_key",
            Reject::Account => "account",
            Reject::ClientKey => "client_key",
            Reject::Purpose => "purpose",
            Reject::Client => "client",
            Reject::Replay => "replay",
        }
    }

    /// rpc `permit` 오류의 `msg` — `<코드>: <설명>`(클라이언트는 코드로 화면 문구를 고른다)
    pub fn message(self) -> String {
        format!("{}: {}", self.code(), super::remote_text::permit_reject(self))
    }
}

// ── b64url(정규형만) ─────────────────────────────────────────────────────────

/// RFC 4648 §5 · 패딩 없음 · 정규형만. `=`·`+`·`/`·공백·남는 비트가 0 이 아닌 꼴은 None
pub fn b64url_strict(s: &str) -> Option<Vec<u8>> {
    if !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') || s.len() % 4 == 1 {
        return None;
    }
    let v = B64.decode(s).ok()?;
    // 남는 비트가 0 이 아니면 다시 인코딩한 값이 달라진다(라이브러리 설정과 무관하게 한 번 더)
    (B64.encode(&v) == s).then_some(v)
}

pub fn b64url(b: &[u8]) -> String {
    B64.encode(b)
}

// ── 엄격한 JSON(중복 키 거절) ─────────────────────────────────────────────────

struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(Strict)? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            if out.contains_key(&k) {
                return Err(de::Error::custom("중복 키"));
            }
            let v = map.next_value_seed(Strict)?;
            out.insert(k, v);
        }
        Ok(Value::Object(out))
    }
}

/// 중복 키(어느 깊이든)·뒤에 남는 글자·UTF-8 이 아닌 바이트를 거절하는 JSON 해석
pub fn strict_json(bytes: &[u8]) -> Option<Value> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let v = Strict.deserialize(&mut de).ok()?;
    de.end().ok()?;
    Some(v)
}

// ── 허가증 payload ───────────────────────────────────────────────────────────

/// 검증을 통과한 허가증(서명된 payload 의 값)
#[derive(Clone, Debug, PartialEq)]
pub struct Permit {
    pub kid: String,
    pub jti: [u8; 16],
    pub iat: i64,
    pub exp: i64,
    pub acct: String,
    pub env: String,
    pub epk: [u8; 16],
    pub cid: String,
    pub cpk: [u8; 32],
    pub pur: Purpose,
    pub cap: Level,
    pub p2p: bool,
    pub ck: Option<Kind>,
    pub cc: Option<String>,
    pub nm: Option<String>,
}

fn is_ulid(s: &str) -> bool {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    s.len() == 26 && s.bytes().all(|b| ALPHABET.contains(&b))
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn int(m: &Map<String, Value>, k: &str) -> Result<i64, Reject> {
    match m.get(k) {
        Some(Value::Number(n)) if !n.is_f64() => n.as_i64().ok_or(Reject::Format),
        _ => Err(Reject::Format),
    }
}

fn text<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a str, Reject> {
    m.get(k).and_then(Value::as_str).ok_or(Reject::Format)
}

/// 선택 필드: 없으면 None, 있는데 문자열이 아니면(null 포함) 거절
fn opt_text<'a>(m: &'a Map<String, Value>, k: &str) -> Result<Option<&'a str>, Reject> {
    match m.get(k) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(Reject::Format),
    }
}

fn fixed<const N: usize>(s: &str) -> Result<[u8; N], Reject> {
    b64url_strict(s).and_then(|v| v.try_into().ok()).ok_or(Reject::Format)
}

fn purpose(s: &str) -> Option<Purpose> {
    match s {
        "link" => Some(Purpose::Link),
        "connect" => Some(Purpose::Connect),
        "claim" => Some(Purpose::Claim),
        _ => None,
    }
}

/// payload(검증 전) → 값. `v` 를 먼저 본다(새 판이면 `version`), 그 밖의 형식 문제는 `format`
fn parse_payload(payload: &[u8]) -> Result<Permit, Reject> {
    let v = strict_json(payload).ok_or(Reject::Format)?;
    let m = v.as_object().ok_or(Reject::Format)?;
    if int(m, "v")? != 1 {
        return Err(Reject::Version);
    }
    let kid = text(m, "kid")?;
    if kid.is_empty() || kid.len() > 16 || !kid.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(Reject::Format);
    }
    let acct = text(m, "acct")?;
    let env = text(m, "env")?;
    let cid = text(m, "cid")?;
    if !is_hex16(acct) || !is_ulid(env) || !is_ulid(cid) {
        return Err(Reject::Format);
    }
    let p2p = match int(m, "p2p")? {
        0 => false,
        1 => true,
        _ => return Err(Reject::Format),
    };
    let ck = match opt_text(m, "ck")? {
        None => None,
        Some(s @ ("phone" | "web" | "desktop")) => Kind::parse(s),
        Some(_) => return Err(Reject::Format),
    };
    let cc = match opt_text(m, "cc")? {
        None => None,
        Some(s) if s.len() == 2 && s.bytes().all(|b| b.is_ascii_uppercase()) => Some(s.to_string()),
        Some(_) => return Err(Reject::Format),
    };
    let nm = match opt_text(m, "nm")? {
        None => None,
        Some(s) if s.chars().count() <= 40 => Some(s.to_string()),
        Some(_) => return Err(Reject::Format),
    };
    Ok(Permit {
        kid: kid.to_string(),
        jti: fixed::<16>(text(m, "jti")?)?,
        iat: int(m, "iat")?,
        exp: int(m, "exp")?,
        acct: acct.to_string(),
        env: env.to_string(),
        epk: fixed::<16>(text(m, "epk")?)?,
        cid: cid.to_string(),
        cpk: fixed::<32>(text(m, "cpk")?)?,
        pur: purpose(text(m, "pur")?).ok_or(Reject::Format)?,
        cap: match text(m, "cap")? {
            s @ ("view" | "reply" | "schedule" | "manage") => Level::parse(s).ok_or(Reject::Format)?,
            _ => return Err(Reject::Format),
        },
        p2p,
        ck,
        cc,
        nm,
    })
}

/// 서명 입력 = "conoti-remote-permit/1" ‖ 0x00 ‖ payload
pub fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(SIGN_CONTEXT.len() + 1 + payload.len());
    m.extend_from_slice(SIGN_CONTEXT);
    m.push(0);
    m.extend_from_slice(payload);
    m
}

/// 환경 공개키 해시 `epk` = SHA-256(env_pub)[0..16]
pub fn epk_of(env_pub: &[u8; 32]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&Sha256::digest(env_pub)[..16]);
    out
}

// ── 고정 공개키 ──────────────────────────────────────────────────────────────

/// 운영·개발 서버의 허가증 공개키 자리 — `[현재, 다음(회전용)]`, 각각 `(kid, Ed25519 공개키 b64url)`.
/// **값은 서버 서명키가 정해진 뒤 릴리스 때 넣는다**(공개키라 비밀은 아니지만 이 레포에 미리 적지 않는다). 비어 있으면 그 서버의
/// 허가증은 모두 `kid` 로 거절된다(계정 기기 기능만 멈추고 QR 기기는 그대로 — fail-closed).
/// 빌드 때 환경 변수 `AI_INBOX_PERMIT_KEYS_PROD`·`AI_INBOX_PERMIT_KEYS_DEV`(`kid:b64url[,kid:b64url]`)로도 넣을 수 있다.
/// 개발 서버 키(`dev-1`, 공개값)는 이 자리에 두지 않고 내부 시험 빌드에서만 환경 변수로 넣는다 — `scripts/build-app.sh --dev-server`
/// (운영 자리에 넣으면 빌드 실패 — [`DEV_SERVER_KEYS`]). **개발 자리·개발 키 파일은 빌드 기능 `dev-server` 에만 있다** — 기본(공개 릴리스)
/// 빌드에 `AI_INBOX_PERMIT_KEYS_DEV` 를 주면 컴파일이 멈춘다(아래 const 단언).
const PROD_PINNED: [Option<(&str, &str)>; 2] = [None, None];
#[cfg(any(test, feature = "dev-server"))]
const DEV_PINNED: [Option<(&str, &str)>; 2] = [None, None];

/// `docs/remote-vectors.json` 의 **시험 키**(시드가 공개된 키 — `test-1`·`test-2`·공격자) 공개키 b64url. 고정 키 자리(위 상수·빌드 환경 변수)에
/// 이 값이나 `test` 로 시작하는 `kid` 가 들어가면 **빌드가 실패한다**(아래 const 단언). 값이 벡터 시드와 같은지는
/// `remote_vectors::pinned_slots_never_hold_vector_test_keys` 가 본다
pub const VECTOR_TEST_KEYS: [&str; 3] = ["TvfYhJWxXzIvmIBvhbPFo414QPSTq_7FbBScUzSoG_U", "5qaJHlgCS3v_1_zotwQ29obKgg0h8xWTajT6DdEUjMw", "2Ir2PGNAM4agmyUnJdKJb9c6ExTvn1sUXfm96FzYOuE"];

const fn contains(hay: &str, needle: &str) -> bool {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || n.len() > h.len() {
        return n.is_empty();
    }
    let mut i = 0;
    while i + n.len() <= h.len() {
        let mut j = 0;
        while j < n.len() && h[i + j] == n[j] {
            j += 1;
        }
        if j == n.len() {
            return true;
        }
        i += 1;
    }
    false
}

/// `b[at..]` 이 시험 이름 `test` 로 시작하나(대소문자 무시)
const fn test_kid_at(b: &[u8], at: usize) -> bool {
    b.len() >= at + 4 && (b[at] | 0x20) == b't' && (b[at + 1] | 0x20) == b'e' && (b[at + 2] | 0x20) == b's' && (b[at + 3] | 0x20) == b't'
}

/// 개발 서버(dev.conoti.app) 허가증 공개키 — 공개값(비밀키는 개발 서버에만). `scripts/build-app.sh` 의 `DEV_PERMIT_KEYS` 와 같아야 한다
/// (시험 `prod_slot_refuses_dev_server_and_test_keys`). 개발 자리에는 내부 시험 빌드(`--dev-server`)가 빌드 환경 변수로만 넣고,
/// **운영 자리(상수·`AI_INBOX_PERMIT_KEYS_PROD`)에 들어가면 빌드가 실패한다**(아래 const 단언)
pub const DEV_SERVER_KEYS: [&str; 1] = ["zvOmUaSmqxwkA0_7P5Iv9A6-_Pd7MfbpgC7z11yaRjc"];

/// `b[at..]` 이 개발 이름 `dev` 로 시작하고 그 뒤가 끝이거나 글자가 아닌가(대소문자 무시 — `dev-1`·`dev_2`·`Dev` 는 걸리고 `device` 는 아니다)
const fn dev_kid_at(b: &[u8], at: usize) -> bool {
    b.len() >= at + 3
        && (b[at] | 0x20) == b'd'
        && (b[at + 1] | 0x20) == b'e'
        && (b[at + 2] | 0x20) == b'v'
        && (b.len() == at + 3 || !b[at + 3].is_ascii_alphabetic())
}

/// 고정 키 자리 두 칸 검사 — 시험 키·시험 이름은 늘, `prod` 면 개발 서버 키·`dev` 이름도 금지
const fn slots_scan(slots: &[Option<(&str, &str)>; 2], prod: bool) -> bool {
    let mut i = 0;
    while i < slots.len() {
        if let Some((kid, key)) = slots[i] {
            if test_kid_at(kid.as_bytes(), 0) || (prod && dev_kid_at(kid.as_bytes(), 0)) {
                return false;
            }
            let mut k = 0;
            while k < VECTOR_TEST_KEYS.len() {
                if contains(key, VECTOR_TEST_KEYS[k]) {
                    return false;
                }
                k += 1;
            }
            let mut k = 0;
            while prod && k < DEV_SERVER_KEYS.len() {
                if contains(key, DEV_SERVER_KEYS[k]) {
                    return false;
                }
                k += 1;
            }
        }
        i += 1;
    }
    true
}

/// 고정 키 자리 두 칸에 시험 키·시험 이름이 없나(빌드 때 const 로, 시험 때 그대로 부른다)
pub const fn slots_clean(slots: &[Option<(&str, &str)>; 2]) -> bool {
    slots_scan(slots, false)
}

/// 운영 고정 자리 — 시험 키·시험 이름에 더해 개발 서버 키·`dev` 이름도 없나
pub const fn prod_slots_clean(slots: &[Option<(&str, &str)>; 2]) -> bool {
    slots_scan(slots, true)
}

/// 빌드 환경 변수(`kid:b64url,…`) 검사 — kid 는 `,` 로 나눈 항목마다 앞 공백을 건너뛰고 본다(`KeyRing::parse_list` 가 항목을 trim 해 읽으므로
/// 같은 기준, 비 ASCII 공백까지 넉넉히: 0x80 이상 바이트도 건너뛴다). 시험 키·`test` 이름은 늘, `prod` 면 개발 서버 키·`dev` 이름도 금지
const fn env_scan(v: Option<&str>, prod: bool) -> bool {
    let Some(v) = v else { return true };
    let mut k = 0;
    while k < VECTOR_TEST_KEYS.len() {
        if contains(v, VECTOR_TEST_KEYS[k]) {
            return false;
        }
        k += 1;
    }
    let mut k = 0;
    while prod && k < DEV_SERVER_KEYS.len() {
        if contains(v, DEV_SERVER_KEYS[k]) {
            return false;
        }
        k += 1;
    }
    let b = v.as_bytes();
    let mut i = 0;
    let mut item_start = true;
    while i < b.len() {
        if item_start {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_whitespace() || b[j] == 0x0b || b[j] >= 0x80) {
                j += 1;
            }
            if test_kid_at(b, j) || (prod && dev_kid_at(b, j)) {
                return false;
            }
            item_start = false;
        }
        if b[i] == b',' {
            item_start = true;
        }
        i += 1;
    }
    true
}

/// 빌드 환경 변수에 시험 공개키도, `test` 로 시작하는 kid 도 없나(REMOTE.md §2-5)
pub const fn env_clean(v: Option<&str>) -> bool {
    env_scan(v, false)
}

/// 운영 빌드 환경 변수(`AI_INBOX_PERMIT_KEYS_PROD`)에 시험 키·`test` 이름·개발 서버 키·`dev` 이름이 없나
pub const fn prod_env_clean(v: Option<&str>) -> bool {
    env_scan(v, true)
}

const _: () = assert!(
    slots_clean(&PROD_PINNED) && env_clean(option_env!("AI_INBOX_PERMIT_KEYS_PROD")) && env_clean(option_env!("AI_INBOX_PERMIT_KEYS_DEV")),
    "remote-vectors.json 의 시험 키(또는 test 로 시작하는 kid)를 고정 키 자리에 넣지 마라"
);
#[cfg(any(test, feature = "dev-server"))]
const _: () = assert!(slots_clean(&DEV_PINNED), "remote-vectors.json 의 시험 키(또는 test 로 시작하는 kid)를 고정 키 자리에 넣지 마라");
/// 빌드 환경 변수가 비었나(없음 · 빈 값 — 공개 빌드 스크립트는 변수를 지우고(unset), 빈 값으로 넘겨도 같은 뜻)
#[cfg(any(test, not(feature = "dev-server")))]
const fn env_unset(v: Option<&str>) -> bool {
    match v {
        None => true,
        Some(s) => s.is_empty(),
    }
}
// 운영 빌드 규칙 — 운영 빌드에는 개발 서버 허가증 키가 들어갈 길이 없다: 기능 `dev-server` 없이 개발 키를 주면 컴파일이 멈춘다
#[cfg(not(feature = "dev-server"))]
const _: () = assert!(
    env_unset(option_env!("AI_INBOX_PERMIT_KEYS_DEV")),
    "개발 서버 허가증 키(AI_INBOX_PERMIT_KEYS_DEV)는 빌드 기능 dev-server 와 함께만 — 내부 시험 빌드는 scripts/build-app.sh --dev-server"
);
// 컴파일 때 평가된다 — `cargo test` 가 아니라 `tauri build`(build-app.sh·build-win-xwin.sh)의 컴파일 자체가 멈춘다
const _: () = assert!(
    prod_slots_clean(&PROD_PINNED) && prod_env_clean(option_env!("AI_INBOX_PERMIT_KEYS_PROD")),
    "운영 허가증 키 자리(PROD_PINNED · AI_INBOX_PERMIT_KEYS_PROD)에 개발 서버 키·dev kid·시험 키를 넣지 마라 — 내부 시험 빌드는 scripts/build-app.sh --dev-server"
);
/// 개발 서버만 — 데이터 폴더의 이 파일(`{"dev":[{"kid","key"}]}`)로 키를 더할 수 있다(운영 키는 바이너리에만). 기능 `dev-server` 빌드에만
/// 읽는다 — 기본 빌드에는 이 이름·읽는 코드가 없다(`scripts/assert-no-dev.py` 가 바이너리에서 확인)
#[cfg(any(test, feature = "dev-server"))]
pub const DEV_KEY_FILE: &str = "remote-permit-keys.json";
/// 한 서버에 둘 수 있는 키(현재 + 다음)
pub const MAX_KEYS: usize = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyRing {
    keys: Vec<(String, [u8; 32])>,
}

impl KeyRing {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(keys: Vec<(String, [u8; 32])>) -> KeyRing {
        KeyRing { keys }
    }

    /// `kid:b64url,kid:b64url` — 틀린 항목은 버린다
    pub fn parse_list(s: &str) -> Vec<(String, [u8; 32])> {
        s.split(',')
            .filter_map(|item| {
                let (kid, key) = item.trim().split_once(':')?;
                let key: [u8; 32] = b64url_strict(key.trim())?.try_into().ok()?;
                let kid = kid.trim();
                (!kid.is_empty() && kid.len() <= 16).then(|| (kid.to_string(), key))
            })
            .collect()
    }

    /// 그 서버의 고정 키 — 바이너리 상수 + 빌드 환경 변수(+ 개발 서버만 데이터 폴더 파일). 기본 빌드는 무엇을 받든 운영 키만
    /// (개발 분기가 컴파일되지 않는다 — 계정 서버는 늘 운영이라 `env_of` 가 `dev` 를 주지 않는다)
    pub fn for_server(server: &str) -> KeyRing {
        #[cfg(feature = "dev-server")]
        if server == "dev" {
            let mut keys = Self::pinned(&DEV_PINNED, option_env!("AI_INBOX_PERMIT_KEYS_DEV"));
            if !cfg!(test) {
                keys.extend(Self::dev_file_keys(&crate::paths::data_dir().join(DEV_KEY_FILE)));
            }
            return Self::capped(keys);
        }
        let _ = server;
        Self::capped(Self::pinned(&PROD_PINNED, option_env!("AI_INBOX_PERMIT_KEYS_PROD")))
    }

    fn pinned(slots: &[Option<(&str, &str)>; 2], built: Option<&str>) -> Vec<(String, [u8; 32])> {
        let mut keys: Vec<(String, [u8; 32])> = slots.iter().flatten().filter_map(|(k, v)| Some((k.to_string(), b64url_strict(v)?.try_into().ok()?))).collect();
        keys.extend(built.map(Self::parse_list).unwrap_or_default());
        keys
    }

    fn capped(mut keys: Vec<(String, [u8; 32])>) -> KeyRing {
        let mut seen = std::collections::HashSet::new();
        keys.retain(|(k, _)| seen.insert(k.clone()));
        keys.truncate(MAX_KEYS);
        KeyRing { keys }
    }

    #[cfg(any(test, feature = "dev-server"))]
    pub fn dev_file_keys(path: &std::path::Path) -> Vec<(String, [u8; 32])> {
        let Ok(raw) = std::fs::read_to_string(path) else { return vec![] };
        let Some(v) = strict_json(raw.as_bytes()) else { return vec![] };
        v["dev"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| Some(format!("{}:{}", e["kid"].as_str()?, e["key"].as_str()?)))
                    .flat_map(|s| Self::parse_list(&s))
                    .take(MAX_KEYS)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn get(&self, kid: &str) -> Option<&[u8; 32]> {
        self.keys.iter().find(|(k, _)| k == kid).map(|(_, v)| v)
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// 시험 — 고정된 (kid, 공개키) 목록
    #[cfg(test)]
    pub fn entries(&self) -> &[(String, [u8; 32])] {
        &self.keys
    }
}

pub fn ed25519_verify(key: &[u8; 32], msg: &[u8], sig: &[u8]) -> bool {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(msg, sig).is_ok()
}

// ── jti 기억(메모리) ─────────────────────────────────────────────────────────

/// 잊어도 되는 때(또는 지금) — 벽시계(이 PC, 초)와 잠자기 포함 단조 시계(ms) 두 값
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JtiTime {
    pub wall_s: i64,
    pub boot_ms: i64,
}

/// 본 `jti` → 잊어도 되는 때. **벽시계와 잠자기 포함 단조 시계가 둘 다 지났을 때만** 잊는다 — 벽시계가 앞으로 튀어도·
/// 뒤로 가도 일찍 잊지 않는다. PC 를 다시 켜면 비워진다(설계 T11 의 한계)
#[derive(Default)]
pub struct JtiStore {
    seen: HashMap<[u8; 16], JtiTime>,
}

impl JtiStore {
    /// 처음이면 기억하고 true. 이미 봤거나 4,096개가 차 있으면 false(거절)
    pub fn insert(&mut self, jti: [u8; 16], forget: JtiTime, now: JtiTime) -> bool {
        self.seen.retain(|_, t| t.wall_s >= now.wall_s || t.boot_ms >= now.boot_ms);
        if self.seen.contains_key(&jti) || self.seen.len() >= JTI_MAX {
            return false;
        }
        self.seen.insert(jti, forget);
        true
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.seen.len()
    }
}

// ── 검증기 ───────────────────────────────────────────────────────────────────

/// 이 PC 가 묶인 환경(계정 연결이 정한다)
#[derive(Clone, Debug, PartialEq)]
pub struct PermitCtx {
    pub env_id: String,
    /// 이 PC 의 Noise 정적 공개키(`relay-identity.json` 의 키 — 환경 신원)
    pub env_pub: [u8; 32],
    /// 계정 표지(hex16)
    pub acct: String,
}

/// 한 번의 검사에 쓰는 기기 쪽 사정
pub struct Check<'a> {
    pub purpose: Purpose,
    /// Noise 상대 정적키(허가증 `cpk` 와 같아야)
    pub remote_static: &'a [u8; 32],
    /// 그 기기의 계정 클라이언트 id(계정 기기만)
    pub device_cid: Option<&'a str>,
    /// 그 기기에 남은 검증된 계정(계정 기기만)
    pub device_permit_acct: Option<&'a str>,
}

/// 실제 허가증 검증기 — 고정 공개키·환경 사정·시계 오프셋·`jti` 기억을 가진다(`Shared::set_permit_check` 로 끼운다)
pub struct Verifier {
    keys: KeyRing,
    ctx: PermitCtx,
    jti: Mutex<JtiStore>,
    /// 서버 시각 − 이 PC 시각(초). 마지막으로 받은 `ready.now` 에서
    offset: Mutex<Option<i64>>,
    /// 이 PC 시계(벽시계 · 잠자기 포함 단조 시계) — 시험은 가짜 시계를 넣는다
    clock: std::sync::Arc<dyn Clock>,
}

/// 벽시계만 시험이 정하고(초) 단조 시계는 실제 것 — 기존 시험의 `with_clock(|| now)` 모양
#[cfg(test)]
struct WallFn<F>(F);

#[cfg(test)]
impl<F: Fn() -> i64 + Send + Sync> Clock for WallFn<F> {
    fn awake_ms(&self) -> i64 {
        SystemClock.awake_ms()
    }
    fn boot_ms(&self) -> i64 {
        SystemClock.boot_ms()
    }
    fn wall_ms(&self) -> i64 {
        (self.0)().saturating_mul(1000)
    }
}

impl Verifier {
    pub fn new(keys: KeyRing, ctx: PermitCtx) -> Verifier {
        Verifier { keys, ctx, jti: Mutex::new(JtiStore::default()), offset: Mutex::new(None), clock: std::sync::Arc::new(SystemClock) }
    }

    /// 시험 — 벽시계(초)만 정한다
    #[cfg(test)]
    pub fn with_clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Verifier {
        self.clock = std::sync::Arc::new(WallFn(clock));
        self
    }

    /// 시험 — 세 시계를 다 정한다(잠자기·시계 점프)
    #[cfg(test)]
    pub fn with_clock_source(mut self, clock: std::sync::Arc<dyn Clock>) -> Verifier {
        self.clock = clock;
        self
    }

    pub fn set_offset(&self, o: Option<i64>) {
        if let Ok(mut g) = self.offset.lock() {
            *g = o;
        }
    }

    pub fn offset(&self) -> Option<i64> {
        self.offset.lock().ok().and_then(|g| *g)
    }

    /// 설계 §6-4 의 순서 그대로. 성공하면 `jti` 를 기억한다(마지막 단계)
    pub fn verify(&self, raw: &str, c: &Check) -> Result<Permit, Reject> {
        if raw.len() > MAX_PERMIT {
            return Err(Reject::Format);
        }
        let mut parts = raw.split('.');
        let (Some(tag), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(Reject::Format) };
        if tag != TAG {
            return Err(Reject::Format);
        }
        let payload = b64url_strict(p).ok_or(Reject::Format)?;
        if payload.len() > MAX_PAYLOAD {
            return Err(Reject::Format);
        }
        let sig = b64url_strict(s).ok_or(Reject::Format)?;
        if sig.len() != SIG_LEN {
            return Err(Reject::Format);
        }
        let m = parse_payload(&payload)?;
        let key = self.keys.get(&m.kid).ok_or(Reject::Kid)?;
        if !ed25519_verify(key, &signing_input(&payload), &sig) {
            return Err(Reject::Sig);
        }
        let wall_ms = self.clock.wall_ms();
        let local = wall_ms.div_euclid(1000);
        let boot = self.clock.boot_ms();
        let offset = self.offset();
        let (now, skew) = match offset {
            Some(o) => (local.saturating_add(o), SKEW_WITH_OFFSET),
            None => (local, SKEW_NO_OFFSET),
        };
        let life = m.exp.saturating_sub(m.iat);
        if !(0 < life && life <= MAX_LIFETIME) {
            return Err(Reject::Lifetime);
        }
        if now < m.iat.saturating_sub(skew) || now > m.exp.saturating_add(skew) {
            return Err(Reject::Expired);
        }
        if m.env != self.ctx.env_id {
            return Err(Reject::Env);
        }
        if m.epk != epk_of(&self.ctx.env_pub) {
            return Err(Reject::EnvKey);
        }
        if m.acct != self.ctx.acct {
            return Err(Reject::Account);
        }
        if &m.cpk != c.remote_static {
            return Err(Reject::ClientKey);
        }
        if m.pur != c.purpose {
            return Err(Reject::Purpose);
        }
        match c.purpose {
            // 새 기기: cid 는 승인 때 기기 행에 남긴다
            Purpose::Link => {}
            // QR 기기만(cid 가 없어야)
            Purpose::Claim if c.device_cid.is_some() => return Err(Reject::Client),
            Purpose::Claim => {}
            Purpose::Connect if c.device_cid != Some(m.cid.as_str()) => return Err(Reject::Client),
            Purpose::Connect => {}
        }
        if c.purpose != Purpose::Link && c.device_permit_acct.is_some_and(|a| a != m.acct) {
            return Err(Reject::Account);
        }
        // 잊어도 되는 때를 이 PC 시계로 적는다(오프셋이 바뀌어도 기억 기간이 흔들리지 않게) — 벽시계와 잠자기 포함 단조 시계 둘 다.
        // 남은 시간(창 안이므로 0 이상)을 단조 시계에도 더해 두고, 둘 다 지나야 잊는다. 창은 초 단위 내림으로 재므로 이 PC 벽시계로
        // `forget_wall + 1`초 직전까지 받아 준다 — 받은 시각의 소수부를 버리지 않고 그때까지 남은 ms 를 세고, 오프셋 재보정(정수 초 — 1초까지 어긋남)·
        // 벽시계 점프 뒤에도 창 안의 재전송이 잊힌 jti 로 통과하지 않게 여유를 더한다(기한이 창 끝과 같아 약 1초 다시 통과했다)
        let forget_wall = m.exp.saturating_add(skew).saturating_sub(offset.unwrap_or(0));
        let left_ms = forget_wall.saturating_add(1).saturating_mul(1000).saturating_sub(wall_ms).max(0).saturating_add(JTI_FORGET_MARGIN_MS);
        let forget = JtiTime { wall_s: forget_wall.saturating_add(JTI_FORGET_MARGIN_MS / 1000), boot_ms: boot.saturating_add(left_ms) };
        let fresh = self.jti.lock().map(|mut j| j.insert(m.jti, forget, JtiTime { wall_s: local, boot_ms: boot })).unwrap_or(false);
        if !fresh {
            return Err(Reject::Replay);
        }
        Ok(m)
    }

}

impl PermitCheck for Verifier {
    fn check(&self, raw: &str, purpose: Purpose, remote_static: &[u8; 32], device_cid: Option<&str>) -> Result<PermitInfo, String> {
        let m = self.verify(raw, &Check { purpose, remote_static, device_cid, device_permit_acct: None }).map_err(Reject::message)?;
        Ok(PermitInfo { cid: m.cid, acct: m.acct, cap: m.cap, p2p: m.p2p, ck: m.ck, cc: m.cc, nm: m.nm })
    }

    fn observe_server_time(&self, offset_s: Option<i64>) {
        // `ready.now` 가 없는 ready(옛 서버·v1)는 앞 값을 그대로 둔다 — 같은 서버의 마지막 연결 값
        if offset_s.is_some() {
            self.set_offset(offset_s);
        }
    }
}

// ── 시험용 서명(가짜 서버·벡터) ────────────────────────────────────────────────

/// 시험 서명키(시드 32B → Ed25519) — 실제 서버 키가 아니다. 벡터·가짜 서버만 쓴다
#[cfg(test)]
pub(crate) struct TestSigner {
    pub kid: String,
    kp: ring::signature::Ed25519KeyPair,
}

#[cfg(test)]
impl TestSigner {
    pub fn from_seed(kid: &str, seed: &[u8; 32]) -> TestSigner {
        TestSigner { kid: kid.to_string(), kp: ring::signature::Ed25519KeyPair::from_seed_unchecked(seed).expect("시드") }
    }

    /// 시드 = SHA-256(라벨) — 벡터 파일의 시험 키
    pub fn labeled(kid: &str, label: &str) -> TestSigner {
        let seed: [u8; 32] = Sha256::digest(label.as_bytes()).into();
        Self::from_seed(kid, &seed)
    }

    pub fn public(&self) -> [u8; 32] {
        use ring::signature::KeyPair;
        self.kp.public_key().as_ref().try_into().expect("32B")
    }

    pub fn sign_bytes(&self, payload: &[u8]) -> String {
        let sig = self.kp.sign(&signing_input(payload));
        format!("{TAG}.{}.{}", b64url(payload), b64url(sig.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> PermitCtx {
        PermitCtx { env_id: "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D".into(), env_pub: [0x11; 32], acct: "0123456789abcdef".into() }
    }

    fn payload(over: Value) -> Vec<u8> {
        let mut p = json!({
            "v": 1, "kid": "t1", "jti": b64url(&[7u8; 16]), "iat": 1_800_000_000i64, "exp": 1_800_000_060i64,
            "acct": "0123456789abcdef", "env": "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D", "epk": b64url(&epk_of(&[0x11; 32])),
            "cid": "01J9ZK3V5Q8W2X4Y6Z8A0B2C4E", "cpk": b64url(&[0x22; 32]), "pur": "connect", "cap": "reply", "p2p": 1
        });
        for (k, v) in over.as_object().unwrap() {
            if v.is_null() {
                p.as_object_mut().unwrap().remove(k);
            } else {
                p[k] = v.clone();
            }
        }
        p.to_string().into_bytes()
    }

    fn verifier(now: i64) -> (Verifier, TestSigner) {
        let s = TestSigner::labeled("t1", "unit");
        (Verifier::new(KeyRing::new(vec![("t1".into(), s.public())]), ctx()).with_clock(move || now), s)
    }

    fn connect(v: &Verifier, raw: &str) -> Result<Permit, Reject> {
        v.verify(raw, &Check { purpose: Purpose::Connect, remote_static: &[0x22; 32], device_cid: Some("01J9ZK3V5Q8W2X4Y6Z8A0B2C4E"), device_permit_acct: None })
    }

    #[test]
    fn strict_b64url_rejects_padding_and_noncanonical() {
        assert_eq!(b64url_strict("AQID").unwrap(), vec![1, 2, 3]);
        assert!(b64url_strict("AQI=").is_none(), "패딩");
        assert!(b64url_strict("AQI").is_some());
        assert!(b64url_strict("AQJ").is_none(), "남는 비트가 0 이 아님");
        assert!(b64url_strict("+/8").is_none() && b64url_strict("-_8").is_some(), "표준 b64 문자");
        assert!(b64url_strict("A").is_none() && b64url_strict("AQ I").is_none());
        assert_eq!(b64url_strict("").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn strict_json_rejects_duplicates_anywhere_and_trailing() {
        assert!(strict_json(br#"{"a":1,"a":2}"#).is_none());
        assert!(strict_json(br#"{"a":{"b":1,"b":1}}"#).is_none(), "안쪽 객체도");
        assert!(strict_json(br#"{"a":[{"b":1,"b":2}]}"#).is_none());
        assert!(strict_json(br#"{"a":1} x"#).is_none());
        assert!(strict_json(b"{\"a\":\"\xff\"}").is_none(), "UTF-8 아님");
        assert_eq!(strict_json(br#" {"a":1.5,"b":[1,null]} "#).unwrap(), json!({"a": 1.5, "b": [1, null]}));
    }

    #[test]
    fn verify_happy_and_each_binding() {
        let (v, s) = verifier(1_800_000_010);
        let ok = s.sign_bytes(&payload(json!({})));
        let m = connect(&v, &ok).unwrap();
        assert_eq!((m.cap, m.p2p, m.pur), (Level::Reply, true, Purpose::Connect));
        assert_eq!(connect(&v, &ok), Err(Reject::Replay), "같은 jti");
        for (over, want) in [
            (json!({"env": "01J9ZK3V5Q8W2X4Y6Z8A0B2C4F"}), Reject::Env),
            (json!({"epk": b64url(&[0u8; 16])}), Reject::EnvKey),
            (json!({"acct": "fedcba9876543210"}), Reject::Account),
            (json!({"cpk": b64url(&[0x33; 32])}), Reject::ClientKey),
            (json!({"pur": "link"}), Reject::Purpose),
            (json!({"cid": "01J9ZK3V5Q8W2X4Y6Z8A0B2C4G"}), Reject::Client),
            (json!({"exp": 1_800_000_061i64}), Reject::Lifetime),
            (json!({"exp": 1_800_000_000i64}), Reject::Lifetime),
            (json!({"v": 2}), Reject::Version),
            (json!({"kid": "t9"}), Reject::Kid),
            (json!({"iat": "1800000000"}), Reject::Format),
            (json!({"cpk": null}), Reject::Format),
            (json!({"p2p": 2}), Reject::Format),
            (json!({"cap": "admin"}), Reject::Format),
            (json!({"cc": "kr"}), Reject::Format),
            (json!({"nm": "가".repeat(41)}), Reject::Format),
            (json!({"ck": "unknown"}), Reject::Format),
            (json!({"jti": b64url(&[1u8; 15])}), Reject::Format),
        ] {
            let mut p = payload(over.clone());
            // jti 를 매번 바꿔 재전송과 섞이지 않게
            let fresh = String::from_utf8(p.clone()).unwrap().replace(&b64url(&[7u8; 16]), &b64url(&super::super::random::<16>()));
            if over.get("jti").is_none() {
                p = fresh.into_bytes();
            }
            assert_eq!(connect(&v, &s.sign_bytes(&p)), Err(want), "{over}");
        }
    }

    #[test]
    fn clock_window_with_and_without_offset() {
        let at = |now: i64, off: Option<i64>| {
            let (v, s) = verifier(now);
            v.observe_server_time(off);
            connect(&v, &s.sign_bytes(&payload(json!({"jti": b64url(&super::super::random::<16>())}))))
        };
        assert!(at(1_800_000_090, Some(0)).is_ok(), "exp + 30");
        assert_eq!(at(1_800_000_091, Some(0)), Err(Reject::Expired));
        assert!(at(1_799_999_970, Some(0)).is_ok(), "iat − 30");
        assert_eq!(at(1_799_999_969, Some(0)), Err(Reject::Expired), "미래 iat");
        assert!(at(1_800_000_180, None).is_ok(), "오프셋 없으면 120초");
        assert_eq!(at(1_800_000_181, None), Err(Reject::Expired));
        // PC 시계가 한 시간 늦어도 서버 오프셋으로 맞춘다
        assert!(at(1_800_000_010 - 3600, Some(3600)).is_ok());
        assert_eq!(at(1_800_000_010 - 3600, None), Err(Reject::Expired));
        // ready.now 없는 ready 는 앞 오프셋을 지우지 않는다
        let (v, _) = verifier(0);
        v.observe_server_time(Some(5));
        v.observe_server_time(None);
        assert_eq!(v.offset(), Some(5));
    }

    #[test]
    fn jti_store_is_bounded_and_forgets_after_expiry() {
        let t = |wall_s: i64, boot_ms: i64| JtiTime { wall_s, boot_ms };
        let mut j = JtiStore::default();
        for i in 0..JTI_MAX {
            let mut k = [0u8; 16];
            k[..8].copy_from_slice(&(i as u64).to_be_bytes());
            assert!(j.insert(k, t(100, 100_000), t(0, 0)));
        }
        assert!(!j.insert([0xff; 16], t(100, 100_000), t(0, 0)), "가득 차면 거절");
        // 벽시계만 지남(앞으로 튐) · 단조 시계만 지남(벽시계가 뒤로 감) — 둘 다 아직 잊지 않는다
        assert!(!j.insert([0xff; 16], t(300, 300_000), t(101, 50_000)), "벽시계만 지나면 잊지 않는다");
        assert!(!j.insert([0xff; 16], t(300, 300_000), t(50, 100_001)), "단조 시계만 지나면 잊지 않는다");
        assert!(j.insert([0xff; 16], t(300, 300_000), t(101, 100_001)), "둘 다 지난 것은 잊는다");
        assert_eq!(j.len(), 1);
        assert!(!j.insert([0xff; 16], t(300, 300_000), t(102, 100_002)));
    }

    #[test]
    fn huge_or_odd_input_is_rejected_cheaply() {
        let (v, _) = verifier(0);
        let big = format!("cp1.{}.{}", "A".repeat(2_000_000), "B".repeat(86));
        let t = std::time::Instant::now();
        assert_eq!(connect(&v, &big), Err(Reject::Format));
        assert!(t.elapsed() < std::time::Duration::from_millis(50));
        for raw in ["", "cp1", "cp1..", "cp1.a.b.c", "ｃp1.AA.AA", "cp1.e30.AA"] {
            assert_eq!(connect(&v, raw), Err(Reject::Format), "{raw}");
        }
    }

    /// 간이 퍼즈(cargo-fuzz 대신 결정적 난수 변형 3,000회): 통과한 허가증의 아무 글자를 바꾸거나·지우거나·끼우거나·자르면
    /// 늘 거절되고(서명이 payload 를 덮고, b64url 은 정규형만), 무엇을 넣어도 멈추지 않는다
    #[test]
    fn random_corruptions_never_verify_or_panic() {
        let (v, s) = verifier(1_800_000_010);
        let good = s.sign_bytes(&payload(json!({})));
        let alpha = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.=+/ {}\"";
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..3000 {
            let mut b = good.clone().into_bytes();
            match next() % 4 {
                0 => {
                    let i = (next() as usize) % b.len();
                    b[i] = alpha[(next() as usize) % alpha.len()];
                }
                1 => {
                    let i = (next() as usize) % b.len();
                    b.remove(i);
                }
                2 => {
                    let i = (next() as usize) % (b.len() + 1);
                    b.insert(i, alpha[(next() as usize) % alpha.len()]);
                }
                _ => b.truncate((next() as usize) % b.len()),
            }
            let raw = String::from_utf8(b).unwrap();
            if raw == good {
                continue;
            }
            assert!(connect(&v, &raw).is_err(), "변형이 통과: {raw}");
        }
        // 원본은 아직 한 번도 통과하지 않았다(변형이 jti 를 쓰지 않았다) — 이제 한 번만
        assert!(connect(&v, &good).is_ok());
        for n in 0..2000u32 {
            let bytes: Vec<u8> = (0..(n % 97)).map(|i| (next() >> (i % 8)) as u8).collect();
            let _ = strict_json(&bytes);
            let _ = b64url_strict(&String::from_utf8_lossy(&bytes));
        }
    }

    /// 개발 서버 허가증 공개키(서버 확정 r4.3 — kid `dev-1`) — `scripts/build-app.sh --dev-server` 가 빌드 환경 변수로 넘기는 값이
    /// 32바이트 키로 읽히고, 시험 키·`test` kid 금지 가드에 걸리지 않으며, 운영 키 자리는 비어 있다.
    /// 그 변수로 빌드한 경우(`AI_INBOX_PERMIT_KEYS_DEV=… cargo test`)에만 개발 서버 키 묶음에 실제로 들어갔는지까지 본다
    #[test]
    fn dev_permit_key_comes_only_from_the_build_environment() {
        let script = include_str!("../../../scripts/build-app.sh");
        let line = script.lines().find_map(|l| l.strip_prefix("DEV_PERMIT_KEYS=\"")).and_then(|l| l.strip_suffix('"')).expect("build-app.sh 의 DEV_PERMIT_KEYS");
        let keys = KeyRing::parse_list(line);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].0, "dev-1");
        assert!(env_clean(Some(line)), "test kid 금지 가드와 충돌하지 않는다");
        assert!(!VECTOR_TEST_KEYS.iter().any(|t| line.contains(t)));
        assert!(slots_clean(&PROD_PINNED) && PROD_PINNED.iter().all(Option::is_none), "운영 고정 자리는 비워 둔다");
        assert!(DEV_PINNED.iter().all(Option::is_none), "개발 키도 바이너리 상수에는 넣지 않는다(기본 빌드 영향 없음)");
        // 운영 키 묶음에는 어떤 빌드에서도 개발 키가 없다
        assert!(KeyRing::for_server("prod").get("dev-1").is_none());
        match option_env!("AI_INBOX_PERMIT_KEYS_DEV") {
            Some(v) if v.contains("dev-1:") => assert_eq!(KeyRing::for_server("dev").get("dev-1"), Some(&keys[0].1), "dev 빌드는 개발 서버 키를 안다"),
            _ => assert!(KeyRing::for_server("dev").get("dev-1").is_none(), "기본 빌드에는 개발 서버 키가 없다"),
        }
        // 기능 dev-server 가 없으면 개발 키를 넣을 길 자체가 없다(넣으면 컴파일이 멈춘다 — 위 const 단언) · 개발 이름도 운영 키 묶음
        if !cfg!(feature = "dev-server") {
            assert!(env_unset(option_env!("AI_INBOX_PERMIT_KEYS_DEV")));
            assert_eq!(KeyRing::for_server("dev"), KeyRing::for_server("prod"));
        }
        assert!(env_unset(None) && env_unset(Some("")) && !env_unset(Some(line)));
    }

    /// 운영 자리(바이너리 상수 `PROD_PINNED` · 빌드 환경 변수 `AI_INBOX_PERMIT_KEYS_PROD`)에 개발 서버 키·`dev` kid·시험 키가
    /// 들어가면 **빌드가 실패한다**(const 단언 — `cargo test` 가 아니라 릴리스 빌드 컴파일에서도). 단언이 쓰는 판정을 그대로 부른다.
    /// 개발 서버 키 값은 build-app.sh 의 `DEV_PERMIT_KEYS` 와 같아야 한다(한쪽만 바뀌면 가드가 새 키를 못 막는다)
    #[test]
    fn prod_slot_refuses_dev_server_and_test_keys() {
        let script = include_str!("../../../scripts/build-app.sh");
        let line = script.lines().find_map(|l| l.strip_prefix("DEV_PERMIT_KEYS=\"")).and_then(|l| l.strip_suffix('"')).unwrap();
        let dev = KeyRing::parse_list(line);
        assert_eq!(DEV_SERVER_KEYS.to_vec(), dev.iter().map(|(_, k)| b64url(k)).collect::<Vec<_>>(), "개발 서버 키 목록이 빌드 스크립트와 다르다");
        let other = b64url(&[5u8; 32]);
        assert!(prod_env_clean(None) && prod_env_clean(Some(&format!("prod-1:{other}"))) && prod_env_clean(Some(&format!("device-1:{other}"))));
        for bad in [
            line.to_string(),                                          // 개발 빌드 값 그대로
            format!("prod-1:{}", DEV_SERVER_KEYS[0]),                  // 개발 서버 키를 다른 이름으로
            format!("prod-1:{other}, Dev-2:{other}"),                  // 둘째 항목의 dev kid(대소문자·앞 공백)
            format!("dev:{other}"),
            format!("dev_1:{other}"),
            format!("test-1:{other}"),                                 // 시험 kid
            format!("prod-1:{}", VECTOR_TEST_KEYS[0]),                 // 시험 공개키
        ] {
            assert!(!prod_env_clean(Some(&bad)), "운영 자리에 들어가면 빌드가 실패해야 한다: {bad}");
        }
        assert!(prod_slots_clean(&[None, None]) && prod_slots_clean(&[Some(("prod-1", "AAAA")), None]));
        assert!(!prod_slots_clean(&[Some(("dev-1", "AAAA")), None]), "dev kid");
        assert!(!prod_slots_clean(&[None, Some(("prod-2", DEV_SERVER_KEYS[0]))]), "개발 서버 키");
        assert!(!prod_slots_clean(&[Some(("test-1", "AAAA")), None]), "시험 kid");
        // 개발 자리는 개발 서버 키를 받는다(내부 시험 빌드)
        assert!(env_clean(Some(line)));
        // 지금 이 빌드의 운영 자리도 깨끗하다(단언이 통과했으니 컴파일됐다)
        assert!(prod_slots_clean(&PROD_PINNED) && prod_env_clean(option_env!("AI_INBOX_PERMIT_KEYS_PROD")));
    }

    #[test]
    fn key_ring_parses_build_list_and_caps_two() {
        let s1 = TestSigner::labeled("a", "1");
        let list = format!("a:{}, b:{} ,bad:xx,:{}", b64url(&s1.public()), b64url(&[2; 32]), b64url(&[3; 32]));
        let keys = KeyRing::parse_list(&list);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], ("a".to_string(), s1.public()));
        // 바이너리 자리는 비어 있다(실제 키 값은 릴리스 때) — 비어 있으면 모든 허가증이 kid 로 거절
        if option_env!("AI_INBOX_PERMIT_KEYS_PROD").is_none() {
            assert!(KeyRing::for_server("prod").is_empty());
        }
        let dir = std::env::temp_dir().join(format!("aiinbox-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join(DEV_KEY_FILE);
        std::fs::write(&f, json!({"dev": [{"kid": "d1", "key": b64url(&s1.public())}, {"kid": "d2", "key": "x"}]}).to_string()).unwrap();
        assert_eq!(KeyRing::dev_file_keys(&f), vec![("d1".to_string(), s1.public())]);
        std::fs::write(&f, r#"{"dev":[{"kid":"d1","key":"a"}],"dev":[]}"#).unwrap();
        assert!(KeyRing::dev_file_keys(&f).is_empty(), "중복 키 파일은 통째로 무시");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── 서명 키를 아는 퍼저 ──────────────────────────────────────────
    //
    // 간이 퍼즈(위)는 서명을 깨뜨리는 변형뿐이라 서명 뒤 단계(필드 타입·범위·대상)를 못 건드렸다. 여기서는 시험 서명키로 **유효한 서명을 붙인**
    // payload 의 필드를 바꿔(타입·길이·중복·유니코드·경계 값·빠짐·여러 필드) 실제 검증기와 아래 독립 판정(`oracle` — 검증기 코드를 쓰지 않고
    // REMOTE.md §2 로 다시 짠 것)이 같은 사유를 내는지 본다. 단계별 거절 분포를 출력한다(`cargo test signed_field_fuzzer -- --nocapture`).

    const NOW: i64 = 1_800_000_010;
    const ENV: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4D";
    const CID: &str = "01J9ZK3V5Q8W2X4Y6Z8A0B2C4E";

    /// 구조 변이 — JSON 바깥 모양을 깨뜨린다(판정은 늘 format)
    #[derive(Clone, Copy, Debug)]
    enum Shape {
        Plain,
        DupKey(usize),
        Trailing,
        BadUtf8,
        FloatInt(usize),
        NotObject,
    }

    fn o_b64(s: &str) -> Option<Vec<u8>> {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let (mut bits, mut nb, mut out) = (0u32, 0u32, Vec::new());
        for c in s.bytes() {
            bits = (bits << 6) | A.iter().position(|x| *x == c)? as u32;
            nb += 6;
            if nb >= 8 {
                nb -= 8;
                out.push((bits >> nb) as u8);
                bits &= (1 << nb) - 1;
            }
        }
        (nb < 6 && bits == 0).then_some(out)
    }

    fn o_int(v: Option<&Value>) -> Option<i64> {
        match v? {
            Value::Number(n) if !n.is_f64() => n.as_i64(),
            _ => None,
        }
    }

    fn o_str(v: Option<&Value>) -> Option<&str> {
        v?.as_str()
    }

    /// 독립 판정 — REMOTE.md §2-2 순서(형식 → 판 → kid → (서명은 늘 맞음) → 수명 → 시계 → 대상 → 용도 → 기기)
    fn oracle(m: &Map<String, Value>, shape: Shape, bytes: usize, kids: &[&str], env_pub: &[u8; 32]) -> &'static str {
        if !matches!(shape, Shape::Plain) || bytes > MAX_PAYLOAD {
            return "format";
        }
        match o_int(m.get("v")) {
            None => return "format",
            Some(1) => {}
            Some(_) => return "version",
        }
        let ulid = |s: Option<&str>| s.is_some_and(|s| s.len() == 26 && s.bytes().all(|b| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&b)));
        let b64n = |s: Option<&str>, n: usize| s.and_then(o_b64).is_some_and(|v| v.len() == n);
        let one_of = |s: Option<&str>, set: &[&str]| s.is_some_and(|s| set.contains(&s));
        let kid = o_str(m.get("kid"));
        let opt_ok = |k: &str, ok: &dyn Fn(&str) -> bool| match m.get(k) {
            None => true,
            Some(Value::String(s)) => ok(s),
            Some(_) => false,
        };
        let fields_ok = kid.is_some_and(|k| (1..=16).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
            && o_str(m.get("acct")).is_some_and(|a| a.len() == 16 && a.bytes().all(|b| b"0123456789abcdef".contains(&b)))
            && ulid(o_str(m.get("env")))
            && ulid(o_str(m.get("cid")))
            && matches!(o_int(m.get("p2p")), Some(0 | 1))
            && opt_ok("ck", &|s| ["phone", "web", "desktop"].contains(&s))
            && opt_ok("cc", &|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_uppercase()))
            && opt_ok("nm", &|s| s.chars().count() <= 40)
            && b64n(o_str(m.get("jti")), 16)
            && o_int(m.get("iat")).is_some()
            && o_int(m.get("exp")).is_some()
            && b64n(o_str(m.get("epk")), 16)
            && b64n(o_str(m.get("cpk")), 32)
            && one_of(o_str(m.get("pur")), &["link", "connect", "claim"])
            && one_of(o_str(m.get("cap")), &["view", "reply", "schedule", "manage"]);
        if !fields_ok {
            return "format";
        }
        if !kids.contains(&kid.unwrap()) {
            return "kid";
        }
        let (iat, exp) = (o_int(m.get("iat")).unwrap(), o_int(m.get("exp")).unwrap());
        let life = exp.saturating_sub(iat);
        if life <= 0 || life > 60 {
            return "lifetime";
        }
        if NOW < iat.saturating_sub(30) || NOW > exp.saturating_add(30) {
            return "expired";
        }
        if o_str(m.get("env")) != Some(ENV) {
            return "env";
        }
        let epk: Vec<u8> = Sha256::digest(env_pub)[..16].to_vec();
        if o_str(m.get("epk")).and_then(o_b64) != Some(epk) {
            return "env_key";
        }
        if o_str(m.get("acct")) != Some("0123456789abcdef") {
            return "account";
        }
        if o_str(m.get("cpk")).and_then(o_b64) != Some(vec![0x22; 32]) {
            return "client_key";
        }
        if o_str(m.get("pur")) != Some("connect") {
            return "purpose";
        }
        if o_str(m.get("cid")) != Some(CID) {
            return "client";
        }
        "ok"
    }

    /// payload 바이트(구조 변이 반영)
    fn render(m: &Map<String, Value>, shape: Shape) -> Vec<u8> {
        let keys: Vec<&String> = m.keys().collect();
        let text = Value::Object(m.clone()).to_string();
        match shape {
            Shape::Plain => text.into_bytes(),
            Shape::DupKey(i) => {
                let k = keys[i % keys.len().max(1)];
                format!("{},\"{k}\":{}}}", &text[..text.len() - 1], m[k]).into_bytes()
            }
            Shape::Trailing => format!("{text} x").into_bytes(),
            Shape::BadUtf8 => {
                let mut b = format!("{},\"nm2\":\"AB\"}}", &text[..text.len() - 1]).into_bytes();
                let at = b.len() - 4;
                b[at] = 0xff;
                b
            }
            Shape::FloatInt(i) => {
                let k = ["iat", "exp", "v", "p2p"][i % 4];
                match m.get(k) {
                    Some(Value::Number(n)) if !n.is_f64() => text.replacen(&format!("\"{k}\":{n}"), &format!("\"{k}\":{n}.0"), 1).into_bytes(),
                    _ => b"[1.0]".to_vec(),
                }
            }
            Shape::NotObject => format!("[{text}]").into_bytes(),
        }
    }

    fn mutation_values() -> Vec<Value> {
        let s = |n: usize| -> Value { json!(b64url(&vec![0x22u8; n])) };
        let mut v = vec![
            Value::Null, json!(true), json!(false), json!(0), json!(1), json!(-1), json!(2), json!(59), json!(60), json!(61),
            json!(1_800_000_000i64), json!(1_800_000_060i64), json!(1_800_000_061i64), json!(1_799_999_999i64), json!(1_800_000_040i64),
            json!(i64::MAX), json!(i64::MIN), json!(u64::MAX), json!(1.5), json!(1e300), json!([]), json!({}), json!([1]), json!({"a": 1}),
            json!(""), json!("a"), json!("t1"), json!("t2"), json!("T1"), json!("x".repeat(16)), json!("x".repeat(17)), json!("a b"), json!("a/b"),
            json!("가".repeat(40)), json!("가".repeat(41)), json!("😀".repeat(40)), json!("😀".repeat(41)), json!("\u{202E}x"), json!("\u{0}"),
            json!("0123456789abcdef"), json!("0123456789ABCDEF"), json!("0123456789abcde"), json!("fedcba9876543210"),
            json!(ENV), json!(CID), json!("01J9ZK3V5Q8W2X4Y6Z8A0B2C4F"), json!(ENV.to_lowercase()), json!(&ENV[..25]), json!(format!("{ENV}0")), json!("01J9ZK3V5Q8W2X4Y6Z8A0B2C4U"),
            s(15), s(16), s(17), s(31), s(32), s(33), json!(b64url(&epk_of(&[0x11; 32]))), json!(b64url(&[0x33; 32])), json!("AAAA=="), json!("+/+/+/+/+/+/+/+/+/+/+w"), json!("AQJ"),
            json!("link"), json!("connect"), json!("claim"), json!("view"), json!("reply"), json!("schedule"), json!("manage"), json!("admin"),
            json!("phone"), json!("web"), json!("desktop"), json!("unknown"), json!("KR"), json!("kr"), json!("K"), json!("KRA"), json!("ＫＲ"),
        ];
        v.push(json!("x".repeat(700)));
        v
    }

    #[test]
    fn signed_field_fuzzer_matches_oracle() {
        let s = TestSigner::labeled("t1", "unit");
        let kids = ["t1"];
        let base = {
            let mut m = Map::new();
            for (k, v) in json!({"v": 1, "kid": "t1", "jti": b64url(&[7u8; 16]), "iat": 1_800_000_000i64, "exp": 1_800_000_060i64, "acct": "0123456789abcdef",
                "env": ENV, "epk": b64url(&epk_of(&[0x11; 32])), "cid": CID, "cpk": b64url(&[0x22; 32]), "pur": "connect", "cap": "reply", "p2p": 1,
                "ck": "phone", "cc": "KR", "nm": "민지의 폰"})
            .as_object()
            .unwrap()
            {
                m.insert(k.clone(), v.clone());
            }
            m
        };
        let fields: Vec<String> = base.keys().cloned().chain(["x_unknown".to_string()]).collect();
        let values = mutation_values();
        let mut cases: Vec<(Map<String, Value>, Shape, String)> = vec![(base.clone(), Shape::Plain, "기본".into())];
        // 한 필드씩: 모든 값 · 빠짐
        for f in &fields {
            for (i, val) in values.iter().enumerate() {
                let mut m = base.clone();
                m.insert(f.clone(), val.clone());
                cases.push((m, Shape::Plain, format!("{f}=값#{i}")));
            }
            let mut m = base.clone();
            m.remove(f);
            cases.push((m, Shape::Plain, format!("{f} 빠짐")));
        }
        // 구조 변이(필드마다 중복 키 · 정수 자리 실수 · 뒤 글자 · UTF-8 아님 · 객체 아님)
        for i in 0..base.len() {
            cases.push((base.clone(), Shape::DupKey(i), format!("중복 키 #{i}")));
        }
        for i in 0..4 {
            cases.push((base.clone(), Shape::FloatInt(i), format!("실수 #{i}")));
        }
        for sh in [Shape::Trailing, Shape::BadUtf8, Shape::NotObject] {
            cases.push((base.clone(), sh, format!("{sh:?}")));
        }
        // 시계·수명 경계(iat·exp 를 함께) — 창 안팎 ±1초
        for (iat, exp) in [(NOW - 60, NOW - 30), (NOW - 61, NOW - 31), (NOW + 30, NOW + 31), (NOW + 31, NOW + 32), (NOW, NOW + 60), (NOW, NOW + 61), (NOW, NOW), (NOW, NOW - 1)] {
            let mut m = base.clone();
            m.insert("iat".into(), json!(iat));
            m.insert("exp".into(), json!(exp));
            cases.push((m, Shape::Plain, format!("시계 iat={iat} exp={exp}")));
        }
        // 여러 필드를 한꺼번에(결정적 난수 4,000건)
        let mut x: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for n in 0..4000 {
            let mut m = base.clone();
            for _ in 0..(1 + next() % 3) {
                let f = &fields[(next() as usize) % fields.len()];
                if next() % 7 == 0 {
                    m.remove(f);
                } else {
                    m.insert(f.clone(), values[(next() as usize) % values.len()].clone());
                }
            }
            let shape = match next() % 20 {
                0 => Shape::DupKey(next() as usize),
                1 => Shape::FloatInt(next() as usize),
                _ => Shape::Plain,
            };
            cases.push((m, shape, format!("여러 필드 #{n}")));
        }
        let mut dist: std::collections::BTreeMap<&'static str, usize> = Default::default();
        for (i, (m, shape, label)) in cases.iter().enumerate() {
            let mut m = m.clone();
            // 재전송과 섞이지 않게 jti 가 기본값이면 사례마다 새로
            if m.get("jti") == base.get("jti") {
                let mut j = [0u8; 16];
                j[..8].copy_from_slice(&(i as u64).to_be_bytes());
                m.insert("jti".into(), json!(b64url(&j)));
            }
            let bytes = render(&m, *shape);
            let want = oracle(&m, *shape, bytes.len(), &kids, &[0x11; 32]);
            let v = Verifier::new(KeyRing::new(vec![("t1".into(), s.public())]), ctx()).with_clock(|| NOW);
            v.observe_server_time(Some(0));
            let got = match connect(&v, &s.sign_bytes(&bytes)) {
                Ok(_) => "ok",
                Err(r) => r.code(),
            };
            assert_eq!(got, want, "{label}: payload {}", String::from_utf8_lossy(&bytes));
            *dist.entry(got).or_default() += 1;
        }
        println!("서명 퍼저 {}건 — 단계별: {dist:?}", cases.len());
        for code in ["ok", "format", "version", "kid", "lifetime", "expired", "env", "env_key", "account", "client_key", "purpose", "client"] {
            assert!(dist.get(code).copied().unwrap_or(0) > 0, "{code} 단계에 닿은 변이가 없다: {dist:?}");
        }
    }
}
