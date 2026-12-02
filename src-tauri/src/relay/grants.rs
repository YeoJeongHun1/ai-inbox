//! 기기 권한 — 단계·종류·출처·기기 관리 권한·승인자·서버 보류(docs/RELAY.md §7). PC 쪽 최종 판정은 모두 여기서 한다.
//!
//! - **단계**(view < reply < schedule < manage)는 기존 세 열(`can_reply`·`can_schedule`·`can_manage`)로 저장한다 — 옛 판이 같은 DB 를
//!   열어도 뜻이 같다. 세 열은 순서 없는 켜고 끄기라 (답 0·관리 1) 같은 조합이 있을 수 있다 → 단계로 읽을 때는 **내림**(`Level::floor`):
//!   예약은 답+예약일 때만, 관리는 셋 다일 때만.
//! - **올리기는 PC 앞 사람만**(화면 명령 `pc_*`). 원격(rpc)은 낮추기·해제만 — 그것도 기기 관리 권한(`can_approve`)이 살아 있는 기기만.
//! - **종류**는 PC 사람이 고른 값(`kind_confirmed=1`)만 권한 판단에 쓴다. 기기·서버가 알린 값(`kind_hint`)은 표시만 하고 미리 고르지도 않는다.
//! - **QR 기기**(지금 방식)는 저장한 열이 곧 실효 권한이다(종류 미확정이어도 지금 권한 유지). **계정 기기**는 허가증 상한·종류 확정·
//!   서버 보류·"계정 기기 접속" 스위치로 더 낮아진다.
//! - **서버 보류**(`server_hold`)는 서버의 해제 신호(`note client_revoked`·`env_removed`·상태 조회 revoked)로만 켜고, PC 사람의 "보류 풀기"로만 끈다.
//!   서버가 거짓 신호를 보내도 피해는 "멈춤"뿐이다(낮추기 전용).

// 전송(연결 스레드·직접 연결)·계정 연결(허가증)이 부르는 인터페이스가 있다 — 그 연결이 붙기 전 판의 본 빌드에서는 쓰이지 않는 것이 있다(시험은 모두 쓴다)
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::VecDeque;
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::{db, time};

pub type RpcErr = (&'static str, String);

// ── 단계 · 종류 · 출처 ──────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    View,
    Reply,
    Schedule,
    Manage,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::View => "view",
            Level::Reply => "reply",
            Level::Schedule => "schedule",
            Level::Manage => "manage",
        }
    }

    pub fn parse(s: &str) -> Option<Level> {
        match s {
            "view" => Some(Level::View),
            "reply" => Some(Level::Reply),
            "schedule" => Some(Level::Schedule),
            "manage" => Some(Level::Manage),
            _ => None,
        }
    }

    /// 단계 → 세 열(투영)
    pub fn flags(self) -> Flags {
        Flags { reply: self >= Level::Reply, schedule: self >= Level::Schedule, manage: self >= Level::Manage }
    }

    /// 순서 없는 세 값 → 단계(내림). 예약은 답+예약일 때만, 관리는 셋 다일 때만 — (답 0·관리 1) 은 view
    pub fn floor(f: Flags) -> Level {
        if f.reply && f.schedule && f.manage {
            Level::Manage
        } else if f.reply && f.schedule {
            Level::Schedule
        } else if f.reply {
            Level::Reply
        } else {
            Level::View
        }
    }
}

/// 기존 세 열(순서 없는 켜고 끄기)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Flags {
    pub reply: bool,
    pub schedule: bool,
    pub manage: bool,
}

impl Flags {
    pub const NONE: Flags = Flags { reply: false, schedule: false, manage: false };

    pub fn and(self, o: Flags) -> Flags {
        Flags { reply: self.reply && o.reply, schedule: self.schedule && o.schedule, manage: self.manage && o.manage }
    }

    /// self 의 켜진 값이 모두 o 에도 켜져 있나(= o 에서 self 로 가는 것은 낮추기뿐)
    pub fn within(self, o: Flags) -> bool {
        (!self.reply || o.reply) && (!self.schedule || o.schedule) && (!self.manage || o.manage)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Phone,
    Web,
    Desktop,
    Unknown,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Phone => "phone",
            Kind::Web => "web",
            Kind::Desktop => "desktop",
            Kind::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "phone" => Some(Kind::Phone),
            "web" => Some(Kind::Web),
            "desktop" => Some(Kind::Desktop),
            "unknown" => Some(Kind::Unknown),
            _ => None,
        }
    }

    /// 사람이 고를 수 있는 종류(폰·웹·데스크톱) — `unknown` 은 "고르지 않음"
    pub fn chosen(s: Option<&str>) -> Option<Kind> {
        s.and_then(Kind::parse).filter(|k| *k != Kind::Unknown)
    }

    /// 기기가 알린 앱 문자열(`hello.app`)로 짐작 — **힌트일 뿐**(표시만, 미리 고르지 않음). 웹은 꼬리가 `+web`
    pub fn hint_from_app(app: &str) -> Option<Kind> {
        let a = app.trim();
        if a.is_empty() {
            None
        } else if a.ends_with("+web") {
            Some(Kind::Web)
        } else if a.ends_with("+desktop") {
            Some(Kind::Desktop)
        } else {
            Some(Kind::Phone)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// PC 화면의 QR·코드로 들어온 기기(지금 방식 — 허가증 없음)
    Qr,
    /// 계정 디렉터리와 묶인 기기(접속마다 서버 허가증)
    Account,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Origin::Qr => "qr",
            Origin::Account => "account",
        }
    }
}

// ── 기기 행 ─────────────────────────────────────────────────────────────────

/// `relay_device` 한 행(v15 전체)
#[derive(Clone, Debug)]
pub struct Grant {
    pub pid: String,
    pub name: String,
    pub phone_pub: String,
    /// 저장한 세 열(PC 사람이 정한 값)
    pub stored: Flags,
    pub origin: Origin,
    /// PC 사람이 확정한 종류(확정 전엔 unknown)
    pub kind: Kind,
    pub kind_confirmed: bool,
    /// 기기 관리 권한(저장값) — 실제로 쓰려면 `approve_ok`(쓸 때마다 자격 확인)
    pub can_approve: bool,
    /// 원격 승인(방법 C)으로 들인 기기면 승인한 기기 pid
    pub approved_by: Option<String>,
    pub server_hold: bool,
    /// client_revoked · env_removed · lookup_revoked
    pub hold_reason: Option<String>,
    pub hold_at: Option<String>,
    /// 계정 디렉터리의 클라이언트 id(계정 기기만) — connect 허가증의 cid 대조 기준
    pub cid: Option<String>,
    /// 허가증으로 **검증된** 계정(hex16). 기존 `acct`(폰이 알린 푸시 표지)와 다르다 — 권한 판단에는 이것만
    pub permit_acct: Option<String>,
    pub last_permit_ok_at: Option<String>,
    pub last_permit_cap: Option<Level>,
    pub last_permit_p2p: Option<bool>,
    /// 원격 승인 기기가 "답하기"를 청한 때 — PC 에 대기로 보인다
    pub reply_requested_at: Option<String>,
    /// 마지막 hello.app(기기가 알린 값 — 종류 힌트의 근거)
    pub app: Option<String>,
    /// 마지막 경로 relay · direct · lan (아직 없음)
    pub path: Option<String>,
    pub created_at: String,
    pub last_seen: Option<String>,
    pub ticket: Option<String>,
    /// 폰이 알린 계정 표지(푸시 묶음용, 검증 안 됨) — 권한에 쓰지 않는다
    pub acct: Option<String>,
}

impl Grant {
    /// 기기가 알린 종류(`hello.app` 꼬리) — 표시만, 미리 고르지 않는다
    pub fn kind_hint(&self) -> Option<Kind> {
        self.app.as_deref().and_then(Kind::hint_from_app)
    }
}

const COLS: &str = "pid, name, phone_pub, can_reply, can_schedule, can_manage, origin, kind, kind_confirmed, can_approve, approved_by,
    server_hold, hold_reason, hold_at, cid, permit_acct, last_permit_ok_at, last_permit_cap, last_permit_p2p, reply_requested_at, app, path,
    created_at, last_seen, ticket, acct";

fn read_row(r: &rusqlite::Row) -> rusqlite::Result<Grant> {
    let b = |i: usize| -> rusqlite::Result<bool> { Ok(r.get::<_, i64>(i)? != 0) };
    let origin: String = r.get(6)?;
    let kind: String = r.get(7)?;
    Ok(Grant {
        pid: r.get(0)?,
        name: r.get(1)?,
        phone_pub: r.get(2)?,
        stored: Flags { reply: b(3)?, schedule: b(4)?, manage: b(5)? },
        // 모르는 값(손상)은 더 좁은 쪽 — 계정 기기(상한이 걸린다)
        origin: if origin == "qr" { Origin::Qr } else { Origin::Account },
        kind: Kind::parse(&kind).unwrap_or(Kind::Unknown),
        // 확정 표시가 있어도 종류가 unknown 이면 확정이 아니다(손상·위조 행)
        kind_confirmed: b(8)? && Kind::parse(&kind).is_some_and(|k| k != Kind::Unknown),
        can_approve: b(9)?,
        approved_by: r.get(10)?,
        server_hold: b(11)?,
        hold_reason: r.get(12)?,
        hold_at: r.get(13)?,
        cid: r.get(14)?,
        permit_acct: r.get(15)?,
        last_permit_ok_at: r.get(16)?,
        last_permit_cap: r.get::<_, Option<String>>(17)?.as_deref().and_then(Level::parse),
        last_permit_p2p: r.get::<_, Option<i64>>(18)?.map(|v| v != 0),
        reply_requested_at: r.get(19)?,
        app: r.get(20)?,
        path: r.get(21)?,
        created_at: r.get(22)?,
        last_seen: r.get(23)?,
        ticket: r.get(24)?,
        acct: r.get(25)?,
    })
}

pub fn load(conn: &Connection, pid: &str) -> Option<Grant> {
    conn.query_row(&format!("SELECT {COLS} FROM relay_device WHERE pid = ?1"), params![pid], read_row).optional().ok().flatten()
}

