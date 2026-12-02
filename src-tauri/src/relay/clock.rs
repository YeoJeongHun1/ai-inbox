//! 계정 연결·허가증의 시간 판정에 쓰는 시계.
//!
//! - `std::time::Instant`(macOS `CLOCK_UPTIME_RAW` · Linux `CLOCK_MONOTONIC`)는 **잠자기 동안 멈춘다** — 노트북을 덮었다 열면 10분짜리
//!   환경 토큰이 "아직 8분 안"으로 보여 서버에서 이미 만료된 토큰을 보냈다(`env_err=auth`).
//! - 그래서 세 시계를 함께 본다: 깨어 있는 동안만 가는 단조 시계(`awake` = `Instant`) · **잠자기를 포함하는** 단조 시계(`boot` —
//!   macOS `CLOCK_MONOTONIC`, Linux `CLOCK_BOOTTIME`, 그 밖(Windows 등)은 `awake` 와 같은 값 — Windows 의 `Instant`(QPC)는 잠자기도 센다) ·
//!   벽시계(`wall`).
//! - **만료·재사용**(환경 토큰 8분 · 상태 조회 60초 · 다시 묶기 10분)은 [`Stamp::elapsed`] = 셋 중 가장 많이 간 값 — 잠자기·벽시계가
//!   앞으로 튄 것은 "더 지난 것"으로(보수적), 벽시계가 뒤로 가도 단조 시계가 막는다. 잠잤으면([`Stamp::slept`]) 토큰은 쓰기 전에 새로 받는다.
//! - **잊기**(허가증 `jti`)는 반대로 벽시계와 잠자기 포함 단조 시계가 **둘 다** 지났다고 할 때만(`permit::JtiStore`).
//! - 시험은 [`FakeClock`] 으로 잠자기·시계 점프를 흉내 낸다(실제로 기다리지 않는다).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub trait Clock: Send + Sync {
    /// 깨어 있는 동안만 가는 단조 시계(ms, 기준점은 임의)
    fn awake_ms(&self) -> i64;
    /// 잠자기를 포함하는 단조 시계(ms, 기준점은 임의)
    fn boot_ms(&self) -> i64;
    /// 벽시계(Unix ms)
    fn wall_ms(&self) -> i64;
}

/// 실제 시계
pub struct SystemClock;

