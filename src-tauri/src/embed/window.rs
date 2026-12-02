//! 코노티 창 만들기 — 원격 출처를 여는 **별도 창**(라벨 `conoti-web-<n>`). 판정은 `policy.rs`, 주입은 `inject.rs`.
//!
//! - **IPC 권한 0**: `capabilities/default.json` 은 `main` 창에만 걸린다(원격 `remote` 설정 없음). Tauri 2 는 원격 출처의 요청을 앱 명령·
//!   플러그인 명령 모두 ACL 로 거절한다(시험이 모의 실행기로 확인). 이 창에 권한을 주는 capability 를 만들지 마라.
//!   **단, 앱 자산 출처(macOS `tauri://localhost` · Windows `http://tauri.localhost`)의 문서는 ACL 을 건너뛴다** — 이 창 안의 하위 프레임이
//!   그 출처를 열면 앱 명령이 열린다. macOS 는 하위 프레임 로드도 `on_navigation` 을 거쳐 막히지만 Windows(WebView2)는 하위 프레임 이동을
//!   판정하지 않아 막히지 않는다 — 그래서 운영 빌드는 Windows 에서 이 창을 만들지 않는다(`super::available` · 해제 조건은 `mod.rs` 머리 주석).
//! - **비공개(incognito) 웹뷰**: 쿠키·localStorage·캐시를 디스크에 남기지 않는다(macOS 비영구 데이터 저장소 · Windows InPrivate) — 웹뷰
//!   데이터 폴더에 자식 refresh 가 남을 길이 없다. 창을 닫으면 sessionStorage 도 사라진다.
//! - 이동은 `on_navigation`(같은 출처 `/app/` 아래만), 새 창은 `on_new_window`(늘 웹뷰 안에는 안 연다 — 허용 스킴만, 창마다 횟수 제한을
//!   넘지 않을 때 시스템 브라우저로), 다운로드는 막는다(`on_download`). 끌어 놓기 처리기는 끈다(파일 끌어 놓기가 Tauri 이벤트가 아니라 웹
//!   페이지 몫이 되게).
//! - 이 설정은 [`configure`] 한 곳이 정하고 [`Sink`] 로 옮긴다 — 운영은 Tauri 창 빌더, 시험은 기록기(값과 처리기를 직접 단언한다). 빌더에
//!   옮기는 쪽([`Sink`] 구현)은 한 줄씩 그대로 넘기기만 한다.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use tauri::webview::NewWindowResponse;
use tauri::{Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use super::inject::InitScript;
use super::policy::{self, Nav, NewWin, Origin, Throttle};

/// 창 라벨 머리 — 다시 만들 때마다 번호를 올린다(닫히는 옛 창과 라벨이 겹치지 않게)
pub const LABEL_PREFIX: &str = "conoti-web";
pub const TITLE: &str = "Conoti";
const SIZE: (f64, f64) = (1100.0, 800.0);
const MIN_SIZE: (f64, f64) = (640.0, 480.0);

pub fn is_embed_label(label: &str) -> bool {
    label.strip_prefix(LABEL_PREFIX).is_some_and(|r| r.starts_with('-') && r.len() > 1 && r[1..].bytes().all(|b| b.is_ascii_digit()))
}

/// 창에서 일어난 일을 받는 쪽(앱: 상태·시스템 브라우저 · 자체 시험: 기록)
pub trait Observer: Send + Sync {
    /// 같은 창 이동을 판정했다(허용·끝 화면·막음)
    fn nav(&self, label: &str, url: &Url, decision: Nav);
    /// 새 창 요청을 판정했다 — `External` 이면 시스템 브라우저로 넘길 차례(`Throttled` 는 횟수 제한으로 버림)
    fn new_window(&self, label: &str, url: &Url, decision: &NewWin);
    /// 문서 제목이 바뀌었다(자체 시험의 결과 보고 통로 — 앱은 무시)
    fn title(&self, _label: &str, _title: &str) {}
}

/// 같은 창 이동 처리기 — 참이면 웹뷰가 그 주소로 간다
pub type NavFn = Box<dyn Fn(&Url) -> bool + Send + Sync + 'static>;
/// 새 창 처리기 — 참이면 웹뷰 안에 새 창을 연다(코노티 창은 늘 거짓)
pub type NewWinFn = Box<dyn Fn(Url) -> bool + Send + Sync + 'static>;
/// 문서 제목 처리기
pub type TitleFn = Box<dyn Fn(String) + Send + Sync + 'static>;

/// 창 설정을 받는 쪽 — 운영은 Tauri 창 빌더(아래 구현), 시험은 기록기. [`configure`] 가 무엇을 거는지가 정본이다
pub trait Sink: Sized {
    /// 비공개 웹뷰(디스크에 웹 데이터를 남기지 않음)
    fn incognito(self, on: bool) -> Self;
    /// 끌어 놓기 처리기(켜면 파일 끌어 놓기가 Tauri 이벤트가 된다)
    fn drag_drop(self, on: bool) -> Self;
    /// 다운로드 허용
    fn downloads(self, allow: bool) -> Self;
    /// 초기화 스크립트(받은 쪽이 창 수명 동안 보관)
    fn init_script(self, script: String) -> Self;
    fn on_nav(self, f: NavFn) -> Self;
    fn on_new_win(self, f: NewWinFn) -> Self;
    fn on_title(self, f: TitleFn) -> Self;
}

/// 코노티 창의 보안 설정 전부 — 비공개 웹뷰 · 끌어 놓기 처리기 끔 · 다운로드 막음 · 초기화 스크립트(버퍼째 넘김) · 이동 판정
/// (`policy::nav` — 허용·끝 화면만 남긴다) · 새 창 판정(`policy::new_window` + 창마다 [`Throttle`] — 늘 웹뷰 밖, 허용이면 관찰자가
/// 시스템 브라우저로). capability 는 걸지 않는다(이 창에 권한을 주는 길이 없다)
pub fn configure<S: Sink>(s: S, label: &str, origin: &Origin, script: InitScript, obs: Arc<dyn Observer>) -> S {
    let (o_nav, ob_nav, l_nav) = (origin.clone(), obs.clone(), label.to_string());
    let (ob_new, l_new) = (obs.clone(), label.to_string());
    let (ob_title, l_title) = (obs, label.to_string());
    let throttle = Mutex::new(Throttle::default());
    s.incognito(true)
        .drag_drop(false)
        .downloads(false)
        .init_script(script.into_webview())
        .on_nav(Box::new(move |u: &Url| {
            let d = policy::nav(u, &o_nav);
            ob_nav.nav(&l_nav, u, d);
            matches!(d, Nav::Stay | Nav::Ended(_))
        }))
        .on_new_win(Box::new(move |u: Url| {
            let mut d = policy::new_window(&u);
            if matches!(d, NewWin::External(_)) && !throttle.lock().unwrap_or_else(|e| e.into_inner()).allow(Instant::now()) {
                d = NewWin::Throttled;
            }
            ob_new.new_window(&l_new, &u, &d);
            false
        }))
        .on_title(Box::new(move |t: String| ob_title.title(&l_title, &t)))
}

/// Tauri 창 빌더에 옮기기 — 한 줄씩 그대로(판단 없음)
impl<'a, R: Runtime, M: Manager<R>> Sink for WebviewWindowBuilder<'a, R, M> {
    fn incognito(self, on: bool) -> Self {
        WebviewWindowBuilder::incognito(self, on)
    }
    fn drag_drop(self, on: bool) -> Self {
        if on {
            self
        } else {
            self.disable_drag_drop_handler()
        }
    }
    fn downloads(self, allow: bool) -> Self {
        self.on_download(move |_webview, _event| allow)
    }
    fn init_script(self, script: String) -> Self {
        self.initialization_script(script)
    }
    fn on_nav(self, f: NavFn) -> Self {
        self.on_navigation(move |u: &Url| f(u))
    }
    fn on_new_win(self, f: NewWinFn) -> Self {
        self.on_new_window(move |u: Url, _features| if f(u) { NewWindowResponse::Allow } else { NewWindowResponse::Deny })
    }
    fn on_title(self, f: TitleFn) -> Self {
        self.on_document_title_changed(move |_w, t: String| f(t))
    }
}

/// 창 위치·크기(다시 만들 때 옛 창 자리를 잇는다 — 논리 단위)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geom {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn geom_of<R: Runtime>(w: &WebviewWindow<R>) -> Option<Geom> {
    let scale = w.scale_factor().ok()?;
    let p = w.outer_position().ok()?.to_logical::<f64>(scale);
    let s = w.inner_size().ok()?.to_logical::<f64>(scale);
    Some(Geom { x: p.x, y: p.y, w: s.width, h: s.height })
}

/// 창을 만든다 — `script` 버퍼는 창(Tauri)으로 옮겨 가고 Rust 쪽에는 사본이 남지 않는다
pub fn build<R: Runtime, M: Manager<R>>(
    mgr: &M,
    label: &str,
    origin: &Origin,
    start: &Url,
    script: InitScript,
    obs: Arc<dyn Observer>,
    geom: Option<Geom>,
) -> tauri::Result<WebviewWindow<R>> {
    let b = WebviewWindowBuilder::new(mgr, label, WebviewUrl::External(start.clone()))
        .title(TITLE)
        .inner_size(SIZE.0, SIZE.1)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1);
    let b = configure(b, label, origin, script, obs);
    let b = match geom {
        Some(g) => b.position(g.x, g.y).inner_size(g.w, g.h),
        None => b.center(),
    };
    b.build()
}