pub fn load_all(conn: &Connection) -> Vec<Grant> {
    let Ok(mut st) = conn.prepare(&format!("SELECT {COLS} FROM relay_device ORDER BY created_at, pid")) else {
        return vec![];
    };
    st.query_map([], read_row).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

pub fn by_cid(conn: &Connection, cid: &str) -> Option<Grant> {
    conn.query_row(&format!("SELECT {COLS} FROM relay_device WHERE cid = ?1 AND origin = 'account'"), params![cid], read_row)
        .optional()
        .ok()
        .flatten()
}

/// 같은 계정 클라이언트(cid)의 기기 행 **전부**(출처와 무관) — 서버 해제·보류는 이 모두에 닿아야 한다.
/// 빈 cid 는 아무 행도 가리키지 않는다(빈 문자열로 모든 빈 행을 멈추지 않게)
pub fn all_by_cid(conn: &Connection, cid: &str) -> Vec<Grant> {
    if cid.is_empty() {
        return vec![];
    }
    let Ok(mut st) = conn.prepare(&format!("SELECT {COLS} FROM relay_device WHERE cid = ?1 ORDER BY created_at, pid")) else {
        return vec![];
    };
    st.query_map(params![cid], read_row).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

/// 이 cid 를 이미 가진 기기 행이 있나(`except` = 그 pid 는 빼고). 계정 클라이언트 하나 = 기기 행 하나(부분 UNIQUE 인덱스 `relay_device_cid`)
pub fn cid_taken(conn: &Connection, cid: &str, except: Option<&str>) -> bool {
    !cid.is_empty()
        && conn
            .query_row("SELECT COUNT(*) FROM relay_device WHERE cid = ?1 AND pid IS NOT ?2", params![cid, except], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)
            .unwrap_or(true) // 확인할 수 없으면 있는 것으로(안전 쪽 — 거절)
}

/// 같은 계정 클라이언트가 이미 이 PC 에 연결돼 있을 때의 거절 문구(다시 페어링·원격 승인·claim 공통)
pub const CID_TAKEN: &str = "이 계정 기기는 이 PC 에 이미 연결돼 있습니다 — PC 의 기기 목록에서 먼저 해제하세요";

fn children_of(conn: &Connection, pid: &str) -> Vec<String> {
    conn.prepare("SELECT pid FROM relay_device WHERE approved_by = ?1 ORDER BY created_at")
        .and_then(|mut st| st.query_map(params![pid], |r| r.get(0)).map(|r| r.flatten().collect()))
        .unwrap_or_default()
}

// ── 환경 쪽 스위치(§5-7) ─────────────────────────────────────────────────────

/// 계정 기기 접속(기본 켬) — 끄면 허가증 기기는 전부 거절, QR 기기는 그대로
pub const ACCOUNT_SWITCH: &str = "remote.account";
/// 원격으로 새 기기 들이기(방법 C, 기본 켬) — 끄면 `offer_bind` 거절. QR·코드(PC 앞에서 여는 것)는 무관
pub const LINK_SWITCH: &str = "remote.link";
/// 직접 연결 — **0.12.0 은 기본 꺼짐**("1" 일 때만, [`p2p_switch_on`]). 판정·효과는 전송 쪽(`p2p::p2p_enabled`)이
/// 이 값과 빌드 기능·서버 킬 스위치·허가증 p2p 를 함께 본다. 설계 §5-7 의 "기본 1" 은 출시 게이트(성공률 측정·퍼즈·리뷰·출시 승인) 뒤에
pub const P2P_SWITCH: &str = "remote.p2p";

/// 직접 연결 설정이 켜져 있나 — 값이 "1" 일 때만(없으면 꺼짐). 화면·전송·권한이 모두 이 함수를 쓴다
pub fn p2p_switch_on(conn: &Connection) -> bool {
    db::get_meta(conn, P2P_SWITCH).as_deref() == Some("1")
}
/// 원격 활동 알림: "1" 켬 · "0" 끔 · 없음 = 기본(계정 기기가 답 이상이면 켬)
pub const NOTIFY_SETTING: &str = "remote.notify";

pub fn switch_on(conn: &Connection, key: &str) -> bool {
    db::get_meta(conn, key).as_deref() != Some("0")
}

/// 이 PC 가 묶인 계정(허가증 `acct` 와 같은 hex16) — 계정 연결 쪽이 등록 때 남긴다. 없으면 계정 기기는 아무것도 못 한다
pub const BOUND_ACCT_META: &str = "remote.acct";

pub fn bound_acct(conn: &Connection) -> Option<String> {
    db::get_meta(conn, BOUND_ACCT_META).filter(|a| a.len() == 16 && a.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 전권·확인 불가 세션으로 가는 계정 기기의 말을 PC 확인 없이 바로 넣기(기기별, 기본 끔 — 종류 확정 기기만 켤 수 있다)
fn bypass_direct_key(pid: &str) -> String {
    format!("remote.bypass_direct.{pid}")
}

/// QR 기기에도 같은 규칙(전권·확인 불가 세션이면 PC 확인)을 쓸지(기본 끔 — 지금 동작 유지)
pub const QR_PERM_CONFIRM: &str = "remote.qr_perm_confirm";

/// 0.14.0 — **기기 관리 권한의 뜻이 넓어졌다**(허용 확인·질문 답 · "항상 허용" · 세션 권한 모드·모델·effort · 대화 압축·비우기 · 이미지·작업 위임 허용).
/// 이 판으로 처음 켜질 때 이미 그 권한이 있던 기기를 한 번 적어 두고(`WIDEN_META` — 쉼표로 이은 pid), 화면(설정 › 폰 연결)이 띠와 기기 강조로 알린다.
/// 사용자가 [확인했습니다]를 누르면 비운다. 새로 주는 권한은 확인 창이 넓어진 뜻을 보여 주므로 적지 않는다
pub const WIDEN_META: &str = "notice.approve_widen";
const WIDEN_CHECKED: &str = "notice.approve_widen.checked";

/// 앱 시작 때 한 번(이미 봤으면 아무것도 하지 않는다)
pub fn widen_init(conn: &Connection) {
    if db::get_meta(conn, WIDEN_CHECKED).is_some() {
        return;
    }
    let pids: Vec<String> = load_all(conn).into_iter().filter(|g| g.can_approve).map(|g| g.pid).collect();
    if !pids.is_empty() {
        let _ = db::set_meta(conn, WIDEN_META, &pids.join(","));
    }
    let _ = db::set_meta(conn, WIDEN_CHECKED, "1");
}

/// 알릴 기기(아직 그 권한이 있는 것만)
pub fn widen_pending(conn: &Connection) -> Vec<String> {
    let Some(raw) = db::get_meta(conn, WIDEN_META) else { return Vec::new() };
    let now: Vec<Grant> = load_all(conn);
    raw.split(',').filter(|p| now.iter().any(|g| g.pid == *p && g.can_approve)).map(str::to_string).collect()
}

/// [확인했습니다] — 띠·강조를 끈다
pub fn widen_ack(conn: &Connection) {
    let _ = db::set_meta(conn, WIDEN_META, "");
}

pub fn bypass_direct(conn: &Connection, pid: &str) -> bool {
    db::get_meta(conn, &bypass_direct_key(pid)).as_deref() == Some("1")
}

// ── 실효 권한(§5-3) ─────────────────────────────────────────────────────────

/// 계정 기기의 천장: 마지막 허가증 상한(없으면 보기만) · 종류 미확정이면 답까지
pub fn account_cap(g: &Grant) -> Level {
    let cap = g.last_permit_cap.unwrap_or(Level::View);
    if g.kind_confirmed { cap } else { cap.min(Level::Reply) }
}

/// 계정 기기가 지금 이 PC 의 계정으로 검증된 기기인가(스위치 켬 · 검증된 계정 == PC 가 묶인 계정)
fn account_live(conn: &Connection, g: &Grant) -> bool {
    switch_on(conn, ACCOUNT_SWITCH) && g.permit_acct.is_some() && g.permit_acct == bound_acct(conn)
}

/// 접속 중 rpc·hello 가 쓰는 실효 권한(요청마다 다시 계산한다 — 직접 통로도 같다)
pub fn effective(conn: &Connection, g: &Grant) -> Flags {
    if g.server_hold {
        return Flags::NONE;
    }
    match g.origin {
        // 지금 권한 유지(종류 미확정이어도 — QR 은 PC 앞에서 6자리로 허용한 기기)
        Origin::Qr => g.stored,
        Origin::Account if !account_live(conn, g) => Flags::NONE,
        Origin::Account => g.stored.and(account_cap(g).flags()),
    }
}

/// 계정 기기의 열린 통로 재확인 기한(R3): 마지막 허가증 + 16분이 지나면 통로(중계·직접)를 닫는다. QR 기기는 해당 없음
pub const RECHECK_CLOSE: Duration = Duration::minutes(16);

/// 지금 이 기기의 통로를 닫아야 하나(전송 쪽이 주기적으로 본다) — 계정 기기: 허가증 16분 초과·보류·접속 끔·계정 불일치
pub fn must_close(conn: &Connection, g: &Grant, now: DateTime<Utc>) -> bool {
    if g.server_hold {
        return true;
    }
    match g.origin {
        Origin::Qr => false,
        Origin::Account => !account_live(conn, g) || g.last_permit_ok_at.as_deref().and_then(time::parse).is_none_or(|t| now - t > RECHECK_CLOSE),
    }
}

/// 직접 통로 `hello{p2p_sid}` 를 받아도 되나(R6). `same_pid_relay` = 그 sid 의 offer 가 같은 pid 의 중계 통로에서 왔다(전송 쪽 판정, sid 는 1회용).
/// QR 기기는 그것만으로 통과(중계 통로가 이미 Noise 로 인증), 계정 기기는 여기에 허가증 16분 안
pub fn direct_hello_ok(conn: &Connection, g: &Grant, same_pid_relay: bool, now: DateTime<Utc>) -> bool {
    same_pid_relay && !must_close(conn, g, now)
}

/// 중계 통로에서 첨부(`att`·`att_get`)를 막나(R16) — 계정 기기면 caps 와 무관하게 막는다. QR 기기는 그대로
pub fn relay_text_only(g: &Grant) -> bool {
    g.origin == Origin::Account
}

/// 직접 연결의 기기 쪽 조건(R17 의 일부): PC 설정 `remote.p2p` 켬 ∧ (계정 기기면 마지막 허가증 p2p=1).
/// 빌드 플래그·`ready.p2p`·env 묶음(단독 PC 는 거짓)은 전송 쪽 `p2p_enabled()` 가 함께 본다
pub fn p2p_allowed(conn: &Connection, g: &Grant) -> bool {
    p2p_switch_on(conn)
        && !g.server_hold
        && match g.origin {
            Origin::Qr => true,
            Origin::Account => account_live(conn, g) && g.last_permit_p2p == Some(true),
        }
}

pub fn effective_level(conn: &Connection, g: &Grant) -> Level {
    Level::floor(effective(conn, g))
}

/// 기기 관리 권한을 지금 쓸 수 있나: 저장값 + 종류 확정 + 보류 아님 + **실효 단계 manage**
pub fn approve_ok(conn: &Connection, g: &Grant) -> bool {
    g.can_approve && g.kind_confirmed && !g.server_hold && effective_level(conn, g) == Level::Manage
}

/// 미사용 만료(일) — QR 기기는 없음, 계정 기기는 종류(확정값)로: 웹 30 · 종류 미확정 30 · 폰·데스크톱 180
pub fn idle_limit_days(g: &Grant) -> Option<i64> {
    match g.origin {
        Origin::Qr => None,
        Origin::Account if !g.kind_confirmed => Some(30),
        Origin::Account => Some(match g.kind {
            Kind::Phone | Kind::Desktop => 180,
            Kind::Web | Kind::Unknown => 30,
        }),
    }
}

/// 원격 활동을 PC 에 알릴까(설정 `remote.notify`)
#[allow(dead_code)] // 연결 스레드·계정 연결이 부르는 인터페이스(아직 연결 전)
pub fn notify_wanted(conn: &Connection, g: &Grant) -> bool {
    match db::get_meta(conn, NOTIFY_SETTING).as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => g.origin == Origin::Account && effective_level(conn, g) >= Level::Reply,
    }
}

// ── 허용 창 한도(§5-10) ─────────────────────────────────────────────────────

/// 허용 창(페어링·claim·환경 등록 확인)은 시간당 10번까지, 넘으면 1시간 동안 자동 거절
pub const WINDOWS_PER_HOUR: usize = 10;
const HOUR: StdDuration = StdDuration::from_secs(3600);

#[derive(Default)]
pub struct WindowLog {
    opened: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

impl WindowLog {
    /// 창을 하나 더 열어도 되나(되면 센다)
    pub fn admit(&mut self, now: Instant) -> bool {
        if let Some(until) = self.blocked_until {
            if now < until {
                return false;
            }
            self.blocked_until = None;
            self.opened.clear();
        }
        while self.opened.front().is_some_and(|t| now.saturating_duration_since(*t) >= HOUR) {
            self.opened.pop_front();
        }
        if self.opened.len() >= WINDOWS_PER_HOUR {
            self.blocked_until = Some(now + HOUR);
            return false;
        }
        self.opened.push_back(now);
        true
    }

    pub fn blocked(&self, now: Instant) -> bool {
        self.blocked_until.is_some_and(|u| now < u)
    }
}

// ── 페어링 결정(허용 창) ─────────────────────────────────────────────────────

/// 허용 창에서 사람이 고른 것 — 연결 스레드가 새 기기 행을 만들 때 쓴다(`insert_device`).
/// `kind` = None 이면 고르지 않은 것(미확정 · 보기만). 화면에 보여 준 확인 코드(`sas`)의 요청에만 쓴다.
#[derive(Clone, Debug, PartialEq)]
pub struct PairGrant {
    pub sas: String,
    pub level: Level,
    pub kind: Option<Kind>,
}

/// 새 기기 행
pub struct NewDevice<'a> {
    pub pid: &'a str,
    /// 기기가 알린 이름(원문 — 여기서 표준화한다)
    pub name: &'a str,
    /// 상대 Noise 정적 공개키(hex)
    pub phone_pub: &'a str,
    pub ticket: Option<String>,
    pub acct: Option<String>,
    pub app: Option<String>,
    pub origin: Origin,
    pub cid: Option<String>,
    /// 허가증으로 검증된 계정(계정 기기만)
    pub permit_acct: Option<String>,
    /// PC 사람이 고른 종류(None = 고르지 않음)
    pub kind: Option<Kind>,
    pub level: Level,
    /// 원격 승인(방법 C)으로 들일 때 승인한 기기
    pub approved_by: Option<String>,
    pub reply_requested: bool,
}

/// 새 기기를 허용 목록에 넣는다. 규칙: 종류를 고르지 않았거나 원격 승인(방법 C)이면 **보기만**(올리기는 종류 확정 뒤 PC 사람만),
/// 기기 관리 권한은 늘 0.
pub fn insert_device(conn: &Connection, nd: &NewDevice, now: DateTime<Utc>) -> Result<Grant, String> {
    // 계정 클라이언트 하나 = 기기 행 하나 — 같은 cid 로 두 번째 행을 만들지 않는다(서버 해제가 한 행만 멈추는 틈).
    // 교체(기존 행을 지우고 새로)는 하지 않는다: 원격 승인(방법 C)이 기존 기기를 사실상 해제·낮추는 길이 되므로. 사람이 PC 에서 먼저 해제한다
    let cid = nd.cid.as_deref().filter(|c| !c.is_empty());
    if let Some(c) = cid {
        if cid_taken(conn, c, None) {
            return Err(CID_TAKEN.into());
        }
    }
    let remote_link = nd.approved_by.is_some();
    let kind = if remote_link { None } else { nd.kind.filter(|k| *k != Kind::Unknown) };
    let level = if kind.is_none() { Level::View } else { nd.level };
    let f = level.flags();
    let at = iso(now);
    conn.execute(
        "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, created_at, last_seen, ticket, acct,
                                   origin, kind, kind_confirmed, can_approve, approved_by, cid, permit_acct, app, reply_requested_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13, ?14, ?15, ?16, ?17)",
        params![
            nd.pid,
            super::names::standardize(nd.name),
            nd.phone_pub,
            f.reply as i64,
            f.schedule as i64,
            f.manage as i64,
            at,
            nd.ticket,
            nd.acct,
            nd.origin.name(),
            kind.unwrap_or(Kind::Unknown).name(),
            kind.is_some() as i64,
            nd.approved_by,
            cid,
            nd.permit_acct,
            nd.app.as_deref().map(clean_app),
            (nd.reply_requested && remote_link).then(|| at.clone()),
        ],
    )
    .map_err(|e| e.to_string())?;
    load(conn, nd.pid).ok_or_else(|| "기기를 저장하지 못했습니다".into())
}

fn clean_app(app: &str) -> String {
    app.chars().filter(|c| !c.is_control()).take(64).collect()
}

fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// 연결 hello 때: 기기가 알린 앱 문자열을 남긴다(종류 힌트의 근거 — 확정값은 건드리지 않는다)
pub fn note_hello(conn: &Connection, pid: &str, app: Option<&str>) {
    let Some(app) = app.map(clean_app).filter(|a| !a.is_empty()) else { return };
    let _ = conn.execute("UPDATE relay_device SET app = ?2 WHERE pid = ?1", params![pid, app]);
}

/// 접속 기록(경로만 — IP 없음, 90일). 경로는 relay · direct · lan
pub const ACCESS_KEEP_DAYS: i64 = 90;
pub fn record_access(conn: &Connection, pid: &str, path: &str, now: DateTime<Utc>) -> Result<(), String> {
    if !matches!(path, "relay" | "direct" | "lan") {
        return Err("경로는 relay · direct · lan".into());
    }
    conn.execute("INSERT INTO relay_access (pid, at, path) VALUES (?1, ?2, ?3)", params![pid, iso(now), path]).map_err(|e| e.to_string())?;
    conn.execute("UPDATE relay_device SET path = ?2 WHERE pid = ?1", params![pid, path]).map_err(|e| e.to_string())?;
    let _ = conn.execute("DELETE FROM relay_access WHERE at < ?1", params![iso(now - Duration::days(ACCESS_KEEP_DAYS))]);
    Ok(())
}

// ── 허가증 기록 · 최근 유효 허가증(§5-3) ─────────────────────────────────────

/// 예약 발사·대기 답 전달 때 허가증 최근성(일)
pub const PERMIT_FRESH_DAYS: i64 = 7;

/// 허가증 검증에 성공했다(허가증 검증은 계정 연결 쪽이 한다 — 여기에는 결과만). `acct` = 허가증의 계정(검증된 값).
/// **보류는 풀지 않는다**(PC 사람만, R2)
pub fn record_permit_ok(conn: &Connection, pid: &str, cap: Level, p2p: bool, acct: &str, now: DateTime<Utc>) -> Result<(), String> {
    conn.execute(
        "UPDATE relay_device SET last_permit_ok_at = ?2, last_permit_cap = ?3, last_permit_p2p = ?4, permit_acct = ?5 WHERE pid = ?1",
        params![pid, iso(now), cap.name(), p2p as i64, acct],
    )
    .map_err(|e| e.to_string())
    .map(|_| ())
}

/// "최근 유효 허가증"을 읽는 곳 — 기본은 DB(`relay_device.last_permit_*`). 시험은 가짜 시계를 넣는다
pub trait PermitClock {
    fn last_ok(&self, conn: &Connection, pid: &str) -> Option<(DateTime<Utc>, Level)>;
}

pub struct DbPermitClock;

impl PermitClock for DbPermitClock {
    fn last_ok(&self, conn: &Connection, pid: &str) -> Option<(DateTime<Utc>, Level)> {
        let g = load(conn, pid)?;
        Some((time::parse(g.last_permit_ok_at.as_deref()?)?, g.last_permit_cap?))
    }
}

pub const SERVER_REVOKED_NOTE: &str = "서버에서 이 기기의 연결이 해제됨 — PC 에서 확인하세요";
pub const PERMIT_STALE_NOTE: &str = "이 기기의 계정 확인이 7일 넘게 없었음 — PC 에서 확인하세요";

/// 계정 기기의 마지막 허가증이 7일 안인가 — (예, 상한)
fn fresh_cap(conn: &Connection, g: &Grant, now: DateTime<Utc>, clock: &dyn PermitClock) -> Option<Level> {
    match clock.last_ok(conn, &g.pid) {
        Some((at, cap)) if now - at <= Duration::days(PERMIT_FRESH_DAYS) => Some(if g.kind_confirmed { cap } else { cap.min(Level::Reply) }),
        _ => None,
    }
}

/// 예약 발사 순간의 기기 판정(폰·웹이 만든 예약)
#[derive(Debug, PartialEq)]
pub enum FireGate {
    /// 이 권한으로 기존 검사를 계속한다
    Pass(Flags),
    /// 발사하지 않고 held(사유 코드, 알림 문구)
    Hold(&'static str, &'static str),
    /// 기기가 없다(해제됨)
    Gone,
}

pub fn fire_gate(conn: &Connection, pid: &str, now: DateTime<Utc>, clock: &dyn PermitClock) -> FireGate {
    let Some(g) = load(conn, pid) else { return FireGate::Gone };
    if g.server_hold {
        return FireGate::Hold("server_revoked", SERVER_REVOKED_NOTE);
    }
    match g.origin {
        Origin::Qr => FireGate::Pass(g.stored),
        // 계정 기기 접속을 껐거나 PC 가 다른 계정에 묶였다 — 권한 없음(기존 겹이 failed 로 끝낸다)
        Origin::Account if !account_live(conn, &g) => FireGate::Pass(Flags::NONE),
        Origin::Account => match fresh_cap(conn, &g, now, clock) {
            Some(cap) => FireGate::Pass(g.stored.and(cap.flags())),
            None => FireGate::Hold("permit_stale", PERMIT_STALE_NOTE),
        },
    }
}

/// 대기열의 기기 줄을 세션에 넣기 직전의 판정
#[derive(Debug, PartialEq)]
pub enum DeliverGate {
    /// 이 권한으로 기존 검사(기기 허용·멈춤·세션 차단)를 계속한다
    Pass(Flags),
    /// PC 확인으로 돌린다(문구)
    Confirm(&'static str),
    /// 넣지 않는다(문구) — 예약 줄이면 회차가 held 로 돌아간다
    Reject(&'static str),
}

/// `from_sched` = 예약에서 온 줄 · `pc_approved` = PC 앞 사람이 이 줄을 확인에서 허용했다
pub fn deliver_gate(conn: &Connection, pid: &str, now: DateTime<Utc>, from_sched: bool, pc_approved: bool, clock: &dyn PermitClock) -> DeliverGate {
    let Some(g) = load(conn, pid) else { return DeliverGate::Pass(Flags::NONE) };
    let account_on = account_live(conn, &g);
    let fresh = match g.origin {
        Origin::Qr => Some(Level::Manage),
        Origin::Account => fresh_cap(conn, &g, now, clock),
    };
    let blocked = if g.server_hold {
        Some(SERVER_REVOKED_NOTE)
    } else if fresh.is_none() {
        Some(PERMIT_STALE_NOTE)
    } else {
        None
    };
    let flags = |cap: Level| match g.origin {
        Origin::Qr => g.stored,
        Origin::Account if !account_on => Flags::NONE,
        Origin::Account => g.stored.and(cap.flags()),
    };
    match blocked {
        None => DeliverGate::Pass(flags(fresh.unwrap_or(Level::View))),
        Some(note) if from_sched => DeliverGate::Reject(note),
        Some(note) if !pc_approved => DeliverGate::Confirm(note),
        // PC 앞 사람이 이 말을 보고 허용했다 — 보류와 무관하게 저장값으로(계정 기기는 마지막 상한까지)
        Some(_) => DeliverGate::Pass(flags(account_cap(&g))),
    }
}

/// 이 기기의 말이 전권(`bypassPermissions`) 또는 권한 모드 확인 불가 세션으로 가면 PC 확인을 거쳐야 하나(§5-9).
/// 계정 기기는 기본 예(기기별 "전권 세션 바로 전달"을 켜면 아니오), QR 기기는 기본 아니오(설정 `remote.qr_perm_confirm` 으로 같은 규칙).
/// "CLI 설정 따르기"(0.14.0 기본 켬)로 이어 실행이 CLI 설정의 전부 허용을 물려받을 수 있는 세션도 전권으로 본다(`cli_prefs::inherited_bypass`) ·
/// 세션 제어로 전부 허용(bypassPermissions · danger-full-access)을 덮어쓴 세션도(`session_ctl::bypass_override`)
pub fn needs_pc_confirm(conn: &Connection, pid: &str, sid: &str) -> bool {
    let Some(g) = load(conn, pid) else { return false };
    // 폰이 바꾼 전부 허용(세션 설정 · [허용하고 모드 바꾸기]) — QR·계정 기기 모두, 설정 "폰이 전부 허용으로 바꾼 세션은 PC 확인"(기본 켬)
    if crate::session_ctl::phone_full_override(conn, sid) && crate::relay::ctl_rpc::confirm_on(conn) {
        return true;
    }
    let rule_on = match g.origin {
        Origin::Account => !bypass_direct(conn, pid),
        Origin::Qr => db::get_meta(conn, QR_PERM_CONFIRM).as_deref() == Some("1"),
    };
    rule_on
        && (matches!(crate::sched::perm_kind(crate::sched::last_permission_mode(conn, sid).as_deref()), "bypass" | "unknown")
            || crate::cli_prefs::inherited_bypass(conn, sid)
            || crate::session_ctl::bypass_override(conn, sid))
}

// ── 서버 보류(§5-8) ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldCause {
    /// 서버 `note client_revoked`
    ClientRevoked,
    /// 서버 `note env_removed` — 이 환경의 계정 기기 전부
    EnvRemoved,
    /// 서버 상태 조회(`GET /remote/envs/{env}/clients/{cid}`)가 revoked
    LookupRevoked,
}

impl HoldCause {
    pub fn name(self) -> &'static str {
        match self {
            HoldCause::ClientRevoked => "client_revoked",
            HoldCause::EnvRemoved => "env_removed",
            HoldCause::LookupRevoked => "lookup_revoked",
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct HoldReport {
    pub pid: String,
    /// PC 확인으로 돌린 대기 답 수
    pub to_confirm: usize,
    /// 넣지 않은 예약 줄 수(회차는 held 로)
    pub sched_rejected: usize,
    /// 이 기기가 들여 보기만으로 낮춘 기기
    pub lowered: Vec<String>,
}

const FROM_SCHED: &str = "(sched IS NOT NULL OR EXISTS (SELECT 1 FROM schedule_run x WHERE x.reply_id = conoti_reply.reply_id))";

/// 계정 클라이언트 id 로 보류(`note client_revoked` · 상태 조회 revoked) — 그 cid 의 기기 행 **전부**(옛 판이 남긴 중복 행까지).
/// 모르는 cid 면 None. 보고는 하나로 모은다(pid = 첫 행)
pub fn hold_by_cid(conn: &Connection, shared: &super::Shared, cid: &str, cause: HoldCause) -> Option<HoldReport> {
    let mut all = all_by_cid(conn, cid).into_iter().map(|g| hold(conn, shared, &g.pid, cause));
    let mut rep = all.next()?;
    for r in all {
        rep.to_confirm += r.to_confirm;
        rep.sched_rejected += r.sched_rejected;
        rep.lowered.extend(r.lowered);
    }
    Some(rep)
}

/// 환경이 계정에서 빠짐(`note env_removed`) — 계정 기기 전부 보류(QR 기기는 그대로)
pub fn hold_all_account(conn: &Connection, shared: &super::Shared) -> Vec<HoldReport> {
    load_all(conn).into_iter().filter(|g| g.origin == Origin::Account).map(|g| hold(conn, shared, &g.pid, HoldCause::EnvRemoved)).collect()
}

/// 기기를 지우지 않고 멈춘다(서버 신호로만 부른다 — 로컬 허가증 검증 실패로는 부르지 않는다, R2):
/// 열린 통로 닫기 · 대기 답은 PC 확인으로 · 예약 줄은 넣지 않음(회차 held) · 이 기기가 들인 기기는 보기만으로 낮추고 PC 확인 대기.
/// 걸려 있는 예약은 발사 때 `fire_gate` 가 held 로 둔다. 이미 보류 중이면 처음 시각·사유를 그대로 둔다.
pub fn hold(conn: &Connection, shared: &super::Shared, pid: &str, cause: HoldCause) -> HoldReport {
    let mut rep = HoldReport { pid: pid.to_string(), ..Default::default() };
    let _ = conn.execute(
        "UPDATE relay_device SET server_hold = 1, hold_reason = ?2, hold_at = ?3 WHERE pid = ?1 AND server_hold = 0",
        params![pid, cause.name(), time::now_iso()],
    );
    rep.sched_rejected = conn
        .execute(
            &format!("UPDATE conoti_reply SET state = 'rejected', note = ?2 WHERE device = ?1 AND state IN ('delivering', 'confirm') AND {FROM_SCHED}"),
            params![pid, SERVER_REVOKED_NOTE],
        )
        .unwrap_or(0);
    rep.to_confirm = conn
        .execute(
            &format!(
                "UPDATE conoti_reply SET state = 'confirm', acked = NULL, note = ?2 WHERE device = ?1 AND state IN ('delivering', 'confirm') AND NOT {FROM_SCHED}"
            ),
            params![pid, SERVER_REVOKED_NOTE],
        )
        .unwrap_or(0);
    rep.lowered = lower_children(conn, pid);
    shared.note_demoted(&rep.lowered);
    if let Ok(mut d) = shared.dropped.lock() {
        d.push(pid.to_string()); // 열린 통로(중계·직접)를 닫는다
    }
    shared.bump_changed();
    shared.poke_mirror(); // 서버 미러에 hold 를(표시용 — 판정은 이 PC)
    let name = load(conn, pid).map(|g| g.name).unwrap_or_default();
    shared.notify_ui("relay-device-hold", json!({"pid": pid, "name": name, "lowered": rep.lowered.len()}));
    rep
}

/// 승인한 기기가 보류·해제되면 그 기기가 들인 기기(그 아래까지)를 보기만으로 낮추고 PC 확인을 기다린다.
/// "확인 대기"는 열로 두지 않고 승인자의 상태(보류·없음)에서 계산해 기기 목록에 보인다(`approver_state`)
pub(crate) fn lower_children(conn: &Connection, pid: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut queue = children_of(conn, pid);
    while let Some(c) = queue.pop() {
        if c == pid || out.contains(&c) {
            continue;
        }
        let _ = conn.execute("UPDATE relay_device SET can_reply = 0, can_schedule = 0, can_manage = 0, can_approve = 0 WHERE pid = ?1", params![c]);
        queue.extend(children_of(conn, &c));
        out.push(c);
    }
    out
}

// ── PC 앞 사람(화면 명령) ────────────────────────────────────────────────────

const NO_DEVICE: &str = "그런 기기가 없습니다";
pub const RAISE_NEEDS_KIND: &str = "권한을 올리려면 먼저 이 기기의 종류(폰·웹·데스크톱)를 고르세요";
const RAISE_ON_HOLD: &str = "서버에서 해제돼 보류 중인 기기입니다 — 보류를 풀거나 연결을 해제하세요";

/// 단계를 정한다(올리기·내리기). 올리기는 종류 확정이 먼저 — `kind` 를 함께 넘기면 확정까지 한 번에.
/// 관리 밑으로 내리면 기기 관리 권한도 뺀다. 답 이상으로 올리면 "답하기 요청"은 처리된 것으로 지운다.
pub fn pc_set_level(conn: &Connection, pid: &str, level: Level, kind: Option<Kind>) -> Result<Grant, String> {
    let g = load(conn, pid).ok_or(NO_DEVICE)?;
    let kind = kind.filter(|k| *k != Kind::Unknown);
    let confirmed = g.kind_confirmed || kind.is_some();
    let new = level.flags();
    let raising = !new.within(g.stored);
    if raising && !confirmed {
        return Err(RAISE_NEEDS_KIND.into());
    }
    if raising && g.server_hold {
        return Err(RAISE_ON_HOLD.into());
    }
    conn.execute(
        "UPDATE relay_device SET can_reply = ?2, can_schedule = ?3, can_manage = ?4,
                can_approve = CASE WHEN ?4 = 1 AND ?3 = 1 AND ?2 = 1 THEN can_approve ELSE 0 END,
                kind = COALESCE(?5, kind), kind_confirmed = CASE WHEN ?5 IS NULL THEN kind_confirmed ELSE 1 END,
                reply_requested_at = CASE WHEN ?2 = 1 THEN NULL ELSE reply_requested_at END
          WHERE pid = ?1",
        params![pid, new.reply as i64, new.schedule as i64, new.manage as i64, kind.map(Kind::name)],
    )
    .map_err(|e| e.to_string())?;
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// 세 열을 하나씩 바꾸는 옛 화면 명령(0.10.x) — 같은 규칙: 켜기(올리기)는 종류 확정 뒤, 보류 중엔 안 됨
pub fn pc_set_flag(conn: &Connection, pid: &str, which: &str, on: bool) -> Result<Grant, String> {
    let g = load(conn, pid).ok_or(NO_DEVICE)?;
    let mut f = g.stored;
    match which {
        "reply" => f.reply = on,
        "schedule" => f.schedule = on,
        "manage" => f.manage = on,
        _ => return Err("reply · schedule · manage 중 하나".into()),
    }
    if on && !f.within(g.stored) {
        if !g.kind_confirmed {
            return Err(RAISE_NEEDS_KIND.into());
        }
        if g.server_hold {
            return Err(RAISE_ON_HOLD.into());
        }
    }
    let approve_stays = Level::floor(f) == Level::Manage;
    conn.execute(
        "UPDATE relay_device SET can_reply = ?2, can_schedule = ?3, can_manage = ?4, can_approve = CASE WHEN ?5 THEN can_approve ELSE 0 END,
                reply_requested_at = CASE WHEN ?2 = 1 THEN NULL ELSE reply_requested_at END WHERE pid = ?1",
        params![pid, f.reply as i64, f.schedule as i64, f.manage as i64, approve_stays],
    )
    .map_err(|e| e.to_string())?;
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// 종류를 확정한다(폰·웹·데스크톱 — 사람이 고른 값만)
pub fn pc_confirm_kind(conn: &Connection, pid: &str, kind: Kind) -> Result<Grant, String> {
    if kind == Kind::Unknown {
        return Err("폰 · 웹 · 데스크톱 중 하나를 고르세요".into());
    }
    let n = conn
        .execute("UPDATE relay_device SET kind = ?2, kind_confirmed = 1 WHERE pid = ?1", params![pid, kind.name()])
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err(NO_DEVICE.into());
    }
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// 기기 관리 권한(방법 C 로 새 기기 들이기 · 다른 기기 낮추기·해제)을 주거나 뺀다 — PC 사람만, 주기는 2차 확인(`confirmed`) 필수.
/// 조건: 종류 확정 · 단계 manage · 보류 아님. 브라우저 경고는 종류와 무관하게 화면이 늘 보인다(기기가 종류를 속일 수 있다).
pub fn pc_set_approve(conn: &Connection, pid: &str, on: bool, confirmed: bool) -> Result<Grant, String> {
    let g = load(conn, pid).ok_or(NO_DEVICE)?;
    if on {
        if !confirmed {
            return Err("기기 관리 권한은 한 번 더 확인해야 줄 수 있습니다".into());
        }
        if !g.kind_confirmed {
            return Err(RAISE_NEEDS_KIND.into());
        }
        if Level::floor(g.stored) != Level::Manage {
            return Err("기기 관리 권한은 단계가 '기록 관리까지'인 기기에만 줄 수 있습니다".into());
        }
        if g.server_hold {
            return Err(RAISE_ON_HOLD.into());
        }
    }
    conn.execute("UPDATE relay_device SET can_approve = ?2 WHERE pid = ?1", params![pid, on as i64]).map_err(|e| e.to_string())?;
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// 계정 기기의 "전권 세션 바로 전달"(전권·확인 불가 세션으로 가는 이 기기의 말을 PC 확인 없이) — 종류 확정 계정 기기만 켤 수 있다.
/// QR 기기는 해당 없음(같은 규칙을 켜려면 `remote.qr_perm_confirm`)
pub fn pc_set_bypass_direct(conn: &Connection, pid: &str, on: bool) -> Result<Grant, String> {
    let g = load(conn, pid).ok_or(NO_DEVICE)?;
    if on && (g.origin != Origin::Account || !g.kind_confirmed) {
        return Err("'전권 세션 바로 전달'은 종류를 확정한 계정 기기에만 켤 수 있습니다".into());
    }
    if on {
        db::set_meta(conn, &bypass_direct_key(pid), "1").map_err(|e| e.to_string())?;
    } else {
        conn.execute("DELETE FROM meta WHERE key = ?1", params![bypass_direct_key(pid)]).map_err(|e| e.to_string())?;
    }
    Ok(g)
}

/// 서버 보류를 푼다(PC 사람의 [보류 풀기]만 — 서버 신호로는 풀리지 않는다, R2). 서버가 정말로 해제했다면 다음 허가증이 거절돼
/// 연결은 여전히 안 된다. 낮춰 둔 "들인 기기"는 그대로(사람이 하나씩 올린다)
pub fn pc_clear_hold(conn: &Connection, pid: &str) -> Result<Grant, String> {
    let n = conn
        .execute("UPDATE relay_device SET server_hold = 0, hold_reason = NULL, hold_at = NULL WHERE pid = ?1", params![pid])
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err(NO_DEVICE.into());
    }
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// 승인한 기기의 상태(기기 목록 표시): `held`(보류) · `removed`(해제돼 없음) · None(정상 또는 원격 승인 기기가 아님)
pub fn approver_state(all: &[Grant], g: &Grant) -> Option<&'static str> {
    let by = g.approved_by.as_deref()?;
    match all.iter().find(|x| x.pid == by) {
        None => Some("removed"),
        Some(x) if x.server_hold => Some("held"),
        Some(_) => None,
    }
}

/// 원격 승인 기기의 "답하기 요청"에 답한다 — 허용은 답 보내기(종류 확정 필요), 거절은 요청만 지운다
pub fn pc_decide_reply_request(conn: &Connection, pid: &str, approve: bool, kind: Option<Kind>) -> Result<Grant, String> {
    if approve {
        let g = load(conn, pid).ok_or(NO_DEVICE)?;
        let level = Level::floor(g.stored).max(Level::Reply);
        return pc_set_level(conn, pid, level, kind);
    }
    conn.execute("UPDATE relay_device SET reply_requested_at = NULL WHERE pid = ?1", params![pid]).map_err(|e| e.to_string())?;
    load(conn, pid).ok_or_else(|| NO_DEVICE.into())
}

/// PC 에서 해제. `cascade` = 이 기기가 원격 승인으로 들인 기기(그 아래까지)도 함께 해제(화면 기본 "예")
pub fn pc_remove(conn: &Connection, shared: &super::Shared, pid: &str, cascade: bool) -> Result<Vec<String>, String> {
    if load(conn, pid).is_none() {
        return Err(NO_DEVICE.into());
    }
    let mut removed = Vec::new();
    let mut queue = vec![pid.to_string()];
    while let Some(p) = queue.pop() {
        if removed.contains(&p) {
            continue;
        }
        let kids = children_of(conn, &p);
        super::remove_device(conn, shared, &p)?;
        removed.push(p);
        if cascade {
            queue.extend(kids);
        }
    }
    Ok(removed)
}

/// 기기가 스스로 연결을 끊음(rpc `unpair`) — 다른 해제 경로(원격 해제·만료·보류)와 같은 연쇄 규칙: 이 기기가 들인 기기(그 아래까지)는
/// 보기만으로 낮추고 PC 확인을 기다린다(PC 가 올려 둔 권한이 승인자 없이 남지 않게). 낮춘 기기 pid
pub fn remove_self(conn: &Connection, shared: &super::Shared, pid: &str) -> Result<Vec<String>, String> {
    let name = load(conn, pid).map(|g| g.name).unwrap_or_default();
    let lowered = lower_children(conn, pid);
    shared.note_demoted(&lowered);
    super::remove_device(conn, shared, pid)?;
    if !lowered.is_empty() {
        shared.bump_changed();
        shared.notify_ui("relay-remote-admin", json!({"by": name, "op": "unpair", "lowered": lowered.len()}));
    }
    Ok(lowered)
}

/// 미사용 만료(계정 기기만 — QR 기기는 만료 없음). 지운 기기 pid. 지운 기기가 들인 기기는 보기만으로 낮추고 PC 확인 대기
pub fn expire_idle(conn: &Connection, shared: &super::Shared, now: DateTime<Utc>) -> Vec<String> {
    let mut gone = Vec::new();
    for g in load_all(conn) {
        let Some(days) = idle_limit_days(&g) else { continue };
        let last = g.last_seen.as_deref().and_then(time::parse).or_else(|| time::parse(&g.created_at));
        if last.is_some_and(|t| now - t > Duration::days(days)) {
            shared.note_demoted(&lower_children(conn, &g.pid));
            if super::remove_device(conn, shared, &g.pid).is_ok() {
                gone.push(g.pid);
            }
        }
    }
    gone
}

// ── 원격 기기 관리(rpc `devices` · `device_set`, caps admin1) ────────────────

const NOT_ADMIN: &str = "PC 에서 이 기기에 기기 관리 권한을 주지 않았습니다";

/// 기기 관리 권한이 살아 있는 기기만
pub fn admin_caller(conn: &Connection, pid: &str) -> Result<Grant, RpcErr> {
    let g = load(conn, pid).ok_or(("unpaired", "PC 에서 연결이 해제됐습니다".to_string()))?;
    if !approve_ok(conn, &g) {
        return Err(("rejected", NOT_ADMIN.into()));
    }
    Ok(g)
}

fn days_since(ts: Option<&str>, now: DateTime<Utc>) -> Option<i64> {
    ts.and_then(time::parse).map(|t| (now - t).num_days().max(0))
}

/// `devices {}` → `{items:[{pid8, name, kind, kind_confirmed, origin, level, approve, path, last_seen, hold}]}` — last_seen 은 일 단위
pub fn rpc_devices(conn: &Connection, caller: &str, now: DateTime<Utc>) -> Result<Value, RpcErr> {
    admin_caller(conn, caller)?;
    let items: Vec<Value> = load_all(conn)
        .iter()
        .map(|g| {
            json!({
                "pid8": &g.pid[..g.pid.len().min(8)],
                "name": g.name,
                "kind": if g.kind_confirmed { g.kind.name() } else { "unknown" },
                "kind_confirmed": g.kind_confirmed,
                "origin": g.origin.name(),
                "level": effective_level(conn, g).name(),
                "approve": g.can_approve,
                "path": g.path,
                "last_seen": days_since(g.last_seen.as_deref(), now),
                "hold": g.server_hold,
                "me": g.pid == caller,
            })
        })
        .collect();
    Ok(json!({ "items": items }))
}

/// `device_set {pid8, level?(낮추기만), revoke?}` — 올리기·기기 관리 권한·종류 변경은 거절. 대상이 자기보다 실효 단계가 높거나
/// 기기 관리 권한이 있으면 거절. 해제하면 대상이 들인 기기는 보기만으로 낮추고 PC 확인 대기
pub fn rpc_device_set(conn: &Connection, shared: &super::Shared, caller: &str, p: &Value) -> Result<Value, RpcErr> {
    let me = admin_caller(conn, caller)?;
    let obj = p.as_object().ok_or(("bad_request", "p".to_string()))?;
    if let Some(k) = obj.keys().find(|k| !matches!(k.as_str(), "pid8" | "level" | "revoke")) {
        return Err(("rejected", format!("{k}: 원격에서는 낮추기·해제만 됩니다 — 올리기·종류·기기 관리 권한은 PC 에서만")));
    }
    let pid8 = obj.get("pid8").and_then(Value::as_str).filter(|s| s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit())).ok_or(("bad_request", "pid8".to_string()))?;
    let pid8 = pid8.to_ascii_lowercase();
    let matches: Vec<Grant> = load_all(conn).into_iter().filter(|g| g.pid.starts_with(&pid8)).collect();
    let target = match matches.as_slice() {
        [one] => one.clone(),
        [] => return Err(("not_found", "그런 기기가 없습니다".into())),
        _ => return Err(("rejected", "기기 번호가 겹칩니다 — PC 에서 바꾸세요".into())),
    };
    if target.pid == me.pid {
        return Err(("rejected", "이 기기 자신은 연결 끊기(unpair)로 해제하세요".into()));
    }
    if target.can_approve {
        return Err(("rejected", "기기 관리 권한이 있는 기기는 PC 에서만 바꿀 수 있습니다".into()));
    }
    if effective_level(conn, &target) > effective_level(conn, &me) {
        return Err(("rejected", "이 기기보다 권한이 높은 기기는 바꿀 수 없습니다".into()));
    }
    let revoke = obj.get("revoke").and_then(Value::as_bool).unwrap_or(false);
    if revoke {
        let lowered = lower_children(conn, &target.pid);
        shared.note_demoted(&lowered);
        super::remove_device(conn, shared, &target.pid).map_err(|e| ("internal", e))?;
        shared.bump_changed();
        shared.notify_ui("relay-remote-admin", json!({"by": me.name, "target": target.name, "op": "revoke", "lowered": lowered.len()}));
        return Ok(json!({}));
    }
    let level = match obj.get("level") {
        Some(v) => v.as_str().and_then(Level::parse).ok_or(("bad_request", "level".to_string()))?,
        None => return Err(("bad_request", "level · revoke 중 하나".into())),
    };
    if level > Level::floor(target.stored) {
        return Err(("rejected", "원격에서는 권한을 올릴 수 없습니다 — PC 에서 올리세요".into()));
    }
    let f = target.stored.and(level.flags());
    conn.execute(
        "UPDATE relay_device SET can_reply = ?2, can_schedule = ?3, can_manage = ?4, can_approve = 0 WHERE pid = ?1",
        params![target.pid, f.reply as i64, f.schedule as i64, f.manage as i64],
    )
    .map_err(|e| ("internal", e.to_string()))?;
    shared.note_demoted(std::slice::from_ref(&target.pid));
    shared.bump_changed();
    shared.notify_ui("relay-remote-admin", json!({"by": me.name, "target": target.name, "op": "lower", "level": level.name()}));
    Ok(json!({}))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::relay::Shared;

    /// 시험 계정(허가증 acct 와 같은 hex16)
    pub const ACCT: &str = "0123456789abcdef";

    /// 마이그레이션한 메모리 DB — PC 는 시험 계정에 묶여 있다
    pub fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, BOUND_ACCT_META, ACCT).unwrap();
        c
    }

    pub fn now() -> DateTime<Utc> {
        time::parse("2026-10-02T00:00:00.000Z").unwrap()
    }

    /// 시험용 기기 — 직접 열을 넣는다(옛 판이 만든 행과 같은 모양). 계정 기기는 시험 계정으로 검증된 것으로
    pub fn put(c: &Connection, pid: &str, origin: &str, flags: (i64, i64, i64), kind: &str, confirmed: i64) {
        c.execute(
            "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, created_at, origin, kind, kind_confirmed, permit_acct)
             VALUES (?1, ?1, 'ab', ?2, ?3, ?4, '2026-10-01T00:00:00.000Z', ?5, ?6, ?7, CASE WHEN ?5 = 'account' THEN ?8 END)",
            params![pid, flags.0, flags.1, flags.2, origin, kind, confirmed, ACCT],
        )
        .unwrap();
    }

    /// 시험용 공유 상태 — 실제 데이터 폴더의 비밀 파일을 읽지 않게 시험 신원을 넣어 둔다
    pub fn test_shared() -> std::sync::Arc<Shared> {
        let s = Shared::new();
        s.set_identity_for_test(crate::relay::Identity { key: [1; 32], public: [2; 32], secret: [3; 32], psks: Default::default() });
        s
    }

    fn set(c: &Connection, sql: &str) {
        c.execute_batch(sql).unwrap();
    }

    fn g(c: &Connection, pid: &str) -> Grant {
        load(c, pid).unwrap()
    }

    fn ok(c: &Connection, pid: &str, cap: Level) {
        record_permit_ok(c, pid, cap, true, ACCT, now()).unwrap();
    }

    #[test]
    fn three_toggles_map_to_levels_by_floor() {
        let f = |r, s, m| Flags { reply: r, schedule: s, manage: m };
        assert_eq!(Level::floor(f(false, false, false)), Level::View);
        assert_eq!(Level::floor(f(true, false, false)), Level::Reply);
        assert_eq!(Level::floor(f(true, true, false)), Level::Schedule);
        assert_eq!(Level::floor(f(true, true, true)), Level::Manage);
        // 순서 없는 조합은 내림 — 답 0·관리 1 은 보기만, 답 1·관리 1(예약 0)은 답까지, 예약 1·답 0 은 보기만
        assert_eq!(Level::floor(f(false, false, true)), Level::View);
        assert_eq!(Level::floor(f(true, false, true)), Level::Reply);
        assert_eq!(Level::floor(f(false, true, false)), Level::View);
        assert_eq!(Level::floor(f(false, true, true)), Level::View);
        for l in [Level::View, Level::Reply, Level::Schedule, Level::Manage] {
            assert_eq!(Level::floor(l.flags()), l, "투영 뒤 내림은 제자리");
            assert_eq!(Level::parse(l.name()), Some(l));
        }
    }

    #[test]
    fn qr_device_keeps_stored_columns_even_unconfirmed() {
        let c = mem();
        put(&c, "q1", "qr", (0, 0, 1), "unknown", 0); // 옛 조합(답 0·관리 1) — 그대로 유지
        put(&c, "q2", "qr", (1, 1, 1), "unknown", 0);
        assert_eq!(effective(&c, &g(&c, "q1")), Flags { reply: false, schedule: false, manage: true });
        assert_eq!(effective_level(&c, &g(&c, "q2")), Level::Manage);
        // 계정 기기 접속 스위치·PC 계정과 무관
        db::set_meta(&c, ACCOUNT_SWITCH, "0").unwrap();
        c.execute("DELETE FROM meta WHERE key = ?1", params![BOUND_ACCT_META]).unwrap();
        assert_eq!(effective_level(&c, &g(&c, "q2")), Level::Manage);
        assert!(!relay_text_only(&g(&c, "q2")), "QR 기기는 중계에서도 첨부 그대로(R16)");
        assert!(!must_close(&c, &g(&c, "q2"), now()), "QR 기기는 허가증 재확인 없음");
    }

    #[test]
    fn account_device_is_capped_by_permit_kind_hold_switch_and_account() {
        let c = mem();
        put(&c, "a1", "account", (1, 1, 1), "unknown", 0);
        // 허가증이 아직 없으면 보기만
        assert_eq!(effective_level(&c, &g(&c, "a1")), Level::View);
        ok(&c, "a1", Level::Manage);
        // 종류 미확정 계정 기기는 답까지(종류 위조 — 서버가 cap=manage 를 줘도)
        assert_eq!(effective_level(&c, &g(&c, "a1")), Level::Reply);
        pc_confirm_kind(&c, "a1", Kind::Phone).unwrap();
        assert_eq!(effective_level(&c, &g(&c, "a1")), Level::Manage);
        // 서버 상한은 낮추기만
        ok(&c, "a1", Level::Reply);
        assert_eq!(effective_level(&c, &g(&c, "a1")), Level::Reply);
        ok(&c, "a1", Level::Manage);
        db::set_meta(&c, ACCOUNT_SWITCH, "0").unwrap();
        assert_eq!(effective(&c, &g(&c, "a1")), Flags::NONE, "계정 기기 접속 끔");
        db::set_meta(&c, ACCOUNT_SWITCH, "1").unwrap();
        // PC 가 다른 계정에 다시 묶였다 — 검증된 계정(permit_acct)이 다르면 거절. 폰이 알린 acct 열은 보지 않는다
        db::set_meta(&c, BOUND_ACCT_META, "ffffffffffffffff").unwrap();
        set(&c, "UPDATE relay_device SET acct = 'ffffffffffffffff' WHERE pid = 'a1'");
        assert_eq!(effective(&c, &g(&c, "a1")), Flags::NONE, "계정 바뀜");
        c.execute("DELETE FROM meta WHERE key = ?1", params![BOUND_ACCT_META]).unwrap();
        assert_eq!(effective(&c, &g(&c, "a1")), Flags::NONE, "PC 가 계정에 묶여 있지 않음");
        db::set_meta(&c, BOUND_ACCT_META, ACCT).unwrap();
        assert_eq!(effective_level(&c, &g(&c, "a1")), Level::Manage);
        set(&c, "UPDATE relay_device SET server_hold = 1 WHERE pid = 'a1'");
        assert_eq!(effective(&c, &g(&c, "a1")), Flags::NONE, "보류");
    }

    #[test]
    fn hint_never_confirms_kind() {
        let c = mem();
        put(&c, "a1", "account", (0, 0, 0), "unknown", 0);
        note_hello(&c, "a1", Some("conoti/1.7.0"));
        let d = g(&c, "a1");
        assert_eq!((d.kind_hint(), d.kind_confirmed, d.kind), (Some(Kind::Phone), false, Kind::Unknown));
        note_hello(&c, "a1", Some("conoti/1.7.0+web"));
        assert_eq!(g(&c, "a1").kind_hint(), Some(Kind::Web));
        // DB 에 kind_confirmed=1 만 있고 kind 가 unknown 이면 확정이 아니다(손상·위조 행)
        set(&c, "UPDATE relay_device SET kind_confirmed = 1 WHERE pid = 'a1'");
        assert!(!g(&c, "a1").kind_confirmed);
    }

    #[test]
    fn pc_raise_needs_confirmed_kind_and_no_hold() {
        let c = mem();
        put(&c, "q1", "qr", (0, 0, 0), "unknown", 0);
        assert_eq!(pc_set_level(&c, "q1", Level::Reply, None).unwrap_err(), RAISE_NEEDS_KIND);
        assert_eq!(pc_set_flag(&c, "q1", "reply", true).unwrap_err(), RAISE_NEEDS_KIND);
        assert_eq!(pc_set_level(&c, "q1", Level::Reply, Some(Kind::Unknown)).unwrap_err(), RAISE_NEEDS_KIND, "모름은 고른 것이 아니다");
        // 종류를 함께 고르면 한 번에
        let d = pc_set_level(&c, "q1", Level::Reply, Some(Kind::Web)).unwrap();
        assert_eq!((Level::floor(d.stored), d.kind, d.kind_confirmed), (Level::Reply, Kind::Web, true));
        // 내리기는 늘 된다
        put(&c, "q2", "qr", (1, 1, 1), "unknown", 0);
        assert_eq!(Level::floor(pc_set_level(&c, "q2", Level::Reply, None).unwrap().stored), Level::Reply);
        assert!(pc_set_flag(&c, "q2", "reply", false).is_ok());
        // 보류 중엔 올리기 거절
        set(&c, "UPDATE relay_device SET server_hold = 1 WHERE pid = 'q1'");
        assert!(pc_set_level(&c, "q1", Level::Manage, None).is_err());
        assert!(pc_set_level(&c, "q1", Level::View, None).is_ok());
    }

    #[test]
    fn approve_bit_needs_manage_confirmed_and_second_confirmation() {
        let c = mem();
        put(&c, "d1", "qr", (1, 1, 1), "unknown", 0);
        assert!(pc_set_approve(&c, "d1", true, true).is_err(), "종류 미확정");
        pc_confirm_kind(&c, "d1", Kind::Web).unwrap();
        assert!(pc_set_approve(&c, "d1", true, false).is_err(), "2차 확인 없음");
        assert!(pc_set_approve(&c, "d1", true, true).unwrap().can_approve);
        assert!(approve_ok(&c, &g(&c, "d1")));
        // 관리 밑으로 내리면 기기 관리 권한도 빠진다
        pc_set_level(&c, "d1", Level::Schedule, None).unwrap();
        assert!(!g(&c, "d1").can_approve);
        put(&c, "d2", "qr", (1, 1, 0), "phone", 1);
        assert!(pc_set_approve(&c, "d2", true, true).is_err(), "manage 아님");
        // 옛 조합(답 0·관리 1)은 manage 가 아니다
        put(&c, "d3", "qr", (0, 0, 1), "phone", 1);
        assert!(pc_set_approve(&c, "d3", true, true).is_err());
    }

    #[test]
    fn approve_ok_uses_effective_level() {
        let c = mem();
        put(&c, "a1", "account", (1, 1, 1), "phone", 1);
        set(&c, "UPDATE relay_device SET can_approve = 1 WHERE pid = 'a1'");
        assert!(!approve_ok(&c, &g(&c, "a1")), "허가증 없음 = 실효 view");
        ok(&c, "a1", Level::Schedule);
        assert!(!approve_ok(&c, &g(&c, "a1")), "서버 상한 schedule");
        ok(&c, "a1", Level::Manage);
        assert!(approve_ok(&c, &g(&c, "a1")));
        set(&c, "UPDATE relay_device SET server_hold = 1 WHERE pid = 'a1'");
        assert!(!approve_ok(&c, &g(&c, "a1")));
        // DB 에 can_approve 만 켜 둔 미확정 기기 — 쓸 때마다 자격을 본다
        put(&c, "q", "qr", (1, 1, 1), "unknown", 0);
        set(&c, "UPDATE relay_device SET can_approve = 1 WHERE pid = 'q'");
        assert!(!approve_ok(&c, &g(&c, "q")));
    }

    fn admin(c: &Connection, pid: &str) {
        put(c, pid, "qr", (1, 1, 1), "phone", 1);
        set(c, &format!("UPDATE relay_device SET can_approve = 1 WHERE pid = '{pid}'"));
    }

    #[test]
    fn remote_admin_can_only_lower_or_revoke() {
        let c = mem();
        let shared = test_shared();
        admin(&c, "aaaaaaaa00000000000000000000000d");
        put(&c, "bbbbbbbb00000000000000000000000e", "qr", (1, 0, 0), "phone", 1);
        put(&c, "cccccccc00000000000000000000000f", "qr", (1, 1, 1), "phone", 1);
        let d = "aaaaaaaa00000000000000000000000d";
        // 일반 manage 기기(기기 관리 권한 없음)는 아무것도 못 한다
        put(&c, "dddddddd000000000000000000000000", "qr", (1, 1, 1), "phone", 1);
        assert_eq!(rpc_device_set(&c, &shared, "dddddddd000000000000000000000000", &json!({"pid8": "bbbbbbbb", "level": "view"})).unwrap_err().0, "rejected");
        assert_eq!(rpc_devices(&c, "dddddddd000000000000000000000000", now()).unwrap_err().0, "rejected");
        // 올리기 거절(원격)
        assert_eq!(rpc_device_set(&c, &shared, d, &json!({"pid8": "bbbbbbbb", "level": "manage"})).unwrap_err().0, "rejected");
        assert_eq!(rpc_device_set(&c, &shared, d, &json!({"pid8": "bbbbbbbb", "level": "schedule"})).unwrap_err().0, "rejected");
        assert_eq!(Level::floor(g(&c, "bbbbbbbb00000000000000000000000e").stored), Level::Reply);
        // 종류·기기 관리 권한 바꾸기 거절
        for extra in [json!({"pid8": "bbbbbbbb", "kind": "web"}), json!({"pid8": "bbbbbbbb", "approve": true}), json!({"pid8": "bbbbbbbb", "level": "view", "can_approve": 1})] {
            assert_eq!(rpc_device_set(&c, &shared, d, &extra).unwrap_err().0, "rejected", "{extra}");
        }
        assert!(!g(&c, "bbbbbbbb00000000000000000000000e").can_approve);
        // 낮추기는 된다 — 직접 통로 닫기 목록에 오른다(R6)
        rpc_device_set(&c, &shared, d, &json!({"pid8": "cccccccc", "level": "reply"})).unwrap();
        assert_eq!(Level::floor(g(&c, "cccccccc00000000000000000000000f").stored), Level::Reply);
        assert!(shared.demoted.lock().unwrap().contains(&"cccccccc00000000000000000000000f".to_string()));
        // 기기 관리 권한이 있는 다른 기기는 못 건드린다
        admin(&c, "eeeeeeee000000000000000000000000");
        assert_eq!(rpc_device_set(&c, &shared, d, &json!({"pid8": "eeeeeeee", "level": "view"})).unwrap_err().0, "rejected");
        assert_eq!(rpc_device_set(&c, &shared, d, &json!({"pid8": "eeeeeeee", "revoke": true})).unwrap_err().0, "rejected");
        // 자기 자신은 unpair 로
        assert_eq!(rpc_device_set(&c, &shared, d, &json!({"pid8": "aaaaaaaa", "level": "view"})).unwrap_err().0, "rejected");
        // 해제
        rpc_device_set(&c, &shared, d, &json!({"pid8": "bbbbbbbb", "revoke": true})).unwrap();
        assert!(load(&c, "bbbbbbbb00000000000000000000000e").is_none());
        let list = rpc_devices(&c, d, now()).unwrap();
        assert!(list["items"].as_array().unwrap().iter().all(|i| i["pid8"].as_str().unwrap().len() == 8));
    }

    #[test]
    fn remote_admin_loses_power_when_effective_level_drops() {
        let c = mem();
        let shared = test_shared();
        // 계정 기기 관리자 — 서버 상한이 schedule 로 낮아지면 실효 manage 가 아니어서 관리 권한 자체가 죽는다
        put(&c, "a0000000000000000000000000000001", "account", (1, 1, 1), "phone", 1);
        set(&c, "UPDATE relay_device SET can_approve = 1 WHERE pid = 'a0000000000000000000000000000001'");
        ok(&c, "a0000000000000000000000000000001", Level::Schedule);
        put(&c, "b0000000000000000000000000000002", "qr", (1, 0, 0), "phone", 1);
        assert_eq!(rpc_device_set(&c, &shared, "a0000000000000000000000000000001", &json!({"pid8": "b0000000", "level": "view"})).unwrap_err().0, "rejected");
        ok(&c, "a0000000000000000000000000000001", Level::Manage);
        assert!(rpc_device_set(&c, &shared, "a0000000000000000000000000000001", &json!({"pid8": "b0000000", "level": "view"})).is_ok());
    }

    #[test]
    fn hold_stops_lines_and_lowers_children_without_deleting() {
        let c = mem();
        let shared = test_shared();
        put(&c, "dd", "account", (1, 1, 1), "phone", 1);
        set(&c, "UPDATE relay_device SET cid = 'C1', can_approve = 1 WHERE pid = 'dd'");
        put(&c, "kid", "account", (1, 0, 0), "phone", 1);
        put(&c, "grandkid", "account", (1, 0, 0), "phone", 1);
        set(&c, "UPDATE relay_device SET approved_by = 'dd' WHERE pid = 'kid'; UPDATE relay_device SET approved_by = 'kid' WHERE pid = 'grandkid';");
        c.execute_batch(
            "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('r1', 's', 'text', 'x', '2026-10-01T00:00:00.000Z', 'delivering', 'dd');
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device, acked) VALUES ('r2', 's', 'text', 'x', '2026-10-01T00:00:00.000Z', 'delivering', 'dd', 'approved');
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device, sched) VALUES ('sc1_1', 's', 'text', 'x', '2026-10-01T00:00:00.000Z', 'delivering', 'dd', 'sc1_1');",
        )
        .unwrap();
        assert!(hold_by_cid(&c, &shared, "nope", HoldCause::ClientRevoked).is_none());
        let rep = hold_by_cid(&c, &shared, "C1", HoldCause::ClientRevoked).unwrap();
        assert_eq!((rep.to_confirm, rep.sched_rejected), (2, 1));
        assert_eq!(rep.lowered.len(), 2, "들인 기기와 그 아래까지");
        let d = g(&c, "dd");
        assert!(d.server_hold && d.hold_reason.as_deref() == Some("client_revoked") && d.hold_at.is_some(), "지우지 않고 보류");
        let all = load_all(&c);
        for k in ["kid", "grandkid"] {
            assert_eq!(g(&c, k).stored, Flags::NONE);
        }
        assert_eq!(approver_state(&all, &g(&c, "kid")), Some("held"), "PC 확인 대기 표시");
        let state = |id: &str| c.query_row::<(String, Option<String>), _, _>("SELECT state, acked FROM conoti_reply WHERE reply_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(state("r1"), ("confirm".to_string(), None));
        assert_eq!(state("r2"), ("confirm".to_string(), None), "PC 가 이미 허용했던 줄도 다시 확인");
        assert_eq!(state("sc1_1").0, "rejected");
        assert!(shared.dropped.lock().unwrap().contains(&"dd".to_string()), "열린 통로를 닫는다");
        // 같은 신호가 또 와도 처음 시각·사유 그대로
        let first_at = g(&c, "dd").hold_at;
        hold_by_cid(&c, &shared, "C1", HoldCause::LookupRevoked).unwrap();
        assert_eq!((g(&c, "dd").hold_at, g(&c, "dd").hold_reason.as_deref()), (first_at, Some("client_revoked")));
        // 허가증이 다시 통과해도 보류는 풀리지 않는다 — PC 사람만(R2)
        ok(&c, "dd", Level::Manage);
        assert!(g(&c, "dd").server_hold);
        pc_clear_hold(&c, "dd").unwrap();
        let d = g(&c, "dd");
        assert!(!d.server_hold && d.hold_reason.is_none() && d.hold_at.is_none());
    }

    #[test]
    fn env_removed_holds_only_account_devices() {
        let c = mem();
        let shared = test_shared();
        put(&c, "q", "qr", (1, 0, 0), "phone", 1);
        put(&c, "a", "account", (1, 0, 0), "phone", 1);
        assert_eq!(hold_all_account(&c, &shared).len(), 1);
        assert!(!g(&c, "q").server_hold && g(&c, "a").server_hold);
        assert_eq!(g(&c, "a").hold_reason.as_deref(), Some("env_removed"));
    }

    pub struct FakeClock(pub Option<(DateTime<Utc>, Level)>);
    impl PermitClock for FakeClock {
        fn last_ok(&self, _: &Connection, _: &str) -> Option<(DateTime<Utc>, Level)> {
            self.0
        }
    }

    #[test]
    fn fire_gate_holds_revoked_and_stale_account_devices() {
        let c = mem();
        put(&c, "q", "qr", (1, 1, 0), "unknown", 0);
        put(&c, "a", "account", (1, 1, 0), "phone", 1);
        let fresh = FakeClock(Some((now() - Duration::days(6), Level::Manage)));
        let stale = FakeClock(Some((now() - Duration::days(8), Level::Manage)));
        assert_eq!(fire_gate(&c, "q", now(), &stale), FireGate::Pass(Flags { reply: true, schedule: true, manage: false }), "QR 기기는 허가증과 무관");
        assert_eq!(fire_gate(&c, "a", now(), &fresh), FireGate::Pass(Flags { reply: true, schedule: true, manage: false }));
        assert_eq!(fire_gate(&c, "a", now(), &stale), FireGate::Hold("permit_stale", PERMIT_STALE_NOTE));
        assert_eq!(fire_gate(&c, "a", now(), &FakeClock(None)), FireGate::Hold("permit_stale", PERMIT_STALE_NOTE));
        // 마지막 상한까지만
        let capped = FakeClock(Some((now(), Level::Reply)));
        assert_eq!(fire_gate(&c, "a", now(), &capped), FireGate::Pass(Flags { reply: true, schedule: false, manage: false }));
        // 종류 미확정 계정 기기는 서버 상한이 manage 여도 답까지 — 예약은 못 쏜다
        put(&c, "u", "account", (1, 1, 0), "unknown", 0);
        assert_eq!(fire_gate(&c, "u", now(), &fresh), FireGate::Pass(Flags { reply: true, schedule: false, manage: false }));
        set(&c, "UPDATE relay_device SET server_hold = 1 WHERE pid = 'a'");
        assert_eq!(fire_gate(&c, "a", now(), &fresh), FireGate::Hold("server_revoked", SERVER_REVOKED_NOTE));
        assert_eq!(fire_gate(&c, "gone", now(), &fresh), FireGate::Gone);
        // DB 시계: record_permit_ok 가 남긴 값을 읽는다
        set(&c, "UPDATE relay_device SET server_hold = 0 WHERE pid = 'a'");
        record_permit_ok(&c, "a", Level::Manage, true, ACCT, now() - Duration::days(1)).unwrap();
        assert!(matches!(fire_gate(&c, "a", now(), &DbPermitClock), FireGate::Pass(_)));
        record_permit_ok(&c, "a", Level::Manage, true, ACCT, now() - Duration::days(8)).unwrap();
        assert!(matches!(fire_gate(&c, "a", now(), &DbPermitClock), FireGate::Hold("permit_stale", _)));
        // 계정이 바뀐 PC — 권한 없음
        db::set_meta(&c, BOUND_ACCT_META, "ffffffffffffffff").unwrap();
        assert_eq!(fire_gate(&c, "a", now(), &fresh), FireGate::Pass(Flags::NONE));
    }

    #[test]
    fn deliver_gate_sends_held_replies_to_pc_confirmation() {
        let c = mem();
        put(&c, "a", "account", (1, 0, 0), "phone", 1);
        let fresh = FakeClock(Some((now(), Level::Manage)));
        assert_eq!(deliver_gate(&c, "a", now(), false, false, &fresh), DeliverGate::Pass(Flags { reply: true, schedule: false, manage: false }));
        set(&c, "UPDATE relay_device SET server_hold = 1, last_permit_cap = 'manage' WHERE pid = 'a'");
        assert_eq!(deliver_gate(&c, "a", now(), false, false, &fresh), DeliverGate::Confirm(SERVER_REVOKED_NOTE));
        assert_eq!(deliver_gate(&c, "a", now(), true, false, &fresh), DeliverGate::Reject(SERVER_REVOKED_NOTE));
        assert_eq!(deliver_gate(&c, "a", now(), true, true, &fresh), DeliverGate::Reject(SERVER_REVOKED_NOTE), "예약 줄은 PC 허용과 무관하게 held");
        // PC 사람이 그 말을 허용했으면 넣는다
        assert_eq!(deliver_gate(&c, "a", now(), false, true, &fresh), DeliverGate::Pass(Flags { reply: true, schedule: false, manage: false }));
        set(&c, "UPDATE relay_device SET server_hold = 0 WHERE pid = 'a'");
        let stale = FakeClock(Some((now() - Duration::days(9), Level::Manage)));
        assert_eq!(deliver_gate(&c, "a", now(), false, false, &stale), DeliverGate::Confirm(PERMIT_STALE_NOTE));
        put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
        assert_eq!(deliver_gate(&c, "q", now(), false, false, &stale), DeliverGate::Pass(Flags { reply: true, schedule: false, manage: false }));
        assert_eq!(deliver_gate(&c, "none", now(), false, false, &stale), DeliverGate::Pass(Flags::NONE));
    }

    #[test]
    fn cascade_remove_and_expiry() {
        let c = mem();
        let shared = test_shared();
        admin(&c, "d");
        put(&c, "e", "account", (0, 0, 0), "unknown", 0);
        put(&c, "f", "account", (0, 0, 0), "unknown", 0);
        set(&c, "UPDATE relay_device SET approved_by = 'd' WHERE pid = 'e'; UPDATE relay_device SET approved_by = 'e' WHERE pid = 'f';");
        // 연쇄 해제 아니오 → 남는다(승인자 상태 = removed 로 보인다)
        put(&c, "d2", "qr", (1, 1, 1), "phone", 1);
        put(&c, "e2", "account", (0, 0, 0), "unknown", 0);
        set(&c, "UPDATE relay_device SET approved_by = 'd2' WHERE pid = 'e2'");
        assert_eq!(pc_remove(&c, &shared, "d2", false).unwrap(), vec!["d2".to_string()]);
        assert!(load(&c, "e2").is_some());
        assert_eq!(approver_state(&load_all(&c), &g(&c, "e2")), Some("removed"));
        // 예 → 그 아래까지
        let mut gone = pc_remove(&c, &shared, "d", true).unwrap();
        gone.sort();
        assert_eq!(gone, vec!["d".to_string(), "e".to_string(), "f".to_string()]);
        // 만료: 계정 기기만, 종류 미확정 30일 · 폰 180일 · QR 없음
        put(&c, "old_unconfirmed", "account", (0, 0, 0), "unknown", 0);
        put(&c, "old_phone", "account", (0, 0, 0), "phone", 1);
        put(&c, "old_web", "account", (0, 0, 0), "web", 1);
        put(&c, "old_qr", "qr", (1, 0, 0), "unknown", 0);
        set(&c, "UPDATE relay_device SET last_seen = '2026-08-01T00:00:00.000Z' WHERE pid IN ('old_unconfirmed','old_phone','old_web','old_qr')");
        let mut gone = expire_idle(&c, &shared, now());
        gone.sort();
        assert_eq!(gone, vec!["old_unconfirmed".to_string(), "old_web".to_string()]);
        assert!(load(&c, "old_phone").is_some() && load(&c, "old_qr").is_some());
    }

    #[test]
    fn insert_device_defaults_are_view_unless_kind_chosen() {
        let c = mem();
        let nd = |pid: &'static str, kind: Option<Kind>, level: Level, by: Option<&str>| NewDevice {
            pid,
            name: "\u{202E}새 폰",
            phone_pub: "ab",
            ticket: None,
            acct: None,
            app: Some("conoti/1.7.0+web".into()),
            origin: if by.is_some() { Origin::Account } else { Origin::Qr },
            cid: by.map(|_| format!("C9-{pid}")),
            permit_acct: by.map(|_| ACCT.to_string()),
            kind,
            level,
            approved_by: by.map(str::to_string),
            reply_requested: true,
        };
        // 종류를 고르지 않으면 단계를 골라도 보기만
        let a = insert_device(&c, &nd("p1", None, Level::Manage, None), now()).unwrap();
        assert_eq!((Level::floor(a.stored), a.kind_confirmed, a.can_approve, a.name.as_str()), (Level::View, false, false, "새 폰"));
        assert!(a.reply_requested_at.is_none(), "답하기 요청은 원격 승인 기기만");
        assert_eq!(a.kind_hint(), Some(Kind::Web), "힌트는 글로만");
        // 고르면 그 단계
        let b = insert_device(&c, &nd("p2", Some(Kind::Phone), Level::Schedule, None), now()).unwrap();
        assert_eq!((Level::floor(b.stored), b.kind, b.kind_confirmed), (Level::Schedule, Kind::Phone, true));
        // 원격 승인(방법 C)은 무엇을 넘겨도 보기만·미확정, 답하기 요청은 대기로
        let m = insert_device(&c, &nd("p3", Some(Kind::Phone), Level::Manage, Some("p2")), now()).unwrap();
        assert_eq!((Level::floor(m.stored), m.kind_confirmed, m.origin, m.approved_by.as_deref()), (Level::View, false, Origin::Account, Some("p2")));
        assert!(m.reply_requested_at.is_some() && m.permit_acct.as_deref() == Some(ACCT));
        // 답하기 요청 허용은 종류 확정 필요 · [무시]는 요청만 지운다
        assert_eq!(pc_decide_reply_request(&c, "p3", true, None).unwrap_err(), RAISE_NEEDS_KIND);
        let r = pc_decide_reply_request(&c, "p3", true, Some(Kind::Phone)).unwrap();
        assert_eq!((Level::floor(r.stored), r.reply_requested_at), (Level::Reply, None));
        let i = insert_device(&c, &nd("p4", None, Level::View, Some("p2")), now()).unwrap();
        assert!(i.reply_requested_at.is_some());
        let i = pc_decide_reply_request(&c, "p4", false, None).unwrap();
        assert_eq!((Level::floor(i.stored), i.reply_requested_at), (Level::View, None));
        // 같은 계정 클라이언트(cid)로 두 번째 행은 만들지 않는다
        let mut dup = nd("p5", None, Level::View, Some("p2"));
        dup.cid = Some("C9-p3".into());
        assert_eq!(insert_device(&c, &dup, now()).unwrap_err(), CID_TAKEN);
        assert!(load(&c, "p5").is_none());
        // 빈 cid 는 cid 없음으로(빈 문자열 행끼리 묶이지 않게)
        dup.cid = Some(String::new());
        assert_eq!(insert_device(&c, &dup, now()).unwrap().cid, None);
    }

    #[test]
    fn window_log_limits_ten_per_hour_then_blocks_an_hour() {
        let mut w = WindowLog::default();
        let t0 = Instant::now();
        for i in 0..10 {
            assert!(w.admit(t0 + StdDuration::from_secs(i)), "{i}");
        }
        assert!(!w.admit(t0 + StdDuration::from_secs(20)));
        assert!(w.blocked(t0 + StdDuration::from_secs(1800)));
        assert!(!w.admit(t0 + StdDuration::from_secs(1800)), "막힌 동안은 자동 거절");
        assert!(w.admit(t0 + StdDuration::from_secs(20 + 3601)));
    }

    #[test]
    fn bypass_sessions_need_pc_confirm_for_account_devices() {
        let c = mem();
        put(&c, "a", "account", (1, 0, 0), "phone", 1);
        put(&c, "q", "qr", (1, 0, 0), "phone", 1);
        assert!(needs_pc_confirm(&c, "a", "sess-unknown"), "권한 모드 확인 불가");
        assert!(!needs_pc_confirm(&c, "q", "sess-unknown"), "QR 기기는 기본 꺼짐(지금 동작)");
        db::set_meta(&c, QR_PERM_CONFIRM, "1").unwrap();
        assert!(needs_pc_confirm(&c, "q", "sess-unknown"), "설정으로 QR 기기에도");
        c.execute(
            "INSERT INTO hook_event (session_id, event, at, detail) VALUES ('sess-plan', 'PreToolUse', '2026-10-01T00:00:00.000Z', '{\"permission_mode\":\"default\"}')",
            [],
        )
        .unwrap();
        assert!(!needs_pc_confirm(&c, "a", "sess-plan"));
        c.execute(
            "INSERT INTO hook_event (session_id, event, at, detail) VALUES ('sess-bp', 'PreToolUse', '2026-10-01T00:00:00.000Z', '{\"permission_mode\":\"bypassPermissions\"}')",
            [],
        )
        .unwrap();
        assert!(needs_pc_confirm(&c, "a", "sess-bp"));
        // "전권 세션 바로 전달"은 종류 확정 계정 기기만
        put(&c, "a2", "account", (1, 0, 0), "unknown", 0);
        assert!(pc_set_bypass_direct(&c, "a2", true).is_err());
        assert!(pc_set_bypass_direct(&c, "q", true).is_err());
        pc_set_bypass_direct(&c, "a", true).unwrap();
        assert!(!needs_pc_confirm(&c, "a", "sess-bp"));
        // 기기를 지우면 설정도 지운다
        let shared = test_shared();
        crate::relay::remove_device(&c, &shared, "a").unwrap();
        assert!(!bypass_direct(&c, "a"));
    }

    #[test]
    fn access_log_records_path_without_ip() {
        let c = mem();
        put(&c, "a", "account", (0, 0, 0), "unknown", 0);
        assert!(record_access(&c, "a", "1.2.3.4", now()).is_err());
        record_access(&c, "a", "direct", now()).unwrap();
        assert_eq!(g(&c, "a").path.as_deref(), Some("direct"));
        record_access(&c, "a", "relay", now() + Duration::days(91)).unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM relay_access", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "90일 지난 기록은 지운다");
    }

    #[test]
    fn transport_helpers_follow_r3_r6_r16_r17() {
        let c = mem();
        put(&c, "a", "account", (1, 0, 0), "phone", 1);
        put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
        // R16 텍스트 전용은 계정 기기만
        assert!(relay_text_only(&g(&c, "a")) && !relay_text_only(&g(&c, "q")));
        // R3 16분: 허가증이 없거나 오래되면 닫는다
        assert!(must_close(&c, &g(&c, "a"), now()));
        record_permit_ok(&c, "a", Level::Reply, false, ACCT, now()).unwrap();
        assert!(!must_close(&c, &g(&c, "a"), now() + Duration::minutes(15)));
        assert!(must_close(&c, &g(&c, "a"), now() + Duration::minutes(17)));
        // R6 직접 통로 hello: 같은 pid 의 중계 통로에서 온 sid 여야 하고, 계정 기기는 16분 안
        assert!(direct_hello_ok(&c, &g(&c, "q"), true, now()));
        assert!(!direct_hello_ok(&c, &g(&c, "q"), false, now()));
        assert!(direct_hello_ok(&c, &g(&c, "a"), true, now() + Duration::minutes(10)));
        assert!(!direct_hello_ok(&c, &g(&c, "a"), true, now() + Duration::minutes(20)));
        // R17 기기 쪽 조건: PC 설정(0.12.0 은 기본 꺼짐) · 계정 기기는 마지막 허가증 p2p=1
        assert!(!p2p_allowed(&c, &g(&c, "q")), "설정이 없으면 꺼짐(0.12.0 기본)");
        db::set_meta(&c, P2P_SWITCH, "1").unwrap();
        assert!(p2p_allowed(&c, &g(&c, "q")));
        assert!(!p2p_allowed(&c, &g(&c, "a")), "허가증 p2p=0");
        record_permit_ok(&c, "a", Level::Reply, true, ACCT, now()).unwrap();
        assert!(p2p_allowed(&c, &g(&c, "a")));
        db::set_meta(&c, P2P_SWITCH, "0").unwrap();
        assert!(!p2p_allowed(&c, &g(&c, "q")) && !p2p_allowed(&c, &g(&c, "a")));
    }
}
