//! 대화 기록 텍스트 다듬기: 프롬프트 잡음 제거, 비밀값 가리기, 도구 호출 한 줄 요약.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("regex"))
}

/// 문자 수 기준으로 자른다(한글이 바이트 경계에서 깨지지 않게).
pub fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

pub fn first_line(s: &str) -> &str {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

/// CLI(claude·codex)가 낸 오류 글. 1) 온전한 UTF-8 이면 그대로 2) 조금 깨진 UTF-8(출력 상한에서 잘린 반쪽 글자·드문 깨진 바이트)이면
/// UTF-8 로 — 깨진 바이트만 대체 문자 3) UTF-8 로 볼 수 없을 때만 Windows 에서 로캘 코드 페이지(OEM → ANSI — 한국어 Windows 는 CP949)로
/// 풀어 본다. CP437 같은 OEM 코드 페이지는 어떤 바이트든 받아 버려서, 3) 을 먼저 하면 조금 깨진 UTF-8 이 통째로 엉뚱한 글자가 된다
pub fn cli_text(bytes: &[u8]) -> String {
    decode_cli(bytes, legacy_text)
}

/// `cli_text` 의 순서·조건 — `legacy` 는 로캘 코드 페이지 풀기(시험에서 바꿔 끼운다)
fn decode_cli(bytes: &[u8], legacy: impl Fn(&[u8]) -> Option<String>) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    if !mostly_utf8(bytes) {
        if let Some(s) = legacy(bytes) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// 깨졌어도 UTF-8 로 볼 글인가: 맨 끝의 잘린 반쪽 글자는 깨진 것으로 치지 않고, 올바른 UTF-8 멀티바이트 글자의 바이트가
/// 깨진 바이트의 3배 이상이면 UTF-8. CP949·CP932·CP936 글은 우연히 UTF-8 로 맞는 조합(대개 2바이트)보다 깨진 바이트가 많고
/// (Windows 오류 문구 실측: 최대 2배 — "err 한글"), 단일 바이트 코드 페이지(CP1252·CP850) 글은 맞는 조합이 거의 없다
fn mostly_utf8(bytes: &[u8]) -> bool {
    let (mut good, mut bad) = (0usize, 0usize);
    let mut chunks = bytes.utf8_chunks().peekable();
    while let Some(c) = chunks.next() {
        good += c.valid().chars().filter(|ch| !ch.is_ascii()).map(char::len_utf8).sum::<usize>();
        let inv = c.invalid();
        // 마지막 조각의 깨진 바이트가 "글자가 끝나기 전에 끝남"이면 상한에서 잘린 것
        let cut_tail = chunks.peek().is_none() && std::str::from_utf8(inv).err().is_some_and(|e| e.error_len().is_none());
        if !cut_tail {
            bad += inv.len();
        }
    }
    bad == 0 || good >= 3 * bad
}

/// 로캘 코드 페이지로 풀기 — Windows 에서만(OEM 먼저: 콘솔 프로그램은 OEM 으로 쓴다)
#[cfg(windows)]
fn legacy_text(bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::Globalization::{GetACP, GetOEMCP};
    // SAFETY: 인자 없는 조회
    let pages = unsafe { [GetOEMCP(), GetACP()] };
    pages.iter().find_map(|&cp| decode_codepage(cp, bytes))
}

#[cfg(not(windows))]
fn legacy_text(_: &[u8]) -> Option<String> {
    None
}

/// 코드 페이지 `cp` 로 풀기 — 그 코드 페이지에 맞지 않는 바이트가 있으면 None
#[cfg(windows)]
fn decode_codepage(cp: u32, bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS};
    let len = i32::try_from(bytes.len()).ok().filter(|n| *n > 0)?;
    unsafe {
        let n = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        if n <= 0 {
            return None;
        }
        let mut wide = vec![0u16; n as usize];
        let m = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes.as_ptr(), len, wide.as_mut_ptr(), n);
        (m > 0).then(|| String::from_utf16_lossy(&wide[..m as usize]))
    }
}

/// 토큰·키로 보이는 문자열을 가린다. 앱 안에서만 보지만 MD 로 내보내 공유하거나 알림으로 뜰 수 있어서다.
/// 완벽한 탐지는 아니다(README 의 보안 절 참고) — 흔한 형식을 잡는다. **저장하는 모든 텍스트 칸이 여기를 지난다.**
pub fn redact(s: &str) -> String {
    static PEM: OnceLock<Regex> = OnceLock::new();
    static URL_CRED: OnceLock<Regex> = OnceLock::new();
    static KV: OnceLock<Regex> = OnceLock::new();
    static AUTH: OnceLock<Regex> = OnceLock::new();
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    // 개인키 블록 (PEM·OpenSSH·PGP). END 가 없으면 끝까지
    let pem = re(&PEM, r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----|\z)");
    // scheme://user:password@host
    let url_cred = re(&URL_CRED, r"(?i)\b([a-z][a-z0-9+.\-]*://[^\s/:@]+):([^\s/@]+)@");
    // key=value · key: value · "key": "value" · accessToken=… (camelCase 포함)
    let kv = re(
        &KV,
        r#"(?i)\b([a-z0-9_.\-]*(?:api[_-]?key|apikey|secret|token|password|passwd|pwd|passphrase|credential|access[_-]?key|private[_-]?key|auth)s?)(["']?\s*[:=]\s*["']?)([^\s"',;{}()<>\[\]]{8,})"#,
    );
    let auth = re(&AUTH, r"(?i)\b(bearer|basic|token)\s+[A-Za-z0-9._~+/\-]{8,}=*");
    let token = re(
        &TOKEN,
        r"(sk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}|(?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{16,}|whsec_[A-Za-z0-9]{20,}|ak_live_[A-Za-z0-9_\-]{8,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_\-]{20,}|hf_[A-Za-z0-9]{30,}|xox[abpr]-[A-Za-z0-9\-]{10,}|xapp-[A-Za-z0-9\-]{10,}|hooks\.slack\.com/services/[A-Za-z0-9/]{20,}|discord(?:app)?\.com/api/webhooks/[0-9]+/[A-Za-z0-9_\-]{20,}|AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}|AIza[0-9A-Za-z_\-]{30,}|GOCSPX-[A-Za-z0-9_\-]{20,}|ya29\.[A-Za-z0-9_\-]{20,}|npm_[A-Za-z0-9]{30,}|eyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,})",
    );
    if !(pem.is_match(s) || url_cred.is_match(s) || kv.is_match(s) || auth.is_match(s) || token.is_match(s)) {
        return s.to_string();
    }
    let out = pem.replace_all(s, "[개인키 가림]");
    let out = url_cred.replace_all(&out, "$1:[가림]@");
    let out = token.replace_all(&out, |c: &regex::Captures| {
        let head: String = c[0].chars().take(6).collect();
        format!("{head}…[가림]")
    });
    let out = kv.replace_all(&out, |c: &regex::Captures| {
        // 이미 가린 값이면 그대로
        if c[3].contains("[가림]") { c[0].to_string() } else { format!("{}{}[가림]", &c[1], &c[2]) }
    });
    let out = auth.replace_all(&out, "$1 [가림]");
    out.into_owned()
}

