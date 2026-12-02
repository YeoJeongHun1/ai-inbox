//! 로그인 시험 — 코노티 서버의 데스크톱 로그인 동작을 흉내 내는 가짜 HTTP 서버(127.0.0.1), 메모리 저장소, 가짜 시계.
//! 실제 서버·실제 키체인·사용자 데이터 폴더를 쓰지 않는다(키체인 실호출은 `--ignored` 의 `keychain_live_roundtrip` 하나 — 시험 전용 서비스
//! 이름으로 만들고 끝에 지운다).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::http::{claims, ApiErr, AuthApi, HttpAuth, USER_AGENT, X_CLIENT};
use super::loopback::{judge, Expect, Receiver, WaitErr, CODE_LEN};
use super::pkce::{challenge_of, new_pkce, valid_verifier};
use super::secret::Secret;
use super::store::{FileVault, StoreErr, StoreKind, TokenStore, Vault};
use super::*;
use crate::relay::clock::FixedDice;
use crate::relay::permit::b64url;

// ── 진단 기록 붙잡기(비밀 값 부재 검사) ─────────────────────────────────────

static DIAG: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn capture_diag(line: &str) {
    DIAG.lock().unwrap_or_else(|e| e.into_inner()).push(line.to_string());
}

pub(crate) fn diag_lines() -> Vec<String> {
    DIAG.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) const T0: i64 = 1_800_000_000;

pub(crate) fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("conoti-login-{tag}-{}-{}", std::process::id(), crate::relay::hex(&crate::relay::random::<4>())));
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ── 메모리 저장소(실패를 끼워 넣을 수 있다) ───────────────────────────────────

#[derive(Default)]
pub(crate) struct Mem {
    map: Mutex<HashMap<String, String>>,
    fail_set: AtomicBool,
    deny_set: AtomicBool,
    fail_get: AtomicBool,
    fail_delete: AtomicBool,
    ops: Mutex<Vec<String>>,
}

struct MemVault(Arc<Mem>, StoreKind);

impl Vault for MemVault {
    fn kind(&self) -> StoreKind {
        self.1
    }
    fn get(&self, key: &str) -> Result<Option<Secret>, StoreErr> {
        self.0.ops.lock().unwrap().push(format!("get {key}"));
        if self.0.fail_get.load(Ordering::SeqCst) {
            return Err(StoreErr::Denied);
        }
        Ok(self.0.map.lock().unwrap().get(key).map(|v| Secret::new(v.clone())))
    }
    fn set(&self, key: &str, value: &Secret) -> Result<(), StoreErr> {
        self.0.ops.lock().unwrap().push(format!("set {key}"));
        if self.0.deny_set.load(Ordering::SeqCst) {
            return Err(StoreErr::Denied);
        }
        if self.0.fail_set.load(Ordering::SeqCst) {
            return Err(StoreErr::Fail("x".into()));
        }
        self.0.map.lock().unwrap().insert(key.into(), value.expose().into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), StoreErr> {
        self.0.ops.lock().unwrap().push(format!("delete {key}"));
        if self.0.fail_delete.load(Ordering::SeqCst) {
            return Err(StoreErr::Fail("x".into()));
        }
        self.0.map.lock().unwrap().remove(key);
        Ok(())
    }
}

impl Mem {
    fn get(&self, key: &str) -> Option<String> {
        self.map.lock().unwrap().get(key).cloned()
    }
}

// ── 가짜 서버 ──────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Rt {
    Live,
    /// 회전됨 — 그때 시각, 이 토큰에서 나온 후속 행 수(유예 창 안 재사용이 하나씩 더한다)
    Rotated { at: i64, n: usize },
}

pub(crate) struct Code {
    cc: String,
    used: bool,
    exp: i64,
}

pub(crate) struct FakeSt {
    pub(crate) enabled: bool,
    pub(crate) clock: Arc<AtomicI64>,
    pub(crate) life: i64,
    pub(crate) codes: HashMap<String, Code>,
    pub(crate) rts: HashMap<String, (String, Rt)>,
    /// access → (계열, 만료, 함께 발급된 refresh 행) — 서버처럼 그 행이 살아 있어야 받는다(회전·폐기 즉시 401)
    pub(crate) access: HashMap<String, (String, i64, String)>,
    pub(crate) fams: HashMap<String, bool>,
    pub(crate) calls: Vec<(String, HashMap<String, String>, Value)>,
    /// 다음 응답을 강제로(경로 앞부분, 상태, 코드, Retry-After)
    pub(crate) force: VecDeque<(String, u16, String, Option<u64>)>,
    /// 서버가 내준·받은 비밀 전부(로그 부재 검사)
    pub(crate) secrets: Vec<String>,
    pub(crate) email: String,
    pub(crate) name: String,
    pub(crate) nickname: Option<String>,
    /// access 의 `sub`(사용자 id)
    pub(crate) sub: String,
    pub(crate) plan: String,
    pub(crate) last_code: Option<String>,
    /// 웹뷰 자식 세션(web-handoff) — 부모 계열 → 지금 살아 있는 자식 계열(부모당 1개)
    pub(crate) children: HashMap<String, String>,
    /// 자식 계열 → 부모 계열
    pub(crate) parents: HashMap<String, String>,
}

impl FakeSt {
    fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    fn jwt(&mut self, fam: &str, row: &str) -> String {
        let now = self.now();
        let head = b64url(br#"{"alg":"HS256","typ":"JWT"}"#);
        let body = b64url(json!({"sub": self.sub, "plan": self.plan, "session_version": 1, "iat": now, "exp": now + self.life, "sid": fam, "jti": crate::relay::hex(&crate::relay::random::<6>())}).to_string().as_bytes());
        let t = format!("{head}.{body}.{}", b64url(&crate::relay::random::<32>()));
        self.access.insert(t.clone(), (fam.into(), now + self.life, row.into()));
        self.secrets.push(t.clone());
        t
    }

    fn new_rt(&mut self, fam: &str) -> String {
        let t = format!("rt_{}", b64url(&crate::relay::random::<32>()));
        self.rts.insert(t.clone(), (fam.into(), Rt::Live));
        self.secrets.push(t.clone());
        t
    }

    /// 계열 폐기 — 서버처럼 그 계열의 웹뷰 자식도 함께(연쇄 폐기)
    pub(crate) fn revoke(&mut self, fam: &str) {
        self.fams.insert(fam.to_string(), false);
        if let Some(c) = self.children.remove(fam) {
            self.fams.insert(c, false);
        }
    }

    fn err(status: u16, code: &str) -> (u16, Value, Option<u64>) {
        (status, json!({"error": {"code": code, "message": "x", "request_id": "r"}}), None)
    }

    /// 실서버처럼 — access 의 세션 행(`sid`)이 살아 있어야 한다: 회전하면 그 순간 이전 access 는 만료 전이어도 401, 폐기된 계열의 access 도
    /// 같은 401 `UNAUTHENTICATED`(`SESSION_REVOKED` 는 refresh 응답에서만)
    fn bearer_ok(&self, h: &HashMap<String, String>) -> Option<String> {
        let a = h.get("authorization")?.strip_prefix("Bearer ")?;
        let (fam, exp, row) = self.access.get(a)?;
        let live_row = matches!(self.rts.get(row), Some((_, Rt::Live)));
        (*exp > self.now() && live_row && self.fams.get(fam) == Some(&true)).then(|| fam.clone())
    }

    fn route(&mut self, method: &str, path: &str, h: &HashMap<String, String>, body: &Value) -> (u16, Value, Option<u64>) {
        self.calls.push((format!("{method} {path}"), h.clone(), body.clone()));
        if let Some(i) = self.force.iter().position(|(p, ..)| path.starts_with(p.as_str())) {
            let (_, s, c, ra) = self.force.remove(i).unwrap();
            let (s, v, _) = Self::err(s, &c);
            return (s, v, ra);
        }
        if !self.enabled && (path.starts_with("/v1/auth/desktop") || path == "/v1/auth/sessions" || path == "/v1/auth/web-handoff") {
            return Self::err(404, "NOT_FOUND");
        }
        match (method, path) {
            ("GET", "/v1/auth/sessions") => match self.bearer_ok(h) {
                Some(_) => (200, json!({"data": [], "meta": {}}), None),
                None => Self::err(401, "UNAUTHENTICATED"),
            },
            ("POST", "/v1/auth/desktop/exchange") => {
                let code = body["code"].as_str().unwrap_or("").to_string();
                let verifier = body["verifier"].as_str().unwrap_or("").to_string();
                self.secrets.push(code.clone());
                self.secrets.push(verifier.clone());
                let now = self.now();
                let Some(c) = self.codes.get_mut(&code) else { return Self::err(401, "DESKTOP_CODE_INVALID") };
                if c.used || c.exp <= now {
                    return Self::err(401, "DESKTOP_CODE_INVALID");
                }
                c.used = true; // 성공·실패 무관 첫 시도에 소진
                let cc = c.cc.clone();
                if !valid_verifier(&verifier) || b64url(&Sha256::digest(verifier.as_bytes())) != cc {
                    return Self::err(401, "DESKTOP_CODE_INVALID");
                }
                let fam = format!("fam{}", self.fams.len() + 1);
                self.fams.insert(fam.clone(), true);
                let r = self.new_rt(&fam);
                let a = self.jwt(&fam, &r);
                (
                    200,
                    json!({"data": {"access_token": a, "refresh_token": r,
                        "user": {"user_account_id": "u1", "provider": "google", "email": self.email, "email_is_relay": false, "display_name": self.name, "status": "active"},
                        "linked_rooms": [], "entitlements": {"plan": self.plan, "ads": false},
                        "access_expires_at": "2027-01-15T08:00:00Z", "refresh_expires_at": "2027-03-15T08:00:00Z",
                        "session": {"device_platform": "desktop", "kind": "desktop"}}, "meta": {"request_id": "r"}}),
                    None,
                )
            }
            ("POST", "/v1/auth/refresh") => {
                let rt = body["refresh_token"].as_str().unwrap_or("").to_string();
                let now = self.now();
                let Some((fam, st)) = self.rts.get(&rt).cloned() else { return Self::err(401, "UNAUTHENTICATED") };
                if self.fams.get(&fam) != Some(&true) {
                    return Self::err(401, "SESSION_REVOKED");
                }
                match st {
                    Rt::Rotated { at, n } if now - at <= 30 && n < 3 => {
                        // 유예 창(30초·후속 3개 미만) — 같은 계열의 후속을 하나 더. 먼저 준 후속은 그대로 산다(실서버: 응답 유실 경합용 의도)
                        let r = self.new_rt(&fam);
                        let a = self.jwt(&fam, &r);
                        self.rts.insert(rt, (fam, Rt::Rotated { at, n: n + 1 }));
                        (200, json!({"data": {"access_token": a, "refresh_token": r}}), None)
                    }
                    Rt::Rotated { .. } => {
                        // 창 밖 · 후속 상한 — 도난 의심: 그 계열 폐기 뒤 403
                        self.revoke(&fam);
                        Self::err(403, "REFRESH_TOKEN_REUSED")
                    }
                    Rt::Live => {
                        let r = self.new_rt(&fam);
                        let a = self.jwt(&fam, &r);
                        self.rts.insert(rt, (fam, Rt::Rotated { at: now, n: 1 }));
                        (200, json!({"data": {"access_token": a, "refresh_token": r}}), None)
                    }
                }
            }
            ("POST", "/v1/auth/logout") => {
                let Some(_fam) = self.bearer_ok(h) else { return Self::err(401, "UNAUTHENTICATED") };
                if !h.contains_key("idempotency-key") {
                    return Self::err(400, "VALIDATION_ERROR");
                }
                if let Some((fam, _)) = body["refresh_token"].as_str().and_then(|r| self.rts.get(r)).cloned() {
                    self.revoke(&fam);
                }
                (204, Value::Null, None)
            }
            ("POST", "/v1/auth/web-handoff") => {
                // 서버처럼 — 데스크톱 access 만(자식의 access 는 404) · 부모당 살아 있는 자식 1개(새 발급이 옛 자식 폐기) · 응답이 곧 자식 토큰
                let Some(fam) = self.bearer_ok(h) else { return Self::err(401, "UNAUTHENTICATED") };
                if self.parents.contains_key(&fam) {
                    return Self::err(404, "NOT_FOUND");
                }
                if let Some(old) = self.children.remove(&fam) {
                    self.fams.insert(old, false);
                }
                let child = format!("{fam}c{}", self.fams.len() + 1);
                self.fams.insert(child.clone(), true);
                self.children.insert(fam.clone(), child.clone());
                self.parents.insert(child.clone(), fam);
                let r = self.new_rt(&child);
                let a = self.jwt(&child, &r);
                (
                    200,
                    json!({"data": {"access_token": a, "refresh_token": r,
                        "user": {"user_account_id": "u1", "provider": "google", "email": self.email, "display_name": self.name, "status": "active"},
                        "linked_rooms": [], "entitlements": {"plan": self.plan, "ads": false},
                        "access_expires_at": "2027-01-15T08:00:00Z", "refresh_expires_at": "2027-01-16T07:00:00Z",
                        "session": {"device_platform": "desktop", "kind": "webview"}}, "meta": {"request_id": "r"}}),
                    None,
                )
            }
            ("GET", "/v1/me/profile") => match self.bearer_ok(h) {
                Some(_) => (200, json!({"data": {"default_nickname": self.nickname, "account_email": self.email, "bio": null}}), None),
                None => Self::err(401, "UNAUTHENTICATED"),
            },
            _ => Self::err(404, "NOT_FOUND"),
        }
    }

    pub(crate) fn count(&self, what: &str) -> usize {
        self.calls.iter().filter(|(c, ..)| c == what).count()
    }
}

fn serve(s: TcpStream, st: &Mutex<FakeSt>) {
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut w = s.try_clone().unwrap();
    let mut r = BufReader::new(s);
    let mut line = String::new();
    if r.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0u8; len.min(1 << 20)];
    let _ = r.read_exact(&mut body);
    let mut it = line.split_whitespace();
    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (status, v, retry) = st.lock().unwrap().route(method, path, &headers, &req);
    let extra = retry.map(|s| format!("Retry-After: {s}\r\n")).unwrap_or_default();
    if status == 204 {
        let _ = write!(w, "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n{extra}Connection: close\r\n\r\n");
    } else {
        let text = v.to_string();
        let _ = write!(
            w,
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{text}",
            text.len()
        );
    }
    let _ = w.flush();
}

