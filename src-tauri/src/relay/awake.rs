//! 폰 연결이 켜져 있는 동안 macOS 의 App Nap 을 막는다.
//!
//! 화면이 꺼지거나 잠기면 이 앱의 창이 모두 가려져 macOS 가 앱을 App Nap 으로 재운다. 시스템 기록(`runningboardd` 의
//! "AppNap adapter assertion")에서 잠금 1분쯤 뒤 `com.apple.appnap` 의 보호(`PreventTimerThrottleTier0` · `PreventBackgroundSockets` ·
//! `PreventSuppressedCPU` · `PreventLowPriorirtyCPU` · `PreventDiskThrottle`)가 빠지고, 잠금을 풀면 되돌아오는 것을 확인했다. 재워진 동안에는
//! 연결 스레드의 타이머가 뒤로 몰리고 소켓이 배경 등급으로 내려가 ping·응답이 늦어진다 — 중계가 무응답(75초)으로 끊기거나 폰의 요청·
//! 직접 연결 시도가 시간 초과로 실패한다(잠금 중 중계 무응답 끊김·잠금 직후 직접 연결 실패가 진단 기록에 남았다).
//!
//! 그래서 폰 연결(`relay.enabled`)이 켜져 있는 동안 `-[NSProcessInfo beginActivityWithOptions:reason:]` 의
//! `NSActivityUserInitiatedAllowingIdleSystemSleep` 으로 **App Nap 만** 막는다. 시스템 잠자기·화면 끄기·화면 잠금은 이 활동이 막지 않는다
//! (그 옵션은 잠자기 금지 비트를 뺀 것 — 전원 단언도 만들지 않는다). 폰 연결을 끄면 놓는다. macOS 밖에서는 아무것도 하지 않는다
//! (Windows 에는 App Nap 이 없다).

/// `NSActivityUserInitiatedAllowingIdleSystemSleep` = `(0x00FFFFFF | NSActivityIdleSystemSleepDisabled) & !NSActivityIdleSystemSleepDisabled`
/// (`NSActivityIdleSystemSleepDisabled` = 1 << 20). Foundation 의 값(0xEFFFFF)과 같아야 한다 — 시험이 본다
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const ACTIVITY_OPTIONS: u64 = 0x00FF_FFFF & !(1u64 << 20);

/// 시스템 진단(활동 목록)에 보이는 사유 — 내용 없음
#[cfg(target_os = "macos")]
const REASON: &std::ffi::CStr = c"Conoti AI phone connection";

/// 진단 기록 문구(`relay.log`) — 바뀔 때만 한 줄
pub const HELD: &str = "App Nap 막음(폰 연결 켬 — 화면이 꺼지거나 잠겨도 연결 유지)";
pub const RELEASED: &str = "App Nap 막기 풂(폰 연결 끔)";
pub const FAILED: &str = "App Nap 막기 실패 — 화면이 꺼지거나 잠기면 폰 연결이 늦어지거나 끊길 수 있음";

/// App Nap 을 막는 OS 호출. 시험은 가짜를 넣는다
pub trait Hold {
    type Token;
    /// 이 OS 에 App Nap 이 있나 — 없으면 켜도 부르지 않고 기록도 남기지 않는다
    fn supported(&self) -> bool;
    /// 막기 시작 — 못 하면 None
    fn begin(&self) -> Option<Self::Token>;
    fn end(&self, token: Self::Token);
}

/// 이 OS 의 실제 호출(macOS 밖에서는 늘 None — 아무것도 하지 않는다)
#[derive(Default)]
pub struct Os;

#[cfg(target_os = "macos")]
impl Hold for Os {
    type Token = objc2::rc::Retained<objc2::runtime::AnyObject>;

    fn supported(&self) -> bool {
        true
    }

