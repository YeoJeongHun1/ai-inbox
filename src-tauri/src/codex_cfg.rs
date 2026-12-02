//! Codex 설정 파일(`~/.codex/config.toml` · `CODEX_HOME`) 보호 — 작업 위임 Codex → Claude 의 등록·해제는 `codex mcp add`·`remove`
//! 로만 하는데(설정 파일을 앱이 직접 쓰지 않는다), 그 CLI 가 MCP 절을 통째로 다시 써서 주석이 사라지고 서식이 바뀐다
//! (`120` → `120.0` · env 키 순서 · `args = []` 삭제 — 실측, `remove` 로도 원래대로 돌아오지 않는다). 그래서
//!
//! 1. CLI 를 부르기 **직전**마다 앱 데이터 폴더 `config-backups/` 에 사본을 남긴다(`codex-config-<UTC 시각>-<add|remove>.toml` ·
//!    폴더 700 · 파일 600 · 최근 [`KEEP`]개 · 같은 때(add/remove)의 가장 최근 사본과 내용이 같으면 새로 만들지 않음).
//!    사본을 남기지 못하면 CLI 를 부르지 않는다(등록·해제를 하지 않고 화면에 알린다).
//! 2. 해제 뒤에는 가장 최근 켜기 직전 사본(`-add`)과 비교해 **우리 표(`[mcp_servers.conoti-ai]`·그 하위 표) 밖**에서 달라진 줄 수를 세어
//!    안내만 한다 — 자동 복원 없음(사용자 파일을 앱이 덮어쓰지 않는다). 빈 줄·줄 끝 공백·줄바꿈 꼴은 세지 않는다.
//!
//! 사본에는 비밀(MCP 서버의 env 값 등)이 들어 있을 수 있다 — 내용·줄을 로그·감사·알림·화면에 싣지 마라(파일 이름·줄 수만).
//! 마지막 결과([`Note`])는 앱 메모리에만 둔다(재시작하면 사라진다 — 사본 파일은 남는다).

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 남기는 사본 수(가장 최근 것부터)
pub const KEEP: usize = 5;
const PREFIX: &str = "codex-config-";
const EXT: &str = ".toml";
/// 이보다 큰 설정 파일은 사본을 남기지 않는다(그러면 CLI 도 부르지 않는다)
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// 비교할 줄 수 상한(넘으면 "다름"만 — 줄 수는 세지 않는다)
const MAX_LINES: usize = 5000;

/// 사본을 남기는 때
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// `codex mcp add` 직전(켜기 · 옛 경로 이행)
    Add,
    /// `codex mcp remove` 직전(끄기 · 옛 경로 이행 · 훅 제거)
    Remove,
}

impl When {
    fn tag(self) -> &'static str {
        match self {
            When::Add => "add",
            When::Remove => "remove",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Snap {
    /// 설정 파일이 없다 — 남길 것이 없음(CLI 를 불러도 된다)
    NoFile,
    /// 같은 때의 가장 최근 사본과 같다 — 그 사본(파일 이름)
    Same(String),
    /// 새 사본(파일 이름)
    Saved(String),
    /// 남기지 못함 — CLI 를 부르지 마라
    Failed,
}

impl Snap {
    pub fn ok(&self) -> bool {
        !matches!(self, Snap::Failed)
    }
}

/// 마지막 켜기·끄기의 결과(화면 안내용 — 내용 없음)
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// `backup_failed`(사본을 못 남겨 CLI 를 부르지 않음) · `differs`(끈 뒤 우리 표 밖이 켜기 전 사본과 다름) · `saved`(켜기 전 사본을 남김)
    pub ev: &'static str,
    /// 견준·남긴 사본 파일 이름
    pub file: Option<String>,
    /// 우리 표 밖에서 달라진 줄 수(`differs` 만 · 상한을 넘으면 0)
    pub lines: usize,
}

/// 화면의 "사본 저장 위치" 안내
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub dir: String,
    pub keep: usize,
    pub count: usize,
    pub latest: Option<String>,
    pub note: Option<Note>,
}

static LAST: Mutex<Option<Note>> = Mutex::new(None);

pub fn set_note(n: Option<Note>) {
    if let Ok(mut g) = LAST.lock() {
        *g = n;
    }
}

pub fn note() -> Option<Note> {
    LAST.lock().ok().and_then(|g| g.clone())
}

pub fn backups_dir() -> PathBuf {
    crate::paths::data_dir().join("config-backups")
}

pub fn view() -> View {
    view_at(&backups_dir(), note())
}

pub fn view_at(dir: &Path, note: Option<Note>) -> View {
    let all = list(dir);
    View { dir: dir.display().to_string(), keep: KEEP, count: all.len(), latest: all.last().cloned(), note }
}

/// 사본 파일 이름들(오래된 것부터 — 이름의 UTC 시각 순)
pub fn list(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| parse(n).is_some())
        .collect();
    v.sort();
    v
}

