//! 실행 중인 세션에 바로 넣기(0.14.0) — 세션 설정(`session_ctl`)에서 바꾼 권한 모드·모델·effort 를 **지금 터미널에서 돌고 있는** 대화형
//! Claude Code 세션에 키 입력으로 넣는다. 규격 docs/RELAY.md §4-13 · 보안 SECURITY.md "세션 제어 — 실행 중 세션에 바로 넣기".
//!
//! 실측(Claude Code 2.1.296 — 격리 HOME · 가짜 API · 별도 tmux 서버, 근거 표는 SECURITY.md):
//! - 도는 대화형 세션의 모델·effort 를 밖에서 바꾸는 길은 **그 터미널 입력 칸에 `/model <이름>`·`/effort <값>` 을 쳐 넣는 것**뿐이다. 훅 응답
//!   (모드만 — 허용 확인 창의 setMode)·설정 파일(다음 시작부터)·채널·세션 간 메시지(`skipSlashCommands` — 글로만 들어감)·IDE 연결(파일 언급뿐)로는 안 된다.
//! - 이 앱이 입력을 넣고 화면을 읽을 수 있는 터미널은 **tmux**(`send-keys -l` · `capture-pane -e`)와 **보조 확장을 넣은 VS Code 계열 IDE 의
//!   통합 터미널**(`session_ide` — 확장이 `Terminal.sendText` 로 넣고, 셸 통합의 명령 출력을 xterm 엔진에 먹여 화면을 다시 만든다)이다. 둘 다
//!   [`Term`] 이라 넣기 판단(쉬는지 · 확인 창 · 쓰던 글 · 모드 이름표)은 같은 코드다. 확장이 켜지기 전에 시작한 세션 · 셸 통합이 꺼진 터미널 ·
//!   확장이 없는 IDE · JetBrains · iTerm2 · Terminal.app 은 `failed`(까닭) — 덮어쓰기는 그대로 저장돼 이 앱이 다음에 이어 실행할 때 붙는다.
//! - `/model`·`/effort` 는 즉시 명령이다(일하는 중에도 먹는다). 대화가 캐시돼 있으면 `/model` 은 "Switch model?" 확인을 띄운다(커서가 "Yes" — Enter).
//!   PreModelSwitch 훅이 확인을 요구한 창("A PreModelSwitch hook asked you to confirm")은 대신 답하지 않고 닫는다(Escape).
//! - 둘 다 **사용자 기본값에도 저장한다**(`settings.json` 의 `model` · `modelSettings.<모델>.effortLevel` — "saved as your default for new sessions").
//!   이 앱은 넣은 뒤 그 두 칸을 넣기 전 값으로 되돌린다(다른 칸은 그대로 · 읽은 뒤 바뀌었으면 덮지 않음). 도는 세션의 값은 되돌려도 그대로다(실측).
//! - 모드는 Shift+Tab 순환으로만 바뀐다(manual → accept edits → plan → [bypass permissions — 그 세션이 허용하고 시작했을 때만] → auto → manual).
//!   화면 아래 줄의 이름표를 한 번 누를 때마다 읽어 목표에서 멈춘다 — 순환에 없는 값(dontAsk 등)은 한 바퀴 돌아 원래 모드로 돌아오고 `failed`.
//!   입력 칸의 글은 건드리지 않는다(Shift+Tab 은 글을 그대로 둔다 — 실측).
//! - 입력 칸에 쓰던 글은 Ctrl+S(보관)로 비켜 두면 명령 뒤에 Claude Code 가 되돌린다("Draft restored" — 여러 줄도). **빈 입력 칸에서 Ctrl+S 는
//!   보관해 둔 글을 꺼낸다** — 그래서 쓰던 글과 보관한 글이 둘 다 있으면 넣지 않는다. 친 명령이 입력 칸에 **그대로** 보일 때만 Enter 를 보내고,
//!   아니면 친 만큼 지우고 그만둔다(글자가 다른 곳에 붙어 말로 보내지는 일을 막는다).
//! - 허용 확인 창이 떠 있으면 Enter 는 "Yes" 를 고른다 — 그래서 **쉬는 세션**(등록부 `status` idle · `waitingFor` 없음)에만, 화면이 보통 입력 칸일 때만
//!   넣는다. 일하는 중·허용 확인 대기면 쉴 때까지(최대 [`WAIT_IDLE`]) 기다렸다 넣는다(`pending`). 남는 틈(마지막 화면 확인과 Enter 사이 수 ms)은
//!   SECURITY.md 에 적었다.
//! - **Codex**(0.162.1 실측 — 격리 CODEX_HOME · 별도 tmux): 대화형 Codex 화면(TUI)은 공유 백그라운드 앱 서버(`CODEX_HOME/app-server-control/
//!   app-server-control.sock` — 유닉스 소켓 위 웹소켓 JSON-RPC)에 붙어 돈다. 그 서버에 `thread/settings/update`(`experimentalApi` 표시가 있어야 받음)로
//!   `model`·`effort`·`sandboxPolicy` 를 보내면 **열린 화면의 아래 줄·`/status` 가 바로 바뀌고 다음 턴의 turn_context 가 그 값**이다(터미널 종류와
//!   무관 — Cursor 안의 Codex 도). 키 입력이 없어 쓰던 글·확인 창 걱정이 없다. 서버에 그 스레드가 열려 있지 않으면 `next_resume`.
//!   Codex 화면의 `/model 이름` 은 명령이 아니라 말로 보내진다(실측) — 그래서 키 입력 길은 쓰지 않는다.
//! - 끌 수 있다: PC 설정 "실행 중 세션에 바로 넣기"(`setting.ctl_live`, 기본 켬). 끄면 예전처럼 다음 이어 실행 때만.
//! - 감사: 결과는 표 `meta` 의 `ctl.live.<세션>`(칸 · 값 이름 · 결과 · 까닭 · 시각)에 마지막 한 건(+ 칸마다 `ctl.live.<세션>.<칸>` — 보기의
//!   "지금" 값이 본다) — 화면 글·입력 칸 글은 남기지 않는다.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session_ctl::Agent;

/// PC 설정 "실행 중 터미널 세션에 바로 넣기"(0 끔 · 1 켬, **저장값이 없으면 켬**)
pub const SETTING: &str = "ctl_live";
pub const DEFAULT_ON: i64 = 1;
/// 일하는 중·허용 확인 대기 세션을 기다리는 최대 시간
pub const WAIT_IDLE: Duration = Duration::from_secs(600);
const META_PREFIX: &str = "ctl.live.";

pub fn enabled(conn: &Connection) -> bool {
    crate::db::setting_i64(conn, SETTING, DEFAULT_ON) != 0
}

/// PC 화면의 숫자 설정 허용 목록(api.rs)이 부른다
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == SETTING).then_some(value == 0 || value == 1)
}

// ── 결과 ─────────────────────────────────────────────────────────────────────

/// 바로 넣기 결과 — `applied`: `now`(지금 세션에 들어감) · `pending`(쉬면 넣음) · `next_resume`(이 앱이 다음에 이어 실행할 때) · `failed`(바로 넣지 못함 —
/// 덮어쓰기는 저장돼 다음 이어 실행 때 붙는다)
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub applied: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 넣은 길(`tmux` · `ide` — IDE 확장 · `codex-app-server`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<&'static str>,
}

