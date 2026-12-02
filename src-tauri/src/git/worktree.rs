//! 워크트리 — 목록 · **만들기만**. 지우기·정리는 하지 않고, 오래되거나 병합된 워크트리에 "정리 제안" 문구만 단다.
//!
//! 만드는 자리는 한 곳으로 고정한다: 주 작업 트리 옆의 `<저장소 폴더 이름>.worktrees/<폴더 이름>`.
//! 사용자는 그 안의 폴더 이름 한 칸과 새 브랜치 이름만 정한다(임의 경로·`..`·절대 경로·링크로 밖으로 나가기 불가).

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::run::{self, Git, Opts};
use super::status;

/// 이만큼 커밋이 없으면 "오래됨" 제안
pub const STALE_DAYS: i64 = 30;
/// 목록 상한
pub const LIST_MAX: usize = 100;

#[derive(Serialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct WorktreeItem {
    pub path: String,
    pub head: Option<String>,
    /// `refs/heads/` 를 뗀 이름
    pub branch: Option<String>,
    pub main: bool,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
    /// 마지막 커밋 시각(초)
    pub head_time: Option<i64>,
    /// 지금 세션이 있는 워크트리
    pub current: bool,
    /// 정리 제안 문구(없으면 None) — 지우는 단추는 없다
    pub suggest: Option<String>,
}

#[derive(Serialize, Debug, Default)]
pub struct WorktreeView {
    /// ok · none · timeout · error
    pub state: &'static str,
    pub message: Option<String>,
    pub items: Vec<WorktreeItem>,
    /// 새 워크트리가 들어갈 폴더(주 작업 트리 옆)
    pub base: Option<String>,
    /// 새 브랜치가 갈라질 곳(지금 브랜치)
    pub from: Option<String>,
}

/// `git worktree list --porcelain -z` → 항목들(첫 항목이 주 작업 트리)
pub fn parse_list(bytes: &[u8]) -> Vec<WorktreeItem> {
    let mut out: Vec<WorktreeItem> = Vec::new();
    let mut cur: Option<WorktreeItem> = None;
    for f in bytes.split(|&b| b == 0) {
        if f.is_empty() {
            if let Some(w) = cur.take() {
                out.push(w);
            }
            continue;
        }
        let s = String::from_utf8_lossy(f);
        let (k, v) = s.split_once(' ').unwrap_or((&s, ""));
        if k == "worktree" {
            if let Some(w) = cur.take() {
                out.push(w);
            }
            cur = Some(WorktreeItem { path: v.to_string(), ..Default::default() });
            continue;
        }
        let Some(w) = cur.as_mut() else { continue };
        match k {
            "HEAD" => w.head = Some(v.to_string()),
            "branch" => w.branch = Some(v.trim_start_matches("refs/heads/").to_string()),
            "detached" => w.detached = true,
            "locked" => w.locked = true,
            "prunable" => w.prunable = true,
            _ => {}
        }
    }
    if let Some(w) = cur.take() {
        out.push(w);
    }
    if let Some(m) = out.first_mut() {
        m.main = true;
    }
    out
}

/// 정리 제안 문구 — 주 작업 트리·잠긴 것·지금 세션이 있는 것에는 달지 않는다
pub fn suggestion(w: &WorktreeItem, merged: bool, main_branch: Option<&str>, main_head: Option<&str>, now: i64) -> Option<String> {
    if w.main || w.locked || w.current {
        return None;
    }
    if w.prunable {
        return Some("폴더가 없어졌습니다 — 터미널에서 `git worktree prune` 으로 기록을 정리할 수 있습니다".into());
    }
    let remove = format!("`git worktree remove {}`", w.path);
    if merged && w.head.as_deref() != main_head {
        let to = main_branch.unwrap_or("주 브랜치");
        return Some(format!("이 브랜치의 커밋은 모두 {to} 에 들어 있습니다 — 다 썼으면 터미널에서 {remove} 로 정리할 수 있습니다"));
    }
    if let Some(t) = w.head_time {
        let days = (now - t) / 86_400;
        if days >= STALE_DAYS {
            return Some(format!("마지막 커밋이 {days}일 전입니다 — 쓰지 않으면 터미널에서 {remove} 로 정리를 고려하세요"));
        }
    }
    None
}

