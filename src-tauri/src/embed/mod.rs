//! 코노티 웹뷰 셸(0.13.0 · 선택) — 코노티 로그인을 한 PC 에서 코노티 웹 앱(`https://conoti.app/app/?embed=desktop`)을 이 앱의 **별도 창** 안에서
//! 로그인 상태로 연다(공지방·알림 등 폰 앱의 기능은 웹이 제공한다). 정본 계약은 서버 계약 §7(주입식)·§8·§10(이동·새 창)·§11.
//!
//! 흐름: [코노티 열기] → `POST /v1/auth/web-handoff`(데스크톱 access — `handoff.rs`, 401 은 한 번 갱신해 다시) → 응답 = 웹뷰 전용 **자식 세션**
//! (kind webview · refresh 24시간 절대 상한 · 부모당 1개) → 초기화 스크립트로 `window.__CONOTI_EMBED__` 에 주입(`inject.rs` — 메인 프레임·
//! 정확한 출처·창마다 한 번) → 새 창(`window.rs` — IPC 권한 0 · 비공개 웹뷰 · 이동은 같은 출처 `/app/` 아래만 · 새 창은 https·mailto·tel 만
//! 시스템 브라우저로). Rust 쪽 자식 토큰 사본은 스크립트를 창에 넘긴 즉시 지운다 — 새로고침은 웹이 sessionStorage 로 잇는다.
//!
//! - **데스크톱 로그인의 access·refresh 는 웹뷰에 절대 주지 않는다**(자식 토큰만). 자식 토큰은 디스크·키체인·로그·이벤트·화면에 없다.
//! - 끝 화면: 웹은 세션이 끝나면 `/app/embed-ended?r=logout|ended` 로 실제 문서 이동을 한다 — `logout`(웹뷰 안 로그아웃 = 서버는 자식 계열만
//!   끝냄)이면 **다시 받지 않고** PC 로그인도 그대로 둔다. `ended`(24시간 상한·폐기·토큰 없음)면 PC 로그인이 살아 있을 때 **한 번** 새로 받아
//!   창을 다시 만든다([`AUTO_REOPEN_GAP`] 안의 두 번째부터는 끝 화면을 그대로 둔다 — 되풀이 방지). 어느 쪽이든 웹이 "Conoti AI 에서 다시 열기"
//!   안내를 보이고, 사용자는 [코노티 열기]로 다시 열 수 있다.
//! - PC 로그아웃·다른 곳에서 끝난 로그인(계열 폐기)이면 창을 닫는다(서버는 부모 계열을 끝내며 자식도 함께 끝낸다). 앱이 끝나면 창도
//!   끝난다(비공개 웹뷰라 지울 디스크 데이터가 없다).
//! - 로그인 서버가 아직 준비되지 않았으면(`unavailable`) 화면이 [코노티 열기]를 끈다. web-handoff 의 404 도 `UNAVAILABLE`.
//! - 창을 만드는 동안(자식 세션 받기·창 생성) 닫기·PC 로그아웃·앱 종료가 오면 "열던 중 닫기 요청" 표식을 남기고, 생성이 끝나는 즉시 그 창을
//!   닫아 `Closed` 로 둔다(받기가 끝나기 전이면 창을 아예 만들지 않는다) — PC 는 로그아웃인데 창이 살아 있는 일이 없게.
//! - 자체 시험 모드(`selftest.rs`)는 개발 서버 기능 빌드에만 있다.
//!
//! ## 플랫폼 — 지금은 macOS 만([`available`])
//!
//! **Windows 빌드는 코노티 창을 만들지 않는다**(상태 `unavailable` · 화면은 단추를 끄고 "Windows 에서는 곧 지원됩니다"). 이유: Tauri 는 앱 자산
//! 출처(Windows `http://tauri.localhost`)의 요청에 앱 명령 ACL 을 걸지 않는다 — 이 앱은 앱 ACL 매니페스트가 없어 그 출처의 문서는 모든 앱
//! 명령을 부를 수 있다. macOS 는 코노티 창 안의 하위 프레임 로드도 이동 판정(`on_navigation`)을 거쳐 그 출처의 iframe 이 막히지만, Windows
//! (WebView2)는 하위 프레임 이동을 판정하지 않고 원격 창에도 앱 자산 프로토콜을 등록해서, 원격 페이지 안의 `<iframe src="http://tauri.localhost/">`
//! 가 앱 화면을 열고 앱 명령(예 `conoti_decide`)에 닿는다(독립 보안 리뷰). Windows 실행 확인을 지금 할 수 없어 검증 못 하는 쪽을 끈다.
//! 판정은 컴파일 시점(`cfg(target_os = "windows")` → [`BUILD_ALLOWS`])과 런타임 한 곳([`available`] = 그것 ∧ [`supported_on`]`(OS)`)이고,
//! 창을 만드는 길(`Embed::open` · `TauriShell::show`)이 둘 다 본다. 리눅스는 공개 판이 없고 확인하지 않아 함께 꺼진다.
//!
//! **해제 조건**(둘 다): (1) 앱 ACL 매니페스트(`tauri_build::Attributes::app_manifest` — 앱 명령마다 권한)로 앱 명령을 `main` 창에만 허용해
//! 로컬 출처라도 다른 창·하위 프레임에서는 거절되게 하고(모의 실행기 시험: 코노티 창 라벨의 로컬 출처 요청 거절), (2) Windows 러너에서 개발
//! 서버 기능 빌드의 자체 시험(`scripts/embed-selftest.py` — 페이지가 앱 자산 출처 iframe 을 넣고 `app_frame_no_ipc` 를 본다)이 통과해 iframe
//! 우회가 막힘을 실제로 확인한다. 그때 [`supported_on`] 에 `"windows"` 를 더하고 SECURITY.md·CHANGELOG 를 고친다.