    fn begin(&self) -> Option<Self::Token> {
        use objc2::runtime::{AnyClass, AnyObject};
        let pi = AnyClass::get(c"NSProcessInfo")?;
        let ns = AnyClass::get(c"NSString")?;
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: `+[NSProcessInfo processInfo]` 은 공유 객체(+0)를, `+[NSString stringWithUTF8String:]` 은 NUL 로 끝나는 UTF-8 에서
            // 자동 해제 문자열(+0)을 돌려준다 — 둘 다 이 풀 안에서만 쓴다. `beginActivityWithOptions:reason:` 의 꼴은
            // `- (id<NSObject>)beginActivityWithOptions:(NSActivityOptions)options reason:(NSString *)reason`(NSActivityOptions = uint64_t)이고
            // 돌려받은 토큰은 `Retained` 가 붙잡는다(끝낼 때까지 살아 있어야 한다)
            unsafe {
                let info: *mut AnyObject = objc2::msg_send![pi, processInfo];
                if info.is_null() {
                    return None;
                }
                let reason: *mut AnyObject = objc2::msg_send![ns, stringWithUTF8String: REASON.as_ptr()];
                if reason.is_null() {
                    return None;
                }
                objc2::msg_send![info, beginActivityWithOptions: ACTIVITY_OPTIONS, reason: reason]
            }
        })
    }

    fn end(&self, token: Self::Token) {
        use objc2::runtime::{AnyClass, AnyObject};
        let Some(pi) = AnyClass::get(c"NSProcessInfo") else { return };
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: `- (void)endActivity:(id<NSObject>)activity` — begin 이 준 토큰을 그대로 한 번 넘긴다. NSProcessInfo 는 스레드에 안전하다
            unsafe {
                let info: *mut AnyObject = objc2::msg_send![pi, processInfo];
                if !info.is_null() {
                    let _: () = objc2::msg_send![info, endActivity: &*token];
                }
            }
        });
    }
}

#[cfg(not(target_os = "macos"))]
impl Hold for Os {
    type Token = ();

    fn supported(&self) -> bool {
        false
    }

    fn begin(&self) -> Option<()> {
        None
    }

    fn end(&self, _token: ()) {}
}

/// 폰 연결 스레드가 쥐는 App Nap 막기. 원하는 상태가 바뀔 때만 OS 를 부른다(연결 스레드는 1초마다 같은 값을 넣는다).
/// 막기에 실패해도 같은 상태로는 다시 부르지 않는다 — 껐다 켜면 다시 해 본다. 스레드가 끝나면(Drop) 놓는다
pub struct Keeper<H: Hold = Os> {
    hold: H,
    token: Option<H::Token>,
    want: Option<bool>,
}

impl Default for Keeper<Os> {
    fn default() -> Self {
        Keeper::with(Os)
    }
}

impl<H: Hold> Keeper<H> {
    pub fn with(hold: H) -> Self {
        Keeper { hold, token: None, want: None }
    }

    /// 폰 연결이 켜져 있나(`on`)에 맞춘다. 바뀌었으면 진단 기록 한 줄을 돌려준다(처음부터 꺼져 있으면 없음).
    /// macOS 밖에서는 켜도 아무 일도 없고 기록도 없다
    pub fn set(&mut self, on: bool) -> Option<&'static str> {
        if self.want == Some(on) {
            return None;
        }
        self.want = Some(on);
        if on {
            if !self.hold.supported() {
                return None;
            }
            self.token = self.hold.begin();
            return Some(if self.token.is_some() { HELD } else { FAILED });
        }
        let t = self.token.take()?;
        self.hold.end(t);
        Some(RELEASED)
    }

    /// 지금 막고 있나(시험용)
    #[cfg(test)]
    pub fn held(&self) -> bool {
        self.token.is_some()
    }
}

impl<H: Hold> Drop for Keeper<H> {
    fn drop(&mut self) {
        if let Some(t) = self.token.take() {
            self.hold.end(t);
        }
    }
}

#[cfg(test)]
#[path = "awake_tests.rs"]
mod tests;
