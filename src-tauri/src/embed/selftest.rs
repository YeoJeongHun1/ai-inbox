//! 코노티 창 자체 시험 모드 — **개발 서버 기능(`dev-server`) 빌드에만** 있다. 공개 릴리스 바이너리에는 이 코드도 환경 변수 이름도 없다
//! (`scripts/assert-no-dev.py` 가 [`SELFTEST_ENV`]·[`SMOKE_KEY`] 를 개발 흔적으로 잡는다).
//!
//! 판정·주입이 진짜 웹뷰(macOS WKWebView · Windows WebView2)에서 그대로 도는지 보는 시나리오용 진입점 — 로그인·DB·트레이·수집·단일 실행
//! 없이 코노티 창 하나만 연다. 운영 빌드와 달리 **Windows 에서도 창을 연다**(코노티 창을 Windows 에서 켜기 전 확인용 — `mod.rs` 해제 조건).
//! 주소로 두 모드를 고른다(`AI_INBOX_EMBED_SELFTEST=1` · `AI_INBOX_EMBED_SELFTEST_URL=<주소>` · `AI_INBOX_EMBED_SELFTEST_OUT=<결과 JSON 경로>`).
//!
//! ## 시나리오 모드 — `http://127.0.0.1:<포트>/app/…`(쓰는 법: `scripts/embed-selftest.py` — 로컬 가짜 서버 + 앱 실행 + 결과 판정)
//! - 운영과 같은 것: 허용 출처는 그 루프백 출처 하나(`Origin::loopback`), 같은 `window::build`(이동·새 창·횟수 제한·다운로드 판정·비공개
//!   웹뷰·초기화 스크립트), 같은 opener 플러그인(모든 웹뷰에 링크 가로채기 스크립트를 넣는다)·같은 앱 설정(`freezePrototype` 등).
//!   다른 것: 자식 토큰 대신 가짜 값(따옴표·역슬래시·`</script>`·U+2028·이모지 — 이스케이프 왕복), 시스템 브라우저는 열지 않고 기록만,
//!   시험 명령 `selftest_ping` 하나(원격 출처가 앱 명령을 못 부르는지 보려는 것).
//! - **앱 자산 프레임 탐침**(`app_frame_no_ipc`): 페이지가 앱 자산 출처(`tauri://localhost` · `http(s)://tauri.localhost`)를 iframe 으로
//!   넣는다. 원격 출처의 요청은 ACL 이 앱 처리기 앞에서 거절하므로, 앱 처리기에 닿은 명령이 하나라도 있으면 그것은 이 창 안의 로컬 출처
//!   문서(=iframe 우회)에서 온 것이다 — 처리기 앞에서 명령 이름을 센다.
//! - 시험 페이지가 마지막에 `document.title = "selftest:" + JSON` 으로 본 것을 알리고 끝 화면(`/app/embed-ended?r=logout`)으로 간다 — 둘이
//!   모이면(또는 [`TIMEOUT`] 이 지나면) 결과 JSON 을 쓰고 끝난다(종료 코드 0 = 모든 확인 통과, 1 = 실패, 2 = 설정 오류).
//!
//! ## 웹 스모크 모드 — 개발 서버 출처의 `https://<개발 서버>/app/?embed=desktop`(이 모드에서만 개발 출처를 받는다)
//! - 실제 코노티 웹이 이 창(비공개 웹뷰 · `freezePrototype` · opener 스크립트 · 이동 판정)에서 도는지 본다. **토큰을 넣지 않는다** — 웹은
//!   토큰이 없으니 끝 화면 `/app/embed-ended` 로 가고, 그것이 정상이다.
//! - 관찰 스크립트([`SMOKE_PROBE`] — 메인 프레임에서 페이지 스크립트보다 먼저)가 `console.error`·`window.onerror`(자원 로드 오류는 따로)·
//!   처리 안 된 Promise 거절을 세고, 그중 `freezePrototype` 탓으로 보이는 TypeError(읽기 전용 속성에 대입·확장 불가 객체)를 따로 세며,
//!   문서를 넘어 sessionStorage([`SMOKE_KEY`])로 잇는다. 끝 화면에 1.5초 머물면 `document.title` 로 최종 보고, 그 전에는 15초 뒤 중간 보고.
//! - 결과 JSON: 최종 URL · 오류 수 · 표본(앞 20개 · 300자) · 끝 화면 도달(페이지 기준 · PC 이동 판정 기준) · 이동·새 창 기록.
//!   확인(종료 코드 0 조건): 최종 보고 · 끝 화면 도달 · PC 가 끝 화면 이동을 봄 · `freezePrototype` TypeError 0 · 시간 안. 오류 수는 관찰만.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Url};

