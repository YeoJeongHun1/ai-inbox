//! 응답 대기 요청 — 허용 확인(yes/no) · 선택 질문 · 자유 입력 설문을 **데스크톱 앱에서** 답한다(0.12.0). 0.14.0 부터 설정을 켠 기기 관리 권한 폰도
//! 허용 확인·질문 도구에 답한다(`relay::perm_rpc` — 같은 `answer_by` · 같은 응답 파일, RELAY §4-11). 기본 꺼짐.
//!
//! 두 갈래(설계 PROMPT-RESPONSE-PLAN §0-2):
//! - **본문 출처(`source='text'`)**: 끝난 응답 끝의 선택지·설문(화면 `src/turncard.ts` `promptOf` 가 찾는다)에 카드에서 고르고 쓴 답을
//!   **구조화된 글 한 개**(`compose_answer`)로 기존 답장 경로(`conoti::accept_desktop`)에 넣는다 — 새 전달 장치가 없다.
//! - **훅 출처(`source='hook'`)**: `ai-inbox permit`(PermissionRequest 훅, `prompt_hook.rs`)이 확인 창이 뜨는 순간 요청 파일
//!   `prompts/<id>.req.json` 을 쓰고 기다린다. 앱은 그 파일을 대기열(`prompt` 표, v16)로 보이고, 사람이 누르면 응답 파일을 쓴다(`answer`).
//!   답이 없거나 · 앱이 꺼져 있거나 · 시간이 지나거나 · 터미널에서 먼저 답하면 훅은 **아무것도 출력하지 않고** 끝나 기존 확인 창이 그대로 뜬다 —
//!   **자동 허용 경로는 없다**(허용 출력은 사람이 누른 응답 파일 + nonce·digest 일치일 때만, `prompt_hook::decide`).
//!
//! 민감 칸: 설문 칸에 "민감"(`SECRET_MARK`)을 붙이면 세션에 넣는 글에는 값이 그대로 가고(그게 목적), 이 앱의 DB·화면·목록·알림에서는
//! `mask_secrets` 로 가린다 — 보낸 말 줄(`conoti_reply.text`)은 전달이 끝나는 즉시(`scrub_sent`), 대화 기록에서 읽은 요청(`turn.prompt_text`)은
//! 수집 때(`ingest::inbox_or`). 세션 기록(대화 기록 파일)과 모델에는 남는다(화면에 한 줄 고지).
//! 🚨 글 짓기·가림·민감 낱말 규칙은 TS `src/prompt.ts` 와 글자 단위로 같아야 한다 — 공용 시험값 `tests/fixtures/prompt_vectors.json`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{db, paths, time};

// ── 본문 출처: 답 글 짓기 · 민감 칸 가림(TS `src/prompt.ts` 와 같다) ─────────────

/// 답 글의 첫 줄 — 가림(`mask_secrets`)은 이 줄 뒤에서만 일한다
pub const ANSWER_HEAD: &str = "질문에 답합니다.";
/// 민감 칸 질문 줄 끝의 표시
pub const SECRET_MARK: &str = "[민감]";
/// 가린 답 줄의 값
pub const SECRET_MASKED: &str = "●●●● (민감 — 이 앱에는 남기지 않음)";
/// 민감 칸이 하나라도 있으면 맨 끝에 붙는 부탁(모델이 답에 값을 되풀이하지 않게)
pub const SECRET_NOTE: &str = "※ [민감] 표시한 답은 응답에 다시 옮겨 적지 말아 주세요.";
pub const NO_ANSWER: &str = "(답 안 함)";
/// 선택지 밖 직접 입력 앞머리
pub const OTHER: &str = "기타: ";
const ARROW: &str = "   → ";
const CONT: &str = "     ";
pub const MAX_QUESTIONS: usize = 12;
pub const MAX_OPTIONS: usize = 12;
/// 답 한 칸 상한(글자) — 합계는 `conoti::MAX_REPLY_CHARS`
pub const MAX_ANSWER: usize = 2000;
const Q_CLIP: usize = 300;
const OPTION_MAX: usize = 300;

/// 공백으로 보는 글자 — TS 와 같은 집합(언어마다 `trim`·`\s` 의 뜻이 달라 직접 정한다)
const WS: &[char] = &[' ', '\t', '\n', '\r', '\u{0B}', '\u{0C}', '\u{A0}', '\u{3000}'];

fn one_line(s: &str) -> String {
    s.split(|c| WS.contains(&c)).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n - 1).collect();
        out.push('…');
        out
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QKind {
    Single,
    Multi,
    Text,
}

/// 카드의 질문 하나(화면이 응답 글에서 뽑은 것 — 문구는 원문 발췌)
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub text: String,
    pub kind: QKind,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
}

/// 질문 하나의 답 — 고른 선택지 · 직접 입력(기타) · 글 · 답 안 함
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default)]
    pub choice: Vec<String>,
    #[serde(default)]
    pub other: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub skip: bool,
}

/// 답 칸의 값(한 줄 또는 여러 줄). 비면 빈 글
fn value_of(q: &Question, a: &Answer) -> String {
    if a.skip {
        return String::new();
    }
    match q.kind {
        QKind::Single | QKind::Multi => {
            // 선택지 순서대로(누른 순서가 아니라) — 같은 답이 늘 같은 글
            let mut parts: Vec<String> = q.options.iter().filter(|o| a.choice.contains(o)).map(|o| one_line(o)).collect();
            let other = one_line(a.other.as_deref().unwrap_or(""));
            if !other.is_empty() {
                parts.push(format!("{OTHER}{other}"));
            }
            parts.join(", ")
        }
        QKind::Text => a.text.clone().unwrap_or_default(),
    }
}

/// 답 값의 줄 — 줄 끝 공백을 떼고 빈 줄은 뺀다(들여쓰기는 그대로)
fn answer_lines(v: &str) -> Vec<String> {
    v.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|l| l.trim_end_matches(WS).to_string())
        .filter(|l| !l.trim_start_matches(WS).is_empty())
        .collect()
}

/// 세션에 넣을 답 글(머리말·답장 줄은 전달 때 붙는다):
/// ```text
/// 질문에 답합니다.
/// 1. 직전 연봉은 얼마인가요? [민감]
///    → 4,800만 원
/// 2. 퇴사 이유는?
///    → (답 안 함)
///
/// ※ [민감] 표시한 답은 응답에 다시 옮겨 적지 말아 주세요.
/// ```
pub fn compose_answer(questions: &[Question], answers: &[Answer]) -> String {
    let mut out = vec![ANSWER_HEAD.to_string()];
    for (i, q) in questions.iter().enumerate() {
        let empty = Answer::default();
        let a = answers.get(i).unwrap_or(&empty);
        let mut line = format!("{}. {}", i + 1, clip(&one_line(&q.text), Q_CLIP));
        if q.secret {
            line.push(' ');
            line.push_str(SECRET_MARK);
        }
        out.push(line);
        let mut ls = answer_lines(&value_of(q, a));
        if ls.is_empty() {
            ls.push(NO_ANSWER.to_string());
        }
        for (k, l) in ls.iter().enumerate() {
            out.push(format!("{}{l}", if k == 0 { ARROW } else { CONT }));
        }
    }
    if questions.iter().any(|q| q.secret) {
        out.push(String::new());
        out.push(SECRET_NOTE.to_string());
    }
    out.join("\n")
}

/// `N. ` 으로 시작하는 질문 줄인가(1~2자리)
fn is_question_line(l: &str) -> bool {
    let b = l.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    (1..=2).contains(&digits) && b.get(digits) == Some(&b'.') && b.get(digits + 1) == Some(&b' ')
}

/// 민감 칸 값을 가린다 — 답 글 머리(`ANSWER_HEAD`) 뒤의 `[민감]` 질문 아래 답 줄들을 한 줄(`SECRET_MASKED`)로. 다른 글은 그대로.
/// 두 번 가려도 같다. 답 줄은 늘 들여 써 있어(`ARROW`·`CONT`) 답 글이 질문 줄을 흉내 낼 수 없다
pub fn mask_secrets(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(start) = lines.iter().position(|l| *l == ANSWER_HEAD) else { return text.to_string() };
    let mark = format!(" {SECRET_MARK}");
    let mut out: Vec<String> = lines[..=start].iter().map(|l| l.to_string()).collect();
    let (mut masking, mut emitted) = (false, false);
    for l in &lines[start + 1..] {
        if masking && (l.starts_with(ARROW) || l.starts_with(CONT)) {
            if !emitted {
                out.push(format!("{ARROW}{SECRET_MASKED}"));
                emitted = true;
            }
            continue;
        }
        masking = is_question_line(l) && l.ends_with(&mark);
        emitted = false;
        out.push(l.to_string());
    }
    out.join("\n")
}

/// 민감해 보이는 질문인가 — 기본으로 "민감"을 켤 칸(사용자가 끌 수 있다). 대소문자는 ASCII 만 접는다(TS 와 같게)
const SENSITIVE_PLAIN: &[&str] = &[
    "연봉", "급여", "월급", "소득", "계좌", "카드번호", "카드 번호", "비밀번호", "비번", "주민", "여권", "전화번호", "휴대폰", "핸드폰", "생년월일",
    "인증번호", "보안코드", "보안 코드", "신분증", "운전면허", "토큰", "api 키", "api키", "시크릿", "패스워드", "password", "passcode", "passphrase", "api key",
    "apikey", "api_key", "salary", "account number", "bank account", "credit card", "card number", "social security", "phone number",
    "date of birth",
];
/// 앞뒤가 영문·숫자·`_` 가 아닐 때만 — "pin" 이 "spinner" 에 걸리지 않게
const SENSITIVE_WORDS: &[&str] = &["pin", "otp", "ssn", "cvv", "cvc", "iban", "token", "secret", "pw"];

pub fn is_sensitive(text: &str) -> bool {
    let t = one_line(&text.to_ascii_lowercase());
    SENSITIVE_PLAIN.iter().any(|k| t.contains(k)) || SENSITIVE_WORDS.iter().any(|w| has_word(&t, w)) || has_cipher_word(&t)
}

/// "암호"(비밀번호라는 뜻) — 바로 뒤가 '화'·'학'인 "암호화"·"암호학"(기술 이름)은 빼고
fn has_cipher_word(t: &str) -> bool {
    t.match_indices("암호").any(|(i, m)| !matches!(t[i + m.len()..].chars().next(), Some('화' | '학')))
}

fn has_word(t: &str, w: &str) -> bool {
    let b = t.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut from = 0;
    while let Some(p) = t[from..].find(w) {
        let s = from + p;
        let e = s + w.len();
        if (s == 0 || !word(b[s - 1])) && (e == b.len() || !word(b[e])) {
            return true;
        }
        from = s + 1; // w 는 ASCII 라 s+1 은 글자 경계
    }
    false
}

/// 보내기 전 검사 — 질문·답 수 · 선택지 · 필수 · 길이 · 제어 문자. 통과하면 지은 글(`compose_answer`)
pub fn check_and_compose(questions: &[Question], answers: &[Answer]) -> Result<String, String> {
    if questions.is_empty() || questions.len() > MAX_QUESTIONS {
        return Err(format!("질문은 1~{MAX_QUESTIONS}개여야 합니다"));
    }
    if answers.len() != questions.len() {
        return Err("질문과 답의 수가 맞지 않습니다".into());
    }
    let ctrl = |s: &str| s.chars().any(|c| c.is_control() && c != '\n' && c != '\t');
    for (i, (q, a)) in questions.iter().zip(answers).enumerate() {
        let n = i + 1;
        if q.text.trim().is_empty() || ctrl(&q.text) {
            return Err(format!("{n}번 질문 문구가 비었거나 제어 문자가 있습니다"));
        }
        if q.options.len() > MAX_OPTIONS || q.options.iter().any(|o| o.trim().is_empty() || o.chars().count() > OPTION_MAX || ctrl(o)) {
            return Err(format!("{n}번 질문의 선택지가 올바르지 않습니다"));
        }
        let other = a.other.as_deref().unwrap_or("");
        let text = a.text.as_deref().unwrap_or("");
        for v in [other, text] {
            if v.chars().count() > MAX_ANSWER {
                return Err(format!("{n}번 답이 너무 깁니다({MAX_ANSWER}자까지)"));
            }
            if ctrl(v) {
                return Err(format!("{n}번 답에 제어 문자가 있습니다"));
            }
        }
        match q.kind {
            QKind::Single | QKind::Multi => {
                if q.options.is_empty() {
                    return Err(format!("{n}번 선택 질문에 선택지가 없습니다"));
                }
                if !text.is_empty() {
                    return Err(format!("{n}번은 선택 질문입니다"));
                }
                if a.choice.iter().any(|c| !q.options.contains(c)) {
                    return Err(format!("{n}번에 없는 선택지를 골랐습니다"));
                }
                let mut seen = a.choice.clone();
                seen.sort();
                seen.dedup();
                if seen.len() != a.choice.len() {
                    return Err(format!("{n}번에 같은 선택지를 두 번 골랐습니다"));
                }
                if q.kind == QKind::Single && a.choice.len() + usize::from(!one_line(other).is_empty()) > 1 {
                    return Err(format!("{n}번은 하나만 고를 수 있습니다"));
                }
            }
            QKind::Text => {
                if !a.choice.is_empty() || !other.is_empty() {
                    return Err(format!("{n}번은 글로 답하는 질문입니다"));
                }
            }
        }
        if q.required && !a.skip && answer_lines(&value_of(q, a)).is_empty() {
            return Err(format!("{n}번은 꼭 답해야 합니다 — 답하지 않으려면 \"답 안 함\"을 고르세요"));
        }
    }
    let body = compose_answer(questions, answers);
    if body.chars().count() > crate::conoti::MAX_REPLY_CHARS {
        return Err(format!("답이 너무 깁니다 — 모두 합쳐 {}자까지", crate::conoti::MAX_REPLY_CHARS));
    }
    Ok(body)
}

// ── 훅 출처: 위험 등급 · 숨은 글자 · 표준 바이트 ──────────────────────────────

/// 허용 확인의 위험 등급 — 데스크톱 사람은 어느 등급이든 허용할 수 있고 C 는 경고만. 폰(`relay::perm_rpc`, 설정을 켠 기기 관리 권한 기기)도
/// C 를 허용할 수 있지만 경고와 한 번 더 확인을 거친다 — 인자를 읽을 수 없는 C(`UNREADABLE`)·숨은 글자·원문이 잘린 요청은 폰에서 거부만
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    /// 읽기
    A,
    /// 편집·일반 실행
    B,
    /// 위험 패턴 · 민감 경로 · 앱이 모르는 도구
    C,
}

impl Grade {
    pub fn as_str(self) -> &'static str {
        match self {
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
        }
    }
}

/// 인자를 읽을 수 없는 요청의 까닭(카드 경고 · 허용 거절)
pub const UNREADABLE: &str = "인자를 읽을 수 없어 앱에서 허용할 수 없습니다";
/// "항상 허용"을 지금 낼 수 없는 요청(설정 끔 · 제안 없음 · 등급 C · 숨은 글자 · 모르는 꼴)
pub const ALWAYS_NONE: &str = "이 요청에는 '항상 허용' 선택지가 없습니다 — 허용·거부는 됩니다";

const READ_TOOLS: &[&str] = &[
    "Read", "Glob", "Grep", "LS", "NotebookRead", "WebSearch", "ToolSearch", "TodoWrite", "TodoRead", "BashOutput", "TaskOutput",
    "ListMcpResourcesTool", "ReadMcpResourceTool",
];
const CHANGE_TOOLS: &[&str] = &[
    "Edit", "Write", "MultiEdit", "NotebookEdit", "Bash", "PowerShell", "WebFetch", "Task", "Agent", "Skill", "SlashCommand", "KillShell", "KillBash",
    "TaskStop", "EnterWorktree", "ExitWorktree",
];
const PATH_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "Read", "NotebookRead"];

/// 쓰면(읽으면) 위험한 경로 조각 — 소문자 · `/` 로 맞춘 경로에서 찾는다
const SENSITIVE_PATHS: &[&str] = &[
    "/.ssh/", "/.claude/", "/.git/hooks", "/.git/config", "/.bashrc", "/.zshrc", "/.zshenv", "/.zprofile", "/.profile", "/.bash_profile",
    "/.env", "/launchagents/", "/launchdaemons/", "/etc/", "/.aws/", "/.gnupg/", "/.kube/", "/.npmrc", "/.netrc", "/.gitconfig",
    "/library/keychains/", "/.config/gh/", "/.docker/config.json",
];

fn sensitive_path(p: &str) -> bool {
    let mut n = p.replace('\\', "/").to_lowercase();
    if !n.starts_with('/') {
        n.insert(0, '/');
    }
    SENSITIVE_PATHS.iter().any(|s| n.contains(s))
}

