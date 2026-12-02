//! 웹뷰 셸 시험 — 이동·새 창 판정 표(퍼센트 디코딩·mailto 칸), 새 창 횟수 제한, 주입 스크립트(이스케이프·조건 — node 가 있으면 실제
//! JS 로 · 버퍼 재할당 없음), web-handoff(로그인 코어의 가짜 서버), 상태 기계(가짜 창 · 여는 중 닫기·로그아웃 경합 · 플랫폼 꺼짐),
//! 창 배선(기록기로 설정값·처리기를 직접), 모의 실행기로 만든 창의 IPC 거절, 권한 파일, 운영 빌드 출처, 자체 시험 판정(개발 서버 기능 빌드).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::Url;

use super::handoff::{self, HandoffErr};
use super::inject::{self, js_str, js_str_len, InitScript};
use super::policy::{self, EndReason, Nav, NewWin, Origin, Throttle};
use super::window::{self, NavFn, NewWinFn, Observer, Sink, TitleFn};
use super::*;
use crate::account_login::http::TokenPair;
use crate::account_login::secret::Secret;
use crate::account_login::tests::{diag_lines, is_out, refresh_sent, rig, two_after_rotation};
use crate::account_login::LoginState;

fn u(s: &str) -> Url {
    Url::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
}

fn prod() -> Origin {
    Origin::for_server("prod")
}

fn pair(a: &str, r: &str) -> TokenPair {
    TokenPair { access: Secret::new(a.into()), refresh: Secret::new(r.into()) }
}

// ── 같은 창 이동 판정(표) ─────────────────────────────────────────────────────

#[test]
fn navigation_stays_only_on_exact_origin_under_app() {
    let o = prod();
    let stay = [
        "https://conoti.app/app/",
        "https://conoti.app/app",
        "https://conoti.app/app/rooms/12?tab=notice#top",
        "https://conoti.app/app/?embed=desktop",
        "https://CONOTI.APP/app/x",          // 호스트는 파서가 소문자로
        "https://conoti.app:443/app/x",      // 기본 포트는 없는 것과 같다
        "https://conoti.app/app/a/../b",     // 파서가 정리 → /app/b
        "https://conoti.app/app/%2e%2e/app/x", // %2e%2e 도 정리 → /app/x
        "about:blank",
        "about:srcdoc",
    ];
    for s in stay {
        assert_eq!(policy::nav(&u(s), &o), Nav::Stay, "{s}");
    }
    let block = [
        "http://conoti.app/app/",                 // 스킴
        "https://conoti.app:8443/app/",           // 포트
        "https://user@conoti.app/app/",           // 사용자 정보
        concat!("https://user:", "pw@conoti.app/app/"),
        "https://conoti.app.evil.com/app/",       // 접미 속임
        "https://evilconoti.app/app/",            // 접두 속임
        "https://www.conoti.app/app/",            // 하위 도메인
        "https://conoti.app./app/",               // 끝 점
        "https://xn--cnoti-jua.app/app/",         // 유니코드 호스트(punycode)
        "https://cönoti.app/app/",
        "https://conoti.app/",                    // /app/ 밖
        "https://conoti.app/apps/",
        "https://conoti.app/app-x/",
        "https://conoti.app/privacy",
        "https://conoti.app/app/../admin",        // 정리하면 /admin
        "https://conoti.app/app/%2e%2e/admin",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<script>1</script>",
        "blob:https://conoti.app/0b5c",
        "about:config",
        "conoti://app/",
        "http://127.0.0.1:5000/app/",
        "https://dev.conoti.app/app/",            // 운영 출처의 창은 개발 서버로 가지 않는다
    ];
    for s in block {
        assert_eq!(policy::nav(&u(s), &o), Nav::Block, "{s}");
    }
}

#[test]
fn ended_page_is_shown_and_reported() {
    let o = prod();
    assert_eq!(policy::nav(&u("https://conoti.app/app/embed-ended?r=logout"), &o), Nav::Ended(EndReason::Logout));
    assert_eq!(policy::nav(&u("https://conoti.app/app/embed-ended?r=ended"), &o), Nav::Ended(EndReason::Ended));
    assert_eq!(policy::nav(&u("https://conoti.app/app/embed-ended"), &o), Nav::Ended(EndReason::Ended), "이유 없음 = 끝남");
    assert_eq!(policy::nav(&u("https://conoti.app/app/embed-ended?r=weird"), &o), Nav::Ended(EndReason::Ended));
    // 다른 출처의 같은 경로는 끝 화면이 아니다(막음)
    assert_eq!(policy::nav(&u("https://evil.example/app/embed-ended?r=logout"), &o), Nav::Block);
    assert_eq!(policy::nav(&u("https://conoti.app/app/embed-ended/x?r=logout"), &o), Nav::Stay);
}

#[test]
fn loopback_origin_is_exact_too() {
    let o = Origin::loopback(5123);
    assert_eq!(o.serialize(), "http://127.0.0.1:5123");
    assert_eq!(o.start_url().as_str(), "http://127.0.0.1:5123/app/?embed=desktop");
    assert_eq!(policy::nav(&u("http://127.0.0.1:5123/app/x"), &o), Nav::Stay);
    for s in ["http://127.0.0.1:5124/app/", "http://localhost:5123/app/", "https://127.0.0.1:5123/app/", "http://127.0.0.1/app/", "http://127.0.0.1:5123/outside"] {
        assert_eq!(policy::nav(&u(s), &o), Nav::Block, "{s}");
    }
}

#[test]
fn production_start_url() {
    assert_eq!(prod().serialize(), "https://conoti.app");
    assert_eq!(prod().start_url().as_str(), "https://conoti.app/app/?embed=desktop");
}

// ── 새 창 판정(표) ───────────────────────────────────────────────────────────

#[test]
fn new_windows_go_out_only_for_https_mailto_tel() {
    let out = [
        "https://example.com/x?y=1",
        "https://conoti.app/privacy",
        "https://apps.apple.com/account/subscriptions",
        "https://xn--9n2bp8q.com/",                 // IDN(punycode) 공개 도메인
        "mailto:help@example.com",
        "mailto:help@example.com?subject=hi",
        "tel:+82-10-1234-5678",
        "tel:010.1234.5678",
    ];
    for s in out {
        assert_eq!(policy::new_window(&u(s)), NewWin::External(u(s).to_string()), "{s}");
    }
    let block = [
        "http://example.com/",                       // http
        "javascript:alert(1)",
        "file:///C:/Windows/win.ini",
        "data:text/html,hi",
        "blob:https://conoti.app/1",
        "about:blank",
        "ftp://example.com/",
        "conoti://open",
        "ms-settings:privacy",
        "https://user@example.com/",                 // 사용자 정보
        "https://127.0.0.1/",                        // IP
        "https://[::1]/",
        "https://192.168.0.10:8080/admin",
        "https://localhost/",
        "https://app.localhost/",
        "https://intranet/",                         // 점 없는 이름
        "https://example.123/",                      // 숫자만인 끝 이름표
        "https://example.com/cb#code=abc",           // 조각의 코드
        "https://example.com/cb#/x?code=abc",
        "https://example.com/cb#access_token=a&x=1",
        "https://example.com/cb#state=1&id_token=z",
        "https://example.com/cb#token",
        "https://example.com/cb?refresh_token=z",     // 질의의 토큰
        "https://example.com/cb?Access_Token=z",
        "mailto:",                                   // 받는 사람 없음
        "mailto:noatsign",
        "tel:",
        "tel:+82<script>",
    ];
    for s in block {
        let Ok(url) = Url::parse(s) else { continue }; // 파서가 거절하면 웹뷰도 못 넘긴다
        assert_eq!(policy::new_window(&url), NewWin::Block, "{s}");
    }
    // 길이 상한
    let long = format!("https://example.com/{}", "a".repeat(policy::MAX_URL));
    assert_eq!(policy::new_window(&u(&long)), NewWin::Block);
    // 질의의 code 는 흔한 이름이라 막지 않는다(조각의 code 만 — 계약 §10 `#code`)
    assert!(matches!(policy::new_window(&u("https://example.com/x?code=1")), NewWin::External(_)));
}