pub(crate) struct Fake {
    pub(crate) base: String,
    pub(crate) web: String,
    pub(crate) st: Arc<Mutex<FakeSt>>,
    clock: Arc<AtomicI64>,
    stop: Arc<AtomicBool>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Fake {
    pub(crate) fn start() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        l.set_nonblocking(true).unwrap();
        let clock = Arc::new(AtomicI64::new(T0));
        let st = Arc::new(Mutex::new(FakeSt {
            enabled: true,
            clock: clock.clone(),
            life: 3600,
            codes: HashMap::new(),
            rts: HashMap::new(),
            access: HashMap::new(),
            fams: HashMap::new(),
            calls: Vec::new(),
            force: VecDeque::new(),
            secrets: Vec::new(),
            email: "jamie.example@example.com".into(),
            name: "Jamie Kim".into(),
            nickname: Some("제이미".into()),
            sub: "u1".into(),
            plan: "pro".into(),
            last_code: None,
            children: HashMap::new(),
            parents: HashMap::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (st2, stop2) = (st.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match l.accept() {
                    Ok((s, _)) => {
                        let st3 = st2.clone();
                        std::thread::spawn(move || serve(s, &st3));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Fake { base: format!("http://127.0.0.1:{port}/v1"), web: format!("http://127.0.0.1:{port}"), st, clock, stop }
    }

    pub(crate) fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(60));
    }

    pub(crate) fn api(&self) -> Arc<dyn AuthApi> {
        Arc::new(HttpAuth::with_base(&self.base, &self.web))
    }

    pub(crate) fn advance(&self, secs: i64) {
        self.clock.fetch_add(secs, Ordering::SeqCst);
    }

    /// 브라우저 역할 — 웹 데스크톱 로그인 화면 주소를 검사하고, 서버처럼 코드를 만들어(cc 에 묶음) 루프백으로 돌려보낸다
    fn browser(&self, how: Browse) -> impl Fn(&str) -> Result<(), String> + '_ {
        move |url: &str| {
            let q = query(url);
            assert!(url.starts_with(&format!("{}/app/desktop-login?", self.web)), "주소");
            for k in ["cc", "st", "rp", "pf", "want"] {
                assert!(q.contains_key(k), "인자 {k}");
            }
            assert_eq!(q.len(), 5, "다른 인자(PC 이름 등)를 싣지 않는다");
            assert_eq!(q["want"], "session");
            assert_eq!(q["pf"], super::pkce::platform());
            assert!(q["cc"].len() == 43 && q["cc"].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "cc 는 b64url 43자");
            assert!((1..=128).contains(&q["st"].len()));
            let port: u16 = q["rp"].parse().unwrap();
            assert!(port >= 1024 && (4..=5).contains(&q["rp"].len()));
            let code = b64url(&crate::relay::random::<32>());
            assert_eq!(code.len(), CODE_LEN);
            let cc = if how == Browse::OtherVerifier { b64url(&Sha256::digest(b"someone-else-verifier-0000000000000000000000")) } else { q["cc"].clone() };
            let now = self.clock.load(Ordering::SeqCst);
            self.st.lock().unwrap().codes.insert(code.clone(), Code { cc, used: false, exp: now + 60 });
            self.st.lock().unwrap().secrets.push(q["st"].clone());
            if how == Browse::Silent {
                return Ok(());
            }
            let st = if how == Browse::WrongState { "x".repeat(q["st"].len()) } else { q["st"].clone() };
            let cb = format!("http://127.0.0.1:{port}/cb?code={code}&st={st}");
            self.st.lock().unwrap().last_code = Some(code);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                let _ = ureq::get(&cb).call();
            });
            Ok(())
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Browse {
    Normal,
    WrongState,
    OtherVerifier,
    /// 브라우저를 열었지만 돌아오지 않는다
    Silent,
}

fn query(url: &str) -> HashMap<String, String> {
    url.split_once('?').unwrap().1.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub(crate) struct Rig {
    pub(crate) fake: Fake,
    pub(crate) login: Arc<Login>,
    kc: Arc<Mem>,
    file: Arc<Mem>,
    dir: std::path::PathBuf,
    server: Arc<Mutex<String>>,
    events: Arc<Mutex<Vec<LoginState>>>,
    /// PC 연결의 계정 표지(가짜 — 서버별이 아니라 하나)
    link: Arc<Mutex<Option<String>>>,
}

pub(crate) fn rig_with(fake: Fake, kc: Arc<Mem>, file: Arc<Mem>, dir: std::path::PathBuf) -> Rig {
    let (b, w) = (fake.base.clone(), fake.web.clone());
    let clock = fake.clock.clone();
    let server = Arc::new(Mutex::new("prod".to_string()));
    let s2 = server.clone();
    let link = Arc::new(Mutex::new(None::<String>));
    let l2 = link.clone();
    let login = Login::new(Deps {
        api_for: Box::new(move |_s: &str| Arc::new(HttpAuth::with_base(&b, &w)) as Arc<dyn AuthApi>),
        store: TokenStore::new(Box::new(MemVault(kc.clone(), StoreKind::MacosKeychain)), Box::new(MemVault(file.clone(), StoreKind::File)), dir.clone()),
        dir: dir.clone(),
        server_of: Box::new(move || s2.lock().unwrap().clone()),
        now: Box::new(move || clock.load(Ordering::SeqCst)),
        dice: FixedDice::new(FixedDice::LOW),
        link_acct: Box::new(move |_s: &str| l2.lock().unwrap().clone()),
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = events.clone();
    login.set_emit(Box::new(move |s: &LoginState| e2.lock().unwrap().push(s.clone())));
    Rig { fake, login, kc, file, dir, server, events, link }
}

/// 같은 가짜 서버·시계를 보는 둘째 손잡이(다시 켠 앱 · 둘째 인스턴스)
pub(crate) fn fake_twin(f: &Fake) -> Fake {
    Fake { base: f.base.clone(), web: f.web.clone(), st: f.st.clone(), clock: f.clock.clone(), stop: Arc::new(AtomicBool::new(false)) }
}

pub(crate) fn rig() -> Rig {
    rig_with(Fake::start(), Arc::new(Mem::default()), Arc::new(Mem::default()), tmpdir("rig"))
}

impl Rig {
    pub(crate) fn sign_in(&self) -> LoginState {
        let mut a = self.login.begin(&self.fake.browser(Browse::Normal)).expect("시작");
        a.until = Instant::now() + Duration::from_secs(10);
        self.login.finish(a)
    }

    pub(crate) fn stored(&self) -> Option<String> {
        self.kc.get("refresh.prod").or_else(|| self.file.get("refresh.prod"))
    }

    pub(crate) fn calls(&self, what: &str) -> usize {
        self.fake.st.lock().unwrap().count(what)
    }
}

pub(crate) fn is_out(s: &LoginState, reason: Option<&str>) -> bool {
    matches!(s, LoginState::SignedOut { reason: r } if r.as_deref() == reason)
}

// ── 정상 로그인 ──────────────────────────────────────────────────────────────

#[test]
fn normal_login_pkce_state_exchange_and_keychain_first() {
    let r = rig();
    let s = r.sign_in();
    match &s {
        LoginState::SignedIn { account, plan, expires, store_location, offline, refresh_stuck, link_mismatch } => {
            assert!(!refresh_stuck && !link_mismatch);
            assert_eq!(account.email.as_deref(), Some("ja***@example.com"), "이메일은 가린 꼴만");
            assert_eq!(account.name.as_deref(), Some("Jamie Kim"));
            assert_eq!(plan.as_deref(), Some("pro"));
            assert!(expires.is_some());
            assert_eq!(*store_location, StoreKind::MacosKeychain, "키체인이 먼저");
            assert!(!offline);
        }
        other => panic!("로그인 안 됨: {other:?}"),
    }
    // refresh 는 키체인에만, 파일 후퇴는 없음. access 는 어디에도 저장하지 않는다
    let rt = r.kc.get("refresh.prod").expect("키체인에 refresh");
    assert!(rt.starts_with("rt_"));
    assert!(r.file.get("refresh.prod").is_none());
    assert_eq!(r.kc.map.lock().unwrap().len(), 1, "access 는 저장하지 않는다");
    let st = r.fake.st.lock().unwrap();
    let (_, h, body) = st.calls.iter().find(|(c, ..)| c == "POST /v1/auth/desktop/exchange").unwrap();
    // 같은 User-Agent · X-Client · X-App-Version 없음
    assert_eq!(h.get("user-agent").map(String::as_str), Some(USER_AGENT.as_str()));
    assert!(USER_AGENT.starts_with("ConotiAI-Desktop/"));
    assert_eq!(h.get("x-client").map(String::as_str), Some(X_CLIENT.as_str()));
    assert!(!h.contains_key("x-app-version"), "X-App-Version 은 보내지 않는다(옛 폰 앱 판정)");
    assert_eq!(body["client"]["name"], "conoti-desktop");
    assert_eq!(body["client"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(body.get("device_name").is_none(), "PC 이름은 보내지 않는다");
    let v = body["verifier"].as_str().unwrap();
    assert!(valid_verifier(v) && v.len() >= 43, "verifier 43~128자");
    // 상태 이벤트: 로그인 중 → 로그인됨
    let ev = r.events.lock().unwrap();
    assert!(ev.iter().any(|e| matches!(e, LoginState::SigningIn { silent: false, until_ms: Some(_) })), "브라우저를 기다리는 동안");
    assert!(matches!(ev.last(), Some(LoginState::SignedIn { .. })));
}

#[test]
fn pkce_shape() {
    for _ in 0..20 {
        let p = new_pkce();
        assert_eq!(p.verifier.expose().len(), 43);
        assert!(valid_verifier(p.verifier.expose()));
        assert_eq!(p.challenge.len(), 43);
        assert_eq!(p.challenge, challenge_of(&p.verifier));
        assert_eq!(p.challenge, b64url(&Sha256::digest(p.verifier.expose().as_bytes())));
        assert_eq!(p.state.len(), 22);
        assert!(p.state.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }
    assert!(!valid_verifier(&"a".repeat(42)) && !valid_verifier(&"a".repeat(129)) && !valid_verifier(&format!("{}+", "a".repeat(43))));
    assert_eq!(format!("{:?}", new_pkce()), "Pkce(<가림>)");
}

// ── 실패하는 로그인 ─────────────────────────────────────────────────────────

#[test]
fn code_reuse_is_rejected_and_consumed() {
    let r = rig();
    assert!(matches!(r.sign_in(), LoginState::SignedIn { .. }));
    let code = r.fake.st.lock().unwrap().last_code.clone().unwrap();
    // 같은 코드를 다시(다른 프로그램이 루프백에서 엿봤다 해도) — 이미 소진. verifier 를 알아도 안 된다
    let p = new_pkce();
    let e = r.fake.api().exchange(&Secret::new(code), &p.verifier).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (401, "DESKTOP_CODE_INVALID"));
}

#[test]
fn verifier_mismatch_fails_and_burns_code() {
    let r = rig();
    let mut a = r.login.begin(&r.fake.browser(Browse::OtherVerifier)).unwrap();
    a.until = Instant::now() + Duration::from_secs(10);
    let s = r.login.finish(a);
    assert_eq!(s, LoginState::Error { code: "DESKTOP_CODE_INVALID".into() });
    assert!(r.stored().is_none(), "저장 없음");
    let st = r.fake.st.lock().unwrap();
    assert!(st.codes.values().all(|c| c.used), "실패해도 코드는 소진");
}

#[test]
fn wrong_state_never_completes_then_times_out() {
    let r = rig();
    let mut a = r.login.begin(&r.fake.browser(Browse::WrongState)).unwrap();
    a.until = Instant::now() + Duration::from_millis(600);
    let s = r.login.finish(a);
    assert_eq!(s, LoginState::Error { code: "TIMEOUT".into() });
    assert_eq!(r.calls("POST /v1/auth/desktop/exchange"), 0, "state 가 틀린 코드는 교환하지 않는다");
}

#[test]
fn cancel_closes_loopback_and_signs_out() {
    let r = rig();
    let a = r.login.begin(&r.fake.browser(Browse::Silent)).unwrap();
    let port = a.rx.port;
    let l2 = r.login.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        l2.cancel();
    });
    let t = Instant::now();
    let s = r.login.finish(a);
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(is_out(&s, None), "{s:?}");
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "취소하면 루프백이 닫힌다");
}

#[test]
fn unavailable_server_does_not_open_browser() {
    let r = rig();
    r.fake.st.lock().unwrap().enabled = false;
    let opened = AtomicBool::new(false);
    let open = |_: &str| -> Result<(), String> {
        opened.store(true, Ordering::SeqCst);
        Ok(())
    };
    let e = r.login.begin(&open).unwrap_err();
    assert_eq!(e, LoginState::Unavailable);
    assert!(!opened.load(Ordering::SeqCst), "준비 안 된 서버면 브라우저를 열지 않는다");
    // 다시 시도할 수 있다(오류로 막히지 않음)
    r.fake.st.lock().unwrap().enabled = true;
    assert!(matches!(r.sign_in(), LoginState::SignedIn { .. }));
}

#[test]
fn exchange_404_is_unavailable_and_net_error_is_error() {
    let r = rig();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/desktop/exchange".into(), 404, "NOT_FOUND".into(), None));
    assert_eq!(r.sign_in(), LoginState::Unavailable);
    // 서버가 없으면(연결 거절) 시작 단계에서 망 오류
    r.fake.halt();
    let e = r.login.begin(&r.fake.browser(Browse::Normal)).unwrap_err();
    assert_eq!(e, LoginState::Error { code: "NET".into() });
}

#[test]
fn second_start_while_signing_in_is_refused() {
    let r = rig();
    let a = r.login.begin(&r.fake.browser(Browse::Silent)).unwrap();
    let e = r.login.begin(&r.fake.browser(Browse::Silent)).unwrap_err();
    assert!(matches!(e, LoginState::SigningIn { silent: false, until_ms: Some(_) }));
    r.login.cancel();
    let _ = r.login.finish(a);
}

// ── 루프백 수신기 ───────────────────────────────────────────────────────────

fn head(target: &str, host: &str, extra: &str) -> String {
    format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n")
}

#[test]
fn loopback_judge_rules() {
    let st = "S".repeat(22);
    let code = "c".repeat(43);
    let origins = vec!["https://conoti.app".to_string()];
    let ex = Expect { state: &st, origins: &origins };
    let p = 50123;
    let host = format!("127.0.0.1:{p}");
    let ok = |h: &str| judge(h.as_bytes(), p, &ex).is_some();
    let good = format!("/cb?code={code}&st={st}");
    assert!(ok(&head(&good, &host, "")));
    assert!(ok(&head(&good, &format!("[::1]:{p}"), "")), "[::1] 도 받는다");
    assert!(ok(&head(&good, &host, "Origin: https://conoti.app\r\nSec-Fetch-Mode: navigate\r\n")));
    assert!(ok(&head(&format!("/cb?st={st}&code={code}"), &host, "")), "인자 순서는 상관없다");
    // 거절
    assert!(!ok(&head(&format!("/cb?code={code}&st={}", "T".repeat(22)), &host, "")), "state 틀림");
    assert!(!ok(&head(&format!("/cb?code={code}"), &host, "")), "state 없음");
    assert!(!ok(&head(&format!("/cb?code={}&st={st}", "c".repeat(42)), &host, "")), "코드 길이");
    assert!(!ok(&head(&format!("/cb?code={}%2B&st={st}", "c".repeat(40)), &host, "")), "코드 문자");
    assert!(!ok(&head(&format!("/cb?code={code}&code={code}&st={st}"), &host, "")), "같은 이름 두 번");
    assert!(!ok(&head(&format!("{good}&next=/x"), &host, "")), "다른 인자");
    assert!(!ok(&head(&format!("/other?code={code}&st={st}"), &host, "")), "경로");
    assert!(!ok(&head(&good, "evil.example:50123", "")), "Host — DNS 다시 묶기");
    assert!(!ok(&head(&good, "localhost:50123", "")), "Host localhost 도 거절");
    assert!(!ok(&head(&good, "127.0.0.1:1", "")), "다른 포트");
    assert!(!ok(&format!("GET {good} HTTP/1.1\r\n\r\n")), "Host 없음");
    assert!(!ok(&head(&good, &host, &format!("Host: {host}\r\n"))), "Host 두 번");
    assert!(!ok(&head(&good, &host, "Origin: https://evil.example\r\n")), "다른 출처");
    assert!(!ok(&head(&good, &host, "Origin: null\r\n")), "null 출처");
    assert!(!ok(&head(&good, &host, "Sec-Fetch-Mode: no-cors\r\n")), "fetch·이미지 요청");
    assert!(!ok(&format!("POST {good} HTTP/1.1\r\nHost: {host}\r\n\r\n")), "POST");
    assert!(!ok(&format!("GET {good}#x HTTP/1.1\r\nHost: {host}\r\n\r\n")), "조각");
}

fn raw_get(port: u16, req: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[test]
fn loopback_ignores_bad_and_slow_connections_then_closes_after_one() {
    let rx = Receiver::bind().unwrap();
    let port = rx.port;
    assert!(port >= 1024);
    let st = "abcDEF123_-xyz".to_string();
    let code = b64url(&crate::relay::random::<32>());
    let (st2, code2) = (st.clone(), code.clone());
    let h = std::thread::spawn(move || {
        let origins = vec!["https://conoti.app".to_string()];
        let cancel = AtomicBool::new(false);
        rx.wait(&Expect { state: &st2, origins: &origins }, Instant::now() + Duration::from_secs(10), &cancel).map(|c| c.expose().to_string())
    });
    std::thread::sleep(Duration::from_millis(50));
    // 머리를 다 보내지 않고 붙들고 있는 연결 — 브라우저 요청을 막지 못한다
    let mut slow = TcpStream::connect(("127.0.0.1", port)).unwrap();
    slow.write_all(b"GET /cb?code=").unwrap();
    // 틀린 state(다른 프로그램의 추측) — 400, 계속 기다린다
    let bad = raw_get(port, &head(&format!("/cb?code={code}&st=guess"), &format!("127.0.0.1:{port}"), ""));
    assert!(bad.starts_with("HTTP/1.1 400"), "{bad}");
    // 다른 Host
    let bad2 = raw_get(port, &head(&format!("/cb?code={code}&st={st}"), "evil.example", ""));
    assert!(bad2.starts_with("HTTP/1.1 400"));
    // 진짜 브라우저
    let t = Instant::now();
    let good = raw_get(port, &head(&format!("/cb?code={code}&st={st}"), &format!("127.0.0.1:{port}"), "Sec-Fetch-Mode: navigate\r\n"));
    assert!(good.starts_with("HTTP/1.1 200"), "{good}");
    assert!(good.contains("Cache-Control: no-store") && good.contains("default-src 'none'"));
    assert!(t.elapsed() < Duration::from_millis(900), "느린 연결이 줄을 막지 않는다");
    assert_eq!(h.join().unwrap().unwrap(), code2);
    drop(slow);
    // 한 번 받으면 닫힌다 — 같은 요청을 다시 보낼 곳이 없다(재생 불가)
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn loopback_timeout_and_cancel() {
    let rx = Receiver::bind().unwrap();
    let origins: Vec<String> = vec![];
    let cancel = AtomicBool::new(false);
    let r = rx.wait(&Expect { state: "s", origins: &origins }, Instant::now() + Duration::from_millis(200), &cancel);
    assert_eq!(r.unwrap_err(), WaitErr::Timeout);
    let rx = Receiver::bind().unwrap();
    let cancel = AtomicBool::new(true);
    let r = rx.wait(&Expect { state: "s", origins: &origins }, Instant::now() + Duration::from_secs(5), &cancel);
    assert_eq!(r.unwrap_err(), WaitErr::Cancelled);
}

// ── 갱신 ────────────────────────────────────────────────────────────────────

#[test]
fn refresh_rotates_saves_new_before_use_and_respects_grace() {
    let r = rig();
    r.sign_in();
    let first = r.stored().unwrap();
    // 5분 전까지는 갱신하지 않는다
    r.fake.advance(3600 - 301);
    r.login.tick();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 0);
    r.fake.advance(2);
    r.login.tick();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "끝나기 5분 전 선갱신");
    let second = r.stored().unwrap();
    assert_ne!(first, second, "회전된 refresh 를 곧바로 저장");
    // 유예 창(30초) 안에서는 사용자가 눌러도 다시 회전하지 않는다
    r.login.refresh_now();
    r.login.refresh_now();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1);
    r.fake.advance(31);
    r.login.refresh_now();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 2);
    // 보낸 refresh 는 늘 저장소의 지금 값
    let st = r.fake.st.lock().unwrap();
    let sent: Vec<&str> = st.calls.iter().filter(|(c, ..)| c == "POST /v1/auth/refresh").map(|(_, _, b)| b["refresh_token"].as_str().unwrap()).collect();
    assert_eq!(sent[0], first);
    assert_eq!(sent[1], second);
    // 갱신 요청도 같은 User-Agent
    assert!(st.calls.iter().filter(|(c, ..)| c == "POST /v1/auth/refresh").all(|(_, h, _)| h.get("user-agent").map(String::as_str) == Some(USER_AGENT.as_str()) && !h.contains_key("x-app-version")));
}

#[test]
fn access_token_refreshes_right_before_request() {
    let r = rig();
    r.sign_in();
    let a1 = r.login.access_token().unwrap();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 0);
    r.fake.advance(3500);
    let a2 = r.login.access_token().unwrap();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "요청 직전 만료 확인");
    assert!(!a1.ct_eq(&a2));
}

#[test]
fn concurrent_refresh_is_single_flight() {
    let r = rig();
    r.sign_in();
    r.fake.advance(3500);
    let hs: Vec<_> = (0..8)
        .map(|_| {
            let l = r.login.clone();
            std::thread::spawn(move || l.refresh_now())
        })
        .collect();
    for h in hs {
        assert!(matches!(h.join().unwrap(), LoginState::SignedIn { .. }));
    }
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "여럿이 동시에 눌러도 서버 회전은 한 번");
    assert_eq!(r.fake.st.lock().unwrap().fams.values().filter(|v| **v).count(), 1, "재사용 감지 없음");
}

#[test]
fn two_instances_share_store_and_never_trip_reuse() {
    // 같은 데이터 폴더·같은 저장소의 두 인스턴스(개발/운영 빌드 동시 실행 등). 잠금 파일 아래에서 저장소 값을 다시 읽는다
    let fake = Fake::start();
    let (kc, file, dir) = (Arc::new(Mem::default()), Arc::new(Mem::default()), tmpdir("two"));
    let a = rig_with(fake, kc.clone(), file.clone(), dir.clone());
    a.sign_in();
    // 둘째 인스턴스는 켤 때 저장소에서 읽는다
    let b_fake = fake_twin(&a.fake);
    let b = rig_with(b_fake, kc.clone(), file.clone(), dir.clone());
    b.login.restore(); // 회전 1(b)
    assert!(matches!(b.login.state(), LoginState::SignedIn { .. }));
    // a 는 메모리에 옛 refresh — 그대로 내면 재사용(403). 저장소를 다시 읽으므로 b 가 회전한 값으로 간다
    a.fake.advance(3500);
    a.login.tick();
    assert!(matches!(a.login.state(), LoginState::SignedIn { offline: false, .. }), "{:?}", a.login.state());
    b.fake.advance(40);
    b.login.refresh_now();
    assert!(matches!(b.login.state(), LoginState::SignedIn { offline: false, .. }));
    let st = a.fake.st.lock().unwrap();
    assert_eq!(st.count("POST /v1/auth/refresh"), 3, "b 되살리기 · a 선갱신 · b 지금 갱신");
    assert!(st.fams.values().all(|v| *v), "재사용 감지로 끊긴 계열이 없다");
    assert!(std::fs::metadata(dir.join(LOCK_FILE)).is_ok(), "잠금 파일");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join(LOCK_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn store_save_failure_falls_back_to_file_then_deletes_old() {
    let r = rig();
    r.kc.fail_set.store(true, Ordering::SeqCst);
    let s = r.sign_in();
    assert!(matches!(s, LoginState::SignedIn { store_location: StoreKind::File, .. }), "{s:?}");
    let ops = r.kc.ops.lock().unwrap().clone();
    let fops = r.file.ops.lock().unwrap().clone();
    // 키체인 쓰기 실패 → 파일에 쓴 **뒤에** 키체인 옛 값 지우기
    assert!(ops.iter().any(|o| o == "set refresh.prod"));
    assert!(fops.iter().any(|o| o == "set refresh.prod"));
    assert_eq!(ops.last().map(String::as_str), Some("delete refresh.prod"));
    // 파일 모드는 이어진다(회전한 값도 파일에)
    r.kc.fail_set.store(false, Ordering::SeqCst);
    r.fake.advance(3500);
    r.login.tick();
    assert!(r.file.get("refresh.prod").is_some() && r.kc.get("refresh.prod").is_none());
    assert!(matches!(r.login.state(), LoginState::SignedIn { store_location: StoreKind::File, .. }));
}

#[test]
fn keychain_denied_falls_back_without_touching_keychain_again() {
    // 허용 창을 거절(Denied) — 파일에 저장하고, 같은 창을 또 띄울 지우기는 하지 않는다
    let r = rig();
    r.kc.deny_set.store(true, Ordering::SeqCst);
    let s = r.sign_in();
    assert!(matches!(s, LoginState::SignedIn { store_location: StoreKind::File, .. }), "{s:?}");
    let ops = r.kc.ops.lock().unwrap().clone();
    assert!(!ops.iter().any(|o| o.starts_with("delete")), "{ops:?}");
    assert!(r.file.get("refresh.prod").is_some());
    // 로그아웃은 둘 다 지운다
    r.kc.deny_set.store(false, Ordering::SeqCst);
    assert!(is_out(&r.login.logout(), Some("logged_out")));
    assert!(r.kc.ops.lock().unwrap().iter().any(|o| o == "delete refresh.prod"));
    assert!(r.stored().is_none());
}

#[test]
fn store_total_failure_keeps_memory_only() {
    let r = rig();
    r.kc.fail_set.store(true, Ordering::SeqCst);
    r.file.fail_set.store(true, Ordering::SeqCst);
    let s = r.sign_in();
    assert!(matches!(s, LoginState::SignedIn { store_location: StoreKind::Memory, .. }), "{s:?}");
    // 저장소가 비어 있어도 메모리 로그인은 '다른 곳에서 로그아웃'으로 보지 않는다
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, .. }));
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1);
}