fn bash_rules() -> &'static [(Regex, &'static str)] {
    static R: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    R.get_or_init(|| {
        [
            (r"\brm\s+(?:-[A-Za-z]*[rRf]|--recursive|--force)", "rm -r/-f — 파일 지우기"),
            (r"(?:^|[;&|(\s])(?:sudo|doas)\b", "관리자 권한(sudo)"),
            (r"\|\s*(?:sudo\s+)?(?:ba|z|da|k|fi)?sh\b", "받은 내용을 셸로 실행(| sh)"),
            (r"\|\s*(?:python[0-9.]*|node|perl|ruby|php|osascript)\b", "받은 내용을 인터프리터로 실행"),
            (r"\bgit\s+push\b[^;&|]*(?:--force|\s-f\b|--mirror|--delete|\s\+)", "git 강제 푸시·원격 지우기"),
            (r"\bgit\s+(?:reset\s+--hard|clean\s+-[A-Za-z]*f|branch\s+-D|filter-branch|filter-repo|update-ref\s+-d)", "git 기록·작업 내용 지우기"),
            (r"\b(?:chmod|chown|chgrp|chflags|xattr)\b", "권한·소유자 바꾸기"),
            (r"\b(?:ssh|scp|sftp|rsync|nc|ncat|telnet)\b", "원격 접속·전송"),
            (r"\b(?:dd|mkfs[.\w]*|diskutil|fdisk|shred|wipefs)\b", "디스크 직접 쓰기"),
            (r"\beval\b|\bexec\s", "동적 실행(eval·exec)"),
            (r"\bbase64\s+(?:-d|--decode|-D)\b", "인코딩된 내용 풀기"),
            (r"\b(?:crontab|launchctl|systemctl|schtasks)\b|\breg\s+add\b", "자동 실행·시스템 설정 바꾸기"),
            (r"\b(?:killall|pkill)\b|\bkill\s+-9\b", "프로세스 강제 종료"),
            (
                r#"(?:>>?|\btee\b(?:\s+-a)?)\s*["']?[^\s;&|]*(?:\.ssh/|\.env\b|\.bashrc|\.zshrc|\.zshenv|\.zprofile|\.profile|\.bash_profile|\.claude/|\.git/hooks|LaunchAgents|LaunchDaemons|/etc/)"#,
                "민감한 파일에 쓰기",
            ),
            (r"\$\(|`|<\(", "명령 안의 명령 — 앱이 끝까지 따라갈 수 없음"),
            (
                r"\b(?:npm|pnpm|yarn|cargo)\s+publish\b|\bgh\s+release\s+(?:create|upload|delete)\b|\bterraform\s+(?:apply|destroy)\b|\bkubectl\s+(?:delete|apply)\b|\bdocker\s+(?:rm|rmi|system\s+prune|volume\s+rm)\b",
                "배포·공개·삭제 명령",
            ),
            (r"\s-delete\b|-exec\s+rm\b|\bxargs\s+(?:-\S+\s+)*rm\b", "찾아서 지우기"),
            (r"\bcurl\b[^|;&]*\s(?:-d|--data\S*|-F|-T|--upload-file|-X\s*(?:POST|PUT|DELETE|PATCH))\b", "데이터 보내기(curl)"),
        ]
        .into_iter()
        .map(|(p, why)| (Regex::new(p).expect("위험 패턴"), why))
        .collect()
    })
}

/// 도구 이름·인자(원문)로 등급을 정한다. 이유는 화면 경고에 그대로 보인다. 분류는 PC 가 원문으로 한다
pub fn grade(tool: &str, input: &Value) -> (Grade, Vec<String>) {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    if tool.starts_with("mcp__") {
        return (Grade::C, vec!["MCP 도구 — 무엇을 하는지 앱이 알 수 없음".into()]);
    }
    if PATH_TOOLS.contains(&tool) {
        let path = s("file_path").or(s("notebook_path")).unwrap_or("");
        if !path.is_empty() && sensitive_path(path) {
            let what = if READ_TOOLS.contains(&tool) { "민감한 파일 읽기" } else { "민감한 파일 바꾸기(설정·훅·셸 시작 파일·키)" };
            return (Grade::C, vec![what.into()]);
        }
    }
    if tool == "Bash" || tool == "PowerShell" {
        let cmd = s("command").unwrap_or("");
        if cmd.trim().is_empty() {
            return (Grade::C, vec!["명령이 비어 있음".into()]);
        }
        let mut why: Vec<String> = bash_rules().iter().filter(|(r, _)| r.is_match(cmd)).map(|(_, w)| w.to_string()).collect();
        static CD: OnceLock<Regex> = OnceLock::new();
        if CD.get_or_init(|| Regex::new(r"(?:^|[;&|\s])cd\s").expect("cd")).find_iter(cmd).count() >= 2 {
            why.push("폴더를 여러 번 옮김 — 어디서 도는지 앱이 끝까지 따라갈 수 없음".into());
        }
        return if why.is_empty() { (Grade::B, vec![]) } else { (Grade::C, why) };
    }
    if READ_TOOLS.contains(&tool) {
        return (Grade::A, vec![]);
    }
    if CHANGE_TOOLS.contains(&tool) {
        return (Grade::B, vec![]);
    }
    (Grade::C, vec!["앱이 모르는 도구".into()])
}

/// 보이지 않거나 빈칸처럼 보이는 글자인가 — 사람이 본 것과 실행될 것이 달라 보일 수 있는 글자 전부:
/// - 제어 문자(줄바꿈·탭 빼고, U+0085 NEL 포함)
/// - 유니코드 `Default_Ignorable_Code_Point` 전부: U+00AD · U+034F(결합 자소 결합자) · U+061C · U+115F·U+1160·U+3164·U+FFA0(한글 채움 문자) ·
///   U+17B4·U+17B5 · U+180B–U+180F(몽골 변형 선택자·모음 구분자) · U+200B–U+200F(폭 없는 글자·방향 표시) · U+202A–U+202E(방향 바꾸기) ·
///   U+2060–U+206F(단어 결합자·보이지 않는 연산자·방향 격리 등) · U+FE00–U+FE0F(변형 선택자) · U+FEFF(BOM) · U+FFF0–U+FFF8 ·
///   U+1BCA0–U+1BCA3 · U+1D173–U+1D17A · U+E0000–U+E0FFF(태그 글자·변형 선택자 보충)
/// - 그 밖의 서식 문자(Cf): U+0600–U+0605 · U+06DD · U+070F · U+0890·U+0891 · U+08E2 · U+110BD · U+110CD · U+13430–U+1343F · U+FFF9–U+FFFB
/// - 빈칸꼴: 줄·문단 구분자 U+2028·U+2029 · 보통 공백(U+0020)이 아닌 공백 U+00A0 · U+1680 · U+2000–U+200A · U+202F · U+205F · U+3000 · 점자 빈칸 U+2800
pub(crate) fn hidden_char(c: char) -> bool {
    let u = c as u32;
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(
            u,
            0x00A0
                | 0x00AD
                | 0x034F
                | 0x0600..=0x0605
                | 0x061C
                | 0x06DD
                | 0x070F
                | 0x0890..=0x0891
                | 0x08E2
                | 0x115F..=0x1160
                | 0x1680
                | 0x17B4..=0x17B5
                | 0x180B..=0x180F
                | 0x2000..=0x200F
                | 0x2028..=0x202F
                | 0x205F..=0x206F
                | 0x2800
                | 0x3000
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF0..=0xFFFB
                | 0x110BD
                | 0x110CD
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0000..=0xE0FFF
        )
}

/// 숨은 글자를 `⟨U+202E⟩` 꼴로 드러낸다 — 사람이 본 것과 실행될 것이 다르지 않게. (드러낸 글, 하나라도 있었나)
pub fn reveal(s: &str) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let mut any = false;
    for c in s.chars() {
        if hidden_char(c) {
            any = true;
            out.push_str(&format!("⟨U+{:04X}⟩", c as u32));
        } else {
            out.push(c);
        }
    }
    (out, any)
}

/// 표준 바이트(canonical) — 훅이 받은 인자 원문 바이트를 그대로 넣는다(다시 직렬화하지 않는다). 표시 = 답 대상 확인에 쓴다
pub fn canonical(kind: &str, tool_name: &str, tool_input_raw: &str, cwd: &str, session_id: &str, tool_use_id: &str) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!(
        "{{\"v\":1,\"kind\":{},\"tool_name\":{},\"tool_input\":{},\"cwd\":{},\"session_id\":{},\"tool_use_id\":{}}}",
        q(kind),
        q(tool_name),
        tool_input_raw,
        q(cwd),
        q(session_id),
        q(tool_use_id)
    )
}

pub fn digest_of(canonical: &str) -> String {
    Sha256::digest(canonical.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

// ── 훅 ↔ 앱 파일(데이터 폴더 prompts/, 700 · 파일 600) ──────────────────────────

pub fn dir() -> PathBuf {
    paths::data_dir().join("prompts")
}

/// 앱이 살아 있다는 표시와 훅이 읽는 설정
pub const APP_FILE: &str = "app.json";
/// 요청을 쓰는 훅과 읽는 앱이 공유하는 직렬화 파일 상한.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;
/// 앱 표시가 이보다 오래되면 앱이 꺼진 것으로 본다(앱은 3초마다 쓴다)
pub const APP_STALE_MS: i64 = 15_000;

/// 훅 대기 시간 선택지(초) — 화면 선택지 · 설정 검증(`setting_ok`) · 훅의 상한(`AppBeat::hook_wait`) · 문서가 모두 이 표를 쓴다.
/// 짧은 대기 — "터미널 먼저"(`prompt_agent_terminal`)로 둔 하위 에이전트의 요청(비동기 하위 에이전트는 훅이 끝나야 터미널 창이 뜬다): 기다리지 않음 · 10초 · 30초 · 1분 · 2분
pub const WAIT_OTHER_CHOICES: [i64; 5] = [0, 10, 30, 60, 120];
/// 긴 대기 — 본 에이전트의 요청(모드와 상관없이 터미널 창이 함께 떠 있어 기다려도 무해) · 하위 에이전트의 요청("앱·폰 먼저", 기본): 1 · 3 · 6 · 12시간
pub const WAIT_MANUAL_CHOICES: [i64; 4] = [3600, 3 * 3600, 6 * 3600, 12 * 3600];
pub const WAIT_MANUAL_DEFAULT: i64 = 12 * 3600;
pub const WAIT_OTHER_DEFAULT: i64 = 30;
pub const WAIT_OTHER_MAX: i64 = WAIT_OTHER_CHOICES[WAIT_OTHER_CHOICES.len() - 1];
pub const WAIT_MANUAL_MIN: i64 = WAIT_MANUAL_CHOICES[0];
pub const WAIT_MANUAL_MAX: i64 = WAIT_MANUAL_CHOICES[WAIT_MANUAL_CHOICES.len() - 1];
/// 확인 창을 띄울 수 없는 실행일 수 있는 신호(`--bg`·데몬 세션 · 모르는 권한 모드)가 있을 때의 상한(초) —
/// Claude Code 는 그런 경로에서 훅을 끝까지 기다린 뒤 거부한다
pub const WAIT_SUSPECT_MAX: i64 = 30;
/// "터미널 먼저"로 둔 하위 에이전트 요청이 자리 비움일 때의 대기(초). 백그라운드(비동기) 하위 에이전트는 확인 창을 띄우기 전에 이 훅을 끝까지
/// 기다린다(2.1.296 실행 파일: `isAsync` 일 때만 `awaitAutomatedChecksBeforeDialog` → PermissionRequest 훅 → 그 뒤 창)
pub const WAIT_AGENT_MAX: i64 = 30 * 60;
/// 기다리는 훅이 설정(`app.json`)을 다시 읽는 간격
pub const REREAD_MS: i64 = 10_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AppBeat {
    pub pid: u32,
    pub at_ms: i64,
    /// 자리 비움 — "터미널 먼저"로 둔 하위 에이전트의 요청도 `WAIT_AGENT_MAX` 까지 기다린다
    pub away: bool,
    pub wait_manual_s: i64,
    pub wait_other_s: i64,
    /// 하위 에이전트 확인 창을 터미널에 먼저 띄우기(`setting.prompt_agent_terminal`, 기본 꺼짐 = 앱·폰 먼저 · 긴 대기).
    /// 옛 앱의 표시에는 칸이 없다 — 없으면 꺼짐(앱·폰 먼저)
    #[serde(default)]
    pub agent_terminal: bool,
}

/// 확인을 묻는 쪽 — 훅이 기다리는 동안 터미널 확인 창이 함께 떠 있는지가 갈린다(`dialog_alongside`·`AppBeat::hook_wait`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    /// 본 에이전트
    Main,
    /// 동기(포그라운드) 하위 에이전트 — 본 에이전트처럼 확인 창이 터미널에 함께 뜬다
    AgentAlongside,
    /// 비동기(백그라운드) 하위 에이전트 · 동기인지 모름 — 훅이 끝나야 터미널 창이 뜰 수 있다
    AgentBlocking,
}

impl Asker {
    /// 훅 입력의 `agent_id` 와 하위 에이전트 메타 파일의 `requestShape`(`agent_shape` — 2.1.296: `isAsync ? "background" : "foreground"`).
    /// 모르는 꼴·없음은 막는 쪽으로 본다(그래야 카드가 "터미널에 창이 없을 수 있음"을 보이고 재알림이 이어진다)
    pub fn of(agent_id: Option<&str>, shape: Option<&str>) -> Asker {
        match (agent_id, shape) {
            (None, _) => Asker::Main,
            (Some(_), Some("foreground")) => Asker::AgentAlongside,
            (Some(_), _) => Asker::AgentBlocking,
        }
    }
}

impl AppBeat {
    /// 훅이 실제로 기다릴 시간(초). 0 = 기다리지 않음(바로 터미널 창). 범위는 화면 선택지와 같다(`WAIT_*_CHOICES`).
    /// - **본 에이전트**(대화형 · 아는 모드): 모드와 상관없이 긴 대기(`wait_manual_s`). 2.1.296 실측(격리 HOME · 가짜 API · 가상 터미널) —
    ///   default · acceptEdits · bypassPermissions 모두 훅이 요청을 쓴 직후 터미널 확인 창이 **함께** 떠 있고, 터미널에서 먼저 답하면 훅이 알아채고 끝난다.
    /// - **동기 하위 에이전트**(`AgentAlongside`): 본 에이전트와 같다(터미널 창이 함께 뜬다 — 실행 파일: `isAsync` 가 아니면 창을 먼저 띄운다).
    /// - **비동기·모르는 하위 에이전트**(`AgentBlocking`): 기본("앱·폰 먼저")은 긴 대기 — 그동안 터미널 창은 뜨지 않고 그 하위 에이전트는 멈춰 있다
    ///   (카드의 [터미널에서 답하기]·대기 시간이 지나면 창이 뜬다 · 재알림이 이어진다). "터미널 먼저"(`agent_terminal`)면 짧은 대기(`wait_other_s`),
    ///   자리 비움이면 `WAIT_AGENT_MAX`. 0.12.0~0.13.0 은 이 경로를 늘 짧게(manual·자리 비움만 30분) 끊어 카드가 30초 뒤 사라지고 선택지가 터미널에만 남았다.
    /// - 확인 창 없는 실행일 수 있는 신호(`suspect` — `--bg`·데몬 · 모르는 모드)는 `WAIT_SUSPECT_MAX` 까지만.
    pub fn hook_wait(&self, suspect: bool, asker: Asker) -> i64 {
        let long = self.wait_manual_s.clamp(WAIT_MANUAL_MIN, WAIT_MANUAL_MAX);
        let w = match asker {
            Asker::AgentBlocking if self.agent_terminal => {
                if self.away {
                    WAIT_AGENT_MAX
                } else {
                    self.wait_other_s.clamp(0, WAIT_OTHER_MAX)
                }
            }
            _ => long,
        };
        if suspect {
            w.min(WAIT_SUSPECT_MAX)
        } else {
            w
        }
    }
}

/// manual 모드 — 설정값은 `default`(2.1.200+ 에서 `manual` 별칭). 모르면 manual 이 아니다
pub fn is_manual(mode: Option<&str>) -> bool {
    matches!(mode, Some("default" | "manual"))
}

/// 하위 에이전트 번호의 꼴 — Claude Code 가 짓는 영숫자(실측 `a` + 16진 16자). 파일 이름에 넣으므로 그 밖의 글자는 받지 않는다
fn agent_id_ok(a: &str) -> bool {
    (1..=64).contains(&a.len()) && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 하위 에이전트의 대화 기록·메타 파일 — 부모 기록 `<폴더>/<sid>.jsonl` 옆 `<폴더>/<sid>/subagents/agent-<id>.jsonl`(·`.meta.json`).
/// 훅 입력의 `transcript_path` 는 하위 에이전트 요청에서도 부모 기록이다(2.1.296 실측 — 하위 에이전트 줄의 `sessionId` 는 부모 세션). 꼴이 다르면 없음
pub fn agent_files(transcript_path: &str, session_id: &str, agent_id: &str) -> Option<(PathBuf, PathBuf)> {
    if !agent_id_ok(agent_id) || !crate::channel::valid_session_id(session_id) {
        return None;
    }
    let tp = Path::new(transcript_path);
    if tp.file_name()?.to_str()? != format!("{session_id}.jsonl") {
        return None;
    }
    let base = tp.parent()?.join(session_id).join("subagents");
    Some((base.join(format!("agent-{agent_id}.jsonl")), base.join(format!("agent-{agent_id}.meta.json"))))
}

/// 요청 파일의 기록 경로가 그 하위 에이전트의 기록인가(`agent_files` 꼴) — 부모 기록으로는 판정하지 않는다(본 대화의 같은 호출이 섞인다)
fn is_agent_transcript(path: &str, session_id: &str, agent_id: &str) -> bool {
    let p = Path::new(path);
    agent_id_ok(agent_id)
        && p.file_name().and_then(|n| n.to_str()) == Some(format!("agent-{agent_id}.jsonl").as_str())
        && p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str()) == Some("subagents")
        && p.parent().and_then(Path::parent).and_then(|d| d.file_name()).and_then(|n| n.to_str()) == Some(session_id)
}

/// 하위 에이전트 메타 파일의 `requestShape`("foreground" · "background") — 화면 안내·대기 시간에만 쓴다(허용 판단에는 쓰지 않는다).
/// 64 KiB 넘음 · 중복 키 · 모르는 값이면 없음(→ `Asker::AgentBlocking`)
pub fn agent_shape(meta: &Path) -> Option<String> {
    agent_meta(meta)?.shape
}

/// 하위 에이전트 메타 파일에서 카드의 요청자 줄에 보일 것 — 동기/비동기 · 설명(가림·120자) · 깊이(`spawnDepth`, 1 = 본 에이전트가 띄움)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentMeta {
    pub shape: Option<String>,
    pub desc: Option<String>,
    pub depth: Option<i64>,
}

