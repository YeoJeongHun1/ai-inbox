//! 로그인 코어 실서버 왕복 시험 — **개발 서버만**(주소를 이 파일에 못 박는다 — 빌드 기능·설정과 무관하게 운영 서버로 가지 않는다).
//!
//! - 시험 빌드(`#[cfg(test)]`)이면서 개발 서버 기능(`dev-server`)을 켠 빌드에만 들어간다 — 공개 릴리스 빌드·그 시험에는 없다. 그리고
//!   `--ignored` + `AI_INBOX_LIVE_LOGIN=dev` 일 때만 돈다. 일회용 새 계정(dev-login `{"plan":"free","fresh":true}`)을 웹 로그인 세션으로 쓰고,
//!   끝에(실패해도) 탈퇴 `DELETE /v1/auth/account`(202)로 정리한다. 다른 계정·운영 서버는 부르지 않는다.
//! - **키체인을 부르지 않는다** — 1차 저장소는 늘 "없음"을 답하는 가짜(그래서 파일 후퇴 모드)이고, 파일은 시험 데이터 폴더
//!   (`AI_INBOX_DATA_DIR`)에만. 운영 저장소(`OsVault`)를 만들지 않는다.
//! - **브라우저를 열지 않는다** — 웹 화면 대신 시험이 웹 세션 access 로 `desktop-codes` 를 불러 받은 redirect 를 루프백에 그대로 보낸다
//!   (브라우저가 redirect 를 따라가는 요청과 같은 머리).
//! - 값(토큰·코드·verifier·dev-login 키)은 코드·출력에 없다 — dev-login 키는 파일 경로(`AI_INBOX_LIVE_DEVKEY`)로만 받아 그 파일에서 읽는다.
//!   출력은 상태 코드·오류 코드·필드 이름·시간 차만.
//!
//! ```text
//! HOME=<가짜> CARGO_HOME=~/.cargo RUSTUP_HOME=~/.rustup AI_INBOX_DATA_DIR=<시험 폴더> \
//!   AI_INBOX_LIVE_LOGIN=dev AI_INBOX_LIVE_DEVKEY=<dev-login 키 파일 경로> \
//!   cargo test --features dev-server --lib account_login::tests::live::live_dev_login -- --ignored --exact --nocapture
//! ```
//! (`live_dev_logout_after_other_instance_rotated` 도 같은 방법. 시험 바이너리를 직접 돌리면 `HOME` 만 가짜로 두면 된다)

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::super::http::{claims, ApiErr, AuthApi, Exchanged, HttpAuth, Profile, TokenPair, CLIENT_NAME, USER_AGENT};
use super::super::pkce::new_pkce;
use super::super::secret::Secret;
use super::super::store::{self, FileVault, StoreErr, StoreKind, TokenStore, Vault};
use super::super::{acct_of, err_code, mask_email, Deps, Login, LoginState};
use super::{diag_lines, query};
use crate::relay::clock::OsDice;

const WEB: &str = "https://dev.conoti.app";
const API: &str = "https://dev.conoti.app/v1";

// ── 실제 HTTP 를 그대로 쓰되 무엇을 불렀는지 적는 겉감 ─────────────────────────

type Log = Arc<Mutex<Vec<String>>>;

struct Counted {
    inner: HttpAuth,
    log: Log,
}

fn note<T>(log: &Log, what: &str, r: &Result<T, ApiErr>) {
    let s = match r {
        Ok(_) => format!("{what} ok"),
        Err(e) => format!("{what} {} {}", e.status, e.code),
    };
    log.lock().unwrap().push(s);
}

impl AuthApi for Counted {
    fn web_base(&self) -> String {
        self.inner.web_base()
    }
    fn probe(&self) -> Result<(), ApiErr> {
        let r = self.inner.probe();
        note(&self.log, "probe", &r);
        r
    }
    fn exchange(&self, code: &Secret, verifier: &Secret) -> Result<Exchanged, ApiErr> {
        let r = self.inner.exchange(code, verifier);
        note(&self.log, "exchange", &r);
        r
    }
    fn refresh(&self, refresh: &Secret) -> Result<TokenPair, ApiErr> {
        let r = self.inner.refresh(refresh);
        note(&self.log, "refresh", &r);
        r
    }
    fn logout(&self, access: &Secret, refresh: &Secret, idem: &str) -> Result<(), ApiErr> {
        let r = self.inner.logout(access, refresh, idem);
        note(&self.log, "logout", &r);
        r
    }
    fn web_handoff(&self, access: &Secret) -> Result<TokenPair, ApiErr> {
        let r = self.inner.web_handoff(access);
        note(&self.log, "handoff", &r);
        r
    }
    fn profile(&self, access: &Secret) -> Result<Profile, ApiErr> {
        let r = self.inner.profile(access);
        note(&self.log, "profile", &r);
        r
    }
}

/// 키체인 대신 — 늘 "이 OS 에 보안 저장소 없음". 저장은 파일 후퇴(표식과 함께)로 간다. 몇 번 불렸는지만 센다
struct NoKeychain(Arc<AtomicUsize>);

impl Vault for NoKeychain {
    fn kind(&self) -> StoreKind {
        StoreKind::MacosKeychain
    }
    fn get(&self, _key: &str) -> Result<Option<Secret>, StoreErr> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(StoreErr::Unavailable)
    }
    fn set(&self, _key: &str, _value: &Secret) -> Result<(), StoreErr> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(StoreErr::Unavailable)
    }
    fn delete(&self, _key: &str) -> Result<(), StoreErr> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(StoreErr::Unavailable)
    }
}

struct Rig {
    login: Arc<Login>,
    dir: PathBuf,
    off: Arc<AtomicI64>,
    log: Log,
    kc: Arc<AtomicUsize>,
    link: Arc<Mutex<Option<String>>>,
}

fn rig(base: &Path, tag: &str) -> Rig {
    let dir = base.join(tag);
    crate::paths::ensure_private_dir(&dir);
    let off = Arc::new(AtomicI64::new(0));
    let log: Log = Arc::default();
    let kc = Arc::new(AtomicUsize::new(0));
    let link: Arc<Mutex<Option<String>>> = Arc::default();
    let (o, l, k) = (off.clone(), log.clone(), link.clone());
    let deps = Deps {
        api_for: Box::new(move |server: &str| {
            assert_eq!(server, "dev", "시험은 dev 칸만");
            Arc::new(Counted { inner: HttpAuth::with_base(API, WEB), log: l.clone() }) as Arc<dyn AuthApi>
        }),
        store: TokenStore::new(Box::new(NoKeychain(kc.clone())), Box::new(FileVault::new(dir.clone())), dir.clone()),
        dir: dir.clone(),
        server_of: Box::new(|| "dev".to_string()),
        now: Box::new(move || chrono::Utc::now().timestamp() + o.load(Ordering::SeqCst)),
        dice: Arc::new(OsDice),
        link_acct: Box::new(move |_s: &str| k.lock().unwrap().clone()),
    };
    Rig { login: Login::new(deps), dir, off, log, kc, link }
}