impl Applied {
    #[cfg(test)]
    pub fn now(note: Option<String>) -> Self {
        Applied { applied: "now", reason: note, via: Some("tmux") }
    }
    pub fn now_via(via: &'static str, note: Option<String>) -> Self {
        Applied { applied: "now", reason: note, via: Some(via) }
    }
    #[cfg(test)]
    pub fn pending(why: &str) -> Self {
        Self::pending_via("tmux", why)
    }
    pub fn pending_via(via: &'static str, why: &str) -> Self {
        Applied { applied: "pending", reason: Some(why.into()), via: Some(via) }
    }
    pub fn next(why: &str) -> Self {
        Applied { applied: "next_resume", reason: Some(why.into()), via: None }
    }
    pub fn failed(why: impl Into<String>) -> Self {
        Applied { applied: "failed", reason: Some(why.into()), via: None }
    }
}

/// 마지막 결과(보기의 `last_live`) — 표 `meta` 의 `ctl.live.<세션>`
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Last {
    pub field: String,
    pub value: Option<String>,
    pub applied: String,
    pub reason: Option<String>,
    pub at: String,
}

pub fn record(conn: &Connection, sid: &str, field: &str, value: Option<&str>, a: &Applied, now_iso: &str) {
    let last = Last {
        field: field.into(),
        value: value.map(str::to_string),
        applied: a.applied.into(),
        reason: a.reason.clone(),
        at: now_iso.into(),
    };
    if let Ok(s) = serde_json::to_string(&last) {
        let _ = crate::db::set_meta(conn, &format!("{META_PREFIX}{sid}"), &s);
        // 칸마다의 마지막 결과도 — 보기의 "지금" 값이 칸별로 본다(`session_ctl::view` — 셋을 차례로 바꿔도 앞 칸의 `now` 가 남는다)
        let _ = crate::db::set_meta(conn, &format!("{META_PREFIX}{sid}.{field}"), &s);
    }
}

pub fn last(conn: &Connection, sid: &str) -> Option<Last> {
    read_last(conn, &format!("{META_PREFIX}{sid}"))
}

/// 칸 하나의 마지막 결과 — 칸별 기록이 없으면(칸별로 남기기 전의 기록) 세션의 마지막 결과가 그 칸일 때만
pub fn last_of(conn: &Connection, sid: &str, field: &str) -> Option<Last> {
    read_last(conn, &format!("{META_PREFIX}{sid}.{field}")).or_else(|| last(conn, sid).filter(|l| l.field == field))
}

fn read_last(conn: &Connection, key: &str) -> Option<Last> {
    let mut l: Last = crate::db::get_meta(conn, key).and_then(|s| serde_json::from_str(&s).ok())?;
    // 기다리는 일은 앱 안에만 있다 — 기다림 상한을 넘긴 pending 은 앱이 다시 켜져 사라진 것
    let age = chrono::DateTime::parse_from_rfc3339(&l.at).map(|t| chrono::Utc::now().signed_duration_since(t).num_seconds()).unwrap_or(i64::MAX);
    if l.applied == "pending" && age > WAIT_IDLE.as_secs() as i64 + 60 {
        l.applied = "failed".into();
        l.reason = Some("기다리는 동안 앱이 다시 켜져 넣지 못했습니다 — 다음 이어 실행 때 붙습니다".into());
    }
    Some(l)
}

// ── 화면 읽기(순수 함수 — tmux `capture-pane -p -e` 의 글) ───────────────────────

/// 확인 창 — 모델·effort 바꾸기의 캐시 확인("Yes" 에 커서) · 훅이 요구한 확인 · 커서를 못 읽은 바꾸기 확인 · 그 밖의 창(허용 확인 등 — 키를 보내지 않는다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Yes,
    Hook,
    Other,
    Foreign,
}

/// 화면 한 장에서 읽은 것
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    /// 보통 입력 칸(가로줄 둘 사이, 첫 줄이 `❯`)이 보이면 그 글(앞뒤 공백 뺌 — 빈 칸이면 "") · 안 보이면 None
    pub input: Option<String>,
    /// 입력 칸 위 줄에 "› stashed"(Ctrl+S 로 보관한 글이 있음)
    pub stashed: bool,
    /// 아래 줄의 모드 이름표 → Claude Code 모드 이름
    pub mode: Option<&'static str>,
    pub confirm: Option<Confirm>,
    /// vim 입력 모드의 NORMAL·VISUAL(키가 글이 아니라 명령이 된다)
    pub vim_cmd: bool,
    /// 입력 칸 바로 위 알림 줄(실패 까닭 보이기용 — 짧게)
    pub notice: String,
}

/// Claude Code 2.1.296 의 모드 이름표(아래 줄) — `default` 의 새 이름표가 "manual mode on". 실행 파일의 모드 표 `indicator` + " on"
/// (2.1.299 대조 — `dontAsk` 는 "don't ask")
const MODE_LABELS: [(&str, &str); 6] = [
    ("manual mode on", "default"),
    ("accept edits on", "acceptEdits"),
    ("plan mode on", "plan"),
    ("auto mode on", "auto"),
    ("bypass permissions on", "bypassPermissions"),
    ("don't ask on", "dontAsk"),
];