/// 독립 리뷰가 찾은 우회 — 퍼센트 인코딩(겹 인코딩 포함)·대문자·다른 구분자로 감춘 비밀, mailto 의 다른 칸·줄바꿈
#[test]
fn hidden_secrets_and_mailto_fields_are_blocked() {
    // 'c' 를 DECODE_ROUNDS+1 겹 인코딩(`%63` → `%2563` → `%252563` …) — 다 안 풀리면 막음
    let deep = format!("https://example.com/#%{}63ode=x", "25".repeat(policy::DECODE_ROUNDS));
    let body_long = format!("mailto:a@example.com?body={}", "x".repeat(policy::MAILTO_BODY_MAX + 1));
    let subject_long = format!("mailto:a@example.com?subject={}", "y".repeat(policy::MAILTO_SUBJECT_MAX + 1));
    let many_to = format!("mailto:{}", ["a@example.com"; policy::MAILTO_MAX_TO + 1].join(","));
    let block: Vec<&str> = vec![
        "https://example.com/#%63ode=abc",            // 조각의 인코딩
        "https://example.com/#cod%65=abc",
        "https://example.com/#%2563ode=abc",          // 겹 인코딩
        "https://example.com/#%252563ode=abc",        // 세 겹
        "https://evil.com/x#/cb?id%5Ftoken=x",        // 조각 안의 질의
        "https://example.com/#CODE=abc",              // 대문자(소문자로 바꿔 본다)
        "https://example.com/#State=1&Access_Token=z",
        "https://example.com/#x=1;Refresh_Token=z",
        "https://example.com/#%20code=abc",           // 앞 빈칸
        "https://example.com/#a%23token=1",           // 풀면 # 구분자
        "https://evil.com/?access%5Ftoken=x",         // 질의의 인코딩
        "https://evil.com/?access%255Ftoken=x",       // 질의의 겹 인코딩
        "https://example.com/?x=1;id_token=z",        // 질의의 ; 구분자
        &deep,
        "mailto:a@example.com?attach=/etc/passwd",   // mailto 의 다른 칸
        "mailto:a@example.com?attachment=x",
        "mailto:a@example.com?bcc=c@example.com",
        "mailto:a@example.com?cc=c@example.com",
        "mailto:a@example.com?to=c@example.com",
        "mailto:a@example.com?%61ttach=x",           // 인코딩한 칸 이름
        "mailto:a@example.com%0d%0aBcc:c@example.com", // 머리 끼워 넣기
        "mailto:a@example.com%250d%250aBcc:c@example.com",
        "mailto:a@example.com?body=%0d%0a",
        "mailto:a@example.com?subject=a%0Ab",
        "mailto:a@example.com?subject=a%09b",          // 제어 문자(탭)
        "mailto:a@example.com?subject=x&subject=y",    // 같은 칸 두 번
        &body_long,
        &subject_long,
        &many_to,
        "mailto:a@localhost",                          // 공개 도메인 아님
        "mailto:a@127.0.0.1",
        "mailto:a@example.com#frag",
        "mailto:a%20b@example.com",
        "mailto:.a@example.com",
        "tel:+82%0d%0a",
        "tel:+82%3Cscript%3E",
        "tel:+82?x=1",
    ];
    for s in block {
        assert_eq!(policy::new_window(&u(s)), NewWin::Block, "{s}");
    }
    let out = [
        "mailto:help@example.com?subject=hi&body=hello%20there%2C%20%ED%95%9C%EA%B8%80",
        "mailto:a@example.com,b@example.org",
        "mailto:a@example.com,%20b@example.org",
        "mailto:help@example.com?SUBJECT=hi",
        "mailto:first.last+tag@sub.example.co.kr",
        "https://example.com/#section-2",               // 평범한 조각
        "https://example.com/#/settings?tab=1&mode=dark",
        "https://example.com/?q=%E3%85%8B%E3%85%8B",
        "https://example.com/docs#codec",              // 이름이 code 로 시작할 뿐
        "https://example.com/#tokens=1",
        "tel:+1;phone-context=example.com",
    ];
    for s in out {
        assert_eq!(policy::new_window(&u(s)), NewWin::External(u(s).to_string()), "{s}");
    }
    // 푸는 함수 — 겹 인코딩은 끝까지, 끝없이 풀리면 None
    assert_eq!(policy::decode_all("%2563ode").as_deref(), Some("code"));
    assert_eq!(policy::decode_all("100%").as_deref(), Some("100%"), "꼬리의 % 는 그대로");
    assert_eq!(policy::decode_all("%zz%4").as_deref(), Some("%zz%4"));
    assert_eq!(policy::decode_all(&format!("%{}41", "25".repeat(policy::DECODE_ROUNDS - 1))).as_deref(), Some("A"), "DECODE_ROUNDS 겹까지는 푼다");
    assert_eq!(policy::decode_all(&format!("%{}41", "25".repeat(policy::DECODE_ROUNDS))), None, "그보다 깊으면 None(막음)");
}

#[test]
fn new_window_throttle_keeps_a_gap_and_a_minute_cap() {
    let s = |x: f64| Duration::from_secs_f64(x);
    let mut t = Throttle::default();
    let t0 = Instant::now();
    assert!(t.allow(t0));
    assert!(!t.allow(t0 + s(0.2)), "간격 안");
    assert!(!t.allow(t0 + s(1.49)), "간격 안 — 버린 것은 세지 않는다");
    assert_eq!(policy::NEW_WINDOW_GAP, s(1.5));
    for k in 1..policy::NEW_WINDOW_PER_MIN {
        assert!(t.allow(t0 + s(1.5 * k as f64)), "{k}");
    }
    assert!(!t.allow(t0 + s(9.0)), "분당 상한 {}", policy::NEW_WINDOW_PER_MIN);
    assert!(!t.allow(t0 + s(59.9)));
    assert!(t.allow(t0 + s(60.0)), "가장 오래된 것이 1분을 넘으면 다시");
    assert!(!t.allow(t0 + s(60.5)));
}

// ── 주입 스크립트 ────────────────────────────────────────────────────────────

#[test]
fn js_str_escapes_everything_that_could_break_out() {
    let cases = [
        "plain.abc-DEF_123",
        "q\"uote",
        "a'pos",
        "back\\slash",
        "</script><script>alert(1)</script>",
        "<!-- x -->",
        "line\nbreak\r\t\u{0}",
        "\u{2028}\u{2029}",
        "é한글😀",
        "${x}`tpl`",
        "",
    ];
    for c in cases {
        let s = js_str(c);
        assert!(s.starts_with('"') && s.ends_with('"'));
        let inner = &s[1..s.len() - 1];
        for bad in ['"', '\'', '\\', '<', '>', '\n', '\r', '\u{2028}', '\u{2029}', '`'] {
            if bad == '\\' {
                // 역슬래시는 \uXXXX 의 머리로만 나온다
                assert!(inner.split('\\').skip(1).all(|p| p.starts_with('u') && p.len() >= 5), "{c:?} → {s}");
            } else {
                assert!(!inner.contains(bad), "{c:?} → {s}");
            }
        }
        assert!(inner.is_ascii(), "{c:?}");
        // JSON 으로도 정확히 같은 값
        assert_eq!(serde_json::from_str::<String>(&s).unwrap(), c, "{c:?}");
    }
}

#[test]
fn script_guards_and_values() {
    let child = pair("acc.e30.sig", "rt_child_refresh_value_0123456789");
    let s = inject::script(&prod(), &child, 1_900_000_000_000);
    let t = s.expose();
    assert!(t.contains("if(window.top!==window)return;"), "메인 프레임만(Windows 는 하위 프레임에도 붙는다)");
    assert!(t.contains("if(location.origin!==\"https://conoti.app\")return;"), "정확한 출처");
    assert!(t.contains("p!==\"/app\"&&p.indexOf(\"/app/\")!==0"), "/app 아래만");
    assert!(t.contains(&format!("if(p==={})return;", js_str(policy::ENDED_PATH))), "끝 화면에는 넣지 않는다");
    assert!(t.contains("Date.now()<1900000000000"), "기한");
    assert!(t.contains(&js_str(inject::MARK_KEY)), "창마다 한 번 표식");
    assert!(t.contains(&js_str(inject::GLOBAL)) && t.contains("v:1"));
    assert!(t.contains(&js_str("acc.e30.sig")) && t.contains(&js_str("rt_child_refresh_value_0123456789")));
    // Debug 에 값이 없다
    let d = format!("{s:?} {child:?}");
    assert!(!d.contains("acc.e30.sig") && !d.contains("rt_child_refresh"), "{d}");
    // 개발 서버 기능 빌드의 dev 출처도 정확히 그 출처만
    if crate::relay::DEV_SERVER_BUILD {
        let dev = inject::script(&Origin::for_server("dev"), &child, 1);
        assert!(dev.expose().contains(&format!("location.origin!=={}", js_str(&Origin::for_server("dev").serialize()))));
        assert_ne!(Origin::for_server("dev"), prod());
    }
}

/// Rust 쪽 토큰 사본 — 스크립트 버퍼는 토큰 길이로 계산한 정확한 용량 하나(재할당 없음 = 옛 버퍼를 지우지 않고 놓는 일 없음),
/// 창에 넘길 때는 그 버퍼를 복사 없이 옮긴다
#[test]
fn script_buffer_is_exact_and_moved_not_copied() {
    let long_ascii = "a".repeat(5000);
    let long_wide = "😀\u{2028}é".repeat(700);
    for (a, r) in [("", ""), ("acc.e30.sig", "rt_x"), (long_ascii.as_str(), long_wide.as_str()), (long_wide.as_str(), "x'\"\\</script>")] {
        let s = inject::script(&prod(), &pair(a, r), 1_900_000_000_000);
        assert_eq!(s.expose().len(), s.capacity(), "버퍼가 다시 할당되지 않았다(길이 = 처음 잡은 용량) a={} r={}", a.len(), r.len());
        assert!(s.expose().contains(&js_str(a)) && s.expose().contains(&js_str(r)));
    }
    for c in ["", "plain", "q\"'\\", "😀", "\u{2028}\u{0}", "é한글", &long_wide] {
        assert_eq!(js_str(c).len(), js_str_len(c), "{c:?}");
    }
    let s = inject::script(&prod(), &pair("acc.move", "rt_move"), 1);
    let (ptr, len) = (s.expose().as_ptr(), s.expose().len());
    let moved = s.into_webview();
    assert_eq!((moved.as_ptr(), moved.len()), (ptr, len), "복사가 아니라 같은 버퍼를 옮긴다");
}

