//! PC → 서버 권한 미러 — `POST /v1/remote/envs/{env_id}/grants`(환경 토큰, 0.12.0).
//!
//! - 서버의 미러는 **표시용·권위 없음**(앱·웹의 "이 PC 에서 이 기기가 할 수 있는 것"). 이 PC 의 판정은 늘 `grants.rs` 다 — 이 모듈은
//!   기기 행을 읽기만 하고 아무것도 올리거나 낮추지 않는다. 서버는 미러 가운데 `state=revoked` 하나만 허가증 발급에서 본다(그 기기의 이 환경 허가증 거절).
//! - **보내는 기기**: cid 가 있는 계정 기기(`origin=account`, 허가증으로 검증된 계정 == 이 PC 가 묶인 계정)만. QR 기기는 서버가 모르는 기기라
//!   보내지 않는다(`qr`·`qr_claimed` 는 싣지 않는다 — `origin` 은 늘 `account`).
//! - **항목은 계약 필드 8개뿐**: `cid` · `level`(실효 단계 — 폰 `hello.r.level` 과 같은 값) · `kind`(PC 사람이 확정한 종류, 확정 전엔 `unknown`) ·
//!   `kind_confirmed` · `approve`(기기 관리 권한을 지금 쓸 수 있나 — `approve_ok`) · `origin` · `state`(`approved` · 서버 보류면 `hold` ·
//!   지운 기기는 `revoked`) · `path`(지금 경로 `relay`·`direct`·`lan`, 붙어 있지 않으면 `offline`). 기기 이름·pid·앱 문자열·접속 시각은 싣지 않는다.
//! - **전체 스냅숏·멱등**: 서버는 스냅숏에 없는 기기의 미러를 비운다. 그래서 지운 기기는 지운 뒤 처음 나가는 스냅숏에만 `revoked` 로 한 번 싣고
//!   (마지막으로 보낸 기기 목록 = meta [`SENT_META`] — 앱을 다시 켜도 남는다), 서버가 받은 뒤에는 뺀다.
//! - **언제**: 스냅숏이 바뀌면(기기 승인·단계·종류 확정·보류/해제·지우기·경로·계정 연결) 마지막 바뀜 뒤 [`DEBOUNCE`] 조용해지면 한 번(계속 바뀌어도
//!   첫 바뀜 뒤 [`MAX_DELAY`] 안에), 그리고 [`RESYNC`](±20%)마다 다시. 바뀜은 [`POLL`] 마다 스냅숏을 견줘 찾는다(어느 길로 바뀌었든 — 화면 명령·
//!   원격 관리·만료·다른 인스턴스). 기기 지우기·서버 보류·경로 바뀜·계정 연결·묶임은 곧바로 깨운다(`Shared::poke_mirror`).
//! - **자동 다시 붙기로 묶인 직후**(사람이 깨우지 않은 다시 붙기 — 끊긴 뒤·자동 다시 묶기·서버 신호 `env_reactivated` — `Shared::mirror_bound`) 첫 보내기는 묶인 때부터 [`DEBOUNCE`] + 0~[`BOUND_SPREAD`]
//!   뒤(서버가 재시작하면 모든 PC 가 몇 초 안에 다시 묶여 미러가 한꺼번에 몰린다. 서버가 감당하기 쉽게 흩는다). 앱 시작·사람이 건 다시
//!   붙기에는 넣지 않고, 그 사이 기기 권한이 바뀌면(PC 사람의 승인·단계·종류·지우기 등) 곧바로 보통 디바운스로 돌아간다. 난수원은 시험이 넣는다.
//! - **보내지 않는 때**: 폰 연결 꺼짐(`relay.enabled`) · 계정 기기 접속 끔(`remote.account`) · 이 서버의 계정 연결 없음 · 묶인 계정이 다름 ·
//!   계정 단계가 탈퇴·밀려남·해제·재사용·손상·읽기 실패(`Account::mirror_file`).
//! - **실패**: 401 이면 토큰을 새로 받아 한 번만 다시(`Account::env_call`) · 404·410(환경 없음)이면 계정 연결 점검(새 토큰 — 환경이 정말 없어졌으면
//!   지금 규칙대로 멈춤, `Account::recheck_env`) · 그 밖(망·5xx·429·그 밖 4xx)은 [`BACKOFF_MIN`] 부터 두 배씩 [`BACKOFF_MAX`] 까지(±20%,
//!   `Retry-After` 는 10분까지 따른다). 이 스레드 안에서만 기다린다 — 화면·중계는 미러를 기다리지 않는다. 토큰 받기는 배경 길이라 계정 단계
//!   (`offline`·`auth` 의 즉시 다시 묶기)를 건드리지 않는다.
//! - 진단 기록(`relay.log`)에는 개수·상태 코드만 — 토큰·자격증명·cid 는 남기지 않는다.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::account::{self, Account, AccountFile};
use super::clock::{jitter_by, uniform_by, Clock, Dice, OsDice, Stamp, SystemClock, JITTER_PCT};
use super::grants::{self, Kind, Origin};
use super::Shared;
use crate::db;

