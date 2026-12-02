fn main() {
    // 빌드 시각(UTC) — 같은 버전 번호로 여러 번 빌드하는 내부 테스트를 구별하려고 화면에 보인다.
    // 빌드한 PC 의 시간대(CI 러너는 UTC)에 따라 달라지지 않게 UTC 로 찍고, 화면이 사용자 시간대로 바꿔 보여 준다(`About.tsx`).
    // 소스·화면 묶음이 바뀔 때만 이 스크립트가 다시 돈다(그때 시각이 새로 찍힌다).
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-changed=../CHANGELOG.md");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=Cargo.toml");
    // 허가증 고정 공개키를 빌드 환경 변수로 넣는다(relay/permit.rs) — 값이 바뀌면 다시 빌드한다
    println!("cargo:rerun-if-env-changed=AI_INBOX_PERMIT_KEYS_PROD");
    println!("cargo:rerun-if-env-changed=AI_INBOX_PERMIT_KEYS_DEV");
    no_dev_screen_in_release();
    windows_test_manifest();
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M").to_string();
    println!("cargo:rustc-env=AI_INBOX_BUILD_AT={now}");
    tauri_build::build()
}

/// 기능 `dev-server` 가 꺼진 빌드(공개 릴리스 · 기본 `cargo build`/`cargo test`)에 개발 서버 화면이 든 화면 묶음(`dist`)을 넣지 않는다.
/// 화면 묶음은 실행 파일 안에 그대로 들어간다 — `AI_INBOX_DEV_SERVER=1` 로 만든 dist 가 남아 있거나 셸에 그 변수가 남은 채
/// `tauri build` 를 돌리면 여기서 멈춘다(scripts/assert-no-dev.py 와 같은 표식: relay/mod.rs 의 `DEV_HOST` 값)
fn no_dev_screen_in_release() {
    if std::env::var_os("CARGO_FEATURE_DEV_SERVER").is_some() {
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(dir.join("src/relay/mod.rs")).expect("src/relay/mod.rs");
    let host = src
        .lines()
        .find_map(|l| l.trim().strip_prefix("pub const DEV_HOST: &str = \"")?.strip_suffix("\";"))
        .expect("relay/mod.rs 의 DEV_HOST 줄 — 이 검사를 소스에 맞추세요");
    let mut stack = vec![dir.join("../dist")];
    while let Some(p) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&p) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                if bytes.windows(host.len()).any(|w| w == host.as_bytes()) {
                    panic!(
                        "개발 서버 화면이 든 화면 묶음({})으로 운영 빌드를 하려 합니다 — AI_INBOX_DEV_SERVER 없이 `npm run build` 로 dist 를 다시 만들거나, 내부 시험 빌드면 기능 dev-server 를 켜세요(scripts/build-app.sh --dev-server)",
                        path.display()
                    );
                }
            }
        }
    }
}

/// Windows(MSVC) 에서 통합 시험(`tests/*.rs`) 실행 파일이 시작되지 못하는 문제(STATUS_ENTRYPOINT_NOT_FOUND, 0xc0000139) 대응 —
/// Tauri 가 붙이는 공용 컨트롤 v6 매니페스트는 앱 실행 파일에만 들어가서, 같은 라이브러리를 링크하는 시험 실행 파일에는 없다.
/// 시험 실행 파일에도 같은 의존성을 매니페스트로 넣는다(앱·라이브러리 동작에는 영향 없음).
fn windows_test_manifest() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
