//! 저장소 브리지(`docs/RELEASE-BRIDGE.md`) — 옛 판(≤0.10.1)은 옛 저장소 주소(`…/ai-inbox/releases/latest/download/latest.json`)로
//! 업데이트를 묻는다. 옛 저장소의 마지막 릴리스에 둔 `latest.json` 이 **새 저장소(conoti-ai)의 설치 파일**을 가리키면, 옛 판이
//! 그 파일을 받아 같은 공개키로 서명을 확인하는지를 **실제 업데이터 플러그인**(tauri-plugin-updater — 0.8.0·0.10.1 과 같은 판, 잠금 파일)으로
//! 본다. GitHub 대신 로컬 가짜 서버(같은 경로·같은 302 사슬)를 쓰고, 서명은 시험용 열쇠로 만든다(실제 열쇠·네트워크 없음).
//! 설치(번들 교체)는 하지 않는다 — 받기·검증까지만.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use base64::Engine;
use serde_json::json;
use tauri_plugin_updater::UpdaterExt;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const KEY_ID: [u8; 8] = [0x5c, 0x77, 0xf7, 0x25, 0xe1, 0x94, 0x12, 0x3e];

/// minisign 꼴의 시험 열쇠 — (tauri.conf 의 `pubkey` 값, 서명기)
fn test_keys() -> (String, ring::signature::Ed25519KeyPair) {
    let kp = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
    use ring::signature::KeyPair;
    let mut pk = b"Ed".to_vec();
    pk.extend_from_slice(&KEY_ID);
    pk.extend_from_slice(kp.public_key().as_ref());
    let file = format!("untrusted comment: minisign public key: 3E1294E125F7775C\n{}\n", B64.encode(pk));
    (B64.encode(file), kp)
}

/// `latest.json` 의 `signature` 값(= `.sig` 파일 글의 base64). 신뢰 주석에 판을 적는다(tauri CLI 와 같은 꼴 — 업데이터가 대조한다)
fn sign(kp: &ring::signature::Ed25519KeyPair, bytes: &[u8], version: &str) -> String {
    let sig = kp.sign(bytes);
    let mut bin1 = b"Ed".to_vec();
    bin1.extend_from_slice(&KEY_ID);
    bin1.extend_from_slice(sig.as_ref());
    let trusted = format!("timestamp:1790000000\tfile:Conoti-AI.app.tar.gz\tversion:{version}");
    let mut global = sig.as_ref().to_vec();
    global.extend_from_slice(trusted.as_bytes());
    let gsig = kp.sign(&global);
    let file = format!(
        "untrusted comment: signature from tauri secret key\n{}\ntrusted comment: {trusted}\n{}\n",
        B64.encode(bin1),
        B64.encode(gsig.as_ref())
    );
    B64.encode(file)
}

/// 신뢰 주석에 판이 **없는** 서명(판을 적기 전 tauri CLI 의 꼴) — `requireSignedVersion` 이 켜진 새 판은 거절해야 한다
fn sign_without_version(kp: &ring::signature::Ed25519KeyPair, bytes: &[u8]) -> String {
    let sig = kp.sign(bytes);
    let mut bin1 = b"Ed".to_vec();
    bin1.extend_from_slice(&KEY_ID);
    bin1.extend_from_slice(sig.as_ref());
    let trusted = "timestamp:1790000000\tfile:Conoti-AI.app.tar.gz";
    let mut global = sig.as_ref().to_vec();
    global.extend_from_slice(trusted.as_bytes());
    let gsig = kp.sign(&global);
    B64.encode(format!(
        "untrusted comment: signature from tauri secret key\n{}\ntrusted comment: {trusted}\n{}\n",
        B64.encode(bin1),
        B64.encode(gsig.as_ref())
    ))
}

/// 이 판(0.12.0)인 척하는 앱 — 업데이터 설정은 **실제 tauri.conf.json** 의 것(공개키·주소만 시험용으로 바꾼다)
fn current_app(port: u16, pubkey: &str) -> tauri::App<tauri::test::MockRuntime> {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let mut updater = conf["plugins"]["updater"].clone();
    updater["pubkey"] = json!(pubkey);
    updater["endpoints"] = json!([format!("http://127.0.0.1:{port}/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json")]);
    updater["dangerousInsecureTransportProtocol"] = json!(true);
    let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
    ctx.config_mut().plugins.0.insert("updater".into(), updater);
    ctx.package_info_mut().version = "0.12.0".parse().unwrap();
    tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(ctx).unwrap()
}

/// 새 저장소의 다음 판 목록·설치 파일(새 판은 새 주소로 묻는다)
fn next_routes(latest: Vec<u8>, asset: Vec<u8>) -> Vec<(String, Result<Vec<u8>, String>)> {
    vec![
        ("/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json".into(), Ok(latest)),
        ("/YeoJeongHun1/conoti-ai/releases/download/v0.12.1/Conoti-AI.app.tar.gz".into(), Ok(asset)),
    ]
}