/// 터미널 제어 글(CSI·OSC·그 밖 ESC 두 글자)을 뺀다
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('[') => {
                for d in it.by_ref() {
                    if ('@'..='~').contains(&d) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(d) = it.next() {
                    if d == '\x07' {
                        break;
                    }
                    if d == '\x1b' {
                        it.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// 가로줄인가 — 줄 전체가 `─`(10개 이상) · 또는 이름표를 품은 가로줄 중 줄 맨 앞부터 `─` 가 10개 이상인 것([`labelled`])
fn is_rule(line: &str) -> bool {
    let t = line.trim();
    (t.chars().count() >= 10 && t.chars().all(|c| c == '─')) || labelled(line).is_some_and(|lead| lead >= 10)
}

/// 이름표를 품은 가로줄 `───… 이름 ─`(입력 칸 윗선 — `/rename` 이름 · `/color` 는 색만 바뀜)이면 줄 맨 앞의 `─` 개수.
/// 꼴(2.1.299 실측 · 폭 W): `─`×k + 공백 + 이름 + 공백 + `─`, k = W − 3 − 이름 폭 — 이름이 길면 k 가 0~9 로 줄고(0 이면 줄이 공백 한 칸으로
/// 시작) 더 길면 이름이 `…` 로 잘린다. 이름 앞뒤에 `─` 가 여럿인 꼴(`── 이름 ──`)도 받는다. 맨 앞 공백이 둘 이상이면(본문·입력 칸 둘째 줄의
/// 들여쓰기) 아니다
fn labelled(line: &str) -> Option<usize> {
    let t = line.trim_end();
    let lead = t.chars().take_while(|&c| c == '─').count();
    let inner = t[lead * '─'.len_utf8()..].strip_prefix(' ')?;
    let mid = inner.trim_end_matches('─');
    if mid.len() == inner.len() {
        return None;
    }
    let label = mid.strip_suffix(' ')?;
    (!label.is_empty() && !label.starts_with(char::is_whitespace) && !label.ends_with(char::is_whitespace)).then_some(lead)
}

fn clean(s: &str) -> String {
    s.replace('\u{a0}', " ").trim().to_string()
}

/// 확인·선택 창이 떠 있다는 표시(아래쪽 줄에서만 본다 — 대화 글에 같은 말이 있어도 넣지 않는 쪽으로만 틀린다)
const DIALOG_MARKS: [&str; 2] = ["Do you want to", "Esc to cancel"];

pub fn parse(raw: &str) -> Screen {
    let mut lines: Vec<String> = raw.lines().map(|l| strip_ansi(l).trim_end().to_string()).collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let mut sc = Screen::default();
    let low = lines[lines.len().saturating_sub(25)..].join("\n");
    // 허용 확인 등 다른 창의 표시가 먼저 — 대화 글(모델 출력)에 "Switch model?"·"Yes, switch to" 가 있어도 그 아래 진짜 창에는
    // Enter(= Yes)도 Escape(= 거부)도 보내지 않는다. 모델 바꾸기 확인 창(실측)에는 이 표시가 없다
    if DIALOG_MARKS.iter().any(|m| low.contains(m)) {
        sc.confirm = Some(Confirm::Foreign);
    } else if low.contains("A PreModelSwitch hook asked you to confirm") {
        sc.confirm = Some(Confirm::Hook);
    } else if low.contains("Switch model?") || low.contains("Change effort level?") {
        let yes = lines.iter().rev().take(25).any(|l| l.contains('❯') && l.contains("Yes, switch to"));
        sc.confirm = Some(if yes { Confirm::Yes } else { Confirm::Other });
    }
    // 아래 가로줄 b = 마지막 가로줄 · 윗선 a = 그 위로 가장 가까운 가로줄, 또는 바로 아래 줄이 `❯` 인 이름표 품은 윗선(이름이 길어 앞 `─` 가
    // 10개 못 되는 꼴 — 입력 칸 첫 줄 바로 위일 때만 받는다)
    let b = lines.iter().rposition(|l| is_rule(l));
    let a = b.and_then(|b| {
        (b.saturating_sub(41)..b)
            .rev()
            .find(|&i| is_rule(&lines[i]) || (labelled(&lines[i]).is_some() && lines[i + 1].trim_start().starts_with('❯')))
    });
    if let (Some(a), Some(b)) = (a, b) {
        let body = &lines[a + 1..b];
        let first = body.first().map(|l| l.trim_start()).unwrap_or("");
        // 입력 칸은 화면 맨 아래(아래 줄 몇 개 위)에 있고 가로줄 둘 사이 첫 줄이 `❯`
        let foot_n = lines.len() - b - 1;
        if !body.is_empty() && body.len() <= 40 && foot_n <= 12 && first.starts_with('❯') {
            let mut parts = vec![clean(first.trim_start_matches('❯'))];
            parts.extend(body[1..].iter().map(|l| clean(l)));
            sc.input = Some(parts.join("\n").trim().to_string());
            let above = lines[a.saturating_sub(2)..a].join(" ");
            sc.stashed = above.contains("› stashed");
            sc.notice = crate::text::clip(&clean(lines.get(a.wrapping_sub(1)).map(String::as_str).unwrap_or("")), 120);
            let foot = lines[b + 1..].join(" ");
            sc.mode = MODE_LABELS.iter().find(|(l, _)| foot.contains(l)).map(|(_, m)| *m);
            if sc.mode.is_none() && foot.contains("for shortcuts") {
                sc.mode = Some("default");
            }
            sc.vim_cmd = foot.contains("-- NORMAL") || foot.contains("-- VISUAL");
        }
    }
    sc
}

/// 입력 대기 화면인가(입력 칸이 보이고 확인 창이 없고 vim 명령 모드가 아님)
fn ready(s: &Screen) -> bool {
    s.input.is_some() && s.confirm.is_none() && !s.vim_cmd
}

// ── 터미널 ────────────────────────────────────────────────────────────────────

/// 입력을 넣고 화면을 읽을 수 있는 터미널 — tmux 창 · IDE 확장 터미널(`session_ide::IdeTerm`) · 시험의 가짜
pub trait Term {
    /// 지금 화면(제어 글이 있어도 없어도 — [`parse`] 가 뗀다)
    fn screen(&self) -> Option<String>;
    /// 글자 그대로 넣기
    fn text(&self, s: &str) -> bool;
    /// 키 하나(tmux 이름: Enter · BTab · C-s · BSpace · Escape)
    fn key(&self, k: &str) -> bool;
    fn pause(&self, ms: u64);
    /// 넣은 길(결과의 `via`)
    fn via(&self) -> &'static str {
        "tmux"
    }
    /// 화면 + 그 위로 밀려 올라간 줄(결과 문구 세기용 — 새 결과가 옛 결과를 화면 밖으로 밀어내도 센다). 기본은 화면만
    fn history(&self) -> Option<String> {
        self.screen()
    }
}

pub struct Tmux {
    pub bin: PathBuf,
    pub sock: PathBuf,
    pub pane: String,
}

impl Tmux {
    fn run(&self, args: &[&str]) -> Option<String> {
        let out = Command::new(&self.bin)
            .arg("-S")
            .arg(&self.sock)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
    /// 복사 모드(위로 굴려 보는 중)면 키가 tmux 명령이 된다
    pub fn in_mode(&self) -> bool {
        self.run(&["display-message", "-p", "-t", &self.pane, "#{pane_in_mode}"]).is_none_or(|s| s.trim() != "0")
    }
}

impl Term for Tmux {
    fn screen(&self) -> Option<String> {
        self.run(&["capture-pane", "-p", "-e", "-t", &self.pane])
    }
    fn history(&self) -> Option<String> {
        self.run(&["capture-pane", "-p", "-S", "-300", "-t", &self.pane])
    }
    fn text(&self, s: &str) -> bool {
        self.run(&["send-keys", "-t", &self.pane, "-l", s]).is_some()
    }
    fn key(&self, k: &str) -> bool {
        self.run(&["send-keys", "-t", &self.pane, k]).is_some()
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

fn read(t: &dyn Term) -> Screen {
    t.screen().map(|s| parse(&s)).unwrap_or_default()
}

/// 입력 칸에 쓰던 글 비켜 두기 — Ok(true) = 보관했다(명령 뒤 Claude Code 가 되돌린다)
fn stash_draft(t: &dyn Term, s: &Screen) -> Result<bool, String> {
    let draft = s.input.clone().unwrap_or_default();
    if draft.is_empty() {
        return Ok(false);
    }
    if s.stashed {
        return Err("입력 칸에 쓰던 글과 보관한(Ctrl+S) 글이 둘 다 있어 넣지 않았습니다".into());
    }
    t.key("C-s");
    let mut last = Screen::default();
    for _ in 0..8 {
        t.pause(150);
        last = read(t);
        if last.input.as_deref() == Some("") && last.stashed {
            return Ok(true);
        }
    }
    match last.input.as_deref() {
        // 입력 칸이 그대로 — 흐린 제안 글이었을 수 있다(빈 칸의 Ctrl+S 는 아무것도 안 함). 친 명령이 칸에 그대로 보이는지로 다시 가린다
        Some(x) if x == draft && !last.stashed && ready(&last) => Ok(false),
        _ => Err("입력 칸에 쓰던 글을 비켜 두지 못해 넣지 않았습니다".into()),
    }
}

/// 보관한 글이 돌아왔는지 — 안 돌아왔으면 Ctrl+S 로 꺼낸다. 되돌리지 못했으면 알림 한 줄
fn restore_draft(t: &dyn Term) -> Option<String> {
    for _ in 0..8 {
        let s = read(t);
        if s.input.as_deref().is_some_and(|x| !x.is_empty()) && !s.stashed {
            return None;
        }
        if s.input.as_deref() == Some("") && s.stashed && ready(&s) {
            t.key("C-s");
            t.pause(300);
            continue;
        }
        t.pause(200);
    }
    Some("쓰던 글을 되돌리지 못했을 수 있습니다 — 터미널에서 Ctrl+S 로 꺼내세요".into())
}

/// 명령 결과 판정 — Some(Ok(())) 됨 · Some(Err(까닭)) 안 됨 · None 아직
pub type Probe<'a> = &'a dyn Fn() -> Option<Result<(), String>>;

/// `/model …`·`/effort …` 한 줄 넣기. Ok(알림) — 쓰던 글을 되돌리지 못했으면 알림 한 줄
pub fn run_cmd(t: &dyn Term, cmd: &str, probe: Probe) -> Result<Option<String>, String> {
    let s = read(t);
    if !ready(&s) {
        return Err("세션 화면이 입력 대기 상태가 아니라 넣지 않았습니다".into());
    }
    let stashed = stash_draft(t, &s)?;
    let before = read(t).input.unwrap_or_default();
    t.text(cmd);
    // 친 글이 그려질 때까지(입력 칸에 명령이 다 보이거나 다른 창이 뜰 때까지)
    let mut s3 = Screen::default();
    for _ in 0..10 {
        t.pause(150);
        s3 = read(t);
        if !ready(&s3) || s3.input.as_deref().is_some_and(|x| x.contains(cmd)) {
            break;
        }
    }
    if s3.input.as_deref() != Some(cmd) || !ready(&s3) {
        // 친 글이 입력 칸에 그대로가 아니다(쓰던 글에 붙었거나 다른 창이 떴다) — 입력 칸에 있으면 친 만큼 지우고(커서는 친 글 바로 뒤) 그만둔다
        if s3.input.as_deref().is_some_and(|x| x.contains(cmd)) {
            for _ in 0..cmd.chars().count() {
                t.key("BSpace");
            }
            t.pause(150);
        }
        if stashed {
            restore_draft(t);
        }
        return Err(if before.is_empty() {
            "명령이 입력 칸에 그대로 들어가지 않아 보내지 않았습니다".into()
        } else {
            "입력 칸에 글이 있어 넣지 않았습니다".into()
        });
    }
    t.key("Enter");
    let end = Instant::now() + Duration::from_millis(4000);
    let mut confirmed = false;
    let verdict = loop {
        t.pause(200);
        if let Some(v) = probe() {
            break v;
        }
        let s4 = read(t);
        match s4.confirm {
            Some(Confirm::Yes) if !confirmed => {
                t.key("Enter");
                confirmed = true;
                continue;
            }
            // 허용 확인 등 다른 창 — 그 창에는 키를 보내지 않는다(Enter = Yes · Escape = 거부)
            Some(Confirm::Foreign) => break Err("명령 뒤에 다른 창이 떠서 멈췄습니다 — 터미널을 확인하세요".into()),
            Some(Confirm::Hook) | Some(Confirm::Other) => {
                t.key("Escape");
                t.pause(200);
                break Err(if s4.confirm == Some(Confirm::Hook) {
                    "PreModelSwitch 훅이 확인을 요구해 대신 답하지 않았습니다 — 터미널에서 직접 바꾸세요".into()
                } else {
                    "확인 창을 읽지 못해 닫았습니다 — 터미널에서 직접 바꾸세요".into()
                });
            }
            _ => {}
        }
        if Instant::now() > end {
            let n = s4.notice.trim().to_string();
            break Err(if n.is_empty() { "결과를 확인하지 못했습니다 — 터미널을 확인하세요".into() } else { format!("결과를 확인하지 못했습니다: {n}") });
        }
    };
    let note = if stashed { restore_draft(t) } else { None };
    verdict.map(|()| note)
}

/// Shift+Tab 순환으로 모드 맞추기 — 한 번 누를 때마다 아래 줄 이름표를 읽는다
pub fn cycle_mode(t: &dyn Term, target: &str) -> Result<(), String> {
    let s = read(t);
    if !ready(&s) {
        return Err("세션 화면이 입력 대기 상태가 아니라 넣지 않았습니다".into());
    }
    let start = s.mode.ok_or("지금 모드를 화면에서 읽지 못해 넣지 않았습니다")?;
    if start == target {
        return Ok(());
    }
    let mut prev = start;
    for _ in 0..6 {
        t.key("BTab");
        // 이름표가 바뀔 때까지 읽는다(그리기 전 화면을 보고 잘못 멈추지 않게)
        let mut now = None;
        for _ in 0..10 {
            t.pause(150);
            let s = read(t);
            if !ready(&s) {
                return Err("모드를 바꾸는 중에 다른 창이 떠서 멈췄습니다 — 터미널을 확인하세요".into());
            }
            match s.mode {
                Some(m) if m != prev => {
                    now = Some(m);
                    break;
                }
                Some(_) => {}
                None => return Err("모드 이름표를 읽지 못해 멈췄습니다 — 터미널을 확인하세요".into()),
            }
        }
        let Some(m) = now else { return Err("Shift+Tab 에 모드가 바뀌지 않았습니다 — 터미널을 확인하세요".into()) };
        if m == target {
            return Ok(());
        }
        if m == start {
            return Err("이 세션의 Shift+Tab 순환에 없는 모드라 넣지 못했습니다(원래 모드로 돌아옴)".into());
        }
        prev = m;
    }
    Err("모드를 맞추지 못했습니다 — 터미널을 확인하세요".into())
}

// ── 기록(transcript)으로 결과 확인 ─────────────────────────────────────────────

pub fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// 기록 파일에서 `from` 뒤에 붙은 글에 명령 결과가 있나 — `/model` "Set model to" · `/effort` "Set effort level to"(실측 문구)
pub fn transcript_verdict(path: &Path, from: u64, field: &str) -> Option<Result<(), String>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::new();
    f.take(512 * 1024).read_to_end(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf);
    verdict_in(&s, field)
}

/// 받지 않았다는 문구(실측 — 기록·화면 같은 글)
const FAIL_MARKS: [&str; 6] = ["Invalid argument", "Not applied:", "Failed to set effort", "was blocked by a PreModelSwitch hook", "Model switch failed", "Failed to validate model"];

fn verdict_in(s: &str, field: &str) -> Option<Result<(), String>> {
    if s.contains(ok_mark(field)) {
        return Some(Ok(()));
    }
    FAIL_MARKS
        .iter()
        .find(|bad| s.contains(*bad))
        .map(|bad| Err(format!("Claude Code 가 받지 않았습니다({})", bad.trim_end_matches([':', ' ']))))
}

/// 입력 칸 윗선 위의 줄들(제어 글 뺌) — [`parse`] 와 같은 윗선 찾기. 입력 칸이 안 보이면 빈 목록
pub fn above_input(raw: &str) -> Vec<String> {
    let lines: Vec<String> = raw.lines().map(|l| strip_ansi(l).trim_end().to_string()).collect();
    let b = lines.iter().rposition(|l| is_rule(l));
    let a = b.and_then(|b| {
        (b.saturating_sub(41)..b)
            .rev()
            .find(|&i| is_rule(&lines[i]) || (labelled(&lines[i]).is_some() && lines.get(i + 1).is_some_and(|n| n.trim_start().starts_with('❯'))))
    });
    a.map(|a| lines[..a].to_vec()).unwrap_or_default()
}

/// 입력 칸 바로 위 마지막 결과(`⎿` 줄)가 친 명령의 것이면 그 판정 — 그 결과 줄 위(빈 줄 건너)가 `❯ <친 명령>` 메아리일 때만.
/// 기록 파일은 늦게 써지고(실측 — 시각은 즉시, 파일은 4초 넘게 뒤) 화면이 넘치면 Claude Code 가 지난 줄을 지우고 다시 그려 결과 문구 수도 못 믿는다(실측 — Cursor 61×16)
pub fn screen_verdict(above: &[String], cmd: &str, field: &str) -> Option<Result<(), String>> {
    let i = above.iter().rposition(|l| l.trim_start().starts_with('⎿'))?;
    let echo = above[..i].iter().rev().find(|l| !l.trim().is_empty())?;
    if clean(echo.trim_start().trim_start_matches('❯')) != cmd {
        return None;
    }
    // 결과는 여러 줄로 접힐 수 있다 — 결과 줄부터 몇 줄을 이어 본다
    let res: Vec<&str> = above[i..].iter().take(4).map(|l| l.trim()).collect();
    verdict_in(&res.join(" "), field)
}

fn ok_mark(field: &str) -> &'static str {
    if field == "model" {
        "Set model to "
    } else {
        "Set effort level to "
    }
}

/// 화면(과 그 위 지난 줄)에 보이는 결과 문구 수 — 넣기 전보다 늘면 됨. 좁은 화면에서 새 결과가 옛 결과를 화면 위로 밀어내면 화면만으로는 수가 그대로라
/// 지난 줄까지 센다(실측 — Cursor 61×16)
fn screen_marks(t: &dyn Term, field: &str) -> usize {
    t.history().map(|s| strip_ansi(&s).matches(ok_mark(field)).count()).unwrap_or(0)
}

// ── 사용자 기본값 되돌리기 ──────────────────────────────────────────────────────

/// `/model`·`/effort` 가 저장하는 두 칸의 넣기 전 값
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    model: Option<Value>,
    model_settings: Option<Value>,
}

pub fn snap(path: &Path) -> Option<Snap> {
    let v: Value = match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Value::Object(Default::default()),
        Ok(t) => serde_json::from_str(&t).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Default::default()),
        Err(_) => return None,
    };
    let o = v.as_object()?;
    Some(Snap { model: o.get("model").cloned(), model_settings: o.get("modelSettings").cloned() })
}

/// 두 칸이 넣기 전과 다르면 그 값으로 되돌린다(다른 칸은 그대로). 되돌렸으면 true
pub fn restore(path: &Path, before: &Snap) -> Result<bool, String> {
    let loaded = crate::install::read_settings(path)?;
    let mut v = loaded.value.clone();
    let Some(o) = v.as_object_mut() else { return Ok(false) };
    let mut changed = false;
    for (k, want) in [("model", &before.model), ("modelSettings", &before.model_settings)] {
        if o.get(k) != want.as_ref() {
            match want {
                Some(w) => {
                    o.insert(k.to_string(), w.clone());
                }
                None => {
                    o.shift_remove(k);
                }
            }
            changed = true;
        }
    }
    if changed {
        crate::install::write_settings(path, &loaded, &v)?;
    }
    Ok(changed)
}

// ── 한 칸 넣기(터미널은 정해짐) ────────────────────────────────────────────────

/// 값 하나를 그 터미널에 넣는다. `settings` = 사용자 설정 파일(되돌리기) · `transcript` = 그 세션의 기록 파일(결과 확인)
pub fn inject(t: &dyn Term, field: &str, value: &str, transcript: Option<&Path>, settings: &Path) -> Applied {
    if field == "mode" {
        return match cycle_mode(t, value) {
            Ok(()) => Applied::now_via(t.via(), None),
            Err(e) => Applied::failed(e),
        };
    }
    let cmd = format!("/{} {value}", if field == "model" { "model" } else { "effort" });
    let before = snap(settings);
    let from = transcript.map(file_len).unwrap_or(0);
    let marks = screen_marks(t, field);
    let above0 = t.screen().map(|s| above_input(&s)).unwrap_or_default();
    // 기록 파일이 먼저(받지 않은 까닭까지 읽힌다) → 화면: 입력 칸 바로 위에 친 명령과 그 결과가 새로 그려졌나([`screen_verdict`]) → 결과 문구 수가 늘었나.
    // 기록은 늦게 써질 수 있다(실측 — 시각은 즉시인데 파일에는 4초 넘게 뒤)
    let probe = || {
        transcript.and_then(|p| transcript_verdict(p, from, field)).or_else(|| {
            let above = t.screen().map(|s| above_input(&s)).unwrap_or_default();
            (above != above0)
                .then(|| screen_verdict(&above, &cmd, field))
                .flatten()
                .or_else(|| (screen_marks(t, field) > marks).then_some(Ok(())))
        })
    };
    let r = run_cmd(t, &cmd, &probe);
    // 명령이 들어갔으면(성공·실패 모두) 기본값이 바뀌었을 수 있다 — 넣기 전 값으로
    let mut note = None;
    if let Some(b) = &before {
        t.pause(150);
        if let Err(e) = restore(settings, b) {
            note = Some(format!("새 세션 기본값을 되돌리지 못했습니다({e})"));
        }
    }
    match r {
        Ok(n) => Applied::now_via(t.via(), n.or(note)),
        Err(e) => Applied::failed(e),
    }
}

// ── 세션의 터미널 찾기 ─────────────────────────────────────────────────────────

/// 등록부(`~/.claude/sessions/<pid>.json`)의 그 세션 — PID 가 살아 있는 것만
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reg {
    pub pid: i64,
    pub background: bool,
    pub status: Option<String>,
    pub waiting: Option<String>,
}

pub fn reg_in(dir: &Path, sid: &str) -> Option<Reg> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        if bytes.len() > 64 * 1024 {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { continue };
        if v.get("sessionId").and_then(Value::as_str) != Some(sid) {
            continue;
        }
        let Some(pid) = v.get("pid").and_then(Value::as_i64) else { continue };
        if !crate::ingest::pid_alive(pid) {
            continue;
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let background = matches!(s("kind").as_deref(), Some("bg" | "background")) || s("jobId").is_some();
        return Some(Reg { pid, background, status: s("status"), waiting: s("waitingFor") });
    }
    None
}

fn ps(pid: i64, cols: &str) -> Option<String> {
    let out = Command::new("/bin/ps").args(["-o", cols, "-p", &pid.to_string()]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// 그 PID 의 터미널(`/dev/ttysNNN`)과 그 터미널의 앞 프로그램인지(`pgid == tpgid`)
pub fn tty_of(pid: i64) -> Option<(String, bool)> {
    let s = ps(pid, "tty=,pgid=,tpgid=")?;
    let mut it = s.split_whitespace();
    let tty = it.next()?;
    if tty == "??" || tty == "-" {
        return None;
    }
    let (pg, tpg) = (it.next()?, it.next()?);
    Some((if tty.starts_with("/dev/") { tty.to_string() } else { format!("/dev/{tty}") }, pg == tpg))
}

/// 조상 프로세스 이름으로 터미널 종류(알림 글용)
pub fn host_of(pid: i64) -> String {
    let mut p = pid;
    for _ in 0..10 {
        let Some(line) = ps(p, "ppid=,comm=") else { break };
        let mut it = line.splitn(2, char::is_whitespace);
        let ppid: i64 = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
        let comm = it.next().unwrap_or("").trim();
        let name = host_name(comm);
        if let Some(n) = name {
            return n.into();
        }
        if ppid <= 1 {
            break;
        }
        p = ppid;
    }
    UNKNOWN_HOST.into()
}

/// 조상 프로세스로 터미널을 모를 때의 이름(폰이 번역한다 — 바꾸지 마라)
pub const UNKNOWN_HOST: &str = "이 터미널";

pub fn host_name(comm: &str) -> Option<&'static str> {
    let c = comm.rsplit('/').next().unwrap_or(comm);
    let lc = comm.to_ascii_lowercase();
    if c == "tmux" || c.starts_with("tmux:") {
        Some("tmux")
    } else if lc.contains("cursor") {
        Some("Cursor")
    } else if lc.contains("windsurf") {
        Some("Windsurf")
    } else if lc.contains("codium") {
        Some("VSCodium")
    } else if lc.contains("/trae.app/") || lc.contains("trae helper") {
        Some("Trae")
    } else if lc.contains("/kiro.app/") || lc.contains("kiro helper") {
        Some("Kiro")
    } else if lc.contains("positron") {
        Some("Positron")
    } else if lc.contains("code helper") || lc.contains("visual studio code") || c == "Code" {
        Some("VS Code")
    } else if lc.contains("iterm") {
        Some("iTerm2")
    } else if lc.contains("terminal.app") || c == "Terminal" {
        Some("Terminal")
    } else if lc.contains("warp") {
        Some("Warp")
    } else if lc.contains("ghostty") {
        Some("Ghostty")
    } else if lc.contains("wezterm") {
        Some("WezTerm")
    } else if lc.contains("kitty") {
        Some("kitty")
    } else if lc.contains("alacritty") {
        Some("Alacritty")
    } else if lc.contains("jetbrains") || lc.contains("intellij") || lc.contains("pycharm") || lc.contains("webstorm") {
        Some("JetBrains")
    } else {
        None
    }
}

/// tmux 실행 파일(Finder 로 띄운 앱은 PATH 가 짧다)
pub fn tmux_bin() -> Option<PathBuf> {
    for p in ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/opt/local/bin/tmux", "/usr/bin/tmux"] {
        if Path::new(p).is_file() {
            return Some(PathBuf::from(p));
        }
    }
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join("tmux")).find(|p| p.is_file()))
}