pub mod handoff;
pub mod inject;
pub mod policy;
#[cfg(feature = "dev-server")]
pub mod selftest;
pub mod window;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, Url};

use self::handoff::HandoffErr;
use self::inject::InitScript;
use self::policy::{EndReason, Nav, NewWin, Origin};
use self::window::Observer;
use crate::account_login::http::TokenPair;
use crate::account_login::{diag, Login, LoginState};

/// 화면에 보내는 상태 이벤트
pub const EVENT: &str = "embed-state";
/// 화면이 아는 오류 코드(문구는 `src/loginText.ts` 의 `EMBED_ERR` — 시험이 대조한다)
pub const ERROR_CODES: [&str; 7] = ["SIGNED_OUT", "NET", "UNAVAILABLE", "RATE_LIMITED", "SERVER", "HTTP", "WINDOW"];
/// 끝 화면의 이유(문구는 `EMBED_END`)
pub const END_REASONS: [&str; 2] = ["logout", "ended"];
/// 끝 화면(`ended`)을 보고 저절로 다시 받는 최소 간격
pub const AUTO_REOPEN_GAP: Duration = Duration::from_secs(10 * 60);

/// 이 빌드가 코노티 창을 만들 수 있나 — 컴파일 시점에 정한다(Windows 빌드는 거짓 · 머리 주석의 해제 조건)
#[cfg(target_os = "windows")]
pub const BUILD_ALLOWS: bool = false;
#[cfg(not(target_os = "windows"))]
pub const BUILD_ALLOWS: bool = true;

/// 이 OS(`std::env::consts::OS` 꼴)에서 코노티 창을 켜나 — 순수 함수(시험이 OS 를 넣어 본다). 지금은 하위 프레임 우회가 막힘을 확인한
/// macOS 만
pub fn supported_on(os: &str) -> bool {
    os == "macos"
}

/// 코노티 창을 쓸 수 있나 — 런타임 판정 한 곳(컴파일 시점 [`BUILD_ALLOWS`] ∧ [`supported_on`]). 거짓이면 상태가 늘 `unavailable`
pub fn available() -> bool {
    BUILD_ALLOWS && supported_on(std::env::consts::OS)
}

/// 코노티 창 상태(화면·이벤트) — 토큰은 어떤 꼴로도 없다
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EmbedState {
    /// 이 플랫폼에서는 코노티 창을 쓸 수 없다([`available`] 거짓 — 화면 문구 `EMBED.platformSoon`)
    Unavailable,
    Closed,
    /// 자식 세션을 받는 중
    Opening,
    Open,
    /// 창이 끝 화면을 보이는 중(`logout` · `ended`)
    Ended {
        reason: String,
    },
    Error {
        code: String,
    },
}

