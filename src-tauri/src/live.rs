//! 세션이 지금 살아 있는가 — 세션 정리·전환(`session_cli.rs`) 직전에 **다시 잰다**(DB 의 `live_status` 는 믿지 않는다).
//!
//! - Claude Code: 등록부 `~/.claude/sessions/<pid>.json` 에 그 세션이 있고, 그 PID 가 살아 있고, 등록부의 `procStart` 가 그 PID 의 실제 시작
//!   시각(UTC, `ps -o lstart` 꼴 — 공백 정규화)과 같으면 [`Life::Live`]. PID 는 살아 있는데 시작 시각을 대조할 수 없으면(등록부에 없음 ·
//!   이 OS 에서 못 읽음) [`Life::Maybe`] — 정리는 실행 중으로 보아 남긴다. 시작 시각이 다르면 PID 재사용이라 살아 있지 않다.
//! - Codex: 잠금 파일(`thread-writer-locks/<id>.lock`)을 잡지 않고 본다(`codex::live_threads`). 판정할 수 없는 플랫폼(Windows)이나
//!   잠금 폴더가 없는 옛 Codex 는 [`Life::Unknown`] — 정리 대상에서 빠진다.
//! - 그 밖은 [`Life::Ended`].
//!
//! 시작 시각은 macOS 만 `proc_pidinfo`(시스템 호출 한 번)로 읽는다. 다른 OS 는 읽지 않아 등록부가 있으면 늘 `Maybe` 다(보수적).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Life {
    Live,
    /// PID 는 살아 있는데 같은 프로세스인지 확인하지 못함 — 실행 중으로 다룬다(정리하지 않는다)
    Maybe,
    Ended,
    /// 이 플랫폼에선 알 수 없음(Codex·Windows) — 정리하지 않는다
    Unknown,
}

impl Life {
    pub fn label(self) -> &'static str {
        match self {
            Life::Live => "live",
            Life::Maybe => "live?",
            Life::Ended => "ended",
            Life::Unknown => "unknown",
        }
    }
    /// 실행 중으로 다루나(대표 고르기·전환 대상)
    pub fn running(self) -> bool {
        matches!(self, Life::Live | Life::Maybe)
    }
}

/// 한 세션의 판정
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub life: Life,
    /// busy · idle · waiting(등록부 `shell` 은 idle — `deliver::input_status`). 끝난 세션은 None
    pub status: Option<String>,
}

impl Probe {
    pub fn ended() -> Probe {
        Probe { life: Life::Ended, status: None }
    }
}

/// 등록부 파일 하나에서 쓰는 칸
#[derive(Clone, Debug, Default)]
pub struct RegEntry {
    pub pid: i64,
    pub session_id: String,
    pub proc_start: Option<String>,
    pub status: Option<String>,
}

/// 프로세스 조사 — 시험은 가짜를 끼운다
pub trait Procs {
    fn alive(&self, pid: i64) -> bool;
    /// 그 PID 의 시작 시각(UTC, `Www Mmm d HH:MM:SS YYYY`). 못 읽으면 None
    fn start_of(&self, pid: i64) -> Option<String>;
}

pub struct OsProcs;

impl Procs for OsProcs {
    fn alive(&self, pid: i64) -> bool {
        crate::ingest::pid_alive(pid)
    }
    fn start_of(&self, pid: i64) -> Option<String> {
        proc_start_utc(pid)
    }
}