/// tmux 서버 소켓 폴더들(`$TMUX_TMPDIR/tmux-<uid>` · `/private/tmp/tmux-<uid>` · `/tmp/tmux-<uid>`)
pub fn tmux_sock_dirs() -> Vec<PathBuf> {
    #[cfg(unix)]
    {
        // SAFETY: getuid 는 실패하지 않는다
        let uid = unsafe { libc::getuid() };
        let mut v = Vec::new();
        if let Some(d) = std::env::var_os("TMUX_TMPDIR") {
            v.push(PathBuf::from(d).join(format!("tmux-{uid}")));
        }
        v.push(PathBuf::from(format!("/private/tmp/tmux-{uid}")));
        v.push(PathBuf::from(format!("/tmp/tmux-{uid}")));
        v
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// 그 터미널(tty)이 어느 tmux 창(pane)인가 — 소켓 폴더의 서버마다 `list-panes -a` 로 찾는다
pub fn find_pane(bin: &Path, dirs: &[PathBuf], tty: &str) -> Option<Tmux> {
    let mut seen = BTreeSet::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let sock = e.path();
            let canon = std::fs::canonicalize(&sock).unwrap_or_else(|_| sock.clone());
            if !seen.insert(canon) {
                continue;
            }
            let probe = Tmux { bin: bin.to_path_buf(), sock: sock.clone(), pane: String::new() };
            let Some(list) = probe.run(&["list-panes", "-a", "-F", "#{pane_id} #{pane_tty}"]) else { continue };
            for l in list.lines() {
                let mut it = l.split_whitespace();
                if let (Some(id), Some(t)) = (it.next(), it.next()) {
                    if t == tty && id.starts_with('%') {
                        return Some(Tmux { bin: bin.to_path_buf(), sock, pane: id.to_string() });
                    }
                }
            }
        }
    }
    None
}