/// 바깥 일(서버·창) — 앱은 [`TauriShell`], 시험은 가짜
pub trait Shell: Send + Sync {
    /// web-handoff — 로그인한 서버의 웹 출처와 자식 토큰
    fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr>;
    /// 코노티 창을 (다시) 만든다 — 옛 창은 닫고 그 자리에. 스크립트는 여기서 창으로 넘어가고 사본은 지워진다
    fn show(&self, label: &str, origin: &Origin, script: InitScript) -> Result<(), ()>;
    /// 그 창이 살아 있으면 앞으로 가져온다
    fn focus(&self, label: &str) -> bool;
    /// 코노티 창을 모두 닫는다
    fn close_all(&self);
    /// PC 로그인이 살아 있나
    fn signed_in(&self) -> bool;
    /// 벽시계(밀리초) — 주입 기한
    fn now_ms(&self) -> i64;
}

struct Inner {
    /// 이 플랫폼에서 쓸 수 있나([`available`] — 거짓이면 상태가 늘 `Unavailable`)
    available: bool,
    state: EmbedState,
    /// 자식 세션을 받거나 창을 만드는 중(겹쳐 누르지 않게) — 상태는 `Opening`
    busy: bool,
    /// 여는 중에 닫기·PC 로그아웃·앱 종료가 왔다 — 생성이 끝나면 곧바로 닫고 `Closed` 로
    close_req: bool,
    /// 여는 중인 새 창의 라벨(만들어지는 사이 사용자가 그 창을 닫으면 닫기 요청으로)
    opening: Option<String>,
    /// 창 번호(라벨 `conoti-web-<n>`)
    gen: u64,
    /// 지금 창의 라벨
    label: Option<String>,
    /// 끝 화면을 보고 저절로 다시 받은 때
    last_auto: Option<Instant>,
}

pub struct Embed {
    inner: Mutex<Inner>,
    emitted: Mutex<Option<EmbedState>>,
    emit: RwLock<Option<Box<dyn Fn(&EmbedState) + Send + Sync>>>,
}

impl Embed {
    /// 이 플랫폼의 판정([`available`])으로
    pub fn new() -> Arc<Embed> {
        Embed::for_platform(available())
    }

    /// 플랫폼 판정을 받아(시험이 Windows 를 흉내 낸다)
    pub fn for_platform(available: bool) -> Arc<Embed> {
        let state = if available { EmbedState::Closed } else { EmbedState::Unavailable };
        Arc::new(Embed {
            inner: Mutex::new(Inner { available, state, busy: false, close_req: false, opening: None, gen: 0, label: None, last_auto: None }),
            emitted: Mutex::new(None),
            emit: RwLock::new(None),
        })
    }