fn base() -> Instant {
    static B: OnceLock<Instant> = OnceLock::new();
    *B.get_or_init(Instant::now)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
const BOOT_CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC; // Darwin: 잠자기 동안에도 간다(UPTIME_RAW 는 멈춘다)
#[cfg(any(target_os = "linux", target_os = "android"))]
const BOOT_CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME; // Linux: CLOCK_MONOTONIC 은 suspend 동안 멈춘다

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android"))]
#[allow(clippy::unnecessary_cast)] // time_t·c_long 이 32비트인 대상도 있다
fn boot_now_ms() -> Option<i64> {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` 는 이 함수의 지역 변수이고 clock_gettime 은 그 안에만 쓴다
    let r = unsafe { libc::clock_gettime(BOOT_CLOCK, &mut ts) };
    (r == 0).then(|| ts.tv_sec as i64 * 1000 + ts.tv_nsec as i64 / 1_000_000)
}

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android")))]
fn boot_now_ms() -> Option<i64> {
    None
}

impl Clock for SystemClock {
    fn awake_ms(&self) -> i64 {
        base().elapsed().as_millis() as i64
    }
    fn boot_ms(&self) -> i64 {
        boot_now_ms().unwrap_or_else(|| self.awake_ms())
    }
    fn wall_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

/// 이만큼 넘게 잠자기 포함 시계(또는 벽시계)가 깨어 있는 시계보다 더 갔으면 그 사이 잠잤다(또는 벽시계가 앞으로 튀었다)고 본다
pub const SLEEP_GAP: Duration = Duration::from_secs(20);

/// 서버로 가는 다시 시도·다시 붙기·주기 일의 흔들기 폭(±%) — 여러 PC 가 같은 순간에 환경 토큰·재연결·미러를 한꺼번에 열지 않게.
/// 서버가 몰린 재연결을 감당하기 쉽게 흩는다
pub const JITTER_PCT: u64 = 20;

/// 잠자기 포함 단조 시계가 깨어 있는 시계와 따로 있나(macOS·리눅스). Windows 등은 둘이 같은 값이다(`Instant` 가 잠자기도 센다)
const SPLIT_CLOCKS: bool = cfg!(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android"));

/// 흔들기 난수원 — 실제는 OS 난수([`OsDice`]), 시험은 고정값([`FixedDice`])을 넣어 범위의 앞·뒤 끝을 본다
pub trait Dice: Send + Sync {
    /// 0..=`u64::MAX` 에서 고르게 하나
    fn roll(&self) -> u64;
}

/// OS 난수
pub struct OsDice;

impl Dice for OsDice {
    fn roll(&self) -> u64 {
        u64::from_le_bytes(super::random::<8>())
    }
}

/// 시험 난수 — 늘 같은 값([`FixedDice::LOW`] = 범위의 앞 끝, [`FixedDice::HIGH`] = 뒤 끝)
#[cfg(test)]
pub struct FixedDice(std::sync::atomic::AtomicU64);

#[cfg(test)]
impl FixedDice {
    pub const LOW: u64 = 0;
    pub const HIGH: u64 = u64::MAX;
    pub fn new(v: u64) -> std::sync::Arc<FixedDice> {
        std::sync::Arc::new(FixedDice(std::sync::atomic::AtomicU64::new(v)))
    }
    pub fn set(&self, v: u64) {
        self.0.store(v, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
impl Dice for FixedDice {
    fn roll(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// `0..=n` 안의 정수 하나 — 곱하고 밀기(`roll` 0 → 0, `u64::MAX` → n. 나머지 연산과 달리 양 끝이 고정값으로 정해진다)
fn pick(n: u64, dice: &dyn Dice) -> u64 {
    ((dice.roll() as u128 * (n as u128 + 1)) >> 64) as u64
}

fn ms_of(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128 / 4) as u64
}

/// `lo`~`hi`(둘 다 포함) 안에서 고르게(ms 단위)
pub fn uniform_by(lo: Duration, hi: Duration, dice: &dyn Dice) -> Duration {
    let (lo, hi) = (ms_of(lo), ms_of(hi));
    if hi <= lo {
        return Duration::from_millis(lo);
    }
    Duration::from_millis(lo + pick(hi - lo, dice))
}

/// `d` 를 ±`pct`% 안에서 고르게 흔든다(ms 단위). 0 은 0 그대로 — "곧바로"는 곧바로다
pub fn jitter_by(d: Duration, pct: u64, dice: &dyn Dice) -> Duration {
    let ms = ms_of(d);
    let span = (ms as u128 * pct.min(100) as u128 / 100) as u64;
    if span == 0 {
        return d;
    }
    Duration::from_millis(ms - span + pick(2 * span, dice))
}

/// [`jitter_by`] 를 OS 난수로(시험 — 코드는 난수원을 받는 `_by` 를 쓴다)
#[cfg(test)]
pub fn jitter(d: Duration, pct: u64) -> Duration {
    jitter_by(d, pct, &OsDice)
}

/// 한 때의 세 시계 값 — "그 뒤로 얼마나 지났나"를 잠자기·시계 점프에 흔들리지 않게 잰다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    awake: i64,
    boot: i64,
    wall: i64,
}

impl Stamp {
    pub fn now(c: &dyn Clock) -> Stamp {
        Stamp { awake: c.awake_ms(), boot: c.boot_ms(), wall: c.wall_ms() }
    }

    /// 지난 시간 — 세 시계 중 가장 많이 간 값(음수는 0). 만료·재사용·다시 시도 판정용(보수적)
    pub fn elapsed(&self, c: &dyn Clock) -> Duration {
        let n = Stamp::now(c);
        let ms = (n.awake - self.awake).max(n.boot - self.boot).max(n.wall - self.wall).max(0);
        Duration::from_millis(ms as u64)
    }

    /// 이 도장 뒤로 잠잤나 — 잠자기 포함 시계·벽시계가 깨어 있는 시계보다 [`SLEEP_GAP`] 넘게 더 갔다(벽시계가 앞으로 튄 것도 같이 본다)
    pub fn slept(&self, c: &dyn Clock) -> bool {
        let n = Stamp::now(c);
        let awake = n.awake - self.awake;
        (n.boot - self.boot).max(n.wall - self.wall) - awake > SLEEP_GAP.as_millis() as i64
    }

    /// 자주(1초 안쪽) 찍는 틱 사이에 잠잤나(중계 연결 스레드). 두 단조 시계가 따로 있으면 [`Stamp::slept`],
    /// 같은 값인 곳(Windows)은 틱 사이가 [`SLEEP_GAP`] 넘게 벌어졌는지로 본다(틱이 그만큼 멈췄으면 잠들었거나 이 PC 가 멈춘 것)
    pub fn woke(&self, c: &dyn Clock) -> bool {
        self.woke_by(c, SPLIT_CLOCKS)
    }

    /// [`Stamp::woke`] — `split` = 두 단조 시계가 따로 있나(시험이 두 경우를 다 본다)
    pub fn woke_by(&self, c: &dyn Clock, split: bool) -> bool {
        self.slept(c) || (!split && self.elapsed(c) > SLEEP_GAP)
    }

    /// 시험 — 이 도장을 `by` 만큼 옛날로
    #[cfg(test)]
    pub fn back(self, by: Duration) -> Stamp {
        let ms = by.as_millis() as i64;
        Stamp { awake: self.awake - ms, boot: self.boot - ms, wall: self.wall - ms }
    }
}

/// 시험 시계 — 깨어 있는 시간(`run`)·잠자기(`sleep`)·벽시계 점프(`jump_wall`)를 따로 움직인다
#[cfg(test)]
pub struct FakeClock {
    awake: std::sync::atomic::AtomicI64,
    boot: std::sync::atomic::AtomicI64,
    wall: std::sync::atomic::AtomicI64,
}

#[cfg(test)]
impl FakeClock {
    pub fn new(wall_ms: i64) -> std::sync::Arc<FakeClock> {
        use std::sync::atomic::AtomicI64;
        std::sync::Arc::new(FakeClock { awake: AtomicI64::new(1_000_000), boot: AtomicI64::new(5_000_000), wall: AtomicI64::new(wall_ms) })
    }
    /// 깨어 있는 채로 `ms` (세 시계 모두)
    pub fn run(&self, ms: i64) {
        use std::sync::atomic::Ordering::SeqCst;
        self.awake.fetch_add(ms, SeqCst);
        self.boot.fetch_add(ms, SeqCst);
        self.wall.fetch_add(ms, SeqCst);
    }
    /// 잠자기 `ms` — 잠자기 포함 시계와 벽시계만 간다(`Instant` 는 멈춘다)
    pub fn sleep(&self, ms: i64) {
        use std::sync::atomic::Ordering::SeqCst;
        self.boot.fetch_add(ms, SeqCst);
        self.wall.fetch_add(ms, SeqCst);
    }
    /// 벽시계만 앞(+)·뒤(−)로
    pub fn jump_wall(&self, ms: i64) {
        self.wall.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
impl Clock for FakeClock {
    fn awake_ms(&self) -> i64 {
        self.awake.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn boot_ms(&self) -> i64 {
        self.boot.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn wall_ms(&self) -> i64 {
        self.wall.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_counts_sleep_and_resists_wall_jumps() {
        let c = FakeClock::new(1_800_000_000_000);
        let t = Stamp::now(&*c);
        c.run(60_000);
        assert_eq!(t.elapsed(&*c), Duration::from_secs(60));
        assert!(!t.slept(&*c));
        // 잠자기 2시간 — Instant 로는 1분, 실제로는 2시간 1분
        c.sleep(7_200_000);
        assert_eq!(t.elapsed(&*c), Duration::from_secs(7260));
        assert!(t.slept(&*c));
        // 벽시계가 뒤로 가도 단조 시계가 막는다
        let u = Stamp::now(&*c);
        c.jump_wall(-3_600_000);
        c.run(10_000);
        assert_eq!(u.elapsed(&*c), Duration::from_secs(10));
        assert!(!u.slept(&*c));
        // 벽시계가 앞으로 튀면 더 지난 것으로(보수적) + 잠잔 것으로
        let w = Stamp::now(&*c);
        c.jump_wall(3_600_000);
        assert_eq!(w.elapsed(&*c), Duration::from_secs(3600));
        assert!(w.slept(&*c));
        assert_eq!(Stamp::now(&*c).back(Duration::from_secs(5)).elapsed(&*c), Duration::from_secs(5));
    }

    /// 흔들기는 ±20% 안에서 실제로 흩어진다(같은 값만 나오지 않는다) · 0 은 0
    #[test]
    fn jitter_stays_within_twenty_percent_and_spreads() {
        assert_eq!(jitter(Duration::ZERO, JITTER_PCT), Duration::ZERO);
        let base = Duration::from_secs(30);
        let got: Vec<Duration> = (0..400).map(|_| jitter(base, JITTER_PCT)).collect();
        assert!(got.iter().all(|d| *d >= Duration::from_secs(24) && *d <= Duration::from_secs(36)), "{got:?}");
        let (lo, hi) = (got.iter().min().unwrap(), got.iter().max().unwrap());
        assert!(*lo < Duration::from_secs(27) && *hi > Duration::from_secs(33), "고르게 흩어진다: {lo:?}~{hi:?}");
        let ten = (0..200).map(|_| jitter(Duration::from_secs(600), JITTER_PCT)).collect::<Vec<_>>();
        assert!(ten.iter().all(|d| d.as_secs() >= 480 && d.as_secs() <= 720));
    }

    /// 난수원을 넣으면 범위의 앞·뒤 끝이 정확히 나온다 — 고르게 뽑기(1~10초·0~5초)와 흔들기(±20%) 둘 다
    #[test]
    fn fixed_dice_hits_both_ends_and_os_dice_spreads_uniformly() {
        let (lo, hi) = (FixedDice::new(FixedDice::LOW), FixedDice::new(FixedDice::HIGH));
        let (s1, s10) = (Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(uniform_by(s1, s10, &*lo), s1);
        assert_eq!(uniform_by(s1, s10, &*hi), s10);
        assert_eq!(uniform_by(Duration::ZERO, Duration::from_secs(5), &*lo), Duration::ZERO);
        assert_eq!(uniform_by(Duration::ZERO, Duration::from_secs(5), &*hi), Duration::from_secs(5));
        let mid = FixedDice::new(u64::MAX / 2);
        assert_eq!(uniform_by(s1, s10, &*mid), Duration::from_millis(5500), "가운데 값은 가운데");
        assert_eq!(uniform_by(s10, s1, &*hi), s10, "거꾸로 준 범위는 앞 값");
        assert_eq!(jitter_by(Duration::from_secs(30), JITTER_PCT, &*lo), Duration::from_secs(24));
        assert_eq!(jitter_by(Duration::from_secs(30), JITTER_PCT, &*hi), Duration::from_secs(36));
        assert_eq!(jitter_by(Duration::ZERO, JITTER_PCT, &*hi), Duration::ZERO);
        // OS 난수 — 범위 안에서 실제로 흩어진다(양 끝 근처까지)
        let got: Vec<Duration> = (0..400).map(|_| uniform_by(s1, s10, &OsDice)).collect();
        assert!(got.iter().all(|d| *d >= s1 && *d <= s10), "{got:?}");
        let (a, b) = (got.iter().min().unwrap(), got.iter().max().unwrap());
        assert!(*a < Duration::from_secs(2) && *b > Duration::from_secs(9), "고르게 흩어진다: {a:?}~{b:?}");
    }

    #[test]
    fn system_boot_clock_moves_with_awake_clock() {
        let s = SystemClock;
        let (a0, b0) = (s.awake_ms(), s.boot_ms());
        std::thread::sleep(Duration::from_millis(30));
        let (a1, b1) = (s.awake_ms(), s.boot_ms());
        assert!(a1 - a0 >= 25 && b1 - b0 >= 25, "두 단조 시계가 함께 간다: {} {}", a1 - a0, b1 - b0);
        assert!((b1 - b0) - (a1 - a0) < 1000, "깨어 있는 동안엔 차이가 거의 없다");
        let t = Stamp::now(&s);
        assert!(!t.slept(&s));
    }
}