/// 바뀜을 찾는 간격(스냅숏 견주기). 깨우면 곧바로
pub const POLL: Duration = Duration::from_secs(2);
/// 마지막 바뀜 뒤 이만큼 조용하면 보낸다(몰리면 한 번)
pub const DEBOUNCE: Duration = Duration::from_secs(3);
/// 계속 바뀌어도 첫 바뀜 뒤 이만큼 안에는 보낸다
pub const MAX_DELAY: Duration = Duration::from_secs(15);
/// 자동 다시 붙기로 묶인 직후 첫 보내기에 [`DEBOUNCE`] 위로 더하는 기다림의 상한(0~10초 고르게)
pub const BOUND_SPREAD: Duration = Duration::from_secs(10);
/// 바뀐 것이 없어도 다시 보내는 간격(±20%) — 서버 쪽 유실·재시작·다른 PC 의 덮어쓰기를 메운다
pub const RESYNC: Duration = Duration::from_secs(10 * 60);
/// 실패 뒤 기다림: 이 값부터 두 배씩
pub const BACKOFF_MIN: Duration = Duration::from_secs(15);
/// 실패 뒤 기다림의 상한(흔들기 전)
pub const BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);
/// 서버 `Retry-After` 를 따르는 상한(초)
const RETRY_AFTER_MAX: u64 = 10 * 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// 서버가 한 번에 받는 항목 수(`MAX_GRANT_ITEMS`)
pub const MAX_ITEMS: usize = 256;
/// 마지막으로 서버가 받은 계정 기기(환경 id · cid → 종류) — 지운 기기를 다음 스냅숏에 `revoked` 로 한 번 싣는다
pub const SENT_META: &str = "remote.grants_sent";
/// 서버가 받는 경로 값(`ck_remote_grant_path`)
const PATHS: [&str; 4] = ["relay", "direct", "lan", "offline"];

// ── 스냅숏 ──────────────────────────────────────────────────────────────────

/// 미러 항목 하나 — **계약 필드 8개뿐**(이름·pid·앱 문자열·접속 시각은 싣지 않는다). 순서도 계약 그대로
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub cid: String,
    /// 실효 단계(지운 기기는 없음 — `null`)
    pub level: Option<&'static str>,
    pub kind: String,
    pub kind_confirmed: bool,
    pub approve: bool,
    /// 늘 `account`(QR 기기는 싣지 않는다)
    pub origin: &'static str,
    pub state: &'static str,
    pub path: &'static str,
}

/// 마지막으로 서버가 받은 계정 기기 — 지운 기기를 알아보는 데만 쓴다
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
struct Sent {
    env: String,
    /// cid → (종류, 종류 확정)
    cids: BTreeMap<String, (String, bool)>,
}

fn load_sent(conn: &Connection) -> Option<Sent> {
    let mut s: Sent = db::get_meta(conn, SENT_META).and_then(|v| serde_json::from_str(&v).ok())?;
    // 손상·위조된 값이 서버로 가지 않게 — cid 는 ULID, 종류는 아는 값만
    s.cids.retain(|cid, (kind, _)| account::is_ulid(cid) && Kind::parse(kind).is_some());
    Some(s)
}