/// 새 판(0.12.0~)은 `requireSignedVersion` 을 켠다 — 서명의 신뢰 주석(서명이 덮는 글)에 판이 없으면 받지 않는다.
/// 판이 없는 옛 서명을 목록에 새 판 번호와 함께 내걸어 다운그레이드시키는 길을 막는다. tauri CLI 가 판을 적어 서명한 것은 그대로 받는다
/// (공개된 0.8.0·0.10.1 서명도 판을 담고 있다 — 2026-10-02 확인, 아래 형식 그대로 `timestamp:…\tfile:…\tversion:…`)
#[test]
fn the_new_app_requires_a_signed_version() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(conf["plugins"]["updater"]["requireSignedVersion"], json!(true), "tauri.conf.json 업데이터 설정");
    let (pubkey, kp) = test_keys();
    let asset = b"Conoti AI 0.12.1 update bundle (test bytes)".to_vec();
    let next = |port: u16, sig: &str| {
        let mut doc: serde_json::Value = serde_json::from_slice(&bridge_json(port, "0.12.1", sig)).unwrap();
        for p in doc["platforms"].as_object_mut().unwrap().values_mut() {
            p["url"] = json!(format!("http://127.0.0.1:{port}/YeoJeongHun1/conoti-ai/releases/download/v0.12.1/Conoti-AI.app.tar.gz"));
        }
        serde_json::to_vec(&doc).unwrap()
    };
    // 1) 판이 적힌 서명(지금 CLI) — 받는다
    let (port, _) = serve_with(|port| next_routes(next(port, &sign(&kp, &asset, "0.12.1")), asset.clone()));
    let app = current_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let u = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().expect("새 판");
        assert_eq!(u.download(|_, _| {}, || {}).await.expect("판이 적힌 서명은 받는다"), asset);
    });
    // 2) 판이 없는 서명 — 서명 자체는 맞아도 거절
    let (port, _) = serve_with(|port| next_routes(next(port, &sign_without_version(&kp, &asset)), asset.clone()));
    let app = current_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let u = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().expect("새 판");
        let err = u.download(|_, _| {}, || {}).await.expect_err("판이 없는 서명은 받지 않는다");
        assert!(err.to_string().contains("requireSignedVersion"), "{err}");
    });
}

/// 옛 판(0.10.1)인 척하는 앱 — 업데이트 주소는 옛 저장소 경로(호스트만 로컬)
fn old_app(port: u16, pubkey: &str) -> tauri::App<tauri::test::MockRuntime> {
    let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
    ctx.config_mut().plugins.0.insert(
        "updater".into(),
        json!({
            "pubkey": pubkey,
            "endpoints": [format!("http://127.0.0.1:{port}/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json")],
            "dangerousInsecureTransportProtocol": true
        }),
    );
    ctx.package_info_mut().version = "0.10.1".parse().unwrap();
    tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(ctx).unwrap()
}

/// 브리지 latest.json — 새 저장소 릴리스의 것을 그대로(주소가 이미 새 저장소를 가리킨다)
fn bridge_json(port: u16, version: &str, signature: &str) -> Vec<u8> {
    let asset = format!("http://127.0.0.1:{port}/YeoJeongHun1/conoti-ai/releases/download/v{version}/Conoti-AI.app.tar.gz");
    let one = json!({"url": asset, "signature": signature});
    serde_json::to_vec(&json!({
        "version": version,
        "notes": "AI Inbox 가 Conoti AI 로 이름이 바뀌었습니다",
        "pub_date": "2026-10-02T00:00:00Z",
        "platforms": {"darwin-aarch64": one, "darwin-x86_64": one, "windows-x86_64": one, "linux-x86_64": one}
    }))
    .unwrap()
}

fn routes(latest: Vec<u8>, asset: Vec<u8>) -> Vec<(String, Result<Vec<u8>, String>)> {
    vec![
        // 옛 저장소: latest → 브리지 릴리스 → 자산 CDN(github 의 302 사슬과 같은 모양)
        ("/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json".into(), Err("/YeoJeongHun1/ai-inbox/releases/download/v0.12.0/latest.json".into())),
        ("/YeoJeongHun1/ai-inbox/releases/download/v0.12.0/latest.json".into(), Err("/release-assets/ai-inbox/latest.json".into())),
        ("/release-assets/ai-inbox/latest.json".into(), Ok(latest)),
        // 새 저장소의 설치 파일
        ("/YeoJeongHun1/conoti-ai/releases/download/v0.12.0/Conoti-AI.app.tar.gz".into(), Err("/release-assets/conoti-ai/Conoti-AI.app.tar.gz".into())),
        ("/release-assets/conoti-ai/Conoti-AI.app.tar.gz".into(), Ok(asset)),
    ]
}

