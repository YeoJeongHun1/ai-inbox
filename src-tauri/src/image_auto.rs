//! 이미지 위임 "항상 허용"(설정 › 이미지 위임) — 사용자가 **이 PC 화면에서** 경고를 읽고 확인 문구를 직접 쳐서 켠 동안,
//! 고른 범위(세션 하나 · 모든 세션)의 **새** 이미지 요청을 허용 창 없이 허용한다. 실행·회수·전달은 `image_job` 그대로다.
//!
//! 지키는 것
//! - 켜는 길은 화면 명령 [`image_auto_enable`] 하나(메인 창에서만 · 확인 문구를 Rust 가 다시 대조 · 기간·상한·범위도 Rust 가 다시 검사).
//!   켜진 상태는 메모리에 두고, 바뀔 때마다 `allow_store` 가 데이터 폴더의 서명한 파일(600 · 옵션 값만)에 적어 **앱을 다시 켜도 이어진다**
//!   (서명 키는 OS 보안 저장소 — 서명이 틀린 파일은 복원하지 않는다). 폰 rpc·MCP 도구·세션에는 켜는 길이 없다 — 폰은 읽기(`img_requests.auto_allow`)만.
//! - 유효 기간은 1시간 · 8시간 · 오늘 하루(자정까지) — 지나면 저절로 끄고 알린다(PC 알림 + 폰 푸시 [`PUSH_END`]). 사용자가 고르면
//!   **무기한**([`FOREVER`] — [끄기]를 누를 때까지, 앱을 다시 켜도 이어진다)도 된다.
//! - 자동 허용 조건([`judge`]): 대기 요청 · 멈춤 아님 · 기간 안 · 범위(세션 ID 가 같음 — MCP 서버가 부모 등록부로 정한 값, 모델 인자 아님) ·
//!   세션 확인됨(`verified` — `unverified_in` 이면 보지 않음) · 추가 글 검사([`screen`] — `screen_off` 면 보지 않음) ·
//!   하루 실행 상한([`image_job::DAILY_CAP`] — 제한 풀기 `daily_off` 면 보지 않음) · 자동 상한(고른 수 — 닿으면 멈춤 · 무제한이면 보지 않음) ·
//!   5분 안 [`BURST_N`]회(넘으면 멈춤) · 1분 [`PER_MIN`]회(둘 다 과속 방지 — `rate_off` 면 보지 않음) · 과금 게이트(ChatGPT 구독 로그인 —
//!   제한 풀기 `api_key` 면 로그인만 본다). 하나라도 걸리면 **평소의 허용 창**으로 간다(거절이 아니다).
//!   풀 수 있는 것은 모두 사용자가 고를 때만 풀리고(기본은 예전 그대로), 고른 것마다 켜기 창·설정·띠·트레이에 경고·표시가 붙는다.
//!   확인 문구 입력 · 메인 창에서만 켜기 · 요청 글 검사(빈 글·2,000자·제어 문자·API 키·토큰 같은 비밀 꼴 거절)는 풀지 않는다.
//!   세션당 열린 요청 3개 · 전체 10개(제한 풀기 `open_off` 면 보지 않음)는 `image_job::drain` 이 판단 전에 본다.
//! - 멈춤·만료·끄기 때, 자동으로 허용됐지만 아직 시작하지 않은 요청은 허용 창으로 되돌린다([`revoke`]). 이미 도는 Codex 는 끝까지 간다(5분 제한).
//!   앱을 다시 켤 때도 그런 요청은 허용 창으로 되돌린다(복원한 항상 허용은 새 요청부터 판단한다).
//! - 자동 허용마다 PC 알림 · 감사 기록 `ev:"auto"`·`by:"auto"`(요청 글 없음 — 길이만). 켜기·끄기·멈춤·만료도 감사 기록에 남는다.
//!   폰 푸시는 자동 처리 때는 보내지 않고 멈춤([`PUSH_PAUSE`])·만료([`PUSH_END`]) 때만.

use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::image_job::{self, state, Job, SessionInfo, BY_AUTO};
use crate::{paths, text};

/// 켤 때 직접 쳐야 하는 문구 — 세션 하나 / 모든 세션(더 강한 경고)
pub const PHRASE_SESSION: &str = "항상 허용";
pub const PHRASE_ALL: &str = "모든 세션 항상 허용";
/// 유효 기간 — 1시간 · 8시간 · 오늘 하루(이 PC 의 자정까지) · 무기한([끄기]를 누를 때까지 — 앱을 다시 켜도 이어진다)
pub const SPANS: [&str; 4] = ["1h", "8h", "today", FOREVER];
/// 무기한 — 끝 시각이 없다([`Grant::until_ms`] = None)
pub const FOREVER: &str = "forever";
/// 무기한일 때 폰 목록 `auto_allow.left_s` 에 싣는 값(9999시간) — 이 칸을 모르는 옛 폰은 남은 시간을 이 값에서 센다.
/// 0 을 실으면 옛 폰이 "0분 남음"(꺼진 것처럼)으로 보이므로 더 오래 켜져 있다고 읽히는 쪽을 고른다. 새 폰은 `forever:true` 를 본다
pub const FOREVER_LEFT_S: i64 = 9_999 * 3_600;
/// 항상 허용으로 처리할 하루 상한(고르는 값) — 전체 하루 상한([`image_job::DAILY_CAP`])을 넘지 않는다
pub const CAPS: [usize; 5] = [5, 10, 15, 20, 30];
pub const CAP_DEFAULT: usize = 15;
/// 1분에 이만큼 자동 허용했으면 다음 요청은 허용 창으로
pub const PER_MIN: usize = 3;
const MIN_MS: i64 = 60_000;
/// [`BURST_MS`] 안에 이만큼 자동 허용했으면(다음 요청이 그 수를 넘기면) 항상 허용을 멈춘다
pub const BURST_N: usize = 8;
pub const BURST_MS: i64 = 5 * 60_000;
/// 화면의 "최근 자동 처리" — 이 시간 안 · 이 개수까지
pub const RECENT_MS: i64 = 24 * 60 * 60_000;
pub const RECENT_MAX: usize = 30;
/// 폰 푸시 종류(내용 없음 — 서버의 고정 문구): 멈춤 · 끝남(만료)
pub const PUSH_PAUSE: &str = "img_auto_pause";
pub const PUSH_END: &str = "img_auto_end";
/// 화면 이벤트 — 상태가 바뀌었다(켜기·끄기·멈춤·만료·자동 처리)
pub const CHANGED_EVENT: &str = "image-auto-changed";

/// 멈춘 까닭
pub mod why {
    /// 5분 안 자동 허용이 [`super::BURST_N`]회를 넘으려 함
    pub const BURST: &str = "burst";
    /// 오늘 자동 상한에 닿음
    pub const CAP: &str = "cap";
}

