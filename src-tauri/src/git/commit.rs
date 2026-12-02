//! 로컬 커밋 — 고른 파일만 stage 하고(`git add`) 그 파일만 커밋한다(`git commit --only`).
//!
//! - 훅을 건너뛰는 옵션(`--no-verify` · `-n`)은 쓰지 않는다 — 훅이 실패하면 명령·종료 코드·출력을 그대로 돌려준다.
//! - 실패하면 stage 를 **되돌리지 않는다**. 고르기 전 index 상태를 기억해 두고, 화면이 물어 사용자가 고르면 `undo` 로 되돌린다.
//! - 이미 다른 파일이 stage 돼 있어도 `--only` 라 그 파일은 이번 커밋에 들어가지 않고 stage 된 채 남는다.
//! - 메시지 자동 생성 · 푸시 · 풀 · 원격 쓰기는 없다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use serde::Serialize;

use super::run::{self, End, Git, Opts};
use super::status::{self, Parsed};

/// 한 번에 고를 수 있는 파일 수 상한
pub const PICK_MAX: usize = 2_000;
/// 커밋 메시지 상한(글자)
pub const MESSAGE_MAX: usize = 20_000;
/// index 읽기 상한(파일 수십만 개 저장소까지)
pub const INDEX_BYTES_MAX: usize = 96 << 20;

#[derive(Serialize, Debug, Default, Clone)]
pub struct CommitOutcome {
    /// done · blocked(막음 — reason) · failed(git 이 실패 — 출력 보존) · timeout
    pub state: &'static str,
    pub reason: Option<String>,
    /// 새 커밋(짧은 ID)
    pub oid: Option<String>,
    pub branch: Option<String>,
    /// 실패한(또는 마지막으로 돈) 명령 — 사람이 다시 칠 수 있는 꼴
    pub command: Option<String>,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// 이번에 stage 한 경로(고른 것)
    pub staged: Vec<String>,
    /// 되돌리기 손잡이 — 실패했을 때만(성공하면 되돌릴 stage 가 없다)
    pub undo: Option<u64>,
}

impl CommitOutcome {
    pub fn blocked(reason: impl Into<String>) -> Self {
        CommitOutcome { state: "blocked", reason: Some(reason.into()), ..Default::default() }
    }
}

/// index 한 줄(`ls-files -s`) — 모드 · 개체 · 단계 · 경로
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub mode: String,
    pub oid: String,
    pub stage: String,
    pub path: String,
}

pub fn parse_ls_stage(bytes: &[u8]) -> Vec<Entry> {
    bytes
        .split(|&b| b == 0)
        .filter(|f| !f.is_empty())
        .filter_map(|f| {
            let s = String::from_utf8_lossy(f);
            let (meta, path) = s.split_once('\t')?;
            let mut it = meta.split(' ');
            Some(Entry { mode: it.next()?.into(), oid: it.next()?.into(), stage: it.next()?.into(), path: path.into() })
        })
        .collect()
}

/// 고른 경로의 index 항목 — `ls-files` 는 경로를 표준입력으로 받지 않아 index 전체를 읽고 여기서 거른다
/// (명령 줄 길이 한도를 피한다). 폴더(`/` 로 끝남)는 그 아래 전부
fn index_entries(git: &Git, paths: &[String]) -> Result<Vec<Entry>, String> {
    let o = Opts { out_cap: INDEX_BYTES_MAX, kill_on_cap: true, read_only: false, ..Opts::read() };
    let out = git.run(&["ls-files", "-s", "-z"], &o)?;
    if out.end == End::Capped {
        return Err("index 가 너무 커서 읽지 못했습니다".into());
    }
    if !out.ok() {
        return Err(status::first_line(&out.stderr_text()));
    }
    Ok(pick_entries(parse_ls_stage(&out.stdout), paths))
}

pub fn pick_entries(all: Vec<Entry>, paths: &[String]) -> Vec<Entry> {
    let exact: BTreeSet<&str> = paths.iter().filter(|p| !p.ends_with('/')).map(String::as_str).collect();
    let dirs: Vec<&str> = paths.iter().filter(|p| p.ends_with('/')).map(String::as_str).collect();
    all.into_iter().filter(|e| exact.contains(e.path.as_str()) || dirs.iter().any(|d| e.path.starts_with(d))).collect()
}

/// 실패 뒤 되돌릴 수 있게 남겨 둔 것
#[derive(Debug, Clone)]
struct Undo {
    id: u64,
    root: std::path::PathBuf,
    paths: Vec<String>,
    /// stage 하기 전
    pre: Vec<Entry>,
    /// stage 한 뒤 — 되돌릴 때 지금 index 가 이것과 같아야 한다(그 사이 누가 바꿨으면 손대지 않는다)
    post: Vec<Entry>,
}