fn base_of(main: &Path) -> Option<PathBuf> {
    let name = main.file_name()?.to_string_lossy().into_owned();
    Some(main.parent()?.join(format!("{name}.worktrees")))
}

/// 목록 + 정리 제안
pub fn list(git: &Git, current_root: &Path, now: i64) -> WorktreeView {
    let out = match git.run(&["worktree", "list", "--porcelain", "-z"], &Opts::read()) {
        Ok(o) => o,
        Err(e) => return WorktreeView { state: "error", message: Some(e), ..Default::default() },
    };
    if out.end != run::End::Exited {
        return WorktreeView { state: "timeout", ..Default::default() };
    }
    if !out.ok() {
        return WorktreeView { state: "error", message: Some(status::first_line(&out.stderr_text())), ..Default::default() };
    }
    let mut items = parse_list(&out.stdout);
    items.truncate(LIST_MAX);
    for w in &mut items {
        w.current = std::fs::canonicalize(&w.path).map(|p| p == current_root).unwrap_or(false);
    }
    let main_head = items.first().and_then(|m| m.head.clone());
    let main_branch = items.first().and_then(|m| m.branch.clone());
    // 커밋 시각 — 한 번에
    let heads: Vec<String> = items.iter().filter_map(|w| w.head.clone()).collect();
    let mut times = std::collections::HashMap::new();
    if !heads.is_empty() {
        let o = Opts { input: Some(heads.join("\n").into_bytes()), ..Opts::read() };
        if let Ok(t) = git.run(&["log", "--no-walk=unsorted", "--stdin", "--format=%H %ct"], &o) {
            for l in t.stdout_text().lines() {
                if let Some((h, s)) = l.split_once(' ') {
                    if let Ok(n) = s.trim().parse::<i64>() {
                        times.insert(h.to_string(), n);
                    }
                }
            }
        }
    }
    // 주 브랜치에 이미 들어간 브랜치 — 한 번에
    let mut merged = std::collections::HashSet::new();
    if let Some(mh) = &main_head {
        let arg = format!("--merged={mh}");
        if let Ok(m) = git.run(&["for-each-ref", &arg, "--format=%(refname)", "refs/heads/"], &Opts::read()) {
            for l in m.stdout_text().lines() {
                merged.insert(l.trim_start_matches("refs/heads/").to_string());
            }
        }
    }
    for w in &mut items {
        w.head_time = w.head.as_ref().and_then(|h| times.get(h).copied());
        let is_merged = w.branch.as_ref().is_some_and(|b| merged.contains(b));
        w.suggest = suggestion(w, is_merged, main_branch.as_deref(), main_head.as_deref(), now);
    }
    let base = items.first().and_then(|m| base_of(Path::new(&m.path))).map(|p| p.to_string_lossy().into_owned());
    WorktreeView { state: "ok", message: None, items, base, from: None }
}

/// 새 폴더 이름 — 한 칸짜리 이름만
pub fn check_folder(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("폴더 이름을 쓰세요".into());
    }
    if n != name {
        return Err("폴더 이름 앞뒤에 빈칸을 둘 수 없습니다".into());
    }
    if n.chars().count() > 80 {
        return Err("폴더 이름은 80자까지입니다".into());
    }
    if n == "." || n == ".." || n.starts_with('-') || n.starts_with('.') {
        return Err("폴더 이름은 `.`·`-` 로 시작할 수 없습니다".into());
    }
    if n.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c)) {
        return Err("폴더 이름에는 경로 구분자나 특수 기호를 쓸 수 없습니다".into());
    }
    Ok(())
}

#[derive(Serialize, Debug, Default)]
pub struct WorktreeAdded {
    /// done · blocked · failed
    pub state: &'static str,
    pub reason: Option<String>,
    pub path: Option<String>,
    pub branch: Option<String>,
    pub command: Option<String>,
    pub code: Option<i32>,
    pub stderr: String,
}

