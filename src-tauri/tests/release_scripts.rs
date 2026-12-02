//! 릴리스 스크립트(`scripts/`)를 실제로 돌려 본다 — 서명 키 파일을 읽거나 빌드·네트워크를 하지 않는다.
//!
//! `build-app.sh` 의 허가증 키·서명 분기(`--dry-run` 으로 정한 값만 찍게 해서):
//! - 기본(공개 릴리스) 빌드는 셸에 남은 `AI_INBOX_PERMIT_KEYS_DEV`·`_PROD` 를 **반드시 비운다** — 개발 서버 키가 운영 판에 새지 않게.
//! - `--dev-server`(내부 시험, 옛 이름 `--dev-permit`) 빌드는 개발 키만 넣고 **업데이터 서명을 하지 않는다**(서명 키를 읽지 않고 업데이트 묶음·.sig 를
//!   만들지 않는다) — 운영 업데이터 키로 서명된 개발 빌드가 같은 판 번호로 공개 릴리스에 섞여 옛 설치본에 깔리는 길을 막는다.
//! - 운영 빌드는 개발 서버를 고를 수 없다: 개발 서버 선택(cargo 기능 `dev-server` · 화면 상수 `AI_INBOX_DEV_SERVER`)은
//!   `--dev-server` 일 때만 켜지고, 기본 빌드는 셸에 남은 화면 상수까지 비운다.
//!
//! `verify-sig.py`·`bridge-check.py`는 `scripts/test-release-scripts.py` 가 시험용 열쇠로 본다 — 여기서는 그것을 부른다.
//!
//! 0.13.0 부터 공개 릴리스는 로컬(맥)에서 만든다 — `build-app.sh --universal`(macOS) · `build-win-xwin.sh`(Windows 교차 빌드, 서명 없음) ·
//! `sign-win.sh`(검사 → 업데이터 서명 → 검증) · `make-latest.py` · `release-notes.py`. 릴리스 워크플로는 수동 실행만 남기고 잡이 돌지 않는다.

#![cfg(unix)]

use std::process::Command;

/// 서명된 판(verify-sig) · 판 없는 서명 거절과 점검한 목록 그대로 저장(bridge-check). python3 가 없으면 건너뛴다
#[test]
fn release_python_scripts() {
    if Command::new("python3").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) {
        eprintln!("python3 없음 — 건너뜀");
        return;
    }
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/test-release-scripts.py");
    let out = Command::new("python3").arg(script).env("PYTHONDONTWRITEBYTECODE", "1").output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("모두 통과"), "{text}");
}