// ── 오류 표 ─────────────────────────────────────────────────────────────────

#[test]
fn error_table_revoked_reused_unauthenticated() {
    // 401 SESSION_REVOKED — 다른 곳에서 로그아웃(서버가 그 계열을 끊음)
    let r = rig();
    r.sign_in();
    let fam = r.fake.st.lock().unwrap().fams.keys().next().unwrap().clone();
    r.fake.st.lock().unwrap().fams.insert(fam, false);
    r.fake.advance(3500);
    r.login.tick();
    assert!(is_out(&r.login.state(), Some("revoked")));
    assert!(r.stored().is_none(), "로컬 삭제");

    // 403 REFRESH_TOKEN_REUSED — 보안 로그아웃, 다시 시도하지 않는다
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 403, "REFRESH_TOKEN_REUSED".into(), None));
    r.fake.advance(3500);
    r.login.tick();
    assert!(is_out(&r.login.state(), Some("reused")));
    assert!(r.stored().is_none());
    for _ in 0..3 {
        r.fake.advance(600);
        r.login.tick();
        r.login.refresh_now();
    }
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "재사용 403 뒤 다시 시도 없음");

    // 401 UNAUTHENTICATED(모르는 토큰·60일 만료) — 다시 로그인
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 401, "UNAUTHENTICATED".into(), None));
    r.fake.advance(3500);
    r.login.tick();
    assert!(is_out(&r.login.state(), Some("expired")));
    assert!(r.stored().is_none());
}

