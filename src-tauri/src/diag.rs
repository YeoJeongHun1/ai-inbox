//! 앱 진단 모음 — 문제 신고에 붙여 넣을 글(사이드바 아래 정보 창의 [진단 복사]).
//!
//! 모으는 것: 앱 판·빌드·DB 스키마 · OS·CPU · 데이터 폴더·DB 크기·세션·요청 수 · claude·codex 실행 파일과 판 · 훅 설치 상태 ·
//! 알림 설정 · 폰 연결 상태(켜짐·연결·기기 수) · 폰 연결 진단 기록(`relay.log`) 끝 [`LOG_LINES`]줄.
//! 모으지 않는 것: 대화·요청·응답 글, 세션 이름, 기기 이름, 계정, 키.
//! 가림([`mask`] — 모은 값 전부에 건다):
//! - 이 PC 의 홈 폴더 경로 → `~` · 그 밖의 `/Users/<이름>`·`/home/<이름>`·`C:\Users\<이름>` → `~<가림>`
//! - 메일 주소 → `[메일]`
//! - 키·토큰 꼴(`sk-…` · `Bearer`/`Basic …` · `Authorization:` 값 · `key=`/`token=`/`secret=`/`password=` 값(`access_token=` 처럼
//!   이어 붙인 이름과 JSON `"token":"…"` 꼴 포함) · 쿠키 · URL 의 `code=`/`sig=` · JWT · 32자 넘는 16진수·base64 덩어리) → `[가림]`
//!   (낱말을 이은 긴 경로는 덩어리로 치지 않는다) · 끝에 앱 공용 [`crate::text::redact`] 를 한 번 더
//! - 전화번호 → `[전화]`
//! - 세션 ID(UUID) → 앞 8자 + `…`

use std::sync::OnceLock;

use regex::Regex;
use rusqlite::Connection;
use serde::Serialize;

use crate::{db, paths};

type R<T> = Result<T, String>;

/// 진단 기록에서 보일 끝 줄 수
pub const LOG_LINES: usize = 20;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Report {
    pub rows: Vec<Row>,
    /// 폰 연결 진단 기록 끝부분(가린 뒤) — 없으면 빈 목록
    pub log: Vec<String>,
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("진단 가림 정규식"))
}

/// 긴 덩어리가 키가 아니라 경로(낱말을 `/`·`-`·`_` 로 이은 것)로 보이면 true — BLOB 규칙의 지나친 가림을 막는다.
/// 무작위 키는 조각마다 대소문자·숫자가 섞여 아래 낱말 꼴을 거의 통과하지 못한다(33자 기준 약 10^-8).
/// `+`·`=` 가 있으면 표준 base64 로 보고 경로로 치지 않는다.
fn path_like(m: &str) -> bool {
    static WORD: OnceLock<Regex> = OnceLock::new();
    // 짧은 소문자·숫자 조각(x64·run·01·v2) · 낱말·CamelCase(Users·Library·AppData·iCloud) 뒤 숫자 · 짧은 약어(AI·XDG·A1)
    let word = re(&WORD, r"^(?:[a-z0-9]{1,12}|(?:[A-Z]?[a-z]+)+[0-9]{0,4}|[A-Z]{1,5}[0-9]{0,3})$");
    if m.contains(['+', '=']) {
        return false;
    }
    let mut pieces = m.split(['/', '-', '_']).filter(|p| !p.is_empty()).peekable();
    pieces.peek().is_some() && pieces.all(|p| word.is_match(p))
}

