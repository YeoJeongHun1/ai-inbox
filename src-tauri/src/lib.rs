// 코노티 계정 로그인(선택, 0.13.0) — PC 연결(relay/account.rs)과 별개
mod account_login;
mod allow_store;
// 코노티 웹뷰 셸(선택, 0.13.0) — 로그인한 PC 에서 코노티 웹 앱을 별도 창으로(IPC 권한 0)
mod embed;
mod api;
mod archive;
mod ask_cache;
mod attach;
pub mod brand;
pub mod channel;
mod cli_prefs;
mod codex;
mod codex_bind;
mod codex_cfg;
mod conoti;
mod db;
mod deliver;
mod diag;
mod digest;
mod doc;
mod entry;
mod fswatch;
mod git;
pub mod hook;
pub mod install;
mod history;
// 작업 위임(Claude ↔ Codex) — 상태 기계·실행 · 항상 허용(메모리에만) · MCP 쪽·등록 · 분담 정책
mod delegate_auto;
mod delegate_job;
mod delegate_mcp;
mod delegate_policy;
// 이미지 위임 "항상 허용" — 메모리에만 있는 사전 허가(켜기는 메인 창 화면 명령뿐)
mod image_auto;
mod image_job;
mod llm;
mod ingest;
mod lifecycle;
// 세션 정리·전환 스킬 — 살아 있음 판정 · 이름 해석 · `ai-inbox session` 명령 · 스킬 설치
mod live;
pub mod mcp;
mod must;
mod name_match;
// 오프라인 스위치(환경변수 AI_INBOX_OFFLINE) — 바깥 연결을 시작하는 진입점이 모두 여기를 본다
mod net_gate;
mod notice_jump;
mod oneshot;
mod paths;
mod prompt;
mod prompt_always;
pub mod prompt_hook;
mod relay;
pub mod rename;
mod sched;
pub mod session_cli;
// 데스크톱 "세션 정리" — 규칙 분석·보관·하루 한 번 자동 확인(모델 호출 없음)
mod session_ctl;
// 세션 설정을 실행 중인 터미널 세션(tmux)에 바로 넣기 — `/model`·`/effort`·Shift+Tab
mod session_ide;
mod session_live;
mod session_tidy;
mod slash;
mod subagent;
pub mod skill;
// 스킬 묶음 — 설정 › 스킬 탭의 카드에서 하나씩 넣고 빼는 SKILL.md(표식·백업·남의 폴더 불간섭)
pub mod skill_pack;
// 단일 실행 — macOS·Linux 는 이 모듈(사용자 전용 폴더의 잠금·소켓), Windows 는 tauri-plugin-single-instance
#[cfg(unix)]
mod single;
mod tags;
mod terminal;
mod tray;

pub use paths::set_data_dir_override;
mod text;
mod theme_pref;
mod time;
mod turn_edits;
mod turn_stop;
mod update;
pub mod usage;
mod voice;
mod wait_cause;
pub mod wake;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::NotificationExt;

pub struct AppState {
    pub conn: Mutex<Connection>,
    pub rescan: Arc<AtomicBool>,
    /// 입력창에서 보냈다 — 전달 스레드가 기다리지 말고 바로 돈다
    pub kick: Arc<AtomicBool>,
}

const TICK: Duration = Duration::from_millis(1500);

#[derive(Clone, serde::Serialize)]
struct ChangedPayload {
    sessions: Vec<String>,
    counts: api::Counts,
    working: bool,
}

/// 화면·폰 밖에서(기록 창 등) 세션을 보관·삭제한 뒤 — 목록·배지·폰에 알린다
pub(crate) fn sessions_changed(app: &AppHandle, sessions: Vec<String>) {
    app.state::<Arc<relay::Shared>>().bump_changed();
    let counts = {
        let state = app.state::<AppState>();
        let c = state.conn.lock().map(|c| api::counts_of(&c)).unwrap_or_default();
        c
    };
    apply_badges(app, &counts);
    let _ = app.emit("inbox-changed", ChangedPayload { sessions, counts, working: false });
}

/// 메인 창 보이기 — 지금 설정(tauri.conf `visible:true`)은 처음부터 보이는 창이고, 그리기 전 바탕은 종이색(창 `backgroundColor`·
/// index.html 의 html·body)이다. 숨겨 만들면(`visible:false`) 숨긴 웹뷰에서 첫 그림·타이머가 늦어져 창이 약 0.5초 늦게 보였다
/// (2주차 화면 측정) — 그 길은 설정 한 값으로 다시 켤 수 있게 남겨 둔다: 화면이 첫 그림을 마치면 `main_ready` 로 보이고, 3초 안전장치.
/// 한 번만 — 화면을 다시 읽거나(새로고침·오류 뒤 다시 시도) 늦게 온 알림·안전장치가 사용자가 다른 앱에 있을 때 초점을 다시 빼앗지 않게
static MAIN_REVEALED: AtomicBool = AtomicBool::new(false);
/// 화면이 끝내 준비를 알리지 못해도(마운트 실패·스크립트 오류) 창이 영영 안 보이는 일이 없게 이 시간 뒤엔 그냥 보인다
const MAIN_REVEAL_FALLBACK: std::time::Duration = std::time::Duration::from_secs(3);

/// 처음 부른 쪽만 true — 그 쪽이 창을 보인다
fn take_first_reveal(flag: &AtomicBool) -> bool {
    !flag.swap(true, Ordering::SeqCst)
}

/// 창을 만든 직후 — 처음부터 보이는 창이면 이미 보인 것으로 적어 두고(뒤에 온 `main_ready` 가 초점을 빼앗지 않게) false,
/// 숨겨 만든 창이면 true(= 안전장치를 걸어야 한다)
fn needs_reveal_fallback(flag: &AtomicBool, created_visible: bool) -> bool {
    if created_visible {
        flag.store(true, Ordering::SeqCst);
    }
    !created_visible
}

fn reveal_main(app: &AppHandle) {
    if take_first_reveal(&MAIN_REVEALED) {
        show_main(app);
    }
}

/// 처음부터 보이는 창의 첫 그림 전 흰 바탕 가리기(macOS) — WKWebView 는 첫 그림 전까지 자기 바탕(흰색)을 칠한다.
/// 창 `backgroundColor` 는 NSWindow 바탕과 공개 API `underPageBackgroundColor`(wry 가 macOS 12+ 에서 이미 넣는다)만 바꿔
/// 이 흰 바탕엔 닿지 않는다(화면 실측: 첫 프레임 순백). 흰 바탕을 끄는 `drawsBackground` 는 비공개 키라(wry 도 `transparent` =
/// `macos-private-api` 기능에서만 쓴다) 쓰지 않는다. 대신 공개 NSView API `alphaValue` 로 웹뷰를 첫 그림까지 투명하게 두어
/// 창 바탕(종이색)이 보이게 하고, `main_ready`(앱 틀을 칠한 뒤) 또는 안전장치(3초)가 한 번 되돌린다.
/// alpha 는 NSView 숨김(hidden)과 달리 WebKit 이 페이지를 '안 보임'으로 다루지 않아 그리기·타이머가 늦어지지 않는다.
static MAIN_VEILED: AtomicBool = AtomicBool::new(false);

/// 처음부터 보이는 창을 macOS 에서 만들 때만 가린다(숨겨 만든 창은 창째로 기다리고, 다른 OS 는 웹뷰 바탕색이 듣는다)
fn should_veil(created_visible: bool) -> bool {
    created_visible && cfg!(target_os = "macos")
}

/// 가려 둔 웹뷰를 되돌릴 차례인가 — 처음 부른 쪽만 true
fn take_unveil(flag: &AtomicBool) -> bool {
    flag.swap(false, Ordering::SeqCst)
}

/// 메인 웹뷰(WKWebView)의 alphaValue — 공개 NSView 메서드만, 응답하는지 먼저 묻고 못 하면 아무것도 안 한다(앱이 죽지 않게)
#[cfg(target_os = "macos")]
fn set_main_webview_alpha(w: &tauri::WebviewWindow, alpha: f64) -> bool {
    w.with_webview(move |pw| {
        let view = pw.inner().cast::<objc2::runtime::AnyObject>();
        if view.is_null() {
            return;
        }
        // SAFETY: with_webview 는 메인 스레드에서 tauri 가 쥔 살아 있는 WKWebView 를 넘긴다. 부르는 것은 NSView 의 공개 메서드
        // respondsToSelector:(BOOL) · setAlphaValue:(CGFloat = f64) 뿐이다
        unsafe {
            let view = &*view;
            let ok: bool = objc2::msg_send![view, respondsToSelector: objc2::sel!(setAlphaValue:)];
            if ok {
                let _: () = objc2::msg_send![view, setAlphaValue: alpha];
            }
        }
    })
    .is_ok()
}