/// 가린 뒤 자른다(자르고 가리면 토큰 앞부분이 남을 수 있다).
pub fn safe(s: &str, max_chars: usize) -> String {
    clip(&redact(s), max_chars)
}

/// user/assistant content(문자열 또는 블록 배열)에서 보이는 텍스트만.
pub fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => {
            let mut parts = Vec::new();
            for b in blocks {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                parts.push(t.to_string());
                            }
                        }
                    }
                    Some("image") => parts.push("[이미지]".to_string()),
                    _ => {}
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    }
}

pub struct CleanPrompt {
    pub text: String,
    pub slash: Option<String>,
}

/// 사람이 실제로 친 말만 남긴다. `/스킬 인자` 는 (slash, 인자) 로 나눈다.
pub fn clean_prompt(raw: &str) -> CleanPrompt {
    static NOISE: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    static ARGS: OnceLock<Regex> = OnceLock::new();
    let noise = re(
        &NOISE,
        r"(?s)<(system-reminder|local-command-caveat|local-command-stdout|local-command-stderr|command-message)>.*?</(system-reminder|local-command-caveat|local-command-stdout|local-command-stderr|command-message)>\s*",
    );
    let name = re(&NAME, r"<command-name>\s*(/?[^<\s]+)\s*</command-name>");
    let args = re(&ARGS, r"(?s)<command-args>(.*?)</command-args>");

    let slash = name.captures(raw).map(|c| {
        let n = c[1].to_string();
        if n.starts_with('/') { n } else { format!("/{n}") }
    });
    let mut text = noise.replace_all(raw, "").into_owned();
    if slash.is_some() {
        let arg = args.captures(&text).map(|c| c[1].trim().to_string()).unwrap_or_default();
        text = name.replace_all(&text, "").into_owned();
        text = args.replace_all(&text, "").into_owned();
        let rest = text.trim();
        text = if rest.is_empty() { arg } else if arg.is_empty() { rest.to_string() } else { format!("{arg}\n{rest}") };
    }
    CleanPrompt { text: text.trim().to_string(), slash }
}

/// 대기 훅(`ai-inbox wake`, asyncRewake)이 깨운 줄이면 넘긴 말(머리말부터). Claude Code 는 이걸
/// `Stop hook blocking error from command "…": <훅 stderr>` 로 감싼 task-notification 으로 남긴다(2026-09-24 실측).
pub fn rewake_message(raw: &str) -> Option<String> {
    if !raw.contains("hook blocking error from command") {
        return None;
    }
    // 새·옛(0.11 이하 AI Inbox) 머리말 모두 — 옛 기록을 다시 읽어도 같은 요청으로 잡는다
    let start = crate::conoti::ALL_HEADERS.iter().filter_map(|h| raw.find(h)).min()?;
    let rest = &raw[start..];
    let end = rest.find("</system-reminder>").unwrap_or(rest.len());
    let msg = rest[..end].trim_end();
    (!msg.is_empty()).then(|| msg.to_string())
}

/// 대기 훅으로 넣은 말은 터미널에 요약 한 줄("Stop hook feedback")만 보이고 본문은 모델에게만 간다 —
/// 그래서 Claude 가 답 첫머리에 받은 말을 이 표시로 시작하는 인용(`> `)으로 옮겨 적는다(`wake::NOTE`).
pub const ECHO_MARK: &str = "📥";

/// 답 첫머리의 받은 말 인용을 뗀다 — 앱·폰은 요청을 따로 보여 주니 답에 두 번 나오지 않게.
/// 첫 줄이 `>` 로 시작하고 표시가 있을 때만, 이어지는 `>` 줄 묶음까지.
pub fn strip_echo(t: &str) -> &str {
    let s = t.trim_start();
    let first = s.lines().next().unwrap_or("");
    if !(first.starts_with('>') && first.contains(ECHO_MARK)) {
        return t;
    }
    let mut rest = s;
    while !rest.is_empty() {
        let (line, tail) = rest.split_once('\n').unwrap_or((rest, ""));
        if !line.trim_start().starts_with('>') {
            break;
        }
        rest = tail;
    }
    rest.trim_start()
}

/// 메신저식 답장 — 보낸 말 본문 맨 앞의 한 줄 `답장: #12 결과 「발췌」` + 빈 줄. 한 세션에서 여러 작업이 도니
/// 어느 요청·결과를 두고 하는 말인지 세션(Claude)과 화면(폰·데스크톱)이 같이 알게 한다(0.7.0).
pub const QUOTE_PREFIX: &str = "답장: #";

#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub seq: i64,
    /// "prompt" | "response"
    pub part: &'static str,
    pub text: String,
}

/// 답장 대상 한 줄 — 요청이면 160자, 결과면 240자까지 한 줄로
pub fn quote_line(seq: i64, part: &str, src: &str) -> String {
    let (label, max) = if part == "response" { ("결과", 240) } else { ("요청", 160) };
    let flat = src
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace("**", "")
        .replace('`', "")
        .replace(['「', '」'], "\"");
    format!("{QUOTE_PREFIX}{seq} {label} 「{}」", clip(&flat, max))
}