fn save_sent(conn: &Connection, s: &Sent) {
    if load_sent(conn).as_ref() != Some(s) {
        let _ = db::set_meta(conn, SENT_META, &serde_json::to_string(s).unwrap_or_default());
    }
}

pub struct Snapshot {
    pub env_id: String,
    /// 지금 이 PC 에 있는 계정 기기(cid 순)
    pub items: Vec<Item>,
    /// 지난번에 서버가 받았는데 지금은 없는 기기 — 이번 한 번 `revoked`
    pub revoked: Vec<Item>,
}

impl Snapshot {
    /// 바뀜 판정 열쇠 — 지금 기기들만. `revoked` 는 실려 가는 것일 뿐 바뀜이 아니다(서버가 받은 뒤 빠져도 그것 때문에 다시 보내지 않는다)
    fn key(&self) -> String {
        format!("{}|{}", self.env_id, serde_json::to_string(&self.items).unwrap_or_default())
    }

    /// 기기 권한만의 열쇠(경로 빼고) — 묶인 직후의 흩기 동안 사람이 권한을 바꿨나 본다(경로는 다시 붙기 때문에 저절로 바뀐다)
    fn grant_key(&self) -> String {
        let g: Vec<_> = self.items.iter().map(|i| (&i.cid, i.level, &i.kind, i.kind_confirmed, i.approve, i.state)).collect();
        format!("{}|{}", self.env_id, serde_json::to_string(&g).unwrap_or_default())
    }

    fn sendable(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().chain(self.revoked.iter()).take(MAX_ITEMS)
    }

    /// 보낼 본문 `{items:[…]}` — 지금 기기 먼저, 지운 기기 뒤(서버 상한 256개)
    pub fn body(&self) -> Value {
        json!({"items": self.sendable().collect::<Vec<_>>()})
    }

    /// 서버가 받으면 남길 것 — 이번에 실은 지금 기기들(지운 기기는 빠진다: 한 번만)
    fn sent(&self) -> Sent {
        Sent {
            env: self.env_id.clone(),
            cids: self.sendable().filter(|i| i.state != "revoked").map(|i| (i.cid.clone(), (i.kind.clone(), i.kind_confirmed))).collect(),
        }
    }
}

/// 이 PC 의 계정 기기 스냅숏(`env_id` = 이 PC 가 등록한 환경). 기기 행·경로 표시를 읽기만 한다
pub fn snapshot(conn: &Connection, shared: &Shared, env_id: &str) -> Snapshot {
    let acct = grants::bound_acct(conn);
    let paths: HashMap<String, String> = shared.paths().into_iter().map(|p| (p.pid, p.path)).collect();
    let mut items: Vec<Item> = grants::load_all(conn)
        .iter()
        .filter(|g| g.origin == Origin::Account && acct.is_some() && g.permit_acct == acct)
        .filter_map(|g| {
            let cid = g.cid.as_deref().filter(|c| account::is_ulid(c))?;
            let path = paths.get(&g.pid).and_then(|p| PATHS.iter().find(|x| **x == p.as_str())).copied().unwrap_or("offline");
            Some(Item {
                cid: cid.to_string(),
                level: Some(grants::effective_level(conn, g).name()),
                kind: if g.kind_confirmed { g.kind.name() } else { Kind::Unknown.name() }.to_string(),
                kind_confirmed: g.kind_confirmed,
                approve: grants::approve_ok(conn, g),
                origin: "account",
                state: if g.server_hold { "hold" } else { "approved" },
                path,
            })
        })
        .collect();
    items.sort_by(|a, b| a.cid.cmp(&b.cid));
    items.dedup_by(|a, b| a.cid == b.cid);
    let revoked = load_sent(conn)
        .filter(|s| s.env == env_id)
        .map(|s| {
            s.cids
                .into_iter()
                .filter(|(cid, _)| items.binary_search_by(|i| i.cid.as_str().cmp(cid)).is_err())
                .map(|(cid, (kind, kind_confirmed))| Item { cid, level: None, kind, kind_confirmed, approve: false, origin: "account", state: "revoked", path: "offline" })
                .collect()
        })
        .unwrap_or_default();
    Snapshot { env_id: env_id.to_string(), items, revoked }
}

