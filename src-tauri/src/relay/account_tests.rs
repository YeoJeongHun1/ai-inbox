//! 계정 연결 시험 — 가짜 코노티 서버(같은 프로세스 안 HTTP/1.1, 127.0.0.1)로 끝에서 끝까지.
//!
//! - 등록(브라우저 루프백 + PKCE + PoP) → account.json(600·원자적) → 환경 토큰 회전(저장 전 종료·복제본 재사용 감지) →
//!   host `env_auth` → `ready`(시계 오프셋·요금제 알림) → 계정 기기 접속(실제 Ed25519 허가증) → 끊기
//! - 악의적 서버: 위조·변조·재전송·다른 환경·만료 허가증, 권한 올리기 시도(상한·note·상태 조회는 낮추기만), 큰 응답
//! - 가짜 서버가 가정한 서버 동작은 docs/REMOTE.md §6 의 목록과 같다(서버 구현이 맞춰야 할 것)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use super::net_tests::{add_dev, Dev, Pc, Phone};
use super::*;
use crate::relay::account::{self, Account, AccountFile, HttpApi, Loaded, RemoteApi};
use crate::relay::permit::{self, b64url, epk_of, KeyRing, TestSigner};
use crate::relay::transport;

const ACCT: &str = crate::relay::grants::tests::ACCT;

// ── 가짜 코노티 서버 ─────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub(super) struct Cred {
    value: String,
    env: String,
    family: u32,
    replaced_by: Option<String>,
    grace_until: i64,
    used: bool,
    revoked: bool,
}

#[derive(Default)]
pub(super) struct FakeSt {
    pub acct: String,
    /// 일회 코드 → PKCE challenge(브라우저 길) · None(폰 길)
    codes: HashMap<String, Option<String>>,
    chal: HashMap<String, ([u8; 32], [u8; 32])>,
    /// env → (env_pub b64url, 상태)
    pub envs: HashMap<String, (String, String)>,
    creds: Vec<Cred>,
    families: u32,
    tokens: HashMap<String, String>,
    /// cid → active · revoked
    pub clients: HashMap<String, String>,
    /// 경로 이름 → 강제 오류(상태, error 객체, Retry-After)
    pub force: HashMap<&'static str, (u16, Value, Option<u64>)>,
    /// 경로 이름 → 한 번씩 쓰고 버리는 강제 응답(앞에서부터 — `force` 보다 먼저)
    pub force_seq: HashMap<&'static str, std::collections::VecDeque<(u16, Value, Option<u64>)>>,
    /// 받은 권한 미러 본문(`POST /remote/envs/{id}/grants`) — 받은 순서대로
    pub grants: Vec<Value>,
    pub log: Vec<String>,
    /// 서버 시계 − 이 PC 시계(초)
    pub clock: i64,
    /// enroll 응답의 acct 를 바꿔 보낸다(서버 실수 시험)
    pub enroll_acct: Option<String>,
}

pub(super) fn ulid() -> String {
    const A: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    "01J9".chars().chain(random::<22>().iter().map(|b| A[(*b % 32) as usize] as char)).collect()
}

fn now_s() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(super) fn ok(v: Value) -> (u16, Value, Option<u64>) {
    (200, json!({"data": v, "meta": {"request_id": "t"}}), None)
}

pub(super) fn err(status: u16, code: &str, details: Value) -> (u16, Value, Option<u64>) {
    (status, json!({"error": {"code": code, "message": code, "details": details, "request_id": "t"}}), None)
}

impl FakeSt {
    /// 서버가 지금 받아 주는(아직 바뀌지 않았고 폐기되지 않은) 자격증명 값
    pub(super) fn live_creds(&self) -> Vec<String> {
        self.creds.iter().filter(|c| c.replaced_by.is_none() && !c.revoked).map(|c| c.value.clone()).collect()
    }

    /// 서버가 내준 환경 토큰을 모두 무효로(로그아웃-전체·키 회전 흉내 — 다음 요청은 401)
    pub(super) fn expire_tokens(&mut self) {
        self.tokens.clear();
    }

    /// 그 경로로 들어온 요청 수
    pub(super) fn count(&self, needle: &str) -> usize {
        self.log.iter().filter(|l| l.contains(needle)).count()
    }

    fn new_cred(&mut self, env: &str, family: u32) -> String {
        let v = format!("ec1.{}", b64url(&random::<32>()));
        self.creds.push(Cred { value: v.clone(), env: env.into(), family, replaced_by: None, grace_until: 0, used: false, revoked: false });
        v
    }

    fn token(&mut self, env: &str) -> String {
        let t = format!("eyJ.{}.t", b64url(&random::<12>()));
        self.tokens.insert(t.clone(), env.into());
        t
    }

    fn route(&mut self, method: &str, path: &str, bearer: Option<&str>, body: &Value) -> (u16, Value, Option<u64>) {
        self.log.push(format!("{method} {path}"));
        let name: &'static str = match (method, path) {
            ("POST", "/v1/remote/envs/challenge") => "challenge",
            ("POST", "/v1/remote/envs/enroll") => "enroll",
            ("POST", "/v1/remote/env-token") => "env-token",
            ("GET", "/v1/big") => "big",
            ("POST", p) if p.ends_with("/keep") => "keep",
            ("POST", p) if p.ends_with("/unlink") => "unlink",
            ("POST", p) if p.ends_with("/grants") => "grants",
            ("GET", p) if p.contains("/clients/") => "lookup",
            _ => return err(404, "NOT_FOUND", Value::Null),
        };
        if let Some(f) = self.force_seq.get_mut(name).and_then(|q| q.pop_front()) {
            return f;
        }
        if let Some(f) = self.force.get(name) {
            return (f.0, f.1.clone(), f.2);
        }
        let now = now_s() + self.clock;
        match name {
            "big" => ok(json!({"x": "가".repeat(400_000)})),
            "challenge" => {
                let code = body["code"].as_str().unwrap_or("");
                if !self.codes.contains_key(code) {
                    return err(401, "CODE_INVALID", Value::Null);
                }
                let sk = random::<32>();
                let ch = random::<32>();
                let id = format!("ch-{}", b64url(&random::<8>()));
                self.chal.insert(id.clone(), (sk, ch));
                ok(json!({"challenge_id": id, "challenge": b64url(&ch), "srv_eph_pub": b64url(&crypto::public_of(&sk).unwrap()), "acct": self.acct}))
            }
            "enroll" => {
                self.log.push(format!("enroll verifier={}", body.get("verifier").is_some()));
                let code = body["code"].as_str().unwrap_or("").to_string();
                let Some(cc) = self.codes.get(&code).cloned() else { return err(401, "CODE_INVALID", Value::Null) };
                // PKCE(브라우저 길) — 코드를 받은 쪽만 verifier 를 안다
                if let Some(cc) = cc {
                    if body["verifier"].as_str().map(account::pkce_challenge) != Some(cc) {
                        return err(401, "CODE_INVALID", Value::Null);
                    }
                }
                let Some((sk, ch)) = body["challenge_id"].as_str().and_then(|i| self.chal.remove(i)) else { return err(401, "CODE_INVALID", Value::Null) };
                let env_pub: [u8; 32] = match body["env_pub"].as_str().and_then(permit::b64url_strict).and_then(|v| v.try_into().ok()) {
                    Some(p) => p,
                    None => return err(400, "VALIDATION_ERROR", Value::Null),
                };
                // 소유 증명: 서버 임시키 쪽에서 같은 값을 계산(상수 시간 비교는 서버 몫 — 여기선 값 대조만)
                let want = account::x25519(&sk, &env_pub).map(|k| {
                    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &k);
                    let mut m = b"conoti-env-pop/1".to_vec();
                    m.extend_from_slice(&ch);
                    m.extend_from_slice(&env_pub);
                    m.extend_from_slice(self.acct.as_bytes());
                    b64url(ring::hmac::sign(&key, &m).as_ref())
                });
                if body["pop"].as_str() != want.as_deref() {
                    return err(403, "POP_INVALID", Value::Null);
                }
                self.codes.remove(&code);
                let env = ulid();
                self.envs.insert(env.clone(), (b64url(&env_pub), "active".into()));
                self.families += 1;
                let fam = self.families;
                let cred = self.new_cred(&env, fam);
                ok(json!({"env_id": env, "acct": self.enroll_acct.clone().unwrap_or_else(|| self.acct.clone()), "cred": cred, "cred_expires_at": "2027-04-01T00:00:00Z"}))
            }
            "env-token" => {
                let cred = body["cred"].as_str().unwrap_or("");
                let Some(i) = self.creds.iter().position(|c| c.value == cred) else { return err(401, "CRED_INVALID", Value::Null) };
                if self.creds[i].revoked {
                    return err(401, "CRED_INVALID", Value::Null);
                }
                let env = self.creds[i].env.clone();
                if self.envs.get(&env).is_some_and(|e| e.1 == "removed") {
                    return err(410, "ENV_REMOVED", Value::Null);
                }
                match self.creds[i].replaced_by.clone() {
                    None => {
                        self.creds[i].used = true;
                        let fam = self.creds[i].family;
                        let n = self.new_cred(&env, fam);
                        self.creds[i].replaced_by = Some(n.clone());
                        self.creds[i].grace_until = now + 600;
                        let t = self.token(&env);
                        ok(json!({"token": t, "cred": n, "cred_expires_at": "2027-04-01T00:00:00Z"}))
                    }
                    Some(n) => {
                        let ni = self.creds.iter().position(|c| c.value == n).unwrap();
                        if now <= self.creds[i].grace_until && !self.creds[ni].used {
                            // 응답 유실·저장 전 종료 — 같은 새 값을 다시(멱등)
                            let t = self.token(&env);
                            ok(json!({"token": t, "cred": n, "cred_expires_at": "2027-04-01T00:00:00Z"}))
                        } else {
                            let fam = self.creds[i].family;
                            for c in self.creds.iter_mut().filter(|c| c.family == fam) {
                                c.revoked = true;
                            }
                            err(401, "CRED_REUSED", Value::Null)
                        }
                    }
                }
            }
            _ => {
                // 환경 토큰이 필요한 것 — 경로의 env 와 토큰의 env 가 같아야
                let env = path.split('/').nth(4).unwrap_or("").to_string();
                if bearer.and_then(|t| self.tokens.get(t)) != Some(&env) {
                    return err(401, "UNAUTHORIZED", Value::Null);
                }
                match name {
                    "keep" => ok(json!({"kept": true})),
                    "unlink" => {
                        if let Some(e) = self.envs.get_mut(&env) {
                            e.1 = "removed".into();
                        }
                        ok(json!({}))
                    }
                    // 권한 미러(계약 §3-1) — 본문을 남기고 `{n, ignored}`(+ 모르는 필드 — PC 는 무시해야 한다)
                    "grants" => {
                        let n = body["items"].as_array().map_or(0, |a| a.len());
                        self.grants.push(body.clone());
                        ok(json!({"n": n, "ignored": 0, "later_field": {"x": 1}}))
                    }
                    _ => {
                        let cid = path.rsplit('/').next().unwrap_or("");
                        match self.clients.get(cid) {
                            Some(s) => ok(json!({"status": s, "cap": "manage"})),
                            None => err(404, "NOT_FOUND", Value::Null),
                        }
                    }
                }
            }
        }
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
    let (mut len, mut bearer) = (0usize, None);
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
            match k.to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "authorization" => bearer = v.trim().strip_prefix("Bearer ").map(str::to_string),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; len.min(1 << 20)];
    let _ = r.read_exact(&mut body);
    let mut it = line.split_whitespace();
    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (status, v, retry) = st.lock().unwrap().route(method, path, bearer.as_deref(), &req);
    let text = v.to_string();
    let extra = retry.map(|s| format!("Retry-After: {s}\r\n")).unwrap_or_default();
    let _ = write!(w, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{text}", text.len());
    let _ = w.flush();
}