impl Rig {
    fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn n(&self) -> usize {
        self.log.lock().unwrap().len()
    }
    fn skip(&self, s: i64) {
        self.off.fetch_add(s, Ordering::SeqCst);
    }
    fn now(&self) -> i64 {
        chrono::Utc::now().timestamp() + self.off.load(Ordering::SeqCst)
    }
    fn refresh_val(&self) -> Option<Secret> {
        self.login.lock().session.as_ref().map(|s| s.refresh.clone())
    }
    fn access_val(&self) -> Option<Secret> {
        self.login.lock().session.as_ref().and_then(|s| s.access.clone())
    }
    fn acct(&self) -> Option<String> {
        self.login.lock().session.as_ref().and_then(|s| s.acct.clone())
    }
    /// 저장소에 refresh 를 넣어 둔다(다른 인스턴스·지난 실행이 남긴 값처럼) — 새 로그인 저장과 같은 길(파일 후퇴)
    fn seed(&self, rt: &Secret) -> StoreKind {
        self.login.deps.store.save("dev", rt, true).expect("seed")
    }
    fn stored(&self) -> Option<Secret> {
        self.login.deps.store.load("dev").ok().flatten().map(|(v, _)| v)
    }
    fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.retain(|n| n.starts_with("login-"));
        v.sort();
        v
    }
}

// ── 원시 HTTP(웹 화면·서버 확인 몫) ──────────────────────────────────────────

struct Net {
    agent: ureq::Agent,
    count: AtomicUsize,
}

struct Raw {
    status: u16,
    json: Value,
    cache: String,
    ctype: String,
}

impl Raw {
    fn code(&self) -> String {
        self.json["error"]["code"].as_str().unwrap_or("-").to_string()
    }
    fn data(&self) -> &Value {
        &self.json["data"]
    }
}

fn net() -> Net {
    Net {
        agent: ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .redirects(0)
            .user_agent("conoti-ai-live-test")
            .build(),
        count: AtomicUsize::new(0),
    }
}

fn raw(net: &Net, method: &str, path: &str, bearer: Option<&str>, body: Option<&Value>, headers: &[(&str, &str)]) -> Raw {
    assert!(path.starts_with('/'));
    net.count.fetch_add(1, Ordering::SeqCst);
    let mut req = net.agent.request(method, &format!("{API}{path}")).set("Accept", "application/json");
    if let Some(t) = bearer {
        req = req.set("Authorization", &format!("Bearer {t}"));
    }
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let res = match body {
        Some(b) => req.set("Content-Type", "application/json").send_string(&b.to_string()),
        None => req.call(),
    };
    let r = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => panic!("망 오류 {method} {path}: {:?}", e.kind()),
    };
    let status = r.status();
    let cache = r.header("Cache-Control").unwrap_or("").to_string();
    let ctype = r.content_type().to_string();
    let mut s = String::new();
    let _ = r.into_reader().take(1 << 20).read_to_string(&mut s);
    Raw { status, json: serde_json::from_str(&s).unwrap_or(Value::Null), cache, ctype }
}

fn idem() -> String {
    format!("live-{}", crate::relay::hex(&crate::relay::random::<12>()))
}

/// 값 없이 모양만 — `{키:형, …}`(배열은 길이와 첫 원소 모양)
fn shape(v: &Value) -> String {
    match v {
        Value::Object(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}:{}", shape(v))).collect::<Vec<_>>().join(",")),
        Value::Array(a) => format!("[{}×{}]", a.len(), a.first().map(shape).unwrap_or_default()),
        Value::String(_) => "s".into(),
        Value::Number(_) => "n".into(),
        Value::Bool(_) => "b".into(),
        Value::Null => "null".into(),
    }
}

/// JWT 의 주장 이름들(값 없이)과 원본 — 이름 확인용
fn jwt_payload(t: &str) -> Value {
    let p = t.split('.').nth(1).unwrap_or("");
    let raw = crate::relay::permit::b64url_strict(p).or_else(|| crate::relay::unb64(p)).unwrap_or_default();
    serde_json::from_slice(&raw).unwrap_or(Value::Null)
}

fn keys(v: &Value) -> String {
    v.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>().join(",")).unwrap_or_default()
}

fn iso_secs(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn b64ok(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ── 결과 표 ────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Report {
    rows: Vec<(String, bool, String)>,
}

impl Report {
    fn check(&mut self, item: &str, ok: bool, note: impl Into<String>) {
        let note = note.into();
        println!("[{}] {item} — {note}", if ok { "통과" } else { "실패" });
        self.rows.push((item.into(), ok, note));
    }
    fn info(&mut self, item: &str, note: impl Into<String>) {
        println!("[관찰] {item} — {}", note.into());
    }
}

/// 웹 화면 몫 — 웹 세션 access 로 일회 코드를 받아(redirect) 루프백에 브라우저처럼 보낸다. 돌려주는 것: 코드(시험이 재교환에 쓴다)와 관찰
fn deliver(net: &Net, web_access: &str, url: &str) -> Result<(Secret, String), String> {
    let q = query(url);
    let (cc, st, pf) = (q.get("cc").cloned().unwrap_or_default(), q.get("st").cloned().unwrap_or_default(), q.get("pf").cloned().unwrap_or_default());
    let port: u16 = q.get("rp").and_then(|p| p.parse().ok()).ok_or("rp")?;
    let body = json!({"cc": cc, "port": port, "st": st, "platform": pf, "want": "session"});
    let r = raw(net, "POST", "/auth/desktop-codes", Some(web_access), Some(&body), &[]);
    if r.status != 200 {
        return Err(format!("desktop-codes {} {}", r.status, r.code()));
    }
    let redirect = r.data()["redirect"].as_str().unwrap_or("").to_string();
    let prefix = format!("http://127.0.0.1:{port}/cb?");
    let rq = if redirect.contains('?') { query(&redirect) } else { Default::default() };
    let code = rq.get("code").cloned().unwrap_or_default();
    let st_ok = rq.get("st").is_some_and(|s| s == &st);
    let exp_in = r.data()["expires_at"].as_str().and_then(iso_secs).map(|e| e - now());
    let obs = format!(
        "desktop-codes 200 · no-store={} · redirect 꼴={} · code 43자 b64url={} · st 일치={} · 수명 {:?}초 · 응답 {}",
        r.cache.contains("no-store"),
        redirect.starts_with(&prefix),
        b64ok(&code, 43),
        st_ok,
        exp_in,
        shape(r.data()),
    );
    if !redirect.starts_with(&prefix) || !st_ok {
        return Err(obs);
    }
    // 브라우저가 redirect 를 따라가는 요청(같은 머리: Host 127.0.0.1:<포트> · Sec-Fetch-Mode navigate · Origin 없음)
    let lb = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(10)).build();
    let st_lb = match lb.get(&redirect).set("Sec-Fetch-Mode", "navigate").call() {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(s, _)) => s,
        Err(e) => return Err(format!("루프백 망 오류 {:?}", e.kind())),
    };
    Ok((Secret::new(code), format!("{obs} · 루프백 {st_lb}")))
}

/// 브라우저 로그인 한 번(시작 → 웹 몫 → 기다림·교환). `swap_verifier` 면 교환 직전 verifier 를 다른 값으로 바꾼다(틀린 verifier 시험).
/// 돌려주는 것: 상태, 코드, 원래 verifier, 열린 주소, 관찰
fn browser_login(net: &Net, w: &str, r: &Rig, swap_verifier: bool) -> (LoginState, Option<Secret>, Secret, String, String) {
    let cap: Mutex<Option<String>> = Mutex::new(None);
    let open = |u: &str| -> Result<(), String> {
        *cap.lock().unwrap() = Some(u.to_string());
        Ok(())
    };
    let mut attempt = match r.login.begin(&open) {
        Ok(a) => a,
        Err(s) => return (s, None, Secret::new(String::new()), String::new(), "begin 실패".into()),
    };
    let url = cap.lock().unwrap().take().unwrap_or_default();
    let verifier = attempt.pkce.verifier.clone();
    if swap_verifier {
        attempt.pkce.verifier = new_pkce().verifier;
    }
    let (st, got) = std::thread::scope(|s| {
        let h = s.spawn(|| {
            let res = deliver(net, w, &url);
            if res.is_err() {
                r.login.cancel(); // 기다림을 5분 끌지 않게
            }
            res
        });
        let st = r.login.finish(attempt);
        (st, h.join().unwrap())
    });
    match got {
        Ok((code, obs)) => (st, Some(code), verifier, url, obs),
        Err(obs) => (st, None, verifier, url, obs),
    }
}