/// 켜 둔 항상 허용 하나 — 메모리에 두고 바뀔 때마다 `allow_store` 가 저장한다([`rec_of`])
#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    /// 켤 때마다 새 값 — 이미지 스레드가 한 바퀴 도는 사이에 화면이 끄거나 새로 켰는지 가린다
    pub serial: u64,
    pub all: bool,
    /// 세션 하나일 때 그 세션 ID(모든 세션이면 빈 글)
    pub session_id: String,
    pub session_name: String,
    pub since_ms: i64,
    /// 끝 시각 — None 이면 무기한(끄거나 앱을 끌 때까지)
    pub until_ms: Option<i64>,
    pub span: &'static str,
    /// 오늘 자동 처리 상한 — None 이면 무제한(하루 실행 상한만 남는다)
    pub cap: Option<usize>,
    /// 과속 방지(1분·5분 수) 끔
    pub rate_off: bool,
    /// 개인정보·경로·주소 꼴 검사([`screen`]) 끔
    pub screen_off: bool,
    /// 세션 확인이 안 된 요청도 자동 허용
    pub unverified_in: bool,
    /// 1분·5분 수를 세기 시작한 때(켠 때 · 복원한 때)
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

/// 상한 글 — "15회" · "무제한"
pub fn cap_label(cap: Option<usize>) -> String {
    cap.map_or_else(|| "무제한".to_string(), |c| format!("{c}회"))
}

// ── 켜기 ──────────────────────────────────────────────────────────────────────

/// 화면이 보내는 켜기 요청 — 기간은 이름(`1h`·`8h`·`today`·`forever`)만 받고 끝 시각은 Rust 가 정한다
#[derive(Deserialize, Clone, Debug, Default)]
pub struct EnableReq {
    pub all: bool,
    #[serde(default)]
    pub session_id: Option<String>,
    pub span: String,
    pub cap: usize,
    /// 자동 처리 상한 없음(무제한) — 참이면 `cap` 은 보지 않는다. 칸이 없으면 거짓(예전 화면 그대로)
    #[serde(default)]
    pub unlimited: bool,
    /// 과속 방지(1분·5분 수) 끄기 — 칸이 없으면 거짓
    #[serde(default)]
    pub rate_off: bool,
    /// 개인정보·경로·주소 꼴 검사 끄기 — 칸이 없으면 거짓
    #[serde(default)]
    pub screen_off: bool,
    /// 세션 확인이 안 된 요청도 — 칸이 없으면 거짓
    #[serde(default)]
    pub unverified_in: bool,
    /// 켜면서 함께 바꿀 제한 풀기(하루 실행 상한·열린 요청 상한·API 키 과금) — 없으면 지금 값 그대로
    #[serde(default)]
    pub limits: Option<crate::allow_store::Limits>,
    /// 사용자가 친 확인 문구
    pub typed: String,
}

/// 확인 문구
pub fn phrase(all: bool) -> &'static str {
    if all {
        PHRASE_ALL
    } else {
        PHRASE_SESSION
    }
}

/// 친 글이 확인 문구와 같은가 — 앞뒤 공백만 무시한다(대소문자·띄어쓰기·다른 문구 불가)
pub fn phrase_ok(all: bool, typed: &str) -> bool {
    typed.trim() == phrase(all)
}

/// 기간의 끝 시각 — `today` 는 이 PC 시간대의 다음 자정 · `forever` 는 끝 시각 없음(None)
pub fn until_of(span: &str, now: i64) -> Option<(&'static str, Option<i64>)> {
    use chrono::TimeZone;
    match span {
        "1h" => Some(("1h", Some(now + 60 * MIN_MS))),
        "8h" => Some(("8h", Some(now + 8 * 60 * MIN_MS))),
        "today" => {
            let local = chrono::DateTime::from_timestamp_millis(now)?.with_timezone(&chrono::Local);
            let midnight = local.date_naive().succ_opt()?.and_hms_opt(0, 0, 0)?;
            let end = chrono::Local.from_local_datetime(&midnight);
            let end = end.earliest().or_else(|| end.latest())?.timestamp_millis();
            (end > now).then_some(("today", Some(end)))
        }
        FOREVER => Some((FOREVER, None)),
        _ => None,
    }
}

/// 켜기 검사 — 확인 문구 · 이미지 위임 켜짐 · 기간 · 상한(오늘 이미 쓴 수 미만 · 무제한이면 보지 않음) · 범위(Claude Code 세션 하나 또는 모두). 통과하면 새 항상 허용
pub fn grant_from(r: &EnableReq, now: i64, feature_on: bool, lookup: &dyn Fn(&str) -> Option<SessionInfo>, used_today: usize, serial: u64) -> Result<Grant, String> {
    if !phrase_ok(r.all, &r.typed) {
        return Err(format!("확인 문구가 맞지 않습니다 — 「{}」를 그대로 입력하세요", phrase(r.all)));
    }
    if !feature_on {
        return Err("이미지 위임이 꺼져 있습니다 — 먼저 이미지 위임을 켜세요".into());
    }
    let (span, until_ms) = until_of(&r.span, now).ok_or("유효 기간은 1시간 · 8시간 · 오늘 하루 · 무기한 중 하나입니다")?;
    let cap = if r.unlimited {
        None
    } else {
        if !CAPS.contains(&r.cap) {
            return Err("자동 처리 하루 상한은 5 · 10 · 15 · 20 · 30 · 무제한 중 하나입니다".into());
        }
        if used_today >= r.cap {
            return Err(format!("오늘 이미 항상 허용으로 {used_today}건을 처리해 상한 {}건에 닿았습니다 — 더 큰 상한을 고르거나 허용 창으로 처리하세요", r.cap));
        }
        Some(r.cap)
    };
    let (session_id, session_name) = if r.all {
        (String::new(), "모든 세션".to_string())
    } else {
        let sid = r.session_id.as_deref().map(str::trim).filter(|s| crate::channel::valid_session_id(s)).ok_or("항상 허용할 세션을 고르세요")?;
        let info = lookup(sid).ok_or("그 세션을 찾을 수 없습니다")?;
        if info.codex {
            return Err("Codex 세션은 고를 수 없습니다(Claude Code 세션만 이미지를 부탁합니다)".into());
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
        screen_off: r.screen_off,
        unverified_in: r.unverified_in,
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
        ..Default::default()
    }
}

/// 저장할 값 — 세션 이름·요청 글 없음
pub fn rec_of(g: &Grant) -> crate::allow_store::Rec {
    crate::allow_store::Rec {
        pick: pick_of(g),
        since_ms: g.since_ms,
        until_ms: g.until_ms,
        paused: g.paused.map(|p| p.why.to_string()),
        paused_ms: g.paused.map_or(0, |p| p.at_ms),
    }
}

/// 저장한 값 → 항상 허용(복원). 기능이 꺼져 있으면 `off` · 기간이 지났으면 `expired` · 값이 틀리면 `form`.
/// 기간은 저장한 끝 시각 그대로(무기한이면 None) · 과속 방지 수는 복원한 때부터 센다 · 세션 이름은 DB 에서 다시 찾는다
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
        screen_off: p.screen_off,
        unverified_in: p.unverified_in,
        count_from_ms: now,
        paused,
    })
}

// ── 판단 ──────────────────────────────────────────────────────────────────────

/// 대기 요청 하나에 대한 판단
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 허용 창 없이 허용
    Auto,
    /// 허용 창으로(까닭 코드)
    Manual(&'static str),
    /// 항상 허용을 멈추고 이 요청은 허용 창으로(까닭 코드 — [`why`])
    Pause(&'static str),
}

pub fn is_auto(j: &Job) -> bool {
    j.decided_by.as_deref() == Some(BY_AUTO)
}

/// 항상 허용으로 허용한 수 — `from` 뒤
fn auto_since(jobs: &[Job], from: i64) -> usize {
    jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| d >= from)).count()
}

