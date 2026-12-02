//! 작업 위임 "항상 허용"(설정 › 작업 위임) — 사용자가 **이 PC 화면에서** 더 강한 경고를 읽고 확인 문구를 직접 쳐서 켠 동안,
//! 고른 범위(세션 하나 · 모든 세션)·고른 작업 범위(글만 · 글+파일 첨부)의 **새** Claude → Codex 요청을 허용 창 없이 허용한다.
//! 이미지 항상 허용(`image_auto`)과 따로 켜고 따로 꺼진다. 실행·회수·전달은 `delegate_job` 그대로다.
//!
//! 지키는 것(기본은 이미지 항상 허용보다 좁다 — 사용자가 고르면 모두 풀 수 있다)
//! - 켜는 길은 화면 명령 [`delegate_auto_enable`] 하나(메인 창에서만 · 확인 문구·기간·상한·범위를 Rust 가 다시 검사).
//!   켜진 상태는 메모리에 두고, 바뀔 때마다 `allow_store` 가 서명한 파일(600 · 옵션 값만)에 적어 앱을 다시 켜도 이어진다.
//!   폰·MCP 도구·세션에는 켜는 길이 없다.
//! - 기간 1시간 · 8시간 · 자동 상한 3/5/10(기본 5) · 1분 [`PER_MIN`]회(넘으면 그 요청은 허용 창) · 10분 [`BURST_N`]회를 넘으려 하면 멈춤.
//!   사용자가 켜기 창에서 고르면 기간 무기한 · 상한 무제한 · 과속 방지(1분·10분 수) 끄기 · 개인정보 검사 끄기(`screen_off`) ·
//!   쓰기 범위 포함(`write_in`) · Codex 요청 포함(`codex_in` — 모든 세션일 때) · 확인 안 된 세션 포함(`unverified_in`)도 된다.
//!   하루 실행 상한 · 열린 요청 상한 · 과금 게이트(구독 로그인) · 위임 깊이는 기능의 제한 풀기(`allow_store::Limits`)로 푼다.
//!   확인 문구 입력 · 메인 창에서만 켜기 · 요청 검사(크기·제어 문자·비밀 꼴 거절)는 풀지 않는다.
//! - **기본 대상 아님**(고르지 않으면 늘 허용 창): 쓰기 범위 · 켤 때 고르지 않은 파일 첨부 · Codex 가 낸 요청(세션을 확인할 수 없다) · 세션 미확인 ·
//!   개인정보·경로·주소 꼴(`delegate_job::pii_of` — 작업 글·자료·첨부 전부) · 하루 실행 상한 · 과금 게이트를 못 넘은 것.
//! - 멈춤·만료·끄기 때 자동으로 허용됐지만 시작하지 않은 요청은 허용 창으로 되돌린다([`revoke`] — 앱을 다시 켤 때도). 감사 기록에 켜기·끄기·멈춤·만료·복원·자동 처리.

use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::delegate_job::{self, Flags, Job, PolicyNote, BY_AUTO};
use crate::delegate_policy::Agent;
use crate::image_auto::{cap_label, Loose, FOREVER, FOREVER_LEFT_S};
use crate::image_job::{state, SessionInfo};
use crate::text;

pub const PHRASE_SESSION: &str = "작업 항상 허용";
pub const PHRASE_ALL: &str = "모든 세션 작업 항상 허용";
/// 유효 기간 — 1시간 · 8시간 · 무기한([끄기]를 누를 때까지 — 앱을 다시 켜도 이어진다)
pub const SPANS: [&str; 3] = ["1h", "8h", FOREVER];
pub const CAPS: [usize; 3] = [3, 5, 10];
pub const CAP_DEFAULT: usize = 5;
pub const PER_MIN: usize = 2;
const MIN_MS: i64 = 60_000;
pub const BURST_N: usize = 5;
pub const BURST_MS: i64 = 10 * 60_000;
pub const RECENT_MS: i64 = 24 * 60 * 60_000;
pub const RECENT_MAX: usize = 30;
pub const CHANGED_EVENT: &str = "delegate-auto-changed";

pub mod why {
    pub const BURST: &str = "burst";
    pub const CAP: &str = "cap";
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub serial: u64,
    pub all: bool,
    pub session_id: String,
    pub session_name: String,
    pub since_ms: i64,
    /// 끝 시각 — None 이면 무기한
    pub until_ms: Option<i64>,
    pub span: &'static str,
    /// 오늘 자동 상한 — None 이면 무제한
    pub cap: Option<usize>,
    /// 과속 방지(1분·10분 수) 끔
    pub rate_off: bool,
    /// 파일 첨부(읽기) 범위까지 — 아니면 글만
    pub files: bool,
    /// 개인정보·경로·주소 꼴 검사 끔
    pub screen_off: bool,
    /// 세션 확인이 안 된 요청도
    pub unverified_in: bool,
    /// 쓰기 범위 요청도
    pub write_in: bool,
    /// Codex 가 낸 요청(Codex → Claude)도 — 모든 세션일 때만 맞는다(Codex 요청에는 세션 ID 가 없다)
    pub codex_in: bool,
    pub count_from_ms: i64,
    pub paused: Option<Pause>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub why: &'static str,
    pub at_ms: i64,
}

impl Grant {
    /// 기간이 끝났나 — 무기한이면 끝나지 않는다
    pub fn expired(&self, now: i64) -> bool {
        self.until_ms.is_some_and(|u| now >= u)
    }