/// 본문 맨 앞의 답장 줄을 풀어 (답장 대상, 나머지 본문)
pub fn split_quote(body: &str) -> (Option<Quote>, &str) {
    static Q: OnceLock<Regex> = OnceLock::new();
    let q = re(&Q, r"^답장: #(\d+) (요청|결과) 「(.*)」$");
    let s = body.trim_start_matches(['\n', '\r']);
    let (first, rest) = s.split_once('\n').unwrap_or((s, ""));
    let Some(m) = q.captures(first.trim_end()) else { return (None, body) };
    let Ok(seq) = m[1].parse::<i64>() else { return (None, body) };
    let part = if &m[2] == "결과" { "response" } else { "prompt" };
    (Some(Quote { seq, part, text: m[3].to_string() }), rest.trim_start_matches(['\n', '\r']))
}

/// `<channel source="…" …>본문</channel>` → 본문 (채널로 들어온 메시지)
pub fn strip_channel_tag(raw: &str) -> String {
    static C: OnceLock<Regex> = OnceLock::new();
    let c = re(&C, r"(?s)<channel\b[^>]*>(.*?)</channel>");
    let parts: Vec<String> = c.captures_iter(raw).map(|m| m[1].trim().to_string()).collect();
    if parts.is_empty() { raw.trim().to_string() } else { parts.join("\n\n") }
}

/// 다른 세션이 보낸 메시지 → (보낸 세션 이름, 본문)
pub fn parse_peer(raw: &str) -> (Option<String>, String) {
    static P: OnceLock<Regex> = OnceLock::new();
    let p = re(&P, r#"(?s)<cross-session-message[^>]*?from-name="([^"]*)"[^>]*>(.*?)</cross-session-message>"#);
    if let Some(c) = p.captures(raw) {
        return (Some(c[1].to_string()), c[2].trim().to_string());
    }
    (None, raw.trim().to_string())
}

/// <task-notification> → (tool-use-id, status, summary)
pub fn parse_task_notification(raw: &str) -> (Option<String>, Option<String>, String) {
    fn tag(raw: &str, name: &str) -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let start = raw.find(&open)? + open.len();
        let end = raw[start..].find(&close)? + start;
        Some(raw[start..end].trim().to_string())
    }
    let summary = tag(raw, "summary").unwrap_or_else(|| clip(first_line(raw), 200));
    (tag(raw, "tool-use-id"), tag(raw, "status"), summary)
}

/// 질문 도구 글의 안전 상한(2,000자에서 선택지가 잘리던 것). 도구 규격(물음 4개 · 선택지 4개)으로는 닿지 않는 크기이고,
/// 넘으면 줄 가운데가 아니라 **줄(물음·선택지) 단위로** 멈추고 그렇다고 적는다
pub const ASK_TEXT_MAX: usize = 20_000;

/// AskUserQuestion 입력 → "물음\n- 선택지 — 설명\n…"(물음이 여럿이면 빈 줄로 나눈다). 물음·선택지는 자르지 않는다(위 상한만), 비밀값은 가린다.
/// 모르는 꼴이면 첫 문자열 값(다른 도구와 같게).
pub fn ask_question_text(input: &Value) -> String {
    let mut blocks: Vec<String> = Vec::new();
    for q in input.get("questions").and_then(Value::as_array).into_iter().flatten() {
        let Some(question) = q.get("question").and_then(Value::as_str).map(str::trim).filter(|x| !x.is_empty()) else { continue };
        let mut b = vec![question.replace('\n', " ")];
        for o in q.get("options").and_then(Value::as_array).into_iter().flatten() {
            let label = o.get("label").and_then(Value::as_str).or_else(|| o.as_str()).unwrap_or("").trim().replace('\n', " ");
            if label.is_empty() {
                continue;
            }
            let desc = o.get("description").and_then(Value::as_str).unwrap_or("").trim().replace('\n', " ");
            b.push(if desc.is_empty() { format!("- {label}") } else { format!("- {label} — {desc}") });
        }
        if q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false) && b.len() > 1 {
            b.push("(여러 개 고를 수 있음)".into());
        }
        blocks.push(b.join("\n"));
    }
    if blocks.is_empty() {
        let first = input.as_object().and_then(|m| m.values().find_map(|v| v.as_str().map(str::to_string))).unwrap_or_default();
        return safe(&first.replace('\n', " "), 240);
    }
    let all = blocks.join("\n\n");
    if all.chars().count() <= ASK_TEXT_MAX {
        return safe(&all, ASK_TEXT_MAX);
    }
    // 상한을 넘는 비정상 입력 — 들어가는 줄까지만 통째로(한 줄이 상한보다 길면 그 줄만 자른다)
    let mut out: Vec<String> = Vec::new();
    let mut n = 0;
    for l in all.split('\n') {
        let c = l.chars().count() + 1;
        if n + c > ASK_TEXT_MAX {
            if out.is_empty() {
                out.push(clip(l, ASK_TEXT_MAX));
            }
            break;
        }
        out.push(l.to_string());
        n += c;
    }
    out.push("(나머지 물음·선택지는 터미널에서 확인하세요)".into());
    safe(&out.join("\n"), ASK_TEXT_MAX + 64)
}

/// 도구 호출 한 줄 요약 (작업 과정에 보이는 문장)
pub fn tool_summary(name: &str, input: &Value, cwd: Option<&str>) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    let short_path = |p: String| -> String {
        if let Some(c) = cwd {
            if let Some(rest) = p.strip_prefix(c) {
                let rest = rest.trim_start_matches(['/', '\\']);
                if !rest.is_empty() {
                    return rest.to_string();
                }
            }
        }
        p
    };
    let out = match name {
        "Bash" | "PowerShell" => s("description").or_else(|| s("command").map(|c| first_line(&c).to_string())),
        "Read" | "Edit" | "Write" | "NotebookEdit" | "MultiEdit" => {
            s("file_path").or_else(|| s("notebook_path")).map(short_path)
        }
        "Glob" | "Grep" => s("pattern").map(|p| match s("path") {
            Some(path) => format!("{p}  ({})", short_path(path)),
            None => p,
        }),
        "Agent" | "Task" => {
            let ty = s("subagent_type").unwrap_or_else(|| "general-purpose".into());
            Some(format!("[{ty}] {}", s("description").unwrap_or_default()))
        }
        "WebSearch" => s("query"),
        "WebFetch" => s("url"),
        "Skill" => s("skill").map(|k| match s("args") {
            Some(a) if !a.is_empty() => format!("/{k} {a}"),
            _ => format!("/{k}"),
        }),
        "TodoWrite" => input.get("todos").and_then(Value::as_array).map(|t| format!("할 일 {}개", t.len())),
        "TaskCreate" => s("subject"),
        // 물음과 선택지까지 여러 줄로 — 화면·알림이 접지 않고 보여 준다. 이 도구만 줄바꿈을 살리고 길이 상한을 넓힌다
        "AskUserQuestion" => return ask_question_text(input),
        _ => None,
    };
    let out = out.or_else(|| {
        // 알려지지 않은 도구: 처음 나오는 문자열 값
        input.as_object().and_then(|m| m.values().find_map(|v| v.as_str().map(str::to_string)))
    });
    safe(&out.unwrap_or_default().replace('\n', " "), 240)
}