/// 만든 직후(같은 메인 스레드 차례 — 첫 화면이 그려지기 전) 웹뷰를 투명하게. 가렸으면 true(= 안전장치를 걸어야 한다)
fn veil_main(w: &tauri::WebviewWindow, created_visible: bool) -> bool {
    if !should_veil(created_visible) {
        return false;
    }
    MAIN_VEILED.store(true, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    let _ = set_main_webview_alpha(w, 0.0);
    #[cfg(not(target_os = "macos"))]
    let _ = w;
    true
}

fn unveil_main(app: &AppHandle) {
    if !take_unveil(&MAIN_VEILED) {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Some(w) = app.get_webview_window("main") {
        let _ = set_main_webview_alpha(&w, 1.0);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// 화면 → 첫 그림을 마쳤다(앱 틀이 보일 준비가 됐다) — 가려 둔 웹뷰를 되돌리고, 숨겨 만든 메인 창이면 보인다(처음 한 번만)
#[tauri::command]
fn main_ready(app: AppHandle) {
    unveil_main(&app);
    reveal_main(&app);
}

fn show_main(app: &AppHandle) {
    // 트레이·두 번째 실행이 먼저 보였으면 첫 그림 알림·안전장치는 다시 보이지 않는다
    MAIN_REVEALED.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// 트레이 제목(macOS 메뉴 막대 숫자)·툴팁·Dock 배지를 안 읽음 수로 맞춘다.
pub fn refresh_badges(app: &AppHandle) {
    let counts = {
        let state = app.state::<AppState>();
        let Ok(conn) = state.conn.lock() else { return };
        api::counts_of(&conn)
    };
    apply_badges(app, &counts);
    let _ = app.emit("inbox-counts", counts);
}

fn apply_badges(app: &AppHandle, c: &api::Counts) {
    update_tray(app, Some(c));
}

/// 트레이 아이콘·제목·툴팁·Dock 배지의 상태판 — 잠금 안에서는 계산만 한다(`tray::request`)
static TRAY: Mutex<tray::Board> = Mutex::new(tray::Board::new());

/// 트레이(상태 아이콘·메뉴 막대 숫자·툴팁)와 Dock 배지를 맞춘다 — 배지 수가 바뀔 때(`apply_badges`)와 수집 틱마다(폰 연결 상태는 따로
/// 알림이 없어서) **아무 스레드에서나** 부른다. 디스크·DB 를 건드리지 않고, 바뀐 것만 메인 스레드가 그린다.
///
/// 교착이 없는 이유(예전엔 TRAY 를 쥔 채 `set_icon` 이 메인 스레드를 기다렸다): 트레이 setter 는 메인 스레드 밖에서 부르면 메인 스레드를
/// 기다리고, 메인 스레드의 동기 명령(`mark_read` 등)·트레이 메뉴도 여기로 들어온다. 그래서
/// 1. 중계 상태 잠금은 읽고 바로 놓는다(TRAY 와 겹쳐 쥐지 않는다).
/// 2. TRAY 는 `tray::request` 안에서 계산하는 동안만 쥐고, 그 안에서 아무것도 부르지 않는다.
/// 3. 그리기(`paint` — setter 를 부르는 유일한 곳)는 `run_on_main_thread` 로 메인 스레드 큐에 걸기만 한다(건 쪽은 기다리지 않음,
///    메인 스레드에서 부르면 그 자리에서 돈다). 메인 스레드에서 도는 setter 는 기다림 없이 그 자리에서 끝난다.
///
/// → 잠금을 쥔 채 메인 스레드를 기다리는 스레드가 없고, 메인 스레드는 TRAY 를 계산 동안만 기다린다.
fn update_tray(app: &AppHandle, counts: Option<&api::Counts>) {
    let link = app
        .state::<Arc<relay::Shared>>()
        .status
        .lock()
        .map(|s| tray::link(&s.state, s.down_since, Instant::now()))
        .unwrap_or(tray::Link::Ok);
    let counts = counts.map(|c| tray::Counts { attention: c.attention, active: c.active, unread: c.unread, must: c.must, image: 0, auto: 0 });
    // 이미지 위임 허용 창 대기 수 · 항상 허용 표시 — 이미지 스레드가 센 값(디스크를 건드리지 않는다)
    // 작업 위임 허용 창 대기도 같은 수에 더한다(트레이 "위임 요청 대기 N")
    let auto = u16::from(image_auto::tray_mark()) | (u16::from(delegate_auto::tray_mark()) << 8);
    let image = Some((image_job::PENDING.load(Ordering::SeqCst) + delegate_job::PENDING.load(Ordering::SeqCst), auto));
    let (main, painter) = (app.clone(), app.clone());
    tray::request(&TRAY, counts, image, link, move |task| main.run_on_main_thread(task).is_ok(), move |want, shown| paint_tray(&painter, want, shown));
}

/// 메인 스레드에서만(`tray::flush`) — 바뀐 것만 그린다. 트레이가 아직 없거나 아이콘을 못 바꾸면 false(다음 갱신이 다시 건다).
fn paint_tray(app: &AppHandle, want: &tray::Look, shown: Option<&tray::Look>) -> bool {
    let Some(icon) = app.tray_by_id("main") else { return false };
    if shown.map(|s| s.state) != Some(want.state) {
        let Ok(img) = tray::image(want.state) else { return false };
        if icon.set_icon(Some(img)).is_err() {
            return false;
        }
        #[cfg(target_os = "macos")]
        let _ = icon.set_icon_as_template(true);
    }
    #[cfg(target_os = "macos")]
    if shown.map(|s| &s.title) != Some(&want.title) {
        let _ = icon.set_title(if want.title.is_empty() { None } else { Some(want.title.as_str()) });
    }
    if shown.map(|s| &s.tooltip) != Some(&want.tooltip) {
        let _ = icon.set_tooltip(Some(want.tooltip.as_str()));
    }
    #[cfg(target_os = "macos")]
    if shown.map(|s| s.badge) != Some(want.badge) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_badge_count(want.badge);
        }
    }
    // 트레이 메뉴의 이미지 요청 항목 — "🖼 이미지 요청 대기 N — 열기"(없으면 누를 수 없는 "없음")
    if shown.map(|s| &s.image_menu) != Some(&want.image_menu) {
        if let Some(item) = app.try_state::<ImageMenu>() {
            let _ = item.0.set_text(&want.image_menu.0);
            let _ = item.0.set_enabled(want.image_menu.1);
        }
    }
    // 트레이 메뉴 맨 위의 항상 허용 항목(이미지 · 작업) — 켜짐·멈춤이면 "⚠ 이미지 항상 허용 켜짐 · 무기한 · 제한 없음 — 끄기"(누르면 바로 끈다), 꺼지면 메뉴에서 뺀다
    if let Some(m) = app.try_state::<AutoMenu>() {
        for (item, want_item, shown_item) in [(&m.item, &want.auto_menu, shown.map(|s| &s.auto_menu)), (&m.task, &want.task_menu, shown.map(|s| &s.task_menu))] {
            if shown_item == Some(want_item) {
                continue;
            }
            let _ = item.set_text(&want_item.0);
            let _ = item.set_enabled(want_item.1);
            let was = shown_item.is_some_and(|s| s.1);
            if want_item.1 && !was {
                let _ = m.menu.prepend(item);
            } else if !want_item.1 && was {
                let _ = m.menu.remove(item);
            }
        }
    }
    // 창 제목 — "Conoti AI — 반드시 답해야 할 N". 창 목록·작업 표시줄·Mission Control 에서 보인다
    if shown.map(|s| &s.window) != Some(&want.window) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_title(&want.window);
        }
    }
    true
}

/// 앱 안 창(설정·폰 연결·예약 목록·허용 창 등)이 메인 화면을 가리고 있다 — 화면이 `ui_covered` 로 알린다.
/// 가린 동안은 카드·"반드시 답해야 합니다" 표시가 창 아래에 깔려 보이지 않는다
static UI_COVERED: AtomicBool = AtomicBool::new(false);

/// 화면 → 가림 상태(바뀔 때만 부른다 · 화면을 다시 읽으면 처음 값 false 를 다시 보낸다)
#[tauri::command]
fn ui_covered(covered: bool) {
    UI_COVERED.store(covered, Ordering::SeqCst);
}

/// OS 알림을 건너뛸 만큼 사용자가 카드를 보고 있나 — 창이 앞에 보이고(초점·표시) **카드를 가린 앱 안 창이 없을 때만**
fn sees_cards(focused: bool, visible: bool, covered: bool) -> bool {
    focused && visible && !covered
}

fn app_in_view(app: &AppHandle) -> bool {
    let (focused, visible) = app
        .get_webview_window("main")
        .map(|w| (w.is_focused().unwrap_or(false), w.is_visible().unwrap_or(false)))
        .unwrap_or((false, false));
    sees_cards(focused, visible, UI_COVERED.load(Ordering::SeqCst))
}

fn notify(app: &AppHandle, f: &ingest::Finished) {
    let state = app.state::<AppState>();
    let (enabled, min_sec, name, duration_ms, wait) = {
        let Ok(conn) = state.conn.lock() else { return };
        // 앱이 받을 수 있는 허용 확인·질문(훅)이 이미 알렸다 — 같은 대기를 두 번 알리지 않는다
        if f.status == "waiting" && prompt::has_waiting(&conn, &f.session_id) {
            return;
        }
        // 앱이 받지 못한 터미널 확인 창 — 무엇을 묻는지는 결과를 기다리는 도구 호출·알림 글로 가른다(`wait_cause`). 마지막 도구 단계 글(`f.text`)은
        // 메시지 승인·사용량 동의 같은 창에서 끝난 도구를 가리켜 틀렸다. 앱·폰이 답할 수 없는 창은 "PC 화면에서 직접"으로 안내한다
        let wait = (f.status == "waiting").then(|| must::wait_notice(&conn, &f.session_id, chrono::Utc::now().timestamp_millis())).flatten();
        let enabled = db::setting_i64(&conn, "notify", 1) != 0;
        let min_sec = db::setting_i64(&conn, "notify_min_sec", 0);
        let (name, dur): (String, i64) = conn
            .query_row(
                "SELECT COALESCE(s.live_name, s.title, s.agent_name,
                                 substr(t.prompt_text, 1, 24), '세션'), COALESCE(t.duration_ms, 0)
                   FROM turn t JOIN session s ON s.id = t.session_id WHERE t.id = ?1",
                [f.turn_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or(("세션".into(), 0));
        (enabled, min_sec, name, dur, wait)
    };
    // 승인 대기·하위 실패는 요청이 짧아도 알린다(최소 시간은 "끝남"에만)
    if !enabled || (f.status != "waiting" && f.status != crate::subagent::SUB_FAILED && duration_ms < min_sec * 1000) {
        return;
    }
    // 앱을 보고 있으면 굳이 OS 알림을 띄우지 않는다 — 단 설정·폰 연결 같은 창이 카드를 가리고 있으면 띄운다
    if app_in_view(app) {
        return;
    }
    // 앱의 멈춤 단추로 멈춘 요청(`turn_stop` 표식) — `claude stop` 은 기록에 중단 줄이 없어 "완료"로 닫힌다
    let stopped_here = state.conn.lock().map(|c| turn_stop::marked(&c, f.turn_id)).unwrap_or(false);
    let icon = match (f.status.as_str(), f.needs_input) {
        _ if stopped_here => "⏹",
        ("waiting", _) => "⏸",
        (crate::subagent::SUB_FAILED, _) => "⚠️",
        (_, true) => "❓",
        ("interrupted", _) | ("stopped", _) => "⏹",
        _ => "✅",
    };
    let label = match (f.status.as_str(), f.needs_input) {
        _ if stopped_here => "중단됨",
        ("waiting", _) if wait.as_ref().is_some_and(|w| w.0) => "PC 에서 직접 확인",
        ("waiting", _) => "승인 대기",
        (crate::subagent::SUB_FAILED, _) => "하위 에이전트 실패",
        (_, true) => "답이 필요해요",
        ("interrupted", _) => "중단됨",
        ("stopped", _) => "멈춤",
        _ => "완료",
    };
    // 잠금 화면에 내용이 보이는 게 싫으면 설정에서 끌 수 있다
    let body = {
        let Ok(conn) = state.conn.lock() else { return };
        if db::setting_i64(&conn, "notify_body", 1) != 0 {
            match &wait {
                Some((_, summary)) => summary.clone(),
                None => f.text.clone(),
            }
        } else if wait.as_ref().is_some_and(|w| w.0) {
            // 내용을 숨겨도 "어디서 답하나"는 알린다(명령·메시지 글은 싣지 않는다)
            crate::wait_cause::PC_ONLY_NOTE.to_string()
        } else {
            "내용은 Conoti AI 에서 확인하세요".to_string()
        }
    };
    notice_jump::note(app, &f.session_id, Some(f.turn_id));
    let _ = app
        .notification()
        .builder()
        .title(format!("{icon} {name} · {label}"))
        .body(body)
        .show();
}

/// 세션으로 만들지 않은 1회성 요청(`codex exec` 등 — `oneshot.rs`, 설정 "알림만")이 끝났다. 알림 켜기·최소 시간·본문 보이기 설정은
/// 일반 요청 알림과 같게 따르고, 앱을 보고 있어도 띄운다(목록에 카드가 생기지 않는다)
fn notify_oneshot(app: &AppHandle, d: &oneshot::Done) {
    let (on, min_sec, body_on) = {
        let state = app.state::<AppState>();
        let Ok(conn) = state.conn.lock() else { return };
        (db::setting_i64(&conn, "notify", 1) != 0, db::setting_i64(&conn, "notify_min_sec", 0), db::setting_i64(&conn, "notify_body", 1) != 0)
    };
    if !oneshot::should_alert(on, min_sec, d) {
        return;
    }
    let (title, body) = oneshot::alert_text(d, body_on);
    notice_jump::forget();
    let _ = app.notification().builder().title(title).body(body).show();
}

/// 세션 정리 자동 보관 알림 한 줄 — 개수만(세션 이름·내용 없음 · 목록에 보이는 세션과 빈 세션을 나눠). 알림을 껐거나 앱을 보고 있으면 띄우지 않는다(화면엔 따로 알린다)
fn notify_tidy(app: &AppHandle, visible: usize, empty: usize) {
    let enabled = {
        let state = app.state::<AppState>();
        let Ok(conn) = state.conn.lock() else { return };
        db::setting_i64(&conn, "notify", 1) != 0
    };
    let focused = app
        .get_webview_window("main")
        .and_then(|w| Some(w.is_focused().ok()? && w.is_visible().ok()?))
        .unwrap_or(false);
    if !enabled || focused {
        return;
    }
    notice_jump::forget();
    let _ = app
        .notification()
        .builder()
        .title("세션 정리")
        .body(session_tidy::auto_line(visible, empty))
        .show();
}

/// /clear 로 끝난 세션을 알린다 — 화면에 결정 안내(이력으로 보관 / 삭제 예약). 이름·내용은 실어 보내지 않고 개수만 알리고, 화면이 목록에서 읽는다.
fn announce_cleared(app: &AppHandle, ids: &[String]) {
    let state = app.state::<AppState>();
    let (default, shown) = {
        let Ok(conn) = state.conn.lock() else { return };
        let shown = ids
            .iter()
            .filter(|id| {
                conn.query_row(
                    "SELECT COUNT(*) FROM turn WHERE session_id = ?1 AND hidden = 0",
                    [id.as_str()],
                    |r| r.get::<_, i64>(0),
                )
                .map(|n| n > 0)
                .unwrap_or(false)
            })
            .count();
        (lifecycle::default_state(&conn), shown)
    };
    if shown == 0 {
        return;
    }
    let _ = app.emit("clear-detected", serde_json::json!({ "count": shown, "default": default }));
}

/// 수집 스레드의 DB 연결 — 열고 스키마를 맞춘다. 실패(디스크 가득·권한·다른 프로세스의 긴 잠금)는 앱을 끝내지 않고 오류 글로 돌려준다.
/// 배포판은 `panic = "abort"` 라 여기서 expect 가 터지면 창·중계·전달까지 앱 전체가 즉시 죽었다
fn open_ingest_db(path: &std::path::Path) -> Result<Connection, String> {
    let c = db::open(path).map_err(|e| format!("열기 실패: {e}"))?;
    db::migrate(&c).map_err(|e| format!("스키마 적용 실패: {e}"))?;
    Ok(c)
}

/// 수집 연결을 다시 해 보는 간격(열리지 않는 동안)
const INGEST_DB_RETRY: Duration = Duration::from_secs(3);

/// 열릴 때까지 `wait` 하며 다시 해 본다 — 기록은 첫 실패와 그 뒤 20번째마다(같은 줄로 채우지 않게 · 내용 없이 오류 종류만)
fn retry_until_ok<C>(mut open: impl FnMut() -> Result<C, String>, mut wait: impl FnMut(u32)) -> C {
    let mut fails = 0u32;
    loop {
        match open() {
            Ok(c) => {
                if fails > 0 {
                    eprintln!("[ingest] DB 를 다시 열었다({fails}번 실패 뒤) — 수집을 시작한다");
                }
                return c;
            }
            Err(e) => {
                fails += 1;
                if fails == 1 || fails.is_multiple_of(20) {
                    eprintln!("[ingest] DB 를 열지 못해 수집을 미룬다({fails}번째 · {}초 뒤 다시): {e}", INGEST_DB_RETRY.as_secs());
                }
                wait(fails);
            }
        }
    }
}

fn spawn_ingest(app: AppHandle, rescan: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("ingest".into())
        .spawn(move || {
            // DB 를 열지 못하면 수집만 미루고 앱(창·폰 연결)은 그대로 둔다 — 열릴 때까지 다시 해 본다
            let mut ing = ingest::Ingestor::new(retry_until_ok(|| open_ingest_db(&paths::db_path()), |_| std::thread::sleep(INGEST_DB_RETRY)));
            // 다시 읽기 요청에서 DB 를 못 열었으면 지금 연결로 수집을 이어 가고 다음 틱에 다시 해 본다(기록은 실패가 시작될 때 한 번)
            let mut rescan_failing = false;
            // 끝까지 비우지 못한 WAL 을 다시 비우는 연결(공용 연결 잠금 밖 · 기다리지 않음 — `db::retry_forget_wal`)
            let wal = db::open(&paths::db_path()).ok();
            // 세션 스킬의 명령 스풀(`session_cli::drain` — 화면 옮기기 · 정리 뒤 새로 고침)을 처리하는 연결
            let cmd_conn = db::open(&paths::db_path()).ok();
            let mut cmd_state = session_cli::CmdState::default();
            let mut was_working = false;
            // 세션 정리 하루 한 번 확인(`session_tidy::daily` — 하루가 지났는지는 meta 가 정한다). 켠 직후엔 첫 수집이 자리 잡게 조금 뒤에
            let mut tidy_next = Instant::now() + session_tidy::FIRST_CHECK;
            // 기록 폴더 감시 — 바뀌면 다음 틱을 앞당긴다(fswatch.rs). 못 만들거나 오류가 나도 아래 TICK 폴링으로 모은다
            let wake = fswatch::Wake::new();
            let mut watch: fswatch::Watch<notify::RecommendedWatcher> = fswatch::Watch::default();
            // 방금 돈 틱이 사건으로 앞당긴 틱이었나 — 그렇다면 다음 앞당김은 더 띄운다(fswatch::SUSTAIN_GAP)
            let mut early = false;
            loop {
                watch.ensure(Instant::now(), &fswatch::roots(), || fswatch::recommended(wake.clone()));
                if rescan.swap(false, Ordering::SeqCst) {
                    match open_ingest_db(&paths::db_path()) {
                        Ok(c) => {
                            let _ = c.execute("DELETE FROM source_file", []);
                            ing = ingest::Ingestor::new(c);
                            rescan_failing = false;
                        }
                        Err(e) => {
                            rescan.store(true, Ordering::SeqCst);
                            if !rescan_failing {
                                eprintln!("[ingest] 다시 읽기를 미룬다 — DB 를 열지 못함: {e}");
                                rescan_failing = true;
                            }
                        }
                    }
                }
                let started = Instant::now();
                let rep = ing.tick();
                if !rep.changed.is_empty() {
                    app.state::<Arc<relay::Shared>>().bump_changed();
                }
                if !rep.finished.is_empty() {
                    app.state::<Arc<relay::Shared>>().bump_finished();
                }
                if let Some(c) = &cmd_conn {
                    let shared = app.state::<Arc<relay::Shared>>();
                    let d = session_cli::drain(c, shared.inner().as_ref(), &mut cmd_state, chrono::Utc::now().timestamp_millis());
                    if d.changed {
                        shared.bump_changed();
                        emit_changed(&app, d.sessions);
                    }
                }
                // 처음 수집(백필) 중에는 미루기 — 요청을 아직 다 못 읽은 세션을 "기록 없음"으로 보지 않게
                if !rep.working && Instant::now() >= tidy_next {
                    tidy_next = Instant::now() + session_tidy::CHECK_EVERY;
                    if let Some(c) = &cmd_conn {
                        if let Some(d) = session_tidy::daily(c, &session_cli::World::now, chrono::Utc::now().timestamp_millis()) {
                            // 로그에는 개수만(세션 이름·경로·글 없음)
                            eprintln!(
                                "[session-tidy] 하루 확인: 방식 {} · 정리 권장 {} · 자동 보관 {}(빈 세션 {})",
                                d.mode,
                                d.badge,
                                d.archived.len(),
                                d.empty
                            );
                            if !d.archived.is_empty() {
                                let visible = d.archived.len() - d.empty;
                                sessions_changed(&app, d.archived.clone());
                                notify_tidy(&app, visible, d.empty);
                                let _ = app.emit(session_tidy::EVENT_AUTO, serde_json::json!({ "n": d.archived.len(), "visible": visible, "empty": d.empty }));
                            }
                            session_tidy::emit_status(&app);
                        }
                    }
                }
                // 화면에 알릴 것은 바뀐 세션이 있거나 첫 백필이 진행·끝났을 때만.
                // 파일을 읽기만 하고 바뀐 게 없을 때(작업 중인 세션의 기록이 조금씩 늘 때 흔하다)까지 알리면
                // 화면이 1.5초마다 목록·대화·문서를 통째로 다시 받았다.
                let backfill_edge = rep.working || was_working;
                was_working = rep.working;
                if !rep.changed.is_empty() || backfill_edge {
                    let counts = {
                        let state = app.state::<AppState>();
                        let c = state.conn.lock().map(|c| api::counts_of(&c)).unwrap_or_default();
                        c
                    };
                    apply_badges(&app, &counts);
                    let _ = app.emit(
                        "inbox-changed",
                        ChangedPayload { sessions: rep.changed.iter().cloned().collect(), counts, working: rep.working },
                    );
                } else {
                    // 폰 연결 상태는 따로 알림이 없다 — 틱마다 끊김 판정만 다시 본다(바뀔 때만 아이콘을 바꾼다)
                    update_tray(&app, None);
                }
                if rep.tags_changed {
                    let _ = app.emit("tags-changed", ());
                }
                if !rep.cleared.is_empty() {
                    announce_cleared(&app, &rep.cleared);
                }
                for f in &rep.finished {
                    notify(&app, f);
                }
                for d in &rep.oneshot {
                    notify_oneshot(&app, d);
                }
                // 민감 값을 가리거나 기록을 지운 뒤 다른 연결이 읽는 중이라 WAL 을 다 비우지 못했으면 이번 주기 끝에 다시(할 일 없으면 경로 비교만)
                if let Some(c) = &wal {
                    let _ = db::retry_forget_wal(c);
                }
                // 다음 틱 — 기록이 바뀌면 앞당기고(모으기 30ms · 틱 사이 최소 100ms, 이어지는 앞당김은 750ms), 아니면 TICK 마다(폴링 백업).
                // 처음 수집(백필) 중에는 앞당기지 않는다 — 백필 틱은 예산을 다 써서 쉬는 틈을 지금처럼 둔다
                let pace = if rep.working { fswatch::Pace::polling_only(TICK) } else { fswatch::Pace::watching(TICK) };
                early = wake.wait_next(started, early, pace);
            }
        })
        .expect("ingest thread");
}

/// 전달 스레드: 입력창·폰에서 보낸 말을 세션에 넣고, 그 결과가 끝나면 처리됨으로 표시한다.
fn spawn_phone(app: AppHandle, kick: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("phone".into())
        .spawn(move || {
            let conn = match db::open(&paths::db_path()) {
                Ok(c) => c,
                Err(_) => return,
            };
            conoti::cleanup_legacy(&conn);
            let mut pipe = conoti::Pipeline::new(conn);
            let mut last_confirm = 0usize;
            let mut last_sweep: Option<Instant> = None;
            loop {
                // 강제로 끝난 대기 훅의 표식 정리(시작할 때와 10분마다) · 오래 안 쓴 계정 기기 만료(0.12.0 — QR 기기는 만료 없음)
                if last_sweep.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
                    wake::sweep_dead();
                    let shared = app.state::<Arc<relay::Shared>>();
                    let gone = match app.state::<AppState>().conn.lock() {
                        Ok(c) => relay::grants::expire_idle(&c, &shared, chrono::Utc::now()),
                        Err(_) => Vec::new(),
                    };
                    if !gone.is_empty() {
                        shared.bump_changed();
                    }
                    last_sweep = Some(Instant::now());
                }
                // 예약 전송: 시각이 된 예약을 대기열에 넣는다(같은 틱에 아래 파이프라인이 전달)
                let srep = pipe.tick_schedule(chrono::Utc::now(), &sched::LiveProbe);
                if !srep.alerts.is_empty() {
                    for a in &srep.alerts {
                        notice_jump::note(&app, &a.session_id, None);
                        let _ = app.notification().builder().title(format!("⏰ {}", a.title())).body(format!("{} — {}", a.session_name, a.note)).show();
                    }
                    // 폰에는 내용 없는 알림만(푸시) — 연결돼 있으면 changed 로 화면이 새로 불러온다
                    app.state::<Arc<relay::Shared>>().bump_sched_alert(srep.alerts.iter().map(|a| a.push_kind()).collect());
                }
                if !srep.alerts.is_empty() || !srep.changed_sessions.is_empty() {
                    let _ = app.emit("sched-changed", ());
                }
                let deliverer = deliver::LocalDeliver { bg_resume: deliver::bg_resume_enabled() };
                let mut rep = pipe.tick(&deliverer);
                rep.changed_sessions.extend(srep.changed_sessions);
                if !rep.changed_sessions.is_empty() || rep.needs_confirm != last_confirm {
                    if rep.needs_confirm > last_confirm {
                        notice_jump::forget();
                        let _ = app
                            .notification()
                            .builder()
                            .title("📱 폰에서 답이 왔습니다")
                            .body("데스크톱에서 확인한 뒤 세션에 전달됩니다")
                            .show();
                    }
                    last_confirm = rep.needs_confirm;
                    app.state::<Arc<relay::Shared>>().bump_changed();
                    emit_changed(&app, rep.changed_sessions);
                }
                for _ in 0..10 {
                    if kick.swap(false, Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        })
        .expect("phone thread");
}

fn emit_changed(app: &AppHandle, sessions: Vec<String>) {
    let counts = {
        let state = app.state::<AppState>();
        let c = state.conn.lock().map(|c| api::counts_of(&c)).unwrap_or_default();
        c
    };
    apply_badges(app, &counts);
    let _ = app.emit("inbox-changed", ChangedPayload { sessions, counts, working: false });
}

/// 응답 대기 요청 스레드(`prompt.rs`): 0.5초마다 허용 확인 훅(`ai-inbox permit`)이 쓴 요청 파일을 대기열로 · 끝난 훅 닫기 ·
/// 민감 칸 지우기 · 재알림, 3초마다 "앱이 떠 있음" 표시(훅이 읽는다 — 앱이 꺼져 있으면 훅은 기다리지 않고 기존 창을 띄운다)
fn spawn_prompts(app: AppHandle) {
    let shared = app.state::<Arc<relay::Shared>>().inner().clone();
    std::thread::Builder::new()
        .name("prompts".into())
        .spawn(move || {
            let Ok(conn) = db::open(&paths::db_path()) else { return };
            let dir = prompt::dir();
            let mut last_beat: Option<Instant> = None;
            let mut last_prune: Option<Instant> = None;
            let mut seen_phone = shared.perm_decided.load(Ordering::SeqCst);
            loop {
                let now = chrono::Utc::now().timestamp_millis();
                if last_beat.is_none_or(|t| t.elapsed() >= Duration::from_secs(3)) {
                    prompt::heartbeat(&conn, &dir, now);
                    last_beat = Some(Instant::now());
                }
                if last_prune.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600)) {
                    prompt::prune(&conn, now);
                    last_prune = Some(Instant::now());
                }
                let rep = prompt::tick(&conn, &dir, now, &ingest::pid_alive);
                // 폰이 답했다(연결 스레드 — `relay::perm_rpc`) — PC 카드·배지를 다시 그린다
                let phone = shared.perm_decided.load(Ordering::SeqCst);
                if rep.changed || phone != seen_phone {
                    seen_phone = phone;
                    let _ = app.emit("prompts-changed", ());
                    // 훅 요청도 "반드시 답해야 할" 수에 든다 — 트레이·창 제목·화면 배지를 다시 센다
                    refresh_badges(&app);
                }
                // 폰의 허용 확인 화면(caps `perm1` — 설정을 켠 기기 관리 권한 기기)이 떠 있으면 다시 불러오게, 새 대기·재알림은 내용 없는 푸시 후보로
                if relay::perm_rpc::phone_on(&conn) {
                    if rep.changed {
                        shared.bump_changed();
                    }
                    for n in &rep.notices {
                        shared.bump_perm_alert(if n.first { relay::perm_rpc::PUSH_NEW } else { relay::perm_rpc::PUSH_REMIND });
                    }
                }
                for n in &rep.notices {
                    notify_prompt(&app, &conn, n);
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        })
        .expect("prompts thread");
}

/// 허용 확인·질문 대기의 OS 알림 — 알림 설정을 따르고, 앱을 보고 있으면 띄우지 않는다(카드가 보인다 — 앱 안 창이 가렸으면 띄운다). 명령·질문 내용은 싣지 않는다
fn notify_prompt(app: &AppHandle, conn: &Connection, n: &prompt::Notice) {
    if db::setting_i64(conn, "notify", 1) == 0 {
        return;
    }
    if app_in_view(app) {
        return;
    }
    let body = if db::setting_i64(conn, "notify_body", 1) != 0 { n.body.clone() } else { "내용은 Conoti AI 에서 확인하세요".to_string() };
    notice_jump::note(app, &n.session_id, None);
    let _ = app.notification().builder().title(n.title.clone()).body(body).show();
}

/// 세션 명령(대화 압축·비우기 — `slash.rs`)의 시작·끝을 화면(`slash-changed`)·목록·폰(`{"ev":"changed"}`)에 잇는다.
/// 비우기로 옛 세션이 처음 "끝난 대화"가 되면 기존 결정 안내(`clear-detected`)를 띄운다. 끝난 명령은 OS 알림 한 줄(앱을 보고 있지 않을 때 · 세션 이름·내용 없음)
fn wire_slash(app: AppHandle) {
    slash::set_notifier(Arc::new(move |ev: &slash::Event| {
        let _ = app.emit(
            "slash-changed",
            serde_json::json!({"sid": ev.sid, "cmd": ev.cmd.name(), "phase": ev.phase.as_str(), "new_sid": ev.new_sid}),
        );
        if ev.phase == slash::Phase::Running {
            app.state::<Arc<relay::Shared>>().bump_changed();
            return;
        }
        let mut ids = vec![ev.sid.clone()];
        ids.extend(ev.new_sid.clone());
        sessions_changed(&app, ids);
        if ev.announce {
            announce_cleared(&app, std::slice::from_ref(&ev.sid));
        }
        if !app_in_view(&app) {
            let title = match (ev.cmd, ev.phase) {
                (slash::Cmd::Compact, slash::Phase::Done) => "대화를 압축했습니다",
                (slash::Cmd::Clear, slash::Phase::Done) => "대화를 비웠습니다",
                (slash::Cmd::Compact, _) => "대화를 압축하지 못했습니다",
                (slash::Cmd::Clear, _) => "대화를 비우지 못했습니다",
            };
            notice_jump::note(&app, ev.new_sid.as_deref().unwrap_or(&ev.sid), None);
            let _ = app.notification().builder().title(title).body("Conoti AI 에서 확인하세요").show();
        }
    }));
}

/// 폰 연결 스레드(켜야만 네트워크를 쓴다)
fn spawn_relay(app: AppHandle) {
    let shared = app.state::<Arc<relay::Shared>>().inner().clone();
    // 코노티 계정 연결(account.json — 없으면 단독 PC 그대로). 파일 ↔ meta ↔ 허가증 검증기를 맞추고, 예약·전달 스레드의 상태 조회에 건다
    let account = relay::account::Account::production();
    if let Ok(c) = db::open(&paths::db_path()) {
        account.install(&shared, &c);
    }
    relay::account::set_global(&account, &shared);
    shared.set_account(account);
    // PC → 서버 권한 미러(계정 기기 — 표시용). 폰 연결이 꺼져 있거나 계정에 묶이지 않았으면 아무것도 보내지 않는다
    relay::mirror::spawn(shared.clone(), paths::db_path());
    let a1 = app.clone();
    let a2 = app.clone();
    let a3 = app.clone();
    // 권한·승인 모듈이 화면에 알릴 일(claim 허용 창 · 원격 승인으로 들어온 기기 · 서버 보류 · 원격 기기 관리) — 이름은 늘 표준화된 값
    shared.set_ui(Box::new(move |event: &str, payload: serde_json::Value| {
        let _ = a3.emit(event, payload.clone());
        let s = |k: &str| payload[k].as_str().unwrap_or("").to_string();
        // 문구는 모두 relay/remote_text.rs 한 곳에서 온다(기기 이름은 표준화된 값)
        let (title, body) = match event {
            "remote-notice" | "remote-security" => (s("title"), s("body")),
            _ => match relay::remote_text::device_event(event, &s("name"), &s("by"), &s("op")) {
                Some(t) => t,
                None => return,
            },
        };
        notice_jump::forget();
        let _ = a3.notification().builder().title(title).body(body).show();
        if matches!(event, "relay-claim" | "relay-enroll" | "remote-notice") {
            show_main(&a3);
        }
    }));
    let gate = shared.clone();
    let hooks = relay::client::Hooks {
        on_pair_request: Box::new(move |name: &str, sas: &str| {
            // 허용 창은 한 시간에 10번까지 — 넘으면 한 시간 동안 창 없이 거절한다(승인 요청 폭탄 방어)
            let admitted = gate.windows.lock().map(|mut w| w.admit(Instant::now())).unwrap_or(false);
            if !admitted {
                if let Ok(mut p) = gate.pending.lock() {
                    if let Some(pd) = p.as_mut().filter(|pd| pd.sas == sas && pd.decision.is_none()) {
                        pd.decision = Some((false, false));
                    }
                }
                return;
            }
            let ctx = gate.pair_ctx.lock().ok().and_then(|c| c.clone()).filter(|c| c.sas == sas);
            let _ = a1.emit("relay-pair", serde_json::json!({"name": name, "sas": sas, "ctx": ctx}));
            notice_jump::forget();
            let _ = a1.notification().builder().title("📱 새 기기 연결 요청").body(format!("{name} — Conoti AI 에서 허용하거나 거절하세요")).show();
            show_main(&a1);
        }),
        on_local_change: Box::new(move |sessions: Vec<String>| emit_changed(&a2, sessions)),
    };
    relay::client::spawn(shared, paths::db_path(), hooks, app.package_info().version.to_string());
}

/// 트레이 메뉴의 이미지 요청 항목(그리기가 글·누를 수 있음을 바꾼다)
struct ImageMenu(MenuItem<tauri::Wry>);
/// 트레이 메뉴의 항상 허용 끄기 항목 — 켜져 있을 때만 메뉴 맨 위에 넣는다(그리기가 넣고 뺀다)
struct AutoMenu {
    item: MenuItem<tauri::Wry>,
    /// 작업 항상 허용 끄기
    task: MenuItem<tauri::Wry>,
    menu: Menu<tauri::Wry>,
}

/// 이미지 위임 허용 창을 보이게 — 본 창을 앞으로 + 화면에 다시 불러 오라고 알림(허용 창은 본 창의 맨 위 층에 그려진다)
fn open_image_requests(app: &AppHandle) {
    show_main(app);
    let _ = app.emit(image_job::CHANGED_EVENT, ());
    let _ = app.emit(delegate_job::CHANGED_EVENT, ());
    let _ = app.emit("image-open", ());
    let _ = app.emit(delegate_job::OPEN_EVENT, ());
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let start_auto = tray::auto_menu(0);
    let auto = MenuItem::with_id(app, "auto_off", &start_auto.0, start_auto.1, None::<&str>)?;
    let start_task = tray::task_menu(0);
    let task = MenuItem::with_id(app, "dauto_off", &start_task.0, start_task.1, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Conoti AI 열기", true, None::<&str>)?;
    let start_menu = tray::image_menu(0);
    let image = MenuItem::with_id(app, "image_open", &start_menu.0, start_menu.1, None::<&str>)?;
    app.manage(ImageMenu(image.clone()));
    // 반드시 답해야 할 사항 — 수는 메뉴 막대 "!N"·툴팁에, 여기선 가장 오래 기다린 항목으로 바로(화면이 목록에서 고른다)
    let must_first = MenuItem::with_id(app, "must_first", "반드시 답해야 할 첫 항목 열기", true, None::<&str>)?;
    let read_all = MenuItem::with_id(app, "read_all", "모두 읽음으로 표시", true, None::<&str>)?;
    let phone = MenuItem::with_id(app, "phone", "폰 연결 (QR)…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "종료", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &image, &must_first, &phone, &read_all, &PredefinedMenuItem::separator(app)?, &quit])?;
    // 항상 허용 항목은 꺼진 채 시작(메뉴에 없음) — 켜지면 그리기가 맨 위에 넣는다
    app.manage(AutoMenu { item: auto, task, menu: menu.clone() });
    // 쉼 아이콘으로 시작 — 상태(작업 중·응답 필요·폰 연결 끊김)는 update_tray 가 바꾼다. macOS 만 템플릿(Windows·리눅스는 컬러판)
    let start = tray::Look::start();
    let icon = tray::image(start.state)?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .icon_as_template(tray::TEMPLATE)
        .tooltip(&start.tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_main(app),
            "image_open" => open_image_requests(app),
            // 끄기는 확인 없이 바로(안전한 쪽) — 켜기는 메인 창의 경고 창에서만
            "auto_off" => {
                image_auto::disable_from(app, "tray");
                update_tray(app, None);
            }
            "dauto_off" => {
                delegate_auto::disable_from(app, "tray");
                update_tray(app, None);
            }
            "must_first" => {
                show_main(app);
                let _ = app.emit("must-open-first", ());
            }
            "phone" => {
                show_main(app);
                let _ = app.emit("open-phone", ());
            }
            "read_all" => {
                let state = app.state::<AppState>();
                if let Ok(conn) = state.conn.lock() {
                    let _ = api::mark_all_read_on(&conn, None);
                }
                app.state::<Arc<relay::Shared>>().bump_changed();
                refresh_badges(app);
                let _ = app.emit("inbox-changed", ChangedPayload { sessions: vec![], counts: api::Counts::default(), working: false });
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    // 그려 둔 모습을 적는다 — 같은 모습이면 다시 그리지 않는다(build_tray 는 setup 안, 메인 스레드)
    TRAY.lock().unwrap_or_else(|e| e.into_inner()).painted(start);
    Ok(())
}

/// `ai-inbox ingest-once` — 창 없이 수집만 끝까지 돌리고 요약을 찍는다(검증용).
pub fn ingest_once() {
    let conn = db::open(&paths::db_path()).expect("db");
    db::migrate(&conn).expect("migrate");
    let mut ing = ingest::Ingestor::new(conn);
    let t = Instant::now();
    let mut ticks = 0;
    loop {
        ticks += 1;
        let rep = ing.tick();
        if (!rep.working && rep.processed == 0) || ticks > 200 {
            break;
        }
    }
    let conn = db::open(&paths::db_path()).expect("db");
    let q = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(-1);
    println!(
        "ticks={ticks} elapsed={:.2}s sessions={} turns={} visible={} steps={} unread={} running={}",
        t.elapsed().as_secs_f64(),
        q("SELECT COUNT(*) FROM session"),
        q("SELECT COUNT(*) FROM turn"),
        q("SELECT COUNT(*) FROM turn WHERE hidden = 0"),
        q("SELECT COUNT(*) FROM turn_step"),
        q("SELECT COUNT(*) FROM turn WHERE hidden = 0 AND read_at IS NULL AND status IN ('done','interrupted','stopped')"),
        q("SELECT COUNT(*) FROM turn WHERE hidden = 0 AND status IN ('running','background','waiting')"),
    );
}

/// 앱 자신의 페이지만 띄운다. 대화 기록 속 링크 등으로 창이 바깥 주소로 넘어가지 않게.
/// origin 을 포트까지 정확히 비교한다: macOS/Linux `tauri://localhost`, Windows `http(s)://tauri.localhost`,
/// 개발 빌드만 Vite 서버 `http://localhost:1420`.
fn is_app_url(url: &tauri::Url) -> bool {
    let host = url.host_str();
    let port = url.port();
    match url.scheme() {
        "tauri" => host == Some("localhost") && port.is_none(),
        "http" | "https" if host == Some("tauri.localhost") => port.is_none(),
        "http" if cfg!(debug_assertions) => host == Some("localhost") && port == Some(1420),
        _ => false,
    }
}

fn build_main_window(app: &AppHandle) -> tauri::Result<()> {
    let cfg = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .expect("tauri.conf.json 에 main 창 설정이 없습니다");
    // 화면 테마(시스템 따라가기·라이트·다크) — 창 테마를 정하고, 만든 직후(첫 그림 전) 바탕을 실제 테마의 종이색으로(theme_pref.rs)
    let pref = theme_pref::read(&paths::data_dir());
    let mut cfg = cfg;
    cfg.theme = pref.window_theme();
    let w = tauri::WebviewWindowBuilder::from_config(app, &cfg)?
        .on_navigation(is_app_url)
        .build()?;
    theme_pref::paint_main_bg(&w, pref);
    // 처음부터 보이는 창(지금 설정)은 첫 그림 전 흰 웹뷰 바탕 대신 창 바탕(종이색)이 보이게 웹뷰를 잠깐 가린다(macOS)
    let veiled = veil_main(&w, cfg.visible);
    // 안전장치 — 화면의 `main_ready` 가 오지 않아도 정한 시간 뒤엔 숨겨 만든 창(visible:false)을 보이고 가린 웹뷰를 되돌린다
    if needs_reveal_fallback(&MAIN_REVEALED, cfg.visible) || veiled {
        let handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(MAIN_REVEAL_FALLBACK);
            unveil_main(&handle);
            reveal_main(&handle);
        });
    }
    Ok(())
}

/// 앱 설정·화면 묶음 — 한 곳에서만 펼친다(자체 시험 모드도 같은 설정을 쓴다)
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 코노티 창 자체 시험 모드 — 개발 서버 기능 빌드에만(공개 릴리스에는 이 분기·환경 변수 이름이 없다). 로그인·DB·트레이 없이 창 하나만 열고 끝난다
    #[cfg(feature = "dev-server")]
    if let Some(cfg) = embed::selftest::from_env() {
        match cfg {
            Ok(cfg) => embed::selftest::run(cfg, context()),
            Err(e) => {
                eprintln!("[embed-selftest] 설정 오류: {e}");
                std::process::exit(2);
            }
        }
    }
    // 단일 실행 — DB 를 열기 전에 판정한다(뒤에 뜬 프로세스는 아무것도 건드리지 않고 끝난다, single.rs)
    #[cfg(unix)]
    let (single_listener, single_guard) = match single::acquire(&paths::data_dir(), Some(std::path::Path::new(single::LEGACY_SOCK)), single::WAIT) {
        Ok(single::Start::Primary(p)) => (p.listener, Some(p.guard)),
        Ok(single::Start::Notified) => std::process::exit(0),
        Ok(single::Start::Busy) => {
            eprintln!("[single] 이미 실행 중인 인스턴스가 있으나 응답하지 않음 — 함께 뜨지 않고 끝남");
            std::process::exit(0)
        }
        // 판정할 수 없으면(데이터 폴더 문제) 예전 플러그인처럼 그냥 뜬다 — DB 를 여는 단계에서 같은 문제가 드러난다
        Err(e) => {
            eprintln!("[single] 단일 실행 판정 실패 — 그대로 뜸: {e}");
            (None, None)
        }
    };
    let conn = db::open(&paths::db_path()).expect("DB 를 열 수 없습니다");
    db::migrate(&conn).expect("DB 스키마 적용 실패");
    // 운영 빌드는 운영 서버에만 — 내부 시험 빌드가 남긴 서버 선택은 지운다(어차피 따르지 않는다, relay/mod.rs 머리말)
    relay::forget_dev_env(&conn);
    // 0.14.0 — 이미 기기 관리 권한이 있던 기기에 넓어진 뜻을 한 번 알린다(설정 › 폰 연결의 띠)
    relay::grants::widen_init(&conn);
    // 음성 대화 받아쓰기 파일 중 DB 에 없는 노트의 것(옛 판이 세션을 지운 경우 등)을 지운다 — 우리 이름 꼴만
    voice::sweep_files(&conn);
    let rescan = Arc::new(AtomicBool::new(false));
    let kick = Arc::new(AtomicBool::new(false));

    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)));
    let app = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Shared::default())
        .manage(AppState { conn: Mutex::new(conn), rescan: rescan.clone(), kick: kick.clone() })
        .manage(relay::Shared::new())
        .invoke_handler(tauri::generate_handler![
            ui_covered,
            main_ready,
            diag::diag_report,
            net_gate::net_offline,
            turn_stop::turn_stop_check,
            turn_edits::turn_edits,
            git::git_status,
            git::git_cancel,
            git::git_file_diff,
            git::git_commit,
            git::git_unstage,
            git::git_worktrees,
            git::git_worktree_add,
            turn_stop::turn_stop,
            turn_stop::turn_stop_marks,
            api::list_sessions,
            session_tidy::session_tidy_analyze,
            session_tidy::session_tidy_apply,
            session_tidy::session_tidy_undo,
            session_tidy::session_tidy_status,
            slash::slash_list,
            slash::slash_run,
            api::get_chat,
            api::get_turn,
            api::mark_read,
            api::mark_unread,
            api::mark_session_read,
            api::restore_unread,
            api::session_outline,
            api::set_starred,
            api::set_pinned,
            api::set_hidden,
            api::get_counts,
            api::hook_status,
            api::install_hooks,
            api::uninstall_hooks,
            api::permit_offer,
            api::cli_prefs_get,
            api::cli_prefs_set,
            api::permit_consent,
            skill_pack::skill_pack_list,
            skill_pack::skill_pack_apply,
            skill_pack::skill_pack_remove,
            api::app_info,
            api::about,
            api::set_setting,
            api::backup_copies,
            api::backup_copies_delete,
            api::rescan,
            api::save_markdown,
            api::reveal_data_dir,
            api::relay_status,
            api::relay_set,
            api::relay_new_offer,
            api::relay_cancel_offer,
            api::relay_cancel_bound,
            api::relay_decide_pair,
            api::relay_remove_device,
            api::relay_set_device_reply,
            api::relay_set_device_manage,
            api::relay_set_device_schedule,
            api::relay_set_device_level,
            api::relay_confirm_kind,
            api::relay_set_device_approve,
            api::relay_ack_approve_widen,
            api::relay_set_device_bypass,
            api::relay_clear_hold,
            api::relay_decide_reply_request,
            api::relay_decide_claim,
            relay::relay_paths,
            relay::account::remote_account_status,
            relay::account::remote_link_start,
            relay::account::remote_link_cancel,
            relay::account::remote_unlink,
            relay::account::remote_notice_action,
            relay::account::remote_enroll_decide,
            account_login::login_state,
            account_login::login_start,
            account_login::login_cancel,
            account_login::logout,
            account_login::login_refresh_now,
            embed::embed_state,
            embed::embed_open,
            embed::embed_close,
            api::conoti_set_session_mode,
            api::conoti_decide,
            api::conoti_pending,
            api::send_message,
            api::session_outbox,
            api::cancel_message,
            api::recent_dirs,
            api::pick_folder,
            api::start_task,
            api::codex_status,
            api::attachment_put,
            api::attachment_get,
            api::attachment_meta,
            api::attachment_reveal,
            api::archive_turns,
            api::archive_messages,
            api::archive_images,
            api::archive_stats,
            api::archive_delete_messages,
            api::archive_delete_images,
            api::archive_sessions,
            api::archive_set_archived,
            api::archive_tidy,
            api::archive_delete_sessions,
            api::clear_decide,
            api::clear_list,
            api::clear_ack,
            api::clear_overview,
            api::history_status,
            digest::digest_status,
            digest::digest_set,
            digest::digest_clear,
            digest::digest_set_cap,
            api::history_set,
            api::history_detect,
            sched::sched_add,
            sched::sched_list,
            image_job::image_jobs,
            image_job::image_decide,
            image_job::image_resend,
            image_job::image_dismiss,
            image_job::image_settings,
            image_job::image_set_enabled,
            image_auto::image_auto_status,
            image_auto::image_auto_warning,
            image_auto::image_auto_sessions,
            image_auto::image_auto_enable,
            image_auto::image_auto_disable,
            image_auto::image_auto_reveal,
            delegate_job::delegate_jobs,
            delegate_job::delegate_decide,
            delegate_job::delegate_resend,
            delegate_job::delegate_dismiss,
            delegate_job::delegate_settings,
            delegate_job::delegate_set,
            delegate_job::delegate_recommend,
            delegate_job::delegate_reveal,
            delegate_auto::delegate_auto_status,
            delegate_auto::delegate_auto_warning,
            delegate_auto::delegate_auto_enable,
            delegate_auto::delegate_auto_disable,
            allow_store::allow_limits_set,
            allow_store::allow_preset_all,
            allow_store::allow_note_clear,
            sched::sched_counts,
            sched::sched_update,
            sched::sched_cancel,
            sched::sched_act,
            sched::sched_settings,
            sched::sched_set_setting,
            sched::sched_allow_set,
            sched::sched_perm_info,
            sched::sched_warn_off,
            sched::sched_window_save,
            sched::sched_window_delete,
            sched::sched_rule_set,
            api::history_forget_key,
            api::history_ask,
            api::get_chat_tagged,
            tags::tag_overview,
            tags::tag_session,
            tags::tag_create,
            tags::tag_update,
            tags::tag_merge,
            tags::tag_delete,
            tags::tag_rule_add,
            tags::tag_rule_remove,
            tags::tag_reset_defaults,
            tags::turn_tag_set,
            tags::tag_suggest_folders,
            tags::tag_suggest_for_turn,
            tags::tag_context,
            tags::tag_ai_status,
            tags::tag_ai_set,
            tags::tag_ai_suggest,
            tags::tag_ai_pending,
            tags::tag_ai_decide,
            tags::tag_ai_decide_all,
            api::update_state,
            api::update_ack,
            api::update_set_check,
            api::update_skip,
            api::update_check_now,
            api::update_install,
            api::app_restart,
            prompt::prompt_list,
            prompt::prompt_answer,
            session_ctl::session_ctl_get,
            session_ctl::session_ctl_set,
            session_ide::ide_ext_list,
            session_ide::ide_ext_install,
            prompt_always::prompt_always_phones,
            prompt_always::prompt_always_phone_set,
            prompt::prompt_submit,
            prompt::prompt_sent,
            must::must_list,
            must::must_session,
            must::must_decline,
            voice::voice_notes,
            voice::voice_turns,
            voice::voice_set_ref,
            voice::voice_skip_session,
            voice::voice_delete,
            voice::voice_clear_all,
            voice::voice_summary,
            usage::usage_local,
            theme_pref::theme_pref_set,
            terminal::open_in_terminal,
        ])
        .setup(move |app| {
            // 개명 이행(M7): 업데이트로 옛 폴더 `AI Inbox.app` 안에서 처음 뜬 새 판이면 폴더 이름을 `Conoti AI.app` 으로 바꾸고 새 경로로
            // 다시 띄운 뒤 이 프로세스는 끝난다(창·트레이를 만들기 전이라 하던 일이 없다). 안 되면 조용히 그대로 뜬다 — rename.rs
            #[cfg(target_os = "macos")]
            {
                let version = app.package_info().version.to_string();
                if let Ok(conn) = app.state::<AppState>().conn.lock() {
                    let _ = rename::macos_bundle_rename(&conn, &version);
                }
            }
            // 업데이트 직전에 멈춰 둔 대기 훅을 다시 받는다(wake::release_all)
            wake::resume();
            // 뒤에 뜬 프로세스의 "창 보여 줘" — 개명 이행으로 끝날 수 있는 위 단계 뒤에 받기 시작한다
            #[cfg(unix)]
            if let Some(l) = single_listener {
                let handle = app.handle().clone();
                single::Primary::serve(l, move || show_main(&handle));
            }
            build_main_window(app.handle())?;
            build_tray(app.handle())?;
            // 켜 둔 항상 허용·제한 풀기를 저장 파일(서명 대조)에서 되살린다 — 키 저장소 읽기가 창을 띄워도 앱 시작을 막지 않게 따로 스레드에서.
            // 되살리기 전 잠깐 들어온 요청은 허용 창으로 간다(안전한 쪽). 되살렸으면 PC 에 한 번 알린다
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    allow_store::restore(&handle);
                    update_tray(&handle, None);
                });
            }
            spawn_ingest(app.handle().clone(), rescan.clone());
            // 응답 요약(선택 기능 — 설정에서 켰을 때만 가벼운 모델을 부른다). 요약이 생기면 목록·폰에 알린다
            {
                let handle = app.handle().clone();
                digest::spawn(move |sessions| sessions_changed(&handle, sessions));
            }
            spawn_phone(app.handle().clone(), kick.clone());
            spawn_prompts(app.handle().clone());
            // 이미지 위임(Claude 세션 → 허용 창 → Codex → 그 세션) — 요청은 MCP 도구(`ai-inbox mcp`)가 파일로 남긴다
            image_job::spawn(app.handle().clone(), |app| update_tray(app, None));
            // 작업 위임(Claude ↔ Codex — 허용 창 → 격리 실행 → 결과 파일) — 요청은 MCP 도구(`ai-inbox mcp`)가 파일로 남긴다
            delegate_job::spawn(app.handle().clone(), |app| update_tray(app, None));
            // 훅을 이미 설치했는데 첨부 이미지 폴더 읽기 허용이 빠진 사용자에게 **한 번만** 규칙을 더한다(0.10.1 — 0.3.0 의 옛 1회용
            // 표식 `install.read_rule_once` 가 남아 0.8.0 에서 올라온 사용자가 못 받던 것을 새 표식으로 한 번 더). 훅 미설치면 아무것도 안 한다.
            // 사용자가 그 뒤 규칙을 지웠으면 다시 넣지 않는다 — 그다음은 설정의 "다시 설치" 로만.
            // 개명 이행(M2 훅 경로 · M1 자동 시작 항목)을 먼저 — 둘 다 settings.json 을 쓰므로 한 스레드에서 차례로
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                rename::startup_fixes(&handle);
                // 세션 스킬 — 래퍼가 찾을 지금 실행 파일(`cli-path`)을 적고, 이미 설치한 도구의 사본만 지금 판으로 맞춘다(새로 만들지 않는다)
                let _ = skill::refresh_if_installed();
                // 스킬 묶음 — 이미 넣어 둔 우리 사본 가운데 옛 판만 지금 판으로(고친 글은 백업 뒤 · 없는 것은 만들지 않는다)
                let _ = skill_pack::refresh_installed();
                // 이미지 위임 MCP 등록·스킬 — 훅을 설치해 둔 사람에게 한 번만 더하고, 이 앱의 옛 경로 등록은 지금 경로로
                mcp::startup(install::status().map(|s| !s.installed_events.is_empty()).unwrap_or(false));
                // 작업 위임 — 켠 방향의 스킬 사본을 지금 판으로 · Codex 등록의 옛 경로(실행 파일이 사라졌을 때만)를 지금 경로로
                delegate_mcp::startup();
                let Ok(conn) = db::open(&paths::db_path()) else { return };
                let _ = install::read_rule_fix_once(&conn);
                // 허용 확인 훅 — "자동으로 맞추기"가 켜진 사람(저장값 없음 = 기본 켬 · 0.14.0)에게만, 우리 훅을 설치해 둔 경우에 빠졌거나 옛 꼴인
                // permit 한 줄을 지금 실행 파일로(업데이트 뒤 포함). 기본으로 맞췄으면 화면의 띠(`permit_offer.notice`)가 한 번 알리고, 끈 사람은 설정의 [다시 설치]로만
                if install::permit_startup(&conn) {
                    std::thread::sleep(Duration::from_secs(2));
                    install::rearm_after_write();
                }
            });
            spawn_relay(app.handle().clone());
            wire_slash(app.handle().clone());
            // 코노티 창(웹뷰 셸) 상태 — 로그인 코어보다 먼저(로그인 상태 이벤트가 창을 닫을 수 있게). 창은 사용자가 열 때만
            embed::install(app.handle());
            // 코노티 계정 로그인(선택) — 저장된 로그인이 있을 때만 서버를 부른다(배경 스레드). 없거나 실패해도 위의 수집·폰 연결과 무관
            account_login::spawn(app.handle());
            update::spawn(app.handle().clone());
            // 오프라인 스위치 상태 한 줄(켬/끔만 — 값 원문은 옮기지 않는다)
            eprintln!("[net] {}", net_gate::status_line());
            refresh_badges(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // 코노티 창(웹뷰 셸)은 닫으면 정말 닫힌다 — 상태만 정리
            if embed::window::is_embed_label(window.label()) {
                embed::on_window_event(window.app_handle(), window.label(), event);
                return;
            }
            // 알림을 누르거나 앱으로 돌아왔다 — 방금 알린 세션이 있으면 연다(`notice_jump` — 알림 클릭 콜백이 없어 초점으로 대신한다)
            if let WindowEvent::Focused(true) = event {
                if window.label() == "main" {
                    notice_jump::on_activate(window.app_handle());
                }
            }
            // 창을 닫아도 트레이에 남아 계속 모은다
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(context())
        .expect("error while building tauri application");

    app.run(move |app, event| {
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = event {
            show_main(app);
            notice_jump::on_activate(app);
        }
        // 끝날 때 "앱이 떠 있음" 표시를 지운다 — 기다리던 허용 확인 훅이 곧바로 끝나 터미널 확인 창이 뜬다
        if let RunEvent::Exit = &event {
            embed::on_exit(app);
            prompt::app_exit(&prompt::dir());
            // 끝까지 비우지 못한 WAL 이 있으면 끝나기 전에 한 번 더(기다리지 않는다)
            if let Ok(c) = db::open(&paths::db_path()) {
                let _ = db::retry_forget_wal(&c);
            }
        }
        // 끝날 때(다시 시작 포함 — 새 프로세스를 띄우기 전) 소켓을 지운다. 잠금은 프로세스가 끝나면 풀린다
        #[cfg(unix)]
        if let (RunEvent::Exit, Some(g)) = (&event, &single_guard) {
            g.cleanup();
        }
        let _ = (app, &event);
    });
}