fn run(args: &[&str]) -> (bool, String) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/build-app.sh");
    let out = Command::new("bash")
        .arg(script)
        .args(args)
        // 셸에 남은 값(이전 내부 빌드·실수) — 스크립트가 비우거나 덮어야 한다
        .env("AI_INBOX_PERMIT_KEYS_PROD", "dev-1:zvOmUaSmqxwkA0_7P5Iv9A6-_Pd7MfbpgC7z11yaRjc")
        .env("AI_INBOX_PERMIT_KEYS_DEV", "stale-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        .env("AI_INBOX_DEV_SERVER", "1")
        .env("TAURI_SIGNING_PRIVATE_KEY", "not-a-real-key")
        .env("AI_INBOX_SECRETS_DIR", "/nonexistent-secrets-dir")
        .output()
        .expect("bash");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn default_build_clears_permit_keys_and_signs() {
    let (ok, out) = run(&["--dry-run"]);
    assert!(ok, "{out}");
    assert!(out.lines().any(|l| l == "PERMIT_PROD=-"), "운영 자리에 셸 값이 남았다:\n{out}");
    assert!(out.lines().any(|l| l == "PERMIT_DEV=-"), "기본 빌드에 개발 키가 남았다:\n{out}");
    assert!(out.lines().any(|l| l == "FEATURES=-"), "기본 빌드는 cargo 기능 없이(dev-server 꺼짐):\n{out}");
    assert!(out.lines().any(|l| l == "DEV_SCREEN=-"), "셸에 남은 개발 화면 상수를 비운다:\n{out}");
    assert!(out.lines().any(|l| l == "UPDATER_SIGN=yes"), "{out}");
    assert!(out.lines().any(|l| l == "PATH_REMAP=yes"), "공개 빌드는 이 컴퓨터의 경로를 바꿔 적는다:\n{out}");
    assert!(out.lines().any(|l| l == "TARGET=-") && out.lines().any(|l| l == "BUNDLES=app"), "옵션 없는 공개 빌드는 이 맥의 CPU 판 .app:\n{out}");
}

/// 공개 릴리스(--universal)는 한 업데이트 묶음을 Intel·Apple Silicon 에 함께 싣는다 — universal 대상 + DMG, 서명·경로 바꿔 적기는 그대로
#[test]
fn universal_release_build_targets_both_cpus() {
    let (ok, out) = run(&["--universal", "--dry-run"]);
    assert!(ok, "{out}");
    for want in ["TARGET=universal-apple-darwin", "BUNDLES=app,dmg", "UPDATER_SIGN=yes", "PATH_REMAP=yes", "FEATURES=-", "PERMIT_PROD=-", "PERMIT_DEV=-", "DEV_SCREEN=-"] {
        assert!(out.lines().any(|l| l == want), "{want}:\n{out}");
    }
    assert!(!out.contains("not-a-real-key"), "값을 찍지 않는다");
    let (ok, _) = run(&["--universal", "--dev-server", "--dry-run"]);
    assert!(!ok, "universal 은 공개 릴리스에만 — 내부 시험 빌드와 함께 쓰면 멈춘다");
}

#[test]
fn dev_permit_build_is_never_updater_signed() {
    for flag in ["--dev-server", "--dev-permit"] {
        let (ok, out) = run(&[flag, "--dry-run"]);
        assert!(ok, "{flag}: {out}");
        assert!(out.lines().any(|l| l == "PERMIT_PROD=-"), "{out}");
        assert!(out.lines().any(|l| l == "PERMIT_DEV=dev-1"), "개발 키만(셸의 옛 값은 덮는다):\n{out}");
        assert!(out.lines().any(|l| l == "FEATURES=dev-server"), "내부 시험 빌드는 개발 서버 기능을 켠다:\n{out}");
        assert!(out.lines().any(|l| l == "DEV_SCREEN=1"), "화면도 함께:\n{out}");
        assert!(out.lines().any(|l| l == "UPDATER_SIGN=no"), "개발 빌드는 업데이터 서명을 하지 않는다:\n{out}");
        assert!(out.lines().any(|l| l == "PATH_REMAP=no"), "내부 시험 빌드는 경로를 바꿔 적지 않는다:\n{out}");
        assert!(out.lines().any(|l| l.starts_with("TAURI_CONFIG=") && l.contains("\"createUpdaterArtifacts\":false")), "업데이트 묶음을 만들지 않는다:\n{out}");
        assert!(!out.contains("not-a-real-key"), "값을 찍지 않는다");
    }
}

/// 직접 연결(p2p)은 내부 시험 빌드에만 — `--dev-server --p2p` 는 두 기능을 함께 켜고(업데이터 서명 없음 그대로),
/// `--p2p` 만·공개 릴리스(`--universal`)와 함께는 멈춘다
#[test]
fn p2p_only_with_dev_server() {
    let (ok, out) = run(&["--dev-server", "--p2p", "--dry-run"]);
    assert!(ok, "{out}");
    for want in ["FEATURES=dev-server,p2p", "PERMIT_PROD=-", "PERMIT_DEV=dev-1", "DEV_SCREEN=1", "UPDATER_SIGN=no", "PATH_REMAP=no"] {
        assert!(out.lines().any(|l| l == want), "{want}:\n{out}");
    }
    assert!(!out.contains("not-a-real-key"), "값을 찍지 않는다");
    for args in [&["--p2p", "--dry-run"][..], &["--universal", "--p2p", "--dry-run"][..], &["--universal", "--dev-server", "--p2p", "--dry-run"][..]] {
        let (ok, out) = run(args);
        assert!(!ok, "공개 빌드에는 직접 연결을 넣지 않는다 {args:?}:\n{out}");
    }
    let (ok, out) = run(&["--dev-server", "--dry-run"]);
    assert!(ok && out.lines().any(|l| l == "FEATURES=dev-server"), "--p2p 없으면 직접 연결 기능 없이:\n{out}");
}

/// 빌드 단계가 산출물을 실제로 검사한다 — 공개 릴리스는 흔적 0, 내부 시험 빌드는 화면·실행 파일 각각에 기능이 들어갔는지
#[test]
fn build_script_asserts_artifacts() {
    let script = include_str!("../../scripts/build-app.sh");
    // 내부 시험 빌드 절(`exit 0` 으로 끝난다) 뒤가 공개 빌드 절
    let release = script.split_once("# 공개 릴리스 — cargo 기능 없이").map(|(_, rest)| rest).expect("공개 빌드 절");
    // 컴파일은 서명 키 없이, 묶기·서명만 키와 함께(키를 읽는 줄이 컴파일 뒤·묶기 앞)
    let compiles = ["npx tauri build --no-bundle --target universal-apple-darwin -- --locked\n", "npx tauri build --no-bundle -- --locked\n"]
        .map(|c| release.find(c).expect("공개 빌드는 기능 없이 컴파일만 먼저(Cargo.lock 고정)"));
    let compile = compiles[0].min(compiles[1]);
    let read_key = release.find("TAURI_SIGNING_PRIVATE_KEY=\"$(cat").expect("서명 키 읽기");
    let bundles = ["CI=true npx tauri bundle --bundles app,dmg --target universal-apple-darwin\n", "npx tauri bundle --bundles app\n"]
        .map(|b| release.find(b).expect("묶기·서명"));
    let bundle = bundles[0].min(bundles[1]);
    assert!(compiles[0].max(compiles[1]) < read_key && read_key < bundle, "키는 컴파일이 끝난 뒤에만 읽는다");
    assert!(release[..compile].contains("unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD\n"), "셸에 남은 키도 컴파일 전에 비운다");
    assert!(!release.contains("npx tauri build --bundles"), "키를 쥔 채 컴파일하는 옛 명령이 없다");
    assert!(!release.contains("--features"), "공개 빌드 절에 cargo 기능이 없다");
    assert!(release.contains("python3 scripts/assert-no-dev.py dist \"$BUNDLE/$PRODUCT.app\""), "공개 빌드 뒤 흔적 검사");
    assert!(script.contains("python3 scripts/assert-no-dev.py --expect-dev dist\n") && script.contains("python3 scripts/assert-no-dev.py --expect-dev \"$BUNDLE/$PRODUCT.app\""), "내부 시험 빌드 확인");
    assert!(script.contains("python3 scripts/assert-no-dev.py --expect-p2p \"$BUNDLE/$PRODUCT.app\""), "--p2p 내부 시험 빌드는 직접 연결 기능이 들었는지 본다");
    assert!(!release.contains("p2p"), "공개 빌드 절에는 직접 연결이 없다");
    // 공개 빌드는 홈(레지스트리·rustup)·레포 경로를 바꿔 적고(레포가 뒤 — 뒤의 것이 이긴다) 컴파일하며, 묶은 뒤 실행 파일에 두 경로가 없는지 본다
    let remap = release
        .find("CARGO_ENCODED_RUSTFLAGS=\"--remap-path-prefix=$HOME=/home\"$'\\x1f'\"--remap-path-prefix=$ROOT=/build\"\nexport CARGO_ENCODED_RUSTFLAGS\n")
        .expect("공개 빌드는 경로를 바꿔 적는다");
    let unset_flags = release.find("unset RUSTFLAGS\n").expect("셸의 RUSTFLAGS 를 비운다");
    assert!(unset_flags < remap && remap < compile, "경로 바꿔 적기는 컴파일 전에");
    let paths = release.find("python3 scripts/assert-no-paths.py \"$HOME\" \"$ROOT\" -- \"$BUNDLE/$PRODUCT.app\"").expect("묶은 뒤 경로 검사");
    assert!(bundles[0].max(bundles[1]) < paths, "경로 검사는 묶은 뒤에");
    assert!(release[paths..].contains("lipo -archs"), "universal 묶음은 두 CPU 판이 다 들었는지 본다");
    let after = &release[paths..];
    assert!(after.find("rm -f \"$TGZ\" \"$TGZ.sig\"").is_some_and(|rm| after.find("exit 1").is_some_and(|ex| rm < ex)), "경로가 남으면 묶음을 지우고 멈춘다");
    let dev = script.split_once("# 공개 릴리스 — cargo 기능 없이").map(|(head, _)| head).unwrap();
    assert!(!dev.contains("CARGO_ENCODED_RUSTFLAGS="), "내부 시험 빌드에는 넣지 않는다");
}

fn run_xwin(args: &[&str]) -> (bool, String) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/build-win-xwin.sh");
    let out = Command::new("bash")
        .arg(script)
        .args(args)
        // 셸에 남은 값 — 공개 교차 빌드는 모두 비운다
        .env("AI_INBOX_PERMIT_KEYS_PROD", "dev-1:zvOmUaSmqxwkA0_7P5Iv9A6-_Pd7MfbpgC7z11yaRjc")
        .env("AI_INBOX_PERMIT_KEYS_DEV", "stale-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        .env("AI_INBOX_DEV_SERVER", "1")
        .env("TAURI_SIGNING_PRIVATE_KEY", "not-a-real-key")
        .env("RUSTFLAGS", "--cfg stale")
        .output()
        .expect("bash");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Windows 교차 빌드(맥) — 공개 구성(기능·개발 키·화면 상수 없음), 업데이터 서명 없음(서명은 sign-win.sh), 경로 바꿔 적기, 빌드 뒤 검사
#[test]
fn xwin_build_is_public_and_unsigned() {
    let (ok, out) = run_xwin(&["--dry-run"]);
    assert!(ok, "{out}");
    for want in ["PERMIT_PROD=-", "PERMIT_DEV=-", "FEATURES=-", "DEV_SCREEN=-", "UPDATER_SIGN=no", "PATH_REMAP=yes", "TARGET=x86_64-pc-windows-msvc", "BUNDLES=nsis"] {
        assert!(out.lines().any(|l| l == want), "{want}:\n{out}");
    }
    assert!(out.lines().any(|l| l.starts_with("TAURI_CONFIG=") && l.contains("\"createUpdaterArtifacts\":false")), "업데이터 묶음·서명을 만들지 않는다:\n{out}");
    assert!(!out.contains("not-a-real-key") && !out.contains("stale"), "값을 찍지 않는다");
    let (ok, _) = run_xwin(&["--dev-server", "--dry-run"]);
    assert!(!ok, "모르는 옵션(개발 서버 포함)은 멈춘다 — 이 스크립트에는 내부 시험 빌드가 없다");

    let script = include_str!("../../scripts/build-win-xwin.sh");
    let body = script.split_once("\nset -euo pipefail\n").map(|(_, b)| b).expect("본문");
    assert!(!body.contains("--features") && !body.contains("AI_INBOX_DEV_SERVER=1"), "개발 서버 기능을 켜지 않는다");
    assert!(!body.contains("TAURI_SIGNING_PRIVATE_KEY=") && !body.contains(".ai-inbox/secrets"), "서명 키를 읽지 않는다");
    assert!(body.contains("unset AI_INBOX_PERMIT_KEYS_DEV AI_INBOX_PERMIT_KEYS_PROD AI_INBOX_DEV_SERVER"), "셸에 남은 개발 값을 비운다");
    let remap = body.find("export RUSTFLAGS=\"--remap-path-prefix=$HOME=/home --remap-path-prefix=$SRC=/build\"").expect("경로 바꿔 적기");
    let build = body.find("npx tauri build --ci --runner cargo-xwin --target \"$TARGET_TRIPLE\" --bundles nsis").expect("교차 빌드");
    let no_dev = body.find("assert-no-dev.py\" \"$SRC/dist\" \"$EXE\"").expect("흔적 검사");
    let no_paths = body.find("assert-no-paths.py\" \"$HOME\" \"$SRC\" \"$ROOT\" -- \"$EXE\"").expect("경로 검사");
    let copy = body.find("cp -f \"$SETUP\" \"$OUT/\"").expect("설치 파일 모으기");
    assert!(remap < build && build < no_dev && no_dev < no_paths && no_paths < copy, "바꿔 적고 빌드 → 검사 → 그 뒤에만 out 에 둔다");
    assert!(body.contains("\"$HOME\"/.cache/?*) ;;"), "작업 폴더는 ~/.cache 아래만");
    assert!(body.contains("-lt 8 ]") && body.contains("-ge 10 ]"), "디스크 여유 가드(시작 10GB · 빌드 중 8GB)");
}

/// Windows 설치 파일 서명(맥) — 검사가 서명보다 먼저, 판은 설정에서, 키는 경로·암호는 환경으로만(명령줄 `-p` 없음), 서명 뒤 공개키 검증
#[test]
fn sign_win_checks_before_signing() {
    let script = include_str!("../../scripts/sign-win.sh");
    let body = script.split_once("\nset -euo pipefail\n").map(|(_, b)| b).expect("본문");
    let no_dev = body.find("python3 \"$ROOT/scripts/assert-no-dev.py\"").expect("흔적 검사");
    let no_paths = body.find("python3 \"$ROOT/scripts/assert-no-paths.py\" \"$HOME\" \"$ROOT\"").expect("경로 검사");
    let sign = body.find("signer sign --app-version \"$VERSION\" \"$ASSET\"").expect("판을 묶은 서명");
    let verify = body.find("python3 \"$ROOT/scripts/verify-sig.py\" \"$ASSET\" \"$ASSET.sig\" \"$CONF\"").expect("검증");
    assert!(no_dev < sign && no_paths < sign && sign < verify, "검사 → 서명 → 검증");
    assert!(body.contains("TAURI_SIGNING_PRIVATE_KEY_PATH=\"$KEY_FILE\" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=\"$PW\""), "키는 경로로 · 암호는 환경으로");
    assert!(body.contains("SECRETS=\"${AI_INBOX_SECRETS_DIR:-$HOME/.ai-inbox/secrets}\""), "build-app.sh 와 같은 비밀 폴더");
    let code: String = body.lines().filter(|l| !l.trim_start().starts_with('#')).map(|l| format!("{l}\n")).collect();
    for bad in ["sign -p", "-p \"$PW", "--password", "--private-key", " -k ", "echo \"$PW", "printf '%s' \"$PW", "set -x"] {
        assert!(!code.contains(bad), "암호·키를 명령줄·출력에 두지 않는다: {bad}");
    }
    let drop = body.find("drop_asset() { rm -f \"$ASSET.sig\";").expect("사본·서명 지우기");
    let first_drop = body[drop..].find("\ndrop_asset\n").map(|i| drop + i).expect("지난 사본·서명을 먼저 지운다");
    assert!(first_drop < no_dev, "검사·서명 전에 지난 사본·서명부터 지운다(멈추면 아무것도 남지 않게)");
    assert!(body.contains("\"$TAURI\" signer sign") && body.contains("TAURI=\"$ROOT/node_modules/.bin/tauri\""), "npx 가 아닌 레포의 tauri CLI(없으면 멈춤)");
}

/// 업데이터 서명 키는 맥에만 — 어떤 워크플로도 그 비밀값을 쓰지 않는다. 릴리스 워크플로는 수동 실행만 남기고 잡이 돌지 않으며
/// (과금 러너를 잡지 않는다) 빌드·서명·업로드를 하지 않는다. 시험 빌드 워크플로는 업데이터 서명 없이
#[test]
fn no_workflow_holds_the_signing_key() {
    let wf = include_str!("../../.github/workflows/release.yml");
    let tb = include_str!("../../.github/workflows/test-build.yml");
    let ci = include_str!("../../.github/workflows/ci.yml");
    for (name, text) in [("release.yml", wf), ("test-build.yml", tb), ("ci.yml", ci)] {
        assert!(!text.contains("SIGNING") && !text.contains("secrets.TAURI"), "{name} 에 업데이터 서명 키가 없다");
    }
    let on = wf.split_once("\non:\n").map(|(_, rest)| rest.split_once("\n\n").map_or(rest, |(o, _)| o)).expect("on:");
    assert_eq!(on.trim(), "workflow_dispatch:", "수동 실행만 — 태그 푸시가 러너를 띄우지 않는다");
    for gone in ["secrets.", "macos-", "windows-", "tauri build", "tauri bundle", "gh release create \"$TAG\"", "upload-artifact", "environment: release"] {
        assert!(!wf.lines().filter(|l| !l.trim_start().starts_with('#')).any(|l| l.contains(gone)), "release.yml 잡에 {gone} 이 남았다");
    }
    let jobs = wf.lines().filter(|l| l.starts_with("    runs-on:")).count();
    let off = wf.lines().filter(|l| *l == "    if: ${{ false }}").count();
    assert!(jobs >= 1 && jobs == off, "모든 잡이 돌지 않는다(if: false): 잡 {jobs} · 꺼짐 {off}");
    assert!(wf.contains("permissions: {}"), "토큰 권한 없음");
    assert!(tb.contains("npx tauri build --ci --no-sign"), "시험 빌드는 업데이터 서명 없이");
}

/// 푸시·PR·태그가 어떤 러너도 띄우지 않는다(러너 분은 과금된다) — 저장소의 워크플로 전부가 수동 실행만 남기고 모든 잡이 `if: false`.
/// 시험·빌드는 로컬 릴리스 절차에서 맥으로 돈다. 새 워크플로를 더해도 이 시험이 같은 조건을 본다(폴더를 읽는다)
#[test]
fn no_workflow_starts_a_runner() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows");
    let mut seen = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("워크플로 폴더") {
        let path = entry.expect("항목").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        if !(name.ends_with(".yml") || name.ends_with(".yaml")) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("워크플로 읽기").replace("\r\n", "\n");
        let on = text
            .split_once("\non:\n")
            .map(|(_, rest)| rest.split_once("\n\n").map_or(rest, |(o, _)| o))
            .unwrap_or_else(|| panic!("{name}: on:"));
        assert_eq!(on.trim(), "workflow_dispatch:", "{name}: 수동 실행만 — 푸시·PR·태그가 러너를 띄우지 않는다");
        let jobs = text.lines().filter(|l| l.starts_with("    runs-on:")).count();
        let off = text.lines().filter(|l| *l == "    if: ${{ false }}").count();
        assert!(jobs >= 1 && jobs == off, "{name}: 모든 잡이 돌지 않는다(if: false): 잡 {jobs} · 꺼짐 {off}");
        seen.push(name);
    }
    for want in ["ci.yml", "release.yml", "test-build.yml"] {
        assert!(seen.iter().any(|s| s == want), "{want} 를 읽었다(본 것: {seen:?})");
    }
}

/// 로컬 릴리스 절차 — 릴리스 워크플로 머리말이 순서를 적고, 그 스크립트가 모두 있다. 본문은 README 없이 읽히게(release-notes.py),
/// 빌드 출처 증명은 만들지도 안내하지도 않는다
#[test]
fn local_release_procedure_is_scripted() {
    let wf = include_str!("../../.github/workflows/release.yml");
    let steps = [
        "scripts/build-app.sh --universal",
        "scripts/build-win-xwin.sh",
        "scripts/sign-win.sh",
        "scripts/gen-third-party.py",
        "scripts/make-latest.py",
        "scripts/release-notes.py",
        "gh release create <태그> --draft",
    ];
    let at: Vec<usize> = steps.iter().map(|s| wf.find(s).unwrap_or_else(|| panic!("release.yml 머리말에 {s}"))).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "절차 순서: {steps:?}");
    // 스크립트가 실제로 있다(없으면 컴파일이 멈춘다)
    for script in [
        include_str!("../../scripts/build-app.sh"),
        include_str!("../../scripts/build-win-xwin.sh"),
        include_str!("../../scripts/sign-win.sh"),
        include_str!("../../scripts/gen-third-party.py"),
        include_str!("../../scripts/make-latest.py"),
        include_str!("../../scripts/release-notes.py"),
    ] {
        assert!(script.len() > 100);
    }
    // latest.json 은 make-latest.py 하나가 짓는다(서명 검증 · 서명된 판 = 태그 판 · 맥 묶음 universal) — 워크플로에 인라인 생성기가 남지 않는다
    let ml = include_str!("../../scripts/make-latest.py");
    for want in ["\"darwin-aarch64\": mac_entry, \"darwin-x86_64\": mac_entry, \"windows-x86_64\": win_entry", "signed_version(trusted)", "CPU_X86_64, CPU_ARM64", "준비 중"] {
        assert!(ml.contains(want), "make-latest.py: {want}");
    }
    assert!(!wf.contains("python3 - <<") && !wf.contains("latest.json\", \"w\""), "워크플로에 인라인 latest.json 생성기가 없다");
    for gone in ["attest-build-provenance", "attestation verify", "attestations: write", "id-token: write", "README 를 보세요"] {
        assert!(!wf.contains(gone), "{gone} 이 남았다");
    }
}

#[test]
fn unknown_option_stops_the_build() {
    let (ok, _) = run(&["--dev-permitt", "--dry-run"]);
    assert!(!ok, "모르는 옵션은 멈춘다(오타로 공개 빌드가 되지 않게)");
}
