//! 기록 폴더 감시(`fswatch.rs`) 시험 — 틱 간격 규칙 · 깃발 · 사건 거르기 · 감시 갖추기(가짜·실제 감시기)

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const P: Pace = Pace { tick: Duration::from_millis(1500), min_gap: MIN_GAP, sustain: SUSTAIN_GAP, gather: GATHER };

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn next_start_without_events_is_the_polling_tick() {
    let s = Instant::now();
    assert_eq!(next_start(s, None, false, P), s + ms(1500));
    assert_eq!(next_start(s, None, true, P), s + ms(1500));
}

#[test]
fn next_start_waits_gather_after_the_first_event_and_keeps_the_min_gap() {
    let s = Instant::now();
    // 틱이 끝나고 한참 뒤의 사건 — 모으기 30ms 뒤
    assert_eq!(next_start(s, Some(s + ms(700)), false, P), s + ms(730));
    // 틱 시작 직후의 사건 — 최소 간격 100ms 가 이긴다
    assert_eq!(next_start(s, Some(s + ms(10)), false, P), s + ms(100));
    // 틱 도중(시작 전) 서 있던 깃발도 최소 간격을 지킨다
    assert_eq!(next_start(s, Some(s - ms(5)), false, P), s + ms(100));
    // 폴링 틱보다 늦어지지 않는다
    assert_eq!(next_start(s, Some(s + ms(1490)), false, P), s + ms(1500));
}

#[test]
fn polling_only_pace_ignores_events() {
    let s = Instant::now();
    let p = Pace::polling_only(ms(1500));
    assert_eq!(next_start(s, Some(s + ms(10)), false, p), s + ms(1500));
    assert_eq!(next_start(s, Some(s + ms(10)), true, p), s + ms(1500));
}

#[test]
fn an_early_tick_right_after_an_early_tick_waits_the_sustain_gap() {
    let s = Instant::now();
    // 방금 돈 틱도 앞당긴 틱 — 이어지는 사건은 750ms 뒤에 모은다(쉬지 않는 기록에 줄마다 훑지 않게)
    assert_eq!(next_start(s, Some(s + ms(10)), true, P), s + ms(750));
    // 그 틱 뒤 한참 지나 온 사건은 모으기만 기다린다(조용하던 끝의 첫 사건은 여전히 빠르다)
    assert_eq!(next_start(s, Some(s + ms(1000)), true, P), s + ms(1030));
    assert!(MIN_GAP < SUSTAIN_GAP && SUSTAIN_GAP < ms(1500));
    assert_eq!(Pace::watching(ms(1500)).min_gap, MIN_GAP);
    assert_eq!(Pace::watching(ms(1500)).sustain, SUSTAIN_GAP);
}

#[test]
fn wait_next_returns_at_the_tick_without_events() {
    let w = Wake::new();
    let p = Pace { tick: ms(60), min_gap: ms(20), sustain: ms(40), gather: ms(5) };
    let s = Instant::now();
    assert!(!w.wait_next(s, false, p), "사건 없음");
    assert!(s.elapsed() >= ms(60));
}

#[test]
fn a_poke_during_the_wait_wakes_early() {
    let w = Wake::new();
    let p = Pace { tick: ms(5_000), min_gap: ms(20), sustain: ms(20), gather: ms(10) };
    let w2 = w.clone();
    let s = Instant::now();
    let t = std::thread::spawn(move || {
        std::thread::sleep(ms(50));
        w2.poke();
    });
    assert!(w.wait_next(s, false, p), "사건으로 깼다");
    let took = s.elapsed();
    t.join().unwrap();
    assert!(took >= ms(60) && took < ms(2_000), "사건(50ms)+모으기(10ms) 뒤, 폴링(5s) 전 — 걸린 시간 {took:?}");
}

#[test]
fn a_poke_during_the_tick_is_not_lost_and_is_taken_once() {
    let w = Wake::new();
    let p = Pace { tick: ms(5_000), min_gap: ms(30), sustain: ms(30), gather: ms(5) };
    let s = Instant::now();
    w.poke(); // 틱이 도는 사이에 온 사건
    w.poke();
    assert!(w.wait_next(s, false, p));
    assert!(s.elapsed() >= ms(30), "최소 간격");
    // 깃발은 거뒀다 — 다음 기다림은 사건 없이 폴링 틱까지
    let p2 = Pace { tick: ms(40), ..p };
    let s2 = Instant::now();
    assert!(!w.wait_next(s2, true, p2));
    assert!(s2.elapsed() >= ms(40));
}