/// 개인 정보 가리기 — `home` 은 이 PC 의 홈 폴더(없으면 빈 글)
pub fn mask(s: &str, home: &str) -> String {
    static EMAIL: OnceLock<Regex> = OnceLock::new();
    static OTHER_HOME: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static AUTHZ: OnceLock<Regex> = OnceLock::new();
    static COOKIE: OnceLock<Regex> = OnceLock::new();
    static KV: OnceLock<Regex> = OnceLock::new();
    static QUERY: OnceLock<Regex> = OnceLock::new();
    static SK: OnceLock<Regex> = OnceLock::new();
    static JWT: OnceLock<Regex> = OnceLock::new();
    static UUID: OnceLock<Regex> = OnceLock::new();
    static PHONE: OnceLock<Regex> = OnceLock::new();
    static BLOB: OnceLock<Regex> = OnceLock::new();
    let mut out = s.to_string();
    // 이 PC 의 홈 — 경로 구분자 두 꼴 모두(Windows 는 / 로 적힌 곳도 있다)
    let home = home.trim_end_matches(['/', '\\']);
    if home.len() > 1 {
        out = out.replace(home, "~");
        let alt = home.replace('\\', "/");
        if alt != home {
            out = out.replace(&alt, "~");
        }
    }
    out = re(&OTHER_HOME, r"(?i)(/Users/|/home/|[A-Z]:[\\/]Users[\\/])[^/\\\s:]+").replace_all(&out, "~<가림>").into_owned();
    out = re(&EMAIL, r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}").replace_all(&out, "[메일]").into_owned();
    // 쿠키는 `a=b; c=d` 처럼 여러 쌍이라 줄(또는 따옴표) 끝까지
    out = re(&COOKIE, r#"(?i)(?-u:\b)((?:set[-_])?cookies?)(["']?\s*[=:]\s*["']?)[^\r\n"']+"#).replace_all(&out, "$1$2[가림]").into_owned();
    // Authorization 머리 — 방식(Bearer·Basic·Digest…)은 남기고 값만
    out = re(&AUTHZ, r#"(?i)(?-u:\b)((?:proxy-)?authorization)(["']?\s*[=:]\s*["']?)(?:([A-Za-z][A-Za-z0-9\-]*)\s+)?[^\s"',;\[]+"#)
        .replace_all(&out, |c: &regex::Captures| {
            let scheme = c.get(3).map(|m| format!("{} ", m.as_str())).unwrap_or_default();
            format!("{}{}{scheme}[가림]", &c[1], &c[2])
        })
        .into_owned();
    // Basic 은 영어 낱말(basic mode)과 헷갈리지 않게 8자 넘는 base64 만
    out = re(&BEARER, r"(?i)(?-u:\b)(?:(bearer)\s+[A-Za-z0-9._~+/=\-]+|basic\s+[A-Za-z0-9+/]{8,}={0,2})")
        .replace_all(&out, |c: &regex::Captures| if c.get(1).is_some() { "Bearer [가림]" } else { "Basic [가림]" })
        .into_owned();
    // key=v · key: v · "key":"v" · access_token=v(밑줄·하이픈·점으로 이은 이름 — `\b` 가 `_` 뒤에서 안 끊기므로 앞 조각까지 이름으로 잡는다)
    out = re(
        &KV,
        r#"(?i)(?-u:\b)([A-Za-z0-9_.\-]*(?:api[_-]?key|apikey|key|token|secret|password|passwd|pwd|passphrase|credential|auth)s?)(["']?\s*[=:]\s*["']?)[^\s"',;&{}\[\]()<>]+"#,
    )
    .replace_all(&out, "$1$2[가림]")
    .into_owned();
    // URL 질의의 일회용 값(OAuth code·서명·티켓) — 이름에 token·key 가 든 것은 위 KV 가 잡는다
    out = re(&QUERY, r#"(?i)([?&#;](?:code|auth_?code|ticket|otp|sig|signature)=)[^&#\s"'<>]+"#).replace_all(&out, "$1[가림]").into_owned();
    out = re(&SK, r"(?-u:\b)sk-[A-Za-z0-9_\-]{8,}").replace_all(&out, "[가림]").into_owned();
    // JWT — 조각이 짧아 아래 BLOB 에 안 걸려도(서명 없는 `a.b.` 꼴 포함)
    out = re(&JWT, r"(?-u:\b)eyJ[A-Za-z0-9_\-]*\.[A-Za-z0-9_\-]+(?:\.[A-Za-z0-9_\-]*)?").replace_all(&out, "[가림]").into_owned();
    out = re(&UUID, r"(?i)\b([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b").replace_all(&out, "$1…").into_owned();
    // 전화번호 — 국제(+국가번호, 구분자 필수 또는 E.164 붙임) · 국내(0으로 시작, 구분자) · 휴대폰 붙임 · 북미 3-3-4.
    // 판(0.14.0)·날짜(2026-11-09)·시각·IP 는 자릿수·구분자가 맞지 않아 걸리지 않는다
    out = re(
        &PHONE,
        r"\+\d{1,3}[\s.\-]\(?\d{1,4}\)?(?:[\s.\-]\d{2,4}){2,3}(?-u:\b)|\+[1-9]\d{9,14}(?-u:\b)|(?-u:\b)0\d{1,2}[\s.\-]\d{3,4}[\s.\-]\d{4}(?-u:\b)|(?-u:\b)01[016789]\d{7,8}(?-u:\b)|\(\d{3}\)\s?\d{3}[.\-]\d{4}(?-u:\b)|(?-u:\b)\d{3}[.\-]\d{3}[.\-]\d{4}(?-u:\b)",
    )
    .replace_all(&out, "[전화]")
    .into_owned();
    // 긴 덩어리(16진수·base64) — 낱말을 이은 경로는 남긴다([`path_like`])
    out = re(&BLOB, r"[A-Za-z0-9+/_\-]{33,}={0,2}")
        .replace_all(&out, |c: &regex::Captures| if path_like(&c[0]) { c[0].to_string() } else { "[가림]".to_string() })
        .into_owned();
    // 마지막으로 앱 공용 가림(text::redact — 개인키 블록·URL 자격증명·알려진 키 꼴)을 한 번 더 — 위에서 못 잡은 짧은 키 꼴(AKIA… 등)
    crate::text::redact(&out)
}

/// 글의 끝 n 줄(빈 줄 빼고)
pub fn tail(text: &str, n: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect()
}

fn row(rows: &mut Vec<Row>, key: &str, value: impl Into<String>) {
    rows.push(Row { key: key.into(), value: value.into() });
}

fn yes(b: bool) -> &'static str {
    if b {
        "켬"
    } else {
        "끔"
    }
}

/// DB 에서 읽는 줄(잠금 안에서 — 짧다)
fn db_rows(conn: &Connection, rows: &mut Vec<Row>) {
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let schema = db::get_meta(conn, "schema_version").unwrap_or_else(|| db::SCHEMA_VERSION.to_string());
    row(rows, "DB 스키마", format!("v{schema}"));
    row(rows, "세션·요청", format!("{} · {}", count("SELECT COUNT(*) FROM session"), count("SELECT COUNT(*) FROM turn WHERE hidden = 0")));
    row(
        rows,
        "알림",
        format!(
            "{} · 본문 {} · {}초 미만 생략",
            yes(db::setting_i64(conn, "notify", 1) != 0),
            yes(db::setting_i64(conn, "notify_body", 1) != 0),
            db::setting_i64(conn, "notify_min_sec", 0)
        ),
    );
    row(rows, "마지막 훅 신호", db::get_meta(conn, "hook_last_at").unwrap_or_else(|| "없음".into()));
    let devices = crate::relay::devices(conn).len();
    row(rows, "폰 연결", format!("{} · 기기 {devices}대", yes(crate::relay::enabled(conn))));
}

/// 화면 스레드 밖에서 모은다(실행 파일 판 확인에 수백 ms)
#[tauri::command]
pub async fn diag_report(app: tauri::AppHandle) -> R<Report> {
    use tauri::Manager;
    let version = app.package_info().version.to_string();
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut rows = Vec::new();
        row(&mut rows, "앱", format!("Conoti AI v{version} · 빌드 {} UTC", crate::api::BUILD_TIME));
        row(&mut rows, "OS", format!("{} {}{}", std::env::consts::OS, std::env::consts::ARCH, os_version().map(|v| format!(" · {v}")).unwrap_or_default()));
        let data = paths::data_dir();
        let db_path = paths::db_path();
        let db_bytes: u64 = ["", "-wal"].iter().map(|s| std::fs::metadata(format!("{}{}", db_path.display(), s)).map(|m| m.len()).unwrap_or(0)).sum();
        row(&mut rows, "데이터 폴더", data.to_string_lossy());
        row(&mut rows, "DB 크기", format!("{:.1} MB", db_bytes as f64 / 1_048_576.0));
        {
            let state = app2.state::<crate::AppState>();
            let conn = state.conn.lock().map_err(|e| e.to_string())?;
            db_rows(&conn, &mut rows);
        }
        {
            let shared = app2.state::<std::sync::Arc<crate::relay::Shared>>();
            let st = shared.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let err = st.error.map(|e| format!(" · 오류 {e}")).unwrap_or_default();
            row(&mut rows, "폰 연결 상태", format!("{} · 연결된 폰 {}{err}", st.state, st.phones_online));
        }
        row(&mut rows, "오프라인 스위치", yes(crate::net_gate::offline()));
        let claude = crate::deliver::find_claude();
        row(&mut rows, "claude", cli_line(claude.as_deref(), claude_version()));
        let codex = crate::codex::find_codex();
        row(&mut rows, "codex", cli_line(codex.as_deref(), codex.as_ref().and_then(|_| crate::codex::version())));
        row(&mut rows, "훅", hook_line(crate::install::status()));
        let log = std::fs::read_to_string(data.join("relay.log")).map(|t| tail(&t, LOG_LINES)).unwrap_or_default();
        let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Report {
            rows: rows.into_iter().map(|r| Row { key: r.key, value: mask(&r.value, &home) }).collect(),
            log: log.iter().map(|l| mask(l, &home)).collect(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn cli_line(path: Option<&std::path::Path>, version: Option<String>) -> String {
    match path {
        None => "찾지 못함".into(),
        Some(p) => format!("{} · {}", version.unwrap_or_else(|| "판 모름".into()), p.to_string_lossy()),
    }
}

fn claude_version() -> Option<String> {
    let mut c = crate::deliver::claude_cmd().ok()?;
    c.arg("--version").stdin(std::process::Stdio::null());
    let out = crate::deliver::output_within(c, std::time::Duration::from_secs(8))?;
    let v = String::from_utf8_lossy(&out.stdout).split_whitespace().next()?.to_string();
    (v.len() < 40).then_some(v)
}

/// 훅 상태 한 줄 — 이벤트 이름만(명령 경로는 다른 줄의 실행 파일로 충분하다)
pub fn hook_line(st: Result<crate::install::HookStatus, String>) -> String {
    match st {
        Err(e) => format!("확인 못 함 · {e}"),
        Ok(h) => hook_parts(
            h.installed_events.len(),
            &h.missing_events,
            h.stale_command.is_some(),
            !h.wake_missing.is_empty() || h.read_missing,
            h.permit_missing,
        ),
    }
}

/// 훅 한 줄의 조각 — 문제가 있는 것만 붙인다
pub fn hook_parts(installed: usize, missing: &[String], stale: bool, outdated: bool, permit_missing: bool) -> String {
    let mut parts = vec![format!("설치 {installed}개")];
    if !missing.is_empty() {
        parts.push(format!("빠짐 {}", missing.join(",")));
    }
    if stale {
        parts.push("다른 위치의 앱을 가리킴".into());
    }
    if outdated {
        parts.push("업데이트 필요".into());
    }
    if permit_missing {
        parts.push("허용 확인 훅 없음".into());
    }
    parts.join(" · ")
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    let mut c = std::process::Command::new("/usr/bin/sw_vers");
    c.arg("-productVersion").stdin(std::process::Stdio::null());
    let out = crate::deliver::output_within(c, std::time::Duration::from_secs(3))?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty() && v.len() < 20).then_some(v)
}

#[cfg(not(target_os = "macos"))]
fn os_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/someone";

    #[test]
    fn home_paths_become_tilde() {
        assert_eq!(mask("/Users/someone/Library/Application Support/x", HOME), "~/Library/Application Support/x");
        assert_eq!(mask("/Users/other/.claude", HOME), "~<가림>/.claude", "다른 사용자 홈도 이름을 가린다");
        assert_eq!(mask("/home/alice/bin/claude", ""), "~<가림>/bin/claude");
        assert_eq!(mask(r"C:\Users\Bob\AppData\Roaming\npm\claude.cmd", ""), r"~<가림>\AppData\Roaming\npm\claude.cmd");
        assert_eq!(mask(r"C:/Users/Bob/.local/bin/claude.exe", r"C:\Users\Bob"), "~/.local/bin/claude.exe", "Windows 홈이 / 로 적혀도");
        assert_eq!(mask("/opt/homebrew/bin/claude", HOME), "/opt/homebrew/bin/claude", "홈 밖 경로는 그대로");
    }

    #[test]
    fn emails_keys_and_tokens_are_hidden() {
        assert_eq!(mask("계정 me.name+tag@example.co.kr 로그인", HOME), "계정 [메일] 로그인");
        assert_eq!(mask("Authorization: Bearer abc.def-123", HOME), "Authorization: Bearer [가림]");
        assert_eq!(mask("api_key=abcd1234 token: \"xyz\"", HOME), "api_key=[가림] token: \"[가림]\"");
        assert_eq!(mask(concat!("using sk-", "ant-api03-abcdefghijkl"), HOME), "using [가림]");
        assert_eq!(mask("digest 0123456789abcdef0123456789abcdef01", HOME), "digest [가림]", "긴 16진수 덩어리");
        assert_eq!(mask("v2.1.299 · 2026-11-09T00:00:00Z", HOME), "v2.1.299 · 2026-11-09T00:00:00Z", "판·시각은 그대로");
    }

    /// 화면 확인에서 그대로 나온 꼴들 — 값은 모두 합성
    #[test]
    fn gaps_from_screen_check_are_hidden() {
        let cases = [
            (r#"{"token":"FAKEjsonTok1","error":"x"}"#, r#"{"token":"[가림]","error":"x"}"#),
            (r#"{"access_token": "FAKEacc1"}"#, r#"{"access_token": "[가림]"}"#),
            ("access_token=FAKEacc1 refresh_token=FAKEref2 client_secret=FAKEsec3", "access_token=[가림] refresh_token=[가림] client_secret=[가림]"),
            ("Authorization: Basic RkFLRTpGQUtF", "Authorization: Basic [가림]"),
            ("authorization=Digest FAKEdig", "authorization=Digest [가림]"),
            ("hdr basic RkFLRTpGQUtFRkFLRQ== end", "hdr Basic [가림] end"),
            ("cookie=FAKEcookie1", "cookie=[가림]"),
            ("Cookie: sid=FAKE1; theme=dark", "Cookie: [가림]"),
            ("set-cookie: a=FAKE2; Path=/", "set-cookie: [가림]"),
            ("callback ?code=FAKEcode9&state=s1", "callback ?code=[가림]&state=s1"),
            ("https://x.example/cb#code=FAKE&sig=FAKEsig", "https://x.example/cb#code=[가림]&sig=[가림]"),
            (concat!("jwt eyJhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiJmYWtlIn0.FAKESIG141x"), "jwt [가림]"), // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
            (concat!("jwt eyJhbGciOiJub25lIn0.", "eyJzIjoxfQ. 끝"), "jwt [가림] 끝"),
            ("phone 010-1234-5678", "phone [전화]"),
            ("번호010-1234-5678 끝", "번호[전화] 끝"),
            ("+82 10-1234-5678 / +821012345678 / 01012345678", "[전화] / [전화] / [전화]"),
            ("02-123-4567 · (415) 555-0100 · 415.555.0100", "[전화] · [전화] · [전화]"),
            ("값token=FAKEkr12", "값token=[가림]"),
        ];
        for (input, want) in cases {
            assert_eq!(mask(input, HOME), want, "입력: {input}");
        }
    }

    #[test]
    fn shared_key_shapes_are_hidden_too() {
        // 앱 공용 가림(text::redact)이 아는 짧은 키 꼴 — 33자 미만이라 BLOB 에 안 걸린다
        let out = mask(concat!("aws AK", "IAFAKEFAKEFAKE1234 끝"), HOME);
        assert!(!out.contains("FAKEFAKEFAKE1234"), "{out}");
        let out = mask(concat!("pem -----BEG", "IN PRIV", "ATE KEY-----\nFAKE\n-----END PRIV", "ATE KEY-----"), HOME);
        assert!(!out.contains("FAKE\n"), "{out}");
        let out = mask(concat!("db https://user:", "FAKEpw@db.example/x"), HOME);
        assert!(!out.contains("FAKEpw"), "{out}");
    }

    #[test]
    fn long_word_paths_stay_readable() {
        // 점 없는 33자 넘는 경로가 통째로 가려지면 데이터 폴더 줄을 읽을 수 없다
        assert_eq!(mask("/Users/someone/.local/share/app-x/run-01/data-folder-for-x64", HOME), "~/.local/share/app-x/run-01/data-folder-for-x64");
        assert_eq!(mask("/Users/other/.app-x-x64-data/AppData/LocalLow/CoreSimulator", HOME), "~<가림>/.app-x-x64-data/AppData/LocalLow/CoreSimulator");
        assert_eq!(mask(r"D:\conoti-data\Application_Support\AI\backups\2026", HOME), r"D:\conoti-data\Application_Support\AI\backups\2026", "\\ 는 덩어리 글자가 아니라 원래 안 걸린다");
        assert_eq!(mask("/srv/conoti/desktop-data/phone-relay/backups/v2/2026", HOME), "/srv/conoti/desktop-data/phone-relay/backups/v2/2026");
        // 경로처럼 / 가 섞여도 무작위 조각이면 가린다(표준 base64 — / 와 + 가 섞인다)
        assert_eq!(mask("k Zm9vYmFyYmF6/QUJDREVGR0hJSktMTU5PUFFSU1RVVldY 끝", HOME), "k [가림] 끝");
        assert_eq!(mask("k FAKEFAKEaB3dE5fG7hJ9kL1mN3pQ5rS7tU9v+wX/yZ== 끝", HOME), "k [가림] 끝");
        assert_eq!(mask("p /api/v1/tokens/aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3 끝", HOME), "p [가림] 끝", "경로 안의 무작위 조각은 경로째");
        assert_eq!(mask(concat!("gh", "p_FAKEaB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3"), HOME), "[가림]"); // 가짜 값 — 스캐너 오탐을 피하려 쪼갬
    }

    #[test]
    fn ordinary_diagnostics_are_left_alone() {
        for s in [
            "Conoti AI v0.14.0 · 빌드 2026-11-09 08:00 UTC",
            "macos aarch64 · 26.4",
            "12.3 MB · 400 · 1234",
            "127.0.0.1:47823 연결 · 192.168.0.10 · pid 28445445",
            "2026-11-09T17:40:01+09:00 재연결 3회 · 지연 1.5s",
            "설치 6개 · 업데이트 필요",
            "basic mode 켬 · exit code: 1 · ?page=2&v=3",
            "2.1.299 (Claude Code) · /opt/homebrew/bin/claude",
            "1.7.1+123 · build 20261109",
        ] {
            assert_eq!(mask(s, HOME), s, "그대로여야: {s}");
        }
    }

    #[test]
    fn session_ids_are_shortened() {
        assert_eq!(mask("sid 5c5c5c5c-0000-4000-8000-000000000001 끝", HOME), "sid 5c5c5c5c… 끝");
    }

    #[test]
    fn tail_keeps_last_non_empty_lines() {
        assert_eq!(tail("a\n\nb\nc\n\n", 2), vec!["b".to_string(), "c".to_string()]);
        assert_eq!(tail("", 5), Vec::<String>::new());
        assert_eq!(tail("x", 5), vec!["x".to_string()]);
    }

    #[test]
    fn hook_line_names_problems_only() {
        assert_eq!(hook_parts(2, &[], false, false, false), "설치 2개");
        assert_eq!(hook_parts(0, &["Stop".into()], true, true, true), "설치 0개 · 빠짐 Stop · 다른 위치의 앱을 가리킴 · 업데이트 필요 · 허용 확인 훅 없음");
        assert_eq!(hook_line(Err("읽지 못함".into())), "확인 못 함 · 읽지 못함");
    }
}