#[test]
fn error_table_network_keeps_login_with_jittered_backoff() {
    let r = rig();
    r.sign_in();
    let before = r.stored().unwrap();
    // 503 — 로그인 유지·오프라인 표시·백오프
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 503, "HTTP".into(), None));
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: true, .. }));
    assert_eq!(r.stored().unwrap(), before, "저장된 로그인은 그대로");
    let next = r.login.lock().next_try;
    let now = r.fake.clock.load(Ordering::SeqCst);
    assert!((12..=18).contains(&(next - now)), "첫 백오프 15초 ±20%: {}", next - now);
    r.login.tick();
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "백오프 동안은 다시 안 함");
    // 429 Retry-After 를 따른다
    r.fake.advance(20);
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 429, "RATE_LIMITED".into(), Some(120)));
    r.login.tick();
    let next = r.login.lock().next_try;
    let now = r.fake.clock.load(Ordering::SeqCst);
    assert!((96..=144).contains(&(next - now)), "Retry-After 120 ±20%: {}", next - now);
    // 서버가 아예 안 닿음(연결 거절) — 같은 처리
    r.fake.advance(200);
    r.fake.halt();
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: true, .. }));
    assert_eq!(r.stored().unwrap(), before);
}

#[test]
fn backoff_jitter_upper_end() {
    // FixedDice::HIGH — 흔들기 범위의 뒤 끝
    let fake = Fake::start();
    let (b, w) = (fake.base.clone(), fake.web.clone());
    let clock = fake.clock.clone();
    let dir = tmpdir("hi");
    let login = Login::new(Deps {
        api_for: Box::new(move |_s: &str| Arc::new(HttpAuth::with_base(&b, &w)) as Arc<dyn AuthApi>),
        store: TokenStore::new(Box::new(MemVault(Arc::new(Mem::default()), StoreKind::MacosKeychain)), Box::new(MemVault(Arc::new(Mem::default()), StoreKind::File)), dir.clone()),
        dir,
        server_of: Box::new(|| "prod".into()),
        now: Box::new(move || clock.load(Ordering::SeqCst)),
        dice: FixedDice::new(FixedDice::HIGH),
        link_acct: Box::new(|_s: &str| None),
    });
    let mut a = login.begin(&fake.browser(Browse::Normal)).unwrap();
    a.until = Instant::now() + Duration::from_secs(10);
    login.finish(a);
    fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 502, "HTTP".into(), None));
    fake.advance(3500);
    login.tick();
    let next = login.lock().next_try - fake.clock.load(Ordering::SeqCst);
    assert_eq!(next, 18, "15초 +20%");
}

// ── 로그아웃 ────────────────────────────────────────────────────────────────

#[test]
fn logout_tells_server_and_always_deletes_locally() {
    let r = rig();
    r.sign_in();
    let s = r.login.logout();
    assert!(is_out(&s, Some("logged_out")));
    assert!(r.stored().is_none());
    let st = r.fake.st.lock().unwrap();
    let (_, h, body) = st.calls.iter().find(|(c, ..)| c == "POST /v1/auth/logout").unwrap();
    assert!(h.get("authorization").is_some_and(|a| a.starts_with("Bearer ")));
    assert!(h.get("idempotency-key").is_some_and(|k| k.len() == 32));
    assert!(body["refresh_token"].as_str().is_some_and(|t| t.starts_with("rt_")), "본문 refresh(그 계열 폐기)");
    assert!(st.fams.values().all(|v| !*v), "서버의 로그인 계열이 끊겼다");
}

#[test]
fn logout_refreshes_expired_access_first() {
    let r = rig();
    r.sign_in();
    r.fake.advance(3590); // access 만료 직전
    let s = r.login.logout();
    assert!(is_out(&s, Some("logged_out")));
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "만료된 access 로는 401 — 먼저 갱신");
    assert_eq!(r.calls("POST /v1/auth/logout"), 1);
}

#[test]
fn logout_falls_back_to_local_when_refresh_401_403_or_offline() {
    for (status, code) in [(401u16, "SESSION_REVOKED"), (403, "REFRESH_TOKEN_REUSED")] {
        let r = rig();
        r.sign_in();
        r.fake.advance(3590);
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), status, code.into(), None));
        let s = r.login.logout();
        assert!(is_out(&s, Some("logged_out")), "{s:?}");
        assert!(r.stored().is_none());
        assert_eq!(r.calls("POST /v1/auth/logout"), 0, "refresh 가 {status} 면 로컬 삭제만");
    }
    // 서버에 안 닿음 — 그래도 지운다(이유: 서버에 알리지 못함)
    let r = rig();
    r.sign_in();
    r.fake.halt();
    let s = r.login.logout();
    assert!(is_out(&s, Some("logged_out_local")), "{s:?}");
    assert!(r.stored().is_none());
    // 저장소 삭제 실패 — 숨기지 않는다
    let r = rig();
    r.sign_in();
    r.kc.fail_delete.store(true, Ordering::SeqCst);
    assert_eq!(r.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
}

#[test]
fn logout_cancels_signing_in() {
    let r = rig();
    let a = r.login.begin(&r.fake.browser(Browse::Silent)).unwrap();
    let l2 = r.login.clone();
    let h = std::thread::spawn(move || l2.finish(a));
    std::thread::sleep(Duration::from_millis(100));
    r.login.logout();
    let _ = h.join().unwrap();
    assert!(is_out(&r.login.state(), Some("logged_out")) || is_out(&r.login.state(), None));
}

// ── 켤 때(조용히 되살리기)·로그인 안 한 상태 ──────────────────────────────────

#[test]
fn restore_silently_refreshes_and_fetches_profile() {
    let r = rig();
    r.sign_in();
    let kc = r.kc.clone();
    let file = r.file.clone();
    let dir = r.dir.clone();
    let fake2 = fake_twin(&r.fake);
    r.fake.advance(120);
    // 앱을 다시 켬 — 메모리는 비고 저장소만 남는다
    let again = rig_with(fake2, kc, file, dir);
    again.login.restore();
    match again.login.state() {
        LoginState::SignedIn { account, plan, offline, store_location, .. } => {
            assert_eq!(account.email.as_deref(), Some("ja***@example.com"));
            assert_eq!(account.name.as_deref(), Some("제이미"), "다시 켰을 때는 코노티 닉네임");
            assert_eq!(plan.as_deref(), Some("pro"), "요금제는 access 의 plan");
            assert!(!offline);
            assert_eq!(store_location, StoreKind::MacosKeychain);
        }
        s => panic!("{s:?}"),
    }
    let ev = again.events.lock().unwrap();
    assert!(matches!(ev.first(), Some(LoginState::SigningIn { silent: true, .. })));
}

#[test]
fn restore_offline_keeps_login_and_recovers() {
    let r = rig();
    r.sign_in();
    let fake2 = fake_twin(&r.fake);
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 503, "HTTP".into(), None));
    let again = rig_with(fake2, r.kc.clone(), r.file.clone(), r.dir.clone());
    again.login.restore();
    match again.login.state() {
        LoginState::SignedIn { offline, expires, account, .. } => {
            assert!(offline);
            assert!(expires.is_none(), "access 없음");
            assert_eq!(account, AccountView::default());
        }
        s => panic!("{s:?}"),
    }
    again.fake.advance(30);
    again.login.tick();
    assert!(matches!(again.login.state(), LoginState::SignedIn { offline: false, ref account, .. } if account.email.is_some()));
}

#[test]
fn signed_out_startup_makes_no_network_calls() {
    let r = rig();
    r.login.restore();
    assert!(is_out(&r.login.state(), None));
    for _ in 0..5 {
        r.fake.advance(3600);
        r.login.tick();
    }
    assert!(r.login.access_token().is_none());
    assert!(r.fake.st.lock().unwrap().calls.is_empty(), "로그인하지 않으면 서버를 부르지 않는다");
    assert!(r.kc.ops.lock().unwrap().iter().all(|o| o.starts_with("get ")), "읽기만");
}

#[test]
fn store_read_failure_is_error_without_network() {
    let r = rig();
    r.kc.map.lock().unwrap().insert("refresh.prod".into(), "rt_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
    r.kc.fail_get.store(true, Ordering::SeqCst);
    r.login.restore();
    assert_eq!(r.login.state(), LoginState::Error { code: "STORE_READ".into() });
    assert!(r.fake.st.lock().unwrap().calls.is_empty());
    // 다시 로그인할 수 있다
    r.kc.fail_get.store(false, Ordering::SeqCst);
    assert!(matches!(r.sign_in(), LoginState::SignedIn { .. }));
}

#[test]
fn other_instance_logout_is_noticed() {
    let r = rig();
    r.sign_in();
    r.kc.map.lock().unwrap().clear(); // 다른 인스턴스가 로그아웃
    r.fake.advance(3500);
    r.login.tick();
    assert!(is_out(&r.login.state(), Some("logged_out")));
    assert_eq!(r.calls("POST /v1/auth/refresh"), 0, "지워진 로그인을 다시 쓰지 않는다");
}

#[test]
fn dev_build_server_switch_uses_separate_slot() {
    let r = rig();
    r.sign_in();
    assert!(r.kc.get("refresh.prod").is_some());
    *r.server.lock().unwrap() = "dev".into();
    r.login.tick(); // 서버가 바뀜 — 그 서버의 칸(비어 있음)을 읽는다
    assert!(is_out(&r.login.state(), None));
    assert!(r.kc.get("refresh.prod").is_some(), "다른 서버의 로그인은 건드리지 않는다");
    *r.server.lock().unwrap() = "prod".into();
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { .. }));
}

// ── 비밀 값이 로그·출력·상태에 없다 ──────────────────────────────────────────