/// 실제 JS 엔진으로 — node 가 있으면 가짜 window·location·sessionStorage 위에서 스크립트를 돌려 본다(없으면 건너뜀)
#[test]
fn script_runs_in_a_real_js_engine() {
    let access = "a.b'c\"d\\e</script>\u{2028}f😀";
    let refresh = "rt_\u{2029}x'\"<!--";
    let s = inject::script(&prod(), &pair(access, refresh), 5_000);
    let harness = format!(
        r#"
const SCRIPT = {script};
function run(env) {{
  const store = new Map(env.store || []);
  const win = {{}};
  win.top = env.top ? win : {{}};
  if (env.throwStorage) Object.defineProperty(win, 'sessionStorage', {{ get() {{ throw new Error('denied'); }} }});
  else win.sessionStorage = {{ getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)) }};
  const loc = {{ origin: env.origin, pathname: env.path }};
  const D = {{ now: () => env.now }};
  new Function('window', 'location', 'Date', SCRIPT)(win, loc, D);
  const d = Object.getOwnPropertyDescriptor(win, '__CONOTI_EMBED__');
  let removed = null;
  if (d) {{ delete win.__CONOTI_EMBED__; removed = win.__CONOTI_EMBED__ === undefined; }}
  return {{ injected: !!d, v: d ? d.value.v : null, access: d ? d.value.access_token : null, refresh: d ? d.value.refresh_token : null,
    enumerable: d ? d.enumerable : null, frozen: d ? Object.isFrozen(d.value) : null, removed, mark: store.has('conoti.embed.inj') ? store.get('conoti.embed.inj') : null }};
}}
const base = {{ top: true, origin: 'https://conoti.app', path: '/app/', now: 1000 }};
const out = {{
  ok: run(base),
  marked: run({{ ...base, store: [['conoti.embed.inj', '1']] }}),
  app_exact: run({{ ...base, path: '/app' }}),
  frame: run({{ ...base, top: false }}),
  evil_suffix: run({{ ...base, origin: 'https://conoti.app.evil.com' }}),
  http: run({{ ...base, origin: 'http://conoti.app' }}),
  port: run({{ ...base, origin: 'https://conoti.app:8443' }}),
  opaque: run({{ ...base, origin: 'null' }}),
  outside: run({{ ...base, path: '/apps/x' }}),
  root: run({{ ...base, path: '/' }}),
  ended: run({{ ...base, path: '/app/embed-ended' }}),
  late: run({{ ...base, now: 5000 }}),
  no_storage: run({{ ...base, throwStorage: true }}),
}};
process.stdout.write(JSON.stringify(out));
"#,
        script = serde_json::to_string(s.expose()).unwrap()
    );
    let out = std::process::Command::new(if cfg!(windows) { "node.exe" } else { "node" })
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(harness.as_bytes())?;
            c.wait_with_output()
        });
    let Ok(out) = out else {
        eprintln!("node 없음 — 실제 JS 엔진 확인을 건너뜀");
        return;
    };
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ok = &v["ok"];
    assert_eq!(ok["injected"], json!(true));
    assert_eq!(ok["v"], json!(1));
    assert_eq!(ok["access"], json!(access), "이스케이프 왕복 — 정확히 같은 값");
    assert_eq!(ok["refresh"], json!(refresh));
    assert_eq!(ok["enumerable"], json!(false));
    assert_eq!(ok["frozen"], json!(true));
    assert_eq!(ok["removed"], json!(true), "웹이 delete 로 지울 수 있다");
    assert_eq!(ok["mark"], json!("1"), "창마다 한 번 표식");
    assert_eq!(v["app_exact"]["injected"], json!(true));
    assert_eq!(v["no_storage"]["injected"], json!(true), "저장소를 못 쓰면 기한만으로");
    for k in ["marked", "frame", "evil_suffix", "http", "port", "opaque", "outside", "root", "ended", "late"] {
        assert_eq!(v[k]["injected"], json!(false), "{k}");
    }
    assert_eq!(v["frame"]["mark"], Value::Null, "하위 프레임은 표식도 남기지 않는다");
}

// ── web-handoff(로그인 코어의 가짜 서버) ─────────────────────────────────────

fn handoff_calls(r: &crate::account_login::tests::Rig) -> usize {
    r.calls("POST /v1/auth/web-handoff")
}

fn force(r: &crate::account_login::tests::Rig, path: &str, status: u16, code: &str) {
    r.fake.st.lock().unwrap().force.push_back((path.into(), status, code.into(), None));
}

#[test]
fn handoff_returns_a_child_session_from_desktop_access() {
    let r = rig();
    r.sign_in();
    let parent_access = r.login.access_token().unwrap();
    let (origin, child) = handoff::request(&r.login).expect("자식 세션");
    assert_eq!(origin, prod());
    {
        let st = r.fake.st.lock().unwrap();
        let (_, h, body) = st.calls.iter().rev().find(|(c, ..)| c == "POST /v1/auth/web-handoff").unwrap();
        assert_eq!(h.get("authorization").map(String::as_str), Some(format!("Bearer {}", parent_access.expose()).as_str()), "데스크톱 access 로");
        assert_eq!(body, &Value::Null, "본문 없음");
        assert!(h.get("x-client").is_some() && h.get("x-app-version").is_none());
        // 자식은 별도 계열이고 부모에 묶였다
        let (fam_child, _) = st.rts.get(child.refresh.expose()).cloned().unwrap();
        assert!(st.parents.contains_key(&fam_child));
    }
    assert!(!child.access.ct_eq(&parent_access), "부모 access 가 아니다");
    assert_ne!(Some(child.refresh.expose().to_string()), r.stored(), "부모 refresh 가 아니다");
    // 자식 토큰은 진단 기록에 없다
    let lines = diag_lines();
    assert!(lines.iter().all(|l| !l.contains(child.access.expose()) && !l.contains(child.refresh.expose())));
    assert!(lines.iter().any(|l| l == "웹뷰 자식 세션 받음"));
    assert!(matches!(r.login.state(), LoginState::SignedIn { .. }));
}

#[test]
fn one_child_per_parent_and_child_cannot_hand_off() {
    let r = rig();
    r.sign_in();
    let (_, first) = handoff::request(&r.login).unwrap();
    let (_, second) = handoff::request(&r.login).unwrap();
    let api = r.fake.api();
    let e = api.refresh(&first.refresh).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (401, "SESSION_REVOKED"), "새 자식이 옛 자식을 폐기");
    assert!(api.refresh(&second.refresh).is_ok());
    // 자식의 access 로는 web-handoff 를 못 한다(24시간 자식이 다른 자식을 만들 수 없다)
    let (_, third) = handoff::request(&r.login).unwrap();
    let e = api.web_handoff(&third.access).unwrap_err();
    assert_eq!(e.status, 404);
}

#[test]
fn desktop_logout_ends_the_child_too() {
    let r = rig();
    r.sign_in();
    let (_, child) = handoff::request(&r.login).unwrap();
    assert!(is_out(&r.login.logout(), Some("logged_out")));
    let e = r.fake.api().refresh(&child.refresh).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (401, "SESSION_REVOKED"), "부모 계열 폐기 → 자식도");
}

#[test]
fn handoff_401_refreshes_once_then_retries() {
    // 다른 인스턴스가 회전 — a 의 메모리 access 는 서버에서 죽었다
    let (a, _b) = two_after_rotation("embed401");
    let n = refresh_sent(&a).len();
    let (_, child) = handoff::request(&a.login).expect("401 → 갱신 → 다시");
    assert!(!child.refresh.expose().is_empty());
    assert_eq!(handoff_calls(&a), 2, "첫 시도 401 · 다시 한 번");
    assert_eq!(refresh_sent(&a).len(), n + 1, "갱신은 한 번");
    assert!(a.fake.st.lock().unwrap().fams.values().filter(|v| !**v).count() == 0, "재사용 감지로 끊긴 계열이 없다");
}

#[test]
fn handoff_session_revoked_is_settled_by_refresh() {
    // 계열이 살아 있으면 — access 의 401 SESSION_REVOKED(계약 밖)도 한 번 갱신해 다시 → 성공, 로그인 유지
    let r = rig();
    r.sign_in();
    r.fake.advance(31);
    force(&r, "/v1/auth/web-handoff", 401, "SESSION_REVOKED");
    assert!(handoff::request(&r.login).is_ok());
    assert_eq!((handoff_calls(&r), r.calls("POST /v1/auth/refresh")), (2, 1));
    assert!(matches!(r.login.state(), LoginState::SignedIn { .. }));
    // 계열이 폐기됐으면 — 갱신이 SESSION_REVOKED → 로그아웃 상태(revoked), 저장 값도 지운다
    r.fake.advance(31);
    for v in r.fake.st.lock().unwrap().fams.values_mut() {
        *v = false;
    }
    assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::SignedOut);
    assert!(is_out(&r.login.state(), Some("revoked")));
    assert!(r.stored().is_none());
    // 로그인하지 않았으면 서버를 부르지 않는다
    let n = r.fake.st.lock().unwrap().calls.len();
    assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::SignedOut);
    assert_eq!(r.fake.st.lock().unwrap().calls.len(), n);
}

