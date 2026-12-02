//! OS 알림을 누르면 그 세션 열기.
//!
//! **알림 클릭 콜백이 없다**: `tauri-plugin-notification` 2.4 의 데스크톱 구현은 `notify-rust` 의 `show()` 결과를 버리고
//! (macOS 판은 클릭 기다리기가 주석으로 꺼져 있고, Windows 판은 활성화 처리기를 달지 않는다) 화면에 클릭을 알릴 길이 없다.
//! 그래서 대안으로 간다 — 세션에 관한 알림을 띄울 때 그 세션을 기억해 두고, [`JUMP_WINDOW_MS`] 안에 앱이 앞으로 오면
//! (메인 창 초점 · macOS Dock 다시 열기 · Windows 두 번째 실행이 창을 띄움) 화면에 `notice-open` 을 보내 그 세션을 연다.
//! - 알림을 눌러 앱이 앞으로 온 것과 사용자가 직접 앱으로 돌아온 것은 가를 수 없다. 둘 다 "방금 알린 세션"을 연다.
//!   다만 화면이 한 번 더 거른다(`src/noticePolicy.ts`): 지금 세션에 쓰던 초안이 있거나 방금(5초 안) 세션을 직접 골랐으면
//!   옮기지 않고 목록에서 그 세션을 잠깐 표시만 한다. 설정 [`SETTING`](기본 켬)을 끄면 늘 표시만 — 이벤트의 `auto` 로 알린다.
//! - 한 번 쓰면 지운다(다음 초점에서 다시 옮기지 않는다). 세션이 없는 알림(1회성·정리·기기)은 기억을 지운다 — 그 알림을 눌렀는데
//!   앞의 세션으로 가지 않게.
//! - 알림을 띄울 때 이미 창에 초점이 있으면(앱 안 창이 카드를 가린 경우) 기억하지 않는다 — 눌러도 초점 이벤트가 오지 않고,
//!   한참 뒤 다른 일로 앱에 돌아왔을 때 엉뚱하게 옮기게 된다.

use std::sync::Mutex;

use rusqlite::Connection;
use tauri::{AppHandle, Emitter, Manager};

/// 알림 뒤 이 시간 안에 앱이 앞으로 와야 옮긴다(배너가 떠 있는 몇 초 + 알림 센터에서 바로 누르는 경우)
pub const JUMP_WINDOW_MS: i64 = 30_000;

/// 화면 이벤트 이름
pub const EVENT: &str = "notice-open";

/// 설정 키 — 1(기본) 알림 뒤 돌아오면 그 세션으로 옮김 · 0 옮기지 않고 목록에서 표시만
pub const SETTING: &str = "notice_jump";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Target {
    pub session_id: String,
    pub turn_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    target: Target,
    at_ms: i64,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// 화면에 보내는 값 — 대상 + 옮겨도 되는지(설정). `session_id`·`turn_id` 는 그대로, `auto` 만 더했다
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Open {
    #[serde(flatten)]
    pub target: Target,
    pub auto: bool,
}

/// 설정값(저장값 없으면 켬)
pub fn auto_enabled(conn: &Connection) -> bool {
    crate::db::setting_i64(conn, SETTING, 1) != 0
}

/// 기억할지 — 세션 ID 꼴이 맞고, 알림을 띄울 때 창에 초점이 없을 때만
pub fn should_remember(session_id: &str, focused: bool) -> bool {
    !focused && crate::channel::valid_session_id(session_id)
}

/// 기다리던 것이 아직 신선하면 꺼낸다 — 꺼내면 비운다. 오래됐거나 시각이 거꾸로면 버린다
pub fn take_fresh(slot: &mut Option<Pending>, now_ms: i64, window_ms: i64) -> Option<Target> {
    let p = slot.take()?;
    let age = now_ms - p.at_ms;
    (0..=window_ms).contains(&age).then_some(p.target)
}

pub fn put(slot: &mut Option<Pending>, session_id: &str, turn_id: Option<i64>, at_ms: i64) {
    *slot = Some(Pending { target: Target { session_id: session_id.to_string(), turn_id }, at_ms });
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn main_focused(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false))
}

