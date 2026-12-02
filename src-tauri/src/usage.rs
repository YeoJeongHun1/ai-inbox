//! 구독 사용량(5시간 창 · 주간 창) — Claude Code·Codex 가 **이미 받아 둔 값**을 이 PC 의 파일에서만 읽는다(0.13.0).
//!
//! - **읽는 것은 숫자뿐**: 사용률(%) · 초기화 시각 · 관측 시각 · 플랜 이름. 로그인 토큰·키체인·대화 글을 읽지 않고 네트워크를 부르지 않는다.
//! - **Claude**: 값의 출처는 Claude Code 가 API 응답 헤더에서 읽어 상태줄 명령 stdin 에 싣는 `rate_limits`(공식 상태줄 문서의 필드 — 구독자 ·
//!   세션의 첫 응답 뒤 · `resets_at` 이 지난 창은 빠짐)뿐이다. 사용자가 자기 상태줄에 `ai-inbox usage-tap` 을 이어 주면([`tap_main`]) 두 창의
//!   숫자만 데이터 폴더 `usage/claude.json`(600)에 남긴다. 관측 시각은 그 세션 대화 기록 파일의 **수정 시각**(≈ 마지막 응답 — 열지 않고 stat 만):
//!   쉬는 세션이 상태줄을 다시 그려도 옛 값이 새 값을 덮지 못하게 창마다 더 새 관측만 받는다([`newer`]). 보조로 `~/.claude.json` 의
//!   `cachedUsageUtilization`(Claude Code 가 `/usage` 때 저장하는 비공식 키 — 이 키만 뽑는다)을 본다.
//! - **Codex**: `~/.codex/sessions/**/rollout-*.jsonl` 의 `token_count` 이벤트 `rate_limits`(`limit_id` 가 `codex` 거나 없음) — 창은
//!   `window_minutes`(300 = 5시간 · 10080 = 주간)로 가른다. 기록 파일이 수백 MB 라 처음엔 끝에서 거꾸로([`BACK_MAX`]), 그 뒤엔 늘어난 부분만 앞으로
//!   읽는다(파일별 위치 기억). `"token_count"` 가 든 줄만 JSON 으로 푼다. 수집기(`ingest_codex`)와 따로 돈다 — `PARSER_VERSION` 과 무관.
//! - **창은 도구가 보고할 때만** 있다 — 5시간 한도가 없는 플랜(2026-11 기준 Claude Ultra 검증 계정 · Codex Pro)은 `five_hour` 가 늘 없다.
//!   더 새 관측이 다시 보고하지 않은 끝난 창은 지운다([`merge_obs`]). 화면·폰은 없는 창을 그리지 않는다(빈 칸·0% 아님).
//! - 설정 `setting.usage_show`(없으면 켬 — 끄면 아무 파일도 읽지 않는다) · `setting.usage_phone`(없으면 켬 — 폰 `usage1`·`usage_get`, 규격 RELAY §4-8).
//! - 값은 그 도구를 쓴 때의 것이다 — 같은 한도를 쓰는 웹·다른 기기 사용분은 모른다. 화면·폰은 관측 시각(`at`)으로 "N분 전 기준"을, 초기화 시각이
//!   지났으면 `reset`(초기화됨 — 다음 사용 때 갱신)을 보인다.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths;

/// 표시 켜기(`setting.usage_show`, 없으면 켬)
pub const SHOW_SETTING: &str = "usage_show";
/// 폰에도 보이기(`setting.usage_phone`, 없으면 켬 — 표시가 꺼져 있으면 함께 꺼진 것으로 본다)
pub const PHONE_SETTING: &str = "usage_phone";
/// 상태줄이 부르는 하위 명령
pub const TAP_CMD: &str = "usage-tap";