/// 화면 아래 줄의 모드 이름표 — 입력 칸이 보이고 확인 창이 없을 때만(모르는 문구·이름표 없음이면 None).
/// Shift+Tab 으로 바꾼 모드는 바꿈 전용 훅 이벤트가 없어 다음 요청의 훅에서야 기록에 남는다(2.1.299 실측) — 그 사이 "지금" 모드의 근거
pub fn screen_mode(t: &dyn Term) -> Option<&'static str> {
    let s = read(t);
    if s.input.is_some() && s.confirm.is_none() {
        s.mode
    } else {
        None
    }
}

/// 이 세션이 지금 도는 터미널(보기용)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermInfo {
    /// 터미널 이름(`tmux` · `Cursor` · `VS Code` · `iTerm2` …)
    pub name: String,
    /// 이 앱이 그 터미널에 넣을 수 있나(tmux · 화면을 읽는 IDE 확장)
    pub can: bool,
    /// 화면 아래 줄에서 읽은 모드([`screen_mode`] — 그 터미널의 앞 프로그램이 Claude Code 일 때만)
    pub mode: Option<&'static str>,
    /// VS Code 계열 IDE 터미널의 확장 연결 — `ok` · `untracked`(확장이 켜지기 전에 시작한 세션) · `no_shell_integration` · `unreadable` ·
    /// `missing`(확장이 연결되지 않음 — 설치하면 바로 넣을 수 있다). IDE 터미널이 아니면 없음
    pub ide_ext: Option<&'static str>,
    /// 세션이 일하는 중(등록부 `status` 가 idle·shell 이 아니거나 허용 확인 대기) — 바로 넣기가 쉴 때까지 기다린다([`apply`] 와 같은 판정)
    pub busy: bool,
}

