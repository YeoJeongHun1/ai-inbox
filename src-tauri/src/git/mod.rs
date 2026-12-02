//! 작업 폴더 git 패널(데스크톱 전용) — 상태·diff 읽기 · 고른 파일만 로컬 커밋 · 워크트리 만들기.
//!
//! **범위**: 로컬 커밋까지. 푸시·풀·원격 쓰기·메시지 자동 생성(모델 호출)은 없다. 워크트리는 만들기만 하고, 정리는 문구로 제안만 한다.
//!
//! **실행**(`run.rs`)
//! - 외부 `git` 을 `std::process::Command` 에 인자 배열로만 넘긴다(셸을 거치지 않는다). 경로 목록은 표준입력
//!   (`--pathspec-from-file=- --pathspec-file-nul`)으로 넘겨 명령 줄 길이 한도(Windows 3만여 자)에 걸리지 않고, `--literal-pathspecs`
//!   로 글롭을 풀지 않는다 — 고른 이름 그대로만 stage 된다.
//! - 모든 호출에 `core.fsmonitor=false`(설정에 적힌 감시 프로그램을 띄우지 않음) · `--no-pager` · 색 끔. 읽기 호출은
//!   `GIT_OPTIONAL_LOCKS=0`(상태를 읽으며 index 를 다시 쓰지 않는다 — 에이전트의 git 과 잠금 다툼을 줄인다). `GIT_DIR` 같은
//!   저장소를 바꾸는 환경변수는 지운다. diff 는 `--no-ext-diff --no-textconv`(설정된 외부 프로그램을 돌리지 않는다).
//! - 시간 제한: 읽기 5초(넘으면 끊고 화면이 "취소·다시"), stage 30초, 커밋 180초(훅), 워크트리 120초. unix 는 프로세스 묶음째 끊는다
//!   (훅의 자식까지). 출력은 상한까지만 모은다 — 상태 8MB·파일 5,000개, diff 2MB.
//! - `--no-renames`: 이름 바꾸기를 지우기+추가 두 줄로 본다. 파일 단위로 고르는 커밋과 맞고(새 이름만 고르면 반쪽만 커밋되는 일이 없다),
//!   큰 저장소에서 이름 바꾸기 짝 찾기 비용(파일 수 제곱)을 피한다. 추적 안 된 것은 `--untracked-files=normal`(폴더는 한 줄로).
//!
//! **경로 가두기**: 세션 작업 폴더를 정규화(링크를 푼 실제 위치)해 홈 안일 때만 git 을 부른다. 저장소 뿌리(`--show-toplevel`)도
//! 정규화해 홈 안이어야 한다(홈이 더 큰 저장소 안에 있으면 그 저장소를 건드리지 않는다). 밖이면 조용히 빈 상태다.
//! 화면이 보내는 파일 경로는 저장소 뿌리 기준 상대 경로여야 하고(`..`·절대 경로 거절), 커밋 때는 상태를 다시 읽어 **그 목록에 있는
//! 경로만** 받는다. 워크트리는 주 작업 트리 옆 `<이름>.worktrees/` 한 곳에만, 폴더 이름 한 칸으로 만든다.
//!
//! **실행 중 커밋 막기**: 이 세션(또는 같은 저장소에서 일하는 다른 세션)에 진행 중·백그라운드·허용 대기 요청이 있거나(최근 12시간
//! 안의 활동 — 끝 표시를 놓쳐 멈춰 버린 옛 요청이 영영 막지 않게), 등록부가 일하는 중(`busy`)이면 화면이 단추를 막고, 커밋 명령도
//! 실행 직전에 다시 확인해 막는다.
//!
//! **가림**(`text::redact`): diff 와 훅 출력은 화면에만 그리지만 **가린다**. (1) 요청별 변경 보기(`turn_edits`)와 같은 규칙이다 —
//! 화면 공유·녹화·캡처에 실제 값이 남지 않는다. (2) 가린 사실(`redacted`)을 "시크릿처럼 보이는 값이 있다 — 커밋 전에 확인" 경고로
//! 쓴다. 커밋되는 내용은 바뀌지 않는다(가림은 표시에만). 원문은 편집기에서 본다.
//! **폰·기록으로 나가지 않는다**: 이 명령들은 데스크톱 화면(invoke)에만 등록하고 폰 RPC(`relay/`)에는 잇지 않는다(시험이 확인).
//! diff·훅 출력·메시지는 DB·로그 파일에 쓰지 않는다.