static UNDO: Mutex<Vec<Undo>> = Mutex::new(Vec::new());
static UNDO_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn keep_undo(root: &std::path::Path, paths: Vec<String>, pre: Vec<Entry>, post: Vec<Entry>) -> u64 {
    let id = UNDO_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut v = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|u| u.root != root);
    v.push(Undo { id, root: root.to_path_buf(), paths, pre, post });
    if v.len() > 16 {
        v.remove(0);
    }
    id
}

/// 고른 경로를 지금 상태와 맞춰 본다 — 목록에 없는 경로·고를 수 없는 것·중복은 거절
pub fn check_pick(parsed: &Parsed, picks: &[String]) -> Result<Vec<String>, String> {
    if picks.is_empty() {
        return Err("커밋할 파일을 고르세요".into());
    }
    if picks.len() > PICK_MAX {
        return Err(format!("한 번에 {PICK_MAX}개까지 고를 수 있습니다"));
    }
    let listed: BTreeMap<&str, &status::GitFile> = parsed.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for p in picks {
        if !status::safe_rel(p) {
            return Err(format!("저장소 밖 경로는 고를 수 없습니다: {p}"));
        }
        let Some(f) = listed.get(p.as_str()) else {
            return Err(format!("바뀐 파일 목록에 없습니다(그 사이 바뀌었을 수 있습니다 — 새로 고침): {p}"));
        };
        if !f.selectable {
            return Err(format!("이 파일은 여기서 커밋할 수 없습니다: {p}"));
        }
        if seen.insert(p.clone()) {
            out.push(p.clone());
        }
    }
    Ok(out)
}

pub fn check_message(msg: &str) -> Result<String, String> {
    let m = msg.trim_end();
    if m.trim().is_empty() {
        return Err("커밋 메시지를 쓰세요".into());
    }
    if m.chars().count() > MESSAGE_MAX {
        return Err(format!("커밋 메시지는 {MESSAGE_MAX}자까지입니다"));
    }
    if m.contains('\0') {
        return Err("메시지에 쓸 수 없는 글자가 있습니다".into());
    }
    Ok(m.to_string())
}

/// 커밋 인자(표준입력으로 경로를 넘긴다) — 훅을 건너뛰는 옵션은 넣지 않는다
pub fn commit_args(message: &str) -> Vec<&str> {
    vec!["commit", "--only", "-m", message, "--pathspec-from-file=-", "--pathspec-file-nul"]
}

pub fn add_args() -> Vec<&'static str> {
    vec!["add", "--pathspec-from-file=-", "--pathspec-file-nul"]
}

fn shown_with(args: &[&str], paths: &[String]) -> String {
    let mut s = run::shown(args);
    s.push_str(&format!("   # 경로 {}개는 표준입력으로: {}", paths.len(), paths.iter().take(20).cloned().collect::<Vec<_>>().join(" ")));
    if paths.len() > 20 {
        s.push_str(" …");
    }
    s
}

/// 상태를 다시 읽고 고른 파일만 stage → 그 파일만 커밋. 막는 까닭(실행 중 세션)은 부르는 쪽이 먼저 본다
pub fn commit(git: &Git, git_dir: &std::path::Path, picks: &[String], message: &str, limit: std::time::Duration) -> CommitOutcome {
    let message = match check_message(message) {
        Ok(m) => m,
        Err(e) => return CommitOutcome::blocked(e),
    };
    let parsed = match status::status(git, run::LIMIT_READ, None) {
        status::Load::Ok(p) => p,
        status::Load::TimedOut | status::Load::Canceled => return CommitOutcome::blocked("상태를 읽다가 시간 제한을 넘겼습니다 — 다시 해 보세요"),
        status::Load::Err(e) => return CommitOutcome::blocked(e),
    };
    if let Some(why) = status::repo_block(git_dir, &parsed) {
        return CommitOutcome::blocked(why);
    }
    let paths = match check_pick(&parsed, picks) {
        Ok(p) => p,
        Err(e) => return CommitOutcome::blocked(e),
    };
    let branch = parsed.branch.head.clone();
    let pre = match index_entries(git, &paths) {
        Ok(v) => v,
        Err(e) => return CommitOutcome::blocked(format!("index 를 읽지 못했습니다: {e}")),
    };
    let wo = |lim| Opts { input: Some(run::nul_list(&paths)), ..Opts::write(lim) };
    // 1) 고른 것만 stage
    let add = add_args();
    let out = match git.run(&add, &wo(run::LIMIT_ADD)) {
        Ok(o) => o,
        Err(e) => return CommitOutcome { state: "failed", reason: Some(e), branch, ..Default::default() },
    };
    if !out.ok() {
        return failed(git, &add, &paths, pre, out, branch, "stage(git add)가 실패했습니다");
    }
    // 2) 그 파일만 커밋 — 훅이 돈다
    let args = commit_args(&message);
    let out = match git.run(&args, &wo(limit)) {
        Ok(o) => o,
        Err(e) => return CommitOutcome { state: "failed", reason: Some(e), branch, ..Default::default() },
    };
    if !out.ok() {
        let why = if out.end == End::TimedOut { "커밋이 시간 제한을 넘겨 끊었습니다(훅이 오래 걸렸을 수 있습니다)" } else { "커밋이 실패했습니다(훅이 막았을 수 있습니다)" };
        return failed(git, &args, &paths, pre, out, branch, why);
    }
    let oid = git
        .run(&["rev-parse", "--short", "HEAD"], &Opts::read())
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_text().trim().to_string());
    CommitOutcome {
        state: "done",
        oid,
        branch,
        command: Some(shown_with(&args, &paths)),
        code: out.code,
        stdout: crate::text::redact(&out.stdout_text()),
        stderr: crate::text::redact(&out.stderr_text()),
        staged: paths,
        ..Default::default()
    }
}