/// 결과 보고가 사용자에게 무언가를 묻고 끝났나(`turn.needs_input` — 목록의 "답이 필요해요"·확인 필요 수·알림 이름표).
pub fn asks_user(response: &str) -> bool {
    ask_line(response).is_some()
}

/// 응답 끝에서 사용자에게 묻는 줄(마크다운 장식을 뗀 한 줄). 없으면 None — 목록 줄·알림 본문이 결과 첫머리 대신 이 물음을 보인다.
/// 끝 두 줄을 보되, 맨 끝에 붙은 선택지 목록("어느 쪽으로 할까요?\n1. A\n2. B")은 건너뛴다. 묻는 줄 =
/// 물음표로 끝남(혼잣말 물음 "왜 느렸을까요?"·형식적인 마무리 "더 도와드릴 일이 있을까요?" 는 빼고) 또는 묻는 말
/// ("골라 주세요"·"고르세요"·"선택해 주십시오"·"승인해 주시면 진행하겠습니다"·"Let me know which …"). 조건부 끝맺음 인사
/// ("더 필요한 게 있으면 말씀해 주세요"·"Let me know if you have any questions")는 묻는 것이 아니다.
/// 화면의 결정 영역 감지(`src/turncard.ts` `decisionOf`)와 같은 갈래의 줄인 판이다 — 거기는 선택지까지 영역으로 잡는다.
pub fn ask_line(response: &str) -> Option<String> {
    ask_context(response).map(|(line, _)| clip(&line, 140))
}

/// [`ask_line`] 의 자르기 전 묻는 줄 + 그 바로 앞 내용 줄(장식을 뗀 것, 없으면 None). 결정 요청 판정(`must::decision_ask`)은 같은 줄을 [`ask_raw`] 로 받아
/// 문장 경계로 본다 — 140자에서 자른 줄은 끝의 물음이 잘려 나갈 수 있고, 앞 줄은 "rm -rf 로 지울게요.\n괜찮으시죠?" 처럼 묻는 줄이 가리키는 작업을 담는다
pub(crate) fn ask_context(response: &str) -> Option<(String, Option<String>)> {
    let (line, before) = ask_raw(response)?;
    Some((plain_line(line), before.map(plain_line)))
}

/// [`ask_context`] 의 줄 고르기 — 묻는 줄과 그 바로 앞 내용 줄을 **장식을 떼기 전 글**로(결정 요청 판정은 인라인 코드 안의 명령을 따로 읽는다 —
/// `must::decision_ask`). 고르는 규칙은 [`ask_context`] 그대로
pub(crate) fn ask_raw(response: &str) -> Option<(&str, Option<&str>)> {
    static ITEM: OnceLock<Regex> = OnceLock::new();
    let item = re(&ITEM, r"^(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|[-*+•])\s+\S");
    let mut lines: Vec<&str> = Vec::new();
    let mut fence = false;
    for l in response.lines().map(str::trim) {
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = !fence;
            lines.push("");
            continue;
        }
        // 코드 블록 안의 줄은 묻는 말이 아니다(빈 칸으로 남겨 끝 판정에서 코드로 끝났음을 안다)
        lines.push(if fence { "" } else { l });
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    // 코드 블록으로 끝나면 묻는 것이 아니다
    if response.trim_end().ends_with("```") || response.trim_end().ends_with("~~~") {
        return None;
    }
    let content: Vec<&str> = lines.into_iter().filter(|l| !l.is_empty()).collect();
    let mut end = content.len();
    let mut skipped = 0;
    while end > 0 && skipped < 12 && item.is_match(content[end - 1]) && !ask_sentence(&plain_line(content[end - 1])) {
        end -= 1;
        skipped += 1;
    }
    if end == 0 {
        end = content.len();
    }
    let tail = &content[end.saturating_sub(2)..end];
    let last = plain_line(tail.last()?);
    let before = |i: usize| (i > 0).then(|| content[i - 1]);
    if asks_in(&last) {
        return Some((content[end - 1], before(end - 1)));
    }
    if tail.len() == 2 {
        let prev = plain_line(tail[0]);
        // 물음 뒤 추천 한 줄("진행할까요?\n추천은 A입니다.") · 물음표 없는 부탁 뒤 알림 한 줄("정해 주세요.\n재시작은 지시가 있을 때만 하겠습니다.")
        if (is_trailer(&last) && asks_in(&prev)) || imperative_in(&sentences(&prev)) {
            return Some((tail[0], before(end - 2)));
        }
    }
    None
}