/// 보내도 되나 — 폰 연결 켬 · 계정 기기 접속 켬 · 이 서버의 계정 연결(단계 정상) · 묶인 계정 일치. 아니면 이유
fn gate(shared: &Shared, conn: &Connection) -> Result<(Arc<Account>, AccountFile), &'static str> {
    if !super::enabled(conn) {
        return Err("relay_off");
    }
    if !grants::switch_on(conn, grants::ACCOUNT_SWITCH) {
        return Err("account_off");
    }
    let acc = shared.account().ok_or("no_account")?;
    let f = acc.mirror_file(conn).ok_or("not_linked")?;
    if grants::bound_acct(conn).as_deref() != Some(f.acct.as_str()) {
        return Err("not_bound");
    }
    Ok((acc, f))
}

/// [`backoff_by`] 를 OS 난수로(시험)
#[cfg(test)]
pub fn backoff(fails: u32, retry_after: Option<u64>) -> Duration {
    backoff_by(fails, retry_after, &OsDice)
}

/// 연달아 `fails` 번 실패한 뒤의 기다림 — 15초부터 두 배씩 5분까지, ±20%. 서버가 `Retry-After` 를 주면 그보다 짧지 않게(10분까지).
/// 난수원은 미러가 넘긴다(시험은 고정값)
pub fn backoff_by(fails: u32, retry_after: Option<u64>, dice: &dyn Dice) -> Duration {
    let base = BACKOFF_MIN.saturating_mul(1u32 << fails.saturating_sub(1).min(8)).min(BACKOFF_MAX);
    let w = jitter_by(base, JITTER_PCT, dice);
    match retry_after {
        Some(s) => w.max(Duration::from_secs(s.min(RETRY_AFTER_MAX))),
        None => w,
    }
}

// ── 미러 스레드 ─────────────────────────────────────────────────────────────

/// 한 번 둘러본 결과(시험·진단)
#[derive(Clone, Debug, PartialEq)]
pub enum Tick {
    /// 보내지 않는 상태 — 이유(`relay_off` · `account_off` · `no_account` · `not_linked` · `not_bound`)
    Off(&'static str),
    /// 보낼 것 없음(바뀜 없음 · 다시 보낼 때 전)
    Idle,
    /// 바뀜을 모으는 중(디바운스 · 자동 다시 붙기로 묶인 직후의 흩기)
    Waiting,
    /// 실패 뒤 기다리는 중
    Backoff,
    Sent { n: u64, ignored: u64 },
    Failed { status: u16, code: String },
}

#[derive(Default)]
struct MState {
    poked: bool,
    /// 마지막으로 본 스냅숏 열쇠 · 그것이 바뀐 때
    seen: Option<String>,
    changed_at: Option<Stamp>,
    /// 서버가 아직 받지 않은 바뀜이 처음 생긴 때(최대 지연)
    dirty_since: Option<Stamp>,
    /// 서버가 마지막으로 받은 스냅숏 열쇠 · 그때 · 다음 다시 보내기까지
    sent: Option<String>,
    sent_at: Option<Stamp>,
    resync_wait: Duration,
    /// 연달아 실패한 수 · (실패한 때, 기다림)
    fails: u32,
    retry: Option<(Stamp, Duration)>,
    /// 다음 둘러보기까지(디바운스·백오프가 POLL 보다 먼저 끝나면 그때)
    next: Option<Duration>,
    /// 자동 다시 붙기로 묶인 때 · 그때부터 첫 보내기까지(디바운스 + 0~10초) — 지나면 비운다
    hold: Option<(Stamp, Duration)>,
    /// 그 흩기가 시작될 때의 기기 권한 열쇠(경로 빼고) — 달라지면(사람이 권한을 바꿈) 흩기를 그만둔다
    hold_base: Option<String>,
}

pub struct Mirror {
    st: Mutex<MState>,
    cv: Condvar,
    /// 시험만 — 가짜 시계
    #[cfg(test)]
    pub(crate) test_clock: Mutex<Option<Arc<dyn Clock>>>,
    /// 시험만 — 흔들기 난수원(범위의 앞·뒤 끝)
    #[cfg(test)]
    pub(crate) test_dice: Mutex<Option<Arc<dyn Dice>>>,
}

impl Mirror {
    pub fn new() -> Arc<Mirror> {
        Arc::new(Mirror {
            st: Mutex::new(MState::default()),
            cv: Condvar::new(),
            #[cfg(test)]
            test_clock: Mutex::new(None),
            #[cfg(test)]
            test_dice: Mutex::new(None),
        })
    }