fn failed(git: &Git, args: &[&str], paths: &[String], pre: Vec<Entry>, out: run::Out, branch: Option<String>, why: &str) -> CommitOutcome {
    let post = index_entries(git, paths).unwrap_or_default();
    // index 가 바뀌지 않았으면 되돌릴 것이 없다
    let undo = (post != pre).then(|| keep_undo(&git.root, paths.to_vec(), pre, post));
    let mut stderr = out.stderr_text();
    if out.err_clipped {
        stderr.push_str("\n… (출력이 길어 뒷부분을 줄였습니다)");
    }
    CommitOutcome {
        state: if out.end == End::TimedOut { "timeout" } else { "failed" },
        reason: Some(why.into()),
        branch,
        command: Some(crate::text::redact(&shown_with(args, paths))),
        code: out.code,
        stdout: crate::text::redact(&out.stdout_text()),
        stderr: crate::text::redact(&stderr),
        staged: paths.to_vec(),
        undo,
        ..Default::default()
    }
}

#[derive(Serialize, Debug, Default)]
pub struct UndoOutcome {
    /// done · stale(그 사이 바뀜 — 손대지 않음) · gone(되돌릴 것 없음) · error
    pub state: &'static str,
    pub message: Option<String>,
    pub paths: Vec<String>,
}

/// 실패한 커밋이 stage 한 것을 그 전으로 — 지금 index 가 stage 직후와 같을 때만
pub fn undo(git: &Git, id: u64) -> UndoOutcome {
    let u = {
        let mut v = UNDO.lock().unwrap_or_else(|e| e.into_inner());
        let Some(i) = v.iter().position(|u| u.id == id && u.root == git.root) else {
            return UndoOutcome { state: "gone", message: Some("되돌릴 stage 기록이 없습니다".into()), ..Default::default() };
        };
        v.remove(i)
    };
    let now = match index_entries(git, &u.paths) {
        Ok(v) => v,
        Err(e) => return UndoOutcome { state: "error", message: Some(e), paths: u.paths },
    };
    if now != u.post {
        return UndoOutcome {
            state: "stale",
            message: Some("그 사이 stage 가 바뀌어 되돌리지 않았습니다 — 터미널에서 `git status` 로 확인하세요".into()),
            paths: u.paths,
        };
    }
    let pre_paths: BTreeSet<&str> = u.pre.iter().map(|e| e.path.as_str()).collect();
    // 원래 있던 항목은 그 값으로
    let mut info = Vec::new();
    for e in &u.pre {
        info.extend_from_slice(format!("{} {} {}\t{}", e.mode, e.oid, e.stage, e.path).as_bytes());
        info.push(0);
    }
    // 원래 없던(새로 올린) 항목은 index 에서 뺀다 — 작업 폴더 파일은 그대로
    let gone: Vec<String> = u.post.iter().filter(|e| !pre_paths.contains(e.path.as_str())).map(|e| e.path.clone()).collect();
    let w = |input: Vec<u8>| Opts { input: Some(input), ..Opts::write(run::LIMIT_ADD) };
    if !info.is_empty() {
        match git.run(&["update-index", "-z", "--index-info"], &w(info)) {
            Ok(o) if o.ok() => {}
            Ok(o) => return UndoOutcome { state: "error", message: Some(status::first_line(&o.stderr_text())), paths: u.paths },
            Err(e) => return UndoOutcome { state: "error", message: Some(e), paths: u.paths },
        }
    }
    if !gone.is_empty() {
        match git.run(&["update-index", "--force-remove", "-z", "--stdin"], &w(run::nul_list(&gone))) {
            Ok(o) if o.ok() => {}
            Ok(o) => return UndoOutcome { state: "error", message: Some(status::first_line(&o.stderr_text())), paths: u.paths },
            Err(e) => return UndoOutcome { state: "error", message: Some(e), paths: u.paths },
        }
    }
    UndoOutcome { state: "done", message: None, paths: u.paths }
}

/// 시험용 — 그 저장소에 남은 되돌리기 기록 수
#[cfg(test)]
pub fn undo_count(root: &std::path::Path) -> usize {
    UNDO.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|u| u.root == root).count()
}