#[cfg(test)]
mod tests {
    use super::{is_app_url, needs_reveal_fallback, open_ingest_db, retry_until_ok, sees_cards, should_veil, take_first_reveal, take_unveil};

    /// 처음부터 보이는 창은 macOS 에서만 웹뷰를 가리고, 가린 것은 한 번만 되돌린다(첫 그림 알림·안전장치가 둘 다 와도)
    #[test]
    fn veil_only_visible_macos_and_unveil_once() {
        use std::sync::atomic::AtomicBool;
        assert_eq!(should_veil(true), cfg!(target_os = "macos"));
        assert!(!should_veil(false), "숨겨 만든 창은 창째로 기다린다");
        let flag = AtomicBool::new(true);
        assert!(take_unveil(&flag));
        assert!(!take_unveil(&flag), "두 번째(안전장치·다시 읽은 화면)는 아무것도 안 한다");
        assert!(!take_unveil(&AtomicBool::new(false)), "가린 적 없으면 되돌리지 않는다");
    }

    /// 가리기 경로 — 만든 직후 가리고, 첫 그림 알림과 안전장치가 되돌린다. 비공개 키(drawsBackground)·사설 API 는 쓰지 않는다
    #[test]
    fn veil_wiring_uses_public_api_only() {
        let src = include_str!("lib.rs");
        let body = |name: &str| {
            let i = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name} 없음"));
            let j = src[i..].find("\n}\n").unwrap();
            src[i..i + j].to_string()
        };
        assert!(body("build_main_window").contains("let veiled = veil_main(&w, cfg.visible);"));
        assert!(body("build_main_window").contains("needs_reveal_fallback(&MAIN_REVEALED, cfg.visible) || veiled"));
        assert!(body("build_main_window").contains("unveil_main(&handle);"));
        assert!(body("main_ready").contains("unveil_main(&app);"));
        assert!(body("set_main_webview_alpha").contains("respondsToSelector: objc2::sel!(setAlphaValue:)"));
        let key = ["draws", "Background"].concat();
        assert!(!src.contains(&format!("\"{key}\"")), "비공개 KVC 키를 쓰지 않는다");
        let conf = include_str!("../tauri.conf.json");
        assert!(!conf.contains("macOSPrivateApi"), "사설 API 설정을 켜지 않는다");
        let toml = include_str!("../Cargo.toml");
        assert!(!toml.contains("macos-private-api"), "tauri 사설 API 기능을 켜지 않는다");
    }

    /// 처음부터 보이는 창 — 안전장치를 걸지 않고, 뒤에 온 `main_ready` 는 아무것도 안 한다(다른 앱에 간 사용자 초점을 빼앗지 않게)
    #[test]
    fn visible_main_window_ignores_late_ready() {
        use std::sync::atomic::AtomicBool;
        let flag = AtomicBool::new(false);
        assert!(!needs_reveal_fallback(&flag, true), "보이는 창엔 안전장치가 필요 없다");
        assert!(!take_first_reveal(&flag), "늦게 온 첫 그림 알림은 창을 다시 보이지(초점을 옮기지) 않는다");
    }

    /// 숨겨 만든 창 — 안전장치를 걸고, 첫 그림 알림이든 안전장치든 먼저 온 쪽이 한 번 보인다
    #[test]
    fn hidden_main_window_waits_for_ready_or_fallback() {
        use std::sync::atomic::AtomicBool;
        let flag = AtomicBool::new(false);
        assert!(needs_reveal_fallback(&flag, false));
        assert!(take_first_reveal(&flag));
        assert!(!take_first_reveal(&flag));
    }

    /// 숨겨 만든 메인 창은 한 번만 보인다 — 첫 그림 알림과 3초 안전장치가 둘 다 와도 두 번째는 아무것도 안 한다
    #[test]
    fn main_window_reveals_once() {
        use std::sync::atomic::AtomicBool;
        let flag = AtomicBool::new(false);
        assert!(take_first_reveal(&flag), "처음 부른 쪽이 보인다");
        assert!(!take_first_reveal(&flag), "두 번째(안전장치·다시 읽은 화면)는 보이지 않는다");
        assert!(!take_first_reveal(&flag));
    }

    /// 메인 창 설정 — 처음부터 보이고(숨긴 웹뷰는 첫 그림이 늦다) 그리기 전 바탕은 앱 종이색(흰 번쩍임 대신).
    /// index.html 의 html·body 바탕도 같은 값이어야 첫 그림 전후 색이 같다
    #[test]
    fn main_window_starts_visible_with_paper_background() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let main = conf["app"]["windows"].as_array().unwrap().iter().find(|w| w["label"] == "main").unwrap();
        assert_eq!(main["visible"], serde_json::json!(true));
        assert_eq!(main["backgroundColor"], serde_json::json!("#fffdf6"));
        let html = include_str!("../../index.html");
        assert!(html.contains(r#"<html lang="ko" style="background:#fffdf6">"#), "html 바탕 종이색(라이트 기본)");
        // body 는 바탕을 두지 않는다 — 인라인 바탕은 App.css 의 테마 규칙보다 앞서 다크에서도 크림색이 남는다
        assert!(html.contains(r#"<body style="margin:0">"#), "body 인라인 바탕 없음");
        // 저장된 테마를 첫 그림 전에 거는 스크립트가 묶음보다 먼저(head) — 다크면 html 바탕을 짙은 종이색으로 바꾼다(theme_pref.rs 시험이 색 대조)
        let boot = html.find(r#"<script src="/theme-boot.js"></script>"#).expect("테마 부트 스크립트");
        assert!(boot < html.find("</head>").unwrap() && boot < html.find("/src/main.tsx").unwrap());
        // 창 테마는 설정 파일에 굳히지 않는다(고른 값으로 build_main_window 가 정한다)
        assert!(main.get("theme").is_none(), "tauri.conf.json 에 창 테마를 고정하지 않는다");
        let tokens = include_str!("../../src/tokens.css");
        assert!(tokens.contains("--paper: #fffdf6;"), "앱 종이색(tokens.css --paper)과 같은 값");
        assert_eq!(main["create"], serde_json::json!(false), "창은 build_main_window 가 만든다(안전장치 포함)");
    }

    /// 수집 스레드의 DB 열기 — 실패는 panic 이 아니라 오류 글(앱 전체가 abort 되지 않게) · 열리면 스키마까지
    #[test]
    fn ingest_db_open_failure_is_an_error() {
        let base = std::env::temp_dir().join(format!("aiinbox-ingest-db-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // 부모가 폴더가 아니라 파일이면 열 수 없다
        let blocker = base.join("not-a-dir");
        std::fs::write(&blocker, b"x").unwrap();
        let e = open_ingest_db(&blocker.join("inbox.db")).expect_err("파일 아래 DB 는 열리면 안 된다");
        assert!(e.starts_with("열기 실패") || e.starts_with("스키마 적용 실패"), "{e}");
        // 정상 경로 — 열리고 스키마가 적용된다
        let ok = open_ingest_db(&base.join("inbox.db")).expect("열림");
        let n: i64 = ok.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'turn'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "스키마 적용");
        drop(ok);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 열릴 때까지 다시 해 본다 — 실패마다 기다리고, 열리면 그 연결을 돌려준다
    #[test]
    fn ingest_db_retries_until_open() {
        let mut left = 3;
        let mut waits = Vec::new();
        let got = retry_until_ok(
            || {
                if left > 0 {
                    left -= 1;
                    Err("busy".to_string())
                } else {
                    Ok(42)
                }
            },
            |n| waits.push(n),
        );
        assert_eq!(got, 42);
        assert_eq!(waits, vec![1, 2, 3]);
        assert_eq!(retry_until_ok(|| Ok::<_, String>(7), |_| panic!("기다리면 안 된다")), 7);
    }

    /// 앱을 보고 있어도 앱 안 창(설정·폰 연결 등)이 카드를 가렸으면 OS 알림을 건너뛰지 않는다
    #[test]
    fn covered_window_still_notifies() {
        assert!(sees_cards(true, true, false), "앞에 보이고 가린 창이 없으면 카드가 보인다 — OS 알림 생략");
        assert!(!sees_cards(true, true, true), "설정 창이 가렸으면 카드가 안 보인다 — OS 알림");
        assert!(!sees_cards(false, true, false), "다른 앱을 보고 있다");
        assert!(!sees_cards(true, false, false), "창이 숨었다(트레이)");
    }

    #[test]
    fn app_origin_only() {
        let ok = |u: &str| is_app_url(&tauri::Url::parse(u).unwrap());
        assert!(ok("tauri://localhost/index.html"));
        assert!(ok("http://tauri.localhost/"));
        assert!(!ok("http://tauri.localhost:8080/"));
        assert!(!ok("https://example.com/"));
        assert!(!ok("file:///etc/passwd"));
        assert!(!ok("tauri://evil/"));
        assert!(!ok("http://127.0.0.1:1420/"));
    }
}