#[test]
fn secrets_never_reach_logs_debug_or_state() {
    let r = rig();
    r.sign_in();
    let s_in = serde_json::to_string(&r.login.state()).unwrap();
    let dbg = format!("{:?}", r.login);
    r.fake.advance(3500);
    r.login.tick();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 503, "HTTP".into(), None));
    r.fake.advance(3500);
    r.login.tick();
    let dbg2 = format!("{:?}", r.login);
    r.fake.advance(60);
    r.login.logout();
    // 실패 경로도
    let r2 = rig();
    let mut a = r2.login.begin(&r2.fake.browser(Browse::OtherVerifier)).unwrap();
    a.until = Instant::now() + Duration::from_secs(10);
    let e = r2.login.finish(a);
    let mut outs = vec![s_in, dbg, dbg2, format!("{e:?}"), serde_json::to_string(&r.events.lock().unwrap().clone()).unwrap()];
    outs.extend(diag_lines());
    let mut secrets = r.fake.st.lock().unwrap().secrets.clone();
    secrets.extend(r2.fake.st.lock().unwrap().secrets.clone());
    secrets.push(r.fake.st.lock().unwrap().email.clone());
    assert!(secrets.len() >= 8);
    for s in &secrets {
        assert!(s.len() >= 16, "검사할 값은 충분히 길다");
        for o in &outs {
            assert!(!o.contains(s.as_str()), "비밀 값이 출력에 있다");
        }
    }
    // Secret 의 Debug
    assert_eq!(format!("{:?}", Secret::new("rt_topsecret".into())), "Secret(<가림>)");
}

#[test]
fn module_never_prints_or_touches_db() {
    // 로그인 모듈은 표준 출력·오류로 아무것도 찍지 않고(진단은 diag 하나), DB·폰 연결·계정 연결 파일을 쓰지 않는다 — 로그인 실패가 AI 작업에
    // 영향을 줄 길이 없다
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/account_login");
    for f in ["mod.rs", "http.rs", "loopback.rs", "pkce.rs", "secret.rs", "store.rs"] {
        let src = std::fs::read_to_string(dir.join(f)).unwrap();
        for bad in ["println!", "eprintln!", "dbg!", "rusqlite", "set_meta", "execute(", "Account::", "save_file", "ACCOUNT_FILE"] {
            assert!(!src.contains(bad), "{f} 에 {bad}");
        }
    }
}

// ── 저장소 ──────────────────────────────────────────────────────────────────

#[test]
fn file_vault_is_private_atomic_and_strict() {
    let dir = tmpdir("fv");
    let v = FileVault::new(dir.clone());
    assert!(v.get("refresh.prod").unwrap().is_none());
    let rt = Secret::new("rt_abcdefghijklmnopqrstuvwxyz012345".into());
    v.set("refresh.prod", &rt).unwrap();
    let p = dir.join("login-prod.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600, "본인만 읽기");
    }
    assert!(v.get("refresh.prod").unwrap().unwrap().ct_eq(&rt));
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["login-prod.json".to_string()], "임시 파일이 남지 않는다");
    // 꼴이 틀린 파일 — 쓰지 않는다
    std::fs::write(&p, br#"{"v":1,"rt":"short"}"#).unwrap();
    assert_eq!(v.get("refresh.prod").unwrap_err(), StoreErr::Broken);
    std::fs::write(&p, br#"{"v":1,"rt":"rt_abcdefghijklmnopqrstuvwxyz012345","x":1}"#).unwrap();
    assert_eq!(v.get("refresh.prod").unwrap_err(), StoreErr::Broken);
    v.delete("refresh.prod").unwrap();
    v.delete("refresh.prod").unwrap();
    assert!(!p.exists());
    assert_eq!(super::store::file_name("refresh.dev"), "login-dev.json");
    assert_eq!(super::store::file_name("refresh.../x"), "login-x.json");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn token_store_file_mode_only_by_app_mark_and_cleans_leftovers() {
    let kc = Arc::new(Mem::default());
    let dir = tmpdir("ts");
    let store = TokenStore::new(Box::new(MemVault(kc.clone(), StoreKind::WindowsCredential)), Box::new(FileVault::new(dir.clone())), dir.clone());
    let a = Secret::new("rt_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
    assert_eq!(store.save("prod", &a, true).unwrap(), StoreKind::WindowsCredential);
    // 표식 없는 토큰 파일(깨진 것이든 형식이 맞는 것이든)은 읽지 않는다 — OS 저장소 값
    std::fs::write(dir.join("login-prod.json"), b"{").unwrap();
    let (got, kind) = store.load("prod").unwrap().unwrap();
    assert!(got.ct_eq(&a) && kind == StoreKind::WindowsCredential);
    // 다시 저장하면 남은 파일을 지운다
    assert_eq!(store.save("prod", &a, false).unwrap(), StoreKind::WindowsCredential);
    assert!(!dir.join("login-prod.json").exists());
    assert!(!store.file_mode("prod"));
    // 서버별 칸
    assert!(store.load("dev").unwrap().is_none());
    store.delete("prod").unwrap();
    assert!(store.load("prod").unwrap().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn os_vault_unavailable_means_file() {
    struct NoOs;
    impl Vault for NoOs {
        fn kind(&self) -> StoreKind {
            StoreKind::File
        }
        fn get(&self, _: &str) -> Result<Option<Secret>, StoreErr> {
            Err(StoreErr::Unavailable)
        }
        fn set(&self, _: &str, _: &Secret) -> Result<(), StoreErr> {
            Err(StoreErr::Unavailable)
        }
        fn delete(&self, _: &str) -> Result<(), StoreErr> {
            Err(StoreErr::Unavailable)
        }
    }
    let dir = tmpdir("noos");
    let store = TokenStore::new(Box::new(NoOs), Box::new(FileVault::new(dir.clone())), dir.clone());
    assert!(store.load("prod").unwrap().is_none());
    let a = Secret::new("rt_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
    assert_eq!(store.save("prod", &a, true).unwrap(), StoreKind::File);
    assert!(store.file_mode("prod"), "OS 저장소가 없는 곳 — 앱이 겪은 실패로 표식");
    assert_eq!(store.load("prod").unwrap().unwrap().1, StoreKind::File);
    store.delete("prod").unwrap();
    assert!(!store.file_mode("prod") && !dir.join(super::store::marks_name("prod")).exists(), "지우면 표식도");
    let _ = std::fs::remove_dir_all(dir);
}

/// 실제 OS 보안 저장소 왕복 — 시험 전용 서비스 이름으로 만들고 끝에 지운다(사용자의 키체인 항목은 건드리지 않는다).
/// 기본 `cargo test` 에서는 돌지 않는다: `cargo test keychain_live_roundtrip -- --ignored`
#[test]
#[ignore]
fn keychain_live_roundtrip() {
    use super::store::OsVault;
    let service = format!("conoti-ai-test-{}", crate::relay::hex(&crate::relay::random::<6>()));
    let v = OsVault::new(&service);
    let key = "refresh.prod";
    let a = Secret::new(format!("rt_{}", b64url(&crate::relay::random::<32>())));
    let b = Secret::new(format!("rt_{}", b64url(&crate::relay::random::<32>())));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(v.get(key).unwrap().is_none());
        v.set(key, &a).unwrap();
        assert!(v.get(key).unwrap().unwrap().ct_eq(&a));
        v.set(key, &b).unwrap(); // 덮어쓰기(회전)
        assert!(v.get(key).unwrap().unwrap().ct_eq(&b));
        v.delete(key).unwrap();
        assert!(v.get(key).unwrap().is_none());
        v.delete(key).unwrap(); // 없어도 Ok
    }));
    let _ = v.delete(key); // 실패해도 남기지 않는다
    assert!(v.get(key).map(|x| x.is_none()).unwrap_or(true), "시험 항목이 남지 않았다");
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

// ── 작은 규칙들 ─────────────────────────────────────────────────────────────

#[test]
fn mask_and_clean_rules() {
    assert_eq!(mask_email("jamie.example@example.com").as_deref(), Some("ja***@example.com"));
    assert_eq!(mask_email("ab@x.io").as_deref(), Some("a***@x.io"));
    assert_eq!(mask_email("a@x.io").as_deref(), Some("a***@x.io"));
    assert_eq!(mask_email("no-at-sign"), None);
    assert_eq!(mask_email("x@localhost"), None);
    assert_eq!(mask_email("\u{202E}evil@x.io").as_deref(), Some("ev***@x.io"), "글 방향 문자 제거");
    assert_eq!(clean_plan(" PRO "), Some("pro".into()));
    assert_eq!(clean_plan("ai_pro"), Some("ai_pro".into()));
    assert_eq!(clean_plan("pro<script>"), None);
    assert_eq!(super::http::clean_text("  Jamie\u{200B} Kim\n ", 40).as_deref(), Some("Jamie Kim"));
}

#[test]
fn timing_uses_lifetime_not_server_clock() {
    // 서버 시계가 PC 보다 2시간 빨라도 수명(exp - iat)으로 잰다
    let c = super::http::Claims { exp: Some(T0 + 7200 + 3600), iat: Some(T0 + 7200), ..Default::default() };
    let (until, due) = timing(T0, &c);
    assert_eq!(until, T0 + 3600);
    assert_eq!(due, T0 + 3300);
    // 짧은 수명은 1/5 전에
    let c = super::http::Claims { exp: Some(T0 + 600), iat: Some(T0), ..Default::default() };
    assert_eq!(timing(T0, &c), (T0 + 600, T0 + 480));
    // 모르면 1시간
    assert_eq!(timing(T0, &super::http::Claims::default()), (T0 + 3600, T0 + 3300));
    // JWT 에서 읽기
    let f = Fake::start();
    let t = f.st.lock().unwrap().jwt("f", "rt_f");
    let c = claims(&Secret::new(t));
    assert_eq!(c.exp.zip(c.iat).map(|(e, i)| e - i), Some(3600));
    assert_eq!(c.plan.as_deref(), Some("pro"));
}

#[test]
fn error_codes_and_reasons_are_known_to_the_screen() {
    let ts = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/loginText.ts")).unwrap();
    for c in ERROR_CODES {
        assert!(ts.contains(&format!("{c}:")), "화면 문구에 오류 {c}");
    }
    for r in OUT_REASONS {
        assert!(ts.contains(&format!("{r}:")), "화면 문구에 이유 {r}");
    }
    for k in ["macos_keychain", "windows_credential", "file", "memory"] {
        assert!(ts.contains(&format!("{k}:")), "저장 위치 {k}");
    }
}

#[test]
fn release_build_targets_only_production() {
    let api = HttpAuth::for_server("prod");
    assert_eq!(api.web_base(), "https://conoti.app");
    let dev = HttpAuth::for_server("dev");
    if cfg!(feature = "dev-server") {
        assert_ne!(dev.web_base(), "https://conoti.app");
        assert!(dev.web_base().starts_with("https://"));
    } else {
        assert_eq!(dev.web_base(), "https://conoti.app", "운영 빌드는 무엇을 받든 운영 서버");
    }
    if !crate::relay::DEV_SERVER_BUILD {
        assert_eq!(super::current_server(), "prod");
    }
}

#[test]
fn http_rejects_redirects_big_and_non_json_bodies() {
    // 리다이렉트를 따르지 않는다 · 64 KiB 넘는 본문 · JSON 아닌 성공 응답
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let k = n2.fetch_add(1, Ordering::SeqCst);
            // 요청을 끝까지 읽고 답한다(덜 읽고 닫으면 상대가 RST 를 받아 망 오류로 보인다)
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim_end().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            let _ = r.read_exact(&mut body);
            let mut s = s;
            let resp = match k {
                0 => "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                1 => {
                    let big = format!("{{\"data\":{{\"access_token\":\"{}\"}}}}", "a".repeat(70_000));
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{big}", big.len())
                }
                2 => "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".to_string(),
                _ => "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=latin1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_string(),
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });
    let api = HttpAuth::with_base(&format!("http://127.0.0.1:{port}/v1"), "x");
    let rt = Secret::new("rt_cccccccccccccccccccccccccccccccc".into());
    assert_eq!(api.refresh(&rt).unwrap_err().code, "REDIRECT");
    assert_eq!(api.refresh(&rt).unwrap_err().code, "BAD_RESPONSE");
    assert_eq!(api.refresh(&rt).unwrap_err().code, "BAD_RESPONSE");
    assert_eq!(api.refresh(&rt).unwrap_err().code, "BAD_RESPONSE");
    assert_eq!(n.load(Ordering::SeqCst), 4, "리다이렉트를 따라가지 않았다");
}

// ── 독립 리뷰 지적의 재현 → 고침 ────────────────────────────────────────────

pub(crate) fn refresh_sent(r: &Rig) -> Vec<String> {
    let st = r.fake.st.lock().unwrap();
    st.calls.iter().filter(|(c, ..)| c == "POST /v1/auth/refresh").map(|(_, _, b)| b["refresh_token"].as_str().unwrap_or("").to_string()).collect()
}

#[test]
fn rotation_save_failure_keeps_newest_in_memory_and_never_trips_reuse() {
    // 옛 값이 남은 저장소(저장·지우기 모두 실패)에서 다음 갱신 — 다시 읽기가 그 값을 "다른 인스턴스의 회전값"으로 오인해 내면 30초 유예가
    // 지나 서버가 재사용(403)으로 그 로그인 계열을 끊는다
    let r = rig();
    r.sign_in();
    let rt0 = r.stored().unwrap();
    for m in [&r.kc, &r.file] {
        m.fail_set.store(true, Ordering::SeqCst);
        m.fail_delete.store(true, Ordering::SeqCst);
    }
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { store_location: StoreKind::Memory, offline: false, .. }), "{:?}", r.login.state());
    assert_eq!(r.stored().as_deref(), Some(rt0.as_str()), "저장소에는 옛 값이 남았다");
    for m in [&r.kc, &r.file] {
        m.fail_set.store(false, Ordering::SeqCst);
        m.fail_delete.store(false, Ordering::SeqCst);
    }
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, store_location: StoreKind::MacosKeychain, .. }), "{:?}", r.login.state());
    let sent = refresh_sent(&r);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], rt0);
    assert_ne!(sent[1], rt0, "저장하지 못해 남은 내 이전 세대를 다시 내지 않는다 — 메모리의 최신 값");
    assert!(r.fake.st.lock().unwrap().fams.values().all(|v| *v), "재사용 감지로 끊긴 계열이 없다");
    let now = r.stored().unwrap();
    assert!(now != rt0 && !sent.contains(&now), "회전한 최신 값을 다시 저장했다");
}