#[test]
fn old_install_follows_the_bridge_to_the_new_repo_and_verifies_the_signature() {
    let (pubkey, kp) = test_keys();
    let asset = b"Conoti AI 0.12.0 update bundle (test bytes)".to_vec();
    let (port, seen) = serve_with(|port| routes(bridge_json(port, "0.12.0", &sign(&kp, &asset, "0.12.0")), asset.clone()));
    let app = old_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let update = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().expect("옛 판이 새 판을 찾아야 한다");
        assert_eq!((update.current_version.as_str(), update.version.as_str()), ("0.10.1", "0.12.0"));
        assert!(update.download_url.path().starts_with("/YeoJeongHun1/conoti-ai/releases/download/"), "{}", update.download_url);
        let got = update.download(|_, _| {}, || {}).await.expect("새 저장소 파일을 받아 같은 공개키로 서명 확인");
        assert_eq!(got, asset);
    });
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.first().map(String::as_str), Some("/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json"), "옛 주소로 묻는다: {seen:?}");
    assert!(seen.iter().any(|p| p == "/release-assets/conoti-ai/Conoti-AI.app.tar.gz"), "302 를 따라 새 저장소 파일까지: {seen:?}");
}

#[test]
fn a_tampered_asset_or_a_mismatched_signed_version_is_refused() {
    let (pubkey, kp) = test_keys();
    let asset = b"real bytes".to_vec();
    // 1) 서명과 다른 파일
    let (port, _) = serve_with(|port| routes(bridge_json(port, "0.12.0", &sign(&kp, &asset, "0.12.0")), b"tampered".to_vec()));
    let app = old_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let u = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().unwrap();
        assert!(u.download(|_, _| {}, || {}).await.is_err(), "바뀐 파일은 받지 않는다");
    });
    // 2) 옛 판(0.10.1)에 서명한 파일을 새 판이라고 내건 목록 — 서명된 판과 목록의 판이 다르면 거절
    let (port, _) = serve_with(|port| routes(bridge_json(port, "0.12.0", &sign(&kp, &asset, "0.10.1")), asset.clone()));
    let app = old_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let u = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().unwrap();
        assert!(u.download(|_, _| {}, || {}).await.is_err(), "판 바꿔치기는 받지 않는다");
    });
    // 3) 다른 열쇠로 서명
    let other = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
    let (port, _) = serve_with(|port| routes(bridge_json(port, "0.12.0", &sign(&other, &asset, "0.12.0")), asset.clone()));
    let app = old_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        let u = app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().unwrap();
        assert!(u.download(|_, _| {}, || {}).await.is_err(), "다른 열쇠의 서명은 받지 않는다");
    });
}

#[test]
fn a_bridge_that_is_not_newer_is_ignored() {
    let (pubkey, kp) = test_keys();
    let asset = b"x".to_vec();
    let (port, _) = serve_with(|port| routes(bridge_json(port, "0.10.1", &sign(&kp, &asset, "0.10.1")), asset.clone()));
    let app = old_app(port, &pubkey);
    tauri::async_runtime::block_on(async {
        assert!(app.updater_builder().no_proxy().build().unwrap().check().await.unwrap().is_none(), "같은 판이면 알리지 않는다");
    });
}

/// GitHub 처럼 응답하는 로컬 서버 — 포트를 먼저 정해 그 포트로 (경로, 응답) 표(목록 JSON 안의 주소)를 만든다.
/// 302 는 `Location`, 200 은 본문. 연결마다 한 요청(Connection: close)
fn serve_with(make: impl FnOnce(u16) -> Vec<(String, Result<Vec<u8>, String>)>) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let routes = make(port);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || run_server(l, port, routes, log));
    (port, seen)
}

fn run_server(l: TcpListener, port: u16, routes: Vec<(String, Result<Vec<u8>, String>)>, log: std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    for s in l.incoming() {
        let Ok(mut s) = s else { continue };
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut first = String::new();
        if r.read_line(&mut first).is_err() {
            continue;
        }
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                break;
            }
        }
        let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
        log.lock().unwrap().push(path.clone());
        let head = |code: &str, extra: &str, len: usize| format!("HTTP/1.1 {code}\r\n{extra}Content-Length: {len}\r\nConnection: close\r\n\r\n");
        let _ = match routes.iter().find(|(p, _)| *p == path).map(|(_, r)| r) {
            Some(Ok(body)) => s.write_all(head("200 OK", "Content-Type: application/octet-stream\r\n", body.len()).as_bytes()).and_then(|_| s.write_all(body)),
            Some(Err(to)) => s.write_all(head("302 Found", &format!("Location: http://127.0.0.1:{port}{to}\r\n"), 0).as_bytes()),
            None => s.write_all(head("404 Not Found", "", 0).as_bytes()),
        };
    }
}