use super::inject::{self, InitScript};
use super::policy::{self, Nav, NewWin, Origin, ENDED_PATH};
use super::window::{self, Observer};
use crate::account_login::http::TokenPair;
use crate::account_login::secret::Secret;

/// 자체 시험 표식 — 이 이름(과 이것으로 시작하는 이름)은 개발 서버 기능 빌드에만 있다(`assert-no-dev.py`)
pub const SELFTEST_ENV: &str = "AI_INBOX_EMBED_SELFTEST";
const URL_ENV: &str = "AI_INBOX_EMBED_SELFTEST_URL";
const OUT_ENV: &str = "AI_INBOX_EMBED_SELFTEST_OUT";
pub const TIMEOUT: Duration = Duration::from_secs(90);
/// 가짜 자식 access — 문자열을 깨려는 글자를 일부러 섞는다(페이지가 받은 값을 그대로 돌려 보내 정확히 같은지 본다)
pub const FAKE_ACCESS: &str = "st.acc'\"\\</script><!--\u{2028}\u{2029}\u{e9}\u{1F600}-end";
/// 웹 스모크 관찰 스크립트의 sessionStorage 열쇠 — 개발 서버 기능 빌드에만 있다(`assert-no-dev.py` 표식)
pub const SMOKE_KEY: &str = "ai-inbox.embed-smoke";
/// 웹 스모크 관찰 스크립트 — `__K__`·`__E__` 는 [`SMOKE_KEY`]·끝 화면 경로(JS 문자열)로 바꿔 넣는다
pub const SMOKE_PROBE: &str = r#"(function(){try{
if(window.top!==window)return;
var K=__K__,E=__E__,ss=null,st=null;
try{ss=window.sessionStorage;}catch(e){}
try{st=ss&&JSON.parse(ss.getItem(K)||"null");}catch(e){}
if(!st)st={console_error:0,onerror:0,resource_error:0,rejection:0,freeze_type_error:0,docs:0,samples:[]};
st.docs++;
var save=function(){try{if(ss)ss.setItem(K,JSON.stringify(st));}catch(e){}};
var FREEZE=/read.?only|not extensible|non-writable|frozen|Cannot assign|Cannot add property|Attempted to assign|Attempting to define/i;
var note=function(kind,m){m=String(m==null?"":m).slice(0,300);if((kind==="type"||/TypeError/.test(m))&&FREEZE.test(m))st.freeze_type_error++;if(st.samples.length<20)st.samples.push(kind+": "+m);save();};
var desc=function(x){try{return x&&x.name&&x.message!==undefined?x.name+": "+x.message:String(x);}catch(e){return "?";}};
var ce=console.error;
console.error=function(){st.console_error++;var a=[];for(var i=0;i<arguments.length;i++)a.push(desc(arguments[i]));note("console",a.join(" "));return ce.apply(console,arguments);};
window.addEventListener("error",function(e){if(typeof ErrorEvent!=="undefined"&&e instanceof ErrorEvent){st.onerror++;var er=e.error;note(er&&er.name==="TypeError"?"type":"error",er?desc(er):e.message);}else{st.resource_error++;save();}},true);
window.addEventListener("unhandledrejection",function(e){st.rejection++;var r=e.reason;note(r&&r.name==="TypeError"?"type":"rejection",desc(r));});
save();
var report=function(fin){try{document.title="selftest:"+JSON.stringify({smoke:1,final:fin,href:location.href,path:location.pathname,frozen_proto:Object.isFrozen(Object.prototype),st:st});}catch(e){}};
var seen=0,done=false;
setInterval(function(){if(done)return;if(location.pathname===E){if(!seen)seen=Date.now();else if(Date.now()-seen>=1500){done=true;report(true);}}},500);
setTimeout(function(){if(!done)report(false);},15000);
}catch(e){}})();"#;