#[test]
fn rotation_save_failure_removes_stale_value_so_restart_is_plain_sign_in() {
    // 저장은 못 했지만 지우기는 된다 — 옛 값을 지워 다시 켜면 "보안 로그아웃"이 아니라 그냥 로그인 전(memoryWarn 문구와 같은 동작)
    let r = rig();
    r.sign_in();
    r.kc.fail_set.store(true, Ordering::SeqCst);
    r.file.fail_set.store(true, Ordering::SeqCst);
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { store_location: StoreKind::Memory, .. }));
    assert!(r.stored().is_none(), "옛 값을 지웠다");
    let again = rig_with(fake_twin(&r.fake), r.kc.clone(), r.file.clone(), r.dir.clone());
    again.login.restore();
    assert!(is_out(&again.login.state(), None), "{:?}", again.login.state());
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1, "다시 켠 앱은 서버를 부르지 않는다");
    // 이 실행은 메모리 값으로 이어 가고, 저장이 되면 다시 키체인에
    r.kc.fail_set.store(false, Ordering::SeqCst);
    r.file.fail_set.store(false, Ordering::SeqCst);
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { store_location: StoreKind::MacosKeychain, offline: false, .. }));
    assert!(r.fake.st.lock().unwrap().fams.values().all(|v| *v));
}

#[test]
fn planted_token_file_does_not_downgrade_keychain_or_get_used() {
    // 같은 사용자의 다른 프로그램이 형식·권한(600)까지 맞춘 토큰 파일을 둔다 — 표식 없이 놓인 파일은 저장 위치도, 읽는 값도 바꾸지 못한다
    let kc = Arc::new(Mem::default());
    let dir = tmpdir("plant");
    let store = TokenStore::new(Box::new(MemVault(kc.clone(), StoreKind::MacosKeychain)), Box::new(FileVault::new(dir.clone())), dir.clone());
    let plant = || FileVault::new(dir.clone()).set("refresh.prod", &Secret::new("rt_planted_by_other_process_0000".into())).unwrap();
    plant();
    let real = Secret::new("rt_REAL_TOKEN_aaaaaaaaaaaaaaaaaaaaaaaa".into());
    assert_eq!(store.save("prod", &real, true).unwrap(), StoreKind::MacosKeychain, "새 로그인은 키체인 먼저");
    assert_eq!(kc.get("refresh.prod").as_deref(), Some(real.expose()));
    assert!(!dir.join("login-prod.json").exists(), "놓인 파일은 지운다");
    plant();
    let (got, kind) = store.load("prod").unwrap().unwrap();
    assert!(got.ct_eq(&real) && kind == StoreKind::MacosKeychain, "표식 없는 파일은 읽지 않는다");
    let real2 = Secret::new("rt_REAL_TOKEN_bbbbbbbbbbbbbbbbbbbbbbbb".into());
    assert_eq!(store.save("prod", &real2, false).unwrap(), StoreKind::MacosKeychain, "회전 저장도 키체인");
    assert!(!store.file_mode("prod"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn planted_file_during_session_is_ignored_and_keychain_kept() {
    let r = rig();
    r.sign_in();
    r.file.map.lock().unwrap().insert("refresh.prod".into(), "rt_planted_by_other_process_0000".into());
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { store_location: StoreKind::MacosKeychain, offline: false, .. }), "{:?}", r.login.state());
    assert!(r.kc.get("refresh.prod").is_some(), "키체인 값이 남는다");
    assert!(!refresh_sent(&r).iter().any(|t| t.contains("planted")), "놓인 값을 서버에 내지 않는다");
    assert!(r.file.get("refresh.prod").is_none(), "키체인에 저장하며 놓인 파일을 지운다");
}

#[cfg(unix)]
#[test]
fn file_mode_needs_app_mark_and_private_files() {
    use std::os::unix::fs::PermissionsExt;
    let kc = Arc::new(Mem::default());
    kc.deny_set.store(true, Ordering::SeqCst);
    let dir = tmpdir("mark");
    let store = TokenStore::new(Box::new(MemVault(kc.clone(), StoreKind::MacosKeychain)), Box::new(FileVault::new(dir.clone())), dir.clone());
    let a = Secret::new("rt_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
    assert_eq!(store.save("prod", &a, true).unwrap(), StoreKind::File, "키체인 거절 → 파일");
    let (tok, marks) = (dir.join("login-prod.json"), dir.join(super::store::marks_name("prod")));
    assert_eq!(super::store::marks_name("prod"), "login-prod.marks.json");
    let mode = |p: &std::path::Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&marks), 0o600, "표식도 본인만");
    let body = std::fs::read_to_string(&marks).unwrap();
    assert!(!body.contains("rt_"), "표식에 토큰 값이 없다");
    assert_eq!(store.load("prod").unwrap().unwrap().1, StoreKind::File);
    // 토큰 파일 권한이 600 이 아니면 믿지 않고, 고쳐 주지도 않는다
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(store.load("prod").unwrap_err(), StoreErr::Untrusted);
    assert_eq!(mode(&tok), 0o644);
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    // 다른 곳을 가리키는 심볼릭 링크
    let real = dir.join("elsewhere.json");
    std::fs::rename(&tok, &real).unwrap();
    std::os::unix::fs::symlink(&real, &tok).unwrap();
    assert_eq!(store.load("prod").unwrap_err(), StoreErr::Untrusted);
    std::fs::remove_file(&tok).unwrap();
    std::fs::rename(&real, &tok).unwrap();
    assert!(store.load("prod").unwrap().unwrap().0.ct_eq(&a));
    // 표식 권한이 틀리면 표식이 없는 것으로 — 파일 모드가 아니다(키체인만 읽는다)
    std::fs::set_permissions(&marks, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!store.file_mode("prod"));
    assert!(store.load("prod").unwrap().is_none());
    std::fs::set_permissions(&marks, std::fs::Permissions::from_mode(0o600)).unwrap();
    // 회전은 파일 모드를 이어 간다(거절한 허용 창을 다시 띄우지 않게 키체인을 건드리지 않는다)
    let before = kc.ops.lock().unwrap().len();
    assert_eq!(store.save("prod", &a, false).unwrap(), StoreKind::File);
    assert_eq!(kc.ops.lock().unwrap().len(), before);
    // 새 로그인은 파일 모드여도 키체인 먼저 — 되면 토큰 파일·표식을 지운다
    kc.deny_set.store(false, Ordering::SeqCst);
    let b = Secret::new("rt_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
    assert_eq!(store.save("prod", &b, true).unwrap(), StoreKind::MacosKeychain);
    assert!(!tok.exists() && !marks.exists() && !store.file_mode("prod"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refresh_contract_outside_4xx_keeps_login_and_backs_off() {
    for (st, code) in [(403u16, "HTTP"), (400, "HTTP"), (403, "RATE_LIMITED"), (401, "HTTP"), (400, "VALIDATION_ERROR"), (404, "NOT_FOUND")] {
        let r = rig();
        r.sign_in();
        let before = r.stored().unwrap();
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), st, code.into(), None));
        r.fake.advance(3500);
        r.login.tick();
        assert!(matches!(r.login.state(), LoginState::SignedIn { offline: true, refresh_stuck: false, .. }), "{st} {code}: {:?}", r.login.state());
        assert_eq!(r.stored().unwrap(), before, "{st} {code}: 저장된 로그인은 그대로");
        r.fake.advance(30);
        r.login.tick();
        assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, .. }), "{st} {code}: 백오프 뒤 다시 — 되면 그대로");
        assert_eq!(r.calls("POST /v1/auth/refresh"), 2);
    }
    // 앞단(게이트웨이·방화벽)의 HTML 403 — 오류 봉투가 없어 코드는 HTTP
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((s, _)) = l.accept() {
            // 요청을 끝까지 읽고 답한다(덜 읽고 닫으면 상대가 RST 를 받아 망 오류로 보인다)
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim_end().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            let _ = r.read_exact(&mut body);
            let html = "<html>Forbidden</html>";
            let mut s = s;
            let _ = write!(s, "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
            let _ = s.flush();
        }
    });
    let api = HttpAuth::with_base(&format!("http://127.0.0.1:{port}/v1"), "http://x");
    let e = api.refresh(&Secret::new("rt_aaaaaaaaaaaaaaaaaaaa".into())).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (403, "HTTP"));
    assert!(matches!(classify(&e), Fail::Odd) && !ended(&e), "계약 밖 — 로그인을 끝내지 않는다");
}

#[test]
fn refresh_contract_outside_4xx_streak_is_notice_only() {
    // N 번 이어지면 안내만 — 로그인·저장 값은 그대로, 되면 안내를 지운다
    let r = rig();
    r.sign_in();
    let before = r.stored().unwrap();
    r.fake.advance(3500);
    for k in 1..=ODD_NOTICE {
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 403, "HTTP".into(), None));
        r.login.tick();
        assert!(matches!(r.login.state(), LoginState::SignedIn { offline: true, refresh_stuck, .. } if refresh_stuck == (k >= ODD_NOTICE)), "{k}: {:?}", r.login.state());
        r.fake.advance(700);
    }
    assert_eq!(r.stored().unwrap(), before);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, refresh_stuck: false, .. }), "{:?}", r.login.state());
    // 24시간 넘게 이어져도 안내(횟수가 적어도)
    let r = rig();
    r.sign_in();
    r.fake.advance(3500);
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 400, "HTTP".into(), None));
    r.login.tick();
    r.fake.advance(ODD_NOTICE_SECS);
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 400, "HTTP".into(), None));
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { refresh_stuck: true, .. }), "{:?}", r.login.state());
    assert!(r.stored().is_some());
}

#[test]
fn logout_with_unconfirmed_server_reply_is_local() {
    // 로그아웃 호출에 앞단의 401·403(계약의 코드 아님) — 서버가 끝냈는지 모르므로 "서버에 알리지 못함"
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 403, "HTTP".into(), None));
    assert!(is_out(&r.login.logout(), Some("logged_out_local")));
    assert!(r.stored().is_none());
}

#[test]
fn logout_delete_failure_never_revives_and_retries() {
    let r = rig();
    r.sign_in();
    r.kc.fail_delete.store(true, Ordering::SeqCst);
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 503, "HTTP".into(), None));
    assert_eq!(r.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
    assert!(r.stored().is_some(), "지우지 못한 값이 남아 있다");
    assert!(r.fake.st.lock().unwrap().fams.values().all(|v| *v), "서버에도 알리지 못했다");
    // 다시 켜도 로그인이 되살아나지 않는다 — 서버 폐기·지우기를 다시 한다(아직 못 지우면 그대로 STORE_DELETE)
    let again = rig_with(fake_twin(&r.fake), r.kc.clone(), r.file.clone(), r.dir.clone());
    again.login.restore();
    assert_eq!(again.login.state(), LoginState::Error { code: "STORE_DELETE".into() });
    assert!(r.fake.st.lock().unwrap().fams.values().all(|v| !*v), "다음 실행이 서버 폐기를 다시 했다");
    assert!(again.login.access_token().is_none());
    // [다시 시도](= 로그아웃) — 지우기가 되면 로그아웃 상태, 표식도 지운다
    r.kc.fail_delete.store(false, Ordering::SeqCst);
    assert!(is_out(&again.login.logout(), Some("logged_out")), "{:?}", again.login.state());
    assert!(again.stored().is_none());
    assert!(!r.dir.join(super::store::marks_name("prod")).exists(), "표식도 지웠다");
    // 그 뒤 다시 켜면 그냥 로그아웃 상태(서버를 부르지 않는다)
    let n = r.fake.st.lock().unwrap().calls.len();
    let third = rig_with(fake_twin(&r.fake), r.kc.clone(), r.file.clone(), r.dir.clone());
    third.login.restore();
    assert!(is_out(&third.login.state(), None));
    assert_eq!(r.fake.st.lock().unwrap().calls.len(), n);
}

#[test]
fn logout_retry_button_in_same_run() {
    // 같은 실행에서 [다시 시도] — 메모리에 로그인이 없어도 저장된 값으로 서버 폐기·지우기를 다시 한다
    let r = rig();
    r.sign_in();
    r.kc.fail_delete.store(true, Ordering::SeqCst);
    r.fake.halt();
    assert_eq!(r.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
    r.kc.fail_delete.store(false, Ordering::SeqCst);
    assert!(is_out(&r.login.logout(), Some("logged_out_local")), "서버에 여전히 닿지 않음 — 지우기만");
    assert!(r.stored().is_none());
    // 새 로그인은 지난 표식과 무관하다
    let r = rig();
    r.sign_in();
    r.kc.fail_delete.store(true, Ordering::SeqCst);
    assert_eq!(r.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
    r.kc.fail_delete.store(false, Ordering::SeqCst);
    assert!(matches!(r.sign_in(), LoginState::SignedIn { .. }));
    assert!(!r.dir.join(super::store::marks_name("prod")).exists(), "새 값을 저장하며 지난 표식을 지웠다");
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, .. }));
}

