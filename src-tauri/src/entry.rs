//! Claude Code 진입점 판별 — 대기 훅(`wake`)과 허용 확인 훅(`permit`)이 **같은 규칙**을 쓴다.
//!
//! Claude Code 는 시작할 때 환경변수 `CLAUDE_CODE_ENTRYPOINT` 를 정하고 훅에도 물려준다(2.1.288 실행 파일에서 확인):
//! 대화형 터미널 = `cli`, `-p`(그리고 출력이 터미널이 아닌 실행) = `sdk-cli`, TypeScript·Python SDK = `sdk-ts`·`sdk-py`,
//! `claude mcp serve` = `mcp`, GitHub Action = `claude-code-github-action`. 그 밖에 감싸는 프로그램이 정해 두는 값
//! (`claude-vscode` · `claude-desktop` · `local-agent` · `remote…` · `ssh-remote` 등)은 그 프로그램이 확인 창을 어떻게 다루는지 이 앱이 알 수 없다.
//! `--bg`·데몬의 `CLAUDE_CODE_SESSION_KIND` 는 훅 실행 때 지워진다(2.1.288 의 하위 프로세스 환경 함수가 그 목록을 지운다). 대신 Claude Code 는
//! 훅마다 `CLAUDE_CODE_SESSION_ATTENDED` 를 넣는다 — 사람이 보는 세션이면 "1", `--bg`·데몬·데몬 작업자·팀원 에이전트면 "0"(`unattended`).
//! 그 값이 없는 옛 판은 허용 훅이 `CLAUDE_PID` 와 맞는 세션 등록부의 kind 를 읽는다(`prompt_hook::suspect`).
//!
//! 확인 창을 띄울 수 없는 경로(`-p`·SDK 의 `canUseTool`·백그라운드 하위 에이전트)에서 Claude Code 는 PermissionRequest 훅의 결과를
//! **기다린 뒤에야** 거부한다 — 그래서 `permit` 은 대화형이 확실한 값(`cli`)에서만 기다리고, 나머지는 바로 빈 출력으로 끝난다.

/// 진입점의 성격
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// 사람이 보는 대화형 터미널(`cli`)
    Interactive,
    /// 확인 창이 없는 실행이 확실함(`-p`·SDK·MCP 서버·GitHub Action·벤치)
    NonInteractive,
    /// 이 앱이 모르는 값·값 없음 — 확인 창을 누가 어떻게 띄우는지 모른다
    Unknown,
}

/// `CLAUDE_CODE_ENTRYPOINT` 값 → 성격
pub fn classify(v: Option<&str>) -> Entry {
    match v {
        Some("cli") => Entry::Interactive,
        Some(s) if s.starts_with("sdk") => Entry::NonInteractive,
        Some("mcp" | "claude-code-github-action" | "bench") => Entry::NonInteractive,
        _ => Entry::Unknown,
    }
}

/// 등록부의 `kind`가 `--bg`·데몬 세션인가 — 훅 환경의 SESSION_KIND는 근거가 아니다
pub fn background_kind(v: Option<&str>) -> bool {
    matches!(v, Some("bg" | "background" | "daemon" | "daemon-worker"))
}

/// 훅 환경의 `CLAUDE_CODE_SESSION_ATTENDED` 가 "사람이 보지 않는 세션"인가 — "0" 만(없음·그 밖 값은 모름 → 등록부로 판별)
pub fn unattended(v: Option<&str>) -> bool {
    v == Some("0")
}

/// 이 프로세스(훅)의 진입점 · 사람이 보는 세션인지 환경변수
pub fn from_env() -> (Option<String>, Option<String>) {
    (std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(), std::env::var("CLAUDE_CODE_SESSION_ATTENDED").ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cli_is_surely_interactive() {
        assert_eq!(classify(Some("cli")), Entry::Interactive);
        for v in ["sdk-cli", "sdk-ts", "sdk-py", "sdk-anything", "mcp", "claude-code-github-action", "bench"] {
            assert_eq!(classify(Some(v)), Entry::NonInteractive, "{v}");
        }
        for v in ["claude-vscode", "claude-desktop", "claude-desktop-3p", "local-agent", "remote", "remote_mobile", "ssh-remote", "claude-in-teams", "", "CLI", " cli"] {
            assert_eq!(classify(Some(v)), Entry::Unknown, "{v}");
        }
        assert_eq!(classify(None), Entry::Unknown);
        assert!(background_kind(Some("bg")) && background_kind(Some("daemon")) && background_kind(Some("daemon-worker")));
        assert!(!background_kind(Some("interactive")) && !background_kind(None) && !background_kind(Some("")));
        assert!(unattended(Some("0")) && !unattended(Some("1")) && !unattended(None) && !unattended(Some("")) && !unattended(Some("false")));
    }
}