    pub fn set_emit(&self, f: Box<dyn Fn(&EmbedState) + Send + Sync>) {
        if let Ok(mut e) = self.emit.write() {
            *e = Some(f);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> EmbedState {
        self.lock().state.clone()
    }

    /// 지금 창의 라벨
    #[cfg(test)]
    pub fn label(&self) -> Option<String> {
        self.lock().label.clone()
    }

    fn publish(&self) {
        let s = self.state();
        let mut last = self.emitted.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&s) {
            return;
        }
        *last = Some(s.clone());
        drop(last);
        if let Ok(e) = self.emit.read() {
            if let Some(f) = e.as_ref() {
                f(&s);
            }
        }
    }

    /// [코노티 열기] — 열린 창이 있으면 앞으로, 없으면 자식 세션을 받아 새 창. 서버를 부르므로 배경 스레드에서 부른다.
    /// 이 플랫폼에서 쓸 수 없으면([`available`]) 서버를 부르지 않고 `Unavailable`. 여는 사이 닫기 요청이 오면(머리 주석) 결과는 `Closed`
    pub fn open(&self, shell: &dyn Shell) -> EmbedState {
        let label = {
            let mut i = self.lock();
            if !i.available {
                return EmbedState::Unavailable;
            }
            if i.busy {
                return i.state.clone();
            }
            if i.state == EmbedState::Open {
                if let Some(l) = i.label.clone() {
                    if shell.focus(&l) {
                        return EmbedState::Open;
                    }
                }
            }
            i.busy = true;
            i.close_req = false;
            i.gen += 1;
            i.state = EmbedState::Opening;
            let l = format!("{}-{}", window::LABEL_PREFIX, i.gen);
            i.opening = Some(l.clone());
            l
        };
        self.publish();
        // Ok(참) = 창을 만들었다 · Ok(거짓) = 받는 사이 닫기 요청이 와서 만들지 않았다
        let r: Result<bool, HandoffErr> = match shell.handoff() {
            // 받는 사이 로그아웃했으면 쓰지 않는다(서버는 부모와 함께 자식도 끝냈다)
            Ok((_, child)) if !shell.signed_in() => {
                drop(child);
                Err(HandoffErr::SignedOut)
            }
            Ok((_, child)) if self.lock().close_req => {
                drop(child);
                Ok(false)
            }
            Ok((origin, child)) => {
                let script = inject::script(&origin, &child, shell.now_ms() + inject::INJECT_WINDOW_MS);
                drop(child);
                shell.show(&label, &origin, script).map(|_| true).map_err(|_| HandoffErr::Code("WINDOW"))
            }
            Err(e) => Err(e),
        };
        let signed_out = r == Err(HandoffErr::SignedOut);
        // 창을 만든 뒤에도 PC 로그인이 살아 있나(로그아웃 사건의 처리 스레드보다 먼저 끝났을 때) — 잠금 밖에서 묻는다
        let still_in = r == Ok(true) && shell.signed_in();
        let close_now = {
            let mut i = self.lock();
            i.busy = false;
            i.opening = None;
            let req = std::mem::take(&mut i.close_req);
            match r {
                Ok(true) if !req && still_in => {
                    i.label = Some(label);
                    i.state = EmbedState::Open;
                    false
                }
                Ok(_) => {
                    // 열던 중 닫기·로그아웃·종료(또는 창을 만든 사이 로그아웃) — 만든 창(있으면)을 곧바로 닫고 닫힘으로
                    i.label = None;
                    i.state = EmbedState::Closed;
                    true
                }
                Err(_) if req => {
                    // 실패했어도 닫기 요청이 먼저 — 사용자가 본 대로 닫힘
                    i.label = None;
                    i.state = EmbedState::Closed;
                    true
                }
                Err(e) => {
                    debug_assert!(ERROR_CODES.contains(&e.code()));
                    if e == HandoffErr::Code("WINDOW") {
                        i.label = None; // 옛 창은 새 창을 만들며 닫았다 — 그 닫힘 사건이 이 오류를 덮지 않게
                    }
                    i.state = EmbedState::Error { code: e.code().to_string() };
                    false
                }
            }
        };
        if close_now || signed_out {
            if close_now {
                diag("코노티 창을 여는 중에 닫기 요청 — 만든 창을 닫음");
            }
            shell.close_all();
            self.lock().label = None;
        }
        self.publish();
        self.state()
    }

    /// 창이 끝 화면으로 갔다 — 저절로 한 번 다시 받을 차례면 참(부른 쪽이 배경 스레드에서 [`Embed::open`]). 여는 중이면 다시 받지 않는다
    pub fn ended(&self, label: &str, reason: EndReason, now: Instant, signed_in: bool) -> bool {
        let again = {
            let mut i = self.lock();
            if i.label.as_deref() != Some(label) {
                return false; // 닫히는 옛 창
            }
            debug_assert!(END_REASONS.contains(&reason.as_str()));
            i.state = EmbedState::Ended { reason: reason.as_str().to_string() };
            let again = reason == EndReason::Ended && signed_in && !i.busy && i.last_auto.is_none_or(|t| now.duration_since(t) >= AUTO_REOPEN_GAP);
            if again {
                i.last_auto = Some(now);
            }
            again
        };
        diag(&format!("코노티 창 끝 화면 r={} · 다시 받기 {again}", reason.as_str()));
        self.publish();
        again
    }

    /// 창이 닫혔다(사용자가 닫음·다시 만들며 닫음) — 지금 창이면 닫힘 상태로(여는 중이면 `Opening` 그대로 — 새 창을 만들며 옛 창을 닫은
    /// 것). 여는 중인 새 창이 닫혔으면 닫기 요청으로
    pub fn window_gone(&self, label: &str) {
        {
            let mut i = self.lock();
            if i.opening.as_deref() == Some(label) {
                i.close_req = true;
                return;
            }
            if i.label.as_deref() != Some(label) {
                return;
            }
            i.label = None;
            if !i.busy {
                i.state = EmbedState::Closed;
            }
        }
        self.publish();
    }

    /// 창을 닫는다(사용자 · PC 로그아웃). 여는 중이면 닫기 요청을 남긴다 — 생성이 끝나는 즉시 닫힌다(`open` 이 `Closed` 로)
    pub fn close(&self, shell: &dyn Shell) -> EmbedState {
        {
            let mut i = self.lock();
            if !i.available {
                return EmbedState::Unavailable;
            }
            if i.busy {
                i.close_req = true;
            }
        }
        shell.close_all();
        {
            let mut i = self.lock();
            i.label = None;
            if !i.busy {
                i.state = EmbedState::Closed;
            }
        }
        self.publish();
        self.state()
    }

    /// 로그인 상태가 바뀌었다 — 로그인 중(되살리기 포함)이 아니면 창을 닫는다(여는 중이면 닫기 요청)
    pub fn login_changed(&self, shell: &dyn Shell, s: &LoginState) {
        if keeps_window(s) {
            return;
        }
        let had = {
            let i = self.lock();
            i.available && (i.label.is_some() || i.busy || i.state != EmbedState::Closed)
        };
        if had {
            diag("PC 로그인이 끝나 코노티 창을 닫음");
            self.close(shell);
        }
    }

    /// 앱이 끝날 때 — 메모리의 상태만(창은 앱과 함께 끝나고, 비공개 웹뷰라 지울 디스크 데이터가 없다). 여는 중이면 닫기 요청도
    pub fn on_exit(&self) {
        let mut i = self.lock();
        if i.busy {
            i.close_req = true;
        }
        i.label = None;
        if i.available {
            i.state = EmbedState::Closed;
        }
    }
}

fn keeps_window(s: &LoginState) -> bool {
    matches!(s, LoginState::SignedIn { .. } | LoginState::SigningIn { .. })
}

// ── 앱에 걸기 ────────────────────────────────────────────────────────────────

/// 운영 바깥 일 — 로그인 코어·Tauri 창·시스템 브라우저
pub struct TauriShell {
    app: AppHandle,
}

impl TauriShell {
    pub fn new(app: &AppHandle) -> TauriShell {
        TauriShell { app: app.clone() }
    }