#[test]
fn other_instance_failed_logout_mark_stops_this_instance() {
    let fake = Fake::start();
    let (kc, file, dir) = (Arc::new(Mem::default()), Arc::new(Mem::default()), tmpdir("omark"));
    let a = rig_with(fake, kc.clone(), file.clone(), dir.clone());
    a.sign_in();
    let b = rig_with(fake_twin(&a.fake), kc.clone(), file.clone(), dir.clone());
    b.login.restore();
    kc.fail_delete.store(true, Ordering::SeqCst);
    assert_eq!(b.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
    let n = a.calls("POST /v1/auth/refresh");
    a.fake.advance(3500);
    a.login.tick();
    assert!(is_out(&a.login.state(), Some("logged_out")), "{:?}", a.login.state());
    assert_eq!(a.calls("POST /v1/auth/refresh"), n, "로그아웃 중인 값으로 회전하지 않는다");
}

#[test]
fn two_instances_refresh_in_parallel_under_file_lock() {
    // 두 인스턴스가 **동시에** 갱신 — 잠금 파일 아래 다시 읽기가 줄을 세워 같은 refresh 를 두 번 내지 않는다
    let fake = Fake::start();
    let (kc, file, dir) = (Arc::new(Mem::default()), Arc::new(Mem::default()), tmpdir("par"));
    let a = rig_with(fake, kc.clone(), file.clone(), dir.clone());
    a.sign_in();
    let b = rig_with(fake_twin(&a.fake), kc.clone(), file.clone(), dir.clone());
    b.login.restore();
    const ROUNDS: usize = 8;
    for _ in 0..ROUNDS {
        a.fake.advance(40);
        let gate = Arc::new(std::sync::Barrier::new(2));
        let hs: Vec<_> = [a.login.clone(), b.login.clone()]
            .into_iter()
            .map(|l| {
                let g = gate.clone();
                std::thread::spawn(move || {
                    g.wait();
                    l.refresh_now()
                })
            })
            .collect();
        for h in hs {
            let s = h.join().unwrap();
            assert!(matches!(s, LoginState::SignedIn { offline: false, .. }), "{s:?}");
        }
    }
    let sent = refresh_sent(&a);
    assert_eq!(sent.len(), 1 + 2 * ROUNDS);
    let uniq: std::collections::HashSet<&String> = sent.iter().collect();
    assert_eq!(uniq.len(), sent.len(), "같은 refresh 를 두 번 낸 적이 없다");
    assert!(a.fake.st.lock().unwrap().fams.values().all(|v| *v), "재사용 감지로 끊긴 계열이 없다");
}

#[test]
fn login_account_vs_pc_link_account_is_notice_only() {
    // 계정 표지 = hex(SHA-256("conoti-ai-acct/1" ‖ 사용자 id))[0..16] — 서버 식과 같은 기준값
    assert_eq!(acct_of("u1"), "668d8229b3d12f83");
    assert_eq!(acct_of("someone-else"), "a4119fe3d7a61386");
    let r = rig();
    *r.link.lock().unwrap() = Some(acct_of("u1")); // 가짜 서버의 access sub = u1
    assert!(matches!(r.sign_in(), LoginState::SignedIn { link_mismatch: false, .. }));
    *r.link.lock().unwrap() = Some(acct_of("someone-else"));
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { link_mismatch: true, .. }), "다른 계정 — 안내");
    // 막지 않는다: 갱신·로그아웃은 그대로
    r.fake.advance(3500);
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, link_mismatch: true, .. }));
    *r.link.lock().unwrap() = None; // PC 연결을 끊음
    r.login.tick();
    assert!(matches!(r.login.state(), LoginState::SignedIn { link_mismatch: false, .. }));
    assert!(is_out(&r.login.logout(), Some("logged_out")));
}

#[test]
fn loopback_flood_does_not_evict_the_browser() {
    // 이 PC 의 다른 프로그램이 루프백에 연결을 쏟아부어도 브라우저의 돌아오기를 받는다(연결 상한은 오래된 것부터 닫는다)
    let rx = Receiver::bind().unwrap();
    let port = rx.port;
    let state = "s".repeat(22);
    let stop = Arc::new(AtomicBool::new(false));
    let st2 = stop.clone();
    let flood = std::thread::spawn(move || {
        let mut held = VecDeque::new();
        let mut n = 0usize;
        while !st2.load(Ordering::SeqCst) && n < 4000 {
            if let Ok(c) = TcpStream::connect(("127.0.0.1", port)) {
                held.push_back(c);
                if held.len() > 200 {
                    held.pop_front();
                }
                n += 1;
            }
        }
        n
    });
    std::thread::sleep(Duration::from_millis(50));
    let code = b64url(&crate::relay::random::<32>());
    let st3 = state.clone();
    let browser = std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = write!(s, "GET /cb?code={code}&st={st3} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out.lines().next().unwrap_or("").to_string()
    });
    let cancel = AtomicBool::new(false);
    let got = rx.wait(&Expect { state: &state, origins: &[] }, Instant::now() + Duration::from_secs(3), &cancel);
    stop.store(true, Ordering::SeqCst);
    let n = flood.join().unwrap();
    assert!(n > 0);
    assert_eq!(browser.join().unwrap(), "HTTP/1.1 200 OK");
    assert!(got.is_ok());
}

// ── 실서버 시험 결과(10-06) 반영 — 가짜 서버도 실서버처럼(회전 즉시 이전 access 401 · 유예 후속은 먼저 준 것도 산다) ─────────

/// 같은 데이터 폴더·저장소의 두 인스턴스 — a 로그인, b 는 켜면서 회전(그 순간 a 의 메모리 access 는 서버에서 죽는다)
pub(crate) fn two_after_rotation(tag: &str) -> (Rig, Rig) {
    let fake = Fake::start();
    let (kc, file, dir) = (Arc::new(Mem::default()), Arc::new(Mem::default()), tmpdir(tag));
    let a = rig_with(fake, kc.clone(), file.clone(), dir.clone());
    a.sign_in();
    let b = rig_with(fake_twin(&a.fake), kc, file, dir);
    b.login.restore();
    assert!(matches!(b.login.state(), LoginState::SignedIn { .. }));
    (a, b)
}

fn mem_refresh(r: &Rig) -> Option<String> {
    r.login.lock().session.as_ref().map(|s| s.refresh.expose().to_string())
}

fn profile_of(r: &Rig) -> impl Fn(&Secret) -> Result<super::http::Profile, ApiErr> {
    let api = r.fake.api();
    move |t: &Secret| api.profile(t)
}

#[test]
fn old_access_dies_on_rotation_like_the_real_server() {
    // 가짜 서버의 전제 — 실서버 시험 결과(a): 회전 즉시 이전 access 401 · 폐기된 계열의 access 도 401 UNAUTHENTICATED
    let r = rig();
    r.sign_in();
    let old = r.login.access_token().unwrap();
    assert!(r.fake.api().profile(&old).is_ok());
    r.fake.advance(31);
    r.login.refresh_now();
    let e = r.fake.api().profile(&old).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (401, "UNAUTHENTICATED"), "만료 전이어도 회전한 순간 401");
    let new = r.login.access_token().unwrap();
    assert!(r.fake.api().profile(&new).is_ok());
    for v in r.fake.st.lock().unwrap().fams.values_mut() {
        *v = false;
    }
    let e = r.fake.api().profile(&new).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (401, "UNAUTHENTICATED"), "폐기된 계열의 access 도 SESSION_REVOKED 가 아니다");
    assert!(stale_access(&e) && !ended(&e), "access 의 401 은 갱신해 볼 근거이지 끝난 로그인의 근거가 아니다");
}

#[test]
fn logout_after_other_instance_rotated_revokes_server_family() {
    // 실서버 재현(live_dev_logout_after_other_instance_rotated): 다른 인스턴스가 회전한 뒤 로그아웃 — 메모리의 access 는 401 이다. 예전에는 그것을
    // "서버에서 이미 끝난 로그인"으로 보고 로컬만 지워 서버의 그 계열이 살아 남았다
    let (a, b) = two_after_rotation("stale");
    let b_rt = mem_refresh(&b).unwrap();
    let a_rt = mem_refresh(&a).unwrap();
    let s = a.login.logout();
    assert!(is_out(&s, Some("logged_out")), "{s:?}");
    assert_eq!(a.calls("POST /v1/auth/logout"), 2, "401 → 갱신 → 다시 로그아웃");
    let sent = refresh_sent(&a);
    assert_eq!(sent.len(), 2, "b 되살리기 · a 의 한 번 갱신");
    assert_eq!(sent[1], b_rt, "login.lock 아래 저장소의 최신 값(b 가 회전한 값)으로 — 메모리의 옛 값이 아니다");
    assert_ne!(sent[1], a_rt);
    assert!(a.fake.st.lock().unwrap().fams.values().all(|v| !*v), "서버의 그 계열이 끝났다");
    assert!(a.stored().is_none(), "로컬도 지웠다");
    // b 는 다음 갱신 때 저장소가 빈 것을 보고 로그아웃(서버를 부르지 않는다)
    b.fake.advance(31);
    b.login.refresh_now();
    assert!(is_out(&b.login.state(), Some("logged_out")), "{:?}", b.login.state());
    assert_eq!(refresh_sent(&a).len(), 2);
}

#[test]
fn logout_401_then_refresh_decides_ended_or_unknown() {
    // 계열이 이미 폐기됨 — 로그아웃 401(access 오류는 일반 401) → 갱신 401 SESSION_REVOKED → 서버에서 이미 끝난 로그인
    let r = rig();
    r.sign_in();
    for v in r.fake.st.lock().unwrap().fams.values_mut() {
        *v = false;
    }
    assert!(is_out(&r.login.logout(), Some("logged_out")));
    assert_eq!((r.calls("POST /v1/auth/logout"), r.calls("POST /v1/auth/refresh")), (1, 1));
    assert!(r.stored().is_none());
    // 재사용 감지(403) — 서버가 그 계열을 폐기한 뒤 답한다
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 401, "UNAUTHENTICATED".into(), None));
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 403, "REFRESH_TOKEN_REUSED".into(), None));
    assert!(is_out(&r.login.logout(), Some("logged_out")));
    // 갱신이 401 UNAUTHENTICATED(모르는 토큰·만료) · 5xx · 망 오류 — 그 계열이 끝났는지 모른다(알리지 못함), 로컬은 지운다
    for (st, code) in [(401u16, "UNAUTHENTICATED"), (503, "HTTP")] {
        let r = rig();
        r.sign_in();
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 401, "UNAUTHENTICATED".into(), None));
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), st, code.into(), None));
        assert!(is_out(&r.login.logout(), Some("logged_out_local")), "{st} {code}");
        assert!(r.stored().is_none(), "{st} {code}");
        assert_eq!(r.calls("POST /v1/auth/logout"), 1, "{st} {code}: 갱신이 안 됐으면 다시 부르지 않는다");
    }
    // 갱신해 다시 한 로그아웃도 401 — 한 번만 다시 한다(알리지 못함)
    let r = rig();
    r.sign_in();
    for _ in 0..2 {
        r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 401, "UNAUTHENTICATED".into(), None));
    }
    assert!(is_out(&r.login.logout(), Some("logged_out_local")));
    assert_eq!((r.calls("POST /v1/auth/logout"), r.calls("POST /v1/auth/refresh")), (2, 1));
    assert!(r.stored().is_none());
    // 앞단의 401(계약 코드 아님)은 갱신해 볼 근거가 아니다 — 알리지 못함
    let r = rig();
    r.sign_in();
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/logout".into(), 401, "HTTP".into(), None));
    assert!(is_out(&r.login.logout(), Some("logged_out_local")));
    assert_eq!(r.calls("POST /v1/auth/refresh"), 0);
}

#[test]
fn logout_retry_after_rotation_never_resurrects_and_marks_new_value() {
    // 로그아웃의 갱신 뒤 저장소 지우기가 실패 — 갱신해 받은 새 값도 표식에 있어 다음 실행이 되살리지 않는다
    let (a, _b) = two_after_rotation("stalemark");
    a.kc.fail_delete.store(true, Ordering::SeqCst);
    assert_eq!(a.login.logout(), LoginState::Error { code: "STORE_DELETE".into() });
    let again = rig_with(fake_twin(&a.fake), a.kc.clone(), a.file.clone(), a.dir.clone());
    again.login.restore();
    assert_eq!(again.login.state(), LoginState::Error { code: "STORE_DELETE".into() }, "되살리지 않는다");
    assert!(again.login.access_token().is_none());
}