pub fn agent_meta(meta: &Path) -> Option<AgentMeta> {
    use std::io::Read;
    let mut b = Vec::new();
    std::fs::File::open(meta).ok()?.take(64 * 1024 + 1).read_to_end(&mut b).ok()?;
    if b.len() > 64 * 1024 {
        return None;
    }
    let v = unique_json(&b)?;
    Some(AgentMeta {
        shape: v.get("requestShape").and_then(Value::as_str).filter(|s| matches!(*s, "foreground" | "background")).map(str::to_string),
        desc: v.get("description").and_then(Value::as_str).map(|d| crate::text::safe(d.trim(), 120)).filter(|d| !d.is_empty()),
        depth: v.get("spawnDepth").and_then(Value::as_i64).filter(|d| (1..=32).contains(d)),
    })
}

/// 요청 파일의 하위 에이전트 메타 — 기록 경로가 그 하위 에이전트의 기록(`agent_files` 꼴)일 때만 그 옆 `.meta.json` 을 읽는다
fn agent_meta_of(r: &Req) -> Option<AgentMeta> {
    let a = r.agent_id.as_deref()?;
    let p = r.transcript_path.as_deref().filter(|p| is_agent_transcript(p, &r.session_id, a))?;
    agent_meta(&Path::new(p).with_extension("meta.json"))
}

/// 하위 에이전트를 띄운 요청(수집이 하위 줄에 남긴 열쇠 — `turn_subagent.agent_key`) — (설명, 요청 번호, 요청 시각)
pub fn spawned_by(conn: &Connection, session_id: &str, agent_id: &str) -> Option<(Option<String>, i64, String)> {
    conn.query_row(
        "SELECT ts.description, t.seq, t.prompt_at FROM turn_subagent ts JOIN turn t ON t.id = ts.turn_id
          WHERE t.session_id = ?1 AND ts.agent_key = ?2 ORDER BY t.id DESC LIMIT 1",
        params![session_id, agent_id],
        |r| Ok((r.get::<_, Option<String>>(0)?.filter(|d| !d.trim().is_empty()), r.get(1)?, r.get(2)?)),
    )
    .optional()
    .ok()
    .flatten()
}

/// 카드의 요청자 줄 — 어느 하위 에이전트가 무슨 일을 하다 물었나
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentLine {
    /// 하위 설명(메타 → 없으면 수집한 하위 줄)
    pub desc: Option<String>,
    /// 1 = 본 에이전트가 띄움 · 2 이상 = 하위가 띄운 하위
    pub depth: Option<i64>,
    /// "background" · "foreground" · 모름
    pub shape: Option<String>,
    /// 띄운 요청의 번호·시각(수집이 이었을 때만)
    pub turn_seq: Option<i64>,
    pub turn_at: Option<String>,
}

fn agent_line(conn: &Connection, r: &Req) -> Option<AgentLine> {
    let a = r.agent_id.as_deref()?;
    let meta = agent_meta_of(r).unwrap_or_default();
    let spawn = spawned_by(conn, &r.session_id, a);
    let desc = meta.desc.or_else(|| spawn.as_ref().and_then(|s| s.0.clone()));
    Some(AgentLine {
        desc: desc.map(|d| reveal(&d).0),
        depth: meta.depth,
        shape: meta.shape,
        turn_seq: spawn.as_ref().map(|s| s.1),
        turn_at: spawn.map(|s| s.2),
    })
}

/// 훅 입력의 권한 모드가 사람이 보는 세션의 아는 값인가 — 모르는 값·없음·묻지 않음(dontAsk)은 확인 창이 없을 수 있다
pub fn known_mode(mode: Option<&str>) -> bool {
    // bypassPermissions 도 사람이 보는 세션이다 — 위험 삭제 확인 · 질문 도구 · 계획 승인 창이 터미널에 뜬다(2.1.296 실측). 0.13.0 까지는 빠져 있어 30초로 끊겼다
    matches!(mode, Some("default" | "manual" | "acceptEdits" | "plan" | "auto" | "bypassPermissions"))
}

/// 훅이 기다리는 동안 터미널 확인 창이 **함께 떠 있는** 요청인가 — 본 에이전트·동기 하위 에이전트의 사람이 보는 모드(manual · auto ·
/// acceptEdits · plan · bypass — 2.1.296 실측) 요청. 비동기·모르는 하위 에이전트(`Asker::AgentBlocking`)와 모르는 모드는 훅이 끝나야 뜰 수 있다
/// (0.13.0 까지는 manual 모드의 하위 에이전트를 "함께 뜸"으로 봤다 — 백그라운드 하위 에이전트는 모드와 상관없이 훅을 먼저 기다린다).
/// 터미널 선답 짐작(`terminal_untracked`) · 카드의 "터미널 창이 아직 없을 수 있음"(`blocks_terminal`)이 같이 쓴다
pub fn dialog_alongside(mode: Option<&str>, asker: Asker) -> bool {
    asker != Asker::AgentBlocking && known_mode(mode)
}

/// 훅이 쓰는 요청 파일
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Req {
    pub v: u32,
    pub id: String,
    pub nonce: String,
    pub digest: String,
    pub canonical: String,
    pub kind: String,
    pub session_id: String,
    pub tool_name: String,
    pub tool_use_id: String,
    pub mode: Option<String>,
    pub cwd: String,
    /// 터미널 선답을 판정할 대화 기록 — 본 에이전트는 훅 입력의 `transcript_path`, 하위 에이전트는 그 하위 에이전트의 기록(`agent_files` —
    /// 0.13.0 까지는 부모 기록을 그대로 실어 판정하지 않았다). 꼴이 다르면 판정하지 않는다(`TerminalWatch::check`)
    pub transcript_path: Option<String>,
    /// 요청을 쓰기 직전 기록의 크기. 그 뒤에 추가된 결과만 터미널 선처리로 판정한다.
    #[serde(default)]
    pub transcript_start: Option<u64>,
    pub agent_id: Option<String>,
    /// 하위 에이전트 종류(훅 입력 `agent_type` — 카드에 보인다)
    #[serde(default)]
    pub agent_type: Option<String>,
    /// 하위 에이전트가 동기("foreground")인지 비동기("background")인지 — 메타 파일의 `requestShape`(`agent_shape`). 없으면 모름(막는 쪽).
    /// 화면 안내·대기 시간에만 쓴다(`Req::asker`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_shape: Option<String>,
    pub hook_pid: u32,
    pub claude_pid: Option<i64>,
    pub created_ms: i64,
    /// 훅이 기다리는 끝 시각 — 설정이 줄면 훅이 앞당겨 다시 쓴다(늘리지는 않는다)
    pub expires_ms: i64,
    /// 훅 입력의 `permission_suggestions` 원문(받은 바이트 그대로 · 허용 확인이고 `prompt_always::parse` 가 받는 꼴일 때만) —
    /// 카드의 "항상 허용" 선택지(`prompt_always`). 훅은 응답의 digest 를 **자기가 받은 이 바이트**와 맞춰 본 뒤에만 그대로 출력한다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestions: Option<String>,
}

impl Req {
    /// 묻는 쪽(`Asker::of`)
    pub fn asker(&self) -> Asker {
        Asker::of(self.agent_id.as_deref(), self.agent_shape.as_deref())
    }
}

/// 표준 바이트를 읽은 것 — 카드가 보이는 인자·작업 폴더는 **digest 를 낸 바로 그 바이트**에서 나온다
#[derive(Debug, Clone, PartialEq)]
pub struct Canon {
    pub tool_name: String,
    pub input: Value,
    pub cwd: String,
}

/// 표준 바이트 → 인자 — **훅과 앱이 같은 함수로 같은 바이트를 읽는다**. serde_json 의 제약(깊이 128 · 짝 없는 서로게이트 거절 ·
/// 범위 밖 수 거절)에 걸리거나 인자가 객체가 아니면 None — 훅은 그 요청을 받지 않고(빈 출력 → 기존 확인 창), 앱은 [허용]을 내주지 않는다.
/// (훅이 받는 `tool_input` 은 `RawValue` 라 이 제약 없이 받아진다 — 그 바이트를 앱이 다르게 읽어 `null` 로 보이던 일)
/// 객체 어느 깊이에서든 중복 키를 거절한다. 훅과 카드가 첫 값/마지막 값으로 갈라지지 않게 한다.
pub fn unique_json(raw: &[u8]) -> Option<Value> {
    struct Unique(Value);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Unique;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("중복 키 없는 JSON") }
                fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> { Ok(Unique(Value::Bool(v))) }
                fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> { Ok(Unique(v.into())) }
                fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> { Ok(Unique(v.into())) }
                fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                    serde_json::Number::from_f64(v).map(|n| Unique(Value::Number(n))).ok_or_else(|| E::custom("유한 수"))
                }
                fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> { Ok(Unique(Value::String(v.into()))) }
                fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Unique, E> { Ok(Unique(Value::String(v))) }
                fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> { Ok(Unique(Value::Null)) }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                    let mut out = Vec::new();
                    while let Some(Unique(v)) = a.next_element()? { out.push(v); }
                    Ok(Unique(Value::Array(out)))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                    let mut out = serde_json::Map::new();
                    while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                        if out.insert(k, v).is_some() { return Err(serde::de::Error::custom("중복 키")); }
                    }
                    Ok(Unique(Value::Object(out)))
                }
            }
            d.deserialize_any(V)
        }
    }
    serde_json::from_slice::<Unique>(raw).ok().map(|v| v.0)
}

pub fn read_canonical(canonical: &str) -> Option<Canon> {
    let c = unique_json(canonical.as_bytes())?;
    let input = c.get("tool_input").filter(|v| v.is_object())?.clone();
    Some(Canon { tool_name: c.get("tool_name")?.as_str()?.to_string(), input, cwd: c.get("cwd")?.as_str()?.to_string() })
}

/// 표준 바이트에서 인자 **원문**(훅이 받은 `tool_input` 바이트 그대로) — 폰에 보이는 원문(`relay::perm_rpc`)이자 폰 digest 의 칸.
/// 표준 바이트가 깨졌으면 None(그 요청은 폰에서 거부만)
pub fn raw_input(canonical: &str) -> Option<&str> {
    #[derive(Deserialize)]
    struct C<'a> {
        #[serde(borrow)]
        tool_input: &'a serde_json::value::RawValue,
    }
    serde_json::from_str::<C>(canonical).ok().map(|c| c.tool_input.get())
}

/// 질문 도구 답 값 하나의 상한(글자) — 훅의 결정(`prompt_hook::decide`)과 앱의 답 짓기(`ask_answers`)가 같이 쓴다.
/// 이보다 긴 선택지가 있는 질문은 훅이 받지 않는다(터미널에서)
pub const MAX_ASK_VALUE: usize = 8192;

pub fn ask_value_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_ASK_VALUE
}

/// 앱이 쓰는 응답 파일 — 이 칸 말고는 받지 않는다(`updatedPermissions` 같은 칸이 있으면 훅이 버린다 · 모드 바꾸기는 이름 하나뿐인 `mode` 로만)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Res {
    pub v: u32,
    pub id: String,
    pub nonce: String,
    pub digest: String,
    /// allow · deny · pass(터미널에서 답하기 — 훅은 아무것도 출력하지 않는다)
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<serde_json::Map<String, Value>>,
    /// "항상 허용" — 사람이 본 제안 목록의 digest(`prompt_always::digest`)만. 규칙 글은 싣지 않는다: 훅이 자기가 받은 원문과 맞춰 본 뒤
    /// 그 원문을 `updatedPermissions` 로 낸다(`prompt_hook::decide`). 이 칸을 모르는 옛 훅은 응답을 버린다(`deny_unknown_fields` — 허용되지 않는 쪽)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always: Option<String>,
    /// [허용하고 모드 바꾸기](세션 제어, 0.14.0) — 권한 모드 **이름 하나**(`session_ctl::CLAUDE_MODES` 안). 훅이 이 이름으로
    /// `[{"type":"setMode","mode":…,"destination":"session"}]` 를 스스로 지어 `updatedPermissions` 로 낸다(앱은 규칙 글을 싣지 않는다 ·
    /// 저장 위치는 늘 이 세션 · `always` 와 함께 오면 받지 않는다). 이 칸을 모르는 옛 훅은 응답을 버린다(`deny_unknown_fields`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// 훅이 끝날 때 남기는 까닭 — answered · pass · expired · elsewhere · gone · app_gone · paused ·
/// rejected(번호·nonce·digest 는 맞는데 받을 수 없는 응답 — 답을 내지 않았다)
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct End {
    pub v: u32,
    pub id: String,
    pub reason: String,
}

pub fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn file(dir: &Path, id: &str, kind: &str) -> PathBuf {
    dir.join(format!("{id}.{kind}.json"))
}

/// 본인만 읽는 파일로 원자적으로 쓴다(임시 파일 600 → rename)
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let _ = std::fs::remove_file(&tmp);
    let mut f = o.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all().ok();
    drop(f);
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn read_json<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    let bytes = std::fs::read(p).ok()?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub fn read_app(dir: &Path) -> Option<AppBeat> {
    read_json(&dir.join(APP_FILE))
}

pub fn read_req(dir: &Path, id: &str) -> Option<Req> {
    read_json(&file(dir, id, "req"))
}

pub fn read_res(dir: &Path, id: &str) -> Option<Result<Res, ()>> {
    let p = file(dir, id, "res");
    let bytes = std::fs::read(&p).ok()?;
    if unique_json(&bytes).is_none() { return Some(Err(())); }
    Some(serde_json::from_slice::<Res>(&bytes).map_err(|_| ()))
}

/// 요청 파일이 스스로 맞는가 — 이름·id·digest(=표준 바이트의 해시)·nonce 꼴·종류
pub fn req_ok(r: &Req, id: &str) -> bool {
    r.v == 1
        && r.id == id
        && valid_id(id)
        && r.nonce.len() == 64
        && r.nonce.bytes().all(|b| b.is_ascii_hexdigit())
        && digest_of(&r.canonical) == r.digest
        && matches!(r.kind.as_str(), "allow" | "choice")
        && crate::channel::valid_session_id(&r.session_id)
}

// ── 앱 쪽 설정 ───────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub away: bool,
    pub wait_other_s: i64,
    pub wait_manual_s: i64,
    /// 하위 에이전트 확인 창을 터미널에 먼저 띄우기(`prompt_agent_terminal`, 기본 0 = 앱·폰 먼저 · 긴 대기)
    pub agent_terminal: bool,
}

pub fn settings(conn: &Connection) -> Settings {
    Settings {
        away: db::setting_i64(conn, "prompt_away", 0) != 0,
        // 예전 개발 판이 받던 범위 밖 값(그 밖 모드 2분 초과 · manual 1시간 미만)은 선택지 범위로 맞춘다
        wait_other_s: db::setting_i64(conn, "prompt_wait_other", WAIT_OTHER_DEFAULT).clamp(0, WAIT_OTHER_MAX),
        wait_manual_s: db::setting_i64(conn, "prompt_wait_manual", WAIT_MANUAL_DEFAULT).clamp(WAIT_MANUAL_MIN, WAIT_MANUAL_MAX),
        agent_terminal: db::setting_i64(conn, "prompt_agent_terminal", 0) != 0,
    }
}

/// 숫자 설정 허용 값(`api::check_setting`) — 화면 선택지와 같은 값만
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    Some(match key {
        "prompt_away" | "prompt_agent_terminal" => value == 0 || value == 1,
        "prompt_wait_other" => WAIT_OTHER_CHOICES.contains(&value),
        "prompt_wait_manual" => WAIT_MANUAL_CHOICES.contains(&value),
        _ => return None,
    })
}