fn out_reason(s: &LoginState) -> Option<String> {
    match s {
        LoginState::SignedOut { reason } => Some(reason.clone().unwrap_or_else(|| "-".into())),
        _ => None,
    }
}

/// 시험 계정 하나 — 웹 로그인 세션(dev-login) 대역
struct Acct {
    w: String,
    wr: String,
    uid: String,
    email: String,
}

type Body<'a> = dyn FnOnce(&Net, &mut Report, &mut Vec<String>, &Path, &Acct) + 'a;

/// 안전 겹 확인 → 일회용 새 계정 → 본문 → (실패해도) 탈퇴·남은 것 확인·진단 기록 값 검사 → 실패 항목이 있으면 실패
fn with_fresh_account(sub: &str, f: Box<Body<'_>>) {
    // 안전 겹: 주소는 dev 고정 · 시험 데이터 폴더는 따로
    assert!(API.starts_with("https://dev.conoti.app/") && WEB == "https://dev.conoti.app" && crate::relay::PROD_HOST != "dev.conoti.app");
    let base = PathBuf::from(std::env::var("AI_INBOX_DATA_DIR").expect("AI_INBOX_DATA_DIR(시험 폴더)")).join(sub);
    let bs = base.to_string_lossy().to_string();
    assert!(!bs.contains("Application Support") && !bs.contains(".ai-inbox"), "실데이터 폴더 금지");
    let home = std::env::var("HOME").unwrap_or_default();
    println!("[환경] HOME 가짜={} · 데이터 폴더=시험 전용 · 주소={WEB}", home.contains("fakehome"));
    let key_path = std::env::var("AI_INBOX_LIVE_DEVKEY").expect("AI_INBOX_LIVE_DEVKEY(키 파일 경로)");
    let devkey = std::fs::read_to_string(&key_path).expect("dev-login 키").trim().to_string();

    let net = net();
    let mut rep = Report::default();
    let mut secrets: Vec<String> = vec![devkey.clone()];

    // 일회용 새 계정(웹 로그인 세션 대역)
    let dl = raw(
        &net,
        "POST",
        "/auth/dev-login",
        None,
        Some(&json!({"plan": "free", "fresh": true})),
        &[("X-Dev-Login-Key", devkey.as_str()), ("Idempotency-Key", idem().as_str())],
    );
    assert_eq!(dl.status, 200, "dev-login {} {}", dl.status, dl.code());
    let a = Acct {
        w: dl.data()["access_token"].as_str().unwrap_or("").to_string(),
        wr: dl.data()["refresh_token"].as_str().unwrap_or("").to_string(),
        uid: dl.data()["user"]["user_account_id"].as_str().unwrap_or("").to_string(),
        email: dl.data()["user"]["email"].as_str().unwrap_or("").to_string(),
    };
    secrets.extend([a.w.clone(), a.wr.clone()]);
    let wp = jwt_payload(&a.w);
    rep.info("시험 계정", format!("dev-login 200 · 웹 access 주장 [{}] · sid 있음={} · sub=사용자 id {}", keys(&wp), wp.get("sid").is_some(), wp["sub"].as_str() == Some(a.uid.as_str())));

    let body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&net, &mut rep, &mut secrets, &base, &a)));

    // 정리 — 탈퇴(실패해도 반드시) ─────────────────────────────
    let del = raw(&net, "DELETE", "/auth/account", Some(&a.w), None, &[("Idempotency-Key", idem().as_str())]);
    rep.check("정리 탈퇴", del.status == 202, format!("DELETE /auth/account → {} {} · 응답 {}", del.status, del.code(), shape(del.data())));
    let after = raw(&net, "GET", "/me", Some(&a.w), None, &[]);
    let after_s = raw(&net, "GET", "/auth/sessions", Some(&a.w), None, &[]);
    let after_r = raw(&net, "POST", "/auth/refresh", None, Some(&json!({"refresh_token": a.wr})), &[]);
    rep.check(
        "정리 확인(남은 것 0)",
        after.status >= 400 && after_s.status >= 400 && after_r.status >= 400,
        format!("웹 access /me → {} {} · /auth/sessions → {} {} · 웹 refresh → {} {}", after.status, after.code(), after_s.status, after_s.code(), after_r.status, after_r.code()),
    );

    // 진단 기록에 값이 없는가
    let lines = diag_lines();
    let leaked = lines.iter().any(|l| secrets.iter().any(|s| s.len() >= 8 && l.contains(s.as_str())));
    rep.check("진단 기록에 값 없음", !leaked, format!("진단 {}줄 · 대조한 비밀 {}개", lines.len(), secrets.len()));
    println!("[호출 수] 원시 {}회(코어 호출은 항목별 기록)", net.count.load(Ordering::SeqCst));

    let failed: Vec<&str> = rep.rows.iter().filter(|r| !r.1).map(|r| r.0.as_str()).collect();
    if let Err(p) = body {
        std::panic::resume_unwind(p);
    }
    assert!(failed.is_empty(), "실패 항목: {failed:?}");
}

fn opted_in() -> bool {
    let on = std::env::var("AI_INBOX_LIVE_LOGIN").as_deref() == Ok("dev");
    if !on {
        eprintln!("AI_INBOX_LIVE_LOGIN=dev 가 아니라 건너뜀");
    }
    on
}

/// 로그인 코어 전 항목(기능 확인·교환·갱신·회전·유예·오류 매핑·로그아웃·폐기·계정 표지)
#[test]
#[ignore]
fn live_dev_login() {
    if !opted_in() {
        return;
    }
    with_fresh_account(
        "main",
        Box::new(|net, rep, secrets, base, a| {
            // 1. 기능 확인
            let probe = HttpAuth::with_base(API, WEB).probe();
            let r0 = raw(net, "GET", "/auth/sessions", None, None, &[]);
            rep.check(
                "1 기능 확인(probe)",
                probe.is_ok() && r0.status == 401,
                format!("probe={:?} · 인증 없는 GET /auth/sessions → {} {} ({})", probe.as_ref().map(|_| "ok").map_err(|e| (e.status, e.code.clone())), r0.status, r0.code(), r0.ctype),
            );
            run(net, rep, secrets, base, &a.w, &a.wr, &a.uid, &a.email);
        }),
    );
}