    pub fn live(&self, now: i64) -> bool {
        self.paused.is_none() && !self.expired(now)
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct EnableReq {
    pub all: bool,
    #[serde(default)]
    pub session_id: Option<String>,
    pub span: String,
    pub cap: usize,
    /// 자동 상한 없음(무제한) — 참이면 `cap` 은 보지 않는다
    #[serde(default)]
    pub unlimited: bool,
    /// 과속 방지 끄기
    #[serde(default)]
    pub rate_off: bool,
    /// 파일 첨부 범위까지 허용
    #[serde(default)]
    pub files: bool,
    /// 개인정보 검사 끄기
    #[serde(default)]
    pub screen_off: bool,
    /// 확인 안 된 세션 포함
    #[serde(default)]
    pub unverified_in: bool,
    /// 쓰기 범위 포함
    #[serde(default)]
    pub write_in: bool,
    /// Codex 요청 포함
    #[serde(default)]
    pub codex_in: bool,
    /// 켜면서 함께 바꿀 제한 풀기 — 없으면 지금 값 그대로
    #[serde(default)]
    pub limits: Option<crate::allow_store::Limits>,
    pub typed: String,
}

pub fn phrase(all: bool) -> &'static str {
    if all {
        PHRASE_ALL
    } else {
        PHRASE_SESSION
    }
}

pub fn phrase_ok(all: bool, typed: &str) -> bool {
    typed.trim() == phrase(all)
}

fn until_of(span: &str, now: i64) -> Option<(&'static str, Option<i64>)> {
    match span {
        "1h" => Some(("1h", Some(now + 60 * MIN_MS))),
        "8h" => Some(("8h", Some(now + 8 * 60 * MIN_MS))),
        FOREVER => Some((FOREVER, None)),
        _ => None,
    }
}

/// 켜기 검사 — 확인 문구 · 위임 켜짐(`feature_on` — Claude → Codex, 또는 Codex 요청 포함이면 Codex → Claude) · 기간 · 상한(무제한이면 보지 않음) ·
/// 범위(Claude Code 세션 하나 또는 모두)
pub fn grant_from(r: &EnableReq, now: i64, feature_on: bool, lookup: &dyn Fn(&str) -> Option<SessionInfo>, used_today: usize, serial: u64) -> Result<Grant, String> {
    if !phrase_ok(r.all, &r.typed) {
        return Err(format!("확인 문구가 맞지 않습니다 — 「{}」를 그대로 입력하세요", phrase(r.all)));
    }
    if !feature_on {
        return Err("Claude → Codex 작업 위임이 꺼져 있습니다 — 먼저 켜세요(Codex → Claude 만 켰다면 '모든 세션'과 'Codex 요청 포함'을 고르세요)".into());
    }
    let (span, until_ms) = until_of(&r.span, now).ok_or("유효 기간은 1시간 · 8시간 · 무기한 중 하나입니다")?;
    let cap = if r.unlimited {
        None
    } else {
        if !CAPS.contains(&r.cap) {
            return Err("자동 처리 하루 상한은 3 · 5 · 10 · 무제한 중 하나입니다".into());
        }
        if used_today >= r.cap {
            return Err(format!("오늘 이미 항상 허용으로 {used_today}건을 처리해 상한 {}건에 닿았습니다", r.cap));
        }
        Some(r.cap)
    };
    let (session_id, session_name) = if r.all {
        (String::new(), "모든 세션".to_string())
    } else {
        let sid = r.session_id.as_deref().map(str::trim).filter(|s| crate::channel::valid_session_id(s)).ok_or("항상 허용할 세션을 고르세요")?;
        let info = lookup(sid).ok_or("그 세션을 찾을 수 없습니다")?;
        if info.codex {
            return Err("Codex 세션은 고를 수 없습니다(Codex 가 낸 요청은 세션을 확인할 수 없어 늘 허용 창으로 갑니다)".into());
        }
        let short: String = sid.chars().take(6).collect();
        let name = Some(info.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("세션 {short}"));
        (sid.to_string(), name)
    };
    if r.limits.is_some_and(|l| !l.valid()) {
        return Err("제한 풀기 값이 맞지 않습니다".into());
    }
    Ok(Grant {
        serial,
        all: r.all,
        session_id,
        session_name,
        since_ms: now,
        until_ms,
        span,
        cap,
        rate_off: r.rate_off,
        files: r.files,
        screen_off: r.screen_off,
        unverified_in: r.unverified_in,
        write_in: r.write_in,
        codex_in: r.codex_in,
        count_from_ms: now,
        paused: None,
    })
}

/// 고른 값(다음 켜기 창에 미리 채움 · 저장용)
pub fn pick_of(g: &Grant) -> crate::allow_store::Pick {
    crate::allow_store::Pick {
        all: g.all,
        session_id: g.session_id.clone(),
        span: g.span.to_string(),
        cap: g.cap,
        rate_off: g.rate_off,
        screen_off: g.screen_off,
        unverified_in: g.unverified_in,
        files: g.files,
        write_in: g.write_in,
        codex_in: g.codex_in,
    }
}

/// 저장할 값 — 세션 이름·작업 글 없음
pub fn rec_of(g: &Grant) -> crate::allow_store::Rec {
    crate::allow_store::Rec {
        pick: pick_of(g),
        since_ms: g.since_ms,
        until_ms: g.until_ms,
        paused: g.paused.map(|p| p.why.to_string()),
        paused_ms: g.paused.map_or(0, |p| p.at_ms),
    }
}

/// 저장한 값 → 항상 허용(복원) — `image_auto::from_rec` 와 같은 규칙(`off` · `expired` · `form`)
pub fn from_rec(r: &crate::allow_store::Rec, now: i64, feature_on: bool, lookup: &dyn Fn(&str) -> Option<SessionInfo>, serial: u64) -> Result<Grant, &'static str> {
    let p = &r.pick;
    let span = SPANS.iter().copied().find(|s| *s == p.span).ok_or("form")?;
    if (span == FOREVER) != r.until_ms.is_none() || p.cap.is_some_and(|c| !CAPS.contains(&c)) {
        return Err("form");
    }
    let (session_id, session_name) = if p.all {
        (String::new(), "모든 세션".to_string())
    } else {
        let sid = p.session_id.trim();
        if !crate::channel::valid_session_id(sid) {
            return Err("form");
        }
        let info = lookup(sid);
        if info.as_ref().is_some_and(|i| i.codex) {
            return Err("form");
        }
        let short: String = sid.chars().take(6).collect();
        (sid.to_string(), info.map(|i| i.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("세션 {short}")))
    };
    if !feature_on {
        return Err("off");
    }
    if r.until_ms.is_some_and(|u| now >= u) {
        return Err("expired");
    }
    let paused = match r.paused.as_deref() {
        None => None,
        Some(why::BURST) => Some(Pause { why: why::BURST, at_ms: r.paused_ms }),
        Some(why::CAP) => Some(Pause { why: why::CAP, at_ms: r.paused_ms }),
        Some(_) => return Err("form"),
    };
    Ok(Grant {
        serial,
        all: p.all,
        session_id,
        session_name,
        since_ms: r.since_ms,
        until_ms: r.until_ms,
        span,
        cap: p.cap,
        rate_off: p.rate_off,
        files: p.files,
        screen_off: p.screen_off,
        unverified_in: p.unverified_in,
        write_in: p.write_in,
        codex_in: p.codex_in,
        count_from_ms: now,
        paused,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Auto,
    Manual(&'static str),
    Pause(&'static str),
}

pub fn is_auto(j: &Job) -> bool {
    j.decided_by.as_deref() == Some(BY_AUTO)
}

fn auto_since(jobs: &[Job], from: i64) -> usize {
    jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| d >= from)).count()
}

pub fn used_today(jobs: &[Job], now: i64) -> usize {
    let today = crate::image_job::local_day(now);
    jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| crate::image_job::local_day(d) == today)).count()
}