/// 상태줄 입력 상한(실제는 수 KB)
const TAP_STDIN_MAX: u64 = 1 << 20;
/// 처음 볼 때 끝에서 거꾸로 읽는 상한
pub const BACK_MAX: u64 = 16 << 20;
/// 늘어난 부분이 이보다 크면 앞으로 읽지 않고 끝에서 다시 본다
const FWD_MAX: u64 = 16 << 20;
const CHUNK: u64 = 256 << 10;
/// `token_count` 줄 상한 — 넘는 줄은 풀지 않는다(이미지·긴 출력 줄)
const LINE_MAX: usize = 64 << 10;
/// 최근 이만큼 안에 바뀐 Codex 기록만(주간 창 + 하루)
const CODEX_RECENT_MS: i64 = 8 * 86_400_000;
/// 그중 최근 바뀐 파일 몇 개까지
const CODEX_FILES: usize = 12;
/// `~/.claude.json` 이 이보다 크면 읽지 않는다
const CLAUDE_JSON_MAX: u64 = 16 << 20;

/// 창 하나의 관측
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Win {
    /// 사용률(%) 0~100
    pub used: f64,
    /// 초기화 시각(epoch 초) — 모르면 None
    pub resets_at: Option<i64>,
    /// 관측 시각(epoch ms)
    pub at: i64,
    /// 창 길이(분)
    pub minutes: i64,
}

/// 같은 창의 두 관측 중 더 새 것(관측 시각 · 같으면 더 많이 쓴 쪽 — 한 창 안의 사용률은 줄지 않는다)
pub fn newer(a: Option<Win>, b: Option<Win>) -> Option<Win> {
    match (a, b) {
        (Some(x), Some(y)) => Some(if y.at > x.at || (y.at == x.at && y.used > x.used) { y } else { x }),
        (x, None) => x,
        (None, y) => y,
    }
}

/// 창 둘(5시간 · 주간)
pub type Wins = (Option<Win>, Option<Win>);

/// 관측 하나의 시각(창들 중 가장 새 것 — 창이 없으면 None)
fn obs_at(w: Wins) -> Option<i64> {
    [w.0, w.1].into_iter().flatten().map(|w| w.at).max()
}

/// 창이 시각 `t_ms` 에 이미 끝났나 — 초기화 시각이 지났다(모르면 관측 뒤 창 길이만큼 지났다)
fn ended(w: &Win, t_ms: i64) -> bool {
    // 기록 파일 값이 이상해도(손으로 고친 파일) 넘치지 않게 — usage-tap 은 늘 0 으로 끝나야 한다
    match w.resets_at {
        Some(s) => s.saturating_mul(1000) <= t_ms,
        None => w.at.saturating_add(w.minutes.saturating_mul(60_000)) <= t_ms,
    }
}

/// 두 관측을 창마다 합친다. 창이 둘 다 있으면 [`newer`]. 한쪽에만 있으면, 그 창이 없는 쪽이 **더 새 관측**이고 그 시각에 이 창이
/// **이미 끝났을 때만** 버린다 — 끝난 창을 다시 보고하지 않으면 그 창이 없어졌거나(5시간 한도가 없는 플랜 — 2026-11 Claude Ultra 검증 계정)
/// 아직 새 값이 없다. 예전처럼 남기면 사라진 창이 "초기화됨"으로 끝없이 보인다. 끝나지 않은 창은 남긴다(한 번 빠진 관측에 흔들리지 않게).
pub fn merge_obs(a: Wins, b: Wins) -> Wins {
    let (ta, tb) = (obs_at(a), obs_at(b));
    let one = |x: Option<Win>, y: Option<Win>| match (x, y) {
        (Some(w), None) if tb.is_some_and(|t| t > w.at && ended(&w, t)) => None,
        (None, Some(w)) if ta.is_some_and(|t| t > w.at && ended(&w, t)) => None,
        (x, y) => newer(x, y),
    };
    (one(a.0, b.0), one(a.1, b.1))
}

/// 도구 하나의 값(창 둘 · 출처 · 플랜)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub five: Option<Win>,
    pub week: Option<Win>,
    pub plan: Option<String>,
    pub src: Option<&'static str>,
}

fn pct(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && (0.0..=1000.0).contains(x)).map(|x| x.min(100.0))
}

/// epoch 초(2001~2286년) — 숫자나 RFC 3339 글
fn epoch_s(v: &Value) -> Option<i64> {
    let s = match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(|x| x as i64),
        Value::String(s) => crate::time::parse(s).map(|d| d.timestamp()),
        _ => None,
    }?;
    (1_000_000_000..10_000_000_000).contains(&s).then_some(s)
}