/// 재현 — 다른 인스턴스(같은 데이터 폴더)가 회전한 뒤 이 인스턴스가 로그아웃하면: 메모리의 옛 access 는 서버가 이미 죽였다(401
/// UNAUTHENTICATED). 예전 코어는 이것을 "서버에서 이미 끝난 로그인"으로 보고 로컬만 지워 **서버의 그 로그인 계열이 살아 남았다**.
/// 고친 코어는 `login.lock` 아래 저장소의 최신 refresh 로 한 번 갱신하고 다시 로그아웃한다(기대: 계열 폐기).
/// 같은 일회용 계정으로 함께 본다 — 회전 즉시 이전 access 401 · 다시 켠 뒤 이름(캐시) · 401 재시도 도우미(`with_access`)
#[test]
#[ignore]
fn live_dev_logout_after_other_instance_rotated() {
    if !opted_in() {
        return;
    }
    with_fresh_account(
        "stale",
        Box::new(|net, rep, secrets, base, a| {
            let ia = rig(base, "shared");
            let (st, code, _, _, _) = browser_login(net, &a.w, &ia, false);
            if let Some(c) = code {
                secrets.push(c.expose().to_string());
            }
            assert!(matches!(st, LoginState::SignedIn { .. }), "로그인 {st:?}");
            let name_a = match &st {
                LoginState::SignedIn { account, .. } => account.name.clone(),
                _ => None,
            };
            // 같은 데이터 폴더의 둘째 인스턴스 — 켜면서 저장된 refresh 로 회전(첫 인스턴스의 메모리 access 는 그 순간 서버에서 죽는다)
            let ib = rig(base, "shared");
            ib.login.restore();
            if let Some(r) = ib.refresh_val() {
                secrets.push(r.expose().to_string());
            }
            let aa = ia.access_val().expect("첫 인스턴스 access");
            let me_a = raw(net, "GET", "/me", Some(aa.expose()), None, &[]);
            rep.check(
                "(a) 회전 즉시 이전 access 401",
                me_a.status == 401 && me_a.code() == "UNAUTHENTICATED",
                format!("둘째 {:?} · 첫 인스턴스 메모리 access(만료 전) /me {} {}", ib.calls(), me_a.status, me_a.code()),
            );
            // (d) 다시 켠 인스턴스의 이름 — /me/profile 에 display_name 이 없고 새 계정은 닉네임도 비어 있다 → 로그인 때 남긴 이름
            let st_b = ib.login.state();
            rep.check(
                "(d) 다시 켠 뒤 이름 유지(캐시)",
                matches!(&st_b, LoginState::SignedIn { account, .. } if name_a.is_some() && account.name == name_a && account.email == mask_email(&a.email)),
                format!(
                    "교환 이름 있음 {} · 다시 켠 뒤 같은 이름 {} · 가린 이메일 일치 {}",
                    name_a.is_some(),
                    matches!(&st_b, LoginState::SignedIn { account, .. } if account.name == name_a),
                    matches!(&st_b, LoginState::SignedIn { account, .. } if account.email == mask_email(&a.email))
                ),
            );
            // 2. 401 재시도 도우미 — 셋째 인스턴스가 켜면서 회전(둘째의 access 가 죽는다) → 둘째가 with_access 로 /me/profile
            let ic = rig(base, "shared");
            ic.login.restore();
            if let Some(r) = ic.refresh_val() {
                secrets.push(r.expose().to_string());
            }
            let n0 = ib.n();
            let api_b = (ib.login.deps.api_for)("dev");
            let got = ib.login.with_access(|t: &Secret| api_b.profile(t));
            rep.check(
                "(2) 401 → 한 번 갱신 → 같은 요청 다시(with_access)",
                got.is_ok() && ib.calls()[n0..] == ["profile 401 UNAUTHENTICATED", "refresh ok", "profile ok"],
                format!("코어 호출 {:?} · 결과 {:?}", &ib.calls()[n0..], got.as_ref().map(|_| "ok").map_err(|e| format!("{e:?}"))),
            );
            let rb = ib.refresh_val();
            if let Some(r) = &rb {
                secrets.push(r.expose().to_string());
            }
            if let Some(x) = ib.access_val() {
                secrets.push(x.expose().to_string());
            }
            // 첫 인스턴스 로그아웃 — 메모리의 access 는 이미 죽었다
            let n0 = ia.n();
            let out = ia.login.logout();
            rep.check(
                "(1) 로그아웃 401 → 저장소의 최신 refresh 로 갱신 → 다시 로그아웃",
                ia.calls()[n0..] == ["logout 401 UNAUTHENTICATED", "refresh ok", "logout ok"] && out_reason(&out).as_deref() == Some("logged_out") && ia.files().is_empty(),
                format!("코어 호출 {:?} · 상태 {out:?} · 남은 파일 {:?}", &ia.calls()[n0..], ia.files()),
            );
            // 서버에서 그 계열이 끝났나 — 둘째 인스턴스가 메모리에 가진 refresh 로 확인(원시 호출 — 고친 코어에서는 첫 인스턴스가 로그아웃하며
            // 회전한 값이라 계열이 끝났으면 401 `SESSION_REVOKED`, 살아 있으면 유예 창 새 토큰 200 또는 재사용 403)
            let alive = rb.as_ref().map(|r| raw(net, "POST", "/auth/refresh", None, Some(&json!({"refresh_token": r.expose()})), &[]));
            if let Some(x) = &alive {
                if let Some(t) = x.data()["refresh_token"].as_str() {
                    secrets.push(t.to_string());
                }
                if let Some(t) = x.data()["access_token"].as_str() {
                    secrets.push(t.to_string());
                }
            }
            let sw = raw(net, "GET", "/auth/sessions", Some(&a.w), None, &[]);
            let n_fam = sw.data().as_array().or(sw.data()["items"].as_array()).map(|v| v.len()).unwrap_or(0);
            rep.check(
                "재현: 로그아웃 뒤 서버 계열 폐기",
                alive.as_ref().is_some_and(|x| x.status == 401) && n_fam == 1,
                format!(
                    "로그아웃 상태 {:?} · 둘째가 쥔 refresh → {} {} · 웹 세션이 본 살아 있는 계열 {n_fam}개(웹 1 + 남은 데스크톱)",
                    out_reason(&out),
                    alive.as_ref().map(|x| x.status).unwrap_or(0),
                    alive.as_ref().map(|x| x.code()).unwrap_or_default()
                ),
            );
            // 남은 두 인스턴스는 다음 갱신 때 저장소가 빈 것을 보고 로그아웃 — 서버를 부르지 않는다
            let (nb, nc) = (ib.n(), ic.n());
            for r in [&ib, &ic] {
                r.skip(31);
                r.login.refresh_now();
            }
            rep.check(
                "(1) 다른 인스턴스도 로그아웃(서버 호출 0)",
                out_reason(&ib.login.state()).as_deref() == Some("logged_out") && out_reason(&ic.login.state()).as_deref() == Some("logged_out") && ib.n() == nb && ic.n() == nc,
                format!("둘째 {:?} · 셋째 {:?} · 서버 호출 {}회", ib.login.state(), ic.login.state(), ib.n() - nb + ic.n() - nc),
            );
        }),
    );
}

