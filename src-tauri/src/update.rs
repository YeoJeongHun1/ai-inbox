//! 새 버전 — 세 가지를 알리고, 언제 바꿀지는 사용자가 고른다.
//!   1. 업데이트된 뒤 첫 실행: "바뀐 점"(앱에 들어 있는 CHANGELOG.md 의 그 버전 절)
//!   2. GitHub 릴리스에 새 버전: 알림만 한다. 사용자가 "업데이트"를 누르면 받아서(서명 확인 — 공개키는 앱에 고정) 설치하고 다시 시작.
//!      설정에서 끌 수 있다. 이것만 네트워크를 쓴다(github.com 의 공개 릴리스 정보).
//!   3. 디스크의 앱이 지금 도는 것보다 새것(다른 방법으로 설치됨): "다시 시작하면 적용"
//! 폰 연결 서버가 옛 버전을 받지 않으면(`bye: upgrade`) 폰 연결만 멈추고 업데이트를 권한다(relay/client.rs).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use semver::Version;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::{db, paths, time};

const CHANGELOG: &str = include_str!("../../CHANGELOG.md");
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// CHANGELOG.md 의 `## <버전>` 절 — 머리 뒤에 날짜 같은 덧붙임(`## 0.10.1 (2026-10-01)`)이 있어도 그 절이다
/// (`scripts/make-latest.py` 가 짓는 `latest.json` 노트도 같은 규칙으로 고른다)
pub fn notes_for(version: &str) -> Option<String> {
    let start = CHANGELOG.lines().position(|l| is_section_head(l, version))?;
    let body: Vec<&str> = CHANGELOG.lines().skip(start + 1).take_while(|l| !l.starts_with("## ")).collect();
    let s = body.join("\n").trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// `## 0.12.0` 또는 `## 0.12.0 (…)` — `## 0.12.0-beta1` 같은 다른 판은 아니다
fn is_section_head(line: &str, version: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix("## ") else { return false };
    rest == version || rest.strip_prefix(version).is_some_and(|t| t.starts_with(' '))
}

/// a 가 b 보다 새 버전인가(형식이 틀리면 아니다)
pub fn newer(a: &str, b: &str) -> bool {
    match (Version::parse(a.trim().trim_start_matches('v')), Version::parse(b.trim().trim_start_matches('v'))) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

#[derive(Serialize, Clone)]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Default)]
pub struct Shared {
    available: Mutex<Option<Available>>,
    /// 디스크에 설치된 더 새 버전
    installed: Mutex<Option<String>>,
}

#[derive(Serialize)]
pub struct UpdateState {
    current: String,
    /// 업데이트된 뒤 처음 열었으면 그 버전의 바뀐 점
    whats_new: Option<String>,
    check: bool,
    skipped: Option<String>,
    available: Option<Available>,
    installed: Option<String>,
    last_check: Option<String>,
    last_error: Option<String>,
}

fn meta(key: &str) -> Option<String> {
    db::open(&paths::db_path()).ok().and_then(|c| db::get_meta(&c, key))
}

fn set_meta(key: &str, value: &str) {
    if let Ok(c) = db::open(&paths::db_path()) {
        let _ = db::set_meta(&c, key, value);
    }
}

fn check_enabled() -> bool {
    meta("update.check").as_deref() != Some("0")
}

pub fn state(app: &AppHandle) -> UpdateState {
    let current = app.package_info().version.to_string();
    // 이 기능 이전(0.1.x)부터 쓰던 사람은 기록이 없다 — 데이터가 앱을 켜기 전부터 있었으면(설치 10분 넘음) 0.1.0 에서 올라온 것으로 본다
    let seen = meta("update.seen").or_else(|| {
        let old = meta("installed_at")
            .and_then(|t| time::parse(&t))
            .is_some_and(|t| chrono::Utc::now() - t > chrono::Duration::minutes(10));
        old.then(|| "0.1.0".to_string())
    });
    let whats_new = match &seen {
        // 처음 설치 — 바뀐 점을 보여 줄 게 없다
        None => {
            set_meta("update.seen", &current);
            None
        }
        Some(s) if newer(&current, s) => notes_for(&current),
        _ => None,
    };
    // 개명 이행 결과(앱 폴더 이름 · 채널 다시 등록)를 바뀐 점 첫머리에 — 업데이트 뒤 첫 실행에만
    let whats_new = whats_new.map(|notes| {
        let channel = crate::rename::channel_check();
        match crate::rename::whats_new_note(meta(crate::rename::BUNDLE_META).as_deref(), &current, channel.as_ref()) {
            Some(note) => format!("{note}\n\n{notes}"),
            None => notes,
        }
    });
    let sh = app.state::<Shared>();
    let skipped = meta("update.skipped");
    let available = sh.available.lock().ok().and_then(|a| a.clone()).filter(|a| skipped.as_deref() != Some(a.version.as_str()));
    let installed = sh.installed.lock().ok().and_then(|a| a.clone());
    UpdateState {
        current,
        whats_new,
        check: check_enabled(),
        skipped,
        available,
        installed,
        last_check: meta("update.last_check"),
        last_error: meta("update.last_error"),
    }
}

/// "바뀐 점"을 봤다
pub fn ack(app: &AppHandle) {
    set_meta("update.seen", &app.package_info().version.to_string());
}

pub fn set_check(on: bool) {
    set_meta("update.check", if on { "1" } else { "0" });
}

pub fn skip(version: &str) {
    if Version::parse(version.trim_start_matches('v')).is_ok() {
        set_meta("update.skipped", version);
    }
}

/// GitHub 릴리스에 새 버전이 있나 — 있으면 기억하고 화면에 알린다.
/// 오프라인 스위치가 켜져 있으면 부르지도 기록하지도 않는다(지난 확인 시각·오류를 그대로 둔다)
pub async fn check<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<Option<Available>, String> {
    crate::net_gate::check()?;
    let result = async {
        let updater = app.updater().map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    set_meta("update.last_check", &time::now_iso());
    let found = match result {
        Ok(u) => {
            set_meta("update.last_error", "");
            u.map(|u| Available { version: u.version.clone(), notes: u.body.clone(), date: u.date.map(|d| d.to_string()) })
        }
        Err(e) => {
            let e = if e.contains("valid release JSON") {
                "받을 수 있는 공개 릴리스가 아직 없습니다".to_string()
            } else {
                crate::text::clip(&e, 200)
            };
            set_meta("update.last_error", &e);
            return Err(e);
        }
    };
    let sh = app.state::<Shared>();
    if let Ok(mut a) = sh.available.lock() {
        *a = found.clone();
    }
    if let Some(av) = &found {
        if meta("update.skipped").as_deref() != Some(av.version.as_str()) {
            let _ = app.emit("update-available", av);
        }
    }
    Ok(found)
}

/// 받아서 설치하고 다시 시작한다(서명이 공개키와 맞지 않으면 설치하지 않는다)
pub async fn install<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    crate::net_gate::check()?;
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?.ok_or("새 버전이 없습니다")?;
    let a = app.clone();
    let mut done: u64 = 0;
    update
        .download_and_install(
            move |chunk, total| {
                done += chunk as u64;
                let _ = a.emit("update-progress", json!({"done": done, "total": total}));
            },
            || {
                // Windows: 대기 훅이 이 실행 파일을 쥐고 있으면 설치기가 강제로 끝낸다 — 설치 전에 스스로 끝나게(wake::release_all)
                if cfg!(windows) {
                    crate::wake::release_all(Duration::from_secs(3));
                }
            },
        )
        .await
        .map_err(|e| {
            crate::wake::resume();
            e.to_string()
        })?;
    app.restart();
}

/// 디스크에 설치된 앱의 버전(macOS: 번들의 Info.plist). 다른 방법으로 새 버전을 깔았으면 여기가 앞선다
fn disk_version() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let plist = exe.parent()?.parent()?.join("Info.plist");
    let s = std::fs::read_to_string(plist).ok()?;
    let re = regex::Regex::new(r"<key>CFBundleShortVersionString</key>\s*<string>([^<]+)</string>").ok()?;
    re.captures(&s).map(|c| c[1].trim().to_string())
}

/// 자동 확인 한 회차 — 설정이 켜져 있고 오프라인 스위치가 꺼져 있을 때만 `fetch` 를 부른다(부르면 참)
fn auto_check(enabled: bool, fetch: impl FnOnce()) -> bool {
    if !enabled || !crate::net_gate::allowed() {
        return false;
    }
    fetch();
    true
}

pub fn spawn(app: AppHandle) {
    std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            let current = app.package_info().version.to_string();
            let mut next_check = Instant::now() + Duration::from_secs(30);
            let mut told_installed: Option<String> = None;
            loop {
                if let Some(v) = disk_version().filter(|v| newer(v, &current)) {
                    if told_installed.as_deref() != Some(v.as_str()) {
                        if let Ok(mut i) = app.state::<Shared>().installed.lock() {
                            *i = Some(v.clone());
                        }
                        let _ = app.emit("update-installed", &v);
                        told_installed = Some(v);
                    }
                }
                if Instant::now() >= next_check {
                    next_check = Instant::now() + CHECK_EVERY;
                    auto_check(check_enabled(), || {
                        let _ = tauri::async_runtime::block_on(check(&app));
                    });
                }
                std::thread::sleep(Duration::from_secs(60));
            }
        })
        .expect("update thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 오프라인 스위치가 켜져 있으면 자동 확인이 GitHub 를 부르지 않는다(설정이 켜져 있어도) · 꺼져 있으면 지금 그대로
    #[test]
    fn auto_check_never_fetches_when_offline() {
        let calls = std::cell::Cell::new(0);
        {
            let _off = crate::net_gate::force(true);
            assert!(!auto_check(true, || calls.set(calls.get() + 1)));
            assert!(!auto_check(false, || calls.set(calls.get() + 1)));
            assert_eq!(calls.get(), 0, "오프라인 — 확인 요청 0");
        }
        let _on = crate::net_gate::force(false);
        assert!(!auto_check(false, || calls.set(calls.get() + 1)), "설정을 끈 때는 지금처럼 부르지 않는다");
        assert_eq!(calls.get(), 0);
        assert!(auto_check(true, || calls.set(calls.get() + 1)));
        assert_eq!(calls.get(), 1, "스위치가 꺼져 있으면 지금처럼 확인한다");
    }

    /// 오프라인 스위치가 켜져 있으면 [지금 확인]·[업데이트]도 업데이트 서버에 붙지 않는다 — 실제 업데이터 플러그인을 로컬 가짜 서버(접속 수를 센다)에
    /// 겨눠 본다(실제 네트워크 없음). 스위치 확인을 빼면 플러그인이 가짜 서버에 붙어 접속 수가 1 이 된다
    #[test]
    fn manual_check_and_install_never_connect_when_offline() {
        let server = crate::net_gate::Counter::start();
        let port = server.addr.port();
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let mut updater = conf["plugins"]["updater"].clone();
        updater["endpoints"] = json!([format!("http://127.0.0.1:{port}/latest.json")]);
        updater["dangerousInsecureTransportProtocol"] = json!(true);
        let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
        ctx.config_mut().plugins.0.insert("updater".into(), updater);
        let app = tauri::test::mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).manage(Shared::default()).build(ctx).unwrap();
        let h = app.handle().clone();
        {
            let _off = crate::net_gate::force(true);
            assert_eq!(tauri::async_runtime::block_on(check(&h)).err().as_deref(), Some(crate::net_gate::NOTE));
            assert_eq!(tauri::async_runtime::block_on(install(&h)).err().as_deref(), Some(crate::net_gate::NOTE));
        }
        assert_eq!(server.finish(), 0, "오프라인 — 업데이트 서버 접속 0");
    }

    #[test]
    fn versions_and_notes() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("x", "0.1.0"));
        let n = notes_for("0.2.0").expect("CHANGELOG 에 0.2.0 절");
        assert!(n.contains("실행 중인 세션"));
        assert!(!n.contains("## 0.1.0"));
        assert_eq!(notes_for("9.9.9"), None);
    }

    #[test]
    fn section_head_may_carry_a_date_but_not_another_version() {
        assert!(is_section_head("## 0.10.1 (2026-10-01)", "0.10.1"));
        assert!(is_section_head("## 0.12.0", "0.12.0"));
        assert!(!is_section_head("## 0.12.0-beta1", "0.12.0"));
        assert!(!is_section_head("## 0.12.01", "0.12.0"));
        assert!(!is_section_head("### 0.12.0", "0.12.0"));
        // 지금 판의 절이 실제로 있어야 업데이트 뒤 첫 실행에 "바뀐 점"이 뜬다
        assert!(notes_for(env!("CARGO_PKG_VERSION")).is_some_and(|n| n.contains("Conoti AI") && n.contains("이전 이름 AI Inbox")), "CHANGELOG 지금 판 절 첫머리에 개명 안내");
        assert!(notes_for("0.10.1").is_some_and(|n| n.contains("/clear")), "날짜가 붙은 옛 절");
    }
}
