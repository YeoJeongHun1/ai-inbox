//! 저장소 찾기 · `status --porcelain=v2 -z` 해석 · 파일 하나의 diff

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::run::{self, End, Git, Opts};

/// 목록에 담는 파일 수 상한(넘으면 `truncated`)
pub const FILES_MAX: usize = 5_000;
/// 상태 출력 상한 — 넘으면 git 을 끊고 앞부분만 쓴다(파일 10만 개 저장소에서 다 변해도 화면이 서지 않게)
pub const STATUS_BYTES_MAX: usize = 8 << 20;
/// diff 하나의 상한
pub const DIFF_BYTES_MAX: usize = 2 << 20;
/// 추적 안 된 폴더 안을 보일 때 이름 상한
pub const LISTING_MAX: usize = 200;

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct GitFile {
    /// 저장소 뿌리 기준 경로(추적 안 된 폴더는 `/` 로 끝난다)
    pub path: String,
    /// modified · added · deleted · untracked · conflict
    pub kind: &'static str,
    /// index 에 이미 올라간 변경이 있다(누가 미리 stage 했다)
    pub staged: bool,
    /// 작업 폴더에 아직 안 올린 변경이 있다
    pub unstaged: bool,
    /// git 의 두 글자 상태(XY · 추적 안 됨은 `??`)
    pub xy: String,
    /// 추적 안 된 폴더 — 고르면 그 안의 (무시되지 않은) 파일이 다 들어간다
    pub dir: bool,
    /// 하위 모듈
    pub sub: bool,
    /// 고를 수 있는가(이름이 UTF-8 이 아니면 경로를 그대로 되돌려 줄 수 없어 막는다)
    pub selectable: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Branch {
    /// `(initial)` 이면 None — 첫 커밋 전
    pub oid: Option<String>,
    /// None = 분리된 HEAD
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub branch: Branch,
    pub files: Vec<GitFile>,
    pub truncated: bool,
}

fn kind_of(x: char, y: char) -> &'static str {
    if x == 'D' || y == 'D' {
        "deleted"
    } else if x == 'A' {
        "added"
    } else {
        "modified"
    }
}

fn text(b: &[u8]) -> (String, bool) {
    match std::str::from_utf8(b) {
        Ok(s) => (s.to_string(), true),
        Err(_) => (String::from_utf8_lossy(b).into_owned(), false),
    }
}

/// `git status --porcelain=v2 -z --branch` 출력 → 머리 + 파일. 잘린 끝(NUL 없는 마지막 조각)은 버린다
pub fn parse_porcelain_v2(bytes: &[u8], max_files: usize) -> Parsed {
    let mut p = Parsed::default();
    // 마지막 NUL 뒤는 잘린 조각이다
    let whole = match bytes.iter().rposition(|&b| b == 0) {
        Some(i) => &bytes[..i],
        None => return p,
    };
    let mut fields = whole.split(|&b| b == 0);
    while let Some(f) = fields.next() {
        if f.is_empty() {
            continue;
        }
        let (line, utf8) = text(f);
        if let Some(h) = line.strip_prefix("# ") {
            let (k, v) = h.split_once(' ').unwrap_or((h, ""));
            match k {
                "branch.oid" => p.branch.oid = (v != "(initial)").then(|| v.to_string()),
                "branch.head" => p.branch.head = (v != "(detached)").then(|| v.to_string()),
                "branch.upstream" => p.branch.upstream = Some(v.to_string()),
                "branch.ab" => {
                    let mut it = v.split_whitespace();
                    p.branch.ahead = it.next().and_then(|a| a.trim_start_matches('+').parse().ok());
                    p.branch.behind = it.next().and_then(|b| b.trim_start_matches('-').parse().ok());
                }
                _ => {}
            }
            continue;
        }
        let tag = line.chars().next().unwrap_or(' ');
        // 이름 변경(2)은 원래 경로가 다음 칸에 따로 온다(--no-renames 로 막지만 설정과 상관없이 칸을 맞춘다)
        if tag == '2' {
            fields.next();
        }
        let file = match tag {
            '1' | '2' | 'u' => {
                let n = match tag {
                    '1' => 9,
                    '2' => 10,
                    _ => 11,
                };
                let parts: Vec<&str> = line.splitn(n, ' ').collect();
                if parts.len() < n {
                    continue;
                }
                let xy: Vec<char> = parts[1].chars().collect();
                let (x, y) = (xy.first().copied().unwrap_or('.'), xy.get(1).copied().unwrap_or('.'));
                let conflict = tag == 'u';
                GitFile {
                    path: parts[n - 1].to_string(),
                    kind: if conflict { "conflict" } else { kind_of(x, y) },
                    staged: !conflict && x != '.',
                    unstaged: conflict || y != '.',
                    xy: parts[1].to_string(),
                    dir: false,
                    sub: parts[2].starts_with('S'),
                    selectable: utf8 && !conflict,
                }
            }
            '?' => {
                let path = line[2..].to_string();
                GitFile {
                    dir: path.ends_with('/'),
                    path,
                    kind: "untracked",
                    staged: false,
                    unstaged: true,
                    xy: "??".into(),
                    sub: false,
                    selectable: utf8,
                }
            }
            _ => continue, // '!' 무시된 파일
        };
        if p.files.len() >= max_files {
            p.truncated = true;
            break;
        }
        p.files.push(file);
    }
    p
}