/// 대기 요청 하나를 항상 허용으로 넘길지 — 순서: 상태 → 멈춤 → 기간(무기한이면 통과) → 요청한 쪽(Claude → Codex · `codex_in` 이면 Codex → Claude 도) →
/// 쓰기 범위(`write_in` 이면 통과) → 파일 범위 → 세션 범위 → 세션 확인(`unverified_in` · Codex 요청 포함이면 통과) → 개인정보 꼴(`screen_off` 면 통과) →
/// 하루 실행 상한(제한 풀기 `daily_off` 면 통과) → 자동 상한(멈춤 · 무제한이면 통과) → 10분 수(멈춤) → 1분 수(둘 다 과속 방지 — 끄면 통과) →
/// 과금 게이트(위임받는 쪽 CLI — 제한 풀기 `api_key` 면 로그인만 본다)
pub fn judge(g: &mut Grant, j: &Job, jobs: &[Job], now: i64, gate: &mut dyn FnMut(Agent) -> Result<(), String>) -> Verdict {
    if j.state != state::PENDING {
        return Verdict::Manual("state");
    }
    if g.paused.is_some() {
        return Verdict::Manual("paused");
    }
    if g.expired(now) {
        return Verdict::Manual("expired");
    }
    let from_codex = j.from == "codex" && j.to == "claude";
    // Codex 요청 포함(`codex_in`)은 "모든 세션"일 때만 뜻이 있다 — 세션 하나 범위에서 켜 둔 값(옛 저장값 등)은 쓰지 않는다
    let codex_ok = from_codex && g.codex_in && g.all;
    if !(j.from == "claude" && j.to == "codex") && !codex_ok {
        return Verdict::Manual("from");
    }
    if j.scope == "write" && !g.write_in {
        return Verdict::Manual("write");
    }
    if j.scope == "files" && !g.files {
        return Verdict::Manual("files");
    }
    if !matches!(j.scope.as_str(), "text" | "files" | "write") {
        return Verdict::Manual("state");
    }
    if !g.all && j.session_id != g.session_id {
        return Verdict::Manual("scope");
    }
    if !j.verified && !(g.unverified_in || codex_ok) {
        return Verdict::Manual("unverified");
    }
    // 위임받은 AI 가 다시 맡긴 요청(깊이 2 이상)은 부탁한 대화를 확인할 수 없다 — "확인 안 된 세션 포함"을 고른 경우만
    if j.depth > 1 && !g.unverified_in {
        return Verdict::Manual("unverified");
    }
    if j.pii.is_some() && !g.screen_off {
        return Verdict::Manual("screen");
    }
    if delegate_job::daily_full(jobs, now) {
        return Verdict::Manual("daily");
    }
    if g.cap.is_some_and(|cap| used_today(jobs, now) >= cap) {
        g.paused = Some(Pause { why: why::CAP, at_ms: now });
        return Verdict::Pause(why::CAP);
    }
    if !g.rate_off {
        if auto_since(jobs, (now - BURST_MS).max(g.count_from_ms)) >= BURST_N {
            g.paused = Some(Pause { why: why::BURST, at_ms: now });
            return Verdict::Pause(why::BURST);
        }
        if auto_since(jobs, (now - MIN_MS).max(g.count_from_ms)) >= PER_MIN {
            return Verdict::Manual("rate");
        }
    }
    if gate(if from_codex { Agent::Claude } else { Agent::Codex }).is_err() {
        return Verdict::Manual("billing");
    }
    Verdict::Auto
}

