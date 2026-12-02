//! 1회성 요청(비대화형 실행) — `codex exec`·`claude -p` 처럼 다른 도구·스크립트가 한 번 묻고 끝내는 실행을 세션 목록에 만들지 정한다
//! (설정 `oneshot_codex`·`oneshot_claude`: 0 세션으로 만든다 · 1 세션 없이 끝나면 알림만(기본) · 2 세션도 알림도 없음).
//!
//! 판별 신호(실측):
//! - Codex(0.16x 기록): rollout 첫 줄 `session_meta` 의 `source == "exec"` 또는 `originator == "codex_exec"`.
//!   대화형(터미널 TUI·IDE·데스크톱 앱)은 `source` 가 `cli`·`vscode`, `originator` 가 `codex-tui`·`codex_vscode`·`Codex Desktop` 같은 값.
//! - Claude Code(2.1.299, 임시 설정 폴더 · API 닫은 채로 실측): 진입점 `entrypoint == "sdk-cli"` 가 `claude -p` 다. 같은 값이 세 곳에 있다 —
//!   대화 기록 줄의 `entrypoint` · 세션 등록부(`sessions/<pid>.json`)의 `entrypoint` · 훅 프로세스의 환경변수 `CLAUDE_CODE_ENTRYPOINT`(훅이 스풀에 남김).
//!   다른 Claude 세션 안에서 띄운 `-p` 도 부모의 `cli` 를 물려받지 않고 `sdk-cli` 로 찍는다. 대화형 터미널·`--bg`·데몬 세션은 `cli`
//!   (등록부 `kind` 는 `-p` 도 `interactive` 라 신호가 아니다). Agent SDK(`sdk-ts`·`sdk-py`)·IDE·데스크톱 앱 등 그 밖의 값은 오래 도는 대화일 수 있어 세션으로 둔다.
//! 대화형 세션을 숨기지 않으려고 아래는 늘 세션으로 둔다(`verdict` — 확신이 없으면 세션):
//!   - 이미 세션 행이 있는 세션(이 설정이 생기기 전에 만들어진 것 · 앱이 `-p --resume` 으로 압축·비우는 세션 — 정리는 세션 정리로)
//!   - 첫 요청이 이 앱에서 보낸 말(새 작업 창·폰 — 앱 머리말)이거나 명령(`/clear` 로 새로 생긴 세션은 첫 줄이 `/clear` 메아리다 — 앱의 비우기 뒤 이어지는 세션)
//!   - 첫 줄을 읽지 못한·진입점을 알 수 없는 기록 · 앞부분을 읽지 않은 기록(백필 기간 밖에서 다시 늘어난 기록)
//!   - 요청이 두 개 이상 붙거나 대화형 진입점 줄이 이어 붙은 기록(이어 간 대화 — 그때 처음부터 다시 읽어 세션으로 만든다, `ingest::shot_promote`)
//!   - 훅·등록부: 비우기·이어 열기·압축으로 시작한 세션(SessionStart `source` 가 `startup` 이 아님) · 진입점 값이 없는 옛 훅
//! 앱 내부 실행(`llm-scratch/`·`AI_INBOX_INTERNAL`)·하위 에이전트는 이 판별 전에 따로 건너뛴다(그대로).
//! 판별은 기록을 처음 볼 때 한 번 — 설정을 바꾸면 그 뒤에 새로 시작하는 실행부터 따른다(이미 숨긴 것은 그대로 숨김 · 이미 만든 세션은 그대로).

use rusqlite::Connection;
use serde_json::Value;

/// 설정 키 — 값 0·1·2(`Mode`)
pub const KEY_CODEX: &str = "oneshot_codex";
pub const KEY_CLAUDE: &str = "oneshot_claude";
/// `claude -p` 의 진입점(대화 기록·등록부·훅 환경변수 공통)
pub const CLAUDE_PRINT: &str = "sdk-cli";