/// 앱이 살아 있다는 표시를 쓴다(훅이 읽는다). 3초마다
pub fn heartbeat(conn: &Connection, dir: &Path, now_ms: i64) {
    // 데이터 폴더(700)는 DB 를 열 때 이미 만들었다(`db::open`) — 여기선 prompts/ 만
    paths::ensure_private_dir(dir);
    let s = settings(conn);
    let beat = AppBeat {
        pid: std::process::id(),
        at_ms: now_ms,
        away: s.away,
        wait_manual_s: s.wait_manual_s,
        wait_other_s: s.wait_other_s,
        agent_terminal: s.agent_terminal,
    };
    if let Ok(b) = serde_json::to_vec(&beat) {
        let _ = write_atomic(&dir.join(APP_FILE), &b);
    }
}

/// 앱이 끝날 때 — 기다리던 훅들이 곧바로(다음 확인 때) 빈 출력으로 끝나 터미널 창이 뜬다
pub fn app_exit(dir: &Path) {
    if read_app(dir).is_some_and(|b| b.pid == std::process::id()) {
        let _ = std::fs::remove_file(dir.join(APP_FILE));
    }
}

// ── 앱 쪽 대기열(prompt 표) ──────────────────────────────────────────────────

/// OS 알림 한 건(화면에 띄우는 쪽은 lib.rs — 앱을 보고 있으면 띄우지 않는다)
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: String,
    pub session_id: String,
    pub title: String,
    pub body: String,
    /// 처음 알림인가(재알림이 아니라)
    pub first: bool,
}

#[derive(Default, Debug)]
pub struct TickReport {
    pub changed: bool,
    pub notices: Vec<Notice>,
}

/// 재알림 시각(대기 시작에서) — 즉시 · 15분 · 1시간 · 그 뒤 3시간마다, 요청당 최대 6번
const REMIND_AT_MIN: [i64; 6] = [0, 15, 60, 240, 420, 600];

/// 세션 이름 — 목록과 같은 규칙(`api::display_name`). 아직 모으지 않은 세션이면 "세션"
pub(crate) fn session_name(conn: &Connection, sid: &str) -> String {
    conn.query_row(
        "SELECT s.live_name, s.title, s.agent_name,
                (SELECT prompt_text FROM turn t0 WHERE t0.session_id = s.id AND t0.hidden = 0 ORDER BY seq LIMIT 1), s.project_dir
           FROM session s WHERE s.id = ?1",
        params![sid],
        |r| {
            let dir: Option<String> = r.get(4)?;
            Ok(crate::api::display_name(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, &dir).0)
        },
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or_else(|| "세션".into())
}

fn ms_iso(ms: i64) -> String {
    time::iso_from_ms(ms)
}

/// 요청 파일 하나를 대기열에 넣는다(이미 있으면 그대로). 넣었으면 true
fn admit(conn: &Connection, r: &Req) -> bool {
    // 읽지 못하는 인자(훅이 걸렀어야 한다 — 옛 훅·꾸민 요청)는 C 등급으로 두고 화면에서 [허용]을 내주지 않는다(`list` · `answer`)
    let canon = read_canonical(&r.canonical);
    let g = match (&canon, r.kind.as_str()) {
        (Some(c), "allow") => grade(&r.tool_name, &c.input).0,
        (None, "allow") => Grade::C,
        _ => Grade::A,
    };
    let n = if r.kind == "choice" { canon.as_ref().and_then(|c| c.input.get("questions")?.as_array().map(|a| a.len())).unwrap_or(0) } else { 1 };
    conn.execute(
        "INSERT OR IGNORE INTO prompt (id, session_id, kind, source, tool_name, tool_use_id, agent_id, mode, grade, n, digest, nonce, state,
                                       created_at, expires_at, hook_pid)
         VALUES (?1, ?2, ?3, 'hook', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'waiting', ?12, ?13, ?14)",
        params![
            r.id,
            r.session_id,
            r.kind,
            r.tool_name,
            r.tool_use_id,
            r.agent_id,
            r.mode,
            if r.kind == "allow" { Some(g.as_str()) } else { None },
            n as i64,
            r.digest,
            r.nonce,
            ms_iso(r.created_ms),
            ms_iso(r.expires_ms),
            r.hook_pid as i64
        ],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// 훅이 남긴 끝난 까닭을 상태로. 상태는 한 방향으로만(대기 → 끝) — 앱이 답한 뒤 훅이 "터미널이 먼저"를 보면 그쪽이 맞다.
/// **훅의 까닭이 정본이다**: 앱이 답했는데(answered) 훅이 그 답을 내지 못하고 끝났으면(시간 초과와 거의 동시에 누름 · 받을 수 없는 응답 ·
/// 앱 꺼짐 · 세션 끝) 화면도 "처리됨"이 아니라 그 까닭으로 고친다 — `decision` 은 남아 화면이 "답이 전달되지 않았습니다"를 보인다
fn finalize(conn: &Connection, id: &str, reason: &str) -> bool {
    let (state, from): (&str, &str) = match reason {
        "answered" => ("answered", "'waiting'"),
        "pass" => ("cancelled", "'waiting', 'answered'"),
        "elsewhere" => ("elsewhere", "'waiting', 'answered'"),
        "gone" => ("gone", "'waiting', 'answered'"),
        // 시간 초과 · 앱이 꺼져 있었음 · 업데이트로 멈춤 · 받을 수 없는 응답 — 이제 터미널에서만 답할 수 있다
        _ => ("expired", "'waiting', 'answered'"),
    };
    conn.execute(&format!("UPDATE prompt SET state = ?2 WHERE id = ?1 AND state IN ({from})"), params![id, state]).map(|n| n > 0).unwrap_or(false)
}

fn remove_files(dir: &Path, id: &str) {
    for k in ["req", "res", "end"] {
        let _ = std::fs::remove_file(file(dir, id, k));
    }
}

/// 앱 틱(0.5초마다) — 새 요청을 대기열에 · 끝난 훅을 닫기 · 죽은 훅 정리 · 재알림 · 민감 칸 지우기.
/// `alive` = pid 생존(시험에서 바꾼다)
pub fn tick(conn: &Connection, dir: &Path, now_ms: i64, alive: &dyn Fn(i64) -> bool) -> TickReport {
    let mut rep = TickReport::default();
    let mut reqs: Vec<String> = Vec::new();
    let mut ends: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".req.json") {
                reqs.push(id.to_string());
            } else if let Some(id) = name.strip_suffix(".end.json") {
                ends.push(id.to_string());
            } else if name.ends_with(".tmp") {
                // 쓰다 만 임시 파일(프로세스가 죽었다) — 1분 지나면 지운다
                let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 60);
                if old {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    // 1. 끝난 훅
    for id in &ends {
        let reason = read_json::<End>(&file(dir, id, "end")).filter(|e| e.id == *id).map(|e| e.reason).unwrap_or_else(|| "expired".into());
        if valid_id(id) && finalize(conn, id, &reason) {
            rep.changed = true;
        }
        remove_files(dir, id);
    }
    // 2. 기다리는 훅
    for id in reqs.iter().filter(|id| !ends.contains(id)) {
        let Some(r) = read_req(dir, id).filter(|r| req_ok(r, id)) else {
            // 깨졌거나 꾸민 요청 — 보이지 않는다(훅은 제 시간에 끝나 터미널 창이 뜬다)
            let _ = std::fs::remove_file(file(dir, id, "req"));
            continue;
        };
        paths::make_private_file(&file(dir, id, "req"));
        let row: Option<(String, Option<String>)> =
            conn.query_row("SELECT state, expires_at FROM prompt WHERE id = ?1", params![id], |x| Ok((x.get(0)?, x.get(1)?))).optional().ok().flatten();
        let hook_alive = alive(r.hook_pid as i64);
        // 응답 파일이 남아 있다 = 훅이 아직 집어 가지 않았다(집어 가면 훅이 지운다) — 앱이 답했어도 전달된 것이 아니다
        let unconsumed = file(dir, id, "res").exists();
        let state = row.as_ref().map(|(s, _)| s.as_str());
        match state {
            None if hook_alive && now_ms < r.expires_ms => {
                if admit(conn, &r) {
                    rep.changed = true;
                }
            }
            None => remove_files(dir, id),
            Some(s) if !hook_alive && (s == "waiting" || (s == "answered" && unconsumed)) => {
                // 훅이 끝을 남기지 못하고 사라졌다(Claude Code 가 끝냈다 — 터미널에서 답했거나 시간 초과). 앱이 답했어도 응답 파일이
                // 그대로면 답은 나가지 않았다
                let reason = if answered_request(&r) { "elsewhere" } else { "expired" };
                finalize(conn, id, reason);
                remove_files(dir, id);
                rep.changed = true;
            }
            Some(s) if s != "waiting" && !hook_alive => remove_files(dir, id),
            Some("waiting") => {
                // 훅이 설정을 다시 읽고 끝 시각을 앞당겼다 — 화면의 남은 시간도 맞춘다
                let want = ms_iso(r.expires_ms);
                if row.as_ref().and_then(|(_, e)| e.as_deref()) != Some(want.as_str()) {
                    let _ = conn.execute("UPDATE prompt SET expires_at = ?2 WHERE id = ?1 AND state = 'waiting'", params![id, want]);
                    rep.changed = true;
                }
            }
            _ => {}
        }
    }
    // 3. 요청 파일도 끝 표시도 없이 사라진 대기(훅이 지우고 죽었다) — 훅이 없으면 끝
    let lost: Vec<(String, i64)> = conn
        .prepare("SELECT id, COALESCE(hook_pid, 0) FROM prompt WHERE state = 'waiting' AND source = 'hook'")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    for (id, pid) in lost {
        if !reqs.contains(&id) && !ends.contains(&id) && !alive(pid) {
            finalize(conn, &id, "expired");
            rep.changed = true;
        }
    }
    // 4. 재알림
    rep.notices = remind(conn, now_ms);
    // 5. 보낸 설문 답의 민감 칸 — 전달이 끝나면 곧바로 앱 DB 에서 지운다
    if scrub_sent(conn) > 0 {
        rep.changed = true;
    }
    rep
}

/// 대기 중인 훅 요청의 처음 알림·재알림(즉시 · 15분 · 1시간 · 이후 3시간마다, 최대 6번). 내용(명령·질문)은 싣지 않는다.
/// 본 대화의 manual 모드 요청은 처음 알림만(0.14.0 에 본 대화의 auto·bypass 요청도 길게 기다리지만 재알림은 예전대로 둔다 — 자리를 비운 사람·폰 푸시에 필요하다) — 터미널 창이 함께 떠 있어 터미널에서 먼저 답할 수 있고, 그걸 늘 알아챌 수는 없다(실제 입력에 호출 번호가 없다).
/// 하위 에이전트의 요청은 모드와 상관없이 재알림을 잇는다 — 백그라운드 하위 에이전트는 답할 때까지 터미널 창 없이 멈춰 있다(동기 하위 에이전트는
/// 터미널에서 먼저 답하면 훅이 그 하위 에이전트 기록으로 알아채 카드가 닫힌다). 이미 답한 요청을 몇 시간 동안 다시 알리지 않게
fn remind(conn: &Connection, now_ms: i64) -> Vec<Notice> {
    type Row = (String, String, String, Option<String>, String, i64, i64, (Option<String>, Option<String>));
    let rows: Vec<Row> = conn
        .prepare("SELECT id, session_id, kind, tool_name, created_at, notified_n, n, mode, agent_id FROM prompt WHERE state = 'waiting' AND source = 'hook' AND notified_n < 6")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, (r.get(7)?, r.get(8)?)))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut out = Vec::new();
    for (id, sid, kind, tool, created, notified, n, (mode, agent_id)) in rows {
        let agent = agent_id.is_some();
        if notified > 0 && is_manual(mode.as_deref()) && !agent {
            continue;
        }
        let Some(start) = time::ms_of_iso(&created) else { continue };
        let waited_min = (now_ms - start).max(0) / 60_000;
        let Some(&due) = REMIND_AT_MIN.get(notified as usize) else { continue };
        if waited_min < due {
            continue;
        }
        // 한 번에 하나만 올린다 — 앱이 오래 꺼져 있다 켜져도 밀린 재알림을 몰아 띄우지 않는다
        let next = REMIND_AT_MIN.iter().filter(|m| **m <= waited_min).count() as i64;
        let _ = conn.execute(
            "UPDATE prompt SET notified_n = ?2, last_notified_at = ?3 WHERE id = ?1 AND notified_n = ?4",
            params![id, next.max(notified + 1), ms_iso(now_ms), notified],
        );
        let name = session_name(conn, &sid);
        let (icon, what) = if kind == "allow" { ("⏸", "허용 확인 대기") } else { ("❓", "질문에 답 필요") };
        // 하위 에이전트면 무슨 일을 하던 하위인지(수집이 이은 하위 줄의 설명) — 모르면 예전 문구
        let who = match agent_id.as_deref().and_then(|a| spawned_by(conn, &sid, a)).and_then(|s| s.0) {
            Some(d) if agent => format!("하위 에이전트 「{}」의 ", crate::text::clip(&d, 40)),
            _ if agent => "하위 에이전트의 ".to_string(),
            _ => String::new(),
        };
        let detail = if kind == "allow" { format!("{who}{} 실행 허용을 기다립니다", tool.unwrap_or_default()) } else { format!("{who}질문 {n}개에 답을 기다립니다") };
        // 하위 에이전트: 터미널에는 창이 없을 수 있다(백그라운드는 답할 때까지 멈춤) — 앱에서 답하거나 [터미널에서 답하기]로 터미널 창을 띄운다
        let tail = if agent { " — 터미널엔 창이 없을 수 있어요 · Conoti AI 에서 답하세요" } else { " — Conoti AI 에서 답할 수 있어요" };
        let body = if notified == 0 {
            format!("{detail}{tail}")
        } else if agent {
            format!("대기 {} — {detail}{tail}", wait_label(waited_min))
        } else {
            format!("대기 {} — {detail}", wait_label(waited_min))
        };
        out.push(Notice { id, session_id: sid, title: format!("{icon} {name} · {what}"), body, first: notified == 0 });
    }
    out
}

fn wait_label(min: i64) -> String {
    if min < 60 {
        format!("{min}분")
    } else if min % 60 == 0 {
        format!("{}시간", min / 60)
    } else {
        format!("{}시간 {}분", min / 60, min % 60)
    }
}

/// 이 세션에 앱이 받을 수 있는 훅 요청이 기다리는가(같은 대기를 두 번 알리지 않게 — `lib::notify`)
pub fn has_waiting(conn: &Connection, sid: &str) -> bool {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM prompt WHERE session_id = ?1 AND state = 'waiting' AND source = 'hook')", params![sid], |r| r.get(0))
        .unwrap_or(false)
}

/// 대화 기록 꼬리 — 처음 읽을 때 이만큼만(그 앞은 판정에 쓰지 않는다)
const TAIL: u64 = 1024 * 1024;
/// 같은 호출로 볼 기록 시각의 창 — 요청 직전 30초 ~ 요청 직후 2초. 호출 줄의 시각은 모델 글이 만들어진 때라 권한 요청(훅 시작)보다 앞서고,
/// 줄은 쓰기 대기열(약 100ms)을 거쳐 요청 뒤에 파일에 나타날 수 있다. 요청 뒤에 새로 만들어진 같은 인자의 호출은 이 요청의 것이 아니다
const CALL_BEFORE_MS: i64 = 30_000;
const CALL_AFTER_MS: i64 = 2_000;

/// 기록 한 줄의 (시각, 내용 블록) — 본 대화 기록(`agent` 없음)은 하위 에이전트 줄(`isSidechain`·`agentId`)을 버리고, 하위 에이전트 기록은
/// 그 번호(`agentId`)의 줄만 받는다(2.1.296 — 하위 에이전트 기록의 줄은 모두 `isSidechain: true` · 부모 `sessionId`)
fn transcript_content<'a>(v: &'a Value, sid: &str, kind: &str, agent: Option<&str>) -> Option<(i64, &'a [Value])> {
    let side = v.get("isSidechain").and_then(Value::as_bool) == Some(true) || v.get("agentId").is_some();
    match agent {
        None if side => return None,
        Some(a) if v.get("agentId").and_then(Value::as_str) != Some(a) => return None,
        _ => {}
    }
    if v.get("sessionId").and_then(Value::as_str) != Some(sid) || v.get("type").and_then(Value::as_str) != Some(kind) { return None; }
    Some((time::ms_of_iso(v.get("timestamp")?.as_str()?)?, v.get("message")?.get("content")?.as_array()?))
}