pub(super) struct Fake {
    pub base: String,
    pub web: String,
    pub st: Arc<Mutex<FakeSt>>,
    pub signer: Arc<TestSigner>,
    stop: Arc<AtomicBool>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Fake {
    pub fn start() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        l.set_nonblocking(true).unwrap();
        let st = Arc::new(Mutex::new(FakeSt { acct: ACCT.into(), ..Default::default() }));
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
        Fake { base: format!("http://127.0.0.1:{port}/v1"), web: format!("http://127.0.0.1:{port}"), st, signer: Arc::new(TestSigner::labeled("tk1", "account-tests fake server")), stop }
    }

    /// 서버를 내린다(이후 요청은 연결 거절 — 망 오류 `NET`)
    pub fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
    }

    pub fn account(&self, dir: &std::path::Path) -> Arc<Account> {
        let (b, w) = (self.base.clone(), self.web.clone());
        let a = Account::new(dir.to_path_buf(), Box::new(move |_: &str| Arc::new(HttpApi::with_base(&b, &w)) as Arc<dyn RemoteApi>));
        *a.test_keys.lock().unwrap() = Some(KeyRing::new(vec![(self.signer.kid.clone(), self.signer.public())]));
        // 가짜 서버는 계정 연결 API 를 갖췄다(운영 서버가 갖추는 날의 흐름을 기본 구성에서도 본다). 실제 판정은 `account_connect_gate_*` 시험이
        *a.test_connect.lock().unwrap() = Some(true);
        a
    }

    /// 브라우저 역할: 계정 연결 화면 주소를 읽어 서버가 코드를 만들고(PKCE challenge 에 묶음) 루프백으로 돌려보낸다
    pub fn browse(&self, url: &str) -> Result<(), String> {
        let q: HashMap<String, String> = url.split_once('?').unwrap().1.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert!(url.starts_with(&format!("{}/app/desktop-link?", self.web)), "{url}");
        assert_eq!(q["pf"], account::platform());
        let code = format!("dc-{}", b64url(&random::<12>()));
        self.st.lock().unwrap().codes.insert(code.clone(), Some(q["cc"].clone()));
        let cb = format!("http://127.0.0.1:{}/cb?code={code}&st={}", q["rp"], q["st"]);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = ureq::get(&cb).call();
        });
        Ok(())
    }

    /// 폰 길(env-codes) — PKCE 없음. 코드는 `[A-Za-z0-9-]` 64자 이하(폰이 rpc `env_enroll` 로 넘길 수 있는 꼴 — REMOTE.md §8)
    pub fn env_code(&self) -> String {
        let code = format!("ec-{}", hex(&random::<12>()));
        self.st.lock().unwrap().codes.insert(code.clone(), None);
        code
    }

    /// 서버가 서명한 허가증(서버 시계로 iat)
    #[allow(clippy::too_many_arguments)]
    pub fn permit(&self, signer: &TestSigner, env: &str, env_pub: &[u8; 32], cid: &str, cpk: &[u8; 32], pur: &str, cap: &str, p2p: u8, age: i64) -> String {
        let iat = now_s() + self.st.lock().unwrap().clock - age;
        let p = json!({"v": 1, "kid": signer.kid, "jti": b64url(&random::<16>()), "iat": iat, "exp": iat + 60, "acct": ACCT, "env": env,
                       "epk": b64url(&epk_of(env_pub)), "cid": cid, "cpk": b64url(cpk), "pur": pur, "cap": cap, "p2p": p2p});
        signer.sign_bytes(p.to_string().as_bytes())
    }
}

pub(super) fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-d3-{tag}-{}-{}", std::process::id(), hex(&random::<4>())));
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub(super) type Events = Arc<Mutex<Vec<(String, Value)>>>;

pub(super) fn capture(shared: &Shared) -> Events {
    let ev: Events = Arc::new(Mutex::new(Vec::new()));
    let e2 = ev.clone();
    shared.set_ui(Box::new(move |name: &str, p: Value| e2.lock().unwrap().push((name.to_string(), p))));
    ev
}

pub(super) fn kinds(ev: &Events, name: &str) -> Vec<String> {
    ev.lock().unwrap().iter().filter(|(n, _)| n == name).map(|(_, p)| p["kind"].as_str().unwrap_or("").to_string()).collect()
}

/// 계정 기기 행(이미 계정 기기로 들어온 상태 — cid ULID · 검증된 계정 · 저장 단계 reply · 종류 폰 확정)
pub(super) fn as_account_device(conn: &Connection, dev: &Dev, cid: &str) {
    conn.execute(
        "UPDATE relay_device SET origin = 'account', cid = ?2, permit_acct = ?3, kind = 'phone', kind_confirmed = 1, can_reply = 1, can_manage = 0, can_schedule = 0 WHERE pid = ?1",
        params![dev.hex(), cid, ACCT],
    )
    .unwrap();
}

// ── account.json ─────────────────────────────────────────────────────────────

fn sample(env: &str) -> AccountFile {
    AccountFile { v: 1, server: crate::relay::TEST_ENV.into(), env_id: env.into(), acct: ACCT.into(), cred: format!("ec1.{}", b64url(&[5u8; 32])), cred_expires_at: None, linked_at: "2026-10-02T00:00:00.000Z".into() }
}