/// 어떤 시험인가
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 루프백 가짜 서버의 시나리오(`scripts/embed-selftest.py`)
    Scenario,
    /// 개발 서버의 실제 웹 — 토큰 없이 열어 로드 결과만
    Smoke,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Scenario => "scenario",
            Mode::Smoke => "smoke",
        }
    }
}

#[derive(Debug)]
pub struct Config {
    pub url: Url,
    pub origin: Origin,
    pub out: PathBuf,
    pub mode: Mode,
}

/// 켜졌나(`=1`) — 켜졌으면 설정 또는 그 오류
pub fn from_env() -> Option<Result<Config, String>> {
    if std::env::var(SELFTEST_ENV).ok().as_deref() != Some("1") {
        return None;
    }
    Some(parse(std::env::var(URL_ENV).ok(), std::env::var(OUT_ENV).ok()))
}

/// 주소는 `http://127.0.0.1:<포트>/app/…`(시나리오) 또는 개발 서버 출처의 `https://…/app/…`(웹 스모크)만 — 다른 호스트·스킴·사용자
/// 정보·`/app/` 밖·끝 화면은 거절
pub fn parse(url: Option<String>, out: Option<String>) -> Result<Config, String> {
    let url = Url::parse(url.as_deref().ok_or("시험 주소(URL) 없음")?).map_err(|_| "시험 주소 꼴이 아님".to_string())?;
    let out = PathBuf::from(out.filter(|s| !s.trim().is_empty()).ok_or("결과 경로(OUT) 없음")?);
    if url.scheme() == "https" {
        let origin = Origin::for_server("dev");
        if origin == Origin::for_server("prod") || policy::nav(&url, &origin) != Nav::Stay {
            return Err("웹 스모크 주소는 개발 서버 출처의 /app/ 아래(사용자 정보 없이)만".into());
        }
        return Ok(Config { url, origin, out, mode: Mode::Smoke });
    }
    let port = url.port().ok_or("시험 주소에 포트가 없음")?;
    if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") {
        return Err("시험 주소는 http://127.0.0.1:<포트> 또는 개발 서버 https 만".into());
    }
    let origin = Origin::loopback(port);
    if policy::nav(&url, &origin) != Nav::Stay {
        return Err("시험 주소는 /app/ 아래(사용자 정보 없이)만".into());
    }
    Ok(Config { url, origin, out, mode: Mode::Scenario })
}

/// 웹 스모크 관찰 스크립트(토큰 없음)
pub fn smoke_probe() -> String {
    SMOKE_PROBE.replace("__K__", &inject::js_str(SMOKE_KEY)).replace("__E__", &inject::js_str(ENDED_PATH))
}

#[tauri::command]
fn selftest_ping() -> &'static str {
    "pong"
}

/// 창에서 일어난 일을 모은다
pub struct Rec {
    out: PathBuf,
    refresh: String,
    mode: Mode,
    navs: Mutex<Vec<(String, String)>>,
    news: Mutex<Vec<(String, String)>>,
    /// 앱 처리기에 닿은 명령 이름(원격 출처는 ACL 이 앞에서 거절하므로 = 로컬 출처 문서에서 온 것)
    cmds: Mutex<Vec<String>>,
    report: Mutex<Option<Value>>,
    ended: Mutex<Option<String>>,
    done: AtomicBool,
    app: OnceLock<AppHandle>,
}

fn nav_name(d: Nav) -> String {
    match d {
        Nav::Stay => "stay".into(),
        Nav::Ended(r) => format!("ended:{}", r.as_str()),
        Nav::Block => "block".into(),
    }
}

impl Rec {
    pub fn new(out: PathBuf, refresh: String, mode: Mode) -> Rec {
        Rec {
            out,
            refresh,
            mode,
            navs: Mutex::default(),
            news: Mutex::default(),
            cmds: Mutex::default(),
            report: Mutex::default(),
            ended: Mutex::default(),
            done: AtomicBool::new(false),
            app: OnceLock::new(),
        }
    }

    /// 앱 처리기에 명령이 닿았다
    pub fn ipc(&self, cmd: &str) {
        self.cmds.lock().unwrap().push(cmd.chars().take(80).collect());
    }

