//! 기록 폴더 감시 — 기록 파일이 바뀌면 수집 틱을 바로 깨운다. 1.5초 폴링(`TICK`)은 그대로 백업으로 남는다.
//!
//! - 감시 대상은 수집기가 훑는 기록 폴더다([`roots`] — 경로는 `paths` 의 함수가 정한다). 하위 폴더까지 본다.
//! - 깨움은 깃발 하나([`Wake`])다. 사건이 몇 개 오든 다음 틱 한 번으로 합친다: 첫 사건 뒤 [`GATHER`] 만큼 더 모으고,
//!   틱 시작 사이를 [`MIN_GAP`] 이상 띄운다. 앞당긴 틱 바로 다음에 또 앞당길 때는 [`SUSTAIN_GAP`] 을 띄운다 —
//!   기록이 쉬지 않고 늘 때(긴 작업 중) 줄마다 전체를 훑지 않게(조용하던 끝의 첫 사건만 빠르게 받는다).
//!   사건이 없으면 지금처럼 `TICK` 마다 돈다. 틱은 늘 전체를 훑으므로 사건이 빠지거나 늦어도 다음 폴링 틱이 모은다.
//! - 감시를 못 만들거나(자원 부족·권한) 폴더가 아직 없거나 감시 오류가 와도 앱은 그대로이고 폴링으로 모은다.
//!   없는 폴더·못 만든 감시는 [`RETRY`] 마다 다시 해 본다. 오류 사건은 한 번 깨워 훑게 한다.
//! - 읽기(Access)·지우기(Remove) 사건은 깨우지 않는다 — 수집기가 기록을 읽을 때 생기는 사건(Linux)으로 스스로 깨지 않게.
//! - 로그에는 오류 종류만 남긴다(경로·파일 이름 없음).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 첫 사건 뒤 더 모으는 시간 — 한 번 쓰기가 사건 여러 개(만들기·크기·내용)로 올 때 틱 한 번으로
pub const GATHER: Duration = Duration::from_millis(30);
/// 틱 시작 사이 최소 간격 — 폴링 틱 뒤 첫 사건
pub const MIN_GAP: Duration = Duration::from_millis(100);
/// 앞당긴 틱 바로 다음 틱까지의 최소 간격 — 기록이 쉬지 않고 늘 때 틱이 초당 이보다 잦지 않게(폴링 1.5초의 절반)
pub const SUSTAIN_GAP: Duration = Duration::from_millis(750);
/// 없는 폴더·못 만든 감시를 다시 해 보는 간격
pub const RETRY: Duration = Duration::from_secs(60);

/// 틱 간격 규칙 — `tick` 은 사건이 없을 때(폴링), 나머지는 사건으로 깰 때
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub tick: Duration,
    /// 방금 돈 틱이 폴링 틱이었을 때의 최소 간격
    pub min_gap: Duration,
    /// 방금 돈 틱도 사건으로 앞당긴 틱이었을 때의 최소 간격
    pub sustain: Duration,
    pub gather: Duration,
}

impl Pace {
    /// 평소 간격(사건으로 앞당김)
    pub fn watching(tick: Duration) -> Pace {
        Pace { tick, min_gap: MIN_GAP, sustain: SUSTAIN_GAP, gather: GATHER }
    }

    /// 사건으로 앞당기지 않는 간격(처음 수집 중 — 백필 틱은 예산을 다 쓰므로 쉬는 틈을 지금처럼 둔다)
    pub fn polling_only(tick: Duration) -> Pace {
        Pace { tick, min_gap: tick, sustain: tick, gather: Duration::ZERO }
    }
}

/// 다음 틱을 시작할 때 — 사건이 없으면 `started + tick`, 있으면 첫 사건 + `gather` 와 `started + 간격` 중 늦은 때(최대 `started + tick`).
/// 간격은 `started` 에 시작한 틱이 사건으로 앞당긴 틱(`prev_early`)이면 `sustain`, 아니면 `min_gap`
pub fn next_start(started: Instant, woke_at: Option<Instant>, prev_early: bool, p: Pace) -> Instant {
    let poll = started + p.tick;
    let gap = if prev_early { p.sustain } else { p.min_gap };
    match woke_at {
        None => poll,
        Some(w) => (w + p.gather).max(started + gap).min(poll),
    }
}

/// 수집 루프를 깨우는 깃발 — 감시 스레드가 [`Wake::poke`], 수집 스레드가 [`Wake::wait_next`]
#[derive(Default)]
pub struct Wake {
    /// 아직 틱이 받지 않은 첫 사건의 때
    woke_at: Mutex<Option<Instant>>,
    cv: Condvar,
}

impl Wake {
    pub fn new() -> Arc<Wake> {
        Arc::new(Wake::default())
    }

    fn state(&self) -> MutexGuard<'_, Option<Instant>> {
        self.woke_at.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 사건이 왔다 — 이미 깃발이 서 있으면 첫 사건의 때를 그대로 둔다(모으기는 첫 사건부터 잰다)
    pub fn poke(&self) {
        let mut g = self.state();
        if g.is_none() {
            *g = Some(Instant::now());
        }
        self.cv.notify_one();
    }