/// 오늘(로컬) 항상 허용으로 허용한 수 — 켰다 끄기를 되풀이해도 줄지 않는다(상태 파일에서 센다)
pub fn used_today(jobs: &[Job], now: i64) -> usize {
    let today = image_job::local_day(now);
    jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| image_job::local_day(d) == today)).count()
}

/// 자동 허용 전 추가 글 검사 — 흔한 개인정보·경로·주소 꼴이 있으면 사람이 보게 한다(허용 창으로). 비밀 꼴은 `image_job::check_prompt` 가 이미 거절했다.
/// 최선 노력이다(형식 밖의 개인정보는 못 잡는다 — 켤 때 경고에 적는다)
pub fn screen(prompt: &str) -> Option<&'static str> {
    static RES: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            ("email", r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}"),
            ("phone", r"(?:\b01[016789][\-.\s]?\d{3,4}[\-.\s]?\d{4}\b|\+\d{1,3}[\s\-]?\(?\d{1,4}\)?[\s\-]?\d{3,4}[\s\-]?\d{4}\b|\b0\d{1,2}[\-.\s]\d{3,4}[\-.\s]\d{4}\b)"),
            ("rrn", r"\b\d{6}[\-\s]?[1-8]\d{6}\b"),
            ("card", r"\b\d(?:[ \-]?\d){12,18}\b"),
            ("path", r"(?i)(?:/Users/|/home/|/root/|/private/|/var/folders/|~/|[a-z]:\\|\\\\[a-z0-9])"),
            ("url", r"(?i)\b(?:https?|ftp|file)://"),
            ("blob", r"[A-Za-z0-9+/=_\-]{40,}"),
        ]
        .into_iter()
        .filter_map(|(k, p)| Regex::new(p).ok().map(|r| (k, r)))
        .collect()
    });
    res.iter().find(|(_, r)| r.is_match(prompt)).map(|(k, _)| *k)
}