#[test]
fn handoff_errors_map_to_codes_and_keep_login() {
    let r = rig();
    r.sign_in();
    for (status, code, want) in [
        (404u16, "NOT_FOUND", "UNAVAILABLE"),
        (429, "RATE_LIMITED", "RATE_LIMITED"),
        (503, "HTTP", "SERVER"),
        (500, "INTERNAL", "SERVER"),
        (400, "VALIDATION_ERROR", "HTTP"),
        (403, "FORBIDDEN", "HTTP"),
    ] {
        force(&r, "/v1/auth/web-handoff", status, code);
        assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::Code(want), "{status} {code}");
        assert!(matches!(r.login.state(), LoginState::SignedIn { .. }), "{status} 뒤에도 로그인 유지");
    }
    // 두 번 다 401 — 그 요청의 오류(HTTP), 로그인 유지
    force(&r, "/v1/auth/web-handoff", 401, "UNAUTHENTICATED");
    force(&r, "/v1/auth/web-handoff", 401, "UNAUTHENTICATED");
    assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::Code("HTTP"));
    assert!(matches!(r.login.state(), LoginState::SignedIn { .. }));
    // 서버가 꺼짐 — 망 오류
    r.fake.halt();
    assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::Code("NET"));
    for c in ["UNAVAILABLE", "RATE_LIMITED", "SERVER", "HTTP", "NET", "SIGNED_OUT"] {
        assert!(ERROR_CODES.contains(&c));
    }
}

#[test]
fn feature_switch_off_is_unavailable() {
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().enabled = false;
    assert_eq!(handoff::request(&r.login).unwrap_err(), HandoffErr::Code("UNAVAILABLE"));
}

// ── 상태 기계(가짜 창) ───────────────────────────────────────────────────────

#[derive(Default)]
struct FakeShell {
    results: Mutex<VecDeque<Result<(Origin, TokenPair), HandoffErr>>>,
    handoffs: AtomicUsize,
    /// 만든 창(라벨, 스크립트 원문)
    shown: Mutex<Vec<(String, String)>>,
    live: Mutex<Vec<String>>,
    focused: AtomicUsize,
    closes: AtomicUsize,
    signed_out: AtomicBool,
    show_fails: AtomicBool,
    slow: AtomicBool,
}

impl FakeShell {
    fn push_ok(&self, a: &str, r: &str) {
        self.results.lock().unwrap().push_back(Ok((prod(), pair(a, r))));
    }
    fn push_err(&self, e: HandoffErr) {
        self.results.lock().unwrap().push_back(Err(e));
    }
}

impl Shell for FakeShell {
    fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr> {
        self.handoffs.fetch_add(1, Ordering::SeqCst);
        if self.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
        }
        self.results.lock().unwrap().pop_front().unwrap_or(Err(HandoffErr::Code("HTTP")))
    }
    fn show(&self, label: &str, _origin: &Origin, script: InitScript) -> Result<(), ()> {
        if self.show_fails.load(Ordering::SeqCst) {
            return Err(());
        }
        self.shown.lock().unwrap().push((label.into(), script.expose().into()));
        let mut l = self.live.lock().unwrap();
        l.clear();
        l.push(label.into());
        Ok(())
    }
    fn focus(&self, label: &str) -> bool {
        let ok = self.live.lock().unwrap().iter().any(|l| l == label);
        if ok {
            self.focused.fetch_add(1, Ordering::SeqCst);
        }
        ok
    }
    fn close_all(&self) {
        self.closes.fetch_add(1, Ordering::SeqCst);
        self.live.lock().unwrap().clear();
    }
    fn signed_in(&self) -> bool {
        !self.signed_out.load(Ordering::SeqCst)
    }
    fn now_ms(&self) -> i64 {
        1_000
    }
}

/// 상태 기계 시험은 창을 쓸 수 있는 플랫폼으로 고정한다(Windows 러너에서도 같은 판정을 본다 — 플랫폼 꺼짐은 따로 시험)
fn embed_with_events() -> (Arc<Embed>, Arc<Mutex<Vec<EmbedState>>>) {
    let e = Embed::for_platform(true);
    let ev = Arc::new(Mutex::new(Vec::new()));
    let ev2 = ev.clone();
    e.set_emit(Box::new(move |s: &EmbedState| ev2.lock().unwrap().push(s.clone())));
    (e, ev)
}