    /// `started` 에 시작한 틱 다음 틱까지 기다린다(`prev_early` = 그 틱이 사건으로 앞당긴 틱이었나).
    /// 틱 도중 온 사건도 깃발로 남아 있어 잃지 않는다. 돌아갈 때 깃발을 거둔다 — 다음 틱이 전체를 훑으니
    /// 그 전의 사건은 모두 받은 셈이다. 돌려줌: 폴링 때보다 앞당겨 돌아갔나(다음 부를 때의 `prev_early`)
    pub fn wait_next(&self, started: Instant, prev_early: bool, p: Pace) -> bool {
        let mut g = self.state();
        loop {
            let due = next_start(started, *g, prev_early, p);
            let now = Instant::now();
            if now >= due {
                let early = g.take().is_some() && due < started + p.tick;
                return early;
            }
            g = match self.cv.wait_timeout(g, due - now) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
    }
}

/// 감시할 기록 폴더 — 수집기가 훑는 곳(`Ingestor::scan_transcripts` · `scan_codex`)과 같은 함수로 정한다
pub fn roots() -> Vec<PathBuf> {
    vec![crate::paths::projects_dir(), crate::paths::codex_sessions_dir()]
}

/// 이 사건이 수집 틱을 깨워야 하나 — 읽기·지우기는 아니다. 다시 훑으라는 표시는 늘 깨운다
pub fn wakes(ev: &notify::Event) -> bool {
    ev.need_rescan() || !matches!(ev.kind, notify::EventKind::Access(_) | notify::EventKind::Remove(_))
}

/// 감시 사건 처리기 — 깰 사건이거나 감시 오류면 깃발을 세운다(오류는 한 번 훑게 할 뿐, 감시는 그대로 둔다)
pub fn handler(wake: Arc<Wake>) -> impl FnMut(notify::Result<notify::Event>) + Send + 'static {
    move |res| match res {
        Ok(ev) if !wakes(&ev) => {}
        _ => wake.poke(),
    }
}

/// 폴더를 감시에 더하는 쪽(시험에서는 가짜)
pub trait AddRoot {
    fn add(&mut self, root: &Path) -> Result<(), String>;
}

impl AddRoot for notify::RecommendedWatcher {
    fn add(&mut self, root: &Path) -> Result<(), String> {
        notify::Watcher::watch(self, root, notify::RecursiveMode::Recursive).map_err(|e| kind_only(&e))
    }
}

/// 이 플랫폼의 감시기를 만든다(macOS FSEvents · Windows ReadDirectoryChangesW · Linux inotify)
pub fn recommended(wake: Arc<Wake>) -> Result<notify::RecommendedWatcher, String> {
    notify::recommended_watcher(handler(wake)).map_err(|e| kind_only(&e))
}

/// 오류 종류만(경로를 로그에 남기지 않는다)
fn kind_only(e: &notify::Error) -> String {
    match &e.kind {
        notify::ErrorKind::Io(io) => format!("입출력 {:?}", io.kind()),
        notify::ErrorKind::PathNotFound => "폴더 없음".into(),
        notify::ErrorKind::MaxFilesWatch => "감시 한도 초과".into(),
        notify::ErrorKind::WatchNotFound => "감시 없음".into(),
        notify::ErrorKind::InvalidConfig(_) => "설정 오류".into(),
        notify::ErrorKind::Generic(_) => "기타".into(),
    }
}

/// 감시기와 감시 중인 폴더 — 수집 스레드가 갖고 틱마다 [`Watch::ensure`] 를 부른다(시도는 `RETRY` 에 한 번)
pub struct Watch<W> {
    watcher: Option<W>,
    on: Vec<PathBuf>,
    next_try: Option<Instant>,
    fails: u32,
}

impl<W> Default for Watch<W> {
    fn default() -> Self {
        Watch { watcher: None, on: Vec::new(), next_try: None, fails: 0 }
    }
}

impl<W: AddRoot> Watch<W> {
    /// 감시 중인 폴더 수(시험용)
    #[cfg(test)]
    pub fn watching(&self) -> usize {
        self.on.len()
    }

    /// 감시기를 갖추고(없으면 `make`) 아직 감시하지 않는 있는 폴더를 더한다. 모두 감시 중이면 아무것도 하지 않는다.
    /// 실패해도 앱은 그대로(폴링) — 다음 시도는 `RETRY` 뒤. 로그는 첫 실패와 그 뒤 20번째마다
    pub fn ensure(&mut self, now: Instant, roots: &[PathBuf], make: impl FnOnce() -> Result<W, String>) {
        if self.next_try.is_some_and(|t| now < t) {
            return;
        }
        let pending: Vec<&PathBuf> = roots.iter().filter(|r| !self.on.contains(r)).collect();
        if pending.is_empty() {
            return;
        }
        self.next_try = Some(now + RETRY);
        if self.watcher.is_none() {
            match make() {
                Ok(w) => self.watcher = Some(w),
                Err(e) => return self.fail("감시를 만들지 못함", &e),
            }
        }
        let Some(w) = self.watcher.as_mut() else { return };
        let mut errs = Vec::new();
        for r in pending {
            // 아직 없는 폴더(그 도구를 아직 안 씀)는 다음 시도에 — 실패로 치지 않는다
            if !r.is_dir() {
                continue;
            }
            match w.add(r) {
                Ok(()) => self.on.push(r.clone()),
                Err(e) => errs.push(e),
            }
        }
        if let Some(e) = errs.first() {
            self.fail("폴더 감시를 더하지 못함", e);
        }
    }

    fn fail(&mut self, what: &str, e: &str) {
        self.fails += 1;
        if self.fails == 1 || self.fails.is_multiple_of(20) {
            eprintln!("[watch] {what}({e}) — 1.5초 폴링으로 계속 모은다({}번째 · {}초 뒤 다시)", self.fails, RETRY.as_secs());
        }
    }
}

#[cfg(test)]
#[path = "fswatch_tests.rs"]
mod tests;