pub mod commit;
pub mod run;
pub mod status;
pub mod worktree;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use status::{Found, GitFile, Load};

type R<T> = Result<T, String>;

/// 활동이 이보다 오래된 "진행 중" 요청은 실행 중으로 치지 않는다(끝 표시를 놓친 옛 요청)
pub const BUSY_WINDOW_MS: i64 = 12 * 3_600_000;

#[derive(Serialize, Debug, Default)]
pub struct GitView {
    /// ok · none(저장소 아님) · outside(홈 밖 — 조용히 빈 상태) · missing(폴더 없음) · nogit(git 없음) · timeout · canceled · error
    pub state: &'static str,
    pub message: Option<String>,
    pub root: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    /// 첫 커밋 전
    pub initial: bool,
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
    pub files: Vec<GitFile>,
    pub truncated: bool,
    /// 실행 중이라 커밋을 막는 까닭
    pub busy: Option<String>,
    /// 저장소 상태(병합 중·충돌·분리된 HEAD)로 커밋을 막는 까닭
    pub blocked: Option<String>,
    pub elapsed_ms: u64,
}

fn view_of(state: &'static str) -> GitView {
    GitView { state, ..Default::default() }
}

/// 세션의 작업 폴더 — 마지막 요청의 cwd, 없으면 세션 프로젝트 폴더
pub fn session_cwd(conn: &Connection, session_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT COALESCE((SELECT cwd FROM turn WHERE session_id = ?1 AND cwd IS NOT NULL AND cwd <> '' ORDER BY seq DESC LIMIT 1), project_dir)
           FROM session WHERE id = ?1",
        params![session_id],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
}