/// 공백을 하나로 — `ps` 는 날짜를 두 칸으로 맞추고(`Oct  7`) 등록부도 그 글을 그대로 담는다
pub fn norm_start(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 등록부의 시작 시각이 그 PID 의 실제 시작과 맞나 — Some(true) 같음 · Some(false) 다름(PID 재사용) · None 대조 못 함
pub fn start_matches(recorded: Option<&str>, actual: Option<&str>) -> Option<bool> {
    match (recorded.map(norm_start).filter(|s| !s.is_empty()), actual.map(norm_start).filter(|s| !s.is_empty())) {
        (Some(r), Some(a)) => Some(r == a),
        _ => None,
    }
}

/// 시작 시각(UTC)을 `ps -o lstart` 꼴로 — macOS 만(`proc_pidinfo`, 시스템 호출 한 번)
#[cfg(target_os = "macos")]
pub fn proc_start_utc(pid: i64) -> Option<String> {
    if pid <= 0 || pid > i32::MAX as i64 {
        return None;
    }
    // SAFETY: 0 으로 채운 구조체에 그 크기만큼만 쓰게 한다. 돌려준 크기가 구조체 크기와 같을 때만 읽는다.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) };
    if n != size {
        return None;
    }
    let at = chrono::DateTime::<chrono::Utc>::from_timestamp(info.pbi_start_tvsec as i64, 0)?;
    Some(at.format("%a %b %e %H:%M:%S %Y").to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn proc_start_utc(_pid: i64) -> Option<String> {
    None
}

/// 등록부 폴더를 읽는다(64 KiB 넘는 파일·앱 내부 모델 호출 세션은 건너뛴다)
pub fn read_registry(dir: &Path) -> Vec<RegEntry> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        if let Some(r) = read_entry(&p) {
            out.push(r);
        }
    }
    out
}

/// 그 PID 의 등록부 파일(`<pid>.json`) — 호출한 세션 찾기(`session_cli::detect_caller`)
pub fn registry_entry(dir: &Path, pid: i64) -> Option<RegEntry> {
    read_entry(&dir.join(format!("{pid}.json"))).filter(|r| r.pid == pid)
}

fn read_entry(p: &Path) -> Option<RegEntry> {
    if std::fs::metadata(p).map(|m| m.len() > 64 * 1024).unwrap_or(true) {
        return None;
    }
    let v: Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    let sid = v.get("sessionId").and_then(Value::as_str).filter(|s| crate::channel::valid_session_id(s))?;
    let pid = v.get("pid").and_then(Value::as_i64)?;
    if v.get("cwd").and_then(Value::as_str).is_some_and(crate::paths::is_internal_cwd) {
        return None;
    }
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Some(RegEntry { pid, session_id: sid.to_string(), proc_start: s("procStart"), status: crate::deliver::input_status(s("status")) })
}

/// 등록부 한 줄의 판정 — 살아 있지 않으면 None
pub fn entry_life(e: &RegEntry, procs: &dyn Procs) -> Option<Life> {
    if !procs.alive(e.pid) {
        return None;
    }
    match e.proc_start.as_deref() {
        // 등록부에 시작 시각이 없다(옛 Claude Code) — PID 만으로
        None => Some(Life::Maybe),
        Some(rec) => match start_matches(Some(rec), procs.start_of(e.pid).as_deref()) {
            Some(true) => Some(Life::Live),
            Some(false) => None,
            None => Some(Life::Maybe),
        },
    }
}

/// Claude 세션들의 판정(등록부에 있는 것만 — 없는 세션은 [`Life::Ended`]). 같은 세션 줄이 여럿이면 Live > Maybe
pub fn claude(entries: &[RegEntry], procs: &dyn Procs) -> HashMap<String, Probe> {
    let mut out: HashMap<String, Probe> = HashMap::new();
    for e in entries {
        let Some(life) = entry_life(e, procs) else { continue };
        let better = out.get(&e.session_id).is_none_or(|p| life < p.life);
        if better {
            out.insert(e.session_id.clone(), Probe { life, status: e.status.clone() });
        }
    }
    out
}

/// Codex 세션 하나 — `locks` = 지금 열려 있는 스레드(None = 이 플랫폼·옛 Codex 에선 알 수 없음), `busy` = 마지막 요청이 도는 중
pub fn codex(id: &str, locks: Option<&HashSet<String>>, busy: bool) -> Probe {
    match locks {
        None => Probe { life: Life::Unknown, status: None },
        Some(l) if l.contains(id) => Probe { life: Life::Live, status: Some(if busy { "busy" } else { "idle" }.into()) },
        Some(_) => Probe::ended(),
    }
}

/// 지금 열린 Codex 스레드(잠금 파일 — 잡지 않고 본다). Windows·잠금 폴더 없는 옛 Codex 는 None
pub fn codex_locks() -> Option<HashSet<String>> {
    if cfg!(windows) || !crate::paths::codex_locks_dir().is_dir() {
        return None;
    }
    Some(crate::codex::live_threads())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        alive: HashSet<i64>,
        starts: HashMap<i64, String>,
    }

    impl Procs for Fake {
        fn alive(&self, pid: i64) -> bool {
            self.alive.contains(&pid)
        }
        fn start_of(&self, pid: i64) -> Option<String> {
            self.starts.get(&pid).cloned()
        }
    }

    fn reg(pid: i64, sid: &str, start: Option<&str>, status: &str) -> RegEntry {
        RegEntry { pid, session_id: sid.into(), proc_start: start.map(str::to_string), status: Some(status.into()) }
    }

    #[test]
    fn registry_pid_and_start_time_decide_liveness() {
        let fake = Fake {
            alive: [10, 11, 12, 13].into_iter().collect(),
            starts: [(10, "Wed Oct  7 01:02:03 2026".to_string()), (11, "Thu Oct  8 09:00:00 2026".to_string())].into_iter().collect(),
        };
        let entries = vec![
            // 시작 시각 같음(공백 개수만 다름) → 살아 있음
            reg(10, "sess-alive-0001", Some("Wed Oct 7 01:02:03 2026"), "busy"),
            // PID 를 다른 프로세스가 다시 씀(시작 시각 다름) → 살아 있지 않음
            reg(11, "sess-reused-0002", Some("Wed Oct  7 01:02:03 2026"), "idle"),
            // 시작 시각을 못 읽음 → live?
            reg(12, "sess-maybe-0003", Some("Wed Oct  7 01:02:03 2026"), "idle"),
            // 등록부에 시작 시각이 없다 → live?
            reg(13, "sess-old-cc-0004", None, "waiting"),
            // 프로세스가 없다 → 끝남
            reg(99, "sess-gone-0005", Some("Wed Oct  7 01:02:03 2026"), "idle"),
        ];
        let m = claude(&entries, &fake);
        assert_eq!(m["sess-alive-0001"], Probe { life: Life::Live, status: Some("busy".into()) });
        assert!(!m.contains_key("sess-reused-0002"), "PID 재사용은 살아 있지 않다");
        assert_eq!(m["sess-maybe-0003"].life, Life::Maybe);
        assert_eq!(m["sess-old-cc-0004"].life, Life::Maybe);
        assert!(!m.contains_key("sess-gone-0005"));
        assert!(Life::Maybe.running() && Life::Live.running() && !Life::Ended.running() && !Life::Unknown.running());
    }

    #[test]
    fn duplicate_registry_lines_prefer_the_verified_one() {
        let fake = Fake { alive: [20, 21].into_iter().collect(), starts: [(21, "Wed Oct  7 01:02:03 2026".to_string())].into_iter().collect() };
        let m = claude(&[reg(20, "sess-dup-0001", None, "idle"), reg(21, "sess-dup-0001", Some("Wed Oct 7 01:02:03 2026"), "busy")], &fake);
        assert_eq!(m["sess-dup-0001"].life, Life::Live);
        assert_eq!(m["sess-dup-0001"].status.as_deref(), Some("busy"));
    }

    #[test]
    fn codex_lock_decides_and_unknown_platform_stays_unknown() {
        let locks: HashSet<String> = ["thread-open-0001".to_string()].into_iter().collect();
        assert_eq!(codex("thread-open-0001", Some(&locks), true), Probe { life: Life::Live, status: Some("busy".into()) });
        assert_eq!(codex("thread-open-0001", Some(&locks), false).status.as_deref(), Some("idle"));
        assert_eq!(codex("thread-shut-0002", Some(&locks), false).life, Life::Ended);
        assert_eq!(codex("thread-open-0001", None, true).life, Life::Unknown, "Windows·옛 Codex 는 알 수 없다");
    }

    #[test]
    fn registry_reader_skips_internal_and_bad_files_and_maps_shell_to_idle() {
        // 데이터 폴더(내부 작업 폴더의 기준)를 먼저 굳힌다 — 다른 시험이 도중에 바꿔 끼우면 판정 기준이 어긋난다(한 번 정하면 그대로)
        crate::paths::set_data_dir_override(std::env::temp_dir().join(format!("aiinbox-d2-{}", std::process::id())));
        let dir = std::env::temp_dir().join(format!("aiinbox-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let w = |name: &str, v: Value| std::fs::write(dir.join(name), v.to_string()).unwrap();
        w("1.json", serde_json::json!({"pid": 1, "sessionId": "sess-reg-0001", "procStart": "Wed Oct  7 01:02:03 2026", "status": "shell", "cwd": "/work/x"}));
        w("2.json", serde_json::json!({"pid": 2, "sessionId": "-bad", "status": "idle"}));
        w("3.json", serde_json::json!({"pid": 3, "sessionId": "sess-int-0003", "status": "idle", "cwd": crate::paths::llm_scratch_dir().to_string_lossy()}));
        std::fs::write(dir.join("4.json"), "{not json").unwrap();
        std::fs::write(dir.join("5.txt"), "{}").unwrap();
        let got = read_registry(&dir);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].session_id, "sess-reg-0001");
        assert_eq!(got[0].status.as_deref(), Some("idle"), "shell = 입력을 기다림");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_time_comparison_ignores_spacing_only() {
        assert_eq!(start_matches(Some("Wed Oct  7 01:02:03 2026"), Some("Wed Oct 7 01:02:03 2026")), Some(true));
        assert_eq!(start_matches(Some("Wed Oct  7 01:02:03 2026"), Some("Wed Oct  7 01:02:04 2026")), Some(false));
        assert_eq!(start_matches(Some(" "), Some("x")), None);
        assert_eq!(start_matches(None, Some("x")), None);
    }

    /// 이 프로세스의 시작 시각을 읽어 `ps` 와 같은 꼴인지 — macOS 에서만(다른 OS 는 읽지 않는다)
    #[cfg(target_os = "macos")]
    #[test]
    fn own_process_start_time_matches_ps_lstart() {
        let pid = std::process::id() as i64;
        let ours = proc_start_utc(pid).expect("macOS 는 읽는다");
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .output()
            .unwrap();
        assert_eq!(start_matches(Some(&ours), Some(&String::from_utf8_lossy(&out.stdout))), Some(true), "{ours}");
    }
}