    fn login(&self) -> Option<Arc<Login>> {
        self.app.try_state::<Arc<Login>>().map(|l| l.inner().clone())
    }
}

impl Shell for TauriShell {
    fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr> {
        let login = self.login().ok_or(HandoffErr::SignedOut)?;
        handoff::request(&login)
    }

    fn show(&self, label: &str, origin: &Origin, script: InitScript) -> Result<(), ()> {
        if !available() {
            // 이 빌드(Windows)는 코노티 창을 만들지 않는다 — 머리 주석의 해제 조건 전에는 이 길로 창이 생기지 않게 여기서도 막는다
            drop(script);
            return Err(());
        }
        let mut geom = None;
        for (l, w) in self.app.webview_windows() {
            if window::is_embed_label(&l) {
                if geom.is_none() {
                    geom = window::geom_of(&w);
                }
                let _ = w.destroy();
            }
        }
        let Some(embed) = self.app.try_state::<Arc<Embed>>().map(|e| e.inner().clone()) else { return Err(()) };
        let obs: Arc<dyn Observer> = Arc::new(AppObserver { app: self.app.clone(), embed });
        match window::build(&self.app, label, origin, &origin.start_url(), script, obs, geom) {
            Ok(w) => {
                let _ = w.set_focus();
                Ok(())
            }
            Err(e) => {
                diag(&format!("코노티 창을 만들지 못함 — {e}"));
                Err(())
            }
        }
    }

    fn focus(&self, label: &str) -> bool {
        match self.app.get_webview_window(label) {
            Some(w) => {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
                true
            }
            None => false,
        }
    }

    fn close_all(&self) {
        for (l, w) in self.app.webview_windows() {
            if window::is_embed_label(&l) {
                let _ = w.destroy();
            }
        }
    }