/// 저장소 찾기 결과
#[derive(Debug)]
pub enum Found {
    Repo { git: Git, git_dir: PathBuf },
    /// 저장소가 아니다(조용히 빈 상태)
    None,
    /// 저장소 뿌리가 홈 밖이다
    Outside,
    /// 그 밖의 오류(소유자 다름 등) — 첫 줄을 보인다
    Err(String),
    TimedOut,
}

/// 확정한 작업 폴더에서 저장소 뿌리와 git 폴더를 찾는다. 뿌리도 홈 안이어야 한다
pub fn discover(exe: &Path, cwd: &Path, home: &Path) -> Found {
    let o = Opts { c_locale: true, ..Opts::read() };
    let out = match run::run_in(exe, cwd, &["rev-parse", "--show-toplevel", "--absolute-git-dir"], &o) {
        Ok(o) => o,
        Err(e) => return Found::Err(e),
    };
    match out.end {
        End::TimedOut | End::Canceled => return Found::TimedOut,
        _ => {}
    }
    if !out.ok() {
        let err = out.stderr_text();
        let low = err.to_ascii_lowercase();
        if low.contains("not a git repository") || low.contains("must be run in a work tree") || err.trim().is_empty() {
            return Found::None;
        }
        return Found::Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string());
    }
    let s = out.stdout_text();
    let mut lines = s.lines();
    let (Some(top), Some(gd)) = (lines.next(), lines.next()) else { return Found::None };
    let Ok(root) = std::fs::canonicalize(top) else { return Found::None };
    if !run::inside(&root, home) {
        return Found::Outside;
    }
    Found::Repo { git: Git { exe: exe.to_path_buf(), root }, git_dir: PathBuf::from(gd) }
}

/// 상태 읽기 결과
#[derive(Debug)]
pub enum Load {
    Ok(Parsed),
    TimedOut,
    Canceled,
    Err(String),
}

pub fn status(git: &Git, limit: std::time::Duration, cancel: Option<u64>) -> Load {
    let o = Opts { limit, cancel, out_cap: STATUS_BYTES_MAX, ..Opts::read() };
    let args = ["status", "--porcelain=v2", "-z", "--branch", "--no-renames", "--untracked-files=normal", "--ignore-submodules=dirty"];
    let out = match git.run(&args, &o) {
        Ok(o) => o,
        Err(e) => return Load::Err(e),
    };
    match out.end {
        End::TimedOut => Load::TimedOut,
        End::Canceled => Load::Canceled,
        End::Capped => {
            let mut p = parse_porcelain_v2(&out.stdout, FILES_MAX);
            p.truncated = true;
            Load::Ok(p)
        }
        End::Exited if out.code == Some(0) => {
            let mut p = parse_porcelain_v2(&out.stdout, FILES_MAX);
            p.truncated |= out.out_clipped;
            Load::Ok(p)
        }
        End::Exited => Load::Err(first_line(&out.stderr_text())),
    }
}

pub fn first_line(s: &str) -> String {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("git 이 실패했습니다").trim().to_string()
}