/// Claude Code 가 경로 칸을 푸는 방식(2.1.289 `expandPath` — 앞뒤 공백 · `~` · `~/` · 작업 폴더 기준 상대 경로 · `.`/`..` 정리)을 글자 단위로 흉내 낸다
fn resolve_path(p: &str, cwd: &str) -> Option<String> {
    use std::path::Component;
    let p = p.trim();
    if p.is_empty() {
        return None;
    }
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let rooted = |s: &str| Path::new(s).is_absolute() || s.starts_with('/') || s.starts_with('\\');
    let joined = if p == "~" {
        home()?
    } else if let Some(rest) = p.strip_prefix("~/") {
        home()?.join(rest)
    } else if rooted(p) {
        PathBuf::from(p)
    } else if cwd.trim().is_empty() {
        return None;
    } else {
        Path::new(cwd.trim()).join(p)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    Some(out.to_string_lossy().into_owned())
}

/// 값 하나가 같은가 — 같은 JSON 이거나, 모델이 쓴 문자열 수·참거짓을 zod 가 값으로 바꾼 것. 객체는 훅 쪽에만 있는 칸(기본값)을 넘긴다
fn same_value(model: &Value, hook: &Value) -> bool {
    if model == hook {
        return true;
    }
    match (model, hook) {
        (Value::String(s), Value::Number(n)) => {
            let t = s.trim();
            !t.is_empty() && t.parse::<f64>().ok().zip(n.as_f64()).is_some_and(|(a, b)| a == b)
        }
        (Value::String(s), Value::Bool(b)) => (s == "true" && *b) || (s == "false" && !*b),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_value(x, y)),
        (Value::Object(a), Value::Object(b)) => a.iter().all(|(k, x)| b.get(k).is_some_and(|y| same_value(x, y))),
        _ => false,
    }
}

/// 대화 기록의 호출 인자(모델이 쓴 그대로)가 훅이 받은 입력이 될 수 있는가. 2.1.289 는 권한 확인·훅에 보정된 입력을 넘긴다 —
/// 모델이 쓴 호출을 zod 로 읽고(문자열 수·참거짓 → 값 · 기본값 칸 추가) Read·Edit·Write 의 `file_path`, NotebookEdit 의 `notebook_path` 를
/// 작업 폴더 기준 절대 경로로 바꾼다(`backfillObservableInput`). 그래서 칸마다 같은 값이거나 · 경로 칸은 `cwd` 기준으로 푼 경로가 같거나 ·
/// 강제 변환된 값이면 같다고 본다. 훅 쪽에만 있는 칸은 넘기고, 기록 쪽에만 있는 칸이 있으면 다르다. 틀려도 카드를 닫을 뿐(빈 출력 → 기존 확인 창)
/// 허용이 되지는 않는다
pub fn same_call(model: &Value, hook: &Value, cwd: &str) -> bool {
    let (Value::Object(m), Value::Object(h)) = (model, hook) else { return model == hook };
    m.iter().all(|(k, mv)| {
        let Some(hv) = h.get(k) else { return false };
        if same_value(mv, hv) {
            return true;
        }
        match (k.as_str(), mv.as_str(), hv.as_str()) {
            ("file_path" | "notebook_path", Some(a), Some(b)) => resolve_path(a, cwd).is_some_and(|x| Some(x) == resolve_path(b, cwd)),
            _ => false,
        }
    })
}

/// 대화 기록에서 이 요청의 호출을 찾는 누적 상태 — 줄을 읽는 대로 더한다(처음엔 꼬리, 그 뒤엔 새로 붙은 줄만)
#[derive(Default)]
struct CallScan {
    /// 같은 세션 본 대화의 호출 번호마다: 나온 횟수 · 이 요청의 호출일 수 있나(같은 도구 · `same_call` · 시각 창) · 처음 나온 오프셋
    uses: std::collections::HashMap<String, (usize, bool, u64)>,
    /// 요청 전에 기록된 결과(이미 끝난 호출) · 요청 뒤에 기록된 결과(터미널에서 허용해 실행 · 거부 · 중단)
    done_before: std::collections::HashSet<String>,
    done_after: std::collections::HashSet<String>,
    /// 읽을 수 없는 줄(깨짐 · 중복 키)이 있었다 — 판정하지 않는다(안전한 쪽)
    broken: bool,
}

impl CallScan {
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, offset: u64, line: &[u8], start: u64, created_ms: i64, sid: &str, agent: Option<&str>, canon: &Canon) {
        let Some(v) = unique_json(line) else {
            self.broken = true;
            return;
        };
        if let Some((at, blocks)) = transcript_content(&v, sid, "assistant", agent) {
            let near = at >= created_ms.saturating_sub(CALL_BEFORE_MS) && at <= created_ms.saturating_add(CALL_AFTER_MS);
            for b in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
                let Some(id) = b.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
                let same = near
                    && b.get("name").and_then(Value::as_str) == Some(canon.tool_name.as_str())
                    && b.get("input").is_some_and(|i| same_call(i, &canon.input, &canon.cwd));
                let e = self.uses.entry(id.to_string()).or_insert((0, false, offset));
                e.0 += 1;
                e.1 |= same;
            }
        }
        if let Some((at, blocks)) = transcript_content(&v, sid, "user", agent) {
            for b in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
                let Some(id) = b.get("tool_use_id").and_then(Value::as_str) else { continue };
                if offset < start {
                    self.done_before.insert(id.to_string());
                } else if at >= created_ms {
                    self.done_after.insert(id.to_string());
                }
            }
        }
    }

    /// (그 호출의 결과가 요청 뒤에 기록됐나, 고른 호출 번호). 후보 = 이어받은 번호 + 같은 호출로 볼 수 있는 호출 중 요청 전에 끝나지 않은 것.
    /// 후보가 하나가 아니거나(같은 인자의 병렬 호출 · 늦게 기록된 형제 호출) 그 번호가 기록에 두 번 나오면 고르지 않는다
    fn verdict(&self, start: u64, tracked: &str) -> (bool, Option<String>) {
        if self.broken {
            return (false, None);
        }
        let mut ids: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        if !tracked.is_empty() {
            ids.insert(tracked);
        }
        for (id, (_, same, first)) in &self.uses {
            if *same && (*first >= start || !self.done_before.contains(id)) {
                ids.insert(id);
            }
        }
        if ids.len() != 1 {
            return (false, None);
        }
        let id = ids.into_iter().next().unwrap_or_default();
        if self.uses.get(id).is_some_and(|u| u.0 > 1) {
            return (false, None);
        }
        (self.done_after.contains(id), Some(id.to_string()))
    }
}

/// 대화 기록을 읽어 이 요청의 호출을 찾는 판정기 — 처음 한 번만 꼬리(1 MiB)를 읽고, 그 뒤로는 마지막으로 읽은 완성 줄 다음부터
/// 새로 붙은 줄만 읽는다(훅은 최대 12시간 매초 본다 — 매번 꼬리 전체를 다시 읽고 풀지 않는다). 파일이 줄었거나 한 번에 꼬리보다 많이 늘면
/// 꼬리부터 다시 읽는다. 쓰는 중인 마지막 줄·꼬리 앞의 잘린 줄은 쓰지 않는다
#[derive(Default)]
pub struct TerminalWatch {
    pos: Option<u64>,
    scan: CallScan,
    canon: Option<Canon>,
    /// 마지막 판정에서 읽은 바이트 수(비용 확인)
    last_read: u64,
}

impl TerminalWatch {
    /// 마지막 판정에서 파일에서 읽은 바이트 수
    #[cfg(test)]
    pub fn last_read(&self) -> u64 {
        self.last_read
    }

    /// 터미널 선처리 판정 — (그 호출의 결과가 요청 뒤에 기록됐나, 이 요청의 호출로 하나만 고른 번호).
    /// 하위 에이전트 요청은 기록 경로가 그 하위 에이전트의 기록(`agent_files` 꼴)일 때만 판정한다 — 부모 기록에는 본 대화의 같은 호출이 섞인다
    pub fn check(&mut self, req: &Req) -> (bool, Option<String>) {
        use std::io::{Read, Seek, SeekFrom};
        self.last_read = 0;
        if let Some(a) = req.agent_id.as_deref() {
            if !req.transcript_path.as_deref().is_some_and(|p| is_agent_transcript(p, &req.session_id, a)) {
                return (false, None);
            }
        }
        let Some(start) = req.transcript_start else { return (false, None) };
        if self.canon.is_none() {
            self.canon = read_canonical(&req.canonical);
        }
        let Some(canon) = self.canon.clone() else { return (false, None) };
        let Some(path) = req.transcript_path.as_deref().filter(|p| !p.is_empty()) else { return (false, None) };
        let Ok(mut f) = std::fs::File::open(path) else { return (false, None) };
        let Some(len) = f.metadata().ok().map(|m| m.len()) else { return (false, None) };
        if len < start {
            return (false, None);
        }
        let (from, fresh) = match self.pos {
            Some(p) if p <= len && len - p <= TAIL => (p, false),
            _ => (len.saturating_sub(TAIL), true),
        };
        if fresh {
            self.scan = CallScan::default();
        }
        if f.seek(SeekFrom::Start(from)).is_err() {
            return (false, None);
        }
        let mut buf = Vec::new();
        if f.take(len - from).read_to_end(&mut buf).is_err() {
            return (false, None);
        }
        self.last_read = buf.len() as u64;
        let mut offset = from;
        let mut pos = from;
        for (n, line) in buf.split_inclusive(|b| *b == b'\n').enumerate() {
            let at = offset;
            offset += line.len() as u64;
            if line.last() != Some(&b'\n') {
                break; // 쓰는 중인 마지막 줄 — 다음 번에
            }
            pos = offset;
            if (fresh && from != 0 && n == 0) || line.iter().all(u8::is_ascii_whitespace) {
                continue; // 꼬리 앞의 잘린 줄
            }
            self.scan.add(at, line, start, req.created_ms, &req.session_id, req.agent_id.as_deref(), &canon);
        }
        self.pos = Some(pos);
        self.scan.verdict(start, &req.tool_use_id)
    }
}

/// 훅이 시작할 때 — 대화 기록의 길이(이 요청의 기준)와, 이미 기록에 있는 최근 30초의 미처리 호출 중 이 요청의 호출로 하나만 고른 번호.
/// assistant 줄은 권한 요청보다 먼저 저장될 수 있다. 여러 동일 호출·완료된 호출은 단서로 쓰지 않는다. 기록을 읽을 수 없으면 기준도 없다(판정 안 함)
pub fn transcript_snapshot(path: Option<&str>, sid: &str, agent: Option<&str>, tool: &str, input: &Value, cwd: &str, now: i64) -> (Option<u64>, String) {
    use std::io::{Read, Seek, SeekFrom};
    let Some(mut f) = path.filter(|p| !p.is_empty()).and_then(|p| std::fs::File::open(p).ok()) else { return (None, String::new()) };
    let Some(len) = f.metadata().ok().map(|m| m.len()) else { return (None, String::new()) };
    let from = len.saturating_sub(TAIL);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.take(TAIL).read_to_end(&mut buf).is_err() {
        return (None, String::new());
    }
    let canon = Canon { tool_name: tool.to_string(), input: input.clone(), cwd: cwd.to_string() };
    let mut scan = CallScan::default();
    let mut offset = from;
    for (n, line) in buf.split_inclusive(|b| *b == b'\n').enumerate() {
        let at = offset;
        offset += line.len() as u64;
        if (from != 0 && n == 0) || line.last() != Some(&b'\n') || line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        // 모든 줄이 요청 전 줄이다(기준 = 지금 길이)
        scan.add(at, line, len, now, sid, agent, &canon);
    }
    if scan.broken {
        return (None, String::new());
    }
    (Some(len), scan.verdict(len, "").1.unwrap_or_default())
}

/// 실제 PermissionRequest에는 tool_use_id가 없다. 같은 도구·같은 호출(`same_call`)과 이후 결과로만 판정한다.
/// 하위 에이전트 요청은 훅이 실은 그 하위 에이전트의 기록으로만(`TerminalWatch::check`).
pub fn answered_request(req: &Req) -> bool {
    terminal_check(req).0
}

/// 터미널 선처리 판정 한 번(꼬리를 읽어) — 훅의 대기 중 판정은 같은 규칙을 증분으로 읽는 `TerminalWatch`
pub fn terminal_check(req: &Req) -> (bool, Option<String>) {
    TerminalWatch::default().check(req)
}

// ── 앱 쪽: 화면에 보일 대기열 ─────────────────────────────────────────────────

