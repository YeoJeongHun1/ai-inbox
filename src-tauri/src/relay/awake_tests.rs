//! App Nap 막기(`awake.rs`) — 바뀔 때만 부르기 · 실패 뒤 되풀이하지 않기 · 끌 때·스레드가 끝날 때 놓기 · macOS 실제 호출

use std::cell::Cell;
use std::rc::Rc;

use super::*;

/// 가짜 OS — 시작·끝 횟수를 센다. `ok` 가 거짓이면 시작에 실패한다
#[derive(Clone, Default)]
struct Fake {
    begun: Rc<Cell<u32>>,
    ended: Rc<Cell<u32>>,
    fail: Rc<Cell<bool>>,
    unsupported: bool,
}

impl Hold for Fake {
    type Token = u32;

    fn supported(&self) -> bool {
        !self.unsupported
    }

    fn begin(&self) -> Option<u32> {
        if self.fail.get() {
            return None;
        }
        self.begun.set(self.begun.get() + 1);
        Some(self.begun.get())
    }

    fn end(&self, _token: u32) {
        self.ended.set(self.ended.get() + 1);
    }
}

#[test]
fn options_match_foundation_value() {
    // NSActivityUserInitiatedAllowingIdleSystemSleep — Foundation 이 주는 값(0xEFFFFF = 15728639). 잠자기 금지 비트(1<<20)는 없고
    // 화면 잠자기 금지 비트(1<<40)·지연 민감 비트(0xFF00000000)도 없다 — App Nap 만 막는다
    assert_eq!(ACTIVITY_OPTIONS, 0x00EF_FFFF);
    assert_eq!(ACTIVITY_OPTIONS, 15_728_639);
    assert_eq!(ACTIVITY_OPTIONS & (1 << 20), 0);
    assert_eq!(ACTIVITY_OPTIONS & (1 << 40), 0);
    assert_eq!(ACTIVITY_OPTIONS & 0xFF_0000_0000, 0);
}

#[test]
fn off_from_start_does_nothing() {
    let f = Fake::default();
    let mut k = Keeper::with(f.clone());
    assert_eq!(k.set(false), None);
    assert_eq!(k.set(false), None);
    assert!(!k.held());
    drop(k);
    assert_eq!((f.begun.get(), f.ended.get()), (0, 0));
}

#[test]
fn on_holds_once_then_off_releases() {
    let f = Fake::default();
    let mut k = Keeper::with(f.clone());
    assert_eq!(k.set(true), Some(HELD));
    assert!(k.held());
    // 연결 스레드는 1초마다 같은 값을 넣는다 — 다시 부르지 않는다
    for _ in 0..5 {
        assert_eq!(k.set(true), None);
    }
    assert_eq!(f.begun.get(), 1);
    assert_eq!(k.set(false), Some(RELEASED));
    assert!(!k.held());
    assert_eq!(k.set(false), None);
    assert_eq!((f.begun.get(), f.ended.get()), (1, 1));
    // 다시 켜면 다시 막는다
    assert_eq!(k.set(true), Some(HELD));
    assert_eq!(f.begun.get(), 2);
}

#[test]
fn failure_is_reported_once_and_retried_after_toggle() {
    let f = Fake::default();
    f.fail.set(true);
    let mut k = Keeper::with(f.clone());
    assert_eq!(k.set(true), Some(FAILED));
    assert!(!k.held());
    assert_eq!(k.set(true), None, "실패한 뒤 같은 상태로 되풀이해 기록하지 않는다");
    // 끌 때는 놓을 것이 없어 기록도 없다
    assert_eq!(k.set(false), None);
    assert_eq!(f.ended.get(), 0);
    f.fail.set(false);
    assert_eq!(k.set(true), Some(HELD));
    assert!(k.held());
}

#[test]
fn drop_releases_held_activity() {
    let f = Fake::default();
    {
        let mut k = Keeper::with(f.clone());
        k.set(true);
        assert!(k.held());
    }
    assert_eq!((f.begun.get(), f.ended.get()), (1, 1));
}

#[test]
fn unsupported_os_never_calls_or_logs() {
    let f = Fake { unsupported: true, ..Fake::default() };
    let mut k = Keeper::with(f.clone());
    assert_eq!(k.set(true), None);
    assert_eq!(k.set(false), None);
    assert!(!k.held());
    assert_eq!((f.begun.get(), f.ended.get()), (0, 0));
}

/// 실제 OS 호출 — macOS 에서는 토큰을 받고 놓을 수 있어야 하고, 그 밖에서는 아무것도 하지 않는다
#[test]
fn real_os_keeper() {
    let mut k = Keeper::default();
    if cfg!(target_os = "macos") {
        assert_eq!(k.set(true), Some(HELD), "NSProcessInfo 활동을 시작하지 못했다");
        assert!(k.held());
        assert_eq!(k.set(false), Some(RELEASED));
        assert!(!k.held());
        // 다시 켠 채로 버려도(스레드 끝) Drop 이 놓는다. 메시지 인자 꼴은 여기서 검증되지 않는다 — 의존성이 objc2 의
        // `disable-encoding-assertions` 를 켠다(옵션 값은 `options_match_foundation_value` 가 Foundation 값과 대조)
        assert_eq!(k.set(true), Some(HELD));
    } else {
        assert_eq!(k.set(true), None);
        assert!(!k.held());
    }
}