// ── Claude: 상태줄 입력 → usage/claude.json ─────────────────────────────────────

/// 데이터 폴더의 기록 파일
pub fn tap_path() -> PathBuf {
    paths::data_dir().join("usage").join("claude.json")
}

/// 상태줄 stdin JSON 의 `rate_limits` 두 창(없으면 None — 기록을 지우지 않는다). 관측 시각은 `transcript_path` 의 수정 시각(없거나 미래면 `now`)
pub fn parse_statusline(raw: &[u8], now_ms: i64, mtime_of: &dyn Fn(&Path) -> Option<i64>) -> Option<(Option<Win>, Option<Win>)> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let rl = v.get("rate_limits")?.as_object()?;
    let at = v
        .get("transcript_path")
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|p| p.is_absolute() && p.extension().is_some_and(|e| e == "jsonl"))
        .and_then(mtime_of)
        .map_or(now_ms, |m| m.min(now_ms));
    let win = |k: &str, minutes: i64| {
        let w = rl.get(k)?;
        Some(Win { used: pct(w.get("used_percentage")?)?, resets_at: w.get("resets_at").and_then(epoch_s), at, minutes })
    };
    let (five, week) = (win("five_hour", 300), win("seven_day", 10_080));
    (five.is_some() || week.is_some()).then_some((five, week))
}

#[derive(Default, Serialize, Deserialize)]
struct TapFile {
    #[serde(default)]
    five_hour: Option<Win>,
    #[serde(default)]
    seven_day: Option<Win>,
}

fn read_tap(path: &Path) -> (Option<Win>, Option<Win>) {
    let Ok(f) = File::open(path) else { return (None, None) };
    let mut buf = Vec::new();
    if f.take(64 << 10).read_to_end(&mut buf).is_err() {
        return (None, None);
    }
    let t: TapFile = serde_json::from_slice(&buf).unwrap_or_default();
    let ok = |w: Option<Win>| w.filter(|w| w.used.is_finite() && (0.0..=100.0).contains(&w.used));
    (ok(t.five_hour), ok(t.seven_day))
}

