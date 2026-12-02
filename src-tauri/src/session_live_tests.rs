//! 실행 중 세션에 바로 넣기(`session_live`) — 화면 읽기(실측 화면 꼴) · 쓰던 글 비켜 두기/되돌리기 · 확인 창 · 모드 순환 · 기록 판정 ·
//! 새 세션 기본값 되돌리기 · 등록부 · 넣지 않는 길(설정 끔·지움·Codex·꺼진 세션). 실제 tmux·claude 로 도는 시험은 `live_e2e_*`(#[ignore] —
//! 격리 HOME·가짜 API·별도 tmux 서버를 띄운 실측 도구가 환경 변수로 부른다).

use std::cell::RefCell;

use serde_json::json;

use super::*;

/// 시험 폴더(끝나면 지움)
struct Tmp(PathBuf);
impl Tmp {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp_dir(name: &str) -> Tmp {
    let d = std::env::temp_dir().join(format!("aiinbox-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

const RULE: &str = "────────────────────────────────────────────────────────────";

/// Claude Code 2.1.296 화면 꼴(tmux `capture-pane -p -e` 실측을 줄인 것)
fn screen_of(input: &str, footer: &str, notice: &str) -> String {
    screen_top(RULE, input, footer, notice)
}

/// 윗선을 고른 화면 — 이름 붙은 세션(`/rename`)은 윗선이 이름표를 품는다
fn screen_top(top: &str, input: &str, footer: &str, notice: &str) -> String {
    let mut lines = vec!["⏺ ok".to_string(), String::new(), format!("{:>60}", notice)];
    lines.push(format!("\x1b[38;5;244m{top}\x1b[39m"));
    let mut it = input.split('\n');
    lines.push(format!("\x1b[39m❯\u{a0}{}\x1b[7m \x1b[0m", it.next().unwrap_or("")));
    for l in it {
        lines.push(format!("  {l}"));
    }
    lines.push(format!("\x1b[38;5;244m{RULE}\x1b[39m"));
    lines.push(format!("  \x1b[38;5;246m{footer}\x1b[39m"));
    lines.join("\n") + "\n\n"
}

#[test]
fn strip_ansi_removes_csi_osc_and_keeps_text() {
    assert_eq!(strip_ansi("\x1b[38;5;246mDraft restored\x1b[39m"), "Draft restored");
    assert_eq!(strip_ansi("a\x1b]0;title\x07b\x1b]8;;x\x1b\\c"), "abc");
    assert_eq!(strip_ansi("❯\u{a0}\x1b[7m \x1b[0m"), "❯\u{a0} ");
}

#[test]
fn parse_reads_input_box_mode_label_and_stash_mark() {
    let s = parse(&screen_of("", "⏸ manual mode on · ? for shortcuts · ← for agents", "◐ medium · /effort"));
    assert_eq!((s.input.as_deref(), s.mode, s.stashed, s.confirm, s.vim_cmd), (Some(""), Some("default"), false, None, false));
    let s = parse(&screen_of("draft words here", "⏸ manual mode on", "◐ medium · /effort"));
    assert_eq!(s.input.as_deref(), Some("draft words here"));
    let s = parse(&screen_of("", "⏸ manual mode on · ? for shortcuts", "◐ medium · /effort · › stashed"));
    assert!(s.stashed && s.input.as_deref() == Some(""));
    let s = parse(&screen_of("line one\nline two", "⏸ manual mode on", ""));
    assert_eq!(s.input.as_deref(), Some("line one\nline two"));
    for (label, mode) in [
        ("⏵⏵ accept edits on (shift+tab to cycle) · ← for agents", "acceptEdits"),
        ("⏸ plan mode on (shift+tab to cycle)", "plan"),
        ("⏵⏵ auto mode on (shift+tab to cycle)", "auto"),
        ("⏵⏵ bypass permissions on (shift+tab to cycle)", "bypassPermissions"),
        ("? for shortcuts", "default"),
    ] {
        assert_eq!(parse(&screen_of("", label, "")).mode, Some(mode), "{label}");
    }
    assert!(parse(&screen_of("", "-- NORMAL -- · ⏸ manual mode on", "")).vim_cmd);
    assert_eq!(parse(&screen_of("", "esc to interrupt", "")).mode, None, "이름표가 없으면 모른다");
}

/// 이름표 품은 윗선 `─`×k + " 이름 ─"(폭 100 — k = 97 − 이름 폭)
fn named_top(name: &str, width: usize) -> String {
    let w: usize = name.chars().map(|c| if ('\u{ac00}'..='\u{d7a3}').contains(&c) { 2 } else { 1 }).sum();
    format!("{} {name} ─", "─".repeat(width.saturating_sub(w + 3)))
}

/// 이름 붙은 세션(`/rename`)의 입력 칸 — 윗선이 이름표를 품어도 입력 칸·모드·쓰던 글을 읽는다(2.1.299 tmux 실측 꼴)
#[test]
fn parse_reads_the_input_box_under_a_named_top_rule() {
    let foot = "⏸ manual mode on · ? for shortcuts · ← for agents";
    // 실측 줄 그대로(제어 글 포함) — 이름 없는 윗선 · 이름 붙은 윗선
    let real = "\x1b[38;5;244m──────────────────────────────────────────────────────────────────────────────────── ctl-test-live ─";
    let raw = format!("\x1b[38;5;246m◐ medium · /effort\x1b[39m\n{real}\n\x1b[39m❯\u{a0}\x1b[7m \x1b[0m\n\x1b[38;5;244m{RULE}\n\x1b[39m  \x1b[38;5;246m{foot}\x1b[39m\n");
    let s = parse(&raw);
    assert_eq!((s.input.as_deref(), s.mode, s.confirm), (Some(""), Some("default"), None), "이름 붙은 윗선");
    assert!(ready(&s));
    assert_eq!(parse(&screen_of("", foot, "")).input.as_deref(), Some(""), "이름 없는 윗선");
    // 긴 이름 — 앞 `─` 가 10개 아래로 줄고(0 이면 공백 한 칸으로 시작) 넘치면 `…` 로 잘린다(실측: 폭 100 에서 85·90·94·95·96·97·120자)
    for n in [85, 90, 94, 95, 96, 97] {
        let top = named_top(&"z".repeat(n), 100);
        assert_eq!(parse(&screen_top(&top, "", foot, "")).input.as_deref(), Some(""), "{n}자 이름: {top}");
    }
    let cut = format!(" {}… ─", "y".repeat(96));
    assert_eq!(parse(&screen_top(&cut, "", foot, "")).input.as_deref(), Some(""), "잘린 이름");
    // 한글·공백 든 이름 · 이름 앞뒤에 `─` 여럿
    for top in [named_top("한글 세션 이름", 100), named_top("two words here", 100), "── 이름 ──".to_string(), format!("{RULE} 라벨 {RULE}")] {
        let s = parse(&screen_top(&top, "", "⏵⏵ accept edits on (shift+tab to cycle) · ← for agents", ""));
        assert_eq!((s.input.as_deref(), s.mode), (Some(""), Some("acceptEdits")), "{top}");
    }
    // 쓰던 글 있는 이름 붙은 화면 — 글·여러 줄·보관 표시·알림 줄
    let top = named_top("ctl-test-live", 100);
    let s = parse(&screen_top(&top, "hello draft words", "⏸ manual mode on", "◐ medium · /effort"));
    assert_eq!((s.input.as_deref(), s.mode), (Some("hello draft words"), Some("default")));
    assert_eq!(s.notice, "◐ medium · /effort");
    let s = parse(&screen_top(&top, "line one\n── 본문 ─\nline three", "⏸ plan mode on (shift+tab to cycle)", "› stashed"));
    assert_eq!((s.input.as_deref(), s.mode, s.stashed), (Some("line one\n── 본문 ─\nline three"), Some("plan"), true));
    // 화면 아래 줄과의 구분 — 아래 줄은 가로줄이 아니고, 아래 가로줄이 없으면(대화 중 이름표 줄만) 입력 칸이 아니다
    for foot in ["⏵⏵ accept edits on (shift+tab to cycle) · ← for agents", "  ⏸ plan mode on", "? for shortcuts"] {
        assert!(!is_rule(foot) && labelled(foot).is_none(), "{foot}");
    }
    assert!(parse(&format!("{top}\n❯\u{a0}draft\n  ⏸ manual mode on\n")).input.is_none(), "아래 가로줄 없음");
    // 앞 `─` 가 10개 못 되는 이름표 줄은 입력 칸 첫 줄 바로 위일 때만 윗선 — 대화 글 사이의 같은 꼴 줄은 가로줄로 치지 않는다
    assert!(!is_rule("── 이름 ──") && is_rule(&named_top("ctl-test-live", 100)));
    assert!(labelled("  들여쓴 본문 ─").is_none() && labelled("─────").is_none() && labelled(" ─").is_none());
    let mid = format!("⏺ ok\n── 이름 ──\n  본문\n{RULE}\n  ⏸ manual mode on\n");
    assert!(parse(&mid).input.is_none(), "이름표 줄 아래가 `❯` 가 아니면 윗선이 아니다");
    let two = format!("── 이름 ──\n  본문\n── 진짜 ─\n❯\u{a0}draft\n{RULE}\n  ⏸ manual mode on\n");
    assert_eq!(parse(&two).input.as_deref(), Some("draft"), "입력 칸 바로 위의 이름표 줄이 윗선");
}

/// "지금" 모드의 화면 근거 — 입력 칸이 보이고 확인 창이 없을 때의 이름표만(모르는 문구·이름표 없음 = 모름)
#[test]
fn screen_mode_reads_the_footer_label_only_on_an_input_screen() {
    let top = named_top("ctl-test-live", 100);
    for (foot, want) in [
        ("⏵⏵ accept edits on (shift+tab to cycle) · ← for agents", Some("acceptEdits")),
        ("⏸ plan mode on (shift+tab to cycle)", Some("plan")),
        ("⏵⏵ bypass permissions on (shift+tab to cycle)", Some("bypassPermissions")),
        ("⏵⏵ don't ask on (shift+tab to cycle)", Some("dontAsk")),
        ("⏸ manual mode on · ? for shortcuts", Some("default")),
        ("✻ thinking · esc to interrupt", None),
    ] {
        let t = FixedScreen(screen_top(&top, "", foot, ""));
        assert_eq!(screen_mode(&t), want, "{foot}");
    }
    let perm = FixedScreen(format!("⏺ ok\n{RULE}\n Bash command\n Do you want to proceed?\n ❯ 1. Yes\n Esc to cancel\n  ⏵⏵ accept edits on\n"));
    assert_eq!(screen_mode(&perm), None, "확인 창");
}

/// 화면 한 장만 보이는 터미널(읽기 시험용 — 키를 받지 않는다)
struct FixedScreen(String);
impl Term for FixedScreen {
    fn screen(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn text(&self, _s: &str) -> bool {
        false
    }
    fn key(&self, _k: &str) -> bool {
        false
    }
    fn pause(&self, _ms: u64) {}
}

/// 대화 글(모델 출력)에 모델 바꾸기 확인 꼴이 있고 그 아래 진짜 허용 확인 창이 떠 있으면 — 다른 창(Foreign)으로 읽어 키를 보내지 않는다
#[test]
fn switch_text_above_a_real_permission_dialog_is_foreign() {
    let raw = [
        "⏺ 아래처럼 보일 거예요:",
        "  Switch model?",
        "  ❯ 1. Yes, switch to opus",
        "  A PreModelSwitch hook asked you to confirm",
        "",
        "╭──────────────────────────────────────────╮",
        "│ Bash command                             │",
        "│   rm -rf ~/project/build                 │",
        "│ Do you want to proceed?                  │",
        "│ ❯ 1. Yes                                 │",
        "│   2. No, and tell Claude what to do      │",
        "╰──────────────────────────────────────────╯",
        "   Esc to cancel",
    ]
    .join("\n");
    assert_eq!(parse(&raw).confirm, Some(Confirm::Foreign));
    // 표시 하나만 있어도(끝 줄이 잘린 화면)
    assert_eq!(parse(&raw.replace("   Esc to cancel", "")).confirm, Some(Confirm::Foreign));
}

#[test]
fn parse_sees_dialogs_and_refuses_them() {
    // 모델 바꾸기 캐시 확인(실측 꼴) — 입력 칸이 가려진다
    let sw = "▔▔▔▔▔▔▔▔▔▔ ◐ medium · /effort ▔\n   Switch model?\n   Your next response will be slower and use more tokens\n   This conversation is cached for the current model.\n   ❯ 1. Yes, switch to Haiku 5.5\n     2. No, go back\n";
    let s = parse(sw);
    assert_eq!((s.confirm, s.input.as_deref()), (Some(Confirm::Yes), None));
    assert!(!ready(&s));
    let hook = sw.replace("Your next response will be slower and use more tokens", "A PreModelSwitch hook asked you to confirm");
    assert_eq!(parse(&hook).confirm, Some(Confirm::Hook));
    let no_cursor = sw.replace("❯ 1. Yes", "  1. Yes");
    assert_eq!(parse(&no_cursor).confirm, Some(Confirm::Other));
    // 허용 확인 창(실측 꼴) — 맨 위 가로줄 하나 · "❯ 1. Yes" 가 있어도 입력 칸이 아니다
    let perm = format!(
        "⏺ ok\n{RULE}\n Bash command\n echo probe\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and always allow\n   3. No\n Esc to cancel · Tab to amend\n"
    );
    let s = parse(&perm);
    assert!(s.input.is_none() && !ready(&s) && s.confirm == Some(Confirm::Foreign));
    // 입력 칸 위에 지난 말("❯ run it")과 가로줄이 있어도 허용 창 표시가 있으면 넣지 않는다
    let tricky = format!("{RULE}\n❯ run it\n{RULE}\n Do you want to proceed?\n ❯ 1. Yes\n Esc to cancel\n");
    assert!(!ready(&parse(&tricky)));
}

// ── 가짜 터미널: Claude Code 입력 칸의 실측 동작을 흉내 낸다 ──────────────────────

#[derive(Default)]
struct Fake {
    input: String,
    stash: Option<String>,
    /// 흐린 제안 글(입력 칸이 비었는데 글이 보임 — 치면 사라짐)
    ghost: Option<String>,
    cycle: Vec<&'static str>,
    mode: usize,
    /// 확인 창: None · Some(("yes"|"hook", 명령))
    dialog: Option<(&'static str, String)>,
    need_confirm: bool,
    /// Ctrl+S 가 먹지 않는 터미널(이상한 경우)
    stash_broken: bool,
    /// 글을 치자마자 허용 창이 뜬다(경합)
    dialog_on_type: bool,
    applied: Vec<String>,
    sent_prompts: Vec<String>,
    keys: Vec<String>,
    /// 입력 칸 윗선(이름 붙은 세션 — 없으면 이름 없는 가로줄)
    top: Option<String>,
}

struct FT(RefCell<Fake>);

impl FT {
    fn new(f: Fake) -> Self {
        FT(RefCell::new(f))
    }
    fn run_command(f: &mut Fake, cmd: String) {
        f.applied.push(cmd);
        if let Some(d) = f.stash.take() {
            f.input = d; // "Draft restored"
        }
    }
}

impl Term for FT {
    fn screen(&self) -> Option<String> {
        let f = self.0.borrow();
        if let Some((kind, _)) = &f.dialog {
            if *kind == "perm" {
                return Some(format!("{RULE}\n Bash command\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n Esc to cancel · Tab to amend\n"));
            }
            let why = if *kind == "hook" { "A PreModelSwitch hook asked you to confirm" } else { "Your next response will be slower" };
            return Some(format!("▔▔▔▔▔▔\n   Switch model?\n   {why}\n   ❯ 1. Yes, switch to Haiku 5.5\n     2. No, go back\n"));
        }
        let label = match f.cycle[f.mode] {
            "default" => "⏸ manual mode on · ? for shortcuts",
            "acceptEdits" => "⏵⏵ accept edits on (shift+tab to cycle)",
            "plan" => "⏸ plan mode on (shift+tab to cycle)",
            "auto" => "⏵⏵ auto mode on (shift+tab to cycle)",
            _ => "⏵⏵ bypass permissions on (shift+tab to cycle)",
        };
        let shown = if f.input.is_empty() { f.ghost.clone().unwrap_or_default() } else { f.input.clone() };
        let notice = if f.stash.is_some() { "◐ medium · › stashed" } else { "◐ medium" };
        Some(screen_top(f.top.as_deref().unwrap_or(RULE), &shown, label, notice))
    }
    fn text(&self, s: &str) -> bool {
        let mut f = self.0.borrow_mut();
        if f.dialog.is_some() {
            return true;
        }
        if f.dialog_on_type {
            f.dialog = Some(("perm", String::new()));
            return true;
        }
        f.ghost = None;
        f.input.push_str(s);
        true
    }
    fn key(&self, k: &str) -> bool {
        let mut f = self.0.borrow_mut();
        f.keys.push(k.to_string());
        match k {
            "C-s" if !f.stash_broken => {
                if !f.input.is_empty() && f.stash.is_none() {
                    f.stash = Some(std::mem::take(&mut f.input));
                } else if f.input.is_empty() {
                    if let Some(d) = f.stash.take() {
                        f.input = d;
                    }
                }
            }
            "Enter" => {
                if let Some((kind, cmd)) = f.dialog.take() {
                    match kind {
                        "yes" => Self::run_command(&mut f, cmd),
                        "perm" => f.sent_prompts.push("허용 창에서 Enter = Yes".into()),
                        _ => f.dialog = Some((kind, cmd)),
                    }
                } else if f.input.starts_with('/') {
                    let cmd = std::mem::take(&mut f.input);
                    if f.need_confirm {
                        f.dialog = Some(("yes", cmd));
                    } else {
                        Self::run_command(&mut f, cmd);
                    }
                } else if !f.input.is_empty() {
                    let p = std::mem::take(&mut f.input);
                    f.sent_prompts.push(p);
                }
            }
            "Escape" => {
                if f.dialog.take().is_some() {
                    if let Some(d) = f.stash.take() {
                        f.input = d;
                    }
                }
            }
            "BSpace" => {
                f.input.pop();
            }
            "BTab" if f.dialog.is_none() => {
                f.mode = (f.mode + 1) % f.cycle.len();
            }
            _ => {}
        }
        true
    }
    fn pause(&self, _ms: u64) {}
}

const CYCLE: [&str; 4] = ["default", "acceptEdits", "plan", "auto"];
const CYCLE_BYPASS: [&str; 5] = ["default", "acceptEdits", "plan", "bypassPermissions", "auto"];

fn fake(input: &str) -> FT {
    FT::new(Fake { input: input.into(), cycle: CYCLE.to_vec(), ..Default::default() })
}

fn done(t: &FT) -> impl Fn() -> Option<Result<(), String>> + '_ {
    move || (!t.0.borrow().applied.is_empty()).then_some(Ok(()))
}

#[test]
fn command_on_empty_input_is_typed_and_entered() {
    let t = fake("");
    assert_eq!(run_cmd(&t, "/model haiku", &done(&t)), Ok(None));
    let f = t.0.borrow();
    assert_eq!((f.applied.clone(), f.sent_prompts.len(), f.input.as_str()), (vec!["/model haiku".to_string()], 0, ""));
}

#[test]
fn draft_is_stashed_then_restored_after_the_command() {
    let t = fake("draft words here");
    assert_eq!(run_cmd(&t, "/effort low", &done(&t)), Ok(None));
    let f = t.0.borrow();
    assert_eq!(f.applied, vec!["/effort low".to_string()]);
    assert_eq!((f.input.as_str(), f.stash.is_none(), f.sent_prompts.len()), ("draft words here", true, 0), "쓰던 글이 그대로 돌아온다");
    let t = fake("line one\nline two");
    assert!(run_cmd(&t, "/effort low", &done(&t)).is_ok());
    assert_eq!(t.0.borrow().input, "line one\nline two");
}

/// 이름 붙은 세션(`/rename ctl-test-live` · 한글 · 앞 `─` 가 0개가 되는 긴 이름) — 명령 넣기(쓰던 글 비켜 두기·되돌리기)와 모드 순환이 된다
#[test]
fn a_named_session_gets_commands_and_mode_changes() {
    let long = "z".repeat(97);
    for name in ["ctl-test-live", "한글 세션 이름", long.as_str()] {
        let top = Some(named_top(name, 100));
        let t = FT::new(Fake { input: "draft words".into(), cycle: CYCLE.to_vec(), top: top.clone(), ..Default::default() });
        assert_eq!(run_cmd(&t, "/model haiku", &done(&t)), Ok(None), "{name}");
        assert_eq!((t.0.borrow().applied.clone(), t.0.borrow().input.clone()), (vec!["/model haiku".to_string()], "draft words".to_string()));
        let t = FT::new(Fake { cycle: CYCLE.to_vec(), top, ..Default::default() });
        assert_eq!(cycle_mode(&t, "plan"), Ok(()), "{name}");
        assert_eq!(t.0.borrow().cycle[t.0.borrow().mode], "plan");
    }
}

#[test]
fn draft_plus_existing_stash_is_left_alone() {
    let t = FT::new(Fake { input: "now typing".into(), stash: Some("kept".into()), cycle: CYCLE.to_vec(), ..Default::default() });
    assert!(run_cmd(&t, "/model haiku", &done(&t)).unwrap_err().contains("둘 다"));
    let f = t.0.borrow();
    assert_eq!((f.input.as_str(), f.stash.as_deref(), f.keys.len(), f.applied.len()), ("now typing", Some("kept"), 0, 0), "키를 하나도 보내지 않는다");
}

#[test]
fn ghost_suggestion_is_replaced_by_typing() {
    let t = FT::new(Fake { ghost: Some("commit this".into()), cycle: CYCLE.to_vec(), ..Default::default() });
    assert_eq!(run_cmd(&t, "/model haiku", &done(&t)), Ok(None));
    assert_eq!(t.0.borrow().applied, vec!["/model haiku".to_string()]);
}

#[test]
fn text_glued_to_a_draft_is_erased_and_nothing_is_sent() {
    // Ctrl+S 가 먹지 않아 친 명령이 쓰던 글 뒤에 붙는 경우 — Enter 를 보내지 않고 친 만큼 지운다
    let t = FT::new(Fake { input: "my draft".into(), stash_broken: true, cycle: CYCLE.to_vec(), ..Default::default() });
    assert!(run_cmd(&t, "/model haiku", &done(&t)).is_err());
    let f = t.0.borrow();
    assert_eq!((f.input.as_str(), f.sent_prompts.len(), f.applied.len()), ("my draft", 0, 0));
    assert!(!f.keys.iter().any(|k| k == "Enter"));
}

#[test]
fn a_dialog_that_appears_while_typing_gets_no_enter() {
    let t = FT::new(Fake { dialog_on_type: true, cycle: CYCLE.to_vec(), ..Default::default() });
    assert!(run_cmd(&t, "/model opus[1m]", &done(&t)).is_err());
    let f = t.0.borrow();
    assert!(f.sent_prompts.is_empty() && !f.keys.iter().any(|k| k == "Enter" || k == "BSpace"), "{:?}", f.keys);
}

#[test]
fn cache_confirm_gets_yes_but_a_hook_confirm_is_closed() {
    let t = FT::new(Fake { need_confirm: true, input: "draft".into(), cycle: CYCLE.to_vec(), ..Default::default() });
    assert_eq!(run_cmd(&t, "/model haiku", &done(&t)), Ok(None));
    assert_eq!((t.0.borrow().applied.len(), t.0.borrow().input.as_str()), (1, "draft"));
    // 훅이 요구한 확인 — 가짜 터미널은 Enter 를 무시하고 창을 남긴다. 대신 답하지 않고 Escape
    struct HookTerm(FT);
    impl Term for HookTerm {
        fn screen(&self) -> Option<String> {
            self.0.screen()
        }
        fn text(&self, s: &str) -> bool {
            self.0.text(s)
        }
        fn key(&self, k: &str) -> bool {
            let r = self.0.key(k);
            let mut f = self.0 .0.borrow_mut();
            if let Some(("yes", c)) = f.dialog.clone() {
                f.dialog = Some(("hook", c));
            }
            r
        }
        fn pause(&self, _ms: u64) {}
    }
    let h = HookTerm(FT::new(Fake { need_confirm: true, cycle: CYCLE.to_vec(), ..Default::default() }));
    let never = || None;
    assert!(run_cmd(&h, "/model haiku", &never).unwrap_err().contains("PreModelSwitch"));
    let f = h.0 .0.borrow();
    assert!(f.dialog.is_none() && f.applied.is_empty() && f.keys.last().map(String::as_str) == Some("Escape"));
}

#[test]
fn mode_cycles_to_the_target_and_reports_modes_outside_the_cycle() {
    let t = fake("keep");
    assert_eq!(cycle_mode(&t, "plan"), Ok(()));
    assert_eq!((t.0.borrow().cycle[t.0.borrow().mode], t.0.borrow().input.as_str()), ("plan", "keep"), "쓰던 글은 그대로");
    assert_eq!(cycle_mode(&t, "plan"), Ok(()), "이미 그 모드");
    assert_eq!(cycle_mode(&t, "default"), Ok(()));
    let before = t.0.borrow().mode;
    assert!(cycle_mode(&t, "dontAsk").unwrap_err().contains("순환에 없는"));
    assert_eq!(t.0.borrow().mode, before, "한 바퀴 돌아 원래 모드로");
    assert!(cycle_mode(&t, "bypassPermissions").is_err(), "bypass 를 허용하지 않고 시작한 세션");
    let b = FT::new(Fake { cycle: CYCLE_BYPASS.to_vec(), mode: 2, ..Default::default() });
    assert_eq!(cycle_mode(&b, "bypassPermissions"), Ok(()));
    assert_eq!(cycle_mode(&b, "default"), Ok(()));
}

#[test]
fn transcript_verdict_reads_only_what_was_appended() {
    let dir = tmp_dir("transcript");
    let p = dir.path().join("t.jsonl");
    std::fs::write(&p, "{\"x\":\"<local-command-stdout>Set model to Old</local-command-stdout>\"}\n").unwrap();
    let from = file_len(&p);
    assert_eq!(transcript_verdict(&p, from, "model"), None, "앞에 있던 결과는 보지 않는다");
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    use std::io::Write;
    writeln!(f, "{{\"x\":\"<local-command-stdout>Set model to Haiku 5.5 and saved as your default for new sessions</local-command-stdout>\"}}").unwrap();
    assert_eq!(transcript_verdict(&p, from, "model"), Some(Ok(())));
    assert_eq!(transcript_verdict(&p, from, "effort"), None);
    let from = file_len(&p);
    writeln!(f, "{{\"x\":\"Invalid argument: ultra. Valid options are: low, medium\"}}").unwrap();
    assert!(transcript_verdict(&p, from, "effort").unwrap().unwrap_err().contains("Invalid argument"));
}

#[test]
fn settings_restore_puts_back_only_model_and_model_settings() {
    let dir = tmp_dir("settings");
    let p = dir.path().join("settings.json");
    std::fs::write(&p, serde_json::to_string_pretty(&json!({"hooks": {"Stop": []}, "model": "opus", "theme": "dark"})).unwrap()).unwrap();
    let before = snap(&p).unwrap();
    // Claude Code 가 /model · /effort 로 저장한 꼴(실측)
    std::fs::write(
        &p,
        serde_json::to_string_pretty(&json!({"hooks": {"Stop": []}, "model": "haiku", "theme": "dark", "modelSettings": {"claude-haiku-5-5": {"effortLevel": "low"}}}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(restore(&p, &before), Ok(true));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v, json!({"hooks": {"Stop": []}, "model": "opus", "theme": "dark"}));
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["hooks", "model", "theme"], "키 순서 그대로");
    assert_eq!(restore(&p, &before), Ok(false), "같으면 쓰지 않는다");
    // 없던 파일 — 넣기 전에 없었으면 넣은 뒤 생긴 두 칸을 뺀다
    let q = dir.path().join("none.json");
    let b2 = snap(&q).unwrap();
    std::fs::write(&q, "{\"model\": \"haiku\", \"x\": 1}").unwrap();
    assert_eq!(restore(&q, &b2), Ok(true));
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&q).unwrap()).unwrap(), json!({"x": 1}));
}

#[test]
fn registry_entry_is_found_only_for_a_live_pid() {
    let dir = tmp_dir("registry");
    let sid = "5c5c5c5c-0000-4000-8000-00000000aaaa";
    let me = std::process::id() as i64;
    std::fs::write(dir.path().join("1.json"), json!({"pid": me, "sessionId": sid, "kind": "interactive", "status": "idle"}).to_string()).unwrap();
    assert_eq!(reg_in(dir.path(), sid), Some(Reg { pid: me, background: false, status: Some("idle".into()), waiting: None }));
    std::fs::write(dir.path().join("1.json"), json!({"pid": me, "sessionId": sid, "kind": "bg", "status": "waiting", "waitingFor": "permission prompt"}).to_string())
        .unwrap();
    let r = reg_in(dir.path(), sid).unwrap();
    assert!(r.background && r.waiting.as_deref() == Some("permission prompt"));
    std::fs::write(dir.path().join("1.json"), json!({"pid": 999_999_999i64, "sessionId": sid}).to_string()).unwrap();
    assert_eq!(reg_in(dir.path(), sid), None, "죽은 PID");
}

#[test]
fn host_names_from_process_names() {
    assert_eq!(host_name("Cursor Helper: terminal pty-host"), Some("Cursor"));
    assert_eq!(host_name("/Applications/Cursor.app/Contents/MacOS/Cursor"), Some("Cursor"));
    assert_eq!(host_name("/opt/homebrew/bin/tmux"), Some("tmux"));
    assert_eq!(host_name("/Applications/iTerm.app/Contents/MacOS/iTerm2"), Some("iTerm2"));
    assert_eq!(host_name("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"), Some("Terminal"));
    assert_eq!(host_name("Code Helper"), Some("VS Code"));
    assert_eq!(host_name("/bin/zsh"), None);
    assert_eq!(host_name("login"), None);
}

#[test]
fn nothing_is_typed_when_off_cleared_codex_or_ended() {
    let base = Ask {
        sid: "5c5c5c5c-0000-4000-8000-00000000bbbb".into(),
        field: "model".into(),
        value: Some("haiku".into()),
        agent: Agent::Claude,
        on: true,
        transcript: None,
    };
    assert_eq!(apply(&Ask { on: false, ..base.clone() }).applied, "next_resume");
    assert_eq!(apply(&Ask { value: None, ..base.clone() }).applied, "next_resume");
    assert_eq!(apply(&Ask { agent: Agent::Codex, value: Some("gpt-5.5".into()), ..base.clone() }).applied, "next_resume");
    // 등록부에 없는 세션(시험 HOME) = 꺼진 세션
    let r = apply(&base);
    assert_eq!((r.applied, r.reason.as_deref().is_some_and(|x| x.contains("꺼진"))), ("next_resume", true));
    // 닫힌 목록 밖 값은 터미널을 찾기 전에 막는다
    assert_eq!(apply(&Ask { field: "effort".into(), value: Some("ultra".into()), ..base.clone() }).applied, "failed");
    assert_eq!(apply(&Ask { field: "model".into(), value: Some("x\ny".into()), ..base }).applied, "failed");
}

#[test]
fn setting_is_on_by_default_and_whitelisted() {
    let c = Connection::open_in_memory().unwrap();
    crate::db::migrate(&c).unwrap();
    assert!(enabled(&c));
    crate::db::set_meta(&c, "setting.ctl_live", "0").unwrap();
    assert!(!enabled(&c));
    assert_eq!(setting_ok(SETTING, 1), Some(true));
    assert_eq!(setting_ok(SETTING, 3), Some(false));
    assert_eq!(setting_ok("ctl_phone", 1), None);
    // 마지막 결과는 칸·값 이름·결과·까닭·시각만
    record(&c, "5c5c5c5c-0000-4000-8000-00000000cccc", "effort", Some("high"), &Applied::now(None), "2026-10-13T00:00:00Z");
    let l = last(&c, "5c5c5c5c-0000-4000-8000-00000000cccc").unwrap();
    assert_eq!((l.field.as_str(), l.value.as_deref(), l.applied.as_str(), l.reason), ("effort", Some("high"), "now", None));
    // 기다림 상한을 넘긴 pending(앱이 다시 켜져 기다리는 일이 사라짐)은 failed 로 읽는다
    let s = "5c5c5c5c-0000-4000-8000-00000000eeee";
    record(&c, s, "model", Some("haiku"), &Applied::pending("일하는 중"), "2026-10-13T00:00:00Z");
    assert_eq!(last(&c, s).unwrap().applied, "failed");
    record(&c, s, "model", Some("haiku"), &Applied::pending("일하는 중"), &crate::time::now_iso());
    assert_eq!(last(&c, s).unwrap().applied, "pending");
}

// ── 실측 도구가 부르는 시험(실제 tmux · 실제 claude — 격리 HOME · 가짜 API) ─────────

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// CONOTI_LIVE_SOCK · CONOTI_LIVE_TTY · CONOTI_LIVE_FIELD · CONOTI_LIVE_VALUE · CONOTI_LIVE_SETTINGS · (CONOTI_LIVE_TRANSCRIPT)
#[test]
#[ignore]
fn live_e2e_inject_into_real_tmux_pane() {
    let (Some(sock), Some(tty), Some(field), Some(value), Some(settings)) =
        (env("CONOTI_LIVE_SOCK"), env("CONOTI_LIVE_TTY"), env("CONOTI_LIVE_FIELD"), env("CONOTI_LIVE_VALUE"), env("CONOTI_LIVE_SETTINGS"))
    else {
        eprintln!("실측 도구 환경 변수가 없어 건너뜀");
        return;
    };
    let bin = tmux_bin().expect("tmux");
    let sock = PathBuf::from(sock);
    let pane = find_pane(&bin, &[sock.parent().unwrap().to_path_buf()], &tty).expect("tty 로 tmux 창 찾기");
    assert!(!pane.in_mode());
    let transcript = env("CONOTI_LIVE_TRANSCRIPT").map(PathBuf::from);
    let r = inject(&pane, &field, &value, transcript.as_deref(), Path::new(&settings));
    println!("LIVE_RESULT {}", serde_json::to_string(&r).unwrap());
}

/// 앱이 실제로 쓰는 길 전체(등록부 → 터미널 → tmux 창 → 쉬는지 → 넣기 · 일하는 중이면 기다렸다 넣기). 시험 데이터 폴더의 DB 에 세션 행을 만든다.
/// CONOTI_LIVE_CLAUDE_DIR(격리 HOME 의 .claude) · CONOTI_LIVE_SID · CONOTI_LIVE_FIELD · CONOTI_LIVE_VALUE · (CONOTI_LIVE_TRANSCRIPT)
#[test]
#[ignore]
fn live_e2e_apply_full_path() {
    let (Some(dir), Some(sid), Some(field), Some(value)) = (env("CONOTI_LIVE_CLAUDE_DIR"), env("CONOTI_LIVE_SID"), env("CONOTI_LIVE_FIELD"), env("CONOTI_LIVE_VALUE"))
    else {
        eprintln!("실측 도구 환경 변수가 없어 건너뜀");
        return;
    };
    std::env::set_var("CLAUDE_CONFIG_DIR", &dir);
    let conn = crate::db::open(&crate::paths::db_path()).unwrap();
    crate::db::migrate(&conn).unwrap();
    conn.execute("INSERT OR IGNORE INTO session (id, project_dir, agent) VALUES (?1, '/w/e2e', 'claude')", params![sid]).unwrap();
    if let Some(t) = env("CONOTI_LIVE_TRANSCRIPT") {
        conn.execute("UPDATE session SET transcript_path = ?2 WHERE id = ?1", params![sid, t]).unwrap();
    }
    crate::session_ctl::set(&conn, &sid, &field, Some(&value), "desktop", "session", &crate::time::now_iso()).unwrap();
    println!("LIVE_TERM {:?}", term_of(&sid));
    let a = ask(&conn, &sid, &field).unwrap();
    let r = apply(&a);
    record(&conn, &sid, &field, a.value.as_deref(), &r, &crate::time::now_iso());
    println!("LIVE_FIRST {}", serde_json::to_string(&r).unwrap());
    if r.applied == "pending" {
        let end = Instant::now() + Duration::from_secs(90);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(500));
            if let Some(l) = last(&conn, &sid).filter(|l| l.applied != "pending") {
                println!("LIVE_FINAL {}", serde_json::to_string(&l).unwrap());
                return;
            }
        }
        println!("LIVE_FINAL timeout");
    }
}

#[test]
fn codex_settings_params_map_the_three_fields() {
    let t = "019a0000-0000-7000-8000-000000000001";
    assert_eq!(codex_params(t, "model", "gpt-6-luna"), json!({"threadId": t, "model": "gpt-6-luna"}));
    assert_eq!(codex_params(t, "effort", "low"), json!({"threadId": t, "effort": "low"}));
    assert_eq!(codex_params(t, "mode", "read-only"), json!({"threadId": t, "sandboxPolicy": {"type": "readOnly"}}));
    assert_eq!(codex_params(t, "mode", "workspace-write"), json!({"threadId": t, "sandboxPolicy": {"type": "workspaceWrite"}}));
    assert_eq!(codex_params(t, "mode", "danger-full-access"), json!({"threadId": t, "sandboxPolicy": {"type": "dangerFullAccess"}}));
    // 서버가 없으면(대화형 화면이 하나도 없으면) 다음 이어 실행 때
    let r = codex_apply(Path::new("/nonexistent/app-server-control.sock"), t, "model", "gpt-6-luna");
    assert_eq!(r.applied, "next_resume");
}

/// 격리 CODEX_HOME 의 앱 서버(실측 도구가 띄움): CONOTI_CODEX_SOCK · CONOTI_CODEX_THREAD · CONOTI_LIVE_FIELD · CONOTI_LIVE_VALUE
#[test]
#[ignore]
fn live_e2e_codex_app_server() {
    let (Some(sock), Some(thread), Some(field), Some(value)) = (env("CONOTI_CODEX_SOCK"), env("CONOTI_CODEX_THREAD"), env("CONOTI_LIVE_FIELD"), env("CONOTI_LIVE_VALUE")) else {
        eprintln!("실측 도구 환경 변수가 없어 건너뜀");
        return;
    };
    let r = codex_apply(Path::new(&sock), &thread, &field, &value);
    println!("LIVE_RESULT {}", serde_json::to_string(&r).unwrap());
    let none = codex_apply(Path::new(&sock), "019a0000-0000-7000-8000-00000000dead", &field, &value);
    println!("LIVE_UNKNOWN {}", serde_json::to_string(&none).unwrap());
}

#[test]
fn a_permission_dialog_after_enter_gets_no_key_at_all() {
    // 명령을 보낸 바로 뒤 허용 확인 창이 뜨면(경합) Enter·Escape 모두 보내지 않는다(Enter = Yes · Escape = 거부)
    struct PermAfterEnter(FT);
    impl Term for PermAfterEnter {
        fn screen(&self) -> Option<String> {
            self.0.screen()
        }
        fn text(&self, s: &str) -> bool {
            self.0.text(s)
        }
        fn key(&self, k: &str) -> bool {
            let r = self.0.key(k);
            if k == "Enter" {
                self.0 .0.borrow_mut().dialog = Some(("perm", String::new()));
            }
            r
        }
        fn pause(&self, _ms: u64) {}
    }
    let t = PermAfterEnter(FT::new(Fake { cycle: CYCLE.to_vec(), ..Default::default() }));
    let never = || None;
    assert!(run_cmd(&t, "/effort low", &never).unwrap_err().contains("다른 창"));
    let f = t.0 .0.borrow();
    assert_eq!(f.keys, vec!["Enter".to_string()], "명령의 Enter 하나뿐");
    assert!(f.sent_prompts.is_empty());
}

#[test]
fn transcript_is_found_under_projects_when_the_db_has_none() {
    let dir = tmp_dir("projects");
    let sid = "5c5c5c5c-0000-4000-8000-00000000dddd";
    std::fs::create_dir_all(dir.path().join("-w-app")).unwrap();
    assert_eq!(find_transcript(dir.path(), sid), None);
    std::fs::write(dir.path().join("-w-app").join(format!("{sid}.jsonl")), "{}\n").unwrap();
    assert_eq!(find_transcript(dir.path(), sid), Some(dir.path().join("-w-app").join(format!("{sid}.jsonl"))));
    assert_eq!(find_transcript(dir.path(), "../x"), None);
}

/// 터미널 세션이 일하는 중인가 — 바로 넣기(`apply_with`)와 칩 문구(`term_of` → `CtlView.live_wait`)가 같은 판정을 쓴다.
/// 쉬는 중(idle·shell)이고 허용 확인 대기가 없을 때만 지금 넣고, 그 밖(busy·모름·확인 대기)은 쉴 때까지 기다린다
#[test]
fn reg_busy_matches_apply_wait() {
    assert!(!reg_busy(None, Some("idle")));
    assert!(!reg_busy(None, Some("shell")));
    assert!(reg_busy(None, Some("busy")));
    assert!(reg_busy(None, None), "상태를 모르면 기다린다(apply 와 같게)");
    assert!(reg_busy(Some("permission"), Some("idle")), "허용 확인 대기는 일하는 중");
    let src = include_str!("session_live.rs");
    assert!(src.contains("let busy = reg_busy(reg.waiting.as_deref(), reg.status.as_deref());"), "apply_with 가 같은 판정");
    assert!(src.contains("let busy = reg_busy(r.waiting.as_deref(), r.status.as_deref());"), "term_of 가 같은 판정");
}