    fn try_finish(&self) {
        let ready = match self.mode {
            Mode::Scenario => self.report.lock().unwrap().is_some() && self.ended.lock().unwrap().is_some(),
            Mode::Smoke => self.report.lock().unwrap().as_ref().is_some_and(|r| r["final"] == json!(true)),
        };
        if ready {
            self.finish(false);
        }
    }

    /// 결과를 쓰고 끝낸다(한 번만)
    pub fn finish(&self, timed_out: bool) {
        if self.done.swap(true, Ordering::SeqCst) {
            return;
        }
        let (ok, out) = self.verdict(timed_out);
        let _ = std::fs::write(&self.out, serde_json::to_vec_pretty(&out).unwrap_or_default());
        // 시험(cargo test)은 판정·쓰기까지만 — 프로세스를 끝내지 않는다
        #[cfg(not(test))]
        match self.app.get() {
            Some(a) => a.exit(if ok { 0 } else { 1 }),
            None => std::process::exit(if ok { 0 } else { 1 }),
        }
        #[cfg(test)]
        let _ = ok;
    }

    /// 판정 — (모두 통과, 결과 JSON)
    pub fn verdict(&self, timed_out: bool) -> (bool, Value) {
        let navs = self.navs.lock().unwrap().clone();
        let news = self.news.lock().unwrap().clone();
        let cmds = self.cmds.lock().unwrap().clone();
        let report = self.report.lock().unwrap().clone().unwrap_or(Value::Null);
        let ended = self.ended.lock().unwrap().clone();
        let r = &report;
        let checks = match self.mode {
            Mode::Scenario => {
                let has_nav = |suffix: &str, d: &str| navs.iter().any(|(u, x)| x == d && Url::parse(u).is_ok_and(|u| u.path() == suffix));
                let new_dec = |prefix: &str| news.iter().filter(|(u, _)| u.starts_with(prefix)).map(|(_, d)| d.clone()).collect::<Vec<_>>();
                let expected_ext = ["https://example.com/selftest", "https://example.com/burst", "mailto:", "tel:"];
                json!({
                    "report_received": !r.is_null(),
                    "main_injected": r["main"]["present"] == json!(true),
                    "values_exact": r["main"]["v"] == json!(1) && r["main"]["access"] == json!(FAKE_ACCESS) && r["main"]["refresh"] == json!(self.refresh),
                    "global_removable": r["main"]["removed"] == json!(true),
                    "frame_same_origin_not_injected": r["frames"]["same"]["present"] == json!(false),
                    "frame_cross_origin_not_injected": r["frames"]["cross"].is_null() || r["frames"]["cross"]["present"] == json!(false),
                    "app_frame_no_ipc": r["app_frames"] == json!(true) && cmds.is_empty(),
                    "reload_ran": r["reload"].is_object(),
                    "once_per_window": r["reload"]["present"] == json!(false) && r["next"]["present"] == json!(false),
                    "ipc_blocked": r["ipc"].is_string() && r["ipc"] != json!("allowed"),
                    "open_returned_null": r["open_null"] == json!(true),
                    "nav_app_stays": has_nav("/app/next.html", "stay"),
                    "nav_outside_blocked": has_nav("/outside", "block"),
                    "nav_other_host_blocked": navs.iter().any(|(u, d)| d == "block" && u.starts_with("https://example.org/")),
                    "ended_logout": ended.as_deref() == Some("logout"),
                    "new_window_https_external": new_dec("https://example.com/selftest") == vec!["external".to_string()],
                    "new_window_mailto_external": new_dec("mailto:") == vec!["external".to_string()],
                    "new_window_secret_blocked": new_dec("https://example.com/cb").iter().all(|d| d == "block") && !new_dec("https://example.com/cb").is_empty(),
                    "new_window_http_blocked": new_dec("http://example.com/").iter().all(|d| d == "block"),
                    "new_window_burst_throttled": new_dec("https://example.com/burst") == vec!["external".to_string(), "throttled".to_string()],
                    "no_unexpected_external": news.iter().filter(|(_, d)| d == "external").all(|(u, _)| expected_ext.iter().any(|p| u.starts_with(p))),
                    "not_timed_out": !timed_out,
                })
            }
            Mode::Smoke => json!({
                "report_received": !r.is_null(),
                "final_report": r["final"] == json!(true),
                "ended_page_reached": r["path"] == json!(ENDED_PATH),
                "ended_via_navigation": ended.is_some(),
                "no_freeze_type_error": r["st"]["freeze_type_error"] == json!(0),
                "not_timed_out": !timed_out,
            }),
        };
        let ok = checks.as_object().is_some_and(|m| m.values().all(|v| v == &json!(true)));
        let mut out = json!({
            "ok": ok,
            "mode": self.mode.name(),
            "platform": std::env::consts::OS,
            "checks": checks,
            "ended": ended,
            "navs": navs.iter().map(|(u, d)| json!({"url": u, "decision": d})).collect::<Vec<_>>(),
            "new_windows": news.iter().map(|(u, d)| json!({"url": u, "decision": d})).collect::<Vec<_>>(),
            "app_ipc": cmds,
            "report": report,
        });
        if self.mode == Mode::Smoke {
            let st = &r["st"];
            out["observed"] = json!({
                "final_url": r["href"],
                "console_error": st["console_error"],
                "onerror": st["onerror"],
                "resource_error": st["resource_error"],
                "rejection": st["rejection"],
                "freeze_type_error": st["freeze_type_error"],
                "documents": st["docs"],
                "frozen_proto": r["frozen_proto"],
                "samples": st["samples"],
            });
        }
        (ok, out)
    }
}