/// 창마다 더 새 관측만 남겨([`merge_obs`] — 더 새 관측이 다시 보고하지 않은 끝난 창은 지운다) 임시 파일 → 이름 바꾸기(600). 바뀐 게 없으면 쓰지 않는다
pub fn record_tap(path: &Path, five: Option<Win>, week: Option<Win>) -> std::io::Result<bool> {
    let (old5, old7) = read_tap(path);
    let (n5, n7) = merge_obs((old5, old7), (five, week));
    if n5 == old5 && n7 == old7 {
        return Ok(false);
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    paths::ensure_private_dir(dir);
    let tmp = dir.join(format!(".claude.json.{}.tmp", std::process::id()));
    let body = serde_json::to_vec(&TapFile { five_hour: n5, seven_day: n7 }).unwrap_or_default();
    std::fs::write(&tmp, body)?;
    paths::make_private_file(&tmp);
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(true)
}

fn mtime_ms(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// `ai-inbox usage-tap` — 상태줄 명령이 stdin JSON 을 흘려 준다. **아무것도 출력하지 않고 늘 0**(상태줄 출력·종료 코드에 끼어들지 않는다)
pub fn tap_main() -> i32 {
    // 앱 내부 모델 호출(`claude -p`)은 상태줄을 그리지 않지만, 표식이 있으면 무엇도 하지 않는다
    if std::env::var("AI_INBOX_INTERNAL").is_ok_and(|v| v == "1") {
        return 0;
    }
    let mut buf = Vec::new();
    if std::io::stdin().take(TAP_STDIN_MAX + 1).read_to_end(&mut buf).is_err() || buf.len() as u64 > TAP_STDIN_MAX {
        return 0;
    }
    if let Some((five, week)) = parse_statusline(&buf, now_ms(), &mtime_ms) {
        let _ = record_tap(&tap_path(), five, week);
    }
    0
}

/// `~/.claude.json` 의 `cachedUsageUtilization`(Claude Code 가 사용량 API 를 부른 때의 응답 — `utilization` 은 퍼센트, `resets_at` 은 ISO)
pub fn parse_usage_cache(v: &Value) -> Option<(Option<Win>, Option<Win>)> {
    let c = v.get("cachedUsageUtilization")?;
    let at = c.get("fetchedAtMs")?.as_f64().filter(|x| x.is_finite() && *x > 0.0)? as i64;
    let u = c.get("utilization")?;
    let win = |k: &str, minutes: i64| {
        let w = u.get(k)?;
        Some(Win { used: pct(w.get("utilization")?)?, resets_at: w.get("resets_at").and_then(epoch_s), at, minutes })
    };
    let (five, week) = (win("five_hour", 300), win("seven_day", 10_080));
    (five.is_some() || week.is_some()).then_some((five, week))
}

/// (경로, 수정 시각, 길이) → 뽑은 값 — 파일이 그대로면 다시 읽지 않는다
static CLAUDE_JSON: Mutex<Option<(PathBuf, i64, u64, Option<Wins>)>> = Mutex::new(None);

fn claude_json_wins(path: &Path) -> Option<Wins> {
    let md = std::fs::metadata(path).ok()?;
    let (mt, len) = (mtime_ms(path).unwrap_or(0), md.len());
    if let Ok(g) = CLAUDE_JSON.lock() {
        if let Some((p, m, l, w)) = g.as_ref() {
            if p == path && *m == mt && *l == len {
                return *w;
            }
        }
    }
    let w = (len <= CLAUDE_JSON_MAX)
        .then(|| std::fs::read(path).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| parse_usage_cache(&v)); // 이 키만 — 나머지(계정 정보 등)는 여기서 버린다
    if let Ok(mut g) = CLAUDE_JSON.lock() {
        *g = Some((path.to_path_buf(), mt, len, w));
    }
    w
}

/// Claude 값 — 상태줄 기록과 `/usage` 스냅샷 중 창마다 더 새 것([`merge_obs`] — 더 새 쪽이 다시 보고하지 않은 끝난 창은 빠진다)
pub fn claude_reading(tap: &Path, claude_json: &Path) -> Reading {
    let (t5, t7) = read_tap(tap);
    let (c5, c7) = claude_json_wins(claude_json).unwrap_or((None, None));
    let (five, week) = merge_obs((c5, c7), (t5, t7));
    let newest = newer(five, week);
    let src = newest.map(|w| if Some(w) == t5 || Some(w) == t7 { "statusline" } else { "usage_cache" });
    Reading { five, week, plan: None, src }
}

// ── Codex: rollout 꼬리의 token_count ────────────────────────────────────────────

/// `token_count` 한 줄의 값
#[derive(Clone, Debug, PartialEq)]
pub struct CodexObs {
    pub at: i64,
    pub five: Option<Win>,
    pub week: Option<Win>,
    pub plan: Option<String>,
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// rollout 한 줄 → 값(`token_count` 이고 `rate_limits` 의 `limit_id` 가 `codex`·없음 · 창이 하나라도 있을 때만)
pub fn parse_token_count(line: &[u8]) -> Option<CodexObs> {
    if line.len() > LINE_MAX || !find(line, b"\"token_count\"") || !find(line, b"\"rate_limits\"") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    let p = v.get("payload")?;
    if p.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let at = crate::time::ms_of_iso(v.get("timestamp")?.as_str()?)?;
    let rl = p.get("rate_limits")?.as_object()?;
    match rl.get("limit_id") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == "codex" => {}
        _ => return None,
    }
    let (mut five, mut week) = (None, None);
    for (k, pos_five) in [("primary", true), ("secondary", false)] {
        let Some(w) = rl.get(k).filter(|w| w.is_object()) else { continue };
        let Some(used) = w.get("used_percent").and_then(pct) else { continue };
        let minutes = w.get("window_minutes").and_then(Value::as_i64).filter(|m| *m > 0);
        let resets_at = w.get("resets_at").and_then(epoch_s).or_else(|| {
            let rel = w.get("resets_in_seconds").and_then(Value::as_i64).filter(|s| (0..=60 * 86_400).contains(s))?;
            Some(at / 1000 + rel)
        });
        let is_five = match minutes {
            Some(m) if m <= 12 * 60 => true,
            Some(m) if m >= 24 * 60 => false,
            _ => pos_five,
        };
        let win = Win { used, resets_at, at, minutes: minutes.unwrap_or(if is_five { 300 } else { 10_080 }) };
        let slot = if is_five { &mut five } else { &mut week };
        if slot.is_none() {
            *slot = Some(win);
        }
    }
    if five.is_none() && week.is_none() {
        return None;
    }
    let plan = rl.get("plan_type").and_then(Value::as_str).filter(|s| s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).map(str::to_string);
    Some(CodexObs { at, five, week, plan })
}

fn later(a: Option<CodexObs>, b: Option<CodexObs>) -> Option<CodexObs> {
    match (a, b) {
        (Some(x), Some(y)) => Some(if y.at >= x.at { y } else { x }),
        (x, None) => x,
        (None, y) => y,
    }
}

/// 파일 하나를 어디까지 봤나
#[derive(Clone, Debug, Default)]
pub struct Scan {
    len: u64,
    mtime: i64,
    /// 다음에 앞으로 읽을 곳(완전한 줄의 끝 바로 뒤)
    pos: u64,
    /// `pos` 가 줄 머리인가(거꾸로 읽다 줄바꿈을 못 찾았으면 거짓 — 다음 앞으로 읽기는 첫 줄바꿈까지 건너뛴다)
    aligned: bool,
    best: Option<CodexObs>,
}

/// 끝에서 거꾸로 — 끝나지 않은 마지막 줄은 빼고, 처음 맞는 줄에서 멈춘다(최대 [`BACK_MAX`])
fn scan_back(f: &mut File, len: u64) -> std::io::Result<Scan> {
    let floor = len.saturating_sub(BACK_MAX);
    let mut end = len;
    let mut rest: Vec<u8> = Vec::new();
    let mut rest_long = false;
    let mut pos: Option<u64> = None;
    let done = |pos: Option<u64>, best| Scan { len, mtime: 0, pos: pos.unwrap_or(len), aligned: pos.is_some(), best };
    while end > floor {
        let start = end.saturating_sub(CHUNK).max(floor);
        let mut buf = vec![0u8; (end - start) as usize];
        f.seek(SeekFrom::Start(start))?;
        f.read_exact(&mut buf)?;
        let fresh = buf.len();
        if !rest_long {
            buf.extend_from_slice(&rest);
        }
        let mut seg_end = buf.len();
        let mut tail_long = rest_long;
        let mut i = fresh;
        while let Some(nl) = buf[..i].iter().rposition(|&b| b == b'\n') {
            if pos.is_none() {
                pos = Some(start + nl as u64 + 1);
            } else if !tail_long {
                if let Some(o) = parse_token_count(&buf[nl + 1..seg_end]) {
                    return Ok(done(pos, Some(o)));
                }
            }
            seg_end = nl;
            i = nl;
            tail_long = false;
        }
        if start == 0 {
            // 파일 첫 줄
            if pos.is_some() && !tail_long {
                if let Some(o) = parse_token_count(&buf[..seg_end]) {
                    return Ok(done(pos, Some(o)));
                }
            }
            break;
        }
        if tail_long || seg_end > LINE_MAX {
            rest.clear();
            rest_long = true;
        } else {
            rest = buf[..seg_end].to_vec();
            rest_long = false;
        }
        end = start;
    }
    Ok(done(pos, None))
}

/// 늘어난 부분만 앞으로 — 완전한 줄만, 가장 새 값
fn scan_fwd(f: &mut File, prev: &Scan, len: u64) -> std::io::Result<Scan> {
    let mut buf = vec![0u8; (len - prev.pos) as usize];
    f.seek(SeekFrom::Start(prev.pos))?;
    f.read_exact(&mut buf)?;
    let (mut best, mut start, mut skip, mut last_nl) = (prev.best.clone(), 0usize, !prev.aligned, None);
    for (i, &b) in buf.iter().enumerate() {
        if b != b'\n' {
            continue;
        }
        if !skip {
            best = later(best, parse_token_count(&buf[start..i]));
        }
        skip = false;
        start = i + 1;
        last_nl = Some(i);
    }
    Ok(Scan { len, mtime: 0, pos: prev.pos + last_nl.map_or(0, |i| i as u64 + 1), aligned: prev.aligned || last_nl.is_some(), best })
}

/// 파일 하나 — 그대로면 기억 · 늘었으면 늘어난 부분 · 줄었거나 처음이면 끝에서 다시
pub fn scan_file(path: &Path, len: u64, mtime: i64, prev: Option<&Scan>) -> Scan {
    if let Some(p) = prev.filter(|p| p.len == len && p.mtime == mtime) {
        return p.clone();
    }
    let Ok(mut f) = File::open(path) else { return Scan { len, mtime, ..Scan::default() } };
    let r = match prev {
        Some(p) if len > p.len && len >= p.pos && len - p.pos <= FWD_MAX => scan_fwd(&mut f, p, len),
        _ => scan_back(&mut f, len),
    };
    let mut s = r.unwrap_or_else(|_| Scan { len, ..Scan::default() });
    s.mtime = mtime;
    s
}

static CODEX: Mutex<Option<HashMap<PathBuf, Scan>>> = Mutex::new(None);

/// Codex 값 — 최근 바뀐 기록 파일들의 가장 새 `token_count`(이벤트 시각으로 비교 — 파일 수정 순서와 다를 수 있다, 실측)
pub fn codex_reading(dirs: &[PathBuf], now_ms: i64) -> Reading {
    let mut files = Vec::new();
    for d in dirs {
        crate::ingest::walk_rollouts(d, 0, &mut files);
    }
    files.retain(|(_, _, m)| now_ms - *m <= CODEX_RECENT_MS);
    files.sort_by_key(|x| std::cmp::Reverse(x.2));
    files.truncate(CODEX_FILES);
    let Ok(mut g) = CODEX.lock() else { return Reading::default() };
    let cache = g.get_or_insert_with(HashMap::new);
    let mut next = HashMap::new();
    let mut best: Option<CodexObs> = None;
    for (p, len, mt) in files {
        let s = scan_file(&p, len, mt, cache.get(&p));
        best = later(best, s.best.clone());
        next.insert(p, s);
    }
    *cache = next;
    match best {
        Some(o) => Reading { five: o.five, week: o.week, plan: o.plan, src: Some("rollout") },
        None => Reading::default(),
    }
}

// ── 보기(화면·폰 공용) ───────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WinView {
    /// 사용률(%) — 소수 한 자리
    pub used: f64,
    /// 초기화 시각(UTC ISO) — 모르면 null
    pub resets_at: Option<String>,
    /// 관측 시각(UTC ISO) — "N분 전 기준"
    pub at: String,
    /// 초기화 시각이 지났다(그 뒤 사용분은 다음 사용 때 갱신)
    pub reset: bool,
    /// 창 길이(분)
    pub minutes: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ToolView {
    /// `claude` · `codex`
    pub tool: &'static str,
    /// 값을 읽은 곳 — `statusline` · `usage_cache` · `rollout` · 없으면 null
    pub src: Option<&'static str>,
    /// 플랜 이름(Codex `plan_type` — Claude 는 null)
    pub plan: Option<String>,
    pub five_hour: Option<WinView>,
    pub weekly: Option<WinView>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct View {
    /// PC 시각(UTC ISO)
    pub now: String,
    /// 늘 `claude`, `codex` 순서
    pub tools: Vec<ToolView>,
}

fn win_view(w: Option<Win>, now_ms: i64) -> Option<WinView> {
    let w = w?;
    Some(WinView {
        used: (w.used * 10.0).round() / 10.0,
        resets_at: w.resets_at.map(|s| crate::time::iso_from_ms(s * 1000)),
        at: crate::time::iso_from_ms(w.at),
        reset: w.resets_at.is_some_and(|s| s * 1000 <= now_ms),
        minutes: w.minutes,
    })
}

fn tool_view(tool: &'static str, r: Reading, now_ms: i64) -> ToolView {
    ToolView { tool, src: r.src, plan: r.plan, five_hour: win_view(r.five, now_ms), weekly: win_view(r.week, now_ms) }
}

/// 읽는 곳
#[derive(Clone, Debug)]
pub struct Roots {
    pub tap: PathBuf,
    pub claude_json: PathBuf,
    pub codex: Vec<PathBuf>,
}

#[cfg(test)]
thread_local! {
    static TEST_ROOTS: std::cell::RefCell<Option<Roots>> = const { std::cell::RefCell::new(None) };
}

/// 시험은 실제 홈을 읽지 않는다 — 이 스레드의 가짜 폴더(없으면 없는 폴더)
#[cfg(test)]
pub fn set_test_roots(r: Option<Roots>) {
    TEST_ROOTS.with(|t| *t.borrow_mut() = r);
}

pub fn roots() -> Roots {
    #[cfg(test)]
    {
        TEST_ROOTS.with(|t| t.borrow().clone()).unwrap_or_else(|| {
            let none = std::env::temp_dir().join("conoti-usage-test-none");
            Roots { tap: none.join("claude.json"), claude_json: none.join(".claude.json"), codex: vec![] }
        })
    }
    #[cfg(not(test))]
    {
        let c = paths::codex_dir();
        Roots { tap: tap_path(), claude_json: crate::rename::claude_json_path(), codex: vec![c.join("sessions"), c.join("archived_sessions")] }
    }
}

/// 지금 값(파일을 읽는다 — 설정 확인은 부르는 쪽)
pub fn view_of(roots: &Roots, now_ms: i64) -> View {
    View {
        now: crate::time::iso_from_ms(now_ms),
        tools: vec![
            tool_view("claude", claude_reading(&roots.tap, &roots.claude_json), now_ms),
            tool_view("codex", codex_reading(&roots.codex, now_ms), now_ms),
        ],
    }
}

pub fn show(conn: &Connection) -> bool {
    crate::db::setting_i64(conn, SHOW_SETTING, 1) != 0
}

/// 폰에 보낼 수 있나 — 표시 켜짐 ∧ 폰에도 켜짐
pub fn phone(conn: &Connection) -> bool {
    show(conn) && crate::db::setting_i64(conn, PHONE_SETTING, 1) != 0
}

/// 설정 숫자 검사(`api::check_setting`) — 이 모듈의 키가 아니면 None
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    matches!(key, SHOW_SETTING | PHONE_SETTING).then_some(value == 0 || value == 1)
}

/// 사용자가 자기 bash 상태줄 스크립트의 `input=$(cat)` 뒤에 넣을 한 줄 — 지금 실행 파일 경로(작은따옴표, Windows 는 `/` 로).
/// 앱을 지우거나 옮겨도 상태줄 출력·종료 코드가 그대로이게 셸 오류도 버린다(`usage-tap` 자신은 출력 없이 늘 0)
pub fn tap_line(exe: &Path) -> String {
    let mut s = exe.to_string_lossy().into_owned();
    if cfg!(windows) {
        s = s.replace('\\', "/");
    }
    format!("printf '%s' \"$input\" | '{}' {TAP_CMD} 2>/dev/null", s.replace('\'', "'\\''"))
}

/// 화면이 받는 것
#[derive(Serialize)]
pub struct Local {
    pub show: bool,
    pub phone: bool,
    /// 표시가 꺼져 있으면 null(파일을 읽지 않았다)
    pub view: Option<View>,
    /// 상태줄에 이을 한 줄
    pub tap_line: String,
}

#[tauri::command]
pub fn usage_local(state: tauri::State<crate::AppState>) -> Result<Local, String> {
    let (show, phone) = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        (show(&conn), phone(&conn))
    };
    // 파일 읽기는 DB 잠금 밖에서
    let view = show.then(|| view_of(&roots(), now_ms()));
    let exe = std::env::current_exe().unwrap_or_default();
    Ok(Local { show, phone, view, tap_line: tap_line(&exe) })
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