    fn clock(&self) -> Arc<dyn Clock> {
        #[cfg(test)]
        if let Some(c) = self.test_clock.lock().ok().and_then(|g| g.clone()) {
            return c;
        }
        Arc::new(SystemClock)
    }

    fn dice(&self) -> Arc<dyn Dice> {
        #[cfg(test)]
        if let Some(d) = self.test_dice.lock().ok().and_then(|g| g.clone()) {
            return d;
        }
        Arc::new(OsDice)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MState> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 깨운다(막지 않는다 — 표시를 켜고 신호만)
    pub fn poke(&self) {
        self.lock().poked = true;
        self.cv.notify_all();
    }

    /// 자동 다시 붙기(끊긴 뒤·자동 다시 묶기·서버 신호 `env_reactivated`)로 계정에 묶였다 — 첫 보내기를 지금부터 디바운스 + 0~10초 뒤로 흩고 깨운다.
    /// 백오프 중이면 그 시각이 먼저다(더 늦은 쪽). 막지 않는다
    pub fn bound_after_redial(&self) {
        let now = Stamp::now(&*self.clock());
        let w = DEBOUNCE + uniform_by(Duration::ZERO, BOUND_SPREAD, &*self.dice());
        {
            let mut st = self.lock();
            st.hold = Some((now, w));
            st.hold_base = None;
            st.poked = true;
        }
        self.cv.notify_all();
    }

    #[cfg(test)]
    pub fn poked_for_test(&self) -> bool {
        self.lock().poked
    }

    /// 다음 둘러보기까지 기다린다 — 깨우면 곧바로
    fn wait(&self) {
        let st = self.lock();
        if st.poked {
            return;
        }
        let d = st.next.map_or(POLL, |n| n.clamp(Duration::from_millis(100), POLL));
        let _ = self.cv.wait_timeout_while(st, d, |s| !s.poked);
    }

    /// 한 번 둘러본다 — 보낼 때면 보낸다(이 스레드 안에서 기다린다: 토큰 받기·HTTP 10초)
    pub fn tick(&self, shared: &Shared, conn: &Connection) -> Tick {
        let c = self.clock();
        let now = Stamp::now(&*c);
        let (acc, file) = match gate(shared, conn) {
            Ok(x) => x,
            Err(why) => {
                // 꺼졌다 — 다음에 켜지면(계정 연결 직후 포함) 처음부터: 바뀜으로 보고 한 번 보낸다
                *self.lock() = MState::default();
                return Tick::Off(why);
            }
        };
        let dice = self.dice();
        let snap = snapshot(conn, shared, &file.env_id);
        let key = snap.key();
        {
            let mut st = self.lock();
            st.poked = false;
            st.next = None;
            if st.seen.as_deref() != Some(key.as_str()) {
                st.seen = Some(key.clone());
                st.changed_at = Some(now);
            }
            let differs = st.sent.as_deref() != Some(key.as_str());
            if differs {
                st.dirty_since.get_or_insert(now);
            } else {
                st.dirty_since = None;
            }
            // 자동 다시 붙기로 묶인 직후의 흩기 — 시작 때와 기기 권한이 달라졌거나(사람이 승인·단계·종류·지우기) 다 기다렸으면 그만둔다
            let mut hold_left = None;
            if let Some((at, w)) = st.hold {
                let gk = snap.grant_key();
                let base = st.hold_base.get_or_insert_with(|| gk.clone());
                let by_person = *base != gk;
                let gone = at.elapsed(&*c);
                if by_person || gone >= w {
                    st.hold = None;
                    st.hold_base = None;
                } else {
                    hold_left = Some(w - gone);
                }
            }
            if let Some((at, wait)) = st.retry {
                let gone = at.elapsed(&*c);
                if gone < wait {
                    st.next = Some(wait - gone);
                    return Tick::Backoff;
                }
            }
            // 보낼 때(바뀜 · 다시 보낼 때)라도 흩기가 남았으면 그만큼 더 기다린다
            let due = differs || !st.sent_at.is_some_and(|t| t.elapsed(&*c) < st.resync_wait);
            if let Some(left) = hold_left.filter(|_| due) {
                st.next = Some(left);
                return Tick::Waiting;
            }
            if differs {
                let quiet = st.changed_at.map_or(DEBOUNCE, |t| t.elapsed(&*c));
                let dirty = st.dirty_since.map_or(Duration::ZERO, |t| t.elapsed(&*c));
                if quiet < DEBOUNCE && dirty < MAX_DELAY {
                    st.next = Some((DEBOUNCE - quiet).min(MAX_DELAY - dirty));
                    return Tick::Waiting;
                }
            } else if st.sent_at.is_some_and(|t| t.elapsed(&*c) < st.resync_wait) {
                return Tick::Idle;
            }
        }
        // 보낸다 — 잠금 밖에서(토큰 받기·HTTP 동안 깨우기가 막히지 않게)
        let r = acc.env_call(shared, conn, "POST", "grants", Some(&snap.body()), HTTP_TIMEOUT);
        let at = Stamp::now(&*c);
        match r {
            Ok(v) => {
                let periodic = {
                    let mut st = self.lock();
                    let periodic = st.sent.as_deref() == Some(key.as_str());
                    st.sent = Some(key);
                    st.sent_at = Some(at);
                    st.dirty_since = None;
                    st.resync_wait = jitter_by(RESYNC, JITTER_PCT, &*dice);
                    st.fails = 0;
                    st.retry = None;
                    periodic
                };
                save_sent(conn, &snap.sent());
                // 응답은 `{n, ignored}` — 모르는 필드는 무시한다
                let (n, ignored) = (v["n"].as_u64().unwrap_or(0), v["ignored"].as_u64().unwrap_or(0));
                if !periodic || ignored > 0 {
                    super::client::diag(&format!("권한 미러 보냄 {}개 · 서버 반영 {n} · 무시 {ignored}", snap.sendable().count()));
                }
                Tick::Sent { n, ignored }
            }
            Err(e) => {
                let wait = {
                    let mut st = self.lock();
                    st.fails = st.fails.saturating_add(1);
                    let w = backoff_by(st.fails, e.retry_after, &*dice);
                    st.retry = Some((at, w));
                    st.next = Some(w);
                    w
                };
                // 404·410 — 서버가 이 환경을 모른다: 계정 연결 점검(새 토큰 — 정말 없어졌으면 지금 규칙대로 멈춘다)
                if e.status == 404 || e.status == 410 {
                    acc.recheck_env(shared, conn);
                }
                super::client::diag(&format!("권한 미러 실패 {} {} — {}초 뒤 다시", e.status, e.code, wait.as_secs()));
                Tick::Failed { status: e.status, code: e.code }
            }
        }
    }
}

/// 미러 스레드를 띄우고 `Shared` 에 건다(앱 시작 때 한 번 — 폰 연결 스레드 옆). 자기 DB 연결로 돈다
pub fn spawn(shared: Arc<Shared>, db_path: PathBuf) {
    let m = Mirror::new();
    shared.set_mirror(m.clone());
    let r = std::thread::Builder::new().name("grants-mirror".into()).spawn(move || {
        let Ok(conn) = db::open(&db_path) else { return };
        loop {
            let _ = m.tick(&shared, &conn);
            m.wait();
        }
    });
    if r.is_err() {
        super::client::diag("권한 미러 스레드를 띄우지 못함");
    }
}