#[test]
fn continuous_pokes_tick_at_the_sustain_gap() {
    let w = Wake::new();
    let p = Pace { tick: ms(5_000), min_gap: ms(40), sustain: ms(100), gather: ms(5) };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (w2, stop2) = (w.clone(), stop.clone());
    let t = std::thread::spawn(move || {
        while !stop2.load(Ordering::SeqCst) {
            w2.poke();
            std::thread::sleep(ms(2));
        }
    });
    let s = Instant::now();
    let mut ticks = 0;
    let mut started = Instant::now();
    let mut early = false;
    let mut first = None;
    while s.elapsed() < ms(400) {
        early = w.wait_next(started, early, p);
        assert!(early, "쉬지 않는 사건 — 늘 폴링보다 앞당긴다");
        first.get_or_insert(s.elapsed());
        started = Instant::now();
        ticks += 1;
    }
    stop.store(true, Ordering::SeqCst);
    t.join().unwrap();
    // 첫 앞당김은 최소 간격(40ms), 그 뒤는 이어지는 간격(100ms) — 400ms 동안 4~5번(쉬지 않는 사건에도 틱이 그보다
    // 잦지 않고, 폴링 5초를 기다리지도 않는다)
    let first = first.unwrap();
    assert!(first >= ms(40) && first < ms(100), "첫 틱 {first:?}");
    assert!((3..=5).contains(&ticks), "틱 {ticks}번");
}

fn ev(kind: notify::EventKind) -> notify::Event {
    notify::Event::new(kind)
}

#[test]
fn reads_and_removes_do_not_wake_writes_and_rescans_do() {
    use notify::event::{AccessKind, CreateKind, DataChange, Flag, ModifyKind, RemoveKind, RenameMode};
    use notify::EventKind as K;
    assert!(!wakes(&ev(K::Access(AccessKind::Any))), "수집기가 읽어서 생긴 사건으로 스스로 깨지 않는다");
    assert!(!wakes(&ev(K::Remove(RemoveKind::File))));
    assert!(wakes(&ev(K::Create(CreateKind::File))));
    assert!(wakes(&ev(K::Modify(ModifyKind::Data(DataChange::Content)))));
    assert!(wakes(&ev(K::Modify(ModifyKind::Name(RenameMode::To)))));
    assert!(wakes(&ev(K::Any)), "모르는 사건은 깨운다(틱 한 번이 싸다)");
    assert!(wakes(&ev(K::Other)));
    assert!(wakes(&ev(K::Remove(RemoveKind::Any)).set_flag(Flag::Rescan)), "다시 훑으라는 표시는 늘 깨운다");
}

#[test]
fn handler_pokes_on_errors_and_wanted_events_only() {
    let w = Wake::new();
    let mut h = handler(w.clone());
    h(Ok(ev(notify::EventKind::Access(notify::event::AccessKind::Any))));
    assert!(w.state().is_none());
    h(Err(notify::Error::generic("x")));
    assert!(w.state().is_some(), "감시 오류는 한 번 훑게 한다");
    *w.state() = None;
    h(Ok(ev(notify::EventKind::Create(notify::event::CreateKind::File))));
    assert!(w.state().is_some());
}