pub fn note(code: &str, g: &Grant) -> String {
    match code {
        "paused" => "작업 항상 허용이 멈춰 있어 직접 확인합니다".into(),
        "expired" => "작업 항상 허용 기간이 끝나 직접 확인합니다".into(),
        "from" => "Codex 가 낸 요청은 세션을 확인할 수 없어 항상 허용 대상이 아닙니다".into(),
        "write" => "쓰기 범위 요청은 늘 직접 확인합니다".into(),
        "files" => "파일 첨부 요청 — 항상 허용을 '글만'으로 켜 두어 직접 확인합니다".into(),
        "scope" => format!("작업 항상 허용 대상({})이 아닌 세션이라 직접 확인합니다", text::clip(&g.session_name, 40)),
        "unverified" => "세션을 프로세스로 확인하지 못해 항상 허용에서 뺐습니다".into(),
        "screen" => "작업 글·자료·첨부에 개인정보·경로·주소처럼 보이는 글이 있어 직접 확인합니다".into(),
        "daily" => format!("오늘 작업 위임 실행 상한({}회)에 닿았습니다", delegate_job::DAILY_CAP),
        why::CAP => format!("작업 항상 허용의 오늘 상한({})에 닿아 멈췄습니다 — 직접 확인합니다", cap_label(g.cap)),
        why::BURST => format!("10분 안 자동 처리가 {BURST_N}회를 넘으려 해 작업 항상 허용을 멈췄습니다 — 직접 확인합니다"),
        "rate" => format!("1분 안 자동 처리 {PER_MIN}회에 닿아 이 요청은 직접 확인합니다"),
        "billing" => "과금 경로(구독 로그인)를 확인하지 못해 직접 확인합니다".into(),
        _ => "직접 확인합니다".into(),
    }
}

pub const NOTE_REVOKED: &str = "작업 항상 허용이 꺼지거나 멈춰, 시작 전이던 이 요청을 허용 창으로 돌렸습니다";