/// 웹뷰 셸의 web-handoff(0.13.0) — 데스크톱 로그인으로 웹뷰 자식 세션 받기 · 응답 모양·수명 · 부모당 1개 · 자식·웹 세션은 404 ·
/// 다른 인스턴스가 회전한 뒤의 401 → 한 번 갱신 → 다시(`with_access`) · PC 로그아웃이 자식도 끝냄. 웹 화면(웹뷰)은 열지 않는다
#[test]
#[ignore]
fn live_dev_web_handoff() {
    if !opted_in() {
        return;
    }
    with_fresh_account(
        "handoff",
        Box::new(|net, rep, secrets, base, a| {
            use crate::embed::handoff;
            use crate::embed::policy::Origin;
            let ia = rig(base, "shared");
            let (st, code, _, _, _) = browser_login(net, &a.w, &ia, false);
            if let Some(c) = code {
                secrets.push(c.expose().to_string());
            }
            assert!(matches!(st, LoginState::SignedIn { .. }), "로그인 {st:?}");
            for s in [ia.refresh_val(), ia.access_val()].into_iter().flatten() {
                secrets.push(s.expose().to_string());
            }
            // 1. 코어 경로 — 로그인한 서버의 출처 + 자식 한 쌍
            let n0 = ia.n();
            let got = handoff::request(&ia.login);
            let first = got.as_ref().ok().map(|(_, c)| c.clone());
            if let Some(c) = &first {
                secrets.extend([c.access.expose().to_string(), c.refresh.expose().to_string()]);
            }
            rep.check(
                "H1 web-handoff(코어) → 자식 한 쌍",
                matches!(&got, Ok((o, _)) if *o == Origin::for_server("dev") && o.serialize() == WEB) && ia.calls()[n0..] == ["handoff ok"],
                format!("코어 호출 {:?} · 결과 {:?}", &ia.calls()[n0..], got.as_ref().map(|(o, _)| o.serialize()).map_err(|e| e.code())),
            );
            // 2. 원시 응답 — 모양·수명·no-store (이것도 자식을 하나 더 만든다 → 1 의 자식은 폐기돼야 한다)
            let parent = ia.access_val().expect("부모 access");
            let raw_h = raw(net, "POST", "/auth/web-handoff", Some(parent.expose()), None, &[]);
            let d = raw_h.data();
            let (ca, cr) = (d["access_token"].as_str().unwrap_or("").to_string(), d["refresh_token"].as_str().unwrap_or("").to_string());
            secrets.extend([ca.clone(), cr.clone()]);
            let (cp, pp) = (jwt_payload(&ca), jwt_payload(parent.expose()));
            let refresh_left = d["refresh_expires_at"].as_str().and_then(iso_secs).map(|e| e - now());
            let access_life = cp["exp"].as_i64().zip(cp["iat"].as_i64()).map(|(e, i)| e - i);
            rep.check(
                "H2 응답 — kind webview · refresh ≤24시간 · access ≤1시간 · no-store",
                raw_h.status == 200
                    && d["session"]["kind"] == json!("webview")
                    && raw_h.cache.contains("no-store")
                    && refresh_left.is_some_and(|s| s <= 24 * 3600 + 60 && s > 23 * 3600)
                    && access_life.is_some_and(|s| s <= 3600)
                    && cp["sid"] != pp["sid"]
                    && cp["sub"] == pp["sub"],
                format!(
                    "{} · 응답 {} · refresh 남은 {:?}초 · access 수명 {:?}초 · 자식 sid≠부모 {} · 같은 사용자 {} · access 주장 [{}]",
                    raw_h.status,
                    shape(d),
                    refresh_left,
                    access_life,
                    cp["sid"] != pp["sid"],
                    cp["sub"] == pp["sub"],
                    keys(&cp)
                ),
            );
            let old = first.as_ref().map(|c| raw(net, "POST", "/auth/refresh", None, Some(&json!({"refresh_token": c.refresh.expose()})), &[]));
            rep.check(
                "H3 부모당 자식 1개 — 새로 받으면 이전 자식 폐기",
                old.as_ref().is_some_and(|x| x.status == 401 && x.code() == "SESSION_REVOKED"),
                format!("1 의 자식 refresh → {:?}", old.as_ref().map(|x| (x.status, x.code()))),
            );
            // 3. 자식 access 는 웹 세션처럼 쓰이고, 자식·웹 세션은 web-handoff 를 못 한다
            let me = raw(net, "GET", "/me", Some(&ca), None, &[]);
            let by_child = raw(net, "POST", "/auth/web-handoff", Some(&ca), None, &[]);
            let by_web = raw(net, "POST", "/auth/web-handoff", Some(&a.w), None, &[]);
            rep.check(
                "H4 자식 access /me 200 · 자식·웹 세션의 web-handoff 404",
                me.status == 200 && by_child.status == 404 && by_web.status == 404,
                format!("/me {} · 자식 {} {} · 웹 {} {}", me.status, by_child.status, by_child.code(), by_web.status, by_web.code()),
            );
            // 4. 다른 인스턴스(같은 데이터 폴더)가 회전 → 첫 인스턴스의 access 는 죽었다 → 401 → 한 번 갱신 → 다시
            let ib = rig(base, "shared");
            ib.login.restore();
            if let Some(r) = ib.refresh_val() {
                secrets.push(r.expose().to_string());
            }
            let n0 = ia.n();
            let again = handoff::request(&ia.login);
            let last = again.as_ref().ok().map(|(_, c)| c.clone());
            if let Some(c) = &last {
                secrets.extend([c.access.expose().to_string(), c.refresh.expose().to_string()]);
            }
            for s in [ia.refresh_val(), ia.access_val()].into_iter().flatten() {
                secrets.push(s.expose().to_string());
            }
            rep.check(
                "H5 회전 뒤 401 → 한 번 갱신 → 다시(with_access)",
                again.is_ok() && ia.calls()[n0..] == ["handoff 401 UNAUTHENTICATED", "refresh ok", "handoff ok"] && matches!(ia.login.state(), LoginState::SignedIn { .. }),
                format!("코어 호출 {:?} · 결과 {:?}", &ia.calls()[n0..], again.as_ref().map(|_| "ok").map_err(|e| e.code())),
            );
            // 5. PC 로그아웃 → 자식도 끝
            let out = ia.login.logout();
            let after = last.as_ref().map(|c| raw(net, "POST", "/auth/refresh", None, Some(&json!({"refresh_token": c.refresh.expose()})), &[]));
            let after_me = last.as_ref().map(|c| raw(net, "GET", "/me", Some(c.access.expose()), None, &[]));
            rep.check(
                "H6 PC 로그아웃 → 웹뷰 자식도 끝",
                out_reason(&out).as_deref() == Some("logged_out")
                    && after.as_ref().is_some_and(|x| x.status == 401 && x.code() == "SESSION_REVOKED")
                    && after_me.as_ref().is_some_and(|x| x.status == 401),
                format!(
                    "로그아웃 {:?} · 자식 refresh → {:?} · 자식 access /me → {:?}",
                    out_reason(&out),
                    after.as_ref().map(|x| (x.status, x.code())),
                    after_me.as_ref().map(|x| (x.status, x.code()))
                ),
            );
        }),
    );
}