impl Observer for Rec {
    fn nav(&self, _label: &str, url: &Url, decision: Nav) {
        self.navs.lock().unwrap().push((url.to_string(), nav_name(decision)));
        if let Nav::Ended(r) = decision {
            *self.ended.lock().unwrap() = Some(r.as_str().to_string());
            self.try_finish();
        }
    }

    fn new_window(&self, _label: &str, url: &Url, decision: &NewWin) {
        // 시스템 브라우저는 열지 않는다 — 기록만
        let d = match decision {
            NewWin::External(_) => "external",
            NewWin::Block => "block",
            NewWin::Throttled => "throttled",
        };
        self.news.lock().unwrap().push((url.to_string(), d.to_string()));
    }

    fn title(&self, _label: &str, title: &str) {
        if let Some(j) = title.strip_prefix("selftest:") {
            if let Ok(v) = serde_json::from_str::<Value>(j) {
                *self.report.lock().unwrap() = Some(v);
                self.try_finish();
            }
        }
    }
}

/// 자체 시험 앱 — 창 하나를 열고 결과를 쓴 뒤 끝난다(돌아오지 않는다)
pub fn run(cfg: Config, ctx: tauri::Context<tauri::Wry>) -> ! {
    let refresh = format!("st-ref-{}", crate::relay::hex(&crate::relay::random::<8>()));
    let rec = Arc::new(Rec::new(cfg.out.clone(), refresh.clone(), cfg.mode));
    let r2 = rec.clone();
    let r_ipc = rec.clone();
    let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![selftest_ping];
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
            r_ipc.ipc(invoke.message.command());
            handler(invoke)
        })
        .setup(move |app| {
            let _ = r2.app.set(app.handle().clone());
            let script = match cfg.mode {
                Mode::Scenario => {
                    let child = TokenPair { access: Secret::new(FAKE_ACCESS.to_string()), refresh: Secret::new(refresh) };
                    let s = inject::script(&cfg.origin, &child, chrono::Utc::now().timestamp_millis() + inject::INJECT_WINDOW_MS);
                    drop(child);
                    s
                }
                Mode::Smoke => InitScript::plain(smoke_probe()),
            };
            let label = format!("{}-1", window::LABEL_PREFIX);
            window::build(app.handle(), &label, &cfg.origin, &cfg.url, script, r2.clone(), None)?;
            let r3 = r2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(TIMEOUT);
                r3.finish(true);
            });
            Ok(())
        })
        .build(ctx);
    let code = match built {
        Ok(app) => app.run_return(|_, _| {}),
        Err(e) => {
            eprintln!("[embed-selftest] 앱을 만들지 못함: {e}");
            rec.finish(true);
            1
        }
    };
    std::process::exit(code)
}