pub fn revoke(dir: &Path, now: i64) -> Vec<Job> {
    let mut out = Vec::new();
    for j in delegate_job::all_jobs(dir).into_iter().filter(|j| j.state == state::APPROVED && is_auto(j)) {
        let mut moved = false;
        if let Some(n) = delegate_job::update(dir, &j.id, |x| {
            if !(x.state == state::APPROVED && is_auto(x)) {
                return false;
            }
            x.state = state::PENDING.into();
            x.decided_by = None;
            x.decided_ms = None;
            x.created_ms = now;
            x.reminded = false;
            x.auto_note = Some(NOTE_REVOKED.into());
            moved = true;
            true
        }) {
            if moved {
                delegate_job::untrust(&n.id);
                delegate_job::audit(dir, &n, "auto_revoked", now);
                out.push(n);
            }
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct Step {
    pub new: Vec<Job>,
    pub auto: Vec<Job>,
    pub paused: Option<&'static str>,
    pub ended: bool,
    pub revoked: Vec<Job>,
}

/// 기간 확인 → 거두기(+정책 추천 · 판단) → (항상 허용이 없거나 멈췄으면) 되돌리기. `g` 는 이 바퀴의 사본 — 부르는 쪽이 [`commit`] 으로 적는다
#[allow(clippy::too_many_arguments)]
pub fn step(
    dir: &Path,
    g: &mut Option<Grant>,
    now: i64,
    flags: &Flags,
    lookup: &dyn Fn(&str) -> Option<SessionInfo>,
    policy: &dyn Fn(&str, Agent) -> Option<PolicyNote>,
    gate: &mut dyn FnMut(Agent) -> Result<(), String>,
) -> Step {
    let mut out = Step::default();
    if g.as_ref().is_some_and(|x| x.expired(now)) {
        *g = None;
        out.ended = true;
    }
    let was_paused = g.as_ref().is_some_and(|x| x.paused.is_some());
    out.new = delegate_job::drain_with(dir, now, flags, lookup, policy, &mut |j, jobs| match g.as_mut() {
        None => delegate_job::Auto::No,
        Some(gr) => match judge(gr, j, jobs, now, gate) {
            Verdict::Auto => delegate_job::Auto::Approve,
            Verdict::Manual(code) | Verdict::Pause(code) => delegate_job::Auto::Note(note(code, gr)),
        },
    });
    out.auto = out.new.iter().filter(|j| is_auto(j)).cloned().collect();
    if !was_paused {
        out.paused = g.as_ref().and_then(|x| x.paused).map(|p| p.why);
    }
    if !g.as_ref().is_some_and(|x| x.live(now)) {
        out.revoked = revoke(dir, now);
    }
    out
}

// ── 메모리 상태 ────────────────────────────────────────────────────────────────

#[cfg(not(test))]
static GRANT: std::sync::Mutex<Option<Grant>> = std::sync::Mutex::new(None);
#[cfg(test)]
thread_local! {
    static GRANT_T: std::cell::RefCell<Option<Grant>> = const { std::cell::RefCell::new(None) };
}
static SERIAL: AtomicU64 = AtomicU64::new(0);
/// 트레이가 잠금 없이 읽는 값 — `allow_store::bits`
static TRAY: AtomicU8 = AtomicU8::new(0);

fn with<R>(f: impl FnOnce(&mut Option<Grant>) -> R) -> R {
    #[cfg(not(test))]
    {
        let mut g = GRANT.lock().unwrap_or_else(|p| p.into_inner());
        let r = f(&mut g);
        TRAY.store(mark_of(g.as_ref(), &crate::allow_store::task()), Ordering::SeqCst);
        r
    }
    #[cfg(test)]
    {
        GRANT_T.with(|c| f(&mut c.borrow_mut()))
    }
}

/// 이 항상 허용이 풀 수 있는 것을 모두 풀었나(프리셋 "모두 제한 없음")
pub fn all_loose(g: &Grant, l: &crate::allow_store::Limits) -> bool {
    g.until_ms.is_none()
        && g.cap.is_none()
        && g.rate_off
        && g.files
        && g.screen_off
        && g.unverified_in
        && g.write_in
        && g.codex_in
        && l.daily_off
        && l.open_off
        && l.api_key
        && l.depth == 0
}

pub fn mark_of(g: Option<&Grant>, l: &crate::allow_store::Limits) -> u8 {
    match g {
        None => 0,
        Some(x) => crate::allow_store::mark(true, x.paused.is_some(), x.until_ms.is_none(), x.cap.is_none(), x.rate_off, all_loose(x, l)),
    }
}

/// 트레이 표시 비트
pub fn tray_mark() -> u8 {
    TRAY.load(Ordering::SeqCst)
}

pub fn refresh_mark() {
    with(|_| ());
}

/// 복원한 작업 항상 허용을 넣는다 — 그사이 새로 켰으면 덮지 않는다. 넣었나
pub fn install_restored(g: Grant) -> bool {
    with(|x| {
        if x.is_some() {
            return false;
        }
        *x = Some(g);
        true
    })
}

/// "모두 제한 없음" — 켜져 있는 작업 항상 허용의 옵션을 모두 푼다(범위는 그대로 · 멈춤 풀림)
pub fn loosen_all(dir: &Path, now: i64) -> bool {
    let g = with(|x| {
        let g = x.as_mut()?;
        g.serial = next_serial();
        g.until_ms = None;
        g.span = FOREVER;
        g.cap = None;
        g.rate_off = true;
        g.files = true;
        g.screen_off = true;
        g.unverified_in = true;
        g.write_in = true;
        g.codex_in = true;
        g.paused = None;
        g.count_from_ms = now;
        Some(g.clone())
    });
    if let Some(g) = &g {
        audit_grant(dir, "auto_loosen", Some(g), "preset", now);
    }
    g.is_some()
}

/// 이 항상 허용 + 지금 제한 풀기
pub fn loose_of(g: Option<&Grant>, limits: crate::allow_store::Limits) -> Loose {
    Loose {
        forever: g.is_some_and(|g| g.until_ms.is_none()),
        unlimited: g.is_some_and(|g| g.cap.is_none()),
        rate_off: g.is_some_and(|g| g.rate_off),
        screen_off: g.is_some_and(|g| g.screen_off),
        unverified_in: g.is_some_and(|g| g.unverified_in),
        write_in: g.is_some_and(|g| g.write_in),
        codex_in: g.is_some_and(|g| g.codex_in),
        limits,
    }
}

pub fn next_serial() -> u64 {
    SERIAL.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn snapshot() -> Option<Grant> {
    with(|g| g.clone())
}

pub fn active() -> bool {
    with(|g| g.as_ref().is_some_and(|x| x.paused.is_none()))
}

fn install(g: Grant) {
    with(|x| *x = Some(g));
}

fn take() -> Option<Grant> {
    with(Option::take)
}

pub fn commit(before: &Option<Grant>, after: Option<Grant>) -> bool {
    with(|x| {
        let same = x.as_ref().map(|g| g.serial) == before.as_ref().map(|g| g.serial);
        if same {
            *x = after;
        }
        same
    })
}

pub fn turn_off(dir: &Path, by: &str, now: i64) -> bool {
    let was = take();
    if let Some(g) = &was {
        audit_grant(dir, "auto_off", Some(g), by, now);
    }
    revoke(dir, now);
    was.is_some()
}

pub fn audit_grant(dir: &Path, ev: &str, g: Option<&Grant>, why: &str, now: i64) {
    crate::paths::ensure_private_dir(dir);
    let line = json!({
        "at": now, "ev": ev, "why": why,
        "scope": g.map(|g| if g.all { "all" } else { "session" }),
        "files": g.map(|g| g.files),
        "sid": g.map(|g| g.session_id.chars().take(6).collect::<String>()),
        "until": g.map(|g| g.until_ms), "cap": g.map(|g| g.cap),
        "span": g.map(|g| g.span), "rate_off": g.map(|g| g.rate_off),
        "screen_off": g.map(|g| g.screen_off), "unverified_in": g.map(|g| g.unverified_in),
        "write_in": g.map(|g| g.write_in), "codex_in": g.map(|g| g.codex_in),
    });
    delegate_job::append_line(dir, &line);
}

// ── 알림 문구 ─────────────────────────────────────────────────────────────────

pub const ENDED_TITLE: &str = "🤝 작업 항상 허용이 끝났습니다";
pub const ENDED_BODY: &str = "유효 기간이 지나 꺼졌습니다 — 새 작업 위임 요청은 다시 허용 창으로 갑니다";
pub const PAUSED_TITLE: &str = "⏸ 작업 항상 허용을 멈췄습니다";

pub fn pause_body(why_code: &str, g: Option<&Grant>) -> String {
    match why_code {
        why::CAP => format!("오늘 자동 처리 상한({}회)에 닿았습니다 — 새 요청은 허용 창으로 갑니다", g.and_then(|g| g.cap).unwrap_or(CAP_DEFAULT)),
        _ => format!("10분 안 자동 처리가 {BURST_N}회를 넘으려 했습니다 — 새 요청은 허용 창으로 갑니다. 세션이 무엇을 맡기는지 확인하세요"),
    }
}

pub fn revoked_title(n: usize) -> String {
    format!("🤝 시작 전이던 작업 위임 {n}건을 허용 창으로 돌렸습니다")
}

pub fn auto_text(j: &Job, used: usize, g: Option<&Grant>) -> (String, String) {
    let cap = g.map(|g| g.cap.map_or_else(|| "무제한".to_string(), |c| c.to_string())).unwrap_or_else(|| "-".into());
    (
        format!("🤝 항상 허용으로 작업 위임을 처리합니다 — {}", text::clip(&j.session_name, 40)),
        format!("{} · 오늘 자동 {used}/{cap} · 끄려면 Conoti AI 설정 › 작업 위임", delegate_job::kind_label(&j.kind)),
    )
}

// ── 화면 ──────────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Warning {
    pub strong: Vec<String>,
    /// 사용자가 제한을 푼 것마다 한 줄 — 고르지 않았으면 비어 있다
    pub loose: Vec<String>,
    pub lines: Vec<String>,
    pub limits: String,
    pub phrase: &'static str,
}

/// 작업 위임의 글 — 이름 · 하루 실행 상한 · 열린 요청 상한 · 외부 서비스 · 과금 게이트 CLI
pub const CTX: crate::image_auto::Ctx = crate::image_auto::Ctx {
    what: "작업 위임",
    daily: delegate_job::DAILY_CAP,
    open: (delegate_job::OPEN_PER_SESSION, delegate_job::OPEN_TOTAL),
    to: "ChatGPT(Codex)·Claude",
    cli: "Codex·Claude Code",
    task: true,
};

/// 켜기 창의 경고 — 이미지 항상 허용보다 강하다(작업 지시·첨부 내용이 그대로 다른 회사 모델로 감). `cap` None = 무제한
pub fn warning(all: bool, cap: Option<usize>, files: bool, o: &Loose) -> Warning {
    let o = Loose { unlimited: cap.is_none(), ..*o };
    let who = if all { "모든 Claude Code 세션" } else { "고른 세션" };
    let period = if o.forever {
        "무기한 — [끄기]를 누를 때까지 켜져 있고, 앱을 다시 켜도 이어집니다."
    } else {
        "유효 기간이 지나면 저절로 꺼지고 알립니다(앱을 다시 켜도 남은 기간만큼 이어집니다)."
    };
    let count = match (cap, o.limits.daily_off) {
        (Some(c), _) => format!("자동 처리는 오늘 {c}회"),
        (None, false) => format!("자동 처리 횟수 상한은 없고(하루 실행 {}회까지)", delegate_job::DAILY_CAP),
        (None, true) => "자동 처리 횟수 상한도 하루 실행 상한도 없고".to_string(),
    };
    let rate = if o.rate_off {
        "과속 방지(1분·10분 안 수)는 꺼집니다.".to_string()
    } else {
        format!("1분에 {PER_MIN}회까지이고, 10분 안에 {BURST_N}회를 넘으려 하면 멈춥니다.")
    };
    let mut strong = vec!["작업 위임은 이미지보다 위험합니다: 세션이 쓴 작업 지시와 자료가 사람이 읽지 않은 채 다른 회사 모델(OpenAI Codex · Anthropic Claude)로 전송되고, 그 결과가 세션의 다음 행동에 쓰입니다.".to_string()];
    if all {
        strong.push("모든 세션: 지금 열린 세션과 앞으로 여는 세션 — 다른 프로젝트·백그라운드 작업·하위 작업 세션까지 — 의 위임 요청이 확인 없이 실행됩니다. 세션 하나만 필요하면 '이 세션만'을 고르세요.".into());
    }
    if files {
        strong.push("파일 첨부까지: 세션이 고른 프로젝트 파일의 내용이 사람이 보지 않은 채 전송됩니다. 앱은 숨김·비밀 이름·비밀 꼴 내용만 거릅니다.".into());
    }
    // 고르지 않은 대상 아님 — 늘 허용 창
    let mut manual: Vec<&str> = Vec::new();
    if !o.write_in {
        manual.push("쓰기 범위");
    }
    if !o.codex_in {
        manual.push("Codex 가 낸 요청(Codex → Claude)");
    }
    if !o.unverified_in {
        manual.push("확인되지 않은 세션의 요청");
    }
    if !o.screen_off {
        manual.push("개인정보·경로·주소처럼 보이는 글이 든 요청");
    }
    let usage = if o.limits.api_key { "구독 사용량(API 키로 로그인돼 있으면 API 요금)을 씁니다" } else { "ChatGPT 구독 사용량을 씁니다" };
    let mut lines = vec![
        format!("켜 두는 동안 {who}이 맡기는 {} 요청은 허용 창 없이 바로 실행됩니다 — {usage}.", if files { "글·파일 첨부" } else { "글만" }),
        "세션이 웹 페이지·파일에서 읽은 지시에 속아 엉뚱한 작업이나 정보를 내보낼 수 있습니다. 결과 글에 든 지시가 세션을 움직일 수도 있습니다.".into(),
        if o.screen_off {
            "비밀 값·개인정보가 섞여도 걸러지지 않습니다 — 개인정보 검사를 껐고, 앱은 API 키·토큰 꼴만 거절합니다.".into()
        } else {
            "비밀 값·개인정보가 섞여도 다 걸러지지 않을 수 있습니다 — 앱은 흔한 형식(API 키·토큰·이메일·전화번호·경로 등)만 검사합니다.".into()
        },
    ];
    if !manual.is_empty() {
        lines.push(format!("{}은 켜 두어도 늘 허용 창으로 갑니다.", manual.join(", ")));
    }
    lines.push("결과 파일은 이 PC 의 앱 데이터 폴더(attachments/delegate)에 쌓이고 저절로 지워지지 않습니다.".into());
    Warning {
        strong,
        loose: crate::image_auto::loose_lines(&CTX, &o),
        lines,
        limits: format!("{period} {count} · {rate} 켜 둔 상태는 데이터 폴더에 서명해 저장되고, 설정 › 작업 위임·메인 창 위 띠·메뉴 막대에서 언제든 끌 수 있습니다."),
        phrase: phrase(all),
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AutoItem {
    pub id: String,
    pub session_name: String,
    pub kind: String,
    pub state: String,
    pub decided_ms: i64,
    pub finished_ms: Option<i64>,
    pub task: String,
    pub result: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Status {
    pub on: bool,
    pub paused: Option<&'static str>,
    pub pause_text: Option<String>,
    pub all: bool,
    pub files: bool,
    pub session_id: String,
    pub session_name: String,
    pub since_ms: i64,
    /// 끝 시각 — 켜져 있고 무기한이면 null(꺼져 있으면 0)
    pub until_ms: Option<i64>,
    pub span: &'static str,
    /// 오늘 자동 상한 — 켜져 있고 무제한이면 null(꺼져 있으면 기본값)
    pub cap: Option<usize>,
    pub rate_off: bool,
    pub screen_off: bool,
    pub unverified_in: bool,
    pub write_in: bool,
    pub codex_in: bool,
    /// 기능의 제한 풀기(늘)
    pub limits: crate::allow_store::Limits,
    /// 지금 푼 것의 경고 줄
    pub loose: Vec<String>,
    /// 마지막으로 고른 값
    pub last: Option<crate::allow_store::Pick>,
    pub persist: crate::allow_store::PersistView,
    pub used_today: usize,
    pub daily_cap: usize,
    pub open_per_session: usize,
    pub open_total: usize,
    pub per_min: usize,
    pub burst_n: usize,
    pub burst_min: i64,
    pub spans: [&'static str; 3],
    pub caps: [usize; 3],
    pub cap_default: usize,
    /// 위임 깊이 고르기 값(0 = 무제한)
    pub depths: [u8; 4],
    pub recent: Vec<AutoItem>,
}

pub fn status_of(g: Option<&Grant>, jobs: &[Job], now: i64) -> Status {
    let mut recent: Vec<&Job> = jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| now - d <= RECENT_MS)).collect();
    recent.sort_by(|a, b| b.decided_ms.cmp(&a.decided_ms).then_with(|| b.id.cmp(&a.id)));
    let limits = crate::allow_store::task();
    Status {
        on: g.is_some(),
        paused: g.and_then(|g| g.paused).map(|p| p.why),
        pause_text: g.and_then(|x| x.paused.map(|p| pause_body(p.why, Some(x)))),
        all: g.is_some_and(|g| g.all),
        files: g.is_some_and(|g| g.files),
        session_id: g.map(|g| g.session_id.clone()).unwrap_or_default(),
        session_name: g.map(|g| g.session_name.clone()).unwrap_or_default(),
        since_ms: g.map_or(0, |g| g.since_ms),
        until_ms: g.map_or(Some(0), |g| g.until_ms),
        span: g.map_or("", |g| g.span),
        cap: g.map_or(Some(CAP_DEFAULT), |g| g.cap),
        rate_off: g.is_some_and(|g| g.rate_off),
        screen_off: g.is_some_and(|g| g.screen_off),
        unverified_in: g.is_some_and(|g| g.unverified_in),
        write_in: g.is_some_and(|g| g.write_in),
        codex_in: g.is_some_and(|g| g.codex_in),
        limits,
        loose: crate::image_auto::loose_lines(&CTX, &loose_of(g, limits)),
        last: crate::allow_store::last(crate::allow_store::Feature::Task),
        persist: crate::allow_store::persist_view(),
        used_today: used_today(jobs, now),
        daily_cap: delegate_job::DAILY_CAP,
        open_per_session: delegate_job::OPEN_PER_SESSION,
        open_total: delegate_job::OPEN_TOTAL,
        per_min: PER_MIN,
        burst_n: BURST_N,
        burst_min: BURST_MS / MIN_MS,
        spans: SPANS,
        caps: CAPS,
        cap_default: CAP_DEFAULT,
        depths: crate::allow_store::DEPTHS,
        recent: recent
            .into_iter()
            .take(RECENT_MAX)
            .map(|j| AutoItem {
                id: j.id.clone(),
                session_name: j.session_name.clone(),
                kind: j.kind.clone(),
                state: j.state.clone(),
                decided_ms: j.decided_ms.unwrap_or(j.created_ms),
                finished_ms: j.finished_ms,
                task: text::clip(text::first_line(&j.task), 80),
                result: j.result.clone(),
                error: j.error.clone(),
            })
            .collect(),
    }
}

/// 폰 목록(`dlg_requests.auto_allow`)에 실을 값 — 세션 ID·글 없음. 없으면 None(칸을 싣지 않는다)
pub fn phone_view(g: Option<&Grant>, jobs: &[Job], now: i64) -> Option<serde_json::Value> {
    let g = g?;
    let mut v = json!({
        "scope": if g.all { "all" } else { "session" },
        "files": g.files,
        "until": g.until_ms.map(crate::time::iso_from_ms),
        "left_s": g.until_ms.map_or(FOREVER_LEFT_S, |u| (u - now).max(0) / 1000),
        "paused": g.paused.map(|p| p.why),
        "used_today": used_today(jobs, now),
        "cap": g.cap.unwrap_or(delegate_job::DAILY_CAP),
    });
    if !g.all {
        v["session"] = json!(text::clip(&g.session_name, 40));
    }
    crate::image_auto::loose_flags(&mut v, &loose_of(Some(g), crate::allow_store::task()), true);
    Some(v)
}

// ── 화면 명령 ─────────────────────────────────────────────────────────────────

use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

type R<T> = Result<T, String>;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn status_now() -> Status {
    status_of(snapshot().as_ref(), &delegate_job::all_jobs(&delegate_job::jobs_dir()), now_ms())
}

fn changed(app: &tauri::AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
    let _ = app.emit(delegate_job::CHANGED_EVENT, ());
    app.state::<std::sync::Arc<crate::relay::Shared>>().bump_changed();
}

#[tauri::command]
pub fn delegate_auto_status() -> Status {
    status_now()
}

/// 켜기 창의 경고 — `extra` = 개인정보 검사 끄기 · 확인 안 된 세션 · 쓰기 범위 · Codex 요청 · 제한 풀기(없으면 지금 값)
#[tauri::command]
pub fn delegate_auto_warning(all: bool, cap: Option<usize>, files: Option<bool>, span: Option<String>, unlimited: Option<bool>, rate_off: Option<bool>, extra: Option<Loose>) -> Warning {
    let cap = if unlimited.unwrap_or(false) { None } else { Some(cap.filter(|c| CAPS.contains(c)).unwrap_or(CAP_DEFAULT)) };
    let x = extra.unwrap_or(Loose { limits: crate::allow_store::task(), ..Default::default() });
    let o = Loose { forever: span.as_deref() == Some(FOREVER), rate_off: rate_off.unwrap_or(false), ..x };
    warning(all, cap, files.unwrap_or(false), &o)
}

/// 켜기 — **메인 창의 화면에서만**. 확인 문구·기간·상한·범위를 여기서 다시 검사한다
#[tauri::command]
pub fn delegate_auto_enable(app: tauri::AppHandle, window: tauri::Window, state: tauri::State<crate::AppState>, req: EnableReq) -> R<Status> {
    if window.label() != "main" {
        return Err("작업 항상 허용은 Conoti AI 메인 창에서만 켤 수 있습니다".into());
    }
    let dir = delegate_job::jobs_dir();
    let now = now_ms();
    let used = used_today(&delegate_job::all_jobs(&dir), now);
    let flags = delegate_job::flags_in(&dir);
    let g = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let lookup = |sid: &str| crate::image_job::session_info(&conn, sid);
        grant_from(&req, now, flags.claude || (req.codex_in && flags.codex), &lookup, used, next_serial())?
    };
    if let Some(l) = req.limits {
        if l != crate::allow_store::task() {
            crate::allow_store::set_limits(crate::allow_store::Feature::Task, l);
            crate::image_auto::audit_limits(&dir, &crate::allow_store::task(), "desktop", now);
        }
    }
    audit_grant(&dir, "auto_on", Some(&g), "desktop", now);
    let names = crate::image_auto::loose_names(&loose_of(Some(&g), crate::allow_store::task()), true);
    let body = format!(
        "{} · {} · {}{} — 설정 › 작업 위임에서 언제든 끌 수 있습니다",
        if g.all { "모든 세션".to_string() } else { text::clip(&g.session_name, 40) },
        if g.files { "글·파일 첨부" } else { "글만" },
        crate::image_auto::mode_text(g.until_ms, g.cap, g.rate_off),
        names.iter().map(|n| format!(" · {n}")).collect::<String>()
    );
    crate::allow_store::set_last(crate::allow_store::Feature::Task, pick_of(&g));
    crate::allow_store::set_note(None);
    install(g);
    crate::allow_store::sync();
    let _ = app.notification().builder().title("⚠ 작업 항상 허용을 켰습니다").body(body).show();
    changed(&app);
    Ok(status_now())
}

#[tauri::command]
pub fn delegate_auto_disable(app: tauri::AppHandle) -> R<Status> {
    disable_from(&app, "desktop");
    Ok(status_now())
}

/// 끄기(화면 · 트레이 메뉴) — 저장 파일에서도 뺀다
pub fn disable_from(app: &tauri::AppHandle, by: &str) {
    turn_off(&delegate_job::jobs_dir(), by, now_ms());
    crate::allow_store::sync();
    changed(app);
}

#[cfg(test)]
#[path = "delegate_auto_tests.rs"]
mod tests;