/// 문장 나누기 — 마침표·물음표·느낌표 뒤 공백에서(부호는 앞 문장에 남긴다)
pub(crate) fn sentences(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut after_punct = false;
    for (i, c) in line.char_indices() {
        if c.is_whitespace() && after_punct {
            let s = line[start..i].trim();
            if !s.is_empty() {
                out.push(s);
            }
            start = i;
        }
        after_punct = matches!(c, '.' | '!' | '?' | '。' | '？' | '！');
    }
    let s = line[start..].trim();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// 줄의 마크다운 장식 떼기 — 인라인 코드는 자리표 `x` 로(코드 안의 ? 는 물음이 아니다), 목록 표식·강조·끝 괄호
pub(crate) fn plain_line(l: &str) -> String {
    plain_line_with(l, |_| "x".to_string())
}

/// [`plain_line`] 의 인라인 코드 자리표를 코드 내용(백틱 안)에 따라 정한다 — 결정 요청 판정은 되돌릴 수 없는 명령을 따로 표시한다(`must::judged`)
pub(crate) fn plain_line_with(l: &str, code: impl Fn(&str) -> String) -> String {
    static CODE: OnceLock<Regex> = OnceLock::new();
    static LEAD: OnceLock<Regex> = OnceLock::new();
    let s = re(&CODE, r"`[^`]*`").replace_all(l, |c: &regex::Captures| {
        let m = &c[0];
        code(&m[1..m.len() - 1])
    });
    let s = re(&LEAD, r"^\s*(?:#{1,6}\s+|(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|[-*+•])\s+)").replace(&s, "");
    s.replace("**", "").replace("__", "").trim().trim_end_matches([' ', ')', ']', '」', '』', '"', '\'', '”', '’', '*', '_']).to_string()
}

pub(crate) fn is_trailer(s: &str) -> bool {
    static T: OnceLock<Regex> = OnceLock::new();
    !s.contains('?') && !s.contains('？') && s.chars().count() <= 200 && re(&T, r"(?i)추천|권장|제안|기본값|recommend|suggest|default|prefer").is_match(s)
}

/// 줄이 묻는가 — 마지막 문장, "물음 + 추천 한 문장"의 물음, 또는 줄 어디든 물음표 없는 부탁
/// ("진행하실 것을 골라 주세요. 조사 결론은 메모리에 남겨 두었습니다."). 물음표 물음은 끝에 있을 때만 — 스스로 답하는 글이 흔하다
fn asks_in(line: &str) -> bool {
    let parts = sentences(line);
    let Some(last) = parts.last() else { return false };
    if ask_sentence(last) {
        return true;
    }
    if parts.len() >= 2 && is_trailer(last) && ask_sentence(parts[parts.len() - 2]) {
        return true;
    }
    imperative_in(&parts)
}

fn imperative_in(parts: &[&str]) -> bool {
    parts.iter().any(|s| !s.ends_with('?') && !s.ends_with('？') && ask_sentence(s))
}

pub(crate) fn ask_sentence(s: &str) -> bool {
    static RHETORICAL: OnceLock<Regex> = OnceLock::new();
    static GENERIC: OnceLock<Regex> = OnceLock::new();
    static CLOSER: OnceLock<Regex> = OnceLock::new();
    static ASK: OnceLock<Regex> = OnceLock::new();
    let q = s.trim();
    if q.is_empty() {
        return false;
    }
    if q.ends_with('?') || q.ends_with('？') {
        let rhetorical = re(
            &RHETORICAL,
            r"(?i)(?:[었았였했됐웠]을까요|일까요|인\s?걸까요|된\s?걸까요|한\s?걸까요)[?？]$|^(?:왜|어째서)\s|^(?:why|what (?:caused|happened|went wrong)|how (?:did|come))\b",
        );
        let generic = re(
            &GENERIC,
            r"(?i)도와\s?드릴|도움이\s?(?:되|필요)|더\s?필요한|필요한\s?(?:것|게|건|부분|작업)(?:이|은)?\s?(?:있|더)|다른\s?(?:것|건|게)(?:이|은|도)?\s?(?:있|필요)|anything else|something else|any (?:other |further |more )?questions|does (?:that|this) (?:help|make sense)|makes? sense\?",
        );
        return !rhetorical.is_match(q) && !generic.is_match(q);
    }
    let v = q.trim_end_matches(['.', '!', '。', '~', '…']);
    let closer = re(
        &CLOSER,
        r"(?i)있으면|있다면|있으시면|필요하면|필요하시면|필요하다면|원하면|원하시면|원하신다면|궁금하면|궁금하시면|궁금한\s?점|생기면|생기시면|막히면|어려우면|다르면|틀리면|\bif you (?:have|need|want|'d like|would like|run into)\b|\bif there(?:'s| is| are)\b|\bif anything\b|feel free|don't hesitate|happy to help",
    );
    if closer.is_match(v) {
        return false;
    }
    re(
        &ASK,
        r"(?i)(?:(?:고르|골라\s?주|선택하|선택해\s?주|정하|정해\s?주|결정하|결정해\s?주|알려\s?주|말씀해\s?주|답해\s?주|지정해\s?주|확인해\s?주|승인해\s?주|지시해\s?주|회신해\s?주)(?:세요|십시오|시겠어요|실래요|시면\s?.{0,30}(?:하겠습니다|합니다|할게요|드리겠습니다|드릴게요))|(?:선택|결정|확인|승인|회신|답변|지시|의견|검토|피드백|컨펌)\s?(?:을|를)?\s?(?:부탁드립니다|부탁합니다|부탁드려요|바랍니다))$|^(?:please\s+)?(?:choose|pick|select|decide|confirm|approve)\b|\blet me know (?:which|whether|what|how)\b|\bwhich (?:one|option|approach|way) (?:do|would|should)\b|\b(?:your call|up to you)\b",
    )
    .is_match(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_text_keeps_utf8_and_falls_back_for_other_bytes() {
        assert_eq!(cli_text("로그인이 필요합니다 — not logged in".as_bytes()), "로그인이 필요합니다 — not logged in");
        // UTF-8 이 아닌 바이트도 글자로는 나온다(Windows 는 로캘 코드 페이지, 그 밖은 대체 문자)
        assert!(cli_text(&[b'e', b'r', b'r', 0xC7, 0xD1]).starts_with("err"));
    }

    /// "한글 오류" 를 CP949 로
    const CP949_HANGUL_ERROR: [u8; 9] = [0xC7, 0xD1, 0xB1, 0xDB, b' ', 0xBF, 0xC0, 0xB7, 0xF9];

    #[test]
    fn slightly_broken_utf8_is_not_handed_to_the_code_page() {
        // CP437 처럼 어떤 바이트든 받아 버리는 코드 페이지 흉내 — 이걸로 풀리면 글 전체가 엉뚱해진다
        let anything = |b: &[u8]| Some(format!("<코드페이지 {}바이트>", b.len()));
        // 출력 상한에서 잘린 반쪽 글자
        let full = "로그인이 필요합니다 — not logged in 다".as_bytes();
        let cut = &full[..full.len() - 1];
        assert_eq!(decode_cli(cut, anything), "로그인이 필요합니다 — not logged in \u{FFFD}");
        // 가운데 깨진 바이트 하나
        let mut stray = "인증 실패: ".as_bytes().to_vec();
        stray.push(0xFF);
        stray.extend_from_slice("다시 로그인하세요".as_bytes());
        assert_eq!(decode_cli(&stray, anything), "인증 실패: \u{FFFD}다시 로그인하세요");
        // 온전한 UTF-8·ASCII 는 그대로
        assert_eq!(decode_cli("오류 error".as_bytes(), anything), "오류 error");
        // UTF-8 로 볼 수 없는 글(CP949)만 코드 페이지로
        assert_eq!(decode_cli(&CP949_HANGUL_ERROR, anything), "<코드페이지 9바이트>");
        assert_eq!(decode_cli(&[b'e', b'r', b'r', b' ', 0xC7, 0xD1, 0xB1, 0xDB], anything), "<코드페이지 8바이트>");
        // 코드 페이지로도 안 풀리면 대체 문자
        assert!(decode_cli(&CP949_HANGUL_ERROR, |_| None).contains('\u{FFFD}'));
        assert!(mostly_utf8(cut) && mostly_utf8(&stray) && !mostly_utf8(&CP949_HANGUL_ERROR));
    }

    #[test]
    #[cfg(windows)]
    fn cp949_error_text_is_decoded_on_windows() {
        assert_eq!(decode_codepage(949, &CP949_HANGUL_ERROR).as_deref(), Some("한글 오류"));
        assert_eq!(decode_codepage(949, &[0xC7]), None, "잘린 두 바이트 글자는 맞지 않는다");
        assert_eq!(decode_codepage(949, &[]), None);
        // 실제 코드 페이지로: CP949 글은 CP949 로, 잘린 UTF-8 은 CP437(모든 바이트를 받는다)에 넘기지 않는다
        assert_eq!(decode_cli(&CP949_HANGUL_ERROR, |b| decode_codepage(949, b)), "한글 오류");
        let full = "로그인이 필요합니다".as_bytes();
        assert_eq!(decode_cli(&full[..full.len() - 1], |b| decode_codepage(437, b)), "로그인이 필요합니\u{FFFD}");
    }

    /// 질문 도구 — 물음과 선택지(설명·여러 개 고르기)까지 여러 줄로, 비밀값은 가리고 2,000자까지
    #[test]
    fn ask_question_keeps_options() {
        let input = serde_json::json!({"questions": [
            {"question": "어느 폴더부터 정리할까요?", "multiSelect": false,
             "options": [{"label": "내려받기", "description": "오래된 설치 파일"}, {"label": "바탕화면"}]},
            {"question": "Which branch?", "multiSelect": true, "options": [{"label": "main"}, {"label": "dev", "description": "two\nlines"}]}
        ]});
        assert_eq!(
            tool_summary("AskUserQuestion", &input, None),
            "어느 폴더부터 정리할까요?\n- 내려받기 — 오래된 설치 파일\n- 바탕화면\n\nWhich branch?\n- main\n- dev — two lines\n(여러 개 고를 수 있음)"
        );
        // 모르는 꼴이면 첫 문자열 값 한 줄
        assert_eq!(tool_summary("AskUserQuestion", &serde_json::json!({"prompt": "고를까요?\n둘째"}), None), "고를까요? 둘째");
        // 선택지는 자르지 않는다(예전 2,000자 상한) · 비정상으로 큰 입력은 줄 단위로 멈추고 그렇다고 적는다
        let many: Vec<Value> = (0..80).map(|i| serde_json::json!({"label": format!("선택지 {i} 번 — 꽤 긴 설명이 붙은 항목")})).collect();
        let long = tool_summary("AskUserQuestion", &serde_json::json!({"questions": [{"question": "고르세요", "options": many}]}), None);
        assert!(long.contains("선택지 79 번 — 꽤 긴 설명이 붙은 항목") && !long.ends_with('…'), "{}", long.chars().count());
        let huge: Vec<Value> = (0..2000).map(|i| serde_json::json!({"label": format!("선택지 {i}"), "description": "설명 ".repeat(5)})).collect();
        let cut = tool_summary("AskUserQuestion", &serde_json::json!({"questions": [{"question": "고르세요", "options": huge}]}), None);
        assert!(cut.chars().count() <= ASK_TEXT_MAX + 64 && cut.ends_with("(나머지 물음·선택지는 터미널에서 확인하세요)"));
        assert!(cut.lines().rev().nth(1).is_some_and(|l| l.starts_with("- 선택지 ") && l.ends_with("설명")), "줄 가운데서 자르지 않는다");
    }

    /// 리뷰 11: 질문 도구의 물음·선택지는 2,000자에서 자르지 않는다(선택지 잘림 금지)
    #[test]
    fn question_text_keeps_every_option() {
        let desc = "설명이 꽤 긴 선택지입니다 — 무엇이 바뀌고 무엇을 지키는지 적었습니다. ".repeat(4);
        let qs: Vec<Value> = (0..4)
            .map(|q| {
                serde_json::json!({"question": format!("{q}번 물음 — 어느 쪽으로 할까요?"),
                    "options": (0..4).map(|o| serde_json::json!({"label": format!("{q}-{o} 선택지"), "description": desc})).collect::<Vec<_>>()})
            })
            .collect();
        let t = tool_summary("AskUserQuestion", &serde_json::json!({"questions": qs}), None);
        assert!(t.chars().count() > 2000, "이 사례는 2,000자를 넘는다");
        for q in 0..4 {
            for o in 0..4 {
                assert!(t.contains(&format!("{q}-{o} 선택지 — {}", desc.trim())), "{q}-{o} 선택지가 잘렸다");
            }
        }
        assert!(!t.ends_with('…'));
    }

    #[test]
    fn slash_with_args() {
        let c = clean_prompt("<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>최근 변경 점검</command-args>");
        assert_eq!(c.slash.as_deref(), Some("/review"));
        assert_eq!(c.text, "최근 변경 점검");
    }

    #[test]
    fn clear_is_empty() {
        let c = clean_prompt("<command-name>/clear</command-name>\n            <command-message>clear</command-message>\n            <command-args></command-args>");
        assert_eq!(c.slash.as_deref(), Some("/clear"));
        assert_eq!(c.text, "");
    }

    #[test]
    fn strips_reminder() {
        let c = clean_prompt("<system-reminder>x\ny</system-reminder>\n안녕");
        assert_eq!(c.text, "안녕");
        assert!(c.slash.is_none());
    }

    #[test]
    fn redacts() {
        let r = redact(concat!("key sk-", "ant-abcdefghijklmnopqrstuvwxyz0123 end"));
        assert!(r.contains("[가림]"));
        assert!(!r.contains("abcdefghijklmnop"));
    }

    #[test]
    fn redacts_more() {
        let r = redact(concat!("export OPENAI_API_KEY=abcd", "1234efgh5678 && curl -H 'Authorization: Bearer abcdefghijklmnopqrstuvwxyz'")); // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
        assert!(!r.contains("abcd1234efgh5678"), "{r}");
        assert!(!r.contains("abcdefghijklmnopqrstuvwxyz"), "{r}");
        assert!(r.contains("OPENAI_API_KEY="), "{r}");
        let pem = redact(concat!("a\n-----BEG", "IN RSA PRIV", "ATE KEY-----\nMIIE\n-----END RSA PRIV", "ATE KEY-----\nb")); // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
        assert_eq!(pem, "a\n[개인키 가림]\nb");
        assert_eq!(redact("평범한 문장입니다. token 이라는 단어만 있음"), "평범한 문장입니다. token 이라는 단어만 있음");
    }

    #[test]
    fn redacts_formats() {
        let cases = [
            r#"{"password": "hunter2hunter2", "user": "kim"}"#,
            concat!("accessToken=abcd", "efgh12345678"), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
            concat!("DATABASE_URL=postgres://admin:", "s3cr3tpass@db.example.com:5432/app"),
            "Authorization: Basic dXNlcjpwYXNz",
            concat!("-----BEG", "IN PGP PRIV", "ATE KEY BLOCK-----\nlQOYBF\n"),
            concat!("-----BEG", "IN OPENSSH PRIV", "ATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA"),
            concat!("hf", "_abcdefghijklmnopqrstuvwxyz0123456789"),
            concat!("whs", "ec_abcdefghijklmnopqrstuvwx"),
            concat!("GOC", "SPX-abcdefghijklmnopqrstuv"),
            concat!("https://hooks", ".slack.com/services/T0000/B0000/abcdefghijklmnopqrstuvwx"),
        ];
        let secrets = ["hunter2hunter2", "abcdefgh12345678", "s3cr3tpass", "dXNlcjpwYXNz", "lQOYBF", "b3BlbnNzaC1rZXkt",
                       "hijklmnopqrstuvwxyz0123456789", "ijklmnopqrstuvwx", "ghijklmnopqrstuv", "abcdefghijklmnopqrstuvwx"];
        for (c, secret) in cases.iter().zip(secrets) {
            let r = redact(c);
            assert!(!r.contains(secret), "not masked: {c} -> {r}");
        }
        assert!(redact(r#"{"password": "hunter2hunter2"}"#).contains("password"));
        assert!(redact(concat!("postgres://admin:", "s3cr3tpass@db")).contains("admin:[가림]@"));
        // 평범한 문장은 그대로
        for plain in ["토큰 사용량을 줄였습니다.", "token 이라는 단어", "Opus 5.5 로 바꿨고 password 정책은 유지"] {
            assert_eq!(redact(plain), plain);
        }
    }

    #[test]
    fn safe_masks_before_clip() {
        let r = safe(concat!("key sk-", "ant-abcdefghijklmnopqrstuvwxyz0123"), 12);
        assert!(!r.contains("abcdef"), "{r}");
    }

    #[test]
    fn asks() {
        assert!(asks_user("정리했습니다.\n\n추천안으로 가도 될까요?"));
        assert!(asks_user("바꾸고 싶은 항목만 말씀해 주세요."));
        assert!(!asks_user("배포를 마쳤습니다."));
    }

    /// 화면의 결정 영역 감지(tests/decision.test.ts)와 같은 사례 — 목록·알림의 "답이 필요해요"가 카드와 어긋나지 않게
    #[test]
    fn ask_line_finds_decisions() {
        let hits: &[(&str, &str)] = &[
            ("검토를 마쳤습니다.\n\n1. A안 — 지금 표를 고친다\n2. B안 — 새 표를 만든다\n\n두 가지 중 고르세요.", "두 가지 중 고르세요."),
            ("1. A\n2. B\n\n두가지중 고르세요", "두가지중 고르세요"),
            ("조사를 마쳤습니다.\n\n어느 쪽으로 할까요?\n\n1. 옛 경로로 돌리기\n2. 새 문서 만들기", "어느 쪽으로 할까요?"),
            ("Which approach should I take?\n\nA) Patch the parser\nB) Rewrite the module", "Which approach should I take?"),
            ("빌드를 돌리려면 승인이 필요합니다. 승인해 주시면 바로 진행하겠습니다.", "빌드를 돌리려면 승인이 필요합니다. 승인해 주시면 바로 진행하겠습니다."),
            ("① 그대로 두기\n② 지우기\n\n원하는 쪽을 알려 주세요.", "원하는 쪽을 알려 주세요."),
            ("옵션 A: 캐시 끄기\n옵션 B: 키 바꾸기\n\nLet me know which one you prefer.", "Let me know which one you prefer."),
            ("어떤 걸로 할까요? 추천은 1번입니다.", "어떤 걸로 할까요? 추천은 1번입니다."),
            ("다음 중 무엇으로 할까요?\n추천은 2번입니다.", "다음 중 무엇으로 할까요?"),
            ("**어느 쪽으로 갈까요?**", "어느 쪽으로 갈까요?"),
            ("1. 지원서\n2. 포트폴리오\n\n진행하실 것을 골라 주세요. 조사 결론은 메모리에 남겨 두었습니다.", "진행하실 것을 골라 주세요. 조사 결론은 메모리에 남겨 두었습니다."),
            ("푸시할지, 설치 파일까지 만들지 정해 주세요.\n앱 재시작은 지시가 있을 때만 하겠습니다.", "푸시할지, 설치 파일까지 만들지 정해 주세요."),
            ("Tests pass. Do you want me to merge into main or keep it on the release branch?", "Tests pass. Do you want me to merge into main or keep it on the release branch?"),
        ];
        for (text, want) in hits {
            assert_eq!(ask_line(text).as_deref(), Some(*want), "{text}");
        }
        let misses = [
            "배포를 마쳤습니다. 시험 64개가 모두 통과했습니다.",
            "고쳤습니다.\n\n더 필요한 게 있으면 말씀해 주세요.",
            "Done. Let me know if you have any questions.",
            "왜 느렸을까요? 캐시가 꺼져 있었습니다. 켜고 다시 쟀더니 1.8배 빨라졌습니다.",
            "고친 코드입니다.\n\n```js\nconst x = a ? b : c;\n// 됐나?\n```",
            "## 다음 단계\n\n1. 배포\n2. 문서 갱신",
            "All set.\n\nIs there anything else I can help with?",
            "정리했습니다. 더 도와드릴 일이 있을까요?",
            "원인은 무엇이었을까요?\n\n- 캐시가 꺼져 있었습니다\n- 인덱스가 없었습니다",
            "쓴 옵션은 `--dry-run?` 입니다",
            "필요하면 테스트를 더 추가해 드리겠습니다.",
            "I updated the parser. Let me know if you'd like me to add more tests.",
            "고쳤습니다.\n\n이상한 곳이 있으면 알려 주세요.\n스크린샷이 있으면 더 빨리 찾습니다.",
            "캐시를 꺼야 할까요?\n\n아닙니다. 키만 바꾸면 됩니다.",
            "하이! 무엇을 도와드릴까요?",
            "",
        ];
        for text in misses {
            assert_eq!(ask_line(text), None, "{text}");
        }
    }

    #[test]
    fn channel_tag() {
        assert_eq!(strip_channel_tag("<channel source=\"ai-inbox\" reply_id=\"rp_1\">\n폰 답\n</channel>"), "폰 답");
        assert_eq!(strip_channel_tag("그냥 글"), "그냥 글");
    }

    #[test]
    fn peer() {
        let (n, b) = parse_peer("Another Claude session sent a message: <cross-session-message from=\"uds:/tmp/x.sock\" from-name=\"dev-02\" from-mode=\"bypass\">받았어</cross-session-message>");
        assert_eq!(n.as_deref(), Some("dev-02"));
        assert_eq!(b, "받았어");
    }

    #[test]
    fn rewake_lines() {
        // 지금 판: 새 안내(wake::NOTE)와 새 머리말
        let raw = format!(
            "<task-notification>\n<summary>Stop hook feedback</summary>\n</task-notification>\n<system-reminder>\nStop hook blocking error from command \"Stop\": {}\n\n{}\n</system-reminder>",
            crate::wake::NOTE,
            crate::conoti::wrap_desk("테스트 돌려 줘")
        );
        assert_eq!(rewake_message(&raw).as_deref(), Some("Conoti AI 앱에서 보낸 사용자 메시지\n\n테스트 돌려 줘"));
        let sched = format!("Stop hook blocking error from command \"x\": {}\n\n{}", crate::wake::NOTE, crate::conoti::wrap_sched("예약"));
        assert!(rewake_message(&sched).unwrap().starts_with(crate::conoti::SCHED_HEADER));
        // 0.11 이하(옛 이름)의 기록 — 대화 기록에 그대로 남아 다시 읽힌다
        let raw = "<task-notification>\n<summary>Stop hook feedback</summary>\n</task-notification>\n<system-reminder>\nStop hook blocking error from command \"ConfigChange:user_settings\": 사용자가 AI Inbox(데스크톱 앱·폰)에서 이 세션에 보낸 다음 지시입니다.\n\nAI Inbox 앱에서 보낸 사용자 메시지\n\n테스트 돌려 줘\n</system-reminder>";
        assert_eq!(rewake_message(raw).as_deref(), Some("AI Inbox 앱에서 보낸 사용자 메시지\n\n테스트 돌려 줘"));
        assert_eq!(rewake_message("<task-notification><summary>CI 끝</summary></task-notification>"), None);
        assert_eq!(rewake_message("Stop hook blocking error from command \"x\": 남의 훅 오류"), None);
    }

    #[test]
    fn reply_quote_round_trip() {
        let l = quote_line(12, "response", "**배포**했습니다.\n\n`dev` 에 「올림」");
        assert_eq!(l, "답장: #12 결과 「배포했습니다. dev 에 \"올림\"」");
        let body = format!("{l}\n\n그럼 운영도 올려 줘");
        let (q, rest) = split_quote(&body);
        assert_eq!(q, Some(Quote { seq: 12, part: "response", text: "배포했습니다. dev 에 \"올림\"".into() }));
        assert_eq!(rest, "그럼 운영도 올려 줘");
        let only = quote_line(3, "prompt", "원래 요청");
        let (q, rest) = split_quote(&only);
        assert_eq!((q.map(|q| (q.seq, q.part)), rest), (Some((3, "prompt")), ""));
        // 답장 줄이 없으면 그대로
        assert_eq!(split_quote("답장: 고마워"), (None, "답장: 고마워"));
        assert_eq!(split_quote("그냥 말").1, "그냥 말");
        // 긴 결과는 240자에서 자른다
        assert_eq!(quote_line(1, "response", &"가".repeat(500)).chars().filter(|c| *c == '가').count(), 240);
    }

    #[test]
    fn echo_quote_is_stripped() {
        // 옛 머리말(0.11 이하 기록)·새 머리말 모두
        let t = "> 📥 폰에서 온 사용자 답 (AI Inbox · 코노티)\n> 요청: 빌드\n>\n> 배포해 줘\n\n배포했습니다.";
        assert_eq!(strip_echo(t), "배포했습니다.");
        let t = "> 📥 폰에서 온 사용자 답 (Conoti AI · 코노티)\n> 요청: 빌드\n>\n> 배포해 줘\n\n배포했습니다.";
        assert_eq!(strip_echo(t), "배포했습니다.");
        // 인용만 있는 글 조각은 빈 글
        assert_eq!(strip_echo("> 📥 AI Inbox 앱에서 보낸 사용자 메시지\n>\n> 테스트"), "");
        // 표시 없는 인용·평범한 글은 그대로
        assert_eq!(strip_echo("> 참고\n본문"), "> 참고\n본문");
        assert_eq!(strip_echo("배포했습니다 📥"), "배포했습니다 📥");
    }
}