/// 세션에 관한 OS 알림을 띄우기 직전에 부른다
pub fn note(app: &AppHandle, session_id: &str, turn_id: Option<i64>) {
    let mut slot = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if should_remember(session_id, main_focused(app)) {
        put(&mut slot, session_id, turn_id, now_ms());
    } else {
        *slot = None;
    }
}

/// 세션이 없는 알림을 띄울 때 — 앞의 기억을 지운다
pub fn forget() {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// 앱이 앞으로 왔다(창 초점 · Dock 다시 열기) — 신선한 기억이 있으면 화면에 그 세션을 열라고 알린다
pub fn on_activate(app: &AppHandle) {
    let target = take_fresh(&mut PENDING.lock().unwrap_or_else(|e| e.into_inner()), now_ms(), JUMP_WINDOW_MS);
    if let Some(t) = target {
        // 설정을 못 읽으면 기본(켬)
        let auto = app.state::<crate::AppState>().conn.lock().map(|c| auto_enabled(&c)).unwrap_or(true);
        let _ = app.emit(EVENT, Open { target: t, auto });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "5c5c5c5c-0000-4000-8000-000000000001";

    #[test]
    fn fresh_target_is_taken_once() {
        let mut slot = None;
        put(&mut slot, SID, Some(7), 1_000);
        assert_eq!(take_fresh(&mut slot, 1_000 + JUMP_WINDOW_MS, JUMP_WINDOW_MS), Some(Target { session_id: SID.into(), turn_id: Some(7) }));
        assert_eq!(take_fresh(&mut slot, 1_001, JUMP_WINDOW_MS), None, "한 번 쓰면 지운다");
    }

    #[test]
    fn stale_or_backwards_target_is_dropped() {
        let mut slot = None;
        put(&mut slot, SID, None, 1_000);
        assert_eq!(take_fresh(&mut slot, 1_001 + JUMP_WINDOW_MS, JUMP_WINDOW_MS), None, "창을 넘기면 옮기지 않는다");
        assert!(slot.is_none(), "오래된 것도 버린다");
        put(&mut slot, SID, None, 5_000);
        assert_eq!(take_fresh(&mut slot, 4_999, JUMP_WINDOW_MS), None, "시계가 거꾸로 가면 옮기지 않는다");
    }

    #[test]
    fn latest_notice_wins() {
        let mut slot = None;
        put(&mut slot, SID, Some(1), 1_000);
        put(&mut slot, "5c5c5c5c-0000-4000-8000-000000000002", Some(2), 2_000);
        assert_eq!(take_fresh(&mut slot, 2_500, JUMP_WINDOW_MS).map(|t| t.turn_id), Some(Some(2)));
    }

    #[test]
    fn event_keeps_target_fields_and_adds_auto() {
        let v = serde_json::to_value(Open { target: Target { session_id: SID.into(), turn_id: Some(3) }, auto: false }).unwrap();
        assert_eq!(v, serde_json::json!({ "session_id": SID, "turn_id": 3, "auto": false }));
        let v = serde_json::to_value(Open { target: Target { session_id: SID.into(), turn_id: None }, auto: true }).unwrap();
        assert_eq!(v, serde_json::json!({ "session_id": SID, "turn_id": null, "auto": true }));
    }

    #[test]
    fn setting_defaults_on_and_can_be_turned_off() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        assert!(auto_enabled(&c), "저장값이 없으면 켬");
        crate::db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
        assert!(!auto_enabled(&c));
        crate::db::set_meta(&c, &format!("setting.{SETTING}"), "1").unwrap();
        assert!(auto_enabled(&c));
    }

    #[test]
    fn remember_only_when_unfocused_and_valid() {
        assert!(should_remember(SID, false));
        assert!(!should_remember(SID, true), "초점이 있으면 눌러도 초점 이벤트가 오지 않는다");
        assert!(!should_remember("../etc", false), "세션 ID 꼴이 아니면 기억하지 않는다");
        assert!(!should_remember("", false));
    }
}