/// 바로 넣기가 기다려야 하나 — 허용 확인 대기 중이거나 쉬는 중(idle·shell)이 아니면(`apply_with` · `term_of` 같은 판정)
fn reg_busy(waiting: Option<&str>, status: Option<&str>) -> bool {
    waiting.is_some() || !matches!(status, Some("idle" | "shell"))
}

/// 이 세션이 지금 어떤 터미널에서 도는가(보기용) — tmux → IDE 확장 → 조상 프로세스 이름 차례
pub fn term_of(sid: &str) -> Option<TermInfo> {
    let r = reg_in(&crate::paths::registry_dir(), sid)?;
    if r.background || cfg!(windows) {
        return None;
    }
    let (tty, front) = tty_of(r.pid)?;
    let busy = reg_busy(r.waiting.as_deref(), r.status.as_deref());
    if let Some(bin) = tmux_bin() {
        if let Some(pane) = find_pane(&bin, &tmux_sock_dirs(), &tty) {
            return Some(TermInfo { name: "tmux".into(), can: true, mode: if front { screen_mode(&pane) } else { None }, ide_ext: None, busy });
        }
    }
    let host = host_of(r.pid);
    if let Some(f) = crate::session_ide::find(r.pid) {
        let name = if host == UNKNOWN_HOST && !f.ide.is_empty() { f.ide.clone() } else { host };
        let mode = if f.screen && front { screen_mode(&f.term) } else { None };
        let ide_ext = if f.screen { "ok" } else { crate::session_ide::why_code(f.why.as_deref()) };
        return Some(TermInfo { name, can: f.screen, mode, ide_ext: Some(ide_ext), busy });
    }
    let ide_ext = crate::session_ide::vscode_family(&host).then_some("missing");
    Some(TermInfo { name: host, can: false, mode: None, ide_ext, busy })
}