#[test]
fn with_access_retries_once_after_rotation_elsewhere() {
    let (a, b) = two_after_rotation("wa");
    let b_rt = mem_refresh(&b).unwrap();
    let p = a.login.with_access(profile_of(&a)).expect("401 → 갱신 → 다시");
    assert_eq!(p.email.as_deref(), Some("ja***@example.com"));
    assert_eq!(a.calls("GET /v1/me/profile"), 3, "b 되살리기 · a 의 401 · a 의 다시");
    let sent = refresh_sent(&a);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], b_rt, "저장소의 최신 값으로 — 재사용이 아니다");
    // 이번엔 b 의 access 가 죽었다 — b 도 한 번 갱신해 다시(유예 창 안이어도 a 가 회전한 저장소 값으로)
    assert!(b.login.with_access(profile_of(&b)).is_ok());
    assert_eq!(refresh_sent(&a).len(), 3);
    assert!(a.fake.st.lock().unwrap().fams.values().all(|v| *v), "재사용 감지로 끊긴 계열이 없다");
    assert!(matches!(a.login.state(), LoginState::SignedIn { offline: false, .. }));
    // 요청이 이 프로세스의 지킴이 회전과 겹침 — 그 요청의 access 는 회전 순간 죽는다. 401 뒤에는 이미 받은 새 값으로(다시 회전하지 않는다)
    a.fake.advance(31);
    let n = refresh_sent(&a).len();
    let tries = AtomicUsize::new(0);
    let r = a.login.with_access(|t: &Secret| {
        if tries.fetch_add(1, Ordering::SeqCst) == 0 {
            a.login.refresh_now();
        }
        a.fake.api().profile(t)
    });
    assert!(r.is_ok());
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert_eq!(refresh_sent(&a).len(), n + 1, "지킴이 회전 한 번뿐 — 단일 비행");
}

#[test]
fn with_access_is_single_flight_across_threads() {
    let (a, _b) = two_after_rotation("waflight");
    let login = a.login.clone();
    let api = a.fake.api();
    let hs: Vec<_> = (0..8)
        .map(|_| {
            let (l, api) = (login.clone(), api.clone());
            std::thread::spawn(move || l.with_access(|t: &Secret| api.profile(t)).is_ok())
        })
        .collect();
    for h in hs {
        assert!(h.join().unwrap());
    }
    assert_eq!(refresh_sent(&a).len(), 2, "여럿이 동시에 401 을 받아도 갱신은 한 번(b 되살리기 + 1)");
    assert!(a.fake.st.lock().unwrap().fams.values().all(|v| *v));
}

#[test]
fn with_access_gives_up_after_second_401_and_maps_refresh_outcomes() {
    // 갱신한 새 access 로도 401 — 그 요청의 오류, 로그인은 유지
    let r = rig();
    r.sign_in();
    for _ in 0..2 {
        r.fake.st.lock().unwrap().force.push_back(("/v1/me/profile".into(), 401, "UNAUTHENTICATED".into(), None));
    }
    assert_eq!(r.login.with_access(profile_of(&r)).unwrap_err(), AccessErr::Unauthorized);
    assert_eq!((r.calls("GET /v1/me/profile"), r.calls("POST /v1/auth/refresh")), (2, 1), "한 번 갱신·한 번 다시");
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, .. }));
    // 401 이 아닌 오류·계약 밖 401 은 갱신하지 않고 그대로
    for (st, code) in [(503u16, "HTTP"), (401, "HTTP"), (403, "FORBIDDEN")] {
        r.fake.st.lock().unwrap().force.push_back(("/v1/me/profile".into(), st, code.into(), None));
        let e = r.login.with_access(profile_of(&r)).unwrap_err();
        assert!(matches!(&e, AccessErr::Api(x) if x.status == st && x.code == code), "{e:?}");
    }
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1);
    // 폐기된 계열 — access 401(UNAUTHENTICATED) → 갱신 401 SESSION_REVOKED → 로그아웃 상태(revoked)
    for v in r.fake.st.lock().unwrap().fams.values_mut() {
        *v = false;
    }
    assert_eq!(r.login.with_access(profile_of(&r)).unwrap_err(), AccessErr::SignedOut);
    assert!(is_out(&r.login.state(), Some("revoked")));
    assert!(r.stored().is_none());
    // 로그인하지 않았으면 서버를 부르지 않는다
    let n = r.fake.st.lock().unwrap().calls.len();
    assert_eq!(r.login.with_access(profile_of(&r)).unwrap_err(), AccessErr::SignedOut);
    assert_eq!(r.fake.st.lock().unwrap().calls.len(), n);
    // 갱신이 망 오류 — 로그인 유지(오프라인), 다시 하지 않는다
    let r = rig();
    r.sign_in();
    r.fake.advance(31);
    r.fake.st.lock().unwrap().force.push_back(("/v1/me/profile".into(), 401, "UNAUTHENTICATED".into(), None));
    r.fake.st.lock().unwrap().force.push_back(("/v1/auth/refresh".into(), 503, "HTTP".into(), None));
    assert_eq!(r.login.with_access(profile_of(&r)).unwrap_err(), AccessErr::Offline);
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: true, .. }));
    assert!(r.stored().is_some());
    assert_eq!(r.login.with_access(profile_of(&r)).unwrap_err(), AccessErr::Offline, "백오프 동안은 갱신하지 않는다");
    assert_eq!(r.calls("POST /v1/auth/refresh"), 1);
}

#[test]
fn grace_reuse_keeps_both_successors_alive_like_the_real_server() {
    // 실서버 시험 결과(b): 유예 창 안 재사용은 같은 계열의 후속을 하나 더 주고 먼저 준 후속도 산다(상한 3 — 넘으면 계열 폐기 403)
    let r = rig();
    r.sign_in();
    let rt0 = r.stored().unwrap();
    r.fake.advance(31);
    r.login.refresh_now(); // rt0 → 첫 후속(이 인스턴스가 쥠)
    let api = r.fake.api();
    let again = api.refresh(&Secret::new(rt0.clone())).expect("유예 창 안 — 둘째 후속");
    assert!(matches!(r.login.state(), LoginState::SignedIn { .. }));
    r.fake.advance(31);
    r.login.refresh_now();
    assert!(matches!(r.login.state(), LoginState::SignedIn { offline: false, .. }), "먼저 받은 후속도 살아 있다: {:?}", r.login.state());
    assert!(api.refresh(&again.refresh).is_ok(), "둘째 후속도 산다");
    // 상한 — 한 토큰에서 후속 셋까지, 넷째는 재사용으로 계열 폐기
    let r = rig();
    r.sign_in();
    let rt0 = Secret::new(r.stored().unwrap());
    let api = r.fake.api();
    assert!(api.refresh(&rt0).is_ok());
    assert!(api.refresh(&rt0).is_ok());
    assert!(api.refresh(&rt0).is_ok());
    let e = api.refresh(&rt0).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (403, "REFRESH_TOKEN_REUSED"));
}

#[test]
fn display_name_survives_restart_via_cache_and_server_nickname_wins() {
    // 실서버 시험 결과(d): /me/profile 에 display_name 이 없고 새 계정은 닉네임도 비어 있다 — 다시 켠 뒤 이름이 사라지지 않게
    let r = rig();
    r.fake.st.lock().unwrap().nickname = None;
    assert!(matches!(r.sign_in(), LoginState::SignedIn { ref account, .. } if account.name.as_deref() == Some("Jamie Kim")));
    let cache = r.dir.join(super::store::profile_name("prod"));
    assert_eq!(super::store::profile_name("prod"), "login-prod.profile.json");
    let body = std::fs::read_to_string(&cache).unwrap();
    assert!(body.contains("Jamie Kim") && !body.contains("rt_") && !body.contains("@"), "이름과 계정 표지만 — 토큰·이메일 없음");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let restart = || {
        let x = rig_with(fake_twin(&r.fake), r.kc.clone(), r.file.clone(), r.dir.clone());
        x.login.restore();
        x.login.state()
    };
    match restart() {
        LoginState::SignedIn { account, .. } => {
            assert_eq!(account.name.as_deref(), Some("Jamie Kim"), "로그인 때 남긴 이름");
            assert_eq!(account.email.as_deref(), Some("ja***@example.com"));
        }
        s => panic!("{s:?}"),
    }
    // 서버가 닉네임을 주면 그 값이 우선
    r.fake.st.lock().unwrap().nickname = Some("제이미".into());
    assert!(matches!(restart(), LoginState::SignedIn { ref account, .. } if account.name.as_deref() == Some("제이미")));
    // 다른 계정의 로그인으로 바뀌었으면(계정 표지가 다르다) 남긴 이름을 쓰지 않는다 — 이름 없이 가린 이메일만
    r.fake.st.lock().unwrap().nickname = None;
    r.fake.st.lock().unwrap().sub = "u2".into();
    match restart() {
        LoginState::SignedIn { account, .. } => {
            assert_eq!(account.name, None);
            assert_eq!(account.email.as_deref(), Some("ja***@example.com"), "이름 자리는 가린 이메일");
        }
        s => panic!("{s:?}"),
    }
    // 서버에 닿지 못해 표시 정보를 못 받아도 같은 계정이면 남긴 이름
    r.fake.st.lock().unwrap().sub = "u1".into();
    r.fake.st.lock().unwrap().force.push_back(("/v1/me/profile".into(), 503, "HTTP".into(), None));
    assert!(matches!(restart(), LoginState::SignedIn { ref account, .. } if account.name.as_deref() == Some("Jamie Kim") && account.email.is_none()));
    // 로그아웃하면 지운다
    let x = rig_with(fake_twin(&r.fake), r.kc.clone(), r.file.clone(), r.dir.clone());
    x.login.restore();
    assert!(is_out(&x.login.logout(), Some("logged_out")));
    assert!(!cache.exists(), "로그아웃 — 표시 이름도 지운다");
}

#[test]
fn display_name_cache_is_cleared_on_ended_login_or_nameless_sign_in() {
    // 서버가 끝낸 로그인(revoked) — 지운다
    let r = rig();
    r.sign_in();
    let cache = r.dir.join(super::store::profile_name("prod"));
    assert!(cache.exists());
    for v in r.fake.st.lock().unwrap().fams.values_mut() {
        *v = false;
    }
    r.fake.advance(3500);
    r.login.tick();
    assert!(is_out(&r.login.state(), Some("revoked")));
    assert!(!cache.exists());
    // 이름 없는 새 로그인 — 지난 이름을 남기지 않는다
    let r = rig();
    r.sign_in();
    assert!(cache_of(&r).exists());
    r.login.logout();
    r.fake.st.lock().unwrap().name = String::new();
    assert!(matches!(r.sign_in(), LoginState::SignedIn { ref account, .. } if account.name.is_none()));
    assert!(!cache_of(&r).exists());
    // 로그인을 저장하지 못했으면(다시 켜면 로그아웃 상태) 남기지 않는다
    let r = rig();
    r.kc.fail_set.store(true, Ordering::SeqCst);
    r.file.fail_set.store(true, Ordering::SeqCst);
    assert!(matches!(r.sign_in(), LoginState::SignedIn { store_location: StoreKind::Memory, .. }));
    assert!(!cache_of(&r).exists());
    // 믿을 수 없는 파일(권한)·다른 형식은 없는 것으로
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let r = rig();
        r.fake.st.lock().unwrap().nickname = None;
        r.sign_in();
        let p = cache_of(&r);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(r.login.deps.store.cached_name("prod", &acct_of("u1")), None);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(r.login.deps.store.cached_name("prod", &acct_of("u1")).as_deref(), Some("Jamie Kim"));
        assert_eq!(r.login.deps.store.cached_name("prod", &acct_of("u2")), None, "다른 계정");
        assert_eq!(r.login.deps.store.cached_name("dev", &acct_of("u1")), None, "서버마다 따로");
    }
}

fn cache_of(r: &Rig) -> std::path::PathBuf {
    r.dir.join(super::store::profile_name("prod"))
}

/// 오프라인 스위치: 로그인 HTTP 는 망 오류와 같은 `NET` 으로 끝나고 서버에 붙지 않는다(로컬 가짜 서버 접속 0). 브라우저 로그인은
/// 서버 확인(`probe`)이 먼저라 브라우저도 열리지 않는다. 스위치가 꺼져 있으면 지금처럼 서버를 부른다
#[test]
fn offline_switch_sends_no_login_request() {
    let server = crate::net_gate::Counter::start();
    let api = HttpAuth::with_base(&format!("{}/v1", server.base()), &server.base());
    {
        let _off = crate::net_gate::force(true);
        let e = api.probe().unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (ApiErr::local("NET").status, "NET"));
    }
    assert_eq!(server.finish(), 0, "오프라인 — 로그인 서버 접속 0");
    let server = crate::net_gate::Counter::start();
    let api = HttpAuth::with_base(&format!("{}/v1", server.base()), &server.base());
    let _on = crate::net_gate::force(false);
    assert_eq!(api.probe().unwrap_err().status, 404, "스위치가 꺼져 있으면 지금처럼 부른다");
    assert_eq!(server.finish(), 1);
}

// 실서버(개발 서버) 왕복 — 개발 서버 기능 빌드의 시험에만 들고, `--ignored` + `AI_INBOX_LIVE_LOGIN=dev` 일 때만 돈다(`live_tests.rs` 머리말)
#[cfg(feature = "dev-server")]
#[path = "live_tests.rs"]
mod live;