/// 허용 확인 카드의 칸 하나 — 인자 원문 그대로(숨은 글자만 드러냄 · 자르지 않음)
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Section {
    pub key: String,
    pub label: String,
    pub text: String,
    /// 모델이 쓴 설명 칸(보조) — 실행되는 것은 다른 칸
    pub model_note: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AskOption {
    pub label: String,
    pub description: Option<String>,
}

/// 질문 도구 질문 하나(표시용 — 숨은 글자는 드러낸 글). 답은 문구가 아니라 **번호**로 보낸다(`AskAnswer`):
/// 드러낸 글(`⟨U+…⟩`)은 원래 문구와 달라 문구로 답하면 맞는 질문·선택지를 찾지 못한다
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AskQuestion {
    pub question: String,
    pub header: Option<String>,
    pub options: Vec<AskOption>,
    pub multi: bool,
    /// 민감해 보이는 질문(`is_sensitive`) — 직접 입력 칸을 가린다
    pub secret: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct PromptView {
    pub id: String,
    pub session_id: String,
    pub session_name: String,
    pub kind: String,
    pub state: String,
    pub decision: Option<String>,
    pub tool_name: Option<String>,
    pub grade: Option<String>,
    pub reasons: Vec<String>,
    pub mode: Option<String>,
    /// 앱이 답을 기다리는 동안 터미널 창이 뜨지 않을 수 있다 — 비동기·모르는 하위 에이전트(`Asker::AgentBlocking`) · 모르는 모드(`dialog_alongside` 의 반대).
    /// 0.13.0 까지는 "manual 이 아닌 모드" 전부였다(본 에이전트도 auto·bypass 면 30초로 끊었다)
    pub blocks_terminal: bool,
    /// 답한 곳 — desktop · phone(폰 허용 확인 `relay::perm_rpc`) · 없음
    pub answered_by: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub digest: Option<String>,
    pub sections: Vec<Section>,
    pub hidden_chars: bool,
    pub questions: Vec<AskQuestion>,
    /// 요청 파일을 읽지 못했다(훅이 막 끝남 등)
    pub missing: bool,
    /// 요청 파일은 있는데 인자를 읽을 수 없다(`read_canonical` 실패) — [허용]을 보이지 않고 [거부]·[터미널에서 답하기]만
    pub unreadable: bool,
    /// 도구가 도는 작업 폴더(표준 바이트의 `cwd` — 숨은 글자만 드러냄, 자르지 않음)
    pub cwd: String,
    /// 하위 에이전트의 요청이면 그 종류·번호(훅 입력 `agent_type`·`agent_id`)
    pub agent_type: Option<String>,
    pub agent_id: Option<String>,
    /// manual 모드에서 세션이 지금 확인을 기다리는 상태가 아니다 — 터미널에서 이미 답했을 수 있다(세션 등록부의 상태로 짐작)
    pub terminal_maybe: bool,
    /// 터미널 창이 함께 떠 있는 요청(본 에이전트 · 동기 하위 에이전트)인데 훅이 대화 기록에서 이 요청의 도구 호출을 하나로 고르지 못했다 —
    /// 터미널에서 먼저 답해도 카드가 저절로 닫히지 않을 수 있다(실제 입력에 `tool_use_id` 가 없다)
    pub terminal_untracked: bool,
    /// "항상 허용" 선택지 — Claude Code 가 준 제안 목록 그대로(`prompt_always::for_req` — 설정 켬 · 읽힘 · 숨은 글자 없음일 때만 · 등급 C 는 넓은 단계 + 경고)
    pub always: Option<crate::prompt_always::Offer>,
    /// 끝난 요청: "항상 허용"(제안 적용)으로 답했다(DB `prompt.always` 감사 기록이 있음)
    pub always_applied: bool,
    /// 끝난 요청: [허용하고 모드 바꾸기]로 바꾼 권한 모드(DB `prompt.ctl_mode`)
    pub ctl_mode: Option<String>,
    /// 하위 에이전트의 요청이면 요청자 줄(설명·깊이·띄운 요청). 본 에이전트면 없음
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentLine>,
}

/// 세션 등록부(`~/.claude/sessions/<pid>.json`)에서 읽은 그 프로세스의 상태 — busy · idle · shell · waiting, 바뀐 시각(ms, 있으면)
#[derive(Debug, Clone, PartialEq)]
pub struct RegStatus {
    pub status: String,
    pub updated_ms: Option<i64>,
}

/// 실제 등록부에서 읽는다(화면 목록용 — 시험은 바꿔 끼운다)
pub fn registry_status(pid: i64) -> Option<RegStatus> {
    let bytes = std::fs::read(paths::registry_dir().join(format!("{pid}.json"))).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let status = v.get("status")?.as_str()?.to_string();
    let updated_ms = v.get("statusUpdatedAt").and_then(|u| u.as_i64().or_else(|| u.as_str().and_then(time::ms_of_iso)));
    Some(RegStatus { status, updated_ms })
}

const LABELS: &[(&str, &str)] = &[
    ("command", "명령"),
    ("file_path", "파일"),
    ("notebook_path", "노트북"),
    ("url", "주소"),
    ("path", "경로"),
    ("pattern", "패턴"),
    ("content", "내용"),
    ("old_string", "바꿀 글"),
    ("new_string", "새 글"),
    ("new_source", "새 내용"),
    ("edits", "고칠 곳"),
    ("prompt", "지시"),
    ("query", "검색어"),
    ("timeout", "시간 제한(ms)"),
    ("run_in_background", "백그라운드 실행"),
    ("replace_all", "모두 바꾸기"),
    ("description", "설명(모델이 쓴 것)"),
];

/// 인자 원문을 칸으로 — 모든 최상위 칸을 빠짐없이(글이면 그대로, 아니면 들여 쓴 JSON). 아는 칸이 앞, 모델이 쓴 설명은 맨 뒤
pub fn sections_of(input: &Value) -> (Vec<Section>, bool) {
    let Some(obj) = input.as_object() else {
        let (t, h) = reveal(&serde_json::to_string_pretty(input).unwrap_or_default());
        return (vec![Section { key: String::new(), label: "인자".into(), text: t, model_note: false }], h);
    };
    let rank = |k: &str| {
        if k == "description" {
            return usize::MAX;
        }
        LABELS.iter().position(|(n, _)| *n == k).unwrap_or(LABELS.len())
    };
    let mut keys: Vec<(usize, usize, &String)> = obj.keys().enumerate().map(|(i, k)| (rank(k), i, k)).collect();
    keys.sort();
    let mut hidden = false;
    let out = keys
        .into_iter()
        .map(|(_, _, k)| {
            let v = &obj[k];
            let raw = match v {
                Value::String(s) => s.clone(),
                _ => serde_json::to_string_pretty(v).unwrap_or_default(),
            };
            let (text, h) = reveal(&raw);
            let (kr, h2) = reveal(k);
            hidden |= h || h2;
            let label = LABELS.iter().find(|(n, _)| n == k).map(|(_, l)| l.to_string()).unwrap_or(kr);
            Section { key: k.clone(), label, text, model_note: k == "description" }
        })
        .collect();
    (out, hidden)
}

/// 질문 도구의 질문들(표시용 — 원문 그대로, 숨은 글자는 드러냄)
pub fn ask_questions(input: &Value) -> Vec<AskQuestion> {
    let r = |s: Option<&str>| s.map(|x| reveal(x).0);
    input
        .get("questions")
        .and_then(Value::as_array)
        .map(|qs| {
            qs.iter()
                .map(|q| {
                    let question = r(q.get("question").and_then(Value::as_str)).unwrap_or_default();
                    AskQuestion {
                        secret: is_sensitive(&question),
                        header: r(q.get("header").and_then(Value::as_str)),
                        options: q
                            .get("options")
                            .and_then(Value::as_array)
                            .map(|os| {
                                os.iter()
                                    .map(|o| AskOption {
                                        label: r(o.get("label").and_then(Value::as_str)).unwrap_or_default(),
                                        description: r(o.get("description").and_then(Value::as_str)),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                        multi: q.get("multiSelect").and_then(Value::as_bool) == Some(true),
                        question,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 화면 대기열 — 기다리는 훅 요청(오래된 것 먼저) + 2분 안에 끝난 것(카드가 결과를 잠깐 보이게). 등록부 단서 없이(시험용)
#[cfg(test)]
pub fn list(conn: &Connection, dir: &Path, now_ms: i64) -> Vec<PromptView> {
    list_with(conn, dir, now_ms, &|_| None)
}

/// 터미널에서 이미 답했을 수 있나 — manual 모드(확인 창이 함께 떠 있다)에서, 요청이 생긴 뒤 세션 상태가 "확인 대기"가 아닌 것으로 바뀌었으면.
/// 등록부의 상태는 세션 전체의 것이라(다른 확인 창 · 하위 에이전트) 짐작일 뿐이다 — 단추는 그대로 두고 안내만 한다
fn terminal_maybe(r: &Req, now_ms: i64, status: &dyn Fn(i64) -> Option<RegStatus>) -> bool {
    // 등록부 상태는 본 대화의 것이다 — 하위 에이전트 요청의 단서가 아니다
    if r.asker() != Asker::Main || !dialog_alongside(r.mode.as_deref(), Asker::Main) || now_ms - r.created_ms < 3_000 {
        return false;
    }
    let Some(s) = r.claude_pid.and_then(status) else { return false };
    s.status != "waiting" && s.updated_ms.is_none_or(|u| u >= r.created_ms)
}

/// `list` — 세션 등록부 읽기를 바꿔 끼울 수 있게(화면 명령은 실제 등록부, 시험은 가짜)
pub fn list_with(conn: &Connection, dir: &Path, now_ms: i64, status: &dyn Fn(i64) -> Option<RegStatus>) -> Vec<PromptView> {
    type Row = (String, String, String, String, Option<String>, Option<String>, Option<String>, Option<String>, String, Option<String>, Option<String>, (Option<String>, Option<String>, Option<String>, Option<String>));
    let since = ms_iso(now_ms - 120_000);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT id, session_id, kind, state, decision, tool_name, grade, mode, created_at, expires_at, digest, agent_id, answered_by, always, ctl_mode FROM prompt
              WHERE source = 'hook' AND (state = 'waiting' OR COALESCE(answered_at, created_at) >= ?1)
              ORDER BY created_at LIMIT 50",
        )
        .and_then(|mut st| {
            st.query_map(params![since], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, (r.get(11)?, r.get(12)?, r.get(13)?, r.get(14)?)))
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    rows.into_iter()
        .map(|(id, sid, kind, state, decision, tool, grade_s, mode, created, expires, digest, (agent, by, always_audit, ctl_mode))| {
            let mut v = PromptView {
                session_name: session_name(conn, &sid),
                // 하위 에이전트가 동기인지는 요청 파일(`agent_shape`)에서 — 읽기 전에는 막는 쪽
                blocks_terminal: !dialog_alongside(mode.as_deref(), Asker::of(agent.as_deref(), None)),
                answered_by: by.map(|b| if b.starts_with("phone") { "phone".to_string() } else { b }),
                id: id.clone(),
                session_id: sid,
                kind: kind.clone(),
                state: state.clone(),
                decision,
                tool_name: tool.clone(),
                grade: grade_s,
                reasons: vec![],
                mode,
                created_at: created,
                expires_at: expires,
                digest: digest.clone(),
                sections: vec![],
                hidden_chars: false,
                questions: vec![],
                missing: false,
                unreadable: false,
                cwd: String::new(),
                agent_type: None,
                agent_id: None,
                terminal_maybe: false,
                terminal_untracked: false,
                always: None,
                always_applied: always_audit.is_some(),
                ctl_mode,
                agent: None,
            };
            if state == "waiting" {
                match read_req(dir, &id).filter(|r| req_ok(r, &id) && Some(&r.digest) == digest.as_ref()) {
                    Some(r) => {
                        let rv = |s: Option<&str>| s.map(|x| reveal(x).0);
                        v.agent_type = rv(r.agent_type.as_deref());
                        v.agent_id = rv(r.agent_id.as_deref());
                        v.agent = agent_line(conn, &r);
                        v.terminal_maybe = terminal_maybe(&r, now_ms, status);
                        v.blocks_terminal = !dialog_alongside(r.mode.as_deref(), r.asker());
                        // 호출 줄은 쓰기 대기열 때문에 요청 뒤에 기록될 수 있다 — 훅이 매초 다시 찾으므로 3초 동안은 안내하지 않는다.
                        // 동기 하위 에이전트도 같다(훅이 그 하위 에이전트의 기록에서 찾는다)
                        v.terminal_untracked = dialog_alongside(r.mode.as_deref(), r.asker()) && r.tool_use_id.is_empty() && now_ms - r.created_ms >= 3_000;
                        // 카드에 보이는 인자·작업 폴더는 digest 를 낸 표준 바이트에서만 — 읽지 못하면 아무것도 지어내지 않는다(null 로 보이지 않는다)
                        match read_canonical(&r.canonical) {
                            Some(c) => {
                                let (cwd, h0) = reveal(&c.cwd);
                                v.cwd = cwd;
                                if kind == "allow" {
                                    let (g, why) = grade(&c.tool_name, &c.input);
                                    v.grade = Some(g.as_str().into());
                                    v.reasons = why;
                                    let (secs, hidden) = sections_of(&c.input);
                                    v.sections = secs;
                                    v.hidden_chars = hidden || h0;
                                } else {
                                    v.questions = ask_questions(&c.input);
                                    v.hidden_chars = h0 || v.questions.iter().any(|q| q.question.contains("⟨U+") || q.options.iter().any(|o| o.label.contains("⟨U+")));
                                }
                            }
                            None => {
                                v.unreadable = true;
                                v.cwd = reveal(&r.cwd).0;
                                if kind == "allow" {
                                    v.grade = Some(Grade::C.as_str().into());
                                    v.reasons = vec![UNREADABLE.into()];
                                }
                            }
                        }
                        v.hidden_chars |= [&v.agent_type, &v.agent_id, &v.agent.as_ref().and_then(|a| a.desc.clone())]
                            .iter()
                            .any(|x| x.as_deref().is_some_and(|s| s.contains("⟨U+")));
                        if !v.unreadable && !v.hidden_chars {
                            v.always = crate::prompt_always::for_req(conn, &r);
                        }
                    }
                    None => v.missing = true,
                }
            }
            v
        })
        .collect()
}

// ── 앱 쪽: 답하기 ────────────────────────────────────────────────────────────

/// 질문 도구 질문 하나의 답(화면 → 앱) — 질문·선택지는 **번호**(화면 목록의 순서 = 원래 질문의 순서)로 고른다.
/// 화면은 숨은 글자를 `⟨U+…⟩` 로 드러내 보이므로 그 글을 돌려받으면 원래 문구와 맞지 않는다. 열쇠(질문 문구)·값(선택지 글)은 앱이 원문에서 꺼낸다
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct AskAnswer {
    /// 질문 번호(0부터)
    pub index: usize,
    /// 고른 선택지 번호(0부터)
    #[serde(default)]
    pub choice: Vec<usize>,
    #[serde(default)]
    pub other: Option<String>,
}

/// 원래 질문(원문)과 화면의 답으로 `answers{질문 문구: 답}` — 한 개 고름은 글, 여러 개 고름은 배열(선택지 순서 + 직접 입력 맨 뒤).
/// 모든 질문에 답해야 하고, 없는 선택지·없는 질문·빈 답·제어 문자·너무 긴 답(훅과 같은 상한 `ask_value_ok`)은 거절
pub fn ask_answers(input: &Value, answers: &[AskAnswer]) -> Result<serde_json::Map<String, Value>, String> {
    let qs = input.get("questions").and_then(Value::as_array).ok_or("질문이 없습니다")?;
    if answers.len() != qs.len() {
        return Err("모든 질문에 답하세요".into());
    }
    let mut out = serde_json::Map::new();
    for (qi, q) in qs.iter().enumerate() {
        let text = q.get("question").and_then(Value::as_str).ok_or("질문 형식 오류")?;
        let mut mine = answers.iter().filter(|a| a.index == qi);
        let a = mine.next().ok_or("모든 질문에 답하세요")?;
        if mine.next().is_some() {
            return Err("한 질문에 답이 둘 있습니다".into());
        }
        let labels: Vec<&str> = q.get("options").and_then(Value::as_array).map(|os| os.iter().filter_map(|o| o.get("label").and_then(Value::as_str)).collect()).unwrap_or_default();
        let multi = q.get("multiSelect").and_then(Value::as_bool) == Some(true);
        if a.choice.iter().any(|c| *c >= labels.len()) {
            return Err("없는 선택지를 골랐습니다".into());
        }
        let other = a.other.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if let Some(o) = other {
            if o.chars().count() > MAX_ANSWER || o.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
                return Err(format!("직접 입력이 너무 길거나({MAX_ANSWER}자까지) 제어 문자가 있습니다"));
            }
        }
        let picked: Vec<String> = labels.iter().enumerate().filter(|(k, _)| a.choice.contains(k)).map(|(_, l)| l.to_string()).collect();
        if picked.len() != a.choice.len() {
            return Err("같은 선택지를 두 번 골랐습니다".into());
        }
        if picked.iter().any(|l| !ask_value_ok(l)) {
            return Err(format!("선택지가 너무 깁니다({MAX_ASK_VALUE}자까지) — 터미널에서 답하세요"));
        }
        let v = if multi {
            let mut all: Vec<Value> = picked.into_iter().map(Value::String).collect();
            if let Some(o) = other {
                all.push(Value::String(o.to_string()));
            }
            if all.is_empty() {
                return Err("모든 질문에 답하세요".into());
            }
            Value::Array(all)
        } else {
            match (picked.as_slice(), other) {
                ([one], None) => Value::String(one.clone()),
                ([], Some(o)) => Value::String(o.to_string()),
                ([], None) => return Err("모든 질문에 답하세요".into()),
                _ => return Err("하나만 고를 수 있습니다".into()),
            }
        };
        if out.insert(text.to_string(), v).is_some() {
            return Err("같은 문구의 질문이 둘 있습니다".into());
        }
    }
    Ok(out)
}

/// 답을 받지 못한 까닭 — 화면(`answer`)은 글로, 폰(`relay::perm_rpc`)은 사유 코드로 바꾼다
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerErr {
    /// 번호 형식 오류
    BadId,
    /// 없는 요청 · 훅 출처가 아님
    NotFound,
    /// 이미 처리됨(다른 쪽이 먼저 답함 · 끝남)
    Closed,
    /// 화면(폰)이 본 요청과 다르다
    Mismatch,
    /// 훅이 이미 끝났거나 대기 시간이 지났다 — 이제 터미널에서만
    Ended,
    /// 인자를 읽을 수 없어 허용·답 보내기는 못 한다(거부·터미널은 된다)
    Unreadable(String),
    /// 결정·답 형식이 이 요청에 맞지 않는다(글은 사람에게 보이는 까닭)
    Bad(String),
    /// DB·파일 쓰기 실패(다시 누르면 된다)
    Io(String),
}

impl std::fmt::Display for AnswerErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnswerErr::BadId => f.write_str("요청 번호 형식 오류"),
            AnswerErr::NotFound => f.write_str("요청을 찾을 수 없습니다"),
            AnswerErr::Closed => f.write_str("이미 처리된 요청입니다"),
            AnswerErr::Mismatch => f.write_str("화면에 보인 내용과 요청이 다릅니다 — 다시 열어 확인하세요"),
            AnswerErr::Ended => f.write_str("요청이 끝났습니다 — 이제 터미널에서만 답할 수 있습니다"),
            AnswerErr::Unreadable(s) | AnswerErr::Bad(s) | AnswerErr::Io(s) => f.write_str(s),
        }
    }
}

/// 답한 곳 — DB `prompt.answered_by` 에 `desktop` · `phone:<기기 pid>` 로 남는다(폰 목록의 "누가 답했나"·"이 기기가 답했나")
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsweredBy<'a> {
    Desktop,
    Phone(&'a str),
}

impl AnsweredBy<'_> {
    fn column(self) -> String {
        match self {
            AnsweredBy::Desktop => "desktop".into(),
            AnsweredBy::Phone(pid) => format!("phone:{pid}"),
        }
    }
}

/// 사람이 카드에서 누른 결정 → 상태 한 번 바꾸기(대기 → 끝) + 응답 파일. 두 번째 누름·늦은 누름·화면과 다른 대상은 거절.
/// `decision`: allow(허용 · 질문엔 답 보내기) · deny(거부 — 허용 확인만) · pass(터미널에서 답하기) · decline(답하지 않겠습니다 — `must::decline` 이 확인 단계 뒤에 부른다)
pub fn answer(conn: &Connection, dir: &Path, id: &str, digest: &str, decision: &str, answers: Option<&[AskAnswer]>, now_ms: i64) -> Result<String, String> {
    answer_with(conn, dir, id, digest, decision, answers, now_ms, &|c| c.execute_batch("COMMIT"))
}

/// [`answer`] — 답한 곳을 정해서(폰 `relay::perm_rpc` · PC 화면 명령 `prompt_answer` 가 부른다). 응답 파일·상태 기계·검사는 PC 화면과 **같은 함수**다.
/// "항상 허용"(`always` = 사람이 본 제안 목록의 digest — `prompt_always::Offer::digest`)이 있으면 허용 확인의 허용에만 —
/// 그 요청에 지금 낼 수 있는 선택지(`prompt_always::for_req`)의 digest 와 같고, 폰이면 그 기기의 범위(`prompt_always::phone_allows`) 안이어야 한다.
/// 응답 파일엔 digest 만 싣는다(규칙 글은 훅이 자기가 받은 원문에서 낸다)
#[allow(clippy::too_many_arguments)]
pub fn answer_by(
    conn: &Connection,
    dir: &Path,
    id: &str,
    digest: &str,
    decision: &str,
    answers: Option<&[AskAnswer]>,
    always: Option<&str>,
    now_ms: i64,
    by: AnsweredBy,
) -> Result<String, AnswerErr> {
    answer_core(conn, dir, id, digest, decision, answers, always, None, now_ms, by, &|c| c.execute_batch("COMMIT"))
}

/// [허용하고 모드 바꾸기](세션 제어, 0.14.0) — 허용 확인을 허용하면서 그 세션의 권한 모드를 `mode` 로 바꾼다(즉시 — 훅이 setMode 를 지어 낸다).
/// 검사·상태 기계·응답 파일은 [`answer_by`] 와 같은 함수다. `mode` 는 `session_ctl::CLAUDE_MODES` 안의 이름만 · 허용 확인의 허용에만.
/// bypassPermissions 는 그 세션이 bypass 를 쓸 수 있게 시작했을 때만 Claude Code 가 받는다(아니면 무시하고 허용만 — 2.1.296 실측)
pub fn answer_mode_by(conn: &Connection, dir: &Path, id: &str, digest: &str, mode: &str, now_ms: i64, by: AnsweredBy) -> Result<String, AnswerErr> {
    answer_core(conn, dir, id, digest, "allow", None, None, Some(mode), now_ms, by, &|c| c.execute_batch("COMMIT"))
}

/// `answer` — COMMIT 을 바꿔 끼울 수 있게(시험이 실패를 주입한다)
#[allow(clippy::too_many_arguments)]
fn answer_with(
    conn: &Connection,
    dir: &Path,
    id: &str,
    digest: &str,
    decision: &str,
    answers: Option<&[AskAnswer]>,
    now_ms: i64,
    commit: &dyn Fn(&Connection) -> rusqlite::Result<()>,
) -> Result<String, String> {
    answer_core(conn, dir, id, digest, decision, answers, None, None, now_ms, AnsweredBy::Desktop, commit).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn answer_core(
    conn: &Connection,
    dir: &Path,
    id: &str,
    digest: &str,
    decision: &str,
    answers: Option<&[AskAnswer]>,
    always: Option<&str>,
    mode: Option<&str>,
    now_ms: i64,
    by: AnsweredBy,
    commit: &dyn Fn(&Connection) -> rusqlite::Result<()>,
) -> Result<String, AnswerErr> {
    if !valid_id(id) {
        return Err(AnswerErr::BadId);
    }
    let row: Option<(String, String, String, Option<String>, Option<String>)> = conn
        .query_row("SELECT kind, source, state, digest, nonce FROM prompt WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .optional()
        .map_err(|e| AnswerErr::Io(e.to_string()))?;
    let Some((kind, source, state, row_digest, nonce)) = row else { return Err(AnswerErr::NotFound) };
    if source != "hook" {
        return Err(AnswerErr::NotFound);
    }
    if state != "waiting" {
        return Err(AnswerErr::Closed);
    }
    if row_digest.as_deref() != Some(digest) {
        return Err(AnswerErr::Mismatch);
    }
    let Some(req) = read_req(dir, id).filter(|r| req_ok(r, id) && r.digest == digest && Some(&r.nonce) == nonce.as_ref()) else {
        return Err(AnswerErr::Ended);
    };
    if now_ms >= req.expires_ms {
        return Err(AnswerErr::Ended);
    }
    // 카드가 보인 인자 = digest 를 낸 표준 바이트를 읽은 것. 읽지 못하면 허용·답 보내기는 하지 않는다 — 거부·터미널은 된다
    let canon = read_canonical(&req.canonical);
    let ans = match (kind.as_str(), decision) {
        ("allow", "allow") if canon.is_none() => return Err(AnswerErr::Unreadable(format!("{UNREADABLE} — [거부]나 [터미널에서 답하기]를 쓰세요"))),
        // decline = [답하지 않겠습니다] — 허용 확인·질문 도구 모두 훅이 거부(deny + `must::DECLINE_NOTE`)로 알린다. 답은 싣지 않는다
        (_, "pass") | ("allow", "allow" | "deny") | ("allow" | "choice", "decline") => {
            if answers.is_some_and(|a| !a.is_empty()) {
                return Err(AnswerErr::Bad("이 요청에는 답을 실을 수 없습니다".into()));
            }
            None
        }
        ("choice", "allow") => {
            let c = canon.ok_or_else(|| AnswerErr::Unreadable(format!("{UNREADABLE} — [터미널에서 답하기]를 쓰세요")))?;
            Some(ask_answers(&c.input, answers.unwrap_or(&[])).map_err(AnswerErr::Bad)?)
        }
        _ => return Err(AnswerErr::Bad("할 수 없는 결정입니다".into())),
    };
    // "항상 허용" — 지금 이 요청에 낼 수 있는 선택지(설정 · 읽힘 · 숨은 글자 · 제안 꼴)와 사람이 본 digest 가 같을 때만, 폰은 그 기기의 범위 안에서만
    let audit = match always {
        None => None,
        Some(d) => {
            if !(kind == "allow" && decision == "allow") {
                return Err(AnswerErr::Bad("'항상 허용'은 허용 확인의 허용에만 쓸 수 있습니다".into()));
            }
            let offer = crate::prompt_always::for_req(conn, &req).ok_or_else(|| AnswerErr::Bad(ALWAYS_NONE.into()))?;
            if offer.digest != d {
                return Err(AnswerErr::Mismatch);
            }
            if let AnsweredBy::Phone(pid) = by {
                crate::prompt_always::phone_allows(conn, pid, &offer).map_err(AnswerErr::Bad)?;
            }
            Some(crate::prompt_always::audit(&offer))
        }
    };
    // 모드 바꾸기 — 허용 확인의 허용에만 · 닫힌 목록의 이름만 · "항상 허용"과 함께는 안 된다(한 응답에 하나)
    if let Some(m) = mode {
        if !(kind == "allow" && decision == "allow") || always.is_some() {
            return Err(AnswerErr::Bad("모드 바꾸기는 허용 확인의 허용에만 쓸 수 있습니다".into()));
        }
        if !crate::session_ctl::CLAUDE_MODES.contains(&m) {
            return Err(AnswerErr::Bad("모르는 권한 모드입니다".into()));
        }
        // 하위 에이전트의 요청에서 낸 setMode 가 어느 쪽(본 대화 · 그 하위 에이전트)에 먹는지는 실측하지 않았다 — 본 대화의 요청에만
        if req.agent_id.is_some() {
            return Err(AnswerErr::Bad("하위 에이전트의 요청에서는 모드를 바꾸지 않습니다 — 본 대화의 허용 확인에서 바꾸세요".into()));
        }
    }
    let res = Res {
        v: 1,
        id: id.to_string(),
        nonce: req.nonce.clone(),
        digest: req.digest.clone(),
        decision: decision.to_string(),
        answers: ans,
        always: audit.as_ref().and(always.map(str::to_string)),
        mode: mode.map(str::to_string),
    };
    let bytes = serde_json::to_vec(&res).map_err(|e| AnswerErr::Io(e.to_string()))?;
    let next = if decision == "pass" { "cancelled" } else { "answered" };
    // 순서: 상태 바꾸기를 **먼저 COMMIT** 하고 그다음 응답 파일을 쓴다. 훅은 응답 파일을 250ms 마다 집어 가므로,
    // 파일을 먼저 쓰면 COMMIT 이 실패해도 훅이 이미 허용을 냈을 수 있다(DB 는 되돌아가 "대기"인데 도구는 실행됨).
    // 파일 쓰기가 실패하면 상태를 대기로 되돌린다(되돌리기도 실패하면 훅은 시간이 지나 끝나고 `finalize` 가 만료로 고친다)
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| AnswerErr::Io(e.to_string()))?;
    let changed = conn
        .execute(
            "UPDATE prompt SET state = ?2, decision = ?3, answered_at = ?4, answered_by = ?5, always = ?6, ctl_mode = ?7 WHERE id = ?1 AND state = 'waiting'",
            params![id, next, decision, ms_iso(now_ms), by.column(), audit, mode],
        )
        .map_err(|e| e.to_string());
    match changed {
        Ok(1) => {}
        Ok(_) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(AnswerErr::Closed);
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(AnswerErr::Io(e));
        }
    }
    if let Err(e) = commit(conn) {
        let _ = conn.execute_batch("ROLLBACK");
        return Err(AnswerErr::Io(format!("답을 기록하지 못했습니다 — 다시 누르세요({e})")));
    }
    if let Err(e) = write_atomic(&file(dir, id, "res"), &bytes) {
        let _ = conn.execute(
            "UPDATE prompt SET state = 'waiting', decision = NULL, answered_at = NULL, answered_by = NULL, always = NULL, ctl_mode = NULL WHERE id = ?1 AND state = ?2",
            params![id, next],
        );
        return Err(AnswerErr::Io(format!("응답을 쓰지 못했습니다: {e}")));
    }
    if let Some(m) = mode {
        if let Ok(sid) = conn.query_row("SELECT session_id FROM prompt WHERE id = ?1", params![id], |r| r.get::<_, String>(0)) {
            if crate::session_ctl::is_full(m) {
                // 전부 허용으로 바꿨으면 세션 덮어쓰기에도 남긴다(감사 줄 포함) — 실행 중 세션과 다음 이어 실행이 같은 모드이고,
                // 폰 말의 PC 확인 규칙(`grants::needs_pc_confirm` — `bypass_override`·`phone_full_override`)이 다음 훅 사건을 기다리지 않고 바로 본다
                if crate::session_ctl::set(conn, &sid, "mode", Some(m), &by.column(), "dialog", &ms_iso(now_ms)).is_err() {
                    let _ = crate::session_ctl::log(conn, &sid, &by.column(), "dialog", "mode", Some(m), &ms_iso(now_ms));
                }
            } else {
                let _ = crate::session_ctl::log(conn, &sid, &by.column(), "dialog", "mode", Some(m), &ms_iso(now_ms));
            }
        }
    }
    Ok(next.to_string())
}

// ── 앱 쪽: 본문 선택지·설문 답 보내기 ─────────────────────────────────────────

/// 끝난 응답 끝의 선택지·설문에 답한다 — 지은 글 한 개를 그 결과에 단 답장으로 기존 전달 대기열에. 보낸 기록(`prompt`, source text)엔 답 값을 남기지 않는다
pub fn submit_text(conn: &Connection, sid: &str, turn_id: i64, questions: &[Question], answers: &[Answer]) -> Result<Value, String> {
    let body = check_and_compose(questions, answers)?;
    // 응답에 값이 다시 적혀도 이 앱 DB 에는 가린 채로 — 가릴 질문 번호만 남긴다(값은 수집 때 대화 기록의 이 답 줄에서 다시 읽는다).
    // 대기열에 넣기 전에 남겨 대화 기록에 줄이 생길 때 규칙이 이미 있게 한다
    save_echo_rule(conn, sid, &body, questions)?;
    let out = crate::conoti::accept_desktop(conn, sid, &body, &[], Some((turn_id, "response")))?;
    let rid = out.get("rid").and_then(Value::as_str).unwrap_or("").to_string();
    let kind = if questions.len() == 1 && questions[0].kind != QKind::Text { "choice" } else { "survey" };
    let qs: Vec<Value> = questions.iter().map(|q| json!({"text": clip(&one_line(&q.text), Q_CLIP), "kind": q.kind, "secret": q.secret})).collect();
    let secret_n = questions.iter().filter(|q| q.secret).count() as i64;
    let now = time::now_iso();
    conn.execute(
        "INSERT INTO prompt (id, session_id, turn_id, kind, source, n, secret_n, questions, state, decision, created_at, answered_at, answered_by, reply_id)
         VALUES (?1, ?2, ?3, ?4, 'text', ?5, ?6, ?7, 'answered', 'answer', ?8, ?8, 'desktop', ?9)",
        params![
            crate::relay::hex(&crate::relay::random::<16>()),
            sid,
            turn_id,
            kind,
            questions.len() as i64,
            secret_n,
            serde_json::to_string(&qs).unwrap_or_default(),
            now,
            rid
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({"rid": rid, "state": out.get("state").cloned().unwrap_or(Value::Null)}))
}

/// 이 세션에서 보낸 설문·선택 답과 그 전달 상태(카드가 "전달 중 · 전달됨"을 보인다)
pub fn sent_for(conn: &Connection, sid: &str) -> Vec<Value> {
    // 보낸 말 줄이 지워졌으면(거절된 줄의 [지우기] · 보낸 메시지 기록 지우기) 전달을 본 답은 "delivered", 아니면 "gone"(전달 기록 없음 —
    // 카드가 편집 상태로 돌아가 고치거나 다시 보낸다). NULL 을 주면 카드가 "전달 확인 중"으로 굳었다
    conn.prepare(
        "SELECT p.turn_id, p.reply_id, p.created_at,
                COALESCE(r.state, CASE WHEN p.delivered_at IS NOT NULL THEN 'delivered' ELSE 'gone' END), r.note
           FROM prompt p LEFT JOIN conoti_reply r ON r.reply_id = p.reply_id
          WHERE p.session_id = ?1 AND p.source = 'text' ORDER BY p.created_at DESC LIMIT 50",
    )
    .and_then(|mut st| {
        st.query_map(params![sid], |r| {
            Ok(json!({
                "turn_id": r.get::<_, Option<i64>>(0)?,
                "rid": r.get::<_, Option<String>>(1)?,
                "at": r.get::<_, String>(2)?,
                // 보낸 말 줄이 지워졌으면 delivered(전달을 봤음) · gone(전달 기록 없음)
                "state": r.get::<_, Option<String>>(3)?,
                "note": r.get::<_, Option<String>>(4)?,
            }))
        })
        .map(|r| r.flatten().collect())
    })
    .unwrap_or_default()
}

/// 보낸 설문 답이 세션에 전달됐음(보낸 말 줄이 전달됨·처리됨)을 남긴다 — 그 줄을 지워도 카드가 "전달됨"으로 남게.
/// `rid` 를 주면 그 줄만(보낸 메시지 기록을 지우기 직전), 없으면 전부(앱 틱)
pub fn note_delivered(conn: &Connection, rid: Option<&str>) {
    let _ = conn.execute(
        "UPDATE prompt SET delivered_at = ?1 WHERE source = 'text' AND delivered_at IS NULL AND reply_id IN
           (SELECT reply_id FROM conoti_reply WHERE state IN ('delivered', 'handled') AND (?2 IS NULL OR reply_id = ?2))",
        params![time::now_iso(), rid],
    );
}

/// 민감 칸이 있는 보낸 답 — 전달이 끝났거나(전달됨·처리됨) 보내지 못하면 보낸 말 줄의 값을 가린다(한 번). 가린 수
pub fn scrub_sent(conn: &Connection) -> usize {
    note_delivered(conn, None);
    let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> = conn
        .prepare(
            "SELECT p.id, p.reply_id, r.state, r.text FROM prompt p LEFT JOIN conoti_reply r ON r.reply_id = p.reply_id
              WHERE p.source = 'text' AND p.secret_n > 0 AND p.scrubbed = 0",
        )
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut n = 0;
    let mut erased = false;
    for (id, rid, state, text) in rows {
        // 아직 넣는 중·확인 대기면 원문이 있어야 전달된다
        if matches!(state.as_deref(), Some("delivering" | "confirm")) {
            continue;
        }
        if let (Some(rid), Some(text)) = (rid, text) {
            let masked = mask_secrets(&text);
            if masked != text {
                erased |= conn.execute("UPDATE conoti_reply SET text = ?2 WHERE reply_id = ?1", params![rid, masked]).unwrap_or(0) > 0;
            }
        }
        let _ = conn.execute("UPDATE prompt SET scrubbed = 1 WHERE id = ?1", params![id]);
        n += 1;
    }
    // 가린 값의 옛 판이 WAL 파일에 남지 않게 곧바로 DB 로 옮기고 비운다(잠금은 기다리지 않는다 — `db::forget_wal`). DB 쪽은 같은 페이지 안 빈 자리만
    // `secure_delete = FAST` 가 지운다 — 4KB 넘는 글의 넘친 부분(overflow 페이지)은 다시 쓰이거나 VACUUM 할 때까지 남을 수 있다
    if erased {
        crate::db::forget_wal(conn);
    }
    n
}

/// 민감 칸이 든 답 글인가(`compose_answer` 꼴 — 머리말·답장 줄이 붙어 있어도) — 대기 훅 안내(`wake::wake_text`)·명령줄 전달 막기(`deliver::argv_ok`)
pub fn has_secret_answer(text: &str) -> bool {
    mask_secrets(text) != text
}

// ── 민감 답 메아리 가림 ───────────────────────────────────────────
//
// 모델이 부탁(`SECRET_NOTE`)을 어기고 보낸 민감 값을 응답에 다시 적어도 이 앱의 DB 에는 가린 채로 남게 한다(그 답을 받아 처리한 요청에서만).
// 값은 어디에도 저장하지 않고, 보낸 답 글마다 "어느 질문의 답을 가릴지"(자유 입력 민감 칸의 질문 번호)만 DB `echo_rule` 에 남긴다 — 열쇠는
// 값을 뺀 답 글(`mask_secrets`)의 SHA-256. 수집기는 대화 기록에서 그 답 요청의 보낸 말(앱 머리말이 붙은 말)을 읽을 때마다 그 줄에서 값을 다시 꺼내
// 가린다 — 앱을 다시 켜 열린 요청을 첫 줄부터 다시 읽거나(`source_file.offset`) `PARSER_VERSION` 을 올려 다시 읽어도 같은 가림이 다시 적용된다
// (고치기 전에는 값을 앱 메모리에만 기억해, 다시 읽으면 이미 가린 응답을 원값으로 덮어썼다). 규칙이 없는 답 글(옛 판이 보냈거나 세션을 지운 뒤)은
// `[민감]` 질문의 답 전부를 가린다(선택형 답까지 — 덜 가리는 쪽으로 틀리지 않게).

/// 응답에서 가릴 민감 값의 최소 길이(글자) — 더 짧은 값(예: "3")은 응답의 다른 글까지 가리게 되어 가리지 않는다
pub const SECRET_MIN_CHARS: usize = 6;
const SECRET_SHOWN: &str = "●●●●";

/// 가릴 만한 값인가 — 6글자 이상이고 숫자·기호(공백 포함 — 여러 낱말)가 있을 때만. 영문자만·한글만인 한 낱말은 일반 글과 겹쳐 가리지 않는다
fn echo_value_ok(v: &str) -> bool {
    v != NO_ANSWER && v.chars().count() >= SECRET_MIN_CHARS
        && v.chars().any(|c| c.is_numeric() || (!c.is_alphanumeric() && c != '_'))
}

/// 답 글에서 답 부분(머리 줄 ~ 맨 끝 부탁 줄) — 앞의 답장 줄·뒤의 첨부 목록은 뺀다
fn answer_scope(body: &str) -> &str {
    let mut offset = 0;
    let mut start = None;
    for line in body.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == ANSWER_HEAD { start = Some(offset); break; }
        offset += line.len();
    }
    let Some(start) = start else { return ""; };
    let rest = &body[start..];
    let end = rest.find(&format!("\n{SECRET_NOTE}")).map(|i| i + 1 + SECRET_NOTE.len()).unwrap_or(rest.len());
    &rest[..end]
}

/// `N. … [민감]` 질문 줄의 번호(1부터)
fn secret_question_number(l: &str) -> Option<u32> {
    if !(is_question_line(l) && l.ends_with(&format!(" {SECRET_MARK}"))) {
        return None;
    }
    l.split('.').next()?.parse().ok()
}

/// 답 부분에서 `[민감]` 질문마다 답 줄(들여쓰기를 뗀 값) — `mask_secrets` 가 가리는 바로 그 줄들
fn secret_answer_lines(scope: &str) -> Vec<(u32, Vec<String>)> {
    let lines: Vec<&str> = scope.split('\n').collect();
    let Some(start) = lines.iter().position(|l| *l == ANSWER_HEAD) else { return vec![] };
    let mut out: Vec<(u32, Vec<String>)> = Vec::new();
    let mut cur: Option<usize> = None;
    for l in &lines[start + 1..] {
        if let Some(i) = cur {
            if l.starts_with(ARROW) || l.starts_with(CONT) {
                let v = l[if l.starts_with(ARROW) { ARROW.len() } else { CONT.len() }..].trim_matches(WS).to_string();
                out[i].1.push(v);
                continue;
            }
        }
        cur = secret_question_number(l).map(|n| {
            out.push((n, Vec::new()));
            out.len() - 1
        });
    }
    out
}

/// 답 줄들에서 가릴 값 — 줄마다 · `기타: ` 를 뗀 값 · 여러 줄이면 합친 글
fn echo_values(lines: &[String], out: &mut Vec<String>) {
    for v in lines {
        if let Some(rest) = v.strip_prefix(OTHER) {
            out.push(rest.trim_matches(WS).to_string());
        }
        out.push(v.clone());
    }
    if lines.len() > 1 {
        out.push(lines.join("\n"));
    }
}

/// 가릴 값 정리 — 기준에 맞는 값만, 긴 값부터(짧은 값이 긴 값의 일부를 먼저 가리지 않게), 중복 없이
fn tidy_values(mut values: Vec<String>) -> Vec<String> {
    values.retain(|v| echo_value_ok(v));
    values.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    values.dedup();
    values
}

/// 답 글에서 민감 칸의 값들(규칙 없이 — `[민감]` 질문의 답 전부, 기준에 맞는 것만)
#[cfg(test)]
pub fn secret_values(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (_, lines) in secret_answer_lines(answer_scope(text)) {
        echo_values(&lines, &mut out);
    }
    tidy_values(out)
}

/// 값을 뺀 답 글의 지문 — 같은 질문·같은 비민감 답이면 민감 값이 달라도 같다(값에서 나온 것이 없다). `echo_rule` 의 열쇠
fn rule_key(scope: &str) -> String {
    digest_of(&mask_secrets(scope))
}

/// 메아리 가림 규칙의 메모리 사본 — (세션, 지문) → 가릴 질문 번호. 수집기가 대화 기록 줄마다 보므로 DB 대신 이것을 읽는다
/// (DB `echo_rule` 이 정본 — 수집기를 띄울 때 `load_echo_rules`, 답을 보낼 때 `save_echo_rule` 이 둘을 같이 쓴다)
fn echo_rules() -> &'static std::sync::Mutex<std::collections::HashMap<(String, String), Vec<u32>>> {
    static R: OnceLock<std::sync::Mutex<std::collections::HashMap<(String, String), Vec<u32>>>> = OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn cache_rule(sid: &str, key: &str, nums: &[u32]) -> Vec<u32> {
    let Ok(mut m) = echo_rules().lock() else { return nums.to_vec() };
    let e = m.entry((sid.to_string(), key.to_string())).or_default();
    for n in nums {
        if !e.contains(n) {
            e.push(*n);
        }
    }
    e.sort_unstable();
    e.clone()
}

/// DB 의 규칙을 메모리 사본으로 — 수집기를 띄울 때(앱을 다시 켜도 규칙은 그대로)
pub fn load_echo_rules(conn: &Connection) {
    let rows: Vec<(String, String, String)> = conn
        .prepare("SELECT session_id, body_key, numbers FROM echo_rule")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    for (sid, key, nums) in rows {
        cache_rule(&sid, &key, &serde_json::from_str::<Vec<u32>>(&nums).unwrap_or_default());
    }
}

/// 가릴 질문 번호 — 민감 표시를 켠 자유 입력 칸만(선택형 답은 응답의 일반 글과 겹치므로 가리지 않는다)
fn rule_numbers(questions: &[Question]) -> Vec<u32> {
    questions.iter().enumerate().filter(|(_, q)| q.secret && q.kind == QKind::Text).map(|(i, _)| i as u32 + 1).collect()
}

/// 답 카드에서 보내는 답의 가림 규칙을 남긴다 — 질문 번호와 값을 뺀 지문만(값·답 글은 저장하지 않는다). 같은 지문이면 번호를 합친다.
/// 민감 칸이 없으면 남기지 않는다. 보내기 전에(대기열에 넣기 전에) 부른다 — 대화 기록에 그 줄이 생길 때 규칙이 이미 있게
pub fn save_echo_rule(conn: &Connection, sid: &str, body: &str, questions: &[Question]) -> Result<(), String> {
    let scope = answer_scope(body);
    if scope.is_empty() || !questions.iter().any(|q| q.secret) {
        return Ok(());
    }
    let key = rule_key(scope);
    let old: Option<String> = conn
        .query_row("SELECT numbers FROM echo_rule WHERE session_id = ?1 AND body_key = ?2", params![sid, key], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    let mut nums = rule_numbers(questions);
    for n in old.and_then(|s| serde_json::from_str::<Vec<u32>>(&s).ok()).unwrap_or_default() {
        if !nums.contains(&n) {
            nums.push(n);
        }
    }
    nums.sort_unstable();
    conn.execute(
        "INSERT INTO echo_rule (session_id, body_key, numbers, created_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(session_id, body_key) DO UPDATE SET numbers = excluded.numbers",
        params![sid, key, serde_json::to_string(&nums).unwrap_or_else(|_| "[]".into()), time::now_iso()],
    )
    .map_err(|e| e.to_string())?;
    cache_rule(sid, &key, &nums);
    Ok(())
}

/// 대화 기록의 보낸 말(답 글)에서 읽은 메아리 재료 — `[민감]` 질문의 답 줄. 수집기의 요청 누적값에만(메모리) 있고 저장하지 않는다
/// (값이 든 구조라 `Debug` 를 달지 않는다 — 로그로 새지 않게)
#[derive(Clone, Default)]
pub struct EchoSource {
    key: String,
    answers: Vec<(u32, Vec<String>)>,
}

/// 보낸 말에서 메아리 재료를 읽는다 — 답 글이 아니거나 `[민감]` 질문이 없으면 None
pub fn echo_source(body: &str) -> Option<EchoSource> {
    let scope = answer_scope(body);
    let answers = secret_answer_lines(scope);
    (!answers.is_empty()).then(|| EchoSource { key: rule_key(scope), answers })
}

impl EchoSource {
    /// 이 답 요청에 적용할 가림 — 규칙이 있으면 그 번호의 답만, 없으면 `[민감]` 질문의 답 전부
    pub fn redactor(&self, sid: &str) -> EchoRedactor {
        let nums = echo_rules().lock().ok().and_then(|m| m.get(&(sid.to_string(), self.key.clone())).cloned());
        let mut values = Vec::new();
        for (n, lines) in &self.answers {
            if nums.as_ref().is_some_and(|ns| !ns.contains(n)) {
                continue;
            }
            echo_values(lines, &mut values);
        }
        EchoRedactor { values: tidy_values(values) }
    }
}

/// 찾은 값이 이웃 글자와 한 토큰으로 이어지나 — 이어지면 더 긴 다른 값(계좌·키·주소)의 일부라 가리지 않는다. 경계 규칙:
/// 값의 그쪽 끝 글자와 이웃 글자가 모두 ASCII 영숫자·밑줄이고 바로 붙어 있거나, 그 사이에 하이픈(값에 든 `.`·`+`·`@` · 전자우편이면 앞쪽의
/// 전자우편 글자 · 뒤쪽의 `.`)만 있을 때만 잇는다. 한글(음절·자모)·다른 문자·공백·일반 구두점·괄호·따옴표는 경계 — 띄어 쓰지 않은 조사·어미
/// ("…567890으로" · "비번1234는")도 가린다. 값의 그쪽 끝이 한글 등 ASCII 밖 글자면 늘 경계다(한글 값은 값 전체 일치로만 판정)
fn continues_token(value: &str, mut neighbors: impl Iterator<Item = char>, before: bool) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let edge = if before { value.chars().next() } else { value.chars().next_back() };
    if !edge.is_some_and(word) {
        return false;
    }
    let email = value.contains('@');
    let connector = |c: char| {
        c == '-'
            || (matches!(c, '.' | '+' | '@') && value.contains(c))
            || (email && if before { "!#$%&'*+/=?^`{|}~.".contains(c) } else { c == '.' })
    };
    let Some(mut c) = neighbors.next() else { return false };
    while connector(c) {
        let Some(n) = neighbors.next() else { return false };
        c = n;
    }
    word(c)
}

/// 한 답 요청에만 적용하는 메아리 가림. 새 정상 요청이나 그 세션 전체에 적용하지 않는다.
#[derive(Default)]
pub struct EchoRedactor {
    values: Vec<String>,
}

impl EchoRedactor {
    /// 모델/도구 결과 JSON의 모든 표시 재료를 수집 전에 같은 함수로 가린다.
    pub fn apply_json(&self, v: &mut Value) {
        if self.values.is_empty() {
            return;
        }
        match v {
            Value::String(s) => {
                self.apply(s);
            }
            Value::Array(a) => {
                for item in a {
                    self.apply_json(item);
                }
            }
            Value::Object(o) => {
                let old = std::mem::take(o);
                for (mut key, mut value) in old {
                    self.apply(&mut key);
                    self.apply_json(&mut value);
                    o.insert(key, value);
                }
            }
            _ => {}
        }
    }

    /// 값 전체가 일치하고 경계(`continues_token`)가 맞는 자리만 `●●●●` 로 — 바뀌었으면 true
    pub fn apply(&self, text: &mut String) -> bool {
        let mut changed = false;
        for v in &self.values {
            let mut next = String::with_capacity(text.len());
            let (mut cursor, mut from) = (0, 0);
            while let Some(p) = text[from..].find(v.as_str()) {
                let at = from + p;
                let end = at + v.len();
                if continues_token(v, text[..at].chars().rev(), true) || continues_token(v, text[end..].chars(), false) {
                    // 겹치는 다음 자리도 본다(한 글자 뒤부터)
                    from = at + text[at..].chars().next().map_or(1, char::len_utf8);
                    continue;
                }
                next.push_str(&text[cursor..at]);
                next.push_str(SECRET_SHOWN);
                cursor = end;
                from = end;
            }
            if cursor > 0 {
                next.push_str(&text[cursor..]);
                *text = next;
                changed = true;
            }
        }
        changed
    }
}

/// 시험 — 보낸 답 글의 규칙을 메모리 사본에만 남긴다(DB 없이 · 답 카드가 보내는 것과 같은 번호)
#[cfg(test)]
pub fn remember_rule(sid: &str, body: &str, questions: &[Question]) {
    let scope = answer_scope(body);
    cache_rule(sid, &rule_key(scope), &rule_numbers(questions));
}

/// 시험 — 답 글의 `[민감]` 질문 전부를 가리는 규칙("보낸 값 전부 기억"과 같은 뜻)
#[cfg(test)]
pub fn remember_secrets(sid: &str, body: &str) {
    let scope = answer_scope(body);
    let nums: Vec<u32> = secret_answer_lines(scope).into_iter().map(|(n, _)| n).collect();
    cache_rule(sid, &rule_key(scope), &nums);
}

/// 시험 — 앱을 다시 켠 것처럼 그 세션의 규칙 사본을 비운다(DB 는 그대로 — `load_echo_rules` 가 다시 읽는다)
#[cfg(test)]
pub fn forget_echo_rules(sid: &str) {
    if let Ok(mut m) = echo_rules().lock() {
        m.retain(|(s, _), _| s != sid);
    }
}

/// 시험 — 답 글의 지문(답장 줄이 붙어도 실제 답 부분으로)
#[cfg(test)]
pub fn echo_key(body: &str) -> Option<String> {
    echo_source(body).map(|s| s.key)
}

/// 시험 — 그 답 글을 받은 요청의 가림
#[cfg(test)]
pub fn echo_redactor_for(sid: &str, body: &str) -> EchoRedactor {
    echo_source(body).map(|s| s.redactor(sid)).unwrap_or_default()
}

/// 끝난 기록은 30일까지(대기 중인 것은 남긴다)
pub fn prune(conn: &Connection, now_ms: i64) {
    let _ = conn.execute("DELETE FROM prompt WHERE state NOT IN ('waiting', 'confirm') AND created_at < ?1", params![ms_iso(now_ms - 30 * 86_400_000)]);
}

// ── Tauri 명령 ───────────────────────────────────────────────────────────────

type R<T> = Result<T, String>;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[tauri::command]
pub fn prompt_list(state: tauri::State<crate::AppState>) -> R<Vec<PromptView>> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(list_with(&conn, &dir(), now_ms(), &registry_status))
}

#[tauri::command]
pub fn prompt_answer(
    app: tauri::AppHandle,
    state: tauri::State<crate::AppState>,
    id: String,
    digest: String,
    decision: String,
    answers: Option<Vec<AskAnswer>>,
    always: Option<String>,
    mode: Option<String>,
) -> R<String> {
    let out = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        match mode.as_deref() {
            // [허용하고 모드 바꾸기] — 허용에만 · "항상 허용"·답과 함께는 안 된다(answer_core 가 다시 본다)
            Some(m) if decision == "allow" && always.is_none() && answers.as_ref().is_none_or(|a| a.is_empty()) => {
                answer_mode_by(&conn, &dir(), &id, &digest, m, now_ms(), AnsweredBy::Desktop).map_err(|e| e.to_string())?
            }
            Some(_) => return Err("모드 바꾸기는 허용 확인의 허용에만 쓸 수 있습니다".into()),
            None => answer_by(&conn, &dir(), &id, &digest, &decision, answers.as_deref(), always.as_deref(), now_ms(), AnsweredBy::Desktop).map_err(|e| e.to_string())?,
        }
    };
    let _ = tauri::Emitter::emit(&app, "prompts-changed", ());
    // 답한 요청은 "반드시 답해야 할" 수에서 빠진다 — 트레이·창 제목을 바로 맞춘다
    crate::refresh_badges(&app);
    Ok(out)
}

#[tauri::command]
pub fn prompt_submit(
    state: tauri::State<crate::AppState>,
    session_id: String,
    turn_id: i64,
    questions: Vec<Question>,
    answers: Vec<Answer>,
) -> R<Value> {
    let out = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        submit_text(&conn, &session_id, turn_id, &questions, &answers)?
    };
    state.kick.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(out)
}

#[tauri::command]
pub fn prompt_sent(state: tauri::State<crate::AppState>, session_id: String) -> R<Vec<Value>> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(sent_for(&conn, &session_id))
}

#[cfg(test)]
#[path = "prompt_tests.rs"]
mod tests;