/// 저장소가 커밋을 받을 수 없는 상태(병합·리베이스 진행 중 등) — 까닭 문구
pub fn repo_block(git_dir: &Path, p: &Parsed) -> Option<String> {
    let has = |n: &str| git_dir.join(n).exists();
    if has("rebase-merge") || has("rebase-apply") {
        return Some("리베이스가 진행 중입니다 — 터미널에서 마무리한 뒤 커밋하세요".into());
    }
    if has("MERGE_HEAD") {
        return Some("병합이 진행 중입니다 — 터미널에서 마무리한 뒤 커밋하세요".into());
    }
    if has("CHERRY_PICK_HEAD") || has("REVERT_HEAD") {
        return Some("체리픽·되돌리기가 진행 중입니다 — 터미널에서 마무리한 뒤 커밋하세요".into());
    }
    if p.files.iter().any(|f| f.kind == "conflict") {
        return Some("충돌한 파일이 있습니다 — 먼저 해결하세요".into());
    }
    if p.branch.head.is_none() {
        return Some("브랜치가 없는 상태(분리된 HEAD)라 커밋을 막았습니다 — 새 커밋이 어느 브랜치에도 남지 않습니다".into());
    }
    None
}

/// 저장소 뿌리 기준 상대 경로인가 — 절대 경로·`..`·빈 칸 거절
pub fn safe_rel(path: &str) -> bool {
    let p = Path::new(path.trim_end_matches('/'));
    !path.is_empty()
        && !path.contains('\0')
        && !p.is_absolute()
        && !path.starts_with('\\')
        && p.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

#[derive(Serialize, Debug, Default)]
pub struct GitDiff {
    pub path: String,
    /// ok · timeout · canceled · error
    pub state: &'static str,
    pub message: Option<String>,
    /// 통합 diff 원문(시크릿처럼 보이는 값은 가렸다)
    pub text: String,
    /// 추적 안 된 폴더 안의 파일 이름들
    pub listing: Vec<String>,
    pub binary: bool,
    pub truncated: bool,
    /// 가린 값이 있다 — 화면이 "커밋 전에 확인" 경고를 띄운다
    pub redacted: bool,
}

/// 파일 하나의 diff — HEAD 대비 작업 폴더(커밋하면 들어갈 내용). 추적 안 된 파일은 빈 파일 대비
pub fn file_diff(git: &Git, file: &GitFile, has_head: bool, cancel: Option<u64>) -> GitDiff {
    let mut d = GitDiff { path: file.path.clone(), state: "ok", ..Default::default() };
    let o = Opts { cancel, out_cap: DIFF_BYTES_MAX, ..Opts::read() };
    let common = ["--no-color", "--no-ext-diff", "--no-textconv"];
    let out = if file.kind == "untracked" && file.dir {
        let o = Opts { out_cap: 256 << 10, ..o };
        match git.run(&["ls-files", "--others", "--exclude-standard", "-z", "--", &file.path], &o) {
            Ok(out) if out.end == End::Exited || out.end == End::Capped => {
                let all: Vec<String> = out.stdout.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
                d.truncated = all.len() > LISTING_MAX || out.end == End::Capped;
                d.listing = all.into_iter().take(LISTING_MAX).collect();
                return d;
            }
            Ok(out) => return ended(d, out.end),
            Err(e) => return failed(d, e),
        }
    } else if file.kind == "untracked" || (!has_head && file.kind != "deleted") {
        let mut a = vec!["diff", "--no-index"];
        a.extend(common);
        a.extend(["--", null_dev(), file.path.as_str()]);
        git.run(&a, &o)
    } else {
        let mut a = vec!["diff"];
        a.extend(common);
        if has_head {
            a.push("HEAD");
        }
        a.extend(["--", file.path.as_str()]);
        git.run(&a, &o)
    };
    let out = match out {
        Ok(o) => o,
        Err(e) => return failed(d, e),
    };
    match out.end {
        End::TimedOut | End::Canceled => return ended(d, out.end),
        // diff --no-index 는 차이가 있으면 1
        End::Exited if !matches!(out.code, Some(0) | Some(1)) => {
            d.state = "error";
            d.message = Some(first_line(&out.stderr_text()));
            return d;
        }
        _ => {}
    }
    let raw = out.stdout_text();
    d.truncated = out.out_clipped || out.end == End::Capped;
    d.binary = raw.lines().any(|l| l.starts_with("Binary files ") || l == "GIT binary patch");
    // 화면에만 그리지만 가린다(모듈 머리말 "가림" 절)
    let shown = crate::text::redact(&raw);
    d.redacted = shown != raw;
    d.text = shown;
    d
}

fn null_dev() -> &'static str {
    // git 은 --no-index 에서 /dev/null 을 어느 OS 에서나 "없는 파일"로 읽는다
    "/dev/null"
}

fn ended(mut d: GitDiff, e: End) -> GitDiff {
    d.state = if e == End::Canceled { "canceled" } else { "timeout" };
    d
}

fn failed(mut d: GitDiff, e: String) -> GitDiff {
    d.state = "error";
    d.message = Some(e);
    d
}