    fn signed_in(&self) -> bool {
        self.login().is_some_and(|l| matches!(l.state(), LoginState::SignedIn { .. }))
    }

    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

/// 운영 창의 관찰자 — 끝 화면이면 상태(필요하면 다시 받기), 허용된 새 창이면 시스템 브라우저. 진단 기록에는 스킴만(주소는 적지 않는다)
struct AppObserver {
    app: AppHandle,
    embed: Arc<Embed>,
}

impl Observer for AppObserver {
    fn nav(&self, label: &str, url: &Url, decision: Nav) {
        match decision {
            Nav::Stay => {}
            Nav::Block => diag(&format!("코노티 창 이동 막음 ({})", url.scheme())),
            Nav::Ended(reason) => {
                let shell = TauriShell::new(&self.app);
                if self.embed.ended(label, reason, Instant::now(), shell.signed_in()) {
                    let (e, app) = (self.embed.clone(), self.app.clone());
                    let _ = std::thread::Builder::new().name("embed-reopen".into()).spawn(move || {
                        e.open(&TauriShell::new(&app));
                    });
                }
            }
        }
    }

    fn new_window(&self, _label: &str, url: &Url, decision: &NewWin) {
        match decision {
            NewWin::External(s) => {
                let (app, s) = (self.app.clone(), s.clone());
                let _ = std::thread::Builder::new().name("embed-open-url".into()).spawn(move || {
                    use tauri_plugin_opener::OpenerExt;
                    if app.opener().open_url(s, None::<&str>).is_err() {
                        diag("코노티 창의 새 창 주소를 시스템 브라우저로 열지 못함");
                    }
                });
            }
            NewWin::Block => diag(&format!("코노티 창 새 창 막음 ({})", url.scheme())),
            NewWin::Throttled => diag("코노티 창 새 창 버림 (횟수 제한)"),
        }
    }
}

/// 앱이 켤 때 — 상태를 Tauri 에 맡기고 화면 이벤트를 잇는다(창은 사용자가 열 때만)
pub fn install(app: &AppHandle) {
    use tauri::Emitter;
    let e = Embed::new();
    let h = app.clone();
    e.set_emit(Box::new(move |s: &EmbedState| {
        let _ = h.emit(EVENT, s);
    }));
    app.manage(e);
}

/// 로그인 상태 이벤트마다(`account_login::spawn`) — 로그아웃·끝난 로그인이면 창을 닫는다. 로그인 코어의 잠금 안에서 불릴 수 있어 배경 스레드로
pub fn on_login(app: &AppHandle, s: &LoginState) {
    if keeps_window(s) {
        return;
    }
    let Some(e) = app.try_state::<Arc<Embed>>().map(|e| e.inner().clone()) else { return };
    let (app, s) = (app.clone(), s.clone());
    let _ = std::thread::Builder::new().name("embed-login".into()).spawn(move || e.login_changed(&TauriShell::new(&app), &s));
}

/// 창 이벤트(`lib.rs` 의 `on_window_event`) — 코노티 창이 닫히면 상태를 정리한다
pub fn on_window_event(app: &AppHandle, label: &str, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::Destroyed = event {
        if let Some(e) = app.try_state::<Arc<Embed>>() {
            e.window_gone(label);
        }
    }
}

/// 앱이 끝날 때
pub fn on_exit(app: &AppHandle) {
    if let Some(e) = app.try_state::<Arc<Embed>>() {
        e.on_exit();
    }
}

type St<'a> = tauri::State<'a, Arc<Embed>>;

#[tauri::command]
pub fn embed_state(embed: St) -> EmbedState {
    embed.state()
}

/// [코노티 열기] — 곧바로 돌아오지 않고 자식 세션을 받아 창을 만든 뒤의 상태(그사이 `embed-state` 이벤트도 간다)
#[tauri::command]
pub async fn embed_open(app: AppHandle) -> Result<EmbedState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let e = app.state::<Arc<Embed>>().inner().clone();
        e.open(&TauriShell::new(&app))
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn embed_close(app: AppHandle) -> Result<EmbedState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let e = app.state::<Arc<Embed>>().inner().clone();
        e.close(&TauriShell::new(&app))
    })
    .await
    .map_err(|e| e.to_string())
}