/// 1회성 실행을 어떻게 다루나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 세션으로 만든다(이 설정 전의 동작)
    Session = 0,
    /// 세션은 만들지 않고, 끝나면 PC 알림만(알림 설정을 따른다)
    Notify = 1,
    /// 세션도 알림도 없음
    Ignore = 2,
}

/// 저장값이 없을 때 — 세션은 만들지 않되 끝났다는 알림은 이전처럼 받는다
pub const DEFAULT: Mode = Mode::Notify;

impl Mode {
    pub fn from_i64(v: i64) -> Mode {
        match v {
            0 => Mode::Session,
            2 => Mode::Ignore,
            1 => Mode::Notify,
            _ => DEFAULT,
        }
    }
}

/// 설정 값 검사(`api::check_setting` 이 부른다) — 이 파일의 키가 아니면 None
pub fn setting_ok(key: &str, value: i64) -> Option<bool> {
    (key == KEY_CODEX || key == KEY_CLAUDE).then_some((0..=2).contains(&value))
}

pub fn codex_mode(conn: &Connection) -> Mode {
    Mode::from_i64(crate::db::setting_i64(conn, KEY_CODEX, DEFAULT as i64))
}

pub fn claude_mode(conn: &Connection) -> Mode {
    Mode::from_i64(crate::db::setting_i64(conn, KEY_CLAUDE, DEFAULT as i64))
}

/// Claude 진입점 값이 `claude -p` 인가(정확히 `sdk-cli` 만)
pub fn claude_print(entry: Option<&str>) -> bool {
    entry == Some(CLAUDE_PRINT)
}

/// `session_meta` 의 payload 가 비대화형 실행(`codex exec`)인가
pub fn codex_exec(meta: &Value) -> bool {
    meta.get("source").and_then(Value::as_str) == Some("exec") || meta.get("originator").and_then(Value::as_str) == Some("codex_exec")
}

/// 스레드를 처음 볼 때의 판정
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 세션으로 만든다(대화형이거나 확신이 없다)
    Session,
    /// 1회성 실행 — 설정을 따른다
    OneShot,
    /// 아직 첫 요청 글이 없다 — 다음 읽기에 다시
    Wait,
}

/// - `exists`: 세션 행이 이미 있다 · `partial`: 기록 앞부분을 읽지 않았다(백필 기간 밖에서 늘어난 파일)
/// - `batch`: 비대화형 실행인가(Codex 첫 줄 · Claude 첫 진입점 — None = 아직 모름)
/// - `first_keeps`: 첫 요청이 세션으로 둘 까닭이 있나(앱에서 보낸 말 · 명령) — None = 아직 요청 글 없음
pub fn verdict(exists: bool, partial: bool, batch: Option<bool>, first_keeps: Option<bool>) -> Verdict {
    if exists || partial || batch == Some(false) || first_keeps == Some(true) {
        return Verdict::Session;
    }
    match (batch, first_keeps) {
        (Some(true), Some(false)) => Verdict::OneShot,
        (_, None) => Verdict::Wait,
        // 첫 줄·진입점을 모르는데 요청은 왔다 — 확신이 없으니 세션
        _ => Verdict::Session,
    }
}

/// 세션으로 만들지 않은 1회성 실행이 끝났다(설정 `Notify` — `lib.rs` 가 OS 알림으로)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// "Codex" · "Claude Code"
    pub agent: &'static str,
    /// 작업 폴더 이름(마지막 칸만 — 경로 전체는 싣지 않는다)
    pub folder: String,
    /// done · interrupted · stopped
    pub status: String,
    pub needs_input: bool,
    /// 결과 첫 줄(알림 본문)
    pub text: String,
    pub duration_ms: i64,
}

/// 알림을 띄우나 — 알림 켬 ∧ 설정한 최소 시간 이상(일반 요청 알림과 같은 두 설정)
pub fn should_alert(notify_on: bool, min_sec: i64, d: &Done) -> bool {
    notify_on && d.duration_ms >= min_sec.max(0).saturating_mul(1000)
}