#[test]
fn open_injects_child_and_reuses_the_open_window() {
    let (e, ev) = embed_with_events();
    let sh = FakeShell::default();
    sh.push_ok("acc.child.x", "rt_child_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Open);
    assert_eq!(*ev.lock().unwrap(), vec![EmbedState::Opening, EmbedState::Open]);
    let shown = sh.shown.lock().unwrap().clone();
    assert_eq!(shown.len(), 1);
    assert!(window::is_embed_label(&shown[0].0));
    assert_eq!(e.label().as_deref(), Some(shown[0].0.as_str()));
    assert!(shown[0].1.contains(&js_str("rt_child_0123456789abcdef")));
    assert!(shown[0].1.contains(&format!("Date.now()<{}", 1_000 + inject::INJECT_WINDOW_MS)));
    // 열린 창이 있으면 앞으로만(새로 받지 않는다)
    assert_eq!(e.open(&sh), EmbedState::Open);
    assert_eq!(sh.handoffs.load(Ordering::SeqCst), 1);
    assert_eq!(sh.focused.load(Ordering::SeqCst), 1);
    // 사용자가 닫음 → 닫힘, 다시 열면 새 자식·새 라벨
    e.window_gone(&shown[0].0);
    assert_eq!(e.state(), EmbedState::Closed);
    sh.push_ok("acc.child.y", "rt_child_second_0123456789");
    assert_eq!(e.open(&sh), EmbedState::Open);
    let shown = sh.shown.lock().unwrap().clone();
    assert_eq!(shown.len(), 2);
    assert_ne!(shown[0].0, shown[1].0, "옛 창과 라벨이 겹치지 않는다");
}

#[test]
fn open_errors_become_codes() {
    let (e, _) = embed_with_events();
    let sh = FakeShell::default();
    for (err, code) in [(HandoffErr::Code("UNAVAILABLE"), "UNAVAILABLE"), (HandoffErr::Code("NET"), "NET"), (HandoffErr::Code("RATE_LIMITED"), "RATE_LIMITED")] {
        sh.push_err(err);
        assert_eq!(e.open(&sh), EmbedState::Error { code: code.into() });
        assert!(sh.shown.lock().unwrap().is_empty());
    }
    // 로그인이 끝났다 — 창도 닫는다
    sh.push_err(HandoffErr::SignedOut);
    assert_eq!(e.open(&sh), EmbedState::Error { code: "SIGNED_OUT".into() });
    assert_eq!(sh.closes.load(Ordering::SeqCst), 1);
    // 받는 사이 로그아웃 — 받은 자식은 쓰지 않는다
    sh.signed_out.store(true, Ordering::SeqCst);
    sh.push_ok("acc.late.x", "rt_late_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Error { code: "SIGNED_OUT".into() });
    assert!(sh.shown.lock().unwrap().is_empty());
    // 창을 못 만듦
    sh.signed_out.store(false, Ordering::SeqCst);
    sh.show_fails.store(true, Ordering::SeqCst);
    sh.push_ok("acc.w.x", "rt_w_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Error { code: "WINDOW".into() });
    assert_eq!(e.label(), None);
}

#[test]
fn ended_logout_never_reopens_and_ended_reopens_once_per_gap() {
    let (e, _) = embed_with_events();
    let sh = FakeShell::default();
    sh.push_ok("acc.a.x", "rt_a_0123456789abcdef");
    e.open(&sh);
    let label = e.label().unwrap();
    let t0 = Instant::now();
    // 웹뷰 안 로그아웃 — 다시 받지 않는다
    assert!(!e.ended(&label, EndReason::Logout, t0, true));
    assert_eq!(e.state(), EmbedState::Ended { reason: "logout".into() });
    // 서버가 끝냄 — PC 로그인이 살아 있으면 한 번
    assert!(e.ended(&label, EndReason::Ended, t0, true));
    assert_eq!(e.state(), EmbedState::Ended { reason: "ended".into() });
    assert!(!e.ended(&label, EndReason::Ended, t0 + Duration::from_secs(60), true), "간격 안 두 번째는 끝 화면 그대로");
    assert!(e.ended(&label, EndReason::Ended, t0 + AUTO_REOPEN_GAP, true));
    // PC 로그인이 없으면 다시 받지 않는다
    assert!(!e.ended(&label, EndReason::Ended, t0 + AUTO_REOPEN_GAP * 3, false));
    // 닫히는 옛 창의 끝 화면은 무시
    assert!(!e.ended("conoti-web-999", EndReason::Ended, t0 + AUTO_REOPEN_GAP * 5, true));
    // 끝 화면 뒤 [코노티 열기] — 새로 받아 새 창
    sh.push_ok("acc.b.x", "rt_b_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Open);
    assert_eq!(sh.handoffs.load(Ordering::SeqCst), 2);
    assert_ne!(e.label().unwrap(), label);
    // 옛 창이 닫힌 사건은 지금 창을 건드리지 않는다
    e.window_gone(&label);
    assert_eq!(e.state(), EmbedState::Open);
}

#[test]
fn login_end_closes_window_and_signed_in_keeps_it() {
    let (e, _) = embed_with_events();
    let sh = FakeShell::default();
    sh.push_ok("acc.a.x", "rt_a_0123456789abcdef");
    e.open(&sh);
    e.login_changed(&sh, &LoginState::SigningIn { silent: true, until_ms: None });
    assert_eq!((e.state(), sh.closes.load(Ordering::SeqCst)), (EmbedState::Open, 0));
    for s in [LoginState::SignedOut { reason: Some("revoked".into()) }, LoginState::Unavailable, LoginState::Error { code: "STORE_DELETE".into() }] {
        sh.push_ok("acc.b.x", "rt_b_0123456789abcdef");
        e.open(&sh);
        let n = sh.closes.load(Ordering::SeqCst);
        e.login_changed(&sh, &s);
        assert_eq!(e.state(), EmbedState::Closed, "{s:?}");
        assert_eq!(sh.closes.load(Ordering::SeqCst), n + 1);
        assert!(sh.live.lock().unwrap().is_empty());
    }
    // 이미 닫혀 있으면 아무것도 안 한다
    let n = sh.closes.load(Ordering::SeqCst);
    e.login_changed(&sh, &LoginState::SignedOut { reason: None });
    assert_eq!(sh.closes.load(Ordering::SeqCst), n);
    e.on_exit();
    assert_eq!(e.state(), EmbedState::Closed);
}

#[test]
fn second_click_while_opening_does_not_hand_off_twice() {
    let (e, _) = embed_with_events();
    let sh = Arc::new(FakeShell::default());
    sh.slow.store(true, Ordering::SeqCst);
    sh.push_ok("acc.a.x", "rt_a_0123456789abcdef");
    let (e2, sh2) = (e.clone(), sh.clone());
    let h = std::thread::spawn(move || e2.open(&*sh2));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(e.open(&*sh), EmbedState::Opening);
    assert_eq!(h.join().unwrap(), EmbedState::Open);
    assert_eq!(sh.handoffs.load(Ordering::SeqCst), 1);
}

// ── 여는 중 닫기·로그아웃·종료 경합(독립 리뷰 재현 → 정식 시험) ──────────────

/// 창을 받거나 만드는 도중에 사건을 끼워 넣는 가짜 창
#[derive(Clone, Copy, Debug, PartialEq)]
enum Race {
    /// 창을 만드는 사이 PC 로그아웃(로그인 사건 처리가 창 생성보다 먼저 끝남)
    LogoutDuringShow,
    /// 창을 만드는 사이 사용자가 [창 닫기]
    CloseDuringShow,
    /// 창을 만드는 사이 앱 종료
    ExitDuringShow,
    /// 만든 새 창을 그 사이 사용자가 닫음(Destroyed 가 먼저 옴)
    NewWindowGoneDuringShow,
    /// 창을 만든 뒤 PC 로그아웃(로그인 사건 처리 스레드는 아직)
    SignedOutAfterShow,
    /// 자식 세션을 받는 사이 PC 로그아웃
    LogoutDuringHandoff,
    /// 자식 세션을 받는 사이 [창 닫기] — 창을 아예 만들지 않는다
    CloseDuringHandoff,
}

struct RaceShell {
    inner: FakeShell,
    embed: Arc<Embed>,
    race: Race,
    fired: AtomicBool,
}

impl RaceShell {
    fn new(embed: &Arc<Embed>, race: Race) -> RaceShell {
        RaceShell { inner: FakeShell::default(), embed: embed.clone(), race, fired: AtomicBool::new(false) }
    }
    fn once(&self) -> bool {
        !self.fired.swap(true, Ordering::SeqCst)
    }
    fn logout(&self) {
        self.inner.signed_out.store(true, Ordering::SeqCst);
        self.embed.login_changed(self, &LoginState::SignedOut { reason: None });
    }
}

impl Shell for RaceShell {
    fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr> {
        let r = self.inner.handoff();
        match self.race {
            Race::LogoutDuringHandoff if self.once() => self.logout(),
            Race::CloseDuringHandoff if self.once() => {
                self.embed.close(self);
            }
            _ => {}
        }
        r
    }
    fn show(&self, label: &str, origin: &Origin, script: InitScript) -> Result<(), ()> {
        let first = self.once();
        match self.race {
            Race::LogoutDuringShow if first => self.logout(),
            Race::CloseDuringShow if first => {
                self.embed.close(self);
            }
            Race::ExitDuringShow if first => self.embed.on_exit(),
            _ => {}
        }
        let r = self.inner.show(label, origin, script); // 창 생성은 사건 뒤에 끝난다
        match self.race {
            Race::NewWindowGoneDuringShow if first => {
                self.inner.live.lock().unwrap().retain(|l| l != label);
                self.embed.window_gone(label);
            }
            Race::SignedOutAfterShow if first => self.inner.signed_out.store(true, Ordering::SeqCst),
            _ => {}
        }
        r
    }
    fn focus(&self, l: &str) -> bool {
        self.inner.focus(l)
    }
    fn close_all(&self) {
        self.inner.close_all()
    }
    fn signed_in(&self) -> bool {
        self.inner.signed_in()
    }
    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }
}

#[test]
fn close_logout_or_exit_while_opening_ends_closed_with_no_window() {
    for race in [
        Race::LogoutDuringShow,
        Race::CloseDuringShow,
        Race::ExitDuringShow,
        Race::NewWindowGoneDuringShow,
        Race::SignedOutAfterShow,
        Race::LogoutDuringHandoff,
        Race::CloseDuringHandoff,
    ] {
        let (e, ev) = embed_with_events();
        let sh = RaceShell::new(&e, race);
        sh.inner.push_ok("acc.r.x", "rt_r_0123456789abcdef");
        assert_eq!(e.open(&sh), EmbedState::Closed, "{race:?}");
        assert_eq!(e.state(), EmbedState::Closed, "{race:?}");
        assert!(sh.inner.live.lock().unwrap().is_empty(), "{race:?} — 살아 있는 창이 없다");
        assert_eq!(e.label(), None, "{race:?}");
        if matches!(race, Race::CloseDuringHandoff | Race::LogoutDuringHandoff) {
            assert!(sh.inner.shown.lock().unwrap().is_empty(), "{race:?} — 받는 사이 닫으면 창을 만들지 않는다");
        }
        assert_eq!(ev.lock().unwrap().last(), Some(&EmbedState::Closed), "{race:?} — 화면도 닫힘으로");
        assert!(!ev.lock().unwrap().contains(&EmbedState::Open), "{race:?} — 열림을 거치지 않는다");
        // 닫기 요청은 그 한 번으로 끝 — 다시 열면 평소대로(로그인이 살아 있으면)
        sh.inner.signed_out.store(false, Ordering::SeqCst);
        sh.inner.push_ok("acc.r2.x", "rt_r2_0123456789abcdef");
        assert_eq!(e.open(&sh), EmbedState::Open, "{race:?} — 다음 열기는 정상");
        assert_eq!(sh.inner.live.lock().unwrap().len(), 1);
    }
}

/// 여는 중(busy)에는 끝 화면 사건이 저절로 다시 받기를 부르지 않는다(겹친 받기 방지 — `ended` 의 busy 검사)
#[test]
fn ended_while_reopening_does_not_trigger_another_reopen() {
    struct EndedDuringHandoff {
        inner: FakeShell,
        embed: Arc<Embed>,
        old: String,
        at: Instant,
        again: Mutex<Option<bool>>,
    }
    impl Shell for EndedDuringHandoff {
        fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr> {
            *self.again.lock().unwrap() = Some(self.embed.ended(&self.old, EndReason::Ended, self.at, true));
            self.inner.handoff()
        }
        fn show(&self, l: &str, o: &Origin, s: InitScript) -> Result<(), ()> {
            self.inner.show(l, o, s)
        }
        fn focus(&self, l: &str) -> bool {
            self.inner.focus(l)
        }
        fn close_all(&self) {
            self.inner.close_all()
        }
        fn signed_in(&self) -> bool {
            true
        }
        fn now_ms(&self) -> i64 {
            1_000
        }
    }
    let (e, _) = embed_with_events();
    let first = FakeShell::default();
    first.push_ok("acc.a.x", "rt_a_0123456789abcdef");
    e.open(&first);
    let old = e.label().unwrap();
    // 웹뷰 안 로그아웃 → 끝 화면(다시 받지 않음) → 사용자가 [코노티 열기] — 받는 사이 옛 창이 `ended` 끝 화면을 알린다
    assert!(!e.ended(&old, EndReason::Logout, Instant::now(), true));
    let sh = EndedDuringHandoff { inner: FakeShell::default(), embed: e.clone(), old, at: Instant::now() + AUTO_REOPEN_GAP * 2, again: Mutex::new(None) };
    sh.inner.push_ok("acc.b.x", "rt_b_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Open);
    assert_eq!(*sh.again.lock().unwrap(), Some(false), "여는 중의 끝 화면은 다시 받기를 부르지 않는다");
    assert_eq!(sh.inner.handoffs.load(Ordering::SeqCst), 1);
}

/// 새 창을 만들며 옛 창을 닫은 사건(Destroyed)이 여는 중 상태를 닫힘으로 덮지 않는다(`window_gone` 의 busy 검사)
#[test]
fn old_window_destroyed_while_opening_keeps_opening() {
    struct ReplaceShell {
        inner: FakeShell,
        embed: Arc<Embed>,
        old: String,
        seen: Mutex<Option<EmbedState>>,
    }
    impl Shell for ReplaceShell {
        fn handoff(&self) -> Result<(Origin, TokenPair), HandoffErr> {
            self.inner.handoff()
        }
        fn show(&self, l: &str, o: &Origin, s: InitScript) -> Result<(), ()> {
            self.embed.window_gone(&self.old); // 운영 `TauriShell::show` 가 옛 창을 destroy — 그 Destroyed 사건
            *self.seen.lock().unwrap() = Some(self.embed.state());
            self.inner.show(l, o, s)
        }
        fn focus(&self, _: &str) -> bool {
            false
        }
        fn close_all(&self) {
            self.inner.close_all()
        }
        fn signed_in(&self) -> bool {
            true
        }
        fn now_ms(&self) -> i64 {
            1_000
        }
    }
    let (e, ev) = embed_with_events();
    let first = FakeShell::default();
    first.push_ok("acc.a.x", "rt_a_0123456789abcdef");
    e.open(&first);
    let old = e.label().unwrap();
    assert!(!e.ended(&old, EndReason::Logout, Instant::now(), true));
    ev.lock().unwrap().clear();
    let sh = ReplaceShell { inner: FakeShell::default(), embed: e.clone(), old, seen: Mutex::new(None) };
    sh.inner.push_ok("acc.b.x", "rt_b_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Open);
    assert_eq!(*sh.seen.lock().unwrap(), Some(EmbedState::Opening), "옛 창 닫힘은 여는 중을 덮지 않는다");
    assert_eq!(*ev.lock().unwrap(), vec![EmbedState::Opening, EmbedState::Open], "화면에 닫힘이 끼지 않는다");
}

// ── 플랫폼(지금은 macOS 만) ──────────────────────────────────────────────────

#[test]
fn conoti_window_is_macos_only_for_now() {
    assert!(supported_on("macos"));
    for os in ["windows", "linux", "freebsd", "ios", "android", "", "Windows", "macOS"] {
        assert!(!supported_on(os), "{os}");
    }
    assert_eq!(BUILD_ALLOWS, !cfg!(target_os = "windows"), "컴파일 시점 — Windows 빌드는 창을 만들지 않는다");
    assert_eq!(available(), cfg!(target_os = "macos"), "이 빌드의 판정");
    assert_eq!(Embed::new().state(), if cfg!(target_os = "macos") { EmbedState::Closed } else { EmbedState::Unavailable });
}

#[test]
fn unavailable_platform_never_hands_off_or_opens() {
    let e = Embed::for_platform(false);
    let ev = Arc::new(Mutex::new(Vec::new()));
    let ev2 = ev.clone();
    e.set_emit(Box::new(move |s: &EmbedState| ev2.lock().unwrap().push(s.clone())));
    assert_eq!(e.state(), EmbedState::Unavailable);
    let sh = FakeShell::default();
    sh.push_ok("acc.w.x", "rt_w_0123456789abcdef");
    assert_eq!(e.open(&sh), EmbedState::Unavailable);
    assert_eq!(sh.handoffs.load(Ordering::SeqCst), 0, "서버에 자식 세션을 청하지 않는다");
    assert!(sh.shown.lock().unwrap().is_empty());
    assert_eq!(e.close(&sh), EmbedState::Unavailable);
    e.login_changed(&sh, &LoginState::SignedOut { reason: None });
    e.window_gone("conoti-web-1");
    e.on_exit();
    assert_eq!(sh.closes.load(Ordering::SeqCst), 0);
    assert_eq!(e.state(), EmbedState::Unavailable);
    assert!(ev.lock().unwrap().is_empty(), "상태가 바뀌지 않는다");
    assert_eq!(serde_json::to_value(EmbedState::Unavailable).unwrap(), json!({"state": "unavailable"}));
}

/// 화면 문구와 타입이 Rust 의 `unavailable` 을 안다(문구는 loginText.ts 한 곳)
#[test]
fn platform_note_is_known_to_the_screen() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let ts = std::fs::read_to_string(root.join("src/loginText.ts")).unwrap();
    let line = ts.lines().find(|l| l.trim_start().starts_with("platformSoon:")).expect("loginText.ts 의 EMBED.platformSoon");
    assert!(line.contains("Windows 에서는 곧 지원됩니다"), "{line}");
    let api = std::fs::read_to_string(root.join("src/api.ts")).unwrap();
    let ty = &api[api.find("export type EmbedState =").unwrap()..];
    assert!(ty[..ty.find(";\n").unwrap()].contains(r#"{ state: "unavailable" }"#), "api.ts EmbedState 에 unavailable");
}

#[test]
fn state_json_has_no_token_fields() {
    for s in [EmbedState::Unavailable, EmbedState::Closed, EmbedState::Opening, EmbedState::Open, EmbedState::Ended { reason: "logout".into() }, EmbedState::Error { code: "NET".into() }] {
        let v = serde_json::to_value(&s).unwrap();
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert!(keys.iter().all(|k| ["state", "reason", "code"].contains(&k.as_str())), "{v}");
    }
    assert_eq!(serde_json::to_value(EmbedState::Ended { reason: "ended".into() }).unwrap(), json!({"state": "ended", "reason": "ended"}));
}

// ── 창(모의 실행기) · 권한 파일 ──────────────────────────────────────────────

struct NullObs;
impl Observer for NullObs {
    fn nav(&self, _: &str, _: &Url, _: Nav) {}
    fn new_window(&self, _: &str, _: &Url, _: &NewWin) {}
}

#[tauri::command]
fn probe_cmd() -> u8 {
    1
}

#[test]
fn embed_window_cannot_reach_app_commands() {
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
    use tauri::webview::InvokeRequest;
    let app = mock_builder().invoke_handler(tauri::generate_handler![probe_cmd]).build(mock_context(noop_assets())).unwrap();
    let o = prod();
    let script = inject::script(&o, &pair("acc.m.x", "rt_m_0123456789abcdef"), i64::MAX);
    let w = window::build(&app, "conoti-web-1", &o, &o.start_url(), script, Arc::new(NullObs), None).expect("창");
    assert_eq!(w.label(), "conoti-web-1");
    let req = |url: &str, cmd: &str| InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: url.parse().unwrap(),
        body: InvokeBody::default(),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    for url in ["https://conoti.app/app/", "https://evil.example/"] {
        assert!(get_ipc_response(&w, req(url, "probe_cmd")).is_err(), "원격 출처는 앱 명령을 못 부른다 {url}");
        assert!(get_ipc_response(&w, req(url, "plugin:event|listen")).is_err(), "플러그인 명령도 {url}");
    }
    // 이 시험 틀이 헛돌지 않는지 — 같은 창도 로컬 출처면 명령이 닿는다
    assert!(get_ipc_response(&w, req("tauri://localhost", "probe_cmd")).is_ok());
}

/// 창 설정 기록기 — `window::configure` 가 건 값과 처리기를 그대로 받아 둔다
#[derive(Default)]
struct SinkRec {
    incognito: Option<bool>,
    drag_drop: Option<bool>,
    downloads: Option<bool>,
    script: Option<String>,
    nav: Option<NavFn>,
    new_win: Option<NewWinFn>,
    title: Option<TitleFn>,
}

impl Sink for SinkRec {
    fn incognito(mut self, on: bool) -> Self {
        self.incognito = Some(on);
        self
    }
    fn drag_drop(mut self, on: bool) -> Self {
        self.drag_drop = Some(on);
        self
    }
    fn downloads(mut self, allow: bool) -> Self {
        self.downloads = Some(allow);
        self
    }
    fn init_script(mut self, script: String) -> Self {
        self.script = Some(script);
        self
    }
    fn on_nav(mut self, f: NavFn) -> Self {
        self.nav = Some(f);
        self
    }
    fn on_new_win(mut self, f: NewWinFn) -> Self {
        self.new_win = Some(f);
        self
    }
    fn on_title(mut self, f: TitleFn) -> Self {
        self.title = Some(f);
        self
    }
}

#[derive(Default)]
struct LogObs {
    navs: Mutex<Vec<(String, String, Nav)>>,
    news: Mutex<Vec<(String, String, NewWin)>>,
    titles: Mutex<Vec<(String, String)>>,
}

impl Observer for LogObs {
    fn nav(&self, label: &str, url: &Url, d: Nav) {
        self.navs.lock().unwrap().push((label.into(), url.to_string(), d));
    }
    fn new_window(&self, label: &str, url: &Url, d: &NewWin) {
        self.news.lock().unwrap().push((label.into(), url.to_string(), d.clone()));
    }
    fn title(&self, label: &str, t: &str) {
        self.titles.lock().unwrap().push((label.into(), t.into()));
    }
}

/// 창 배선 — 비공개 웹뷰·끌어 놓기 끔·다운로드 막음·주입 스크립트·이동 판정·새 창(늘 웹뷰 밖 + 횟수 제한)을 값과 처리기로 직접 단언한다.
/// 변이(incognito 빼기 · 이동 늘 허용 · 새 창 Allow · 다운로드 허용 · 횟수 제한 빼기) 하나라도 넣으면 여기서 깨진다
#[test]
fn window_wiring_is_locked_down() {
    let obs = Arc::new(LogObs::default());
    let o = prod();
    let script = inject::script(&o, &pair("acc.wire.x", "rt_wire_0123456789"), 1_900_000_000_000);
    let s = window::configure(SinkRec::default(), "conoti-web-7", &o, script, obs.clone());
    assert_eq!(s.incognito, Some(true), "비공개 웹뷰 — 디스크에 웹 데이터 없음");
    assert_eq!(s.drag_drop, Some(false), "끌어 놓기 처리기 끔");
    assert_eq!(s.downloads, Some(false), "다운로드 막음");
    let sc = s.script.as_deref().expect("주입 스크립트");
    assert!(sc.contains(&js_str(inject::GLOBAL)) && sc.contains(&js_str("rt_wire_0123456789")));
    // 이동 — 같은 출처 /app 아래·끝 화면만 남기고, 앱 자산 출처(하위 프레임 우회)·바깥은 막는다
    let nav = s.nav.as_ref().expect("이동 처리기");
    let cases = [
        ("https://conoti.app/app/rooms", true, Nav::Stay),
        ("https://conoti.app/app/embed-ended?r=logout", true, Nav::Ended(EndReason::Logout)),
        ("https://evil.example/app/", false, Nav::Block),
        ("tauri://localhost/", false, Nav::Block),
        ("http://tauri.localhost/", false, Nav::Block),
        ("https://tauri.localhost/index.html", false, Nav::Block),
        ("ipc://localhost/x", false, Nav::Block),
    ];
    for (url, allow, _) in cases {
        assert_eq!(nav(&u(url)), allow, "{url}");
    }
    let seen = obs.navs.lock().unwrap().clone();
    assert_eq!(seen.len(), cases.len());
    for ((l, url, d), (want_url, _, want)) in seen.iter().zip(cases) {
        assert_eq!((l.as_str(), url.as_str(), *d), ("conoti-web-7", u(want_url).as_str(), want));
    }
    // 새 창 — 늘 웹뷰 밖(처리기는 거짓), 허용 주소는 관찰자에게 External, 곧바로 다음 것은 횟수 제한, 그 밖은 막음
    let nw = s.new_win.as_ref().expect("새 창 처리기");
    for url in ["https://example.com/a", "https://example.com/b", "javascript:alert(1)", "https://example.com/cb#code=1", "mailto:a@example.com"] {
        assert!(!nw(u(url)), "웹뷰 안에 새 창을 열지 않는다 {url}");
    }
    let news: Vec<(String, NewWin)> = obs.news.lock().unwrap().iter().map(|(l, _, d)| (l.clone(), d.clone())).collect();
    assert_eq!(
        news,
        vec![
            ("conoti-web-7".to_string(), NewWin::External("https://example.com/a".into())),
            ("conoti-web-7".to_string(), NewWin::Throttled),
            ("conoti-web-7".to_string(), NewWin::Block),
            ("conoti-web-7".to_string(), NewWin::Block),
            ("conoti-web-7".to_string(), NewWin::Throttled),
        ]
    );
    // 제목은 관찰자에게만(자체 시험의 보고 통로)
    (s.title.as_ref().expect("제목 처리기"))("selftest:{}".into());
    assert_eq!(*obs.titles.lock().unwrap(), vec![("conoti-web-7".to_string(), "selftest:{}".to_string())]);
    // 창마다 따로 센다 — 새 창 배선은 새 제한
    let s2 = window::configure(SinkRec::default(), "conoti-web-8", &o, inject::script(&o, &pair("a", "r"), 1), obs.clone());
    assert!(!(s2.new_win.as_ref().unwrap())(u("https://example.com/c")));
    assert_eq!(obs.news.lock().unwrap().last().map(|x| x.2.clone()), Some(NewWin::External("https://example.com/c".into())));
}

#[test]
fn capabilities_stay_on_the_main_window_only() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let mut n = 0;
    for f in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = f.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        n += 1;
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["windows"], json!(["main"]), "{p:?} — 코노티 창(원격)에 권한이 걸리면 안 된다");
        assert!(v.get("webviews").is_none() && v.get("remote").is_none() && v.get("platforms").is_none_or(|x| x.is_array()), "{p:?}");
    }
    assert!(n >= 1);
    assert!(!window::is_embed_label("main"));
    for l in ["conoti-web-1", "conoti-web-42"] {
        assert!(window::is_embed_label(l));
    }
    for l in ["conoti-web", "conoti-web-", "conoti-web-x", "conoti-webby-1"] {
        assert!(!window::is_embed_label(l), "{l}");
    }
    // 실행 중에 권한을 더하는 길도 없다(capability 를 코드로 붙이지 않는다)
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in ["lib.rs", "embed/mod.rs", "embed/window.rs", "embed/selftest.rs"] {
        assert!(!std::fs::read_to_string(src.join(f)).unwrap().contains("add_capability"), "{f}");
    }
}

#[test]
fn release_build_targets_only_production_web() {
    assert_eq!(Origin::for_server("prod").serialize(), "https://conoti.app");
    if crate::relay::DEV_SERVER_BUILD {
        let d = Origin::for_server("dev").serialize();
        assert!(d.starts_with("https://") && d != "https://conoti.app");
    } else {
        assert_eq!(Origin::for_server("dev").serialize(), "https://conoti.app", "운영 빌드는 무엇을 받든 운영 웹");
    }
}

#[test]
fn error_codes_and_reasons_are_known_to_the_screen() {
    let ts = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/loginText.ts")).unwrap();
    let block = |name: &str| -> String {
        let start = ts.find(&format!("export const {name}")).unwrap_or_else(|| panic!("loginText.ts 의 {name}"));
        let rest = &ts[start..];
        rest[..rest.find("\n};").unwrap()].to_string()
    };
    let errs = block("EMBED_ERR");
    for c in ERROR_CODES {
        assert!(errs.contains(&format!("{c}:")), "EMBED_ERR 에 {c}");
    }
    let ends = block("EMBED_END");
    for r in END_REASONS {
        assert!(ends.contains(&format!("{r}:")), "EMBED_END 에 {r}");
    }
}

// ── 자체 시험 모드(개발 서버 기능 빌드만) ─────────────────────────────────────

#[cfg(feature = "dev-server")]
mod selftest_mode {
    use super::*;
    use crate::embed::selftest::{self, Mode, Rec, FAKE_ACCESS, SELFTEST_ENV, SMOKE_KEY};

    #[test]
    fn config_accepts_only_loopback_http_or_dev_web_under_app() {
        let out = Some("/tmp/x.json".to_string());
        let ok = selftest::parse(Some("http://127.0.0.1:5123/app/?embed=desktop".into()), out.clone()).unwrap();
        assert_eq!((ok.origin, ok.mode), (Origin::loopback(5123), Mode::Scenario));
        // 웹 스모크 — 개발 서버 출처의 /app/ 아래만(이 모드에서만 개발 출처)
        let dev = Origin::for_server("dev");
        let smoke = selftest::parse(Some(format!("{}/app/?embed=desktop", dev.serialize())), out.clone()).unwrap();
        assert_eq!((smoke.origin, smoke.mode), (dev.clone(), Mode::Smoke));
        for bad in [
            format!("{}/outside", dev.serialize()),
            format!("{}/app/embed-ended", dev.serialize()),
            format!("http://{}/app/", dev.serialize().trim_start_matches("https://")),
            format!("https://u@{}/app/", dev.serialize().trim_start_matches("https://")),
            format!("{}:8443/app/", dev.serialize()),
        ] {
            assert!(selftest::parse(Some(bad.clone()), out.clone()).is_err(), "{bad}");
        }
        for bad in [
            "https://127.0.0.1:5123/app/",
            "http://localhost:5123/app/",
            "http://example.com:5123/app/",
            "http://127.0.0.1/app/",
            "http://127.0.0.1:5123/outside",
            "http://u@127.0.0.1:5123/app/",
            "https://conoti.app/app/",
            "not a url",
        ] {
            assert!(selftest::parse(Some(bad.into()), out.clone()).is_err(), "{bad}");
        }
        assert!(selftest::parse(None, out).is_err());
        assert!(selftest::parse(Some("http://127.0.0.1:5123/app/".into()), None).is_err());
        assert!(selftest::parse(Some("http://127.0.0.1:5123/app/".into()), Some("  ".into())).is_err());
    }

    #[test]
    fn marker_matches_assert_no_dev() {
        let py = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/assert-no-dev.py")).unwrap();
        assert!(py.contains("src-tauri/src/embed/selftest.rs") && py.contains("SELFTEST_ENV") && py.contains("SMOKE_KEY"), "assert-no-dev.py 가 이 표식을 읽는다");
        assert_eq!(SELFTEST_ENV, "AI_INBOX_EMBED_SELFTEST");
        assert!(selftest::smoke_probe().contains(&js_str(SMOKE_KEY)) && !selftest::smoke_probe().contains("__K__"));
    }

    fn feed_pass(rec: &Rec, refresh: &str) {
        let lbl = "conoti-web-1";
        let o = Origin::loopback(5123);
        for (s, d) in [
            ("http://127.0.0.1:5123/app/next.html", Nav::Stay),
            ("http://127.0.0.1:5123/outside", Nav::Block),
            ("https://example.org/x", Nav::Block),
            ("tauri://localhost/", Nav::Block),
        ] {
            rec.nav(lbl, &u(s), d);
        }
        for s in ["https://example.com/selftest", "mailto:a@example.com", "tel:+8210", "https://example.com/cb#code=1", "http://example.com/", "javascript:alert(1)"] {
            let url = u(s);
            rec.new_window(lbl, &url, &policy::new_window(&url));
        }
        rec.new_window(lbl, &u("https://example.com/burst"), &NewWin::External("https://example.com/burst".into()));
        rec.new_window(lbl, &u("https://example.com/burst"), &NewWin::Throttled);
        let report = json!({
            "main": {"present": true, "v": 1, "access": FAKE_ACCESS, "refresh": refresh, "removed": true},
            "frames": {"same": {"present": false}},
            "app_frames": true,
            "reload": {"present": false}, "next": {"present": false},
            "ipc": "rejected", "open_null": true,
        });
        rec.title(lbl, &format!("selftest:{report}"));
        // 끝 화면이 마지막 — 보고와 끝 화면이 모이면 결과를 쓴다(시험에서는 끝내지 않는다)
        rec.nav(lbl, &u(&format!("{}/app/embed-ended?r=logout", o.serialize())), Nav::Ended(EndReason::Logout));
    }

    #[test]
    fn verdict_passes_only_when_every_check_holds() {
        let dir = crate::account_login::tests::tmpdir("embed-selftest");
        let rec = Rec::new(dir.join("r.json"), "st-ref-1".into(), Mode::Scenario);
        feed_pass(&rec, "st-ref-1");
        let (ok, v) = rec.verdict(false);
        assert!(ok, "{v:#}");
        assert_eq!(v["checks"].as_object().unwrap().len(), 22);
        assert_eq!(v["mode"], json!("scenario"));
        let written: Value = serde_json::from_slice(&std::fs::read(dir.join("r.json")).unwrap()).unwrap();
        assert_eq!(written["ok"], json!(true));
        assert_eq!(written["ended"], json!("logout"));
        // 하나라도 어긋나면 실패
        let bad = Rec::new(dir.join("b.json"), "st-ref-2".into(), Mode::Scenario);
        feed_pass(&bad, "different");
        let (ok, v) = bad.verdict(false);
        assert!(!ok && v["checks"]["values_exact"] == json!(false));
        let empty = Rec::new(dir.join("c.json"), "x".into(), Mode::Scenario);
        assert!(!empty.verdict(true).0);
        // 앱 처리기에 명령이 닿았으면(= 창 안의 로컬 출처 문서 — iframe 우회) 실패
        let leak = Rec::new(dir.join("d.json"), "st-ref-3".into(), Mode::Scenario);
        feed_pass(&leak, "st-ref-3");
        leak.ipc("conoti_decide");
        let (ok, v) = leak.verdict(false);
        assert!(!ok && v["checks"]["app_frame_no_ipc"] == json!(false) && v["app_ipc"] == json!(["conoti_decide"]), "{v:#}");
    }

    /// 웹 스모크 — 끝 화면에서 최종 보고가 오면 끝나고, freezePrototype TypeError 가 있으면 실패, 오류 수는 관찰만
    #[test]
    fn smoke_verdict_reports_load_results() {
        let dir = crate::account_login::tests::tmpdir("embed-smoke");
        let dev = Origin::for_server("dev").serialize();
        let lbl = "conoti-web-1";
        let report = |fin: bool, path: &str, freeze: u32| {
            json!({"smoke": 1, "final": fin, "href": format!("{dev}{path}"), "path": path, "frozen_proto": true,
                   "st": {"console_error": 2, "onerror": 1, "resource_error": 0, "rejection": 0, "freeze_type_error": freeze, "docs": 2,
                          "samples": ["console: x"]}})
        };
        let rec = Rec::new(dir.join("s.json"), String::new(), Mode::Smoke);
        rec.title(lbl, &format!("selftest:{}", report(false, "/app/", 0)));
        assert!(!dir.join("s.json").exists(), "중간 보고로는 끝나지 않는다");
        rec.nav(lbl, &u(&format!("{dev}/app/embed-ended?r=ended")), Nav::Ended(EndReason::Ended));
        assert!(!dir.join("s.json").exists(), "끝 화면 이동만으로는 끝나지 않는다(최종 보고를 기다림)");
        rec.title(lbl, &format!("selftest:{}", report(true, ENDED_PATH_FOR_TEST, 0)));
        let v: Value = serde_json::from_slice(&std::fs::read(dir.join("s.json")).expect("최종 보고로 끝남")).unwrap();
        assert_eq!(v["ok"], json!(true), "{v:#}");
        assert_eq!(v["mode"], json!("smoke"));
        assert_eq!(v["observed"]["final_url"], json!(format!("{dev}{ENDED_PATH_FOR_TEST}")));
        assert_eq!((v["observed"]["console_error"].clone(), v["observed"]["onerror"].clone()), (json!(2), json!(1)), "오류 수는 관찰만(실패 아님)");
        // freezePrototype TypeError · 끝 화면 이동을 PC 가 못 봄 · 시간 초과는 실패
        let bad = Rec::new(dir.join("b.json"), String::new(), Mode::Smoke);
        bad.nav(lbl, &u(&format!("{dev}/app/embed-ended?r=ended")), Nav::Ended(EndReason::Ended));
        bad.title(lbl, &format!("selftest:{}", report(true, ENDED_PATH_FOR_TEST, 1)));
        assert_eq!(bad.verdict(false).1["checks"]["no_freeze_type_error"], json!(false));
        let spa = Rec::new(dir.join("c.json"), String::new(), Mode::Smoke);
        spa.title(lbl, &format!("selftest:{}", report(true, ENDED_PATH_FOR_TEST, 0)));
        let (ok, v) = spa.verdict(false);
        assert!(!ok && v["checks"]["ended_via_navigation"] == json!(false), "웹이 문서 이동 없이 끝 화면을 그리면 PC 상태가 모른다");
        assert!(!Rec::new(dir.join("e.json"), String::new(), Mode::Smoke).verdict(true).0);
    }

    const ENDED_PATH_FOR_TEST: &str = policy::ENDED_PATH;

    /// 관찰 스크립트가 실제 JS 엔진에서 돈다 — node 가 있으면 가짜 window 위에서 오류를 세고 freezePrototype TypeError 를 가른다(없으면 건너뜀)
    #[test]
    fn smoke_probe_counts_errors_in_a_real_js_engine() {
        let harness = format!(
            r#"
const SCRIPT = {script};
const store = new Map();
const listeners = {{}};
const timers = [];
const win = {{ sessionStorage: {{ getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)) }},
  addEventListener: (t, f) => {{ (listeners[t] = listeners[t] || []).push(f); }} }};
win.top = win;
const loc = {{ href: 'https://dev.example/app/embed-ended?r=ended', pathname: '/app/embed-ended' }};
const doc = {{ title: '' }};
const logged = [];
const cons = {{ error: (...a) => logged.push(a) }};
let now = 0;
const D = {{ now: () => now }};
class ErrorEvent {{ constructor(e) {{ this.error = e; this.message = e && e.message; }} }}
new Function('window', 'location', 'document', 'console', 'Date', 'ErrorEvent', 'setInterval', 'setTimeout', SCRIPT)(
  win, loc, doc, cons, D, ErrorEvent, (f) => timers.push(f), () => {{}});
cons.error('plain', new Error('boom'));
'use strict';
let te; try {{ const o = Object.freeze({{}}); (function(){{ 'use strict'; o.x = 1; }})(); }} catch (e) {{ te = e; }}
for (const f of listeners.error || []) f(new ErrorEvent(te));
for (const f of listeners.error || []) f({{ type: 'error' }});
for (const f of listeners.unhandledrejection || []) f({{ reason: new TypeError('Cannot assign to read only property toString of object') }});
for (const f of listeners.unhandledrejection || []) f({{ reason: 'nope' }});
for (now of [1000, 1600, 3100]) for (const f of timers) f();
process.stdout.write(JSON.stringify({{ title: doc.title, logged: logged.length }}));
"#,
            script = serde_json::to_string(&selftest::smoke_probe()).unwrap()
        );
        let out = std::process::Command::new(if cfg!(windows) { "node.exe" } else { "node" })
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin.take().unwrap().write_all(harness.as_bytes())?;
                c.wait_with_output()
            });
        let Ok(out) = out else {
            eprintln!("node 없음 — 관찰 스크립트 확인을 건너뜀");
            return;
        };
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["logged"], json!(1), "원래 console.error 도 부른다");
        let t = v["title"].as_str().unwrap();
        let r: Value = serde_json::from_str(t.strip_prefix("selftest:").expect("최종 보고")).unwrap();
        assert_eq!(r["final"], json!(true));
        assert_eq!(r["path"], json!(policy::ENDED_PATH));
        let st = &r["st"];
        assert_eq!((st["console_error"].clone(), st["onerror"].clone(), st["resource_error"].clone(), st["rejection"].clone()), (json!(1), json!(1), json!(1), json!(2)));
        assert_eq!(st["freeze_type_error"], json!(2), "얼린 객체 대입(onerror) + 읽기 전용 대입(거절) — {st}");
        assert_eq!(st["docs"], json!(1));
    }
}