fn blocked(r: impl Into<String>) -> WorktreeAdded {
    WorktreeAdded { state: "blocked", reason: Some(r.into()), ..Default::default() }
}

/// 새 워크트리를 만든다(지금 HEAD 에서 새 브랜치). 지우기는 없다
pub fn add(git: &Git, home: &Path, branch: &str, folder: &str) -> WorktreeAdded {
    if let Err(e) = check_folder(folder) {
        return blocked(e);
    }
    let b = branch.trim();
    if b.is_empty() {
        return blocked("브랜치 이름을 쓰세요");
    }
    if b.starts_with('-') || b.chars().count() > 100 {
        return blocked("쓸 수 없는 브랜치 이름입니다");
    }
    let ok = git.run(&["check-ref-format", "--branch", b], &Opts::read());
    if !ok.as_ref().is_ok_and(|o| o.ok()) {
        return blocked(format!("쓸 수 없는 브랜치 이름입니다: {b}"));
    }
    let r = format!("refs/heads/{b}");
    if git.run(&["show-ref", "--verify", "--quiet", &r], &Opts::read()).is_ok_and(|o| o.ok()) {
        return blocked(format!("이미 있는 브랜치입니다: {b} — 다른 이름을 쓰세요"));
    }
    // 자리: 주 작업 트리 옆
    let v = list(git, &git.root, 0);
    let Some(main) = v.items.first().map(|m| PathBuf::from(&m.path)) else {
        return blocked("워크트리 목록을 읽지 못했습니다");
    };
    let Some(base) = base_of(&main) else { return blocked("워크트리를 둘 자리를 정하지 못했습니다") };
    let Some(parent) = base.parent().and_then(|p| std::fs::canonicalize(p).ok()) else {
        return blocked("워크트리를 둘 자리를 찾지 못했습니다");
    };
    if !run::inside(&parent, home) {
        return blocked("저장소가 홈 폴더 바로 아래가 아니라 워크트리를 둘 자리가 홈 밖입니다");
    }
    match std::fs::symlink_metadata(&base) {
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => return blocked(format!("{} 가 폴더가 아닙니다(링크·파일)", base.display())),
        Ok(_) => {}
        Err(_) => {
            if let Err(e) = std::fs::create_dir(&base) {
                return blocked(format!("폴더를 만들지 못했습니다: {e}"));
            }
        }
    }
    let Ok(base_real) = std::fs::canonicalize(&base) else { return blocked("워크트리 폴더를 확인하지 못했습니다") };
    if !run::inside(&base_real, home) {
        return blocked("워크트리 폴더가 홈 밖을 가리킵니다");
    }
    let target = base_real.join(folder);
    if std::fs::symlink_metadata(&target).is_ok() {
        return blocked(format!("이미 있는 경로입니다: {}", target.display()));
    }
    if v.items.iter().any(|w| Path::new(&w.path) == target) {
        return blocked("같은 경로의 워크트리 기록이 남아 있습니다 — 터미널에서 `git worktree prune` 뒤 다시 하세요");
    }
    let t = target.to_string_lossy().into_owned();
    let args = ["worktree", "add", "-b", b, "--", &t, "HEAD"];
    let out = match git.run(&args, &Opts::write(run::LIMIT_WORKTREE)) {
        Ok(o) => o,
        Err(e) => return WorktreeAdded { state: "failed", reason: Some(e), ..Default::default() },
    };
    let command = Some(run::shown(&args));
    if !out.ok() {
        return WorktreeAdded {
            state: "failed",
            reason: Some(if out.end == run::End::TimedOut { "시간 제한을 넘겨 끊었습니다".into() } else { "워크트리를 만들지 못했습니다".into() }),
            command,
            code: out.code,
            stderr: crate::text::redact(&out.stderr_text()),
            ..Default::default()
        };
    }
    WorktreeAdded { state: "done", reason: None, path: Some(t), branch: Some(b.to_string()), command, code: out.code, stderr: String::new() }
}