/// 이름 → 때 꼬리(`add`·`remove`). 앱이 지은 꼴만
fn parse(name: &str) -> Option<&str> {
    let mid = name.strip_prefix(PREFIX)?.strip_suffix(EXT)?;
    let mut it = mid.split('-');
    let (d, t, ms, tag) = (it.next()?, it.next()?, it.next()?, it.next()?);
    let n_ok = match it.next() {
        None => true,
        Some(n) => n.parse::<u8>().is_ok() && it.next().is_none(),
    };
    let digits = |s: &str, k: usize| s.len() == k && s.bytes().all(|b| b.is_ascii_digit());
    let ms_ok = ms.strip_suffix('Z').is_some_and(|m| digits(m, 3));
    (n_ok && digits(d, 8) && digits(t, 6) && ms_ok && (tag == "add" || tag == "remove")).then_some(tag)
}

fn stamp(now_ms: i64) -> String {
    let t = chrono::DateTime::from_timestamp_millis(now_ms).unwrap_or_default();
    t.format("%Y%m%d-%H%M%S-%3fZ").to_string()
}

/// `src`(Codex 설정 파일)의 사본을 `dir` 에 남긴다 — 상한을 넘는 오래된 사본은 지운다(앱이 지은 이름만)
pub fn snapshot_at(src: &Path, dir: &Path, when: When, now_ms: i64) -> Snap {
    let meta = match std::fs::metadata(src) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Snap::NoFile,
        Err(_) => return Snap::Failed,
    };
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Snap::Failed;
    }
    let Ok(bytes) = std::fs::read(src) else { return Snap::Failed };
    crate::paths::ensure_private_dir(dir);
    if let Some(prev) = list(dir).into_iter().rev().find(|n| parse(n) == Some(when.tag())) {
        if std::fs::read(dir.join(&prev)).is_ok_and(|b| b == bytes) {
            return Snap::Same(prev);
        }
    }
    let base = format!("{PREFIX}{}-{}", stamp(now_ms), when.tag());
    for i in 0..10u8 {
        let name = if i == 0 { format!("{base}{EXT}") } else { format!("{base}-{i}{EXT}") };
        let path = dir.join(&name);
        match write_new_private(&path, &bytes) {
            Ok(()) => {
                prune(dir);
                return Snap::Saved(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                let _ = std::fs::remove_file(&path);
                return Snap::Failed;
            }
        }
    }
    Snap::Failed
}

fn write_new_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    let r = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    crate::paths::make_private_file(path);
    if r.is_err() {
        let _ = std::fs::remove_file(path);
    }
    r
}

fn prune(dir: &Path) {
    let all = list(dir);
    if all.len() > KEEP {
        for n in &all[..all.len() - KEEP] {
            let _ = std::fs::remove_file(dir.join(n));
        }
    }
}

/// 가장 최근 켜기 직전 사본(파일 이름)
pub fn latest_add(dir: &Path) -> Option<String> {
    list(dir).into_iter().rev().find(|n| parse(n) == Some("add"))
}

/// 표 머리가 우리 표(`[mcp_servers.conoti-ai]`·그 하위 표 · 따옴표 꼴 포함)인가
fn is_our_head(head: &str, server: &str) -> bool {
    let h: String = head.trim().trim_start_matches('[').trim_end_matches(']').chars().filter(|c| !c.is_whitespace()).collect();
    let Some(rest) = h.strip_prefix("mcp_servers.") else { return false };
    [server.to_string(), format!("\"{server}\""), format!("'{server}'")]
        .iter()
        .any(|k| rest.strip_prefix(k.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('.')))
}

/// 비교할 줄들 — 우리 표 밖 · 빈 줄 빼고 · 줄 끝 공백·`\r` 없이
pub fn outside_ours<'a>(text: &'a str, server: &str) -> Vec<&'a str> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim_end();
        let t = l.trim_start();
        if t.starts_with('[') {
            inside = is_our_head(t.split('#').next().unwrap_or(t), server);
        }
        if inside || t.is_empty() {
            continue;
        }
        out.push(l);
    }
    out
}

/// 두 줄 묶음에서 달라진 줄 수(지워진 줄 + 생긴 줄 — 최장 공통 부분열 기준). 상한을 넘으면 None
pub fn changed_lines(a: &[&str], b: &[&str]) -> Option<usize> {
    if a.len() > MAX_LINES || b.len() > MAX_LINES {
        return None;
    }
    let mut prev = vec![0u32; b.len() + 1];
    let mut cur = vec![0u32; b.len() + 1];
    for x in a {
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = if x == y { prev[j] + 1 } else { prev[j + 1].max(cur[j]) };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let lcs = prev[b.len()] as usize;
    Some(a.len() - lcs + b.len() - lcs)
}

/// 끈 뒤 — 지금 설정 파일과 가장 최근 켜기 직전 사본을 우리 표 밖에서 견준다. 같거나 견줄 사본이 없으면 None(안내 없음)
pub fn compare_after_remove(src: &Path, dir: &Path, server: &str) -> Option<Note> {
    let file = latest_add(dir)?;
    let before = std::fs::read(dir.join(&file)).ok()?;
    let now = match std::fs::read(src) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
    };
    let (before, now) = (String::from_utf8_lossy(&before), String::from_utf8_lossy(&now));
    let (a, b) = (outside_ours(&before, server), outside_ours(&now, server));
    if a == b {
        return None;
    }
    Some(Note { ev: "differs", file: Some(file), lines: changed_lines(&a, &b).unwrap_or(0) })
}

#[cfg(test)]
#[path = "codex_cfg_tests.rs"]
mod tests;