/// 대기 요청 하나를 항상 허용으로 넘길지 — 순서: 상태 → 멈춤 → 기간(무기한이면 통과) → 범위 → 세션 확인(`unverified_in` 이면 통과) →
/// 글 검사(`screen_off` 면 통과) → 하루 실행 상한(제한 풀기 `daily_off` 면 통과) → 자동 상한(멈춤 · 무제한이면 통과) →
/// 5분 안 수(멈춤) → 1분 안 수(둘 다 과속 방지 — 끄면 통과) → 과금 게이트(제한 풀기 `api_key` 면 게이트가 로그인만 본다).
/// 멈춤은 `g.paused` 에 적는다(같은 바퀴의 다음 요청부터 허용 창). `jobs` = 지금까지의 상태 파일 전부
pub fn judge(g: &mut Grant, j: &Job, jobs: &[Job], now: i64, gate: &mut dyn FnMut() -> Result<(), String>) -> Verdict {
    if j.state != state::PENDING {
        return Verdict::Manual("state");
    }
    if g.paused.is_some() {
        return Verdict::Manual("paused");
    }
    if g.expired(now) {
        return Verdict::Manual("expired");
    }
    if !g.all && j.session_id != g.session_id {
        return Verdict::Manual("scope");
    }
    if !j.verified && !g.unverified_in {
        return Verdict::Manual("unverified");
    }
    if !g.screen_off && screen(&j.prompt).is_some() {
        return Verdict::Manual("screen");
    }
    if image_job::daily_full(jobs, now) {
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
    if gate().is_err() {
        return Verdict::Manual("billing");
    }
    Verdict::Auto
}

/// 허용 창에 보일 까닭(항상 허용이 켜져 있는데 허용 창으로 온 요청)
pub fn note(code: &str, g: &Grant) -> String {
    match code {
        "paused" => "항상 허용이 멈춰 있어 직접 확인합니다".into(),
        "expired" => "항상 허용 기간이 끝나 직접 확인합니다".into(),
        "scope" => format!("항상 허용 대상({})이 아닌 세션이라 직접 확인합니다", text::clip(&g.session_name, 40)),
        "unverified" => "세션을 프로세스로 확인하지 못해 항상 허용에서 뺐습니다".into(),
        "screen" => "요청 글에 개인정보·경로·주소처럼 보이는 글이 있어 직접 확인합니다".into(),
        "daily" => format!("오늘 실행 상한({}회)에 닿았습니다", image_job::DAILY_CAP),
        why::CAP => format!("항상 허용의 오늘 상한({})에 닿아 항상 허용을 멈췄습니다 — 직접 확인합니다", cap_label(g.cap)),
        why::BURST => format!("5분 안 자동 처리가 {BURST_N}회를 넘으려 해 항상 허용을 멈췄습니다 — 직접 확인합니다"),
        "rate" => format!("1분 안 자동 처리 {PER_MIN}회에 닿아 이 요청은 직접 확인합니다"),
        "billing" => "과금 경로(ChatGPT 구독 로그인)를 확인하지 못해 직접 확인합니다".into(),
        _ => "직접 확인합니다".into(),
    }
}

pub const NOTE_REVOKED: &str = "항상 허용이 꺼지거나 멈춰, 시작 전이던 이 요청을 허용 창으로 돌렸습니다";

/// 자동으로 허용됐지만 아직 시작하지 않은 요청을 허용 창으로 되돌린다(새 30분). 되돌린 것
pub fn revoke(dir: &Path, now: i64) -> Vec<Job> {
    let mut out = Vec::new();
    for j in image_job::all_jobs(dir).into_iter().filter(|j| j.state == state::APPROVED && is_auto(j)) {
        let mut moved = false;
        if let Some(n) = image_job::update(dir, &j.id, |x| {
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
                image_job::audit(dir, &n, "auto_revoked", now);
                out.push(n);
            }
        }
    }
    out
}

/// 이미지 스레드 한 바퀴의 항상 허용 몫
#[derive(Debug, Default)]
pub struct Step {
    /// 새로 만든 상태 파일(`image_job::drain` 과 같다 — 자동 허용한 것은 `approved`)
    pub new: Vec<Job>,
    /// 그중 항상 허용으로 허용한 것
    pub auto: Vec<Job>,
    /// 이번 바퀴에 멈췄다(까닭)
    pub paused: Option<&'static str>,
    /// 이번 바퀴에 기간이 끝나 껐다
    pub ended: bool,
    /// 허용 창으로 되돌린 것
    pub revoked: Vec<Job>,
}

/// 기간 확인 → 요청 거두기(+판단) → (항상 허용이 없거나 멈췄으면) 되돌리기. `g` 는 이 바퀴의 사본 — 부르는 쪽이 [`commit`] 으로 적는다
pub fn step(dir: &Path, g: &mut Option<Grant>, now: i64, lookup: &dyn Fn(&str) -> Option<SessionInfo>, gate: &mut dyn FnMut() -> Result<(), String>) -> Step {
    let mut out = Step::default();
    if g.as_ref().is_some_and(|x| x.expired(now)) {
        *g = None;
        out.ended = true;
    }
    let was_paused = g.as_ref().is_some_and(|x| x.paused.is_some());
    out.new = image_job::drain_with(dir, now, lookup, &mut |j, jobs| match g.as_mut() {
        None => image_job::Auto::No,
        Some(gr) => match judge(gr, j, jobs, now, gate) {
            Verdict::Auto => image_job::Auto::Approve,
            Verdict::Manual(code) | Verdict::Pause(code) => image_job::Auto::Note(note(code, gr)),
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
    /// 시험은 스레드마다 따로(같이 도는 다른 시험의 폰 목록에 끼지 않게)
    static GRANT_T: std::cell::RefCell<Option<Grant>> = const { std::cell::RefCell::new(None) };
}
static SERIAL: AtomicU64 = AtomicU64::new(0);
/// 트레이가 잠금·디스크 없이 읽는 값 — `allow_store::bits`(상태 · 무기한 · 상한 없음 · 과속 방지 꺼짐 · 모두 제한 없음)
static TRAY: AtomicU8 = AtomicU8::new(0);

fn with<R>(f: impl FnOnce(&mut Option<Grant>) -> R) -> R {
    #[cfg(not(test))]
    {
        let mut g = GRANT.lock().unwrap_or_else(|p| p.into_inner());
        let r = f(&mut g);
        TRAY.store(mark_of(g.as_ref(), &crate::allow_store::image()), Ordering::SeqCst);
        r
    }
    #[cfg(test)]
    {
        GRANT_T.with(|c| f(&mut c.borrow_mut()))
    }
}

/// 이 항상 허용이 풀 수 있는 것을 모두 풀었나(프리셋 "모두 제한 없음")
pub fn all_loose(g: &Grant, l: &crate::allow_store::Limits) -> bool {
    g.until_ms.is_none() && g.cap.is_none() && g.rate_off && g.screen_off && g.unverified_in && l.daily_off && l.open_off && l.api_key
}

/// 트레이 비트(`allow_store::bits`)
pub fn mark_of(g: Option<&Grant>, l: &crate::allow_store::Limits) -> u8 {
    match g {
        None => 0,
        Some(x) => crate::allow_store::mark(true, x.paused.is_some(), x.until_ms.is_none(), x.cap.is_none(), x.rate_off, all_loose(x, l)),
    }
}

/// 트레이 표시 비트 — 하위 2비트: 0 꺼짐 · 1 켜짐 · 2 멈춤
pub fn tray_mark() -> u8 {
    TRAY.load(Ordering::SeqCst)
}

/// 제한 풀기가 바뀐 뒤 트레이 비트를 다시 셈한다
pub fn refresh_mark() {
    with(|_| ());
}

/// 앱 시작 때 저장 파일에서 복원한 항상 허용을 넣는다(`allow_store::restore`) — 그사이 화면에서 새로 켰으면 덮지 않는다. 넣었나
pub fn install_restored(g: Grant) -> bool {
    with(|x| {
        if x.is_some() {
            return false;
        }
        *x = Some(g);
        true
    })
}

/// "모두 제한 없음" — 켜져 있는 항상 허용의 옵션을 모두 푼다(범위는 그대로 · 멈춤 풀림). 새 일련번호라 그 바퀴의 이미지 스레드 결과는 버려진다
pub fn loosen_all(dir: &Path, now: i64) -> bool {
    let g = with(|x| {
        let g = x.as_mut()?;
        g.serial = next_serial();
        g.until_ms = None;
        g.span = FOREVER;
        g.cap = None;
        g.rate_off = true;
        g.screen_off = true;
        g.unverified_in = true;
        g.paused = None;
        g.count_from_ms = now;
        Some(g.clone())
    });
    if let Some(g) = &g {
        audit_grant(dir, "auto_loosen", Some(g), "preset", now);
    }
    g.is_some()
}

pub fn next_serial() -> u64 {
    SERIAL.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn snapshot() -> Option<Grant> {
    with(|g| g.clone())
}

/// 지금 자동 허용 중인가(켜짐 · 멈춤 아님) — 기간은 이미지 스레드가 1초마다 본다
pub fn active() -> bool {
    with(|g| g.as_ref().is_some_and(|x| x.paused.is_none()))
}

fn install(g: Grant) {
    with(|x| *x = Some(g));
}

/// 끈다 — 켜져 있었으면 그 값
fn take() -> Option<Grant> {
    with(Option::take)
}

/// 이미지 스레드: 한 바퀴의 결과를 적는다 — 그사이 화면이 끄거나 새로 켰으면(일련번호가 다르면) 버리고 false
pub fn commit(before: &Option<Grant>, after: Option<Grant>) -> bool {
    with(|x| {
        let same = x.as_ref().map(|g| g.serial) == before.as_ref().map(|g| g.serial);
        if same {
            *x = after;
        }
        same
    })
}

/// 끈다(화면·트레이·이미지 위임 끄기) — 자동으로 허용됐지만 시작하지 않은 요청을 허용 창으로 되돌린다. 켜져 있었나
pub fn turn_off(dir: &Path, by: &str, now: i64) -> bool {
    let was = take();
    if let Some(g) = &was {
        audit_grant(dir, "auto_off", Some(g), by, now);
    }
    revoke(dir, now);
    was.is_some()
}

/// 감사 기록 한 줄(켜기·끄기·멈춤·만료) — 범위·기간·상한·과속 방지·세션 앞 6자만(모드 값 — 요청 글·경로 없음).
/// 무기한이면 `until` 이 null · `span` 이 `forever`, 무제한이면 `cap` 이 null, 과속 방지를 껐으면 `rate_off` 가 참
pub fn audit_grant(dir: &Path, ev: &str, g: Option<&Grant>, why: &str, now: i64) {
    use std::io::Write;
    paths::ensure_private_dir(dir);
    let line = json!({
        "at": now, "ev": ev, "why": why,
        "scope": g.map(|g| if g.all { "all" } else { "session" }),
        "sid": g.map(|g| g.session_id.chars().take(6).collect::<String>()),
        "until": g.map(|g| g.until_ms), "cap": g.map(|g| g.cap),
        "span": g.map(|g| g.span), "rate_off": g.map(|g| g.rate_off),
        "screen_off": g.map(|g| g.screen_off), "unverified_in": g.map(|g| g.unverified_in),
    });
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    if let Ok(mut f) = o.open(dir.join("audit.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

// ── 알림 문구 ─────────────────────────────────────────────────────────────────

pub const ENDED_TITLE: &str = "🖼 이미지 항상 허용이 끝났습니다";
pub const ENDED_BODY: &str = "유효 기간이 지나 꺼졌습니다 — 새 이미지 요청은 다시 허용 창으로 갑니다";
pub const PAUSED_TITLE: &str = "⏸ 이미지 항상 허용을 멈췄습니다";

pub fn pause_body(why_code: &str, g: Option<&Grant>) -> String {
    match why_code {
        why::CAP => format!("오늘 자동 처리 상한({}회)에 닿았습니다 — 새 요청은 허용 창으로 갑니다. Conoti AI 에서 끄거나 다시 켤 수 있습니다", g.and_then(|g| g.cap).unwrap_or(CAP_DEFAULT)),
        _ => format!("5분 안 자동 처리가 {BURST_N}회를 넘으려 했습니다 — 새 요청은 허용 창으로 갑니다. 세션이 무엇을 만드는지 확인하세요"),
    }
}

pub fn revoked_title(n: usize) -> String {
    format!("🖼 시작 전이던 이미지 요청 {n}건을 허용 창으로 돌렸습니다")
}

/// 켜기 알림·화면의 모드 한 줄 — "오늘 18:30까지 · 오늘 자동 15회 상한" · "무기한([끄기]를 누를 때까지) · 자동 상한 없음 · 과속 방지 꺼짐"
pub fn mode_text(until_ms: Option<i64>, cap: Option<usize>, rate_off: bool) -> String {
    let period = until_ms.map_or_else(|| "무기한([끄기]를 누를 때까지)".to_string(), |u| format!("{}까지", local_time(u)));
    let cap = cap.map_or_else(|| "자동 상한 없음".to_string(), |c| format!("오늘 자동 {c}회 상한"));
    format!("{period} · {cap}{}", if rate_off { " · 과속 방지 꺼짐" } else { "" })
}

/// 사용자가 푼 것 — 켜기 창의 경고 · 설정 · 알림 · 폰 칸이 같은 값을 쓴다. 고르지 않은 것은 거짓(기본 = 예전 그대로)
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Loose {
    /// 기간 무기한
    #[serde(default)]
    pub forever: bool,
    /// 자동 처리 상한 없음
    #[serde(default)]
    pub unlimited: bool,
    /// 과속 방지 끔
    #[serde(default)]
    pub rate_off: bool,
    /// 개인정보·경로·주소 꼴 검사 끔
    #[serde(default)]
    pub screen_off: bool,
    /// 세션 확인 안 된 요청 포함
    #[serde(default)]
    pub unverified_in: bool,
    /// (작업) 쓰기 범위 포함
    #[serde(default)]
    pub write_in: bool,
    /// (작업) Codex 가 낸 요청 포함
    #[serde(default)]
    pub codex_in: bool,
    /// 기능의 제한 풀기(하루 실행 상한 · 열린 요청 상한 · API 키 과금 · 위임 깊이)
    #[serde(default)]
    pub limits: crate::allow_store::Limits,
}

impl Loose {
    /// 이 항상 허용 + 지금 제한 풀기
    pub fn of(g: Option<&Grant>, limits: crate::allow_store::Limits) -> Loose {
        Loose {
            forever: g.is_some_and(|g| g.until_ms.is_none()),
            unlimited: g.is_some_and(|g| g.cap.is_none()),
            rate_off: g.is_some_and(|g| g.rate_off),
            screen_off: g.is_some_and(|g| g.screen_off),
            unverified_in: g.is_some_and(|g| g.unverified_in),
            limits,
            ..Default::default()
        }
    }
}

/// 기능마다 다른 글 — 이름 · 하루 실행 상한 · 열린 요청 상한(세션당, 전체) · 글이 가는 외부 서비스 · 과금 게이트를 보는 CLI · 작업 위임인가
pub struct Ctx {
    pub what: &'static str,
    pub daily: usize,
    pub open: (usize, usize),
    pub to: &'static str,
    pub cli: &'static str,
    pub task: bool,
}

pub const CTX: Ctx = Ctx { what: "이미지", daily: image_job::DAILY_CAP, open: (image_job::OPEN_PER_SESSION, image_job::OPEN_TOTAL), to: "ChatGPT(Codex)", cli: "Codex", task: false };

/// 개인정보 검사를 끌 때 보일 한 줄(경로가 다름을 적는다)
pub fn screen_off_line(to: &str) -> String {
    format!(
        "개인정보 검사 끄기: 비밀번호·카드번호·이메일·전화번호·경로 같은 글이 든 요청도 확인 없이 {to}로 나갈 수 있습니다 — 폰↔PC 사이의 암호화와는 다른 경로입니다(요청 글은 그 회사 서버로 전송됩니다). API 키·토큰 꼴 글은 그대로 거절합니다."
    )
}

/// 제한을 푼 경고 — 고른 것마다 한 줄(고르지 않았으면 비어 있다)
pub fn loose_lines(c: &Ctx, o: &Loose) -> Vec<String> {
    let mut v = Vec::new();
    if o.forever || o.unlimited {
        let mut keep: Vec<String> = Vec::new();
        if !o.screen_off {
            keep.push("개인정보·경로 꼴 검사".into());
        }
        if !o.unverified_in {
            keep.push("세션 확인".into());
        }
        if !o.limits.daily_off {
            keep.push(format!("하루 실행 상한 {}회", c.daily));
        }
        let tail = if keep.is_empty() { "다른 통제도 모두 풀었습니다".to_string() } else { format!("{}는 그대로입니다", keep.join(", ")) };
        v.push(format!("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다(앱을 다시 켜도 이어집니다 — {tail})."));
    }
    if o.forever {
        v.push("무기한: 시간이 지나도 저절로 꺼지지 않고, 앱을 다시 켜도 켜진 채로 이어집니다 — [끄기]를 누를 때까지.".into());
    }
    if o.unlimited {
        v.push(if o.limits.daily_off {
            "무제한: 자동 처리 횟수 상한에 닿아 멈추는 일이 없습니다.".to_string()
        } else {
            format!("무제한: 자동 처리 횟수 상한에 닿아 멈추는 일이 없습니다 — {} 하루 실행 상한 {}회까지 확인 없이 실행됩니다.", c.what, c.daily)
        });
    }
    if o.rate_off {
        v.push("과속 방지 끄기: 짧은 시간에 요청이 몰려도 멈추지 않습니다. 루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다.".into());
    }
    if o.screen_off {
        v.push(screen_off_line(c.to));
    }
    if o.unverified_in {
        v.push("확인 안 된 세션 포함: 프로세스로 확인하지 못한 세션의 요청도 자동 허용합니다 — 다른 세션의 ID 를 댄 요청일 수도 있습니다.".into());
    }
    if o.write_in {
        v.push("쓰기 범위 포함: 결과를 파일로 받는 요청도 자동 허용합니다 — 앱이 결과 폴더에 파일을 만듭니다(프로젝트 파일은 바뀌지 않습니다).".into());
    }
    if o.codex_in {
        v.push("Codex 요청 포함: Codex 세션이 Claude 에 맡기는 요청도 자동 허용합니다('모든 세션'일 때 — Codex 는 요청한 대화를 알려 주지 않아 늘 '확인 안 됨'입니다).".into());
    }
    v.extend(limit_lines(c, &o.limits));
    v
}

/// 기능의 제한 풀기 경고(허용 창으로 처리할 때도 적용된다) — 푼 것마다 한 줄
pub fn limit_lines(c: &Ctx, l: &crate::allow_store::Limits) -> Vec<String> {
    let mut v = Vec::new();
    if l.daily_off {
        v.push(format!("하루 실행 상한 없음: 하루 {}회를 넘어도 실행합니다 — 실행한 만큼 구독 사용량(또는 API 요금)이 나갑니다.", c.daily));
    }
    if l.open_off {
        v.push(format!("열린 요청 상한 없음: 세션당 {}개 · 전체 {}개를 넘는 요청도 받습니다 — 요청이 한꺼번에 쌓일 수 있습니다.", c.open.0, c.open.1));
    }
    if l.api_key {
        v.push(format!(
            "API 키 과금 허용: {} 가 API 키(또는 다른 공급자)로 로그인돼 있어도 실행합니다 — 요청마다 그 계정에 API 요금이 청구될 수 있고, 이 앱은 금액을 알 수 없습니다. 앱은 키 값을 읽거나 기록하지 않습니다(실행 환경의 키 변수를 지우지 않을 뿐입니다).",
            c.cli
        ));
    }
    if c.task && l.depth != 1 {
        let claude = "그때 위임받은 Claude 는 안전 모드 대신 이 앱의 위임 도구만 연결한 설정(사용자 설정·훅·스킬·CLAUDE.md 끔 · 도구 없음)으로 실행됩니다.";
        v.push(if l.depth == 0 {
            format!("위임 깊이 무제한: 두 AI 가 서로 끝없이 위임하는 루프를 막는 장치가 없습니다. {claude}")
        } else {
            format!("위임 깊이 {}단계: 위임받은 AI 가 다시 맡길 수 있습니다(최대 {}단계). {claude}", l.depth, l.depth)
        });
    }
    v
}

/// 알림·띠에 붙일 짧은 이름들 — "개인정보 검사 꺼짐" · "하루 상한 없음" …
pub fn loose_names(o: &Loose, task: bool) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for (on, name) in [
        (o.screen_off, "개인정보 검사 꺼짐"),
        (o.unverified_in, "확인 안 된 세션 포함"),
        (o.write_in, "쓰기 범위 포함"),
        (o.codex_in, "Codex 요청 포함"),
        (o.limits.daily_off, "하루 상한 없음"),
        (o.limits.open_off, "열린 요청 상한 없음"),
        (o.limits.api_key, "API 키 과금 허용"),
    ] {
        if on {
            v.push(name.into());
        }
    }
    if task && o.limits.depth != 1 {
        v.push(format!("위임 깊이 {}", crate::allow_store::Limits::depth_label(o.limits.depth)));
    }
    v
}

/// 자동 허용 알림(제목, 본문) — 요청 글은 싣지 않는다
pub fn auto_text(j: &Job, used: usize, g: Option<&Grant>) -> (String, String) {
    let cap = g.map(|g| g.cap.map_or_else(|| "무제한".to_string(), |c| c.to_string())).unwrap_or_else(|| "-".into());
    (
        format!("🖼 항상 허용으로 이미지 요청을 처리합니다 — {}", text::clip(&j.session_name, 40)),
        format!("오늘 자동 {used}/{cap} · 끄려면 메뉴 막대의 Conoti AI → 항상 허용 끄기"),
    )
}

// ── 화면 ──────────────────────────────────────────────────────────────────────

/// 켜기 창의 경고 — 화면이 이 글을 그대로 보인다(문구의 정본)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Warning {
    /// 모든 세션일 때만 — 맨 위의 더 강한 경고
    pub strong: Option<String>,
    /// 사용자가 제한을 푼 것(무기한 · 무제한 · 과속 방지 · 검사 · 상한 · API 키 과금 …)마다 한 줄 — 고르지 않았으면 비어 있다(화면이 눈에 띄게 보인다)
    pub loose: Vec<String>,
    pub lines: Vec<String>,
    pub limits: String,
    pub phrase: &'static str,
}

/// `cap` = 오늘 자동 상한(None = 무제한 — `o.unlimited` 와 같다)
pub fn warning(all: bool, cap: Option<usize>, o: &Loose) -> Warning {
    let o = Loose { unlimited: cap.is_none(), ..*o };
    let who = if all { "모든 Claude Code 세션" } else { "고른 세션" };
    let period = if o.forever {
        "무기한 — [끄기]를 누를 때까지 켜져 있고, 앱을 다시 켜도 이어집니다."
    } else {
        "유효 기간이 지나면 저절로 꺼지고 알립니다(앱을 다시 켜도 남은 기간만큼 이어집니다)."
    };
    let count = match (cap, o.limits.daily_off) {
        (Some(c), _) => format!("자동 처리는 오늘 {c}회"),
        (None, false) => format!("자동 처리 횟수 상한은 없고(하루 실행 {}회까지)", image_job::DAILY_CAP),
        (None, true) => "자동 처리 횟수 상한도 하루 실행 상한도 없고".to_string(),
    };
    let rate = if o.rate_off {
        "과속 방지(1분·5분 안 수)는 꺼집니다.".to_string()
    } else {
        format!("1분에 {PER_MIN}회까지이고, 5분 안에 {BURST_N}회를 넘으려 하면 멈춥니다.")
    };
    let mut manual: Vec<&str> = Vec::new();
    if !o.unverified_in {
        manual.push("세션 확인이 안 된 요청");
    }
    if !o.screen_off {
        manual.push("개인정보·경로·주소처럼 보이는 글이 든 요청");
    }
    let manual = if manual.is_empty() { String::new() } else { format!("{}은 허용 창으로 갑니다. ", manual.join("과 ")) };
    let usage = if o.limits.api_key { "ChatGPT 구독 사용량(API 키로 로그인돼 있으면 API 요금)을 씁니다" } else { "ChatGPT 구독 사용량을 씁니다" };
    Warning {
        loose: loose_lines(&CTX, &o),
        strong: all.then(|| {
            "모든 세션: 지금 열린 세션과 앞으로 여는 세션 — 다른 프로젝트·백그라운드 작업·하위 작업 세션까지 — 의 이미지 요청이 모두 확인 없이 실행됩니다. \
             세션 하나만 필요하면 '이 세션만'을 고르세요."
                .to_string()
        }),
        lines: vec![
            format!("켜 두는 동안 {who}이 만드는 이미지 요청은 모두 허용 창 없이 바로 Codex 로 실행됩니다 — {usage}."),
            "요청 한 건마다 구독 사용량이 줄어듭니다. 구독 한도를 넘으면 OpenAI 계정 설정에 따라 추가 요금이 청구될 수 있으며, 이 앱은 청구 여부를 알 수 없습니다.".into(),
            "세션이 웹 페이지·파일에서 읽은 지시에 속아 엉뚱한 이미지를 계속 만들 수 있습니다. 실행 전에 요청 글을 사람이 보지 않습니다.".into(),
            if o.screen_off {
                "비밀 값·개인정보가 요청 글에 섞여도 걸러지지 않습니다 — 개인정보 검사를 껐고, 앱은 API 키·토큰 꼴만 거절합니다. 요청 글은 OpenAI 로 전송됩니다.".into()
            } else {
                "비밀 값·개인정보가 요청 글에 섞여도 걸러지지 않을 수 있습니다 — 앱은 흔한 형식(API 키·토큰·이메일·전화번호·경로 등)만 검사하고, 요청 글은 OpenAI 로 전송됩니다.".into()
            },
            "만든 이미지는 이 PC 의 앱 데이터 폴더(attachments/images)에 쌓이고 저절로 지워지지 않습니다.".into(),
        ],
        limits: format!(
            "{period} {count} · {rate} {manual}\
             켜 둔 상태는 데이터 폴더에 서명해 저장되고, 메인 창 위의 띠와 메뉴 막대의 Conoti AI 에서 언제든 끌 수 있습니다."
        ),
        phrase: phrase(all),
    }
}

/// 최근 자동 처리 한 건(화면 요약)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AutoItem {
    pub id: String,
    pub session_name: String,
    pub state: String,
    pub decided_ms: i64,
    pub finished_ms: Option<i64>,
    /// 요청 글 첫 줄 80자
    pub prompt: String,
    pub files: Vec<String>,
    pub error: Option<String>,
}

/// 화면의 항상 허용 상태
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Status {
    pub on: bool,
    pub paused: Option<&'static str>,
    pub pause_text: Option<String>,
    pub all: bool,
    pub session_id: String,
    pub session_name: String,
    pub since_ms: i64,
    /// 끝 시각 — 켜져 있고 무기한이면 null(꺼져 있으면 0)
    pub until_ms: Option<i64>,
    pub span: &'static str,
    /// 오늘 자동 상한 — 켜져 있고 무제한이면 null(꺼져 있으면 기본값)
    pub cap: Option<usize>,
    /// 과속 방지(1분·5분 수)를 껐나
    pub rate_off: bool,
    /// 개인정보 검사를 껐나
    pub screen_off: bool,
    /// 확인 안 된 세션 포함
    pub unverified_in: bool,
    /// 기능의 제한 풀기(늘 — 꺼져 있어도)
    pub limits: crate::allow_store::Limits,
    /// 지금 푼 것의 경고 줄(설정에 늘 보인다 — 항상 허용 옵션은 켜져 있을 때만)
    pub loose: Vec<String>,
    /// 마지막으로 고른 값(켜기 창에 미리 채움)
    pub last: Option<crate::allow_store::Pick>,
    /// 저장 상태(서명한 파일 · 안내)
    pub persist: crate::allow_store::PersistView,
    pub used_today: usize,
    pub daily_cap: usize,
    pub open_per_session: usize,
    pub open_total: usize,
    pub per_min: usize,
    pub burst_n: usize,
    pub burst_min: i64,
    pub spans: [&'static str; 4],
    pub caps: [usize; 5],
    pub cap_default: usize,
    pub recent: Vec<AutoItem>,
}

pub fn status_of(g: Option<&Grant>, jobs: &[Job], now: i64) -> Status {
    let mut recent: Vec<&Job> = jobs.iter().filter(|j| is_auto(j) && j.decided_ms.is_some_and(|d| now - d <= RECENT_MS)).collect();
    recent.sort_by(|a, b| b.decided_ms.cmp(&a.decided_ms).then_with(|| b.id.cmp(&a.id)));
    let limits = crate::allow_store::image();
    Status {
        on: g.is_some(),
        paused: g.and_then(|g| g.paused).map(|p| p.why),
        pause_text: g.and_then(|x| x.paused.map(|p| pause_body(p.why, Some(x)))),
        all: g.is_some_and(|g| g.all),
        session_id: g.map(|g| g.session_id.clone()).unwrap_or_default(),
        session_name: g.map(|g| g.session_name.clone()).unwrap_or_default(),
        since_ms: g.map_or(0, |g| g.since_ms),
        until_ms: g.map_or(Some(0), |g| g.until_ms),
        span: g.map_or("", |g| g.span),
        cap: g.map_or(Some(CAP_DEFAULT), |g| g.cap),
        rate_off: g.is_some_and(|g| g.rate_off),
        screen_off: g.is_some_and(|g| g.screen_off),
        unverified_in: g.is_some_and(|g| g.unverified_in),
        limits,
        loose: loose_lines(&CTX, &Loose::of(g, limits)),
        last: crate::allow_store::last(crate::allow_store::Feature::Image),
        persist: crate::allow_store::persist_view(),
        used_today: used_today(jobs, now),
        daily_cap: image_job::DAILY_CAP,
        open_per_session: image_job::OPEN_PER_SESSION,
        open_total: image_job::OPEN_TOTAL,
        per_min: PER_MIN,
        burst_n: BURST_N,
        burst_min: BURST_MS / MIN_MS,
        spans: SPANS,
        caps: CAPS,
        cap_default: CAP_DEFAULT,
        recent: recent
            .into_iter()
            .take(RECENT_MAX)
            .map(|j| AutoItem {
                id: j.id.clone(),
                session_name: j.session_name.clone(),
                state: j.state.clone(),
                decided_ms: j.decided_ms.unwrap_or(j.created_ms),
                finished_ms: j.finished_ms,
                prompt: text::clip(text::first_line(&j.prompt), 80),
                files: j.files.clone(),
                error: j.error.clone(),
            })
            .collect(),
    }
}

/// 폰 목록(`img_requests.auto_allow`)에 실을 값 — 세션 ID·요청 글 없음. 항상 허용이 없으면 None(칸을 싣지 않는다 — 예전 바이트 그대로)
pub fn phone_view(g: Option<&Grant>, jobs: &[Job], now: i64) -> Option<serde_json::Value> {
    let g = g?;
    let mut v = json!({
        "scope": if g.all { "all" } else { "session" },
        "until": g.until_ms.map(crate::time::iso_from_ms),
        "left_s": g.until_ms.map_or(FOREVER_LEFT_S, |u| (u - now).max(0) / 1000),
        "paused": g.paused.map(|p| p.why),
        "used_today": used_today(jobs, now),
        "cap": g.cap.unwrap_or(image_job::DAILY_CAP),
    });
    if !g.all {
        v["session"] = json!(text::clip(&g.session_name, 40));
    }
    loose_flags(&mut v, &Loose::of(Some(g), crate::allow_store::image()), false);
    Some(v)
}

/// 제한을 푼 표시(가산 칸 — 고른 때만 싣는다. 고르지 않았으면 예전 바이트 그대로):
/// `forever:true`(무기한 — `until` null · `left_s` 는 [`FOREVER_LEFT_S`]) · `unlimited:true`(무제한 — `cap` 은 하루 실행 상한) · `rate_off:true`(과속 방지 끔) ·
/// `screen_off` · `unverified_in` · `write_in` · `codex_in`(작업) · `daily_off` · `open_off` · `api_key`(모두 참일 때만) ·
/// `depth`(작업 — 1 이 아닐 때만, 0 = 무제한)
pub fn loose_flags(v: &mut serde_json::Value, o: &Loose, task: bool) {
    for (on, k) in [
        (o.forever, "forever"),
        (o.unlimited, "unlimited"),
        (o.rate_off, "rate_off"),
        (o.screen_off, "screen_off"),
        (o.unverified_in, "unverified_in"),
        (o.write_in, "write_in"),
        (o.codex_in, "codex_in"),
        (o.limits.daily_off, "daily_off"),
        (o.limits.open_off, "open_off"),
        (o.limits.api_key, "api_key"),
    ] {
        if on {
            v[k] = json!(true);
        }
    }
    if task && o.limits.depth != 1 {
        v["depth"] = json!(o.limits.depth);
    }
}

/// 세션 고르기 목록 한 줄
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SessionPick {
    pub id: String,
    pub name: String,
    pub live: bool,
    pub last_at: Option<String>,
}

/// 항상 허용할 세션 후보 — Claude Code 세션(Codex 아님)·보관 안 함·/clear 로 끝나지 않음, 살아 있는 것 먼저 · 최근 것부터 40개
pub fn session_picks(conn: &rusqlite::Connection) -> Vec<SessionPick> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, COALESCE(live_name, title, agent_name, ''), live_pid IS NOT NULL AND ended_at IS NULL, last_at FROM session
         WHERE agent IS NULL AND hidden = 0 AND cleared_at IS NULL
         ORDER BY (live_pid IS NOT NULL AND ended_at IS NULL) DESC, last_at DESC LIMIT 40",
    ) else {
        return Vec::new();
    };
    let rows = st.query_map([], |r| Ok(SessionPick { id: r.get(0)?, name: r.get(1)?, live: r.get::<_, bool>(2)?, last_at: r.get(3)? }));
    rows.map(|it| it.flatten().filter(|p| crate::channel::valid_session_id(&p.id)).collect()).unwrap_or_default()
}

// ── 화면 명령 ─────────────────────────────────────────────────────────────────

use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

type R<T> = Result<T, String>;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 알림에 쓰는 이 PC 의 시각("오늘 18:30" · "10월 11일 00:00")
pub fn local_time(ms: i64) -> String {
    let Some(t) = chrono::DateTime::from_timestamp_millis(ms) else { return String::new() };
    let t = t.with_timezone(&chrono::Local);
    if t.date_naive() == chrono::Local::now().date_naive() {
        t.format("오늘 %H:%M").to_string()
    } else {
        t.format("%-m월 %-d일 %H:%M").to_string()
    }
}

fn status_now() -> Status {
    let now = now_ms();
    status_of(snapshot().as_ref(), &image_job::all_jobs(&image_job::jobs_dir()), now)
}

/// 바뀐 뒤 — 화면(설정·띠·허용 창)과 연결된 폰(목록의 `auto_allow`)에 알린다. 트레이는 이미지 스레드가 1초 안에 다시 그린다
fn changed(app: &tauri::AppHandle) {
    let _ = app.emit(CHANGED_EVENT, ());
    let _ = app.emit(image_job::CHANGED_EVENT, ());
    app.state::<std::sync::Arc<crate::relay::Shared>>().bump_changed();
}

#[tauri::command]
pub fn image_auto_status() -> Status {
    status_now()
}

/// 켜기 창의 경고 — 고른 범위·상한·기간·과속 방지·검사·제한 풀기에 맞춘다(푼 것마다 그 경고가 붙는다).
/// `extra` = 개인정보 검사 끄기 · 확인 안 된 세션 포함 · 제한 풀기(없으면 지금 제한 풀기 값)
#[tauri::command]
pub fn image_auto_warning(all: bool, cap: Option<usize>, span: Option<String>, unlimited: Option<bool>, rate_off: Option<bool>, extra: Option<Loose>) -> Warning {
    let cap = if unlimited.unwrap_or(false) { None } else { Some(cap.filter(|c| CAPS.contains(c)).unwrap_or(CAP_DEFAULT)) };
    let x = extra.unwrap_or(Loose { limits: crate::allow_store::image(), ..Default::default() });
    let o = Loose { forever: span.as_deref() == Some(FOREVER), rate_off: rate_off.unwrap_or(false), write_in: false, codex_in: false, ..x };
    warning(all, cap, &o)
}

#[tauri::command]
pub fn image_auto_sessions(state: tauri::State<crate::AppState>) -> R<Vec<SessionPick>> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(session_picks(&conn))
}

/// 켜기 — **메인 창의 화면에서만**. 확인 문구·기간·상한·범위를 여기서 다시 검사한다(화면 검사를 믿지 않는다)
#[tauri::command]
pub fn image_auto_enable(app: tauri::AppHandle, window: tauri::Window, state: tauri::State<crate::AppState>, req: EnableReq) -> R<Status> {
    if window.label() != "main" {
        return Err("항상 허용은 Conoti AI 메인 창에서만 켤 수 있습니다".into());
    }
    let dir = image_job::jobs_dir();
    let now = now_ms();
    let used = used_today(&image_job::all_jobs(&dir), now);
    let g = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        let lookup = |sid: &str| image_job::session_info(&conn, sid);
        grant_from(&req, now, image_job::enabled_in(&dir), &lookup, used, next_serial())?
    };
    if let Some(l) = req.limits {
        if l != crate::allow_store::image() {
            crate::allow_store::set_limits(crate::allow_store::Feature::Image, l);
            audit_limits(&dir, &crate::allow_store::image(), "desktop", now);
        }
    }
    audit_grant(&dir, "auto_on", Some(&g), "desktop", now);
    let names = loose_names(&Loose::of(Some(&g), crate::allow_store::image()), false);
    let body = format!(
        "{} · {}{} — 메뉴 막대의 Conoti AI 에서 언제든 끌 수 있습니다",
        if g.all { "모든 세션".to_string() } else { text::clip(&g.session_name, 40) },
        mode_text(g.until_ms, g.cap, g.rate_off),
        names.iter().map(|n| format!(" · {n}")).collect::<String>()
    );
    crate::allow_store::set_last(crate::allow_store::Feature::Image, pick_of(&g));
    crate::allow_store::set_note(None);
    install(g);
    crate::allow_store::sync();
    let _ = app.notification().builder().title("⚠ 이미지 항상 허용을 켰습니다").body(body).show();
    changed(&app);
    Ok(status_now())
}

#[tauri::command]
pub fn image_auto_disable(app: tauri::AppHandle) -> R<Status> {
    disable_from(&app, "desktop");
    Ok(status_now())
}

/// 끄기(화면 · 트레이 메뉴) — 저장 파일에서도 뺀다
pub fn disable_from(app: &tauri::AppHandle, by: &str) {
    turn_off(&image_job::jobs_dir(), by, now_ms());
    crate::allow_store::sync();
    changed(app);
}

/// 감사 기록 한 줄 — 제한 풀기를 바꿈(값만)
pub fn audit_limits(dir: &Path, l: &crate::allow_store::Limits, by: &str, now: i64) {
    use std::io::Write;
    paths::ensure_private_dir(dir);
    let line = json!({"at": now, "ev": "limits", "why": by, "daily_off": l.daily_off, "open_off": l.open_off, "api_key": l.api_key, "depth": l.depth});
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    if let Ok(mut f) = o.open(dir.join("audit.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

/// 결과 파일을 Finder(탐색기)에서 — 경로는 상태 파일의 결과 중 결과 폴더 안의 것만(화면이 경로를 넘기지 않는다)
#[tauri::command]
pub fn image_auto_reveal(app: tauri::AppHandle, id: String) -> R<()> {
    use tauri_plugin_opener::OpenerExt;
    let j = image_job::read_job(&image_job::jobs_dir(), &id).ok_or("요청을 찾을 수 없습니다")?;
    let root = std::fs::canonicalize(image_job::images_root()).map_err(|_| "결과 폴더가 없습니다".to_string())?;
    let file = j
        .files
        .iter()
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .find(|p| p.starts_with(&root))
        .ok_or("결과 파일이 없습니다")?;
    app.opener().reveal_item_in_dir(file).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "image_auto_tests.rs"]
mod tests;
