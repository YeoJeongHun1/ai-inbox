//! macOS M1 — 옛 자동 시작 항목(`~/Library/LaunchAgents/<이름>.plist`)을 사용자가 시스템 설정 → 일반 → 로그인 항목에서 껐는지 묻는다
//! (`rename.rs` 의 `#[cfg(target_os = "macos")] mod mac`).
//!
//! ServiceManagement 의 `+[SMAppService statusForLegacyURL:]`(macOS 13+) — Apple 헤더: 앱 번들 밖 레거시 에이전트를 쓰는 앱이
//! "사용자가 그 에이전트를 끈 것을 알 수 있게" 둔 API. 사용자가 허용을 거두면 "승인 필요"(2)를 돌려준다. 읽기만 하고 아무것도 바꾸지 않는다.
//! 클래스가 없으면(macOS 12 이하 — 그 판의 로그인 항목에는 에이전트를 끄는 스위치가 없다) None.

use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use objc2::runtime::{AnyClass, AnyObject};

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(alloc: *const c_void, buffer: *const u8, len: isize, is_dir: u8) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

/// 로그인 항목 상태 — 0 등록 안 됨 · 1 켜짐 · 2 승인 필요(사용자가 끔) · 3 찾을 수 없음. 클래스가 없거나 경로를 URL 로 못 만들면 None
pub fn legacy_status(plist: &Path) -> Option<isize> {
    let class = AnyClass::get(c"SMAppService")?;
    let bytes = plist.as_os_str().as_bytes();
    let len = isize::try_from(bytes.len()).ok()?;
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: CF 함수에 길이와 함께 바이트를 넘긴다(NUL 불필요). 돌려받은 CFURL 은 NSURL 과 같은 객체(toll-free bridge)라 그대로 넘기고,
        // 만든 쪽이 한 번 놓는다. statusForLegacyURL: 의 꼴은 `+ (NSInteger)statusForLegacyURL:(NSURL *)` — 반환은 정수 하나
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), len, 0);
            if url.is_null() {
                return None;
            }
            let status: isize = objc2::msg_send![class, statusForLegacyURL: url.cast::<AnyObject>()];
            CFRelease(url);
            Some(status)
        }
    })
}