#[allow(clippy::too_many_arguments)]
fn run(net: &Net, rep: &mut Report, secrets: &mut Vec<String>, base: &Path, w: &str, _wr: &str, uid: &str, email: &str) {
    let mine = acct_of(uid);

    // 2. 로그인 교환 성공과 상태 ─────────────────────────────────
    let l1 = rig(base, "l1");
    *l1.link.lock().unwrap() = Some(mine.clone());
    let (st, code, verifier, url, obs) = browser_login(net, w, &l1, false);
    let q = if url.contains('?') { query(&url) } else { Default::default() };
    rep.check(
        "2a 브라우저 주소",
        url.starts_with(&format!("{WEB}/app/desktop-login?"))
            && q.get("cc").is_some_and(|c| b64ok(c, 43))
            && q.get("st").is_some_and(|s| b64ok(s, 22))
            && q.get("pf").map(String::as_str) == Some("macos")
            && q.get("want").map(String::as_str) == Some("session"),
        format!("인자 [{}]", { let mut k: Vec<_> = q.keys().cloned().collect(); k.sort(); k.join(",") }),
    );
    rep.check("2b 웹 몫(desktop-codes·루프백)", code.is_some() && obs.ends_with("루프백 200"), obs);
    let ex_at = now();
    match &st {
        LoginState::SignedIn { account, plan, expires, store_location, offline, refresh_stuck, link_mismatch } => {
            let left = expires.as_deref().and_then(iso_secs).map(|e| e - ex_at);
            rep.check(
                "2c 교환 뒤 signed_in",
                account.email == mask_email(email)
                    && account.name.is_some()
                    && plan.as_deref() == Some("free")
                    && left.is_some_and(|s| (3540..=3605).contains(&s))
                    && *store_location == StoreKind::File
                    && !offline
                    && !refresh_stuck
                    && !link_mismatch,
                format!(
                    "email 가림 일치={} · 이름={} · plan={plan:?} · expires 남은 {left:?}초 · 저장 {store_location:?} · offline={offline} · stuck={refresh_stuck} · mismatch={link_mismatch}",
                    account.email == mask_email(email),
                    account.name.is_some()
                ),
            );
        }
        other => rep.check("2c 교환 뒤 signed_in", false, format!("{other:?}")),
    }
    rep.info("2 코어 호출", format!("{:?}", l1.calls()));
    if let Some(a) = l1.access_val() {
        secrets.push(a.expose().to_string());
        let c = claims(&a);
        let p = jwt_payload(a.expose());
        rep.check(
            "2d 데스크톱 access 주장",
            c.sub.as_deref() == Some(uid) && c.plan.as_deref() == Some("free") && matches!((c.exp, c.iat), (Some(e), Some(i)) if (3500..=3600).contains(&(e - i))),
            format!("주장 [{}] · exp-iat={:?}초 · sub=사용자 id {} · sid 있음={}", keys(&p), c.exp.zip(c.iat).map(|(e, i)| e - i), c.sub.as_deref() == Some(uid), p.get("sid").is_some()),
        );
    }
    if let Some(r) = l1.refresh_val() {
        secrets.push(r.expose().to_string());
    }
    let files = l1.files();
    let tok = l1.dir.join(store::file_name(&store::key_of("dev")));
    let mode = std::fs::metadata(&tok).map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777).ok();
    let marks = std::fs::read_to_string(l1.dir.join(store::marks_name("dev"))).unwrap_or_default();
    rep.check(
        "2e 파일 후퇴 저장(키체인 없음)",
        mode == Some(0o600) && marks.contains("\"file\":true") && l1.stored().zip(l1.refresh_val()).is_some_and(|(a, b)| a.ct_eq(&b)),
        format!("파일 {files:?} · 권한 {:o} · 표식 file:true={} · 저장값=메모리값 · 가짜 키체인 호출 {}회(실키체인 0)", mode.unwrap_or(0), marks.contains("\"file\":true"), l1.kc.load(Ordering::SeqCst)),
    );

    // 4a. 같은 코드 재교환 → 401 DESKTOP_CODE_INVALID
    if let Some(code) = &code {
        secrets.push(code.expose().to_string());
        let e = HttpAuth::with_base(API, WEB).exchange(code, &verifier).err();
        rep.check(
            "4a 같은 코드 재교환",
            e.as_ref().is_some_and(|e| e.status == 401 && e.code == "DESKTOP_CODE_INVALID") && e.as_ref().map(err_code).as_deref() == Some("DESKTOP_CODE_INVALID"),
            format!("{:?} → 화면 코드 {:?}", e.as_ref().map(|e| (e.status, e.code.clone())), e.as_ref().map(err_code)),
        );
    }

    // 4b. 틀린 verifier(코어 경로 그대로) → error DESKTOP_CODE_INVALID, 그 코드는 소진
    let le = rig(base, "err");
    let (st, code_b, right_v, _, obs) = browser_login(net, w, &le, true);
    rep.check(
        "4b 틀린 verifier",
        st == LoginState::Error { code: "DESKTOP_CODE_INVALID".into() } && le.files().is_empty(),
        format!("상태 {st:?} · 저장 파일 {:?} · 코어 호출 {:?} · {}", le.files(), le.calls(), obs.split(" · 응답").next().unwrap_or("")),
    );
    if let Some(cb) = &code_b {
        secrets.push(cb.expose().to_string());
        let e = HttpAuth::with_base(API, WEB).exchange(cb, &right_v).err();
        rep.check("4c 실패한 코드는 맞는 verifier 로도 401(소진)", e.as_ref().is_some_and(|e| e.status == 401 && e.code == "DESKTOP_CODE_INVALID"), format!("{:?}", e.map(|e| (e.status, e.code))));
    }

    // 8. 계정 표지 ─────────────────────────────────────────────
    let a1 = l1.login.access_token();
    let me = a1.as_ref().map(|a| raw(net, "GET", "/me", Some(a.expose()), None, &[]));
    let me_id = me.as_ref().map(|m| {
        let d = m.data();
        d["user_account_id"].as_str().or(d["id"].as_str()).or(d["user"]["user_account_id"].as_str()).unwrap_or("").to_string()
    });
    rep.check(
        "8a 계정 표지 = 서버 sub",
        l1.acct().as_deref() == Some(mine.as_str()) && me_id.as_deref() == Some(uid),
        format!(
            "acct_of(access sub)=acct_of(dev-login 사용자 id) {} · /me {} 의 사용자 id 일치 {} · /me 응답 {}",
            l1.acct().as_deref() == Some(mine.as_str()),
            me.as_ref().map(|m| m.status).unwrap_or(0),
            me_id.as_deref() == Some(uid),
            me.as_ref().map(|m| shape(m.data())).unwrap_or_default()
        ),
    );
    let mm = |r: &Rig| matches!(r.login.state(), LoginState::SignedIn { link_mismatch: true, .. });
    let n0 = l1.n();
    *l1.link.lock().unwrap() = Some(acct_of("someone-else"));
    l1.login.tick();
    let diff = mm(&l1);
    *l1.link.lock().unwrap() = Some(mine.clone());
    l1.login.tick();
    let same = mm(&l1);
    *l1.link.lock().unwrap() = None;
    l1.login.tick();
    let none = mm(&l1);
    rep.check("8b 계정 일치 안내", diff && !same && !none && l1.n() == n0, format!("다른 계정 → mismatch {diff} · 같은 계정 → {same} · PC 연결 없음 → {none} · 서버 호출 {}회", l1.n() - n0));

    // 3. access 사용 · 1시간 갱신 · 회전 · 유예 ─────────────────────
    let n0 = l1.n();
    let again = l1.login.access_token();
    rep.check(
        "3a access_token(만료 멀면 그대로)",
        again.as_ref().zip(a1.as_ref()).is_some_and(|(x, y)| x.ct_eq(y)) && l1.n() == n0 && me.as_ref().is_some_and(|m| m.status == 200),
        format!("같은 값 · 서버 호출 {}회 · /me {}", l1.n() - n0, me.as_ref().map(|m| m.status).unwrap_or(0)),
    );
    let (old_a, old_r) = (l1.access_val().unwrap(), l1.refresh_val().unwrap());
    l1.skip(3300); // 받은 지 55분 — 끝나기 5분 전 갱신 때를 넘김
    l1.login.tick();
    let (new_a, new_r) = (l1.access_val().unwrap(), l1.refresh_val().unwrap());
    secrets.extend([new_a.expose().to_string(), new_r.expose().to_string()]);
    let left = match l1.login.state() {
        LoginState::SignedIn { expires, .. } => expires.as_deref().and_then(iso_secs).map(|e| e - l1.now()),
        _ => None,
    };
    let me_new = raw(net, "GET", "/me", Some(new_a.expose()), None, &[]);
    let me_old = raw(net, "GET", "/me", Some(old_a.expose()), None, &[]);
    rep.check(
        "3b 지킴이 갱신(55분 뒤)",
        l1.calls().last().map(String::as_str) == Some("refresh ok")
            && !new_a.ct_eq(&old_a)
            && !new_r.ct_eq(&old_r)
            && l1.stored().is_some_and(|s| s.ct_eq(&new_r))
            && left.is_some_and(|s| (3540..=3605).contains(&s))
            && me_new.status == 200
            && me_old.status == 401
            && me_old.code() == "UNAUTHENTICATED",
        format!(
            "코어 호출 {:?} · access·refresh 바뀜 · 저장소=새 refresh {} · expires 남은 {left:?}초 · 새 access /me {} · 옛 access /me {} {}",
            &l1.calls()[n0..],
            l1.stored().is_some_and(|s| s.ct_eq(&new_r)),
            me_new.status,
            me_old.status,
            me_old.code()
        ),
    );
    let n0 = l1.n();
    let st_before = l1.login.state();
    let st_now = l1.login.refresh_now();
    rep.check("3c 지금 갱신 — 유예 30초 안이면 서버 안 부름", l1.n() == n0 && st_now == st_before, format!("서버 호출 {}회", l1.n() - n0));
    let r1 = l1.refresh_val().unwrap(); // 다음 회전이 내는 값(유예 안 재사용 시험에 쓴다)
    l1.skip(31);
    l1.login.refresh_now();
    let rot_at = Instant::now();
    let r2 = l1.refresh_val().unwrap();
    secrets.push(r2.expose().to_string());
    rep.check(
        "3d 지금 갱신 — 유예 밖이면 회전",
        l1.calls()[n0..] == ["refresh ok".to_string()] && !r2.ct_eq(&r1),
        format!("코어 호출 {:?}", &l1.calls()[n0..]),
    );
    // 유예 안: 방금 낸 r1 을 다른 인스턴스(저장소에 r1 이 남은 PC)가 다시 낸다 → 서버가 같은 계열의 새 토큰
    let l1b = rig(base, "l1b");
    l1b.seed(&r1);
    l1b.login.restore();
    let el = rot_at.elapsed().as_secs();
    let st_b = l1b.login.state();
    if let Some(r) = l1b.refresh_val() {
        secrets.push(r.expose().to_string());
    }
    rep.check(
        "3e 유예 안 같은 refresh 재사용",
        matches!(&st_b, LoginState::SignedIn { .. }) && l1b.calls().first().map(String::as_str) == Some("refresh ok"),
        format!("회전 {el}초 뒤 · 코어 호출 {:?} · 상태 {st_b:?}", l1b.calls()),
    );
    rep.check(
        "3f 되살리기 화면 정보(/me/profile)",
        matches!(&st_b, LoginState::SignedIn { account, plan, .. } if account.email == mask_email(email) && plan.as_deref() == Some("free")),
        "profile 의 account_email → 가린 이메일 일치 · plan 은 access 주장".to_string(),
    );
    // (d) /me/profile 에 display_name 이 없고 새 계정은 닉네임도 비어 있다 — 다른 데이터 폴더(이름 캐시 없음)에서 되살리면 이름 없이 가린 이메일
    rep.check(
        "3f 이름 — 캐시 없는 폴더·새 계정이면 이름 없이 가린 이메일",
        matches!(&st_b, LoginState::SignedIn { account, .. } if account.name.is_none() && account.email == mask_email(email)),
        format!("되살리기 이름 있음={}", matches!(&st_b, LoginState::SignedIn { account, .. } if account.name.is_some())),
    );
    // (b) 유예 재사용 뒤에도 먼저 회전한 쪽(r2)이 살아 있다(서버 의도 — 응답 유실 경합용)
    let n0 = l1.n();
    l1.skip(31);
    l1.login.refresh_now();
    rep.check(
        "3g 유예 재사용 뒤 앞선 후속도 산다",
        l1.calls()[n0..] == ["refresh ok".to_string()] && matches!(l1.login.state(), LoginState::SignedIn { offline: false, .. }),
        format!("L1(r2) 갱신 → {:?} · 상태 {:?}", &l1.calls()[n0..], out_reason(&l1.login.state()).unwrap_or_else(|| "signed_in".into())),
    );
    if let Some(r) = l1.refresh_val() {
        secrets.push(r.expose().to_string());
    }

    // web-handoff · 세션 목록 · 계열 폐기(6) ───────────────────────
    let alive_l1 = matches!(l1.login.state(), LoginState::SignedIn { .. });
    let holder = if alive_l1 { &l1 } else { &l1b };
    let da = holder.login.access_token().expect("데스크톱 access");
    secrets.push(da.expose().to_string());
    let wh = raw(net, "POST", "/auth/web-handoff", Some(da.expose()), None, &[]);
    let ca = wh.data()["access_token"].as_str().unwrap_or("").to_string();
    let cr = wh.data()["refresh_token"].as_str().unwrap_or("").to_string();
    secrets.extend([ca.clone(), cr.clone()]);
    let cr_left = wh.data()["refresh_expires_at"].as_str().and_then(iso_secs).map(|e| e - now());
    let cp = jwt_payload(&ca);
    let ca_life = cp["exp"].as_i64().zip(cp["iat"].as_i64()).map(|(e, i)| e - i);
    rep.check(
        "web-handoff(참고)",
        wh.status == 200 && wh.data()["session"]["kind"] == "webview" && cr_left.is_some_and(|s| s <= 24 * 3600 + 5) && ca_life.is_some_and(|s| s <= 3600),
        format!("{} · no-store={} · kind={} · 자식 refresh 남은 {cr_left:?}초 · 자식 access 수명 {ca_life:?}초 · 응답 {}", wh.status, wh.cache.contains("no-store"), wh.data()["session"]["kind"], shape(wh.data())),
    );
    let list_of = |v: &Value| -> Vec<Value> {
        v.as_array().cloned().or_else(|| v["items"].as_array().cloned()).unwrap_or_default()
    };
    let sw = raw(net, "GET", "/auth/sessions", Some(w), None, &[]);
    let sd = raw(net, "GET", "/auth/sessions", Some(da.expose()), None, &[]);
    let items = list_of(sw.data());
    let cur_d = list_of(sd.data()).into_iter().find(|i| i["current"] == true);
    let fam = cur_d.as_ref().and_then(|i| i["id"].as_str().or(i["family_id"].as_str())).unwrap_or("").to_string();
    let d_item = items.iter().find(|i| i["id"].as_str() == Some(fam.as_str()) || i["family_id"].as_str() == Some(fam.as_str()));
    rep.check(
        "세션 목록(참고)",
        sw.status == 200
            && items.len() == 2
            && !fam.is_empty()
            && d_item.is_some_and(|i| i["user_agent"].as_str() == Some(USER_AGENT.as_str()) && i.get("device_platform").is_some()),
        format!(
            "{} · 웹 세션이 본 계열 {}개(웹+데스크톱, 자식 숨김) · 데스크톱 항목 user_agent=앱 UA {} · device_platform={} · 항목 모양 {}",
            sw.status,
            items.len(),
            d_item.is_some_and(|i| i["user_agent"].as_str() == Some(USER_AGENT.as_str())),
            d_item.map(|i| i["device_platform"].to_string()).unwrap_or_default(),
            items.first().map(shape).unwrap_or_default()
        ),
    );
    let dl = raw(net, "DELETE", &format!("/auth/sessions/{fam}"), Some(w), None, &[("Idempotency-Key", idem().as_str())]);
    let me_d = raw(net, "GET", "/me", Some(da.expose()), None, &[]);
    let me_c = raw(net, "GET", "/me", Some(&ca), None, &[]);
    let rf_c = raw(net, "POST", "/auth/refresh", None, Some(&json!({"refresh_token": cr})), &[]);
    rep.check(
        "6a 계열 폐기(DELETE /auth/sessions) 서버 쪽",
        dl.status == 204 && me_d.status == 401 && me_c.status == 401 && rf_c.status == 401 && rf_c.code() == "SESSION_REVOKED",
        format!(
            "DELETE {} · 데스크톱 access /me {} {} · 자식 access /me {} {} · 자식 refresh {} {}",
            dl.status,
            me_d.status,
            me_d.code(),
            me_c.status,
            me_c.code(),
            rf_c.status,
            rf_c.code()
        ),
    );
    for (name, r) in [("L1", &l1), ("L1b", &l1b)] {
        if !matches!(r.login.state(), LoginState::SignedIn { .. }) {
            continue;
        }
        let n0 = r.n();
        r.skip(31);
        let st = r.login.refresh_now();
        rep.check(
            &format!("6b 폐기된 계열 → signed_out({name})"),
            out_reason(&st).as_deref() == Some("revoked") && r.files().is_empty() && r.login.access_token().is_none(),
            format!("코어 호출 {:?} · 상태 {st:?} · 남은 파일 {:?}", &r.calls()[n0..], r.files()),
        );
    }

    // 3h. 유예 밖 재사용 → 403 REFRESH_TOKEN_REUSED (같은 계정의 다른 데스크톱 계열 D3 — 계열 단위 폐기라 다른 로그인은 그대로)
    let l3 = rig(base, "l3");
    let (st3, c3, _, _, _) = browser_login(net, w, &l3, false);
    if let Some(c) = c3 {
        secrets.push(c.expose().to_string());
    }
    let r30 = l3.refresh_val();
    let rot3 = Instant::now();
    if matches!(st3, LoginState::SignedIn { .. }) {
        l3.skip(31);
        l3.login.refresh_now();
    }
    if let Some(r) = &r30 {
        secrets.push(r.expose().to_string());
    }
    if let Some(r) = l3.refresh_val() {
        secrets.push(r.expose().to_string());
    }

    // 5. 로그아웃(그 사이에 — D2, 원시 교환 응답 모양도 본다) ─────────────
    let pk = new_pkce();
    let body = json!({"cc": pk.challenge, "port": 50123, "st": pk.state, "platform": "macos", "want": "session"});
    let dc = raw(net, "POST", "/auth/desktop-codes", Some(w), Some(&body), &[]);
    let redirect = dc.data()["redirect"].as_str().unwrap_or("").to_string();
    let code2 = if redirect.contains('?') { query(&redirect).get("code").cloned().unwrap_or_default() } else { String::new() };
    secrets.push(code2.clone());
    let ex = raw(
        net,
        "POST",
        "/auth/desktop/exchange",
        None,
        Some(&json!({"code": code2, "verifier": pk.verifier.expose(), "platform": "macos", "client": {"name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION")}})),
        &[("User-Agent", USER_AGENT.as_str())],
    );
    let xa = ex.data()["access_token"].as_str().unwrap_or("").to_string();
    let xr = ex.data()["refresh_token"].as_str().unwrap_or("").to_string();
    secrets.extend([xa.clone(), xr.clone()]);
    let xp = jwt_payload(&xa);
    let aea = ex.data()["access_expires_at"].as_str().and_then(iso_secs);
    let rea = ex.data()["refresh_expires_at"].as_str().and_then(iso_secs).map(|e| (e - now()) / 86400);
    rep.check(
        "2f 교환 응답(원시) — 코드 가정과 대조",
        ex.status == 200
            && ex.cache.contains("no-store")
            && ex.data()["session"]["kind"] == "desktop"
            && ex.data()["user"]["email"].is_string()
            && ex.data()["user"]["display_name"].is_string()
            && ex.data()["entitlements"]["plan"].is_string()
            && aea == xp["exp"].as_i64(),
        format!(
            "{} · ctype={} · no-store={} · access_expires_at=exp {} · refresh 남은 {rea:?}일 · session={} · 모양 {}",
            ex.status,
            ex.ctype,
            ex.cache.contains("no-store"),
            aea == xp["exp"].as_i64(),
            ex.data()["session"],
            shape(ex.data())
        ),
    );
    let l2 = rig(base, "l2");
    l2.seed(&Secret::new(xr.clone()));
    l2.login.restore();
    let st2 = l2.login.state();
    let latest = l2.refresh_val();
    if let Some(r) = &latest {
        secrets.push(r.expose().to_string());
    }
    let n0 = l2.n();
    let out = l2.login.logout();
    rep.check(
        "5a 로그아웃(서버 폐기 + 로컬 삭제)",
        matches!(st2, LoginState::SignedIn { .. }) && l2.calls()[n0..] == ["logout ok".to_string()] && out_reason(&out).as_deref() == Some("logged_out") && l2.files().is_empty(),
        format!("되살리기 {:?} → 로그아웃 코어 호출 {:?} · 상태 {out:?} · 남은 파일 {:?}", &l2.calls()[..n0], &l2.calls()[n0..], l2.files()),
    );
    let n0 = l2.n();
    let again = l2.login.refresh_now();
    rep.check("5b 로그아웃 뒤 지금 갱신 — 서버 안 부름", l2.n() == n0 && out_reason(&again).is_some(), format!("서버 호출 {}회 · 상태 {again:?}", l2.n() - n0));
    if let Some(r) = &latest {
        let l2c = rig(base, "l2c");
        l2c.seed(r);
        l2c.login.restore();
        let st = l2c.login.state();
        rep.check(
            "5c 로그아웃한 refresh 로 갱신 시도",
            l2c.calls() == ["refresh 401 SESSION_REVOKED".to_string()] && out_reason(&st).as_deref() == Some("revoked") && l2c.files().is_empty(),
            format!("코어 호출 {:?} · 상태 {st:?} · 남은 파일 {:?}", l2c.calls(), l2c.files()),
        );
    }

    // 4d. 모르는 refresh → 401 UNAUTHENTICATED → expired
    let l4 = rig(base, "l4");
    l4.seed(&Secret::new(crate::relay::permit::b64url(&crate::relay::random::<32>())));
    l4.login.restore();
    let st = l4.login.state();
    rep.check(
        "4d 모르는 refresh",
        l4.calls() == ["refresh 401 UNAUTHENTICATED".to_string()] && out_reason(&st).as_deref() == Some("expired") && l4.files().is_empty(),
        format!("코어 호출 {:?} · 상태 {st:?}", l4.calls()),
    );

    // 3h 이어서 — 회전한 지 35초가 지나면 옛 r30 을 다시 낸다
    if let Some(r30) = &r30 {
        let wait = Duration::from_secs(35).saturating_sub(rot3.elapsed());
        println!("[대기] 유예 창 밖으로 {}초", wait.as_secs());
        std::thread::sleep(wait);
        let l3r = rig(base, "l3r");
        l3r.seed(r30);
        l3r.login.restore();
        let st = l3r.login.state();
        rep.check(
            "3h 유예 밖 재사용 → reused",
            l3r.calls() == ["refresh 403 REFRESH_TOKEN_REUSED".to_string()] && out_reason(&st).as_deref() == Some("reused") && l3r.files().is_empty(),
            format!("회전 {}초 뒤 · 코어 호출 {:?} · 상태 {st:?}", rot3.elapsed().as_secs(), l3r.calls()),
        );
        let n0 = l3.n();
        l3.skip(31);
        let st = l3.login.refresh_now();
        rep.check(
            "6c 재사용으로 폐기된 계열의 다른 보유자 → revoked",
            l3.calls()[n0..] == ["refresh 401 SESSION_REVOKED".to_string()] && out_reason(&st).as_deref() == Some("revoked") && l3.files().is_empty(),
            format!("코어 호출 {:?} · 상태 {st:?}", &l3.calls()[n0..]),
        );
        let wme = raw(net, "GET", "/me", Some(w), None, &[]);
        rep.check("6d 계열 단위 폐기 — 웹 세션은 그대로", wme.status == 200, format!("웹 access /me {}", wme.status));
    } else {
        rep.check("3h 유예 밖 재사용 → reused", false, format!("D3 로그인 실패 {st3:?}"));
    }
}