/// 알림 본문을 끈 설정일 때(그리고 결과 글이 없을 때)의 본문 — 세션 목록에서 찾지 않게
pub const HIDDEN_BODY: &str = "1회성 요청이라 세션 목록에는 만들지 않았습니다";

/// (제목, 본문). 앱을 보고 있어도 띄운다 — 목록에 카드가 생기지 않으니 다른 곳에서는 알 수 없다
pub fn alert_text(d: &Done, body_on: bool) -> (String, String) {
    let (icon, label) = match (d.status.as_str(), d.needs_input) {
        (_, true) => ("❓", "답이 필요해요"),
        ("interrupted", _) => ("⏹", "중단됨"),
        ("stopped", _) => ("⏹", "멈춤"),
        _ => ("✅", "완료"),
    };
    let who = if d.folder.trim().is_empty() { format!("{} 1회성 요청", d.agent) } else { format!("{} 1회성 요청 · {}", d.agent, d.folder.trim()) };
    let body = if body_on && !d.text.trim().is_empty() { d.text.clone() } else { HIDDEN_BODY.to_string() };
    (format!("{icon} {who} · {label}"), body)
}

/// 작업 폴더 경로 → 마지막 칸(`/`·`\\` 둘 다)
pub fn folder_name(cwd: Option<&str>) -> String {
    let c = cwd.unwrap_or("").trim().trim_end_matches(['/', '\\']);
    let name = c.rsplit(['/', '\\']).next().unwrap_or("");
    crate::text::clip(name, 40)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 실측 꼴: `codex exec` = source exec · originator codex_exec, 대화형 = cli·vscode·subagent(따로 건너뜀)
    #[test]
    fn exec_is_told_by_source_or_originator() {
        assert!(codex_exec(&json!({"originator": "codex_exec", "source": "exec", "thread_source": "user"})));
        assert!(codex_exec(&json!({"source": "exec"})), "originator 가 바뀌어도 source 로");
        assert!(codex_exec(&json!({"originator": "codex_exec"})), "source 가 없는 판");
        for meta in [
            json!({"originator": "codex-tui", "source": "cli"}),
            json!({"originator": "codex-tui", "source": "vscode"}),
            json!({"originator": "Codex Desktop", "source": "vscode"}),
            json!({"originator": "codex_vscode", "source": "vscode"}),
            json!({"originator": "codex-tui", "source": {"subagent": {"thread_spawn": {"parent_thread_id": "p"}}}}),
            json!({"originator": "codex_mcp", "source": "mcp"}),
            json!({"source": "EXEC"}),
            json!({}),
        ] {
            assert!(!codex_exec(&meta), "{meta}");
        }
    }

    /// 확신이 없으면 세션 — 대화형 세션을 숨기지 않는다
    #[test]
    fn verdict_is_conservative() {
        use Verdict::*;
        assert_eq!(verdict(false, false, Some(true), Some(false)), OneShot, "밖에서 돈 codex exec 의 첫 요청");
        assert_eq!(verdict(false, false, Some(true), None), Wait, "요청 글이 아직 없다");
        assert_eq!(verdict(false, false, None, None), Wait);
        assert_eq!(verdict(true, false, Some(true), Some(false)), Session, "이미 세션 행이 있다(설정 전에 만든 것)");
        assert_eq!(verdict(false, true, Some(true), Some(false)), Session, "앞부분을 읽지 않았다(이어 간 대화일 수 있다)");
        assert_eq!(verdict(false, false, Some(true), Some(true)), Session, "앱의 새 작업 창·폰에서 시작한 실행 · 명령으로 시작한 세션(/clear 뒤)");
        assert_eq!(verdict(false, false, Some(false), Some(false)), Session, "대화형");
        assert_eq!(verdict(false, false, Some(false), None), Session, "대화형은 요청을 기다리지 않는다(이전과 같게)");
        assert_eq!(verdict(false, false, None, Some(false)), Session, "첫 줄을 못 읽음");
    }

    #[test]
    fn setting_values() {
        assert_eq!(setting_ok(KEY_CODEX, 0), Some(true));
        assert_eq!(setting_ok(KEY_CODEX, 1), Some(true));
        assert_eq!(setting_ok(KEY_CODEX, 2), Some(true));
        assert_eq!(setting_ok(KEY_CODEX, 3), Some(false));
        assert_eq!(setting_ok(KEY_CODEX, -1), Some(false));
        assert_eq!(setting_ok(KEY_CLAUDE, 1), Some(true));
        assert_eq!(setting_ok(KEY_CLAUDE, 3), Some(false));
        assert_eq!(setting_ok("oneshot_other", 1), None, "모르는 키");
        assert_eq!((Mode::from_i64(0), Mode::from_i64(1), Mode::from_i64(2), Mode::from_i64(9)), (Mode::Session, Mode::Notify, Mode::Ignore, DEFAULT));
        assert_eq!(DEFAULT, Mode::Notify);
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        assert_eq!(codex_mode(&conn), Mode::Notify, "저장값이 없으면 알림만");
        crate::db::set_meta(&conn, &format!("setting.{KEY_CODEX}"), "0").unwrap();
        assert_eq!(codex_mode(&conn), Mode::Session);
        crate::db::set_meta(&conn, &format!("setting.{KEY_CODEX}"), "2").unwrap();
        assert_eq!(codex_mode(&conn), Mode::Ignore);
        assert_eq!(claude_mode(&conn), Mode::Notify, "소스마다 따로 — Claude 는 저장값 없음 = 알림만");
        crate::db::set_meta(&conn, &format!("setting.{KEY_CLAUDE}"), "0").unwrap();
        assert_eq!((claude_mode(&conn), codex_mode(&conn)), (Mode::Session, Mode::Ignore));
    }

    /// 실측 값: `claude -p` = sdk-cli(다른 세션 안에서 띄워도) · 대화형·`--bg` = cli · SDK 앱·IDE 등은 1회성으로 보지 않는다
    #[test]
    fn only_sdk_cli_is_a_claude_print_run() {
        assert!(claude_print(Some("sdk-cli")));
        for e in [None, Some("cli"), Some("sdk-ts"), Some("sdk-py"), Some("claude-vscode"), Some("claude-desktop"), Some("local-agent"), Some(""), Some("SDK-CLI"), Some(" sdk-cli")] {
            assert!(!claude_print(e), "{e:?}");
        }
    }

    #[test]
    fn alert_follows_notify_settings() {
        let d = Done { agent: "Codex", folder: "proj".into(), status: "done".into(), needs_input: false, text: "테스트 12개 통과".into(), duration_ms: 40_000 };
        assert!(should_alert(true, 0, &d) && should_alert(true, 30, &d));
        assert!(!should_alert(true, 60, &d), "최소 시간보다 짧다");
        assert!(!should_alert(false, 0, &d), "알림을 껐다");
        assert_eq!(alert_text(&d, true), ("✅ Codex 1회성 요청 · proj · 완료".to_string(), "테스트 12개 통과".to_string()));
        assert_eq!(alert_text(&d, false).1, HIDDEN_BODY, "본문 끔 — 결과 글을 싣지 않는다");
        let stop = Done { status: "interrupted".into(), folder: String::new(), text: String::new(), ..d.clone() };
        assert_eq!(alert_text(&stop, true), ("⏹ Codex 1회성 요청 · 중단됨".to_string(), HIDDEN_BODY.to_string()));
        let ask = Done { needs_input: true, ..d };
        assert!(alert_text(&ask, true).0.starts_with("❓ "));
    }

    #[test]
    fn folder_is_the_last_part_only() {
        assert_eq!(folder_name(Some("/w/team/proj/")), "proj");
        assert_eq!(folder_name(Some("C:\\work\\proj")), "proj");
        assert_eq!(folder_name(Some("proj")), "proj");
        assert_eq!(folder_name(None), "");
        assert_eq!(folder_name(Some("/")), "");
    }
}