/// 커밋을 막는 까닭 — 이 세션이나 같은 저장소의 다른 세션이 일하는 중이면
pub fn busy_reason(conn: &Connection, session_id: &str, root: &Path, now_ms: i64) -> Option<String> {
    let since = crate::time::iso_from_ms(now_ms - BUSY_WINDOW_MS);
    let mine: Option<(i64, i64, Option<String>)> = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM turn WHERE session_id = ?1 AND status IN ('running','background')
                       AND COALESCE(last_activity_at, prompt_at) >= ?2),
                    (SELECT COUNT(*) FROM turn WHERE session_id = ?1 AND status = 'waiting'
                       AND COALESCE(last_activity_at, prompt_at) >= ?2),
                    live_status
               FROM session WHERE id = ?1",
            params![session_id, since],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    if let Some((run, wait, live)) = mine {
        if run > 0 || live.as_deref() == Some("busy") {
            return Some("이 세션의 에이전트가 일하는 중입니다 — 끝난 뒤 커밋하세요(작업 중인 파일이 반쯤 들어갈 수 있습니다)".into());
        }
        if wait > 0 {
            return Some("이 세션이 허용 확인을 기다리는 중입니다 — 답하고 끝난 뒤 커밋하세요".into());
        }
    }
    let mut st = conn
        .prepare(
            "SELECT COALESCE(s.title, s.live_name, s.agent_name, ''),
                    COALESCE((SELECT cwd FROM turn t WHERE t.session_id = s.id AND t.cwd IS NOT NULL AND t.cwd <> '' ORDER BY seq DESC LIMIT 1), s.project_dir)
               FROM session s
              WHERE s.id <> ?1
                AND (s.live_status = 'busy'
                     OR EXISTS (SELECT 1 FROM turn t WHERE t.session_id = s.id AND t.status IN ('running','background','waiting')
                                AND COALESCE(t.last_activity_at, t.prompt_at) >= ?2))
              LIMIT 200",
        )
        .ok()?;
    let rows = st
        .query_map(params![session_id, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
        .ok()?;
    for (name, cwd) in rows.flatten() {
        let Some(cwd) = cwd else { continue };
        let Ok(real) = std::fs::canonicalize(&cwd) else { continue };
        if real.starts_with(root) {
            let who = if name.trim().is_empty() { String::new() } else { format!("「{}」", crate::text::clip(name.trim(), 40)) };
            return Some(format!("같은 저장소에서 다른 세션{who}이 일하는 중입니다 — 끝난 뒤 커밋하세요"));
        }
    }
    None
}

/// 세션 → 저장소. Err 는 화면에 그대로 보일 빈 상태
pub fn open_repo(cwd: Option<&str>, home: &Path) -> Result<(run::Git, PathBuf), Box<GitView>> {
    let Some(cwd) = cwd else { return Err(Box::new(view_of("none"))) };
    let real = match run::confine(cwd, home) {
        Ok(p) => p,
        Err(run::Skip::NoCwd) => return Err(Box::new(view_of("none"))),
        Err(run::Skip::Missing) => return Err(Box::new(view_of("missing"))),
        Err(run::Skip::Outside) => return Err(Box::new(view_of("outside"))),
    };
    let Some(exe) = run::find_git() else { return Err(Box::new(view_of("nogit"))) };
    match status::discover(&exe, &real, home) {
        Found::Repo { git, git_dir } => Ok((git, git_dir)),
        Found::None => Err(Box::new(view_of("none"))),
        Found::Outside => Err(Box::new(view_of("outside"))),
        Found::TimedOut => Err(Box::new(view_of("timeout"))),
        Found::Err(e) => Err(Box::new(GitView { state: "error", message: Some(e), ..Default::default() })),
    }
}

/// 상태 화면 하나를 만든다(바쁨 판정은 부르는 쪽이 `busy` 에 채운다)
pub fn build_view(git: &run::Git, git_dir: &Path, limit: std::time::Duration, cancel: Option<u64>) -> GitView {
    let t0 = std::time::Instant::now();
    let mut v = match status::status(git, limit, cancel) {
        Load::Ok(p) => {
            let blocked = status::repo_block(git_dir, &p);
            GitView {
                state: "ok",
                branch: p.branch.head.clone(),
                detached: p.branch.head.is_none(),
                initial: p.branch.oid.is_none(),
                oid: p.branch.oid.as_ref().map(|o| o.chars().take(10).collect()),
                upstream: p.branch.upstream.clone(),
                ahead: p.branch.ahead,
                behind: p.branch.behind,
                truncated: p.truncated,
                files: p.files,
                blocked,
                ..Default::default()
            }
        }
        Load::TimedOut => view_of("timeout"),
        Load::Canceled => view_of("canceled"),
        Load::Err(e) => GitView { state: "error", message: Some(e), ..Default::default() },
    };
    v.root = Some(git.root.to_string_lossy().into_owned());
    v.elapsed_ms = t0.elapsed().as_millis() as u64;
    v
}

fn home() -> R<PathBuf> {
    dirs::home_dir().ok_or_else(|| "홈 폴더를 찾지 못했습니다".to_string())
}

fn lock(db: &Mutex<Connection>) -> R<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|e| e.to_string())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 상태 화면(바쁨 판정 포함) — DB 는 잠깐씩만 잡는다(git 을 도는 동안 잡지 않는다)
pub fn status_checked(db: &Mutex<Connection>, session_id: &str, home: &Path, limit: std::time::Duration, cancel: Option<u64>) -> R<GitView> {
    let cwd = session_cwd(&*lock(db)?, session_id);
    let (git, git_dir) = match open_repo(cwd.as_deref(), home) {
        Ok(x) => x,
        Err(v) => return Ok(*v),
    };
    let mut v = build_view(&git, &git_dir, limit, cancel);
    if v.state == "ok" {
        v.busy = busy_reason(&*lock(db)?, session_id, &git.root, now_ms());
    }
    Ok(v)
}

/// 커밋 — 실행 중이면 git 을 부르기 전에 막는다(화면이 막았더라도 그 사이 일을 시작했을 수 있어 여기서 다시 본다)
pub fn commit_checked(db: &Mutex<Connection>, session_id: &str, home: &Path, paths: &[String], message: &str, limit: std::time::Duration) -> R<commit::CommitOutcome> {
    let cwd = session_cwd(&*lock(db)?, session_id);
    let (git, git_dir) = match open_repo(cwd.as_deref(), home) {
        Ok(x) => x,
        Err(v) => return Ok(commit::CommitOutcome::blocked(v.message.unwrap_or_else(|| "이 세션의 작업 폴더가 git 저장소가 아닙니다".into()))),
    };
    if let Some(why) = busy_reason(&*lock(db)?, session_id, &git.root, now_ms()) {
        return Ok(commit::CommitOutcome::blocked(why));
    }
    Ok(commit::commit(&git, &git_dir, paths, message, limit))
}