/// 넣을 터미널 — tmux 창 또는 IDE 확장 터미널
enum Target {
    Tmux(Tmux),
    Ide(crate::session_ide::IdeTerm),
}

impl Target {
    fn term(&self) -> &dyn Term {
        match self {
            Target::Tmux(t) => t,
            Target::Ide(t) => t,
        }
    }
}

/// 넣을 길이 없는 터미널의 까닭 — VS Code 계열 IDE 면 확장 설치를 안내한다
pub fn no_path_reason(host: &str) -> String {
    if crate::session_ide::vscode_family(host) {
        format!(
            "{host} 통합 터미널에는 IDE 확장이 연결돼 있지 않아 넣지 못했습니다 — PC 설정의 'IDE 확장'에서 {host}에 확장을 설치하면 그 뒤 시작한 세션부터 바로 넣습니다 · 지금은 다음 이어 실행 때 붙습니다"
        )
    } else {
        format!("{host}에서 도는 세션에는 이 앱이 입력을 넣을 길이 없습니다(tmux 안에서 실행하면 바로 넣습니다) — 다음 이어 실행 때 붙습니다")
    }
}

// ── 넣기(판정 → 지금 · 기다림 · 다음 이어 실행) ─────────────────────────────────

/// 한 번에 한 세션에만 넣는다(PC·폰·기다리던 일이 겹치지 않게)
static INJECT: Mutex<()> = Mutex::new(());
/// 쉬기를 기다리는 세션 → 넣을 칸들
static WAITING: Mutex<Option<HashMap<String, BTreeSet<String>>>> = Mutex::new(None);

/// 넣기에 필요한 DB 값(잠금 밖에서 넣으려고 미리 읽는다)
#[derive(Clone, Debug)]
pub struct Ask {
    pub sid: String,
    pub field: String,
    pub value: Option<String>,
    pub agent: Agent,
    pub on: bool,
    pub transcript: Option<PathBuf>,
}

pub fn ask(conn: &Connection, sid: &str, field: &str) -> Option<Ask> {
    let agent = crate::session_ctl::agent_of(conn, sid)?;
    let ov = crate::session_ctl::load(conn, sid);
    let value = match field {
        "mode" => ov.mode,
        "model" => ov.model,
        _ => ov.effort,
    };
    let transcript: Option<String> =
        conn.query_row("SELECT transcript_path FROM session WHERE id = ?1", params![sid], |r| r.get(0)).optional().ok().flatten().flatten();
    let transcript = transcript.map(PathBuf::from).filter(|p| p.is_file()).or_else(|| find_transcript(&crate::paths::projects_dir(), sid));
    Some(Ask { sid: sid.into(), field: field.into(), value, agent, on: enabled(conn), transcript })
}

/// 기록 파일 찾기 — `projects/<폴더>/<세션>.jsonl`(Claude Code 의 꼴)
pub fn find_transcript(projects: &Path, sid: &str) -> Option<PathBuf> {
    if !crate::channel::valid_session_id(sid) {
        return None;
    }
    std::fs::read_dir(projects).ok()?.flatten().map(|e| e.path().join(format!("{sid}.jsonl"))).find(|p| p.is_file())
}

/// 넣기 — DB 잠금 밖에서 부른다(수 초 걸릴 수 있다). 일하는 중이면 기다리는 일을 걸고 `pending`
pub fn apply(a: &Ask) -> Applied {
    apply_with(a, true)
}

fn apply_with(a: &Ask, may_wait: bool) -> Applied {
    if !a.on {
        return Applied::next("PC 설정에서 '실행 중 터미널 세션에 바로 넣기'를 꺼 둠 — 이 앱이 다음에 이어 실행할 때 붙습니다");
    }
    let Some(value) = a.value.as_deref() else {
        return Applied::next("덮어쓰기를 지웠습니다 — 실행 중인 세션은 지금 값 그대로, 다음 이어 실행부터 CLI 설정을 따릅니다");
    };
    if !crate::channel::valid_session_id(&a.sid) || !crate::session_ctl::valid(a.agent, &a.field, value) {
        return Applied::failed("넣을 수 없는 값입니다");
    }
    if a.agent == Agent::Codex {
        return codex_apply(&codex_sock(), &a.sid, &a.field, value);
    }
    let Some(reg) = reg_in(&crate::paths::registry_dir(), &a.sid) else {
        return Applied::next("꺼진 세션 — 이 앱이 다음에 이어 실행할 때 붙습니다");
    };
    if reg.background {
        return Applied::next("백그라운드 세션 — 이 앱이 다음에 이어 실행할 때 붙습니다");
    }
    if cfg!(windows) {
        return Applied::failed("Windows 터미널에는 아직 넣지 못합니다 — 다음 이어 실행 때 붙습니다");
    }
    let Some((tty, front)) = tty_of(reg.pid) else {
        return Applied::failed("세션의 터미널을 찾지 못했습니다 — 다음 이어 실행 때 붙습니다");
    };
    // tmux 창 → IDE 확장 터미널 차례(IDE 안 tmux 는 tmux 로)
    let target = match tmux_bin().and_then(|b| find_pane(&b, &tmux_sock_dirs(), &tty)) {
        Some(pane) => Target::Tmux(pane),
        None => match crate::session_ide::find(reg.pid) {
            Some(f) if f.screen => Target::Ide(f.term),
            Some(f) => {
                let host = host_of(reg.pid);
                let name = if host == UNKNOWN_HOST { f.ide.as_str() } else { host.as_str() };
                return Applied::failed(crate::session_ide::why_text(f.why.as_deref(), name));
            }
            None => return Applied::failed(no_path_reason(&host_of(reg.pid))),
        },
    };
    if !front {
        return Applied::failed("그 터미널의 앞 프로그램이 Claude Code 가 아닙니다(멈춰 둔 세션?) — 다음 이어 실행 때 붙습니다");
    }
    let busy = reg_busy(reg.waiting.as_deref(), reg.status.as_deref());
    if busy {
        if !may_wait {
            return Applied::failed("세션이 다시 일을 시작해 넣지 못했습니다 — 다음 이어 실행 때 붙습니다");
        }
        wait_then_apply(&a.sid, &a.field);
        return Applied::pending_via(
            target.term().via(),
            if reg.waiting.is_some() { "허용 확인을 기다리는 중 — 답한 뒤 세션이 쉬면 넣습니다" } else { "일하는 중 — 이 턴이 끝나 세션이 쉬면 넣습니다" },
        );
    }
    let _g = INJECT.lock().unwrap_or_else(|e| e.into_inner());
    if let Target::Tmux(pane) = &target {
        if pane.in_mode() {
            return Applied::failed("tmux 창이 복사 모드(위로 굴려 보는 중)라 넣지 않았습니다 — 다음 이어 실행 때 붙습니다");
        }
    }
    inject(target.term(), &a.field, value, a.transcript.as_deref(), &crate::paths::settings_path())
}