/// 가짜 감시기 — 더한 폴더를 적고, 정한 폴더는 실패시킨다
#[derive(Default)]
struct Fake {
    added: Vec<PathBuf>,
    refuse: Vec<PathBuf>,
}
impl AddRoot for Fake {
    fn add(&mut self, root: &Path) -> Result<(), String> {
        if self.refuse.iter().any(|r| r == root) {
            return Err("감시 한도 초과".into());
        }
        self.added.push(root.to_path_buf());
        Ok(())
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-fswatch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn ensure_adds_existing_roots_and_retries_missing_ones_after_retry() {
    let base = tmp("ensure");
    let (a, b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    let roots = vec![a.clone(), b.clone()];
    let mut w: Watch<Fake> = Watch::default();
    let t0 = Instant::now();
    w.ensure(t0, &roots, || Ok(Fake::default()));
    assert_eq!(w.watching(), 1, "있는 폴더만");
    // 폴더가 생겨도 다시 해 보는 간격 전에는 손대지 않는다(틱마다 stat 하지 않게)
    std::fs::create_dir_all(&b).unwrap();
    w.ensure(t0 + ms(10), &roots, || panic!("감시기는 이미 있다"));
    assert_eq!(w.watching(), 1);
    w.ensure(t0 + RETRY, &roots, || panic!("감시기는 이미 있다"));
    assert_eq!(w.watching(), 2, "간격 뒤 새로 생긴 폴더를 더한다");
    assert_eq!(w.watcher.as_ref().unwrap().added, roots);
    // 모두 감시 중이면 아무것도 하지 않는다
    w.ensure(t0 + RETRY * 3, &roots, || panic!("부르지 않는다"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_watcher_that_cannot_be_made_leaves_polling_and_is_retried() {
    let base = tmp("make");
    std::fs::create_dir_all(&base).unwrap();
    let roots = vec![base.clone()];
    let mut w: Watch<Fake> = Watch::default();
    let t0 = Instant::now();
    let tries = AtomicUsize::new(0);
    let fail = || {
        tries.fetch_add(1, Ordering::SeqCst);
        Err::<Fake, String>("입출력 Other".into())
    };
    w.ensure(t0, &roots, fail);
    w.ensure(t0 + ms(500), &roots, fail);
    assert_eq!(tries.load(Ordering::SeqCst), 1, "간격 안에는 다시 만들지 않는다");
    assert_eq!(w.watching(), 0);
    assert!(w.watcher.is_none());
    w.ensure(t0 + RETRY, &roots, || Ok(Fake::default()));
    assert_eq!(w.watching(), 1, "간격 뒤 다시 만들어 감시한다");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_root_that_cannot_be_added_does_not_stop_the_others() {
    let base = tmp("refuse");
    let (a, b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let roots = vec![a.clone(), b.clone()];
    let mut w: Watch<Fake> = Watch::default();
    let t0 = Instant::now();
    w.ensure(t0, &roots, || Ok(Fake { refuse: vec![a.clone()], ..Fake::default() }));
    assert_eq!(w.watching(), 1);
    assert_eq!(w.watcher.as_ref().unwrap().added, vec![b.clone()]);
    w.watcher.as_mut().unwrap().refuse.clear();
    w.ensure(t0 + RETRY, &roots, || panic!("감시기는 이미 있다"));
    assert_eq!(w.watching(), 2, "실패한 폴더는 간격 뒤 다시");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn roots_follow_the_collector_paths() {
    let r = roots();
    assert_eq!(r, vec![crate::paths::projects_dir(), crate::paths::codex_sessions_dir()]);
}

/// 실제 감시기(이 플랫폼) — 하위 폴더의 기록 파일에 줄을 더하면 깃발이 선다. 없는 폴더를 더해도 죽지 않는다
#[test]
fn the_platform_watcher_wakes_on_a_transcript_append() {
    let base = tmp("real");
    let proj = base.join("projects").join("-w-proj");
    std::fs::create_dir_all(&proj).unwrap();
    let file = proj.join("s.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    let wake = Wake::new();
    let mut w: Watch<notify::RecommendedWatcher> = Watch::default();
    let roots = vec![base.join("projects"), base.join("없는 폴더")];
    let wk = wake.clone();
    w.ensure(Instant::now(), &roots, move || recommended(wk));
    assert_eq!(w.watching(), 1);
    // 감시가 자리 잡을 틈(FSEvents 는 스트림 시작 직후의 사건을 놓칠 수 있다) — 그 뒤 사건을 비우고 쓴다
    std::thread::sleep(ms(300));
    *wake.state() = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = false;
    let mut n = 0;
    while Instant::now() < deadline && !seen {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{{\"n\":{n}}}").unwrap();
        drop(f);
        n += 1;
        let p = Pace { tick: ms(500), min_gap: ms(1), sustain: ms(1), gather: ms(1) };
        seen = wake.wait_next(Instant::now(), false, p);
    }
    drop(w);
    let _ = std::fs::remove_dir_all(&base);
    assert!(seen, "기록 줄 추가로 깨어야 한다");
}