/// 앱 DB 를 쥐고 막힘 없이(블로킹 스레드에서) 돈다
async fn with_db<T: Send + 'static>(app: tauri::AppHandle, f: impl FnOnce(&Mutex<Connection>, &Path) -> R<T> + Send + 'static) -> R<T> {
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let state = app.state::<crate::AppState>();
        f(&state.conn, &home)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 선택한 세션 작업 폴더의 git 상태(읽기 전용) — 5초 안에 못 끝내면 `timeout`
#[tauri::command]
pub async fn git_status(app: tauri::AppHandle, session_id: String) -> R<GitView> {
    let token = run::cancel_token();
    with_db(app, move |db, home| status_checked(db, &session_id, home, run::LIMIT_READ, Some(token))).await
}

/// 진행 중인 읽기(상태·diff)를 끊는다
#[tauri::command]
pub fn git_cancel() {
    run::cancel_all();
}

/// 파일 하나의 diff — 지금 상태 목록에 있는 경로만
#[tauri::command]
pub async fn git_file_diff(app: tauri::AppHandle, session_id: String, path: String) -> R<status::GitDiff> {
    let token = run::cancel_token();
    with_db(app, move |db, home| diff_checked(db, &session_id, home, &path, Some(token))).await
}

pub fn diff_checked(db: &Mutex<Connection>, session_id: &str, home: &Path, path: &str, cancel: Option<u64>) -> R<status::GitDiff> {
    if !status::safe_rel(path) {
        return Err("저장소 밖 경로입니다".into());
    }
    let cwd = session_cwd(&*lock(db)?, session_id);
    let (git, _) = open_repo(cwd.as_deref(), home).map_err(|v| v.message.unwrap_or_else(|| "저장소를 열지 못했습니다".into()))?;
    let p = match status::status(&git, run::LIMIT_READ, cancel) {
        Load::Ok(p) => p,
        Load::TimedOut => return Ok(status::GitDiff { path: path.into(), state: "timeout", ..Default::default() }),
        Load::Canceled => return Ok(status::GitDiff { path: path.into(), state: "canceled", ..Default::default() }),
        Load::Err(e) => return Err(e),
    };
    let Some(f) = p.files.iter().find(|f| f.path == path) else {
        return Err("바뀐 파일 목록에 없습니다 — 새로 고침".into());
    };
    Ok(status::file_diff(&git, f, p.branch.oid.is_some(), cancel))
}

/// 고른 파일만 로컬 커밋 — 실행 중이면 막는다. 훅 실패는 출력·되돌리기 손잡이와 함께 돌려준다
#[tauri::command]
pub async fn git_commit(app: tauri::AppHandle, session_id: String, paths: Vec<String>, message: String) -> R<commit::CommitOutcome> {
    with_db(app, move |db, home| commit_checked(db, &session_id, home, &paths, &message, run::LIMIT_COMMIT)).await
}

/// 실패한 커밋이 stage 한 것을 되돌린다(사용자가 고를 때만)
#[tauri::command]
pub async fn git_unstage(app: tauri::AppHandle, session_id: String, undo: u64) -> R<commit::UndoOutcome> {
    with_db(app, move |db, home| {
        let cwd = session_cwd(&*lock(db)?, &session_id);
        let (git, _) = open_repo(cwd.as_deref(), home).map_err(|_| "저장소를 열지 못했습니다".to_string())?;
        Ok(commit::undo(&git, undo))
    })
    .await
}

/// 워크트리 목록과 정리 제안
#[tauri::command]
pub async fn git_worktrees(app: tauri::AppHandle, session_id: String) -> R<worktree::WorktreeView> {
    with_db(app, move |db, home| {
        let cwd = session_cwd(&*lock(db)?, &session_id);
        Ok(match open_repo(cwd.as_deref(), home) {
            Ok((git, _)) => {
                let mut v = worktree::list(&git, &git.root, chrono::Utc::now().timestamp());
                v.from = match status::status(&git, run::LIMIT_READ, None) {
                    Load::Ok(p) => p.branch.head,
                    _ => None,
                };
                v
            }
            Err(v) => worktree::WorktreeView { state: if v.state == "timeout" { "timeout" } else { "none" }, message: v.message, ..Default::default() },
        })
    })
    .await
}

/// 새 워크트리 만들기(지금 HEAD 에서 새 브랜치) — 지우기는 없다
#[tauri::command]
pub async fn git_worktree_add(app: tauri::AppHandle, session_id: String, branch: String, folder: String) -> R<worktree::WorktreeAdded> {
    with_db(app, move |db, home| {
        let cwd = session_cwd(&*lock(db)?, &session_id);
        Ok(match open_repo(cwd.as_deref(), home) {
            Ok((git, _)) => worktree::add(&git, home, &branch, &folder),
            Err(_) => worktree::WorktreeAdded { state: "blocked", reason: Some("이 세션의 작업 폴더가 git 저장소가 아닙니다".into()), ..Default::default() },
        })
    })
    .await
}