/// 쉬기를 기다렸다 넣는다 — 세션마다 한 일만. 넣을 때 DB 에서 그때의 덮어쓰기를 다시 읽는다
fn wait_then_apply(sid: &str, field: &str) {
    {
        let mut w = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        let map = w.get_or_insert_with(HashMap::new);
        let had = map.contains_key(sid);
        map.entry(sid.to_string()).or_default().insert(field.to_string());
        if had {
            return;
        }
    }
    let sid = sid.to_string();
    std::thread::spawn(move || {
        let start = Instant::now();
        let take = || WAITING.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&sid)).unwrap_or_default();
        let finish = |fields: BTreeSet<String>, why: Option<Applied>| {
            let Ok(conn) = crate::db::open(&crate::paths::db_path()) else { return };
            for f in fields {
                let Some(a) = ask(&conn, &sid, &f) else { continue };
                let r = why.clone().unwrap_or_else(|| apply_with(&a, false));
                record(&conn, &sid, &f, a.value.as_deref(), &r, &crate::time::now_iso());
            }
        };
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(reg) = reg_in(&crate::paths::registry_dir(), &sid) else {
                finish(take(), Some(Applied::next("세션이 끝났습니다 — 이 앱이 다음에 이어 실행할 때 붙습니다")));
                return;
            };
            if reg.waiting.is_none() && matches!(reg.status.as_deref(), Some("idle" | "shell")) {
                // 쉬는 줄 바로 뒤 — 사용자가 이어서 칠 틈을 조금 둔다
                std::thread::sleep(Duration::from_millis(600));
                finish(take(), None);
                return;
            }
            if start.elapsed() > WAIT_IDLE {
                finish(take(), Some(Applied::failed("10분 안에 세션이 쉬지 않아 넣지 못했습니다 — 다음 이어 실행 때 붙습니다")));
                return;
            }
        }
    });
}

// ── Codex: 공유 앱 서버에 thread/settings/update ─────────────────────────────────

/// 대화형 Codex 화면들이 붙는 백그라운드 앱 서버의 소켓
pub fn codex_sock() -> PathBuf {
    crate::paths::codex_dir().join("app-server-control").join("app-server-control.sock")
}

/// 칸 하나 → `thread/settings/update` 인자(값은 이미 닫힌 목록·모델 이름 형식으로 본 것)
pub fn codex_params(thread: &str, field: &str, value: &str) -> Value {
    match field {
        "mode" => {
            let t = match value {
                "read-only" => "readOnly",
                "danger-full-access" => "dangerFullAccess",
                _ => "workspaceWrite",
            };
            serde_json::json!({"threadId": thread, "sandboxPolicy": {"type": t}})
        }
        "model" => serde_json::json!({"threadId": thread, "model": value}),
        _ => serde_json::json!({"threadId": thread, "effort": value}),
    }
}

/// 앱 서버에 요청 몇 개(초기화 → 차례로) — 각 요청의 결과(`result`) 또는 오류 글. 서버가 없으면 Err(None)
#[cfg(unix)]
pub fn codex_rpc(sock: &Path, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, Option<String>> {
    use std::os::unix::net::UnixStream;
    use tungstenite::client::IntoClientRequest;
    use tungstenite::Message;
    let stream = UnixStream::connect(sock).map_err(|_| None)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let req = "ws://localhost/".into_client_request().map_err(|e| Some(e.to_string()))?;
    let (mut ws, _) = tungstenite::client::client(req, stream).map_err(|e| Some(format!("연결 실패: {e}")))?;
    fn wait(ws: &mut tungstenite::WebSocket<UnixStream>, id: u64) -> Result<Value, String> {
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            let m = ws.read().map_err(|e| e.to_string())?;
            let Message::Text(t) = m else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue; // 알림 · 다른 응답
            }
            if let Some(e) = v.get("error") {
                return Err(crate::text::clip(e.get("message").and_then(Value::as_str).unwrap_or("오류"), 160));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
        Err("응답 없음".into())
    }
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "clientInfo": {"name": "conoti-ai", "version": env!("CARGO_PKG_VERSION")}, "capabilities": {"experimentalApi": true}}});
    ws.send(Message::text(init.to_string())).map_err(|e| Some(e.to_string()))?;
    wait(&mut ws, 1).map_err(Some)?;
    ws.send(Message::text(serde_json::json!({"jsonrpc": "2.0", "method": "initialized"}).to_string())).map_err(|e| Some(e.to_string()))?;
    let mut out = Vec::new();
    for (i, (method, params)) in calls.iter().enumerate() {
        let id = 2 + i as u64;
        let m = serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if ws.send(Message::text(m.to_string())).is_err() {
            out.push(Err("보내지 못함".into()));
            break;
        }
        out.push(wait(&mut ws, id));
    }
    let _ = ws.close(None);
    Ok(out)
}

#[cfg(not(unix))]
pub fn codex_rpc(_sock: &Path, _calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, Option<String>> {
    Err(None)
}

/// 그 Codex 스레드가 앱 서버에 열려 있으면(대화형 화면이 붙어 있으면) 설정을 바꾼다 — 다음 턴부터
pub fn codex_apply(sock: &Path, thread: &str, field: &str, value: &str) -> Applied {
    const CLOSED: &str = "열린 Codex 화면이 없습니다 — 이 앱이 꺼진 스레드를 이어 실행할 때 붙습니다";
    let calls = [("thread/loaded/list", serde_json::json!({})), ("thread/settings/update", codex_params(thread, field, value))];
    // 열린 목록에 없으면(첫 쪽에 없고 다음 쪽도 없으면) 바꾸지 않는다 — 꺼진 스레드는 다음 이어 실행 때
    let listed = match codex_rpc(sock, &calls[..1]) {
        Ok(r) => match r.into_iter().next() {
            Some(Ok(v)) => {
                let ids: Vec<&str> = v["data"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                ids.contains(&thread) || !v["nextCursor"].is_null()
            }
            _ => false,
        },
        Err(None) => return Applied::next(CLOSED),
        Err(Some(e)) => return Applied::failed(format!("Codex 앱 서버에 붙지 못했습니다({e}) — 다음 이어 실행 때 붙습니다")),
    };
    if !listed {
        return Applied::next(CLOSED);
    }
    match codex_rpc(sock, &calls[1..]) {
        Ok(r) => match r.into_iter().next() {
            Some(Ok(_)) => Applied::now_via("codex-app-server", Some("Codex 는 다음 턴부터 이 값으로 돕니다".into())),
            Some(Err(e)) if e.contains("not found") => Applied::next(CLOSED),
            Some(Err(e)) => Applied::failed(format!("Codex 앱 서버가 받지 않았습니다: {e} — 다음 이어 실행 때 붙습니다")),
            None => Applied::failed("Codex 앱 서버 응답이 없습니다 — 다음 이어 실행 때 붙습니다"),
        },
        Err(None) => Applied::next(CLOSED),
        Err(Some(e)) => Applied::failed(format!("Codex 앱 서버에 붙지 못했습니다({e}) — 다음 이어 실행 때 붙습니다")),
    }
}

/// 그 Codex 스레드가 지금 앱 서버에 열려 있나(보기용)
pub fn codex_open(thread: &str) -> bool {
    match codex_rpc(&codex_sock(), &[("thread/loaded/list", serde_json::json!({}))]) {
        Ok(r) => matches!(r.first(), Some(Ok(v)) if v["data"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(thread)))),
        Err(_) => false,
    }
}

#[cfg(test)]
#[path = "session_live_tests.rs"]
mod tests;