#[test]
fn account_file_is_atomic_private_and_recovers_from_crashes() {
    let d = tmpdir("file");
    let f = sample("01J9ZK3V5Q8W2X4Y6Z8A0B2C4D");
    assert_eq!(account::load_file(&d), Loaded::None);
    account::save_file(&d, &f).unwrap();
    assert_eq!(account::load_file(&d), Loaded::Ok(f.clone()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(d.join(account::ACCOUNT_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // 회전 저장 중 꺼짐(임시 파일만 반쯤) — 본 파일은 앞 내용 그대로, 남은 임시 파일은 치운다
    std::fs::write(d.join("account.json.tmp999-aa"), b"{\"v\":1,\"server\":\"dev\",\"env_").unwrap();
    assert_eq!(account::load_file(&d), Loaded::Ok(f.clone()));
    assert!(!d.join("account.json.tmp999-aa").exists());
    // 처음 등록을 저장하다 rename 직전에 꺼짐 — 끝까지 쓴 임시 파일이면 그것을 본 파일로, 반쯤이면 버린다
    account::remove_files(&d);
    std::fs::write(d.join("account.json.tmp1-bb"), serde_json::to_vec(&f).unwrap()).unwrap();
    std::fs::write(d.join("account.json.tmp2-cc"), b"{\"v\":1,").unwrap();
    assert_eq!(account::load_file(&d), Loaded::Ok(f.clone()));
    assert!(d.join(account::ACCOUNT_FILE).exists() && !d.join("account.json.tmp2-cc").exists());
    account::remove_files(&d);
    std::fs::write(d.join("account.json.tmp3-dd"), b"{\"v\":1,").unwrap();
    assert_eq!(account::load_file(&d), Loaded::None);
    // 손상된 본 파일 · 중복 키 · 형식이 틀린 자격증명 — 쓰지 않는다
    for bad in [b"not json".to_vec(), br#"{"v":1,"v":1}"#.to_vec(), serde_json::to_vec(&AccountFile { cred: "plain".into(), ..f.clone() }).unwrap()] {
        std::fs::write(d.join(account::ACCOUNT_FILE), &bad).unwrap();
        assert_eq!(account::load_file(&d), Loaded::Broken);
    }
    // 손상된 파일이면 계정 기능은 멈추고(host 는 v1) 상태가 그렇게 보인다
    let shared = Shared::new();
    let fake = Fake::start();
    let a = fake.account(&d);
    let conn = crate::relay::grants::tests::mem();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    a.install(&shared, &conn);
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_none());
    assert_eq!(a.status(&conn).phase, "broken");
    assert!(crate::relay::grants::bound_acct(&conn).is_none(), "손상된 계정으로 meta 를 남기지 않는다");
    let _ = std::fs::remove_dir_all(&d);
}

/// 운영 빌드는 개발 서버를 고를 수 없다: 운영 빌드가 개발 빌드의 계정 파일(`server: "dev"`)과 `relay.env=dev` 가 남은 DB 를
/// 만나면 그 계정을 쓰지 않고(`other_server` · 계정 기기 막힘 · 환경 id meta 정리 · 운영 중계에 그 계정으로 묶지 않음), 끊기는 이 PC 에서만
/// 지운다 — 그 자격증명은 어느 서버로도 나가지 않는다(운영 앱의 API 고르기 `production_api` 가 개발 이름을 받으면 네트워크 없는 거절)
#[cfg(not(feature = "dev-server"))]
#[test]
fn release_build_parks_dev_account_and_never_sends_it() {
    let api = account::production_api("dev");
    let e = api.call("POST", "/remote/env-token", Some(&json!({"cred": "ec1.x"})), None, Duration::from_millis(1)).unwrap_err();
    assert_eq!((e.status, e.code.as_str()), (0, "SERVER"), "네트워크 없이 거절");
    assert_eq!(api.web_base(), format!("https://{}", crate::relay::PROD_HOST));
    let d = tmpdir("dev-acct");
    let f = AccountFile { server: "dev".into(), ..sample("01J9ZK3V5Q8W2X4Y6Z8A0B2C4D") };
    account::save_file(&d, &f).unwrap();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let a2 = asked.clone();
    let a = Account::new(
        d.clone(),
        Box::new(move |server: &str| {
            a2.lock().unwrap().push(server.to_string());
            assert!(!crate::relay::env_allowed(server), "이 시험은 실제 서버를 부르지 않는다: {server}");
            account::production_api(server)
        }),
    );
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let conn = crate::relay::grants::tests::mem();
    db::set_meta(&conn, "relay.env", "dev").unwrap();
    db::set_meta(&conn, "remote.env_id", &f.env_id).unwrap();
    a.install(&shared, &conn);
    assert_eq!(crate::relay::env_of(&conn), "prod");
    let st = a.status(&conn);
    assert_eq!((st.phase.as_str(), st.linked), ("other_server", false));
    assert!(!st.text.contains("개발"), "안내 문구에 개발 서버 얘기가 없다: {}", st.text);
    assert_eq!(db::get_meta(&conn, "remote.env_id"), None, "다른 서버의 환경 id 는 지운다");
    assert!(crate::relay::grants::bound_acct(&conn).is_none(), "계정 기기는 이 PC 에서 아무것도 못 한다");
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_none(), "운영 중계에 개발 계정으로 묶지 않는다");
    assert!(asked.lock().unwrap().is_empty(), "켜고 붙는 동안 API 를 부르지 않는다");
    assert_eq!(a.unlink(&shared, &conn), crate::relay::remote_text::UNLINKED_SERVER_FAIL, "서버에는 알리지 않는다");
    assert!(!d.join(account::ACCOUNT_FILE).exists(), "이 PC 에서는 지운다");
    assert!(asked.lock().unwrap().iter().all(|s| s == "dev"), "부른 곳은 막힌 API 뿐: {:?}", asked.lock().unwrap());
    assert_eq!(a.status(&conn).phase, "none");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn loopback_takes_only_the_matching_state() {
    let lb = account::Loopback::bind().unwrap();
    let port = lb.port;
    let t = std::thread::spawn(move || {
        let bad = ureq::get(&format!("http://127.0.0.1:{port}/cb?code=EVIL&st=wrong")).call();
        assert!(matches!(bad, Err(ureq::Error::Status(400, _))), "다른 state 는 거절");
        let other = ureq::get(&format!("http://127.0.0.1:{port}/favicon.ico")).call();
        assert!(matches!(other, Err(ureq::Error::Status(400, _))));
        let good = ureq::get(&format!("http://127.0.0.1:{port}/cb?code=GOOD-1&st=s%2Dt")).call().unwrap();
        assert!(good.into_string().unwrap().contains("Conoti AI"));
    });
    let cancel = AtomicBool::new(false);
    assert_eq!(lb.wait("s-t", Instant::now() + Duration::from_secs(10), &cancel), Ok("GOOD-1".to_string()));
    t.join().unwrap();
    assert_eq!(lb.wait("x", Instant::now() + Duration::from_millis(200), &cancel), Err("TIMEOUT"));
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(lb.wait("x", Instant::now() + Duration::from_secs(10), &cancel), Err("CANCELLED"));
}

/// 보안 점검: 이 PC 의 다른 프로그램이 루프백 포트에 연결을 열어 두거나(아무것도 안 보냄) 한 바이트씩 천천히 보내도
/// 브라우저 콜백이 줄 서서 늦지 않는다 — 연결을 함께 읽고, 연결마다 1초 안에 머리를 다 보내야 한다
#[test]
fn loopback_is_not_held_up_by_idle_or_slow_connections() {
    let lb = account::Loopback::bind().unwrap();
    let port = lb.port;
    let t = std::thread::spawn(move || {
        // 아무것도 안 보내는 연결 6개 + 한 바이트씩 0.2초마다 보내는 연결 1개를 먼저 연다
        let idle: Vec<TcpStream> = (0..6).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        let mut slow = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let opened = Instant::now();
        let drip = std::thread::spawn(move || {
            // 앱이 닫을 때까지(읽기가 0 또는 오류) 한 바이트씩 — 닫힌 때(연 뒤 경과)를 돌려준다
            slow.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            for b in b"GET /cb?code=EVIL&st=s-t HTTP/1.1\r\nHost: x\r\n".iter().cycle() {
                let _ = slow.write_all(&[*b]);
                let mut one = [0u8; 64];
                match slow.read(&mut one) {
                    Ok(0) => return Some(opened.elapsed()),
                    Err(e) if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Some(opened.elapsed()),
                    _ => {}
                }
                if opened.elapsed() > Duration::from_secs(5) {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            None
        });
        // 예전 같으면 한 연결이 읽기마다 2초씩 붙잡았다 — 1.5초 뒤에 브라우저 콜백을 보낸다
        std::thread::sleep(Duration::from_millis(1500));
        let sent = Instant::now();
        let good = ureq::get(&format!("http://127.0.0.1:{port}/cb?code=GOOD-2&st=s-t")).timeout(Duration::from_secs(10)).call().unwrap();
        assert!(good.into_string().unwrap().contains("Conoti AI"));
        let took = sent.elapsed();
        drop(idle);
        (took, drip.join().unwrap())
    });
    let cancel = AtomicBool::new(false);
    assert_eq!(lb.wait("s-t", Instant::now() + Duration::from_secs(20), &cancel), Ok("GOOD-2".to_string()));
    let (took, slow_closed_at) = t.join().unwrap();
    assert!(took < Duration::from_millis(800), "브라우저 콜백이 다른 연결 뒤에 줄 서지 않는다: {took:?}");
    let at = slow_closed_at.expect("천천히 보내는 연결은 앱이 닫는다");
    assert!(at < Duration::from_millis(1500), "연결마다 1초 — 브라우저 콜백 전에 이미 닫혔다: {at:?}");
}

/// 열린 연결 상한 — 연결을 잔뜩 열어 두어도(상한의 두 배) 마지막에 온 브라우저 요청은 받는다(오래된 것부터 닫는다)
#[test]
fn loopback_keeps_room_for_the_newest_connection() {
    let lb = account::Loopback::bind().unwrap();
    let port = lb.port;
    let t = std::thread::spawn(move || {
        let hold: Vec<TcpStream> = (0..account::LOOPBACK_MAX_PENDING * 2).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(100));
        let good = ureq::get(&format!("http://127.0.0.1:{port}/cb?code=GOOD-3&st=s-t")).timeout(Duration::from_secs(10)).call().unwrap();
        assert_eq!(good.status(), 200);
        drop(hold);
    });
    let cancel = AtomicBool::new(false);
    assert_eq!(lb.wait("s-t", Instant::now() + Duration::from_secs(10), &cancel), Ok("GOOD-3".to_string()));
    t.join().unwrap();
}

// ── 끝에서 끝 ───────────────────────────────────────────────────────────────

/// 등록 → 허가증 발급 → 접속 → 끊기. 서버 시계가 PC 보다 4,000초 빠르다(오프셋 보정·시계 경고)
#[test]
fn enroll_permit_connect_unlink_end_to_end() {
    std::env::set_var("AI_INBOX_SIM_NAME", "시험 PC");
    let fake = Fake::start();
    fake.st.lock().unwrap().clock = 4000;
    let dir = tmpdir("e2e");
    let acct = fake.account(&dir);
    let cid = ulid();
    let (dtx, drx) = mpsc::channel();
    let (a2, ev_slot) = (acct.clone(), Arc::new(Mutex::new(None)));
    let ev_slot2 = ev_slot.clone();
    let fake_url = (fake.base.clone(), fake.web.clone(), fake.st.clone(), fake.signer.clone());
    let cid2 = cid.clone();
    let mut pc = Pc::start_with(
        move |c, id| {
            let d = add_dev(c, id, false);
            as_account_device(c, &d, &cid2);
            dtx.send(d).unwrap();
        },
        |_| {},
        move |shared, db| {
            *ev_slot2.lock().unwrap() = Some(capture(shared));
            shared.set_account(a2.clone());
            let f = Fake { base: fake_url.0, web: fake_url.1, st: fake_url.2, signer: fake_url.3, stop: Arc::new(AtomicBool::new(false)) };
            a2.link_with_browser(shared, db, &|u| f.browse(u)).expect("등록");
            shared.kick.store(false, Ordering::SeqCst); // 시험 하네스는 session() 을 거치지 않는다 — 다시 붙기 신호를 지우고 토큰을 미리 받는다
            let conn = db::open(db).unwrap();
            a2.prepare_host_auth(shared, &conn);
        },
    );
    let ev = ev_slot.lock().unwrap().clone().unwrap();
    let dev = drx.recv().unwrap();
    let file = acct.file().expect("account.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join("account.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // 등록 응답의 자격증명은 토큰을 받으며 이미 한 번 회전했다(새 값을 저장한 뒤에만 토큰을 썼다)
    let st = fake.st.lock().unwrap();
    let live: Vec<&Cred> = st.creds.iter().filter(|c| c.replaced_by.is_none()).collect();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].value, file.cred, "저장된 값 = 서버의 지금 값");
    let (env_pub_srv, _) = st.envs[&file.env_id].clone();
    drop(st);
    assert_eq!(env_pub_srv, b64url(&pc.id.public), "환경 신원 = 폰 연결의 Noise 정적키");
    // 1) host 에 env_auth·links — 키 순서까지
    let host = pc.next(Duration::from_secs(5)).unwrap();
    let hv: Value = serde_json::from_str(&host).unwrap();
    let token = hv["env_auth"].as_str().unwrap().to_string();
    assert_eq!(host, format!(r#"{{"t":"host","v":1,"secret":"{}","app":"t","env_auth":"{token}","links":1}}"#, b64(&pc.id.secret)));
    assert_eq!(fake.st.lock().unwrap().tokens.get(&token), Some(&file.env_id));
    assert!(fake.st.lock().unwrap().log.iter().any(|l| l == "enroll verifier=true"), "브라우저 길은 PKCE verifier 를 싣는다");
    // 2) ready(서버 시각 +4000초 · 요금제 유예 알림)
    let server_now = chrono::Utc::now().timestamp() + 4000;
    pc.inject(&format!(
        r#"{{"t":"ready","room":"R","env":"{}","now":{server_now},"ping":120,"p2p":0,"plan":{{"notice_id":"n-1","kind":"grace","grace_until":"2027-01-15T00:00:00Z"}}}}"#,
        file.env_id
    ));
    // 3) 계정 기기 접속 — 서버 상한 view(저장은 reply) → 실효 view(올리지 못한다)
    let p_view = fake.permit(&fake.signer, &file.env_id, &pc.id.public, &cid, &dev.key.public, "connect", "view", 1, 0);
    let mut ph = Phone::connect(&mut pc, 1, &dev);
    let r = ph.call(&mut pc, "hello", json!({"name": "폰", "acct": ACCT, "caps": ["xid1", "permit1"], "permit": p_view}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!((r["r"]["can_reply"].as_bool(), r["r"]["level"].as_str()), (Some(false), Some("view")), "{r}");
    let caps: Vec<&str> = r["r"]["caps"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    assert!(caps.contains(&"permit1") && caps.contains(&"relay_text1") && !caps.contains(&"admin1") && !caps.contains(&"claim1"), "{caps:?}");
    let ui = kinds(&ev, "remote-security");
    assert!(ui.contains(&"clock".to_string()), "시계 경고: {ui:?}");
    assert_eq!(ev.lock().unwrap().iter().filter(|(n, _)| n == "remote-notice").count(), 1, "유예 팝업 한 번");
    assert_eq!(acct.status(&db::open(&pc.db).unwrap()).phase, "grace");
    // 4) 12분 갱신(permit_refresh) — 상한 reply 로 바뀜
    let p_reply = fake.permit(&fake.signer, &file.env_id, &pc.id.public, &cid, &dev.key.public, "connect", "reply", 1, 0);
    assert_eq!(ph.call(&mut pc, "permit_refresh", json!({"permit": p_reply}))["ok"], true);
    let c2 = db::open(&pc.db).unwrap();
    assert_eq!(grants::load(&c2, &dev.hex()).unwrap().last_permit_cap, Some(grants::Level::Reply));
    // 5) 같은 허가증 재전송 → permit(replay) + 그 기기 통로 닫힘(보류는 아님 — R2)
    let again = ph.call(&mut pc, "permit_refresh", json!({"permit": p_reply}));
    assert_eq!((again["err"].as_str(), again["msg"].as_str().map(|m| m.starts_with("replay:"))), (Some("permit"), Some(true)), "{again}");
    let closed = (0..20).any(|_| pc.next(Duration::from_millis(200)).is_some_and(|t| t == r#"{"t":"close","ch":1}"#));
    assert!(closed, "재확인 실패면 통로를 닫는다");
    assert!(!grants::load(&c2, &dev.hex()).unwrap().server_hold, "로컬 검증 실패로는 보류하지 않는다");
    // 6) 악의적 허가증 — 다른 키(같은 kid)·만료·다른 환경·QR 용 용도·변조 — 모두 permit 으로 거절, 통로 닫힘
    let evil = TestSigner::labeled("tk1", "attacker");
    let forged = [
        (fake.permit(&evil, &file.env_id, &pc.id.public, &cid, &dev.key.public, "connect", "manage", 1, 0), "sig:"),
        (fake.permit(&fake.signer, &file.env_id, &pc.id.public, &cid, &dev.key.public, "connect", "manage", 1, 200), "expired:"),
        (fake.permit(&fake.signer, &ulid(), &pc.id.public, &cid, &dev.key.public, "connect", "manage", 1, 0), "env:"),
        (fake.permit(&fake.signer, &file.env_id, &[9u8; 32], &cid, &dev.key.public, "connect", "manage", 1, 0), "env_key:"),
        (fake.permit(&fake.signer, &file.env_id, &pc.id.public, &cid, &dev.key.public, "link", "manage", 1, 0), "purpose:"),
        (fake.permit(&fake.signer, &file.env_id, &pc.id.public, &ulid(), &dev.key.public, "connect", "manage", 1, 0), "client:"),
    ];
    for (i, (p, why)) in forged.iter().enumerate() {
        let ch = 10 + i as i64;
        let mut x = Phone::connect(&mut pc, ch, &dev);
        let r = x.call(&mut pc, "hello", json!({"name": "폰", "acct": ACCT, "caps": ["xid1"], "permit": p}));
        assert_eq!(r["err"], "permit", "{why} {r}");
        assert!(r["msg"].as_str().unwrap().starts_with(why), "{why} {r}");
    }
    assert_eq!(grants::load(&c2, &dev.hex()).unwrap().last_permit_cap, Some(grants::Level::Reply), "거절된 허가증은 기록하지 않는다");
    // 7) 끊기 — 서버에 알리고 이 PC 에서 지운다 → meta·검증기·파일 없음, 중계는 v1 로 다시 붙는다(kick)
    let msg = acct.unlink(&pc.shared, &c2);
    assert_eq!(msg, crate::relay::remote_text::UNLINKED_OK);
    assert!(fake.st.lock().unwrap().log.iter().any(|l| l.ends_with("/unlink")));
    assert!(!dir.join("account.json").exists());
    assert!(approve::account_env(&c2).is_none() && grants::bound_acct(&c2).is_none());
    assert!(pc.shared.permit_check().check(&p_reply, approve::Purpose::Connect, &dev.key.public, Some(&cid)).is_err(), "끊은 뒤엔 어떤 허가증도");
    assert_eq!(pc.stop(), Ok(()));
    assert!(grants::effective(&c2, &grants::load(&c2, &dev.hex()).unwrap()) == grants::Flags::NONE, "계정 기기는 이 PC 에서 아무것도 못 한다");
    // 8) 계정이 없으면 host 는 0.10.1 바이트 그대로(Account 가 걸려 있어도)
    let a3 = acct.clone();
    let mut pc2 = Pc::start_with(|_, _| {}, |_| {}, move |shared, db| {
        shared.set_account(a3.clone());
        a3.prepare_host_auth(shared, &db::open(db).unwrap());
    });
    let host = pc2.next(Duration::from_secs(5)).unwrap();
    assert_eq!(host, format!(r#"{{"t":"host","v":1,"secret":"{}","app":"t"}}"#, b64(&pc2.id.secret)));
    assert_eq!(pc2.stop(), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 자격증명 회전: 새 값을 저장하기 전에 꺼짐 → 옛 값을 다시 보내도 같은 새 값(10분 멱등) · 복제본이 옛 값을 쓰면 계열 폐기
#[test]
fn credential_rotation_survives_crash_and_detects_clones() {
    let fake = Fake::start();
    let dir = tmpdir("rot");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let conn_path = dir.join("t.db");
    let conn = db::open(&conn_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let a = fake.account(&dir);
    shared.set_account(a.clone());
    a.enroll(&shared, &conn_path, crate::relay::TEST_ENV, &fake.env_code(), None).expect("폰 길 등록(PKCE 없음)");
    let o = a.file().unwrap().cred;
    let backup = std::fs::read(dir.join("account.json")).unwrap();
    // 저장 직전 종료를 흉내 — 토큰을 쓰지 않는다, 파일은 옛 값 그대로
    a.fail_next_save.store(true, Ordering::SeqCst);
    assert_eq!(a.env_token(&shared, &conn).unwrap_err().code, "SAVE");
    assert_eq!(a.file().unwrap().cred, o);
    assert_eq!(account::load_file(&dir), Loaded::Ok(a.file().unwrap()));
    // 다시 켬 = 옛 값을 다시 보냄 → 서버는 아직 안 쓴 같은 새 값을 돌려준다
    let n = fake.st.lock().unwrap().creds.iter().find(|c| c.value == o).unwrap().replaced_by.clone().unwrap();
    let t = a.env_token(&shared, &conn).unwrap();
    assert_eq!(a.file().unwrap().cred, n, "같은 N");
    assert!(fake.st.lock().unwrap().tokens.contains_key(&t));
    // 8분 안에는 토큰을 다시 쓴다(회전 없음)
    assert_eq!(a.env_token(&shared, &conn).unwrap(), t);
    assert!(a.keep(&shared, &conn).ok);
    // 복제본(옛 파일 복사)이 옛 값 O 로 — N 은 이미 쓰지 않았지만 유예 10분이 지났다 → 재사용 → 계열 전부 폐기
    fake.st.lock().unwrap().clock = 601;
    let clone_dir = tmpdir("clone");
    std::fs::write(clone_dir.join("account.json"), &backup).unwrap();
    let clone = fake.account(&clone_dir);
    let cshared = Shared::new();
    cshared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let cconn = crate::relay::grants::tests::mem();
    db::set_meta(&cconn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let cev = capture(&cshared);
    clone.install(&cshared, &cconn);
    assert_eq!(clone.env_token(&cshared, &cconn).unwrap_err().code, "CRED_REUSED");
    assert_eq!(clone.status(&cconn).phase, "reused");
    assert!(!clone_dir.join("account.json").exists(), "재사용 감지 — 이 PC 의 계정 연결을 지운다");
    assert!(kinds(&cev, "remote-security").contains(&"cred_reused".to_string()));
    // 진짜 PC 도 다음 갱신에서 끊긴 것을 안다(계열 폐기)
    a.clear_token_for_test();
    assert_eq!(a.env_token(&shared, &conn).unwrap_err().code, "CRED_INVALID");
    assert_eq!(a.status(&conn).phase, "invalid");
    assert!(grants::bound_acct(&conn).is_none());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&clone_dir);
}

/// 등록 실패는 조용하지 않다 — 이유가 상태에 남고 파일은 생기지 않는다
#[test]
fn enroll_failures_are_reported_and_store_nothing() {
    let fake = Fake::start();
    let dir = tmpdir("enroll-err");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let a = fake.account(&dir);
    let cases: Vec<(&'static str, (u16, Value, Option<u64>), &str)> = vec![
        ("enroll", err(403, "ENV_LIMIT", json!({"limit": 1, "active": 1, "upgrade_to": "pro", "replaceable": [{"env_id": "x", "name": "다른 PC"}]})), "1대"),
        ("enroll", err(503, "ENROLL_PAUSED", Value::Null), "잠시"),
        ("challenge", err(401, "CODE_INVALID", Value::Null), "코드"),
    ];
    for (route, resp, want) in cases {
        fake.st.lock().unwrap().force.insert(route, resp.clone());
        let e = a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap_err();
        assert!(e.contains(want), "{e}");
        fake.st.lock().unwrap().force.clear();
        assert!(a.file().is_none() && !dir.join("account.json").exists());
    }
    let st = a.status(&conn);
    assert_eq!(st.last_error.as_ref().map(|e| e.code.as_str()), Some("CODE_INVALID"));
    // 한도 초과는 details(남은 자리·바꿀 수 있는 컴퓨터)를 화면이 쓸 수 있게 남긴다
    fake.st.lock().unwrap().force.insert("enroll", err(403, "ENV_LIMIT", json!({"limit": 5, "active": 5, "upgrade_to": null, "replaceable": []})));
    let e = a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap_err();
    assert!(e.contains("5/5"), "{e}");
    assert_eq!(a.status(&conn).last_error.unwrap().details["limit"], 5);
    fake.st.lock().unwrap().force.clear();
    // 서버가 다른 계정으로 등록했다고 답함 → 저장하지 않는다
    fake.st.lock().unwrap().enroll_acct = Some("ffffffffffffffff".into());
    assert!(a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).is_err());
    assert!(a.file().is_none());
    fake.st.lock().unwrap().enroll_acct = None;
    // 다른 키로 만든 소유 증명(바꿔치기한 환경 키) — 서버가 거절
    shared.set_identity_for_test(Identity { key: [3; 32], public: [9; 32], secret: [4; 32], psks: HashMap::new() });
    let e = a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap_err();
    assert!(e.contains("열쇠"), "{e}");
    // 응답 본문이 크면(64 KiB) 읽지 않는다
    let api = HttpApi::with_base(&fake.base, &fake.web);
    let t = Instant::now();
    assert_eq!(api.call("GET", "/big", None, None, Duration::from_secs(5)).unwrap_err().code, "BAD_RESPONSE");
    assert!(t.elapsed() < Duration::from_secs(3));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 서버 신호는 낮추기·멈춤·안내에만: 정지·붐빔·해제·다시 켜짐·다른 env·상태 조회·요금제 알림 규칙
#[test]
fn server_signals_only_lower_and_notices_follow_rules() {
    let fake = Fake::start();
    let dir = tmpdir("signals");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let ev = capture(&shared);
    let a = fake.account(&dir);
    shared.set_account(a.clone());
    a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    let env = a.file().unwrap().env_id;
    shared.kick.store(false, Ordering::SeqCst);
    // 계정 기기 두 대(cid ULID) — 하나는 manage 저장
    let (c1, c2) = (ulid(), ulid());
    crate::relay::grants::tests::put(&conn, "p1", "account", (1, 1, 1), "phone", 1);
    crate::relay::grants::tests::put(&conn, "p2", "account", (1, 0, 0), "phone", 1);
    conn.execute("UPDATE relay_device SET cid = ?1 WHERE pid = 'p1'", params![c1]).unwrap();
    conn.execute("UPDATE relay_device SET cid = ?1 WHERE pid = 'p2'", params![c2]).unwrap();
    grants::record_permit_ok(&conn, "p1", grants::Level::Reply, true, ACCT, chrono::Utc::now()).unwrap();
    // host 에 env_auth 를 실은 연결로 간주
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_some());
    let ready = |extra: &str| -> Value { serde_json::from_str(&format!(r#"{{"t":"ready","room":"R","env":"{env}","now":{},"ping":120,"p2p":1{extra}}}"#, chrono::Utc::now().timestamp())).unwrap() };
    a.on_ready(&shared, &conn, &ready(""));
    assert_eq!(a.status(&conn).phase, "bound");
    // 다른 env 라고 묶음 → env 묶음을 내린다(직접 연결 꺼짐)
    shared.net.lock().unwrap().server = transport::ServerInfo { env_bound: true, p2p_ok: true, offset_s: None };
    a.on_ready(&shared, &conn, &serde_json::from_str(&format!(r#"{{"t":"ready","room":"R","env":"{}","now":1,"p2p":1}}"#, ulid())).unwrap());
    let si = shared.net.lock().unwrap().server.clone();
    assert!(!si.env_bound && !si.p2p_ok, "env 묶음·직접 연결 둘 다 내린다");
    // 정지 · 붐빔
    a.on_ready(&shared, &conn, &ready(r#","env_err":"suspended""#));
    assert_eq!(a.status(&conn).phase, "suspended");
    a.on_ready(&shared, &conn, &ready(r#","env_err":"busy""#));
    assert_eq!(a.status(&conn).phase, "busy");
    // 다시 켜짐 — 다시 붙기만, 권한은 그대로(올리지 않는다). 서버 신호라 사람의 kick(곧바로)이 아니라 0~5초 흩은 뒤 틱이 다시 붙는다(흩기의
    // 앞·뒤 끝은 reconnect_cause_tests). 앞 끝(0초)이면 다음 틱에
    let before = grants::effective(&conn, &grants::load(&conn, "p1").unwrap());
    *a.test_dice.lock().unwrap() = Some(crate::relay::clock::FixedDice::new(crate::relay::clock::FixedDice::LOW) as Arc<dyn crate::relay::clock::Dice>);
    a.on_note(&shared, &conn, "env_reactivated");
    assert!(!shared.kick.load(Ordering::SeqCst), "서버 신호는 사람의 다시 붙기가 아니다");
    assert!(a.rebind_due(1), "다시 붙는다(폰이 붙어 있어도)");
    assert_eq!(grants::effective(&conn, &grants::load(&conn, "p1").unwrap()), before);
    *a.test_dice.lock().unwrap() = None;
    // 요금제 알림: 유예는 접속마다(단 [나중에] 뒤 10분은 다시 안 띄움) · 끝남 알림은 id 하나에 한 번(PC 에 기억)
    a.on_ready(&shared, &conn, &ready(r#","plan":{"notice_id":"g-1","kind":"grace","grace_until":"2027-01-15T12:00:00Z"}"#));
    a.on_ready(&shared, &conn, &ready(r#","plan":{"notice_id":"g-1","kind":"grace"}"#));
    let n_notice = || ev.lock().unwrap().iter().filter(|(n, _)| n == "remote-notice").count();
    assert_eq!(n_notice(), 1);
    let p = ev.lock().unwrap().iter().find(|(n, _)| n == "remote-notice").unwrap().1.clone();
    assert_eq!((p["kind"].as_str(), p["actions"][0][0].as_str()), (Some("grace"), Some("keep")), "{p}");
    assert!(p["body"].as_str().unwrap().contains("1월 15일"), "현지 시각으로: {p}");
    assert!(a.notice_action(&shared, &conn, "later").ok);
    for _ in 0..2 {
        a.on_ready(&shared, &conn, &ready(r#","plan":{"notice_id":"e-1","kind":"grace_ended"}"#));
    }
    assert_eq!(n_notice(), 2);
    let again = fake.account(&dir); // 앱을 다시 켬
    again.install(&shared, &conn);
    again.prepare_host_auth(&shared, &conn);
    again.take_host_auth();
    again.on_ready(&shared, &conn, &ready(r#","plan":{"notice_id":"e-1","kind":"grace_ended"}"#));
    assert_eq!(n_notice(), 2, "끝남 알림은 다시 켜도 한 번");
    for bad in [r#","plan":{"notice_id":"x y","kind":"grace"}"#, r#","plan":{"notice_id":"z","kind":"raise_cap"}"#, r#","plan":"grace""#] {
        again.on_ready(&shared, &conn, &ready(bad));
    }
    assert_eq!(n_notice(), 2, "모르는·틀린 알림은 무시");
    // [이 컴퓨터를 남기기] — 성공 · 하루 한 번 · 한도 > 1 이면 앱·웹에서
    assert!(a.notice_action(&shared, &conn, "keep").ok);
    fake.st.lock().unwrap().force.insert("keep", (429, json!({"error": {"code": "ENV_SWITCH_COOLDOWN"}}), Some(7200)));
    let k = a.notice_action(&shared, &conn, "keep");
    assert!(!k.ok && k.text.contains("2시간"), "{}", k.text);
    fake.st.lock().unwrap().force.insert("keep", err(403, "ENV_KEEP_CHOOSE", json!({"limit": 5})));
    let k = a.notice_action(&shared, &conn, "keep");
    assert!(!k.ok && k.open_url.as_deref().is_some_and(|u| u.ends_with("/app/ai/envs")), "{k:?}");
    fake.st.lock().unwrap().force.clear();
    // 상태 조회(예약 발사·대기 답 전): 온라인일 때만 · active 는 아무것도 바꾸지 않음 · revoked 면 보류
    fake.st.lock().unwrap().clients.insert(c1.clone(), "active".into());
    fake.st.lock().unwrap().clients.insert(c2.clone(), "revoked".into());
    assert!(!a.lookup_hold(&shared, &conn, "p2"), "오프라인이면 묻지 않는다");
    shared.status.lock().unwrap().state = "online".into();
    a.set_phase_for_test("bound");
    assert!(!a.lookup_hold(&shared, &conn, "p1"));
    assert!(!grants::load(&conn, "p1").unwrap().server_hold);
    assert!(a.lookup_hold(&shared, &conn, "p2"), "revoked → 보류");
    let g2 = grants::load(&conn, "p2").unwrap();
    assert_eq!((g2.server_hold, g2.hold_reason.as_deref()), (true, Some("lookup_revoked")));
    // 보류된 기기에 서버가 active 라고 해도 풀리지 않는다(사람만 푼다 — R2)
    fake.st.lock().unwrap().clients.insert(c2.clone(), "active".into());
    assert!(!a.lookup_hold(&shared, &conn, "p2"));
    assert!(grants::load(&conn, "p2").unwrap().server_hold);
    // 예약·전달 스레드 입구(전역) — 이 시험의 환경에만 닿는다
    crate::relay::grants::tests::put(&conn, "p3", "account", (1, 1, 0), "phone", 1);
    let c3 = ulid();
    conn.execute("UPDATE relay_device SET cid = ?1 WHERE pid = 'p3'", params![c3]).unwrap();
    fake.st.lock().unwrap().clients.insert(c3, "revoked".into());
    let shared_arc = Arc::new(Shared::new());
    shared_arc.set_identity_for_test(shared.identity().unwrap());
    shared_arc.status.lock().unwrap().state = "online".into();
    a.install(&shared_arc, &conn);
    account::set_global(&a, &shared_arc);
    account::before_device_line(&conn, "p3");
    account::clear_global();
    assert!(grants::load(&conn, "p3").unwrap().server_hold, "예약 발사 전 상태 조회 revoked → 보류");
    // 서버가 이 환경을 뺌(ready.env_err=removed) → 계정 기기 전부 보류 · 계정 연결 지움 · 안내
    a.on_ready(&shared, &conn, &ready(r#","env_err":"removed""#));
    assert!(grants::load(&conn, "p1").unwrap().server_hold);
    assert_eq!(a.status(&conn).phase, "removed");
    assert!(a.file().is_none() && approve::account_env(&conn).is_none());
    assert!(kinds(&ev, "remote-security").contains(&"env_removed".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 토큰을 못 받고(서버 일시 장애) v1 로 붙은 계정 PC 는 폰이 없을 때 10분마다 다시 붙어 env 로 묶는다 — 묶이면·폰이 있으면·정지면 안 함
#[test]
fn unbound_account_pc_rebinds_only_when_idle() {
    let fake = Fake::start();
    let dir = tmpdir("rebind");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    let a = fake.account(&dir);
    a.enroll(&shared, &db_path, crate::relay::TEST_ENV, &fake.env_code(), None).unwrap();
    // 서버 일시 장애 — 토큰 없이 v1 host
    fake.st.lock().unwrap().force.insert("env-token", err(503, "UNAVAILABLE", Value::Null));
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_none());
    assert_eq!(a.status(&conn).phase, "offline");
    assert!(!a.rebind_due(0), "바로는 아님");
    a.age_unbound_for_test(Duration::from_secs(479));
    assert!(!a.rebind_due(0), "10분 −20% 전에는 아님(흔들기)");
    a.age_unbound_for_test(Duration::from_secs(242)); // 합쳐 12분 1초 — 10분 +20% 를 넘김
    assert!(!a.rebind_due(1), "폰이 붙어 있으면 끊지 않는다");
    assert!(a.rebind_due(0));
    assert!(!a.rebind_due(0), "다시 10분을 센다");
    // 다시 붙어 묶임 — 그 뒤로는 다시 붙지 않는다
    fake.st.lock().unwrap().force.clear();
    a.prepare_host_auth(&shared, &conn);
    assert!(a.take_host_auth().is_some());
    let env = a.file().unwrap().env_id;
    a.on_ready(&shared, &conn, &json!({"t": "ready", "room": "R", "env": env, "now": chrono::Utc::now().timestamp(), "p2p": 1}));
    a.age_unbound_for_test(Duration::from_secs(3600));
    assert!(!a.rebind_due(0));
    // 정지(env_err=suspended)는 다시 붙어도 묶이지 않는다 — 서버의 env_reactivated 를 기다린다
    a.prepare_host_auth(&shared, &conn);
    a.take_host_auth();
    a.on_ready(&shared, &conn, &json!({"t": "ready", "room": "R", "env": env, "env_err": "suspended", "now": 1}));
    a.age_unbound_for_test(Duration::from_secs(3600));
    assert!(!a.rebind_due(0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 폰 경유 등록(rpc env_enroll): PC 확인 창이 떠야 하고(문구는 remote_text), 거절하면 버리고, 허용하면 그 코드로 등록한다
#[test]
fn phone_path_enroll_needs_pc_confirmation() {
    let fake = Fake::start();
    let dir = tmpdir("phone-enroll");
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let ev = capture(&shared);
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", crate::relay::TEST_ENV).unwrap();
    crate::relay::grants::tests::put(&conn, "d", "qr", (1, 1, 1), "phone", 1);
    conn.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    let a = fake.account(&dir);
    approve::env_enroll(&conn, &shared, "d", &json!({"code": fake.env_code()}), Instant::now()).unwrap();
    let p = ev.lock().unwrap().iter().find(|(n, _)| n == "relay-enroll").unwrap().1.clone();
    assert_eq!((p["actions"][0][0].as_str(), p["actions"][1][0].as_str()), (Some("enroll_yes"), Some("enroll_no")));
    assert!(p["title"].as_str().unwrap().contains("등록"));
    assert_eq!(a.decide_enroll(&shared, &db_path, false).unwrap(), crate::relay::remote_text::ENROLL_CONFIRM_DENIED);
    assert!(a.decide_enroll(&shared, &db_path, true).is_err(), "거절한 요청은 버렸다");
    assert!(a.file().is_none());
    approve::env_enroll(&conn, &shared, "d", &json!({"code": fake.env_code()}), Instant::now() + Duration::from_secs(1)).unwrap();
    assert_eq!(a.decide_enroll(&shared, &db_path, true).unwrap(), crate::relay::remote_text::LINKED_OK);
    let f = a.file().unwrap();
    assert_eq!(approve::account_env(&conn).as_deref(), Some(f.env_id.as_str()));
    assert!(fake.st.lock().unwrap().log.iter().any(|l| l == "enroll verifier=false"), "폰 길에는 PKCE 가 없다");
    let _ = std::fs::remove_dir_all(&dir);
}

/// caps 알림(permit1·claim1·admin1·offer2)은 그 기기가 지금 부를 수 있는 것만
#[test]
fn account_caps_follow_device_and_switches() {
    let c = crate::relay::grants::tests::mem();
    let caps = |pid: &str| account_caps(&c, pid).names();
    crate::relay::grants::tests::put(&c, "q", "qr", (1, 0, 0), "unknown", 0);
    crate::relay::grants::tests::put(&c, "d", "qr", (1, 1, 1), "phone", 1);
    c.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    // 단독 PC(환경 id 없음): QR 기기는 아무것도, 기기 관리 기기는 admin1·claim1(폰 경유 등록)만
    assert!(caps("q").is_empty());
    assert_eq!(caps("d"), vec!["claim1", "admin1"]);
    db::set_meta(&c, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
    assert_eq!(caps("q"), vec!["permit1", "claim1"]);
    assert_eq!(caps("d"), vec!["permit1", "claim1", "offer2", "admin1"]);
    db::set_meta(&c, grants::LINK_SWITCH, "0").unwrap();
    assert_eq!(caps("d"), vec!["permit1", "claim1", "admin1"]);
    db::set_meta(&c, grants::ACCOUNT_SWITCH, "0").unwrap();
    assert_eq!(caps("q"), vec!["claim1"]);
    // 보류되면 기기 관리 권한도 알리지 않는다
    c.execute("UPDATE relay_device SET server_hold = 1 WHERE pid = 'd'", []).unwrap();
    assert_eq!(caps("d"), Vec::<&str>::new());
}

// ── 계정 연결 판정(운영 서버 준비 전) ───────────────────────────────────────────

/// 새 계정 연결의 판정은 한 곳(`account::account_connect_available`) — 운영 서버는 스위치 `PROD_ACCOUNT_API`, 개발 서버는 기능
/// `dev-server` 빌드에서만. 운영 서버에 계정 연결 API 가 없는 지금은 꺼져 있다(열리는 날 첫 단언을 바꾸고, 운영 허가증 공개키도 함께 넣는다 —
/// 키 없이 켜면 연결은 되는데 계정 기기는 모두 거절된다)
#[test]
fn account_connect_gate_is_one_place() {
    let prod_on = account::PROD_ACCOUNT_API;
    assert!(!prod_on, "운영 서버의 계정 연결 API 는 아직 없다");
    assert_eq!(account::account_connect_available("prod"), prod_on);
    assert_eq!(account::account_connect_available("dev"), cfg!(feature = "dev-server"), "개발 서버는 내부 시험 빌드에서만");
    for other in ["", "staging", "Prod", "DEV", "prod "] {
        assert!(!account::account_connect_available(other), "{other:?}");
    }
    if prod_on {
        assert!(!KeyRing::for_server("prod").is_empty(), "운영 스위치를 켜려면 운영 허가증 공개키(permit::PROD_PINNED)도 넣는다");
    }
}

/// 오프라인 스위치: 계정 API 는 망이 끊긴 것과 같은 `NET`(로컬 가짜 서버 접속 0) · 브라우저 계정 연결은 브라우저·루프백·API 를 열지 않는다.
/// 스위치가 꺼져 있으면 지금처럼 서버를 부른다
#[test]
fn offline_switch_calls_no_account_api_and_opens_no_browser() {
    let server = crate::net_gate::Counter::start();
    let api = HttpApi::with_base(&format!("{}/v1", server.base()), &server.base());
    {
        let _off = crate::net_gate::force(true);
        assert_eq!(api.call("GET", "/x", None, Some("t"), Duration::from_secs(2)).unwrap_err().code, "NET");
        // 브라우저 길 — 연결할 수 있는 서버로 두어도
        let dir = tmpdir("offline-link");
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = counting_account(&dir, &asked, &calls);
        *a.test_connect.lock().unwrap() = Some(true);
        let shared = Shared::new();
        shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
        let db_path = dir.join("t.db");
        let conn = db::open(&db_path).unwrap();
        db::migrate(&conn).unwrap();
        a.install(&shared, &conn);
        let opened: Mutex<Vec<String>> = Mutex::default();
        let e = a
            .link_with_browser(&shared, &db_path, &|u| {
                opened.lock().unwrap().push(u.to_string());
                Err("시험 — 열지 않음".into())
            })
            .unwrap_err();
        assert_eq!(e, crate::net_gate::NOTE);
        assert!(opened.lock().unwrap().is_empty(), "브라우저를 열지 않는다");
        assert!(asked.lock().unwrap().is_empty() && calls.load(Ordering::SeqCst) == 0, "API 를 고르지도 부르지도 않는다");
        assert!(a.status(&conn).last_error.is_none(), "지난 오류로 남기지 않는다");
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(server.finish(), 0, "오프라인 — 계정 API 접속 0");
    let server = crate::net_gate::Counter::start();
    let api = HttpApi::with_base(&format!("{}/v1", server.base()), &server.base());
    let _on = crate::net_gate::force(false);
    assert_eq!(api.call("GET", "/x", None, None, Duration::from_secs(2)).unwrap_err().status, 404, "스위치가 꺼져 있으면 지금처럼 부른다");
    assert_eq!(server.finish(), 1);
}

/// 부르면 세는 API(실제 네트워크 없음)
struct CountingApi(Arc<std::sync::atomic::AtomicUsize>);

impl RemoteApi for CountingApi {
    fn call(&self, _m: &str, _p: &str, _b: Option<&Value>, _t: Option<&str>, _d: Duration) -> Result<Value, account::ApiErr> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(account::ApiErr::local("NET"))
    }
    fn web_base(&self) -> String {
        "https://web.invalid".into()
    }
}

fn counting_account(dir: &std::path::Path, asked: &Arc<Mutex<Vec<String>>>, calls: &Arc<std::sync::atomic::AtomicUsize>) -> Arc<Account> {
    let (a2, c2) = (asked.clone(), calls.clone());
    Account::new(
        dir.to_path_buf(),
        Box::new(move |server: &str| {
            a2.lock().unwrap().push(server.to_string());
            Arc::new(CountingApi(c2.clone())) as Arc<dyn RemoteApi>
        }),
    )
}

/// 운영 서버에 계정 연결 API 가 없는 지금: [브라우저로 계정 연결]과 폰 경유 등록은 서버를 부르기 전에 안내(`remote_text::LINK_SOON`)로 끝난다 —
/// 브라우저를 열지 않고(루프백도 열지 않음) API 를 고르지도 부르지도 않으며 account.json·잠금 파일을 만들지 않는다. 화면은 `can_link` 거짓을 받아
/// 단추를 막는다. 개발 서버 빌드가 운영 서버를 고른 때도 같다. 다른 서버의 계정 파일이 남은 설치본(`other_server`)도 같은 안내 — 그 계정은
/// 여전히 쓰지 않는다
#[test]
fn link_soon_without_server_api_calls_nothing() {
    let dir = tmpdir("link-soon");
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let a = counting_account(&dir, &asked, &calls);
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let ev = capture(&shared);
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", "prod").unwrap();
    a.install(&shared, &conn);
    let st = a.status(&conn);
    assert_eq!((st.phase.as_str(), st.linked, st.can_link), ("none", false, false));
    // 브라우저 길 — 단추를 누른 것과 같은 명령
    let opened: Mutex<Vec<String>> = Mutex::default();
    let e = a
        .link_with_browser(&shared, &db_path, &|u| {
            opened.lock().unwrap().push(u.to_string());
            Ok(())
        })
        .unwrap_err();
    assert_eq!(e, crate::relay::remote_text::LINK_SOON);
    assert!(opened.lock().unwrap().is_empty(), "브라우저를 열지 않는다");
    let st = a.status(&conn);
    assert_eq!((st.phase.as_str(), st.linking, st.can_link), ("none", false, false), "기다리는 중으로 남지 않는다");
    assert!(st.last_error.is_none(), "실패가 아니라 안내 — 지난 오류로 남기지 않는다");
    // 폰 경유 등록 — 확인 창에서 허용해도 서버를 부르지 않는다
    crate::relay::grants::tests::put(&conn, "d", "qr", (1, 1, 1), "phone", 1);
    conn.execute("UPDATE relay_device SET can_approve = 1 WHERE pid = 'd'", []).unwrap();
    approve::env_enroll(&conn, &shared, "d", &json!({"code": "ec-0123456789abcdef"}), Instant::now()).unwrap();
    assert_eq!(a.decide_enroll(&shared, &db_path, true).unwrap_err(), crate::relay::remote_text::LINK_SOON);
    assert_eq!(a.enroll(&shared, &db_path, "prod", "ec-0123456789abcdef", None).unwrap_err(), crate::relay::remote_text::LINK_SOON);
    assert!(!dir.join(account::ACCOUNT_FILE).exists() && !dir.join(account::LOCK_FILE).exists(), "연결 정보·잠금 파일을 만들지 않는다");
    assert!(a.file().is_none());
    assert!(ev.lock().unwrap().iter().all(|(n, _)| n != "remote-account"), "연결됐다고 알리지 않는다");
    // 다른 서버의 계정 파일이 남은 설치본 — 쓰지 않고(other_server) 새 연결도 같은 안내(계정 바꾸기 안내 ALREADY_LINKED 가 아니다)
    account::save_file(&dir, &AccountFile { server: "dev".into(), ..sample("01J9ZK3V5Q8W2X4Y6Z8A0B2C4D") }).unwrap();
    let a = counting_account(&dir, &asked, &calls);
    a.install(&shared, &conn);
    let st = a.status(&conn);
    assert_eq!((st.phase.as_str(), st.linked, st.can_link), ("other_server", false, false));
    assert_eq!(a.link_with_browser(&shared, &db_path, &|_| panic!("브라우저를 열지 않는다")).unwrap_err(), crate::relay::remote_text::LINK_SOON);
    assert!(asked.lock().unwrap().is_empty(), "API 를 고르지도 않았다: {:?}", asked.lock().unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 0, "네트워크 호출 0");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 내부 시험 빌드(`dev-server`)는 실제 판정으로도 개발 서버에 계정을 연결한다(가짜 서버 — 브라우저 길 끝까지). 같은 빌드가 운영 서버를 고르면
/// 새 연결은 막히고 화면도 그렇게 본다
#[cfg(feature = "dev-server")]
#[test]
fn dev_server_build_links_through_the_real_gate() {
    let fake = Fake::start();
    let dir = tmpdir("dev-gate");
    let a = fake.account(&dir);
    *a.test_connect.lock().unwrap() = None; // 실제 판정
    let shared = Shared::new();
    shared.set_identity_for_test(Identity { key: [3; 32], public: crypto::public_of(&[3; 32]).unwrap(), secret: [4; 32], psks: HashMap::new() });
    let db_path = dir.join("t.db");
    let conn = db::open(&db_path).unwrap();
    db::migrate(&conn).unwrap();
    db::set_meta(&conn, "relay.env", "prod").unwrap();
    assert!(!a.status(&conn).can_link, "운영 서버는 아직");
    db::set_meta(&conn, "relay.env", "dev").unwrap();
    assert!(a.status(&conn).can_link);
    a.link_with_browser(&shared, &db_path, &|u| fake.browse(u)).expect("개발 서버에는 연결된다");
    assert_eq!(a.file().map(|f| f.server), Some("dev".to_string()));
    assert!(fake.st.lock().unwrap().log.iter().any(|l| l == "enroll verifier=true"), "브라우저 길(PKCE)로 등록했다");
    let _ = std::fs::remove_dir_all(&dir);
}
