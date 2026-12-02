//! 제품 이름·법인 표기 — 한 곳에서 정하고, 설정 파일들이 이 값과 같은지 시험이 대조한다.
//!
//! - 화면·알림 문구는 글자 그대로 "Conoti AI" 를 쓴다(`&'static str` 상수에 끼울 수 없어서). 남은 옛 이름은
//!   `scripts/name-audit.py` 가 허용 목록으로 걸러 낸다.
//! - **유지하는 이름**(바꾸면 기존 설치본·폰·훅이 끊긴다): identifier `com.yeojeonghun.ai-inbox`(데이터 폴더·단일 실행·알림 권한),
//!   실행 파일 `ai-inbox(.exe)`(훅 명령·채널 등록·자동 시작 경로), 채널 서버 이름 `ai-inbox`, 환경변수 `AI_INBOX_*`,
//!   localStorage 키 `ai-inbox.*`, 업데이터 공개키, 프로토콜 문자열(`conoti-ai-relay/1` 등).

/// 정식 제품 이름(데스크톱 전용 앱). `tauri.conf.json` 의 `productName`·창 제목·`index.html` 제목과 같아야 한다
pub const PRODUCT: &str = "Conoti AI";
/// 0.11 이하의 이름. 읽기 호환(세션 머리말·자동 시작 항목·macOS 번들 폴더 이름)에만 쓴다 — 새로 쓰지 않는다
pub const LEGACY_PRODUCT: &str = "AI Inbox";
/// 저작권자·게시자(법인). 바꿀 때는 이 값과 함께 `LICENSE` 첫 저작권 줄,
/// `tauri.conf.json` 의 `bundle.copyright`·`bundle.publisher`, `Cargo.toml` 의 `authors` 를 같이 바꾼다(아래 시험이 넷을 대조한다).
/// `bundle.publisher` 는 Windows 설치 기록(`Software\<게시자>\<제품>`)의 키 이름이기도 하다 — 바꾸면 다음 업데이트가
/// 옛 키를 못 찾아 기본 설치 폴더로 간다(currentUser 설치는 같은 폴더라 문제는 없다)
pub const HOLDER: &str = "ELD";
/// 새 빌드가 업데이트를 묻는 곳 — 공개 릴리스 전용 저장소(소스 없음). 옛 판(≤0.10.1)은 옛 저장소 주소를 쓰고, 그 저장소의
/// 마지막 브리지 릴리스가 이 저장소의 설치 파일을 가리킨다(`docs/RELEASE-BRIDGE.md`)
pub const UPDATE_ENDPOINT: &str = "https://github.com/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json";
/// 옛 판에 박혀 있는 업데이트 주소(브리지 릴리스를 둘 곳)
pub const LEGACY_UPDATE_ENDPOINT: &str = "https://github.com/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const CONF: &str = include_str!("../tauri.conf.json");
    const LICENSE: &str = include_str!("../../LICENSE");
    const INDEX_HTML: &str = include_str!("../../index.html");
    /// 0.8.0·0.10.1·0.12.0 이 같은 키 — 옛 설치본이 새 판 서명을 이 키로 검증한다(바꾸면 옛 설치본이 업데이트를 못 받는다)
    const UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNFMTI5NEUxMjVGNzc3NUMKUldSY2QvY2w0WlFTUHIwM1FrVzBtekhqWkg5ZFpGUERhWkNOeWdqM3RHVGh5ZTJQckNRZVcyV3IK";

    fn conf() -> Value {
        serde_json::from_str(CONF).unwrap()
    }

    #[test]
    fn product_name_is_the_same_everywhere() {
        let c = conf();
        assert_eq!(c["productName"], PRODUCT);
        assert_eq!(c["app"]["windows"][0]["title"], PRODUCT, "창 제목");
        assert!(INDEX_HTML.contains(&format!("<title>{PRODUCT}</title>")), "index.html 제목");
        assert!(env!("CARGO_PKG_DESCRIPTION").starts_with(PRODUCT));
    }

    #[test]
    fn kept_names_do_not_move() {
        let c = conf();
        assert_eq!(c["identifier"], crate::paths::IDENTIFIER, "identifier 는 영구 유지(데이터 폴더·단일 실행·알림 권한)");
        assert_eq!(c["mainBinaryName"], "ai-inbox", "실행 파일 이름은 영구 유지(훅·채널·자동 시작 경로)");
        assert_eq!(env!("CARGO_PKG_NAME"), "ai-inbox");
        assert_eq!(c["plugins"]["updater"]["pubkey"], UPDATER_PUBKEY, "업데이터 공개키는 영구 유지");
        // MSI 기본 upgradeCode 는 제품 이름에서 나온다(uuid5(DNS, "<productName>.exe.app.x64")) — 옛 이름의 값으로 고정해야 같은 앱으로 본다
        assert_eq!(c["bundle"]["windows"]["wix"]["upgradeCode"], "20d36e31-1382-5d98-930f-a93305b58045");
    }

    #[test]
    fn update_endpoint_is_the_release_repo() {
        let c = conf();
        assert_eq!(c["plugins"]["updater"]["endpoints"], serde_json::json!([UPDATE_ENDPOINT]));
        assert_ne!(UPDATE_ENDPOINT, LEGACY_UPDATE_ENDPOINT);
        assert_eq!(c["version"], env!("CARGO_PKG_VERSION"), "tauri.conf.json 과 Cargo.toml 버전");
    }

    /// Windows 설치기 훅(개명 이행 M8) — makensis 없이 볼 수 있는 것만: 설정이 가리키는 파일, 옛 이름·옛 게시자 값, 옛 제거기를
    /// 업데이트 모드로 돌리는지, **데이터 폴더를 지우는 명령이 없는지**(옛 판과 같이 쓴다). 문법은 makensis 로 따로 확인한다
    #[test]
    fn windows_installer_hook_migrates_without_touching_data() {
        let c = conf();
        assert_eq!(c["bundle"]["windows"]["nsis"]["installerHooks"], "./windows/hooks.nsh");
        let hook = include_str!("../windows/hooks.nsh");
        assert!(hook.contains("!macro NSIS_HOOK_POSTINSTALL"));
        assert!(hook.contains(&format!("!define CONOTI_LEGACY_PRODUCTNAME \"{LEGACY_PRODUCT}\"")));
        // 게시자를 정하지 않았던 옛 판의 게시자 = identifier 의 둘째 마디(tauri-bundler 기본값)
        let legacy_manufacturer = crate::paths::IDENTIFIER.split('.').nth(1).unwrap();
        assert!(hook.contains(&format!("!define CONOTI_LEGACY_MANUFACTURER \"{legacy_manufacturer}\"")));
        assert!(hook.contains(&format!("Uninstall\\{LEGACY_PRODUCT}\"")) && hook.contains(&format!("Software\\{legacy_manufacturer}\\{LEGACY_PRODUCT}\"")));
        assert!(hook.contains("/S /UPDATE _?=$R1"), "옛 제거기는 업데이트 모드로(앱 데이터·Run 값·바로가기 보존)");
        let code: String = hook.lines().filter(|l| !l.trim_start().starts_with(';')).collect::<Vec<_>>().join("\n");
        for bad in ["RmDir /r", "RMDir /r", "BUNDLEID", "APPDATA", crate::paths::IDENTIFIER, "Delete \"$R1\\*"] {
            assert!(!code.contains(bad), "데이터를 지울 수 있는 명령: {bad}");
        }
        assert!(!code.contains("Function "), "템플릿 정의보다 먼저 읽히는 파일 — 함수를 두지 않는다");
    }

    /// 0.12.0 Windows 점검(훅 경로 이행): 설치기가 끝에 새 실행 파일의 훅 이행(M2) 하위 명령을 **옛 설치 정리 조건 밖에서** 부른다 — 앱이 다시 뜨지 않는
    /// 설치에서도 훅이 새 경로로. 그 하위 명령은 main.rs 에 있고(목록 대조는 rename 시험), 종료 코드는 설치를 막지 않는다
    #[test]
    fn windows_installer_hook_repoints_the_hooks_at_the_end() {
        let hook = include_str!("../windows/hooks.nsh");
        let lines: Vec<&str> = hook.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(';')).collect();
        let call = format!(r#"ExecWait '"$INSTDIR\${{MAINBINARYNAME}}.exe" {}' $R3"#, crate::rename::REPOINT_CMD);
        let at = lines.iter().position(|l| *l == call).unwrap_or_else(|| panic!("없음: {call}"));
        assert_eq!(lines.iter().filter(|l| l.contains(crate::rename::REPOINT_CMD)).count(), 1, "한 번만");
        // 옛 설치 조건(${If} … ${EndIf} 세 겹)을 모두 닫은 뒤 — 매크로의 맨 바깥
        let depth = lines[..at].iter().fold(0i32, |d, l| if l.starts_with("${If}") || l.starts_with("${IfNot}") { d + 1 } else if *l == "${EndIf}" { d - 1 } else { d });
        assert_eq!(depth, 0, "옛 설치가 있을 때만 돈다");
        let stop = lines.iter().position(|l| *l == "!macroend").unwrap();
        assert!(at < stop && lines[at + 1..stop].iter().all(|l| l.starts_with("Pop ") || *l == "ClearErrors"), "끝에서, 결과를 보지 않고");
        assert!(crate::rename::CLI_SUBCOMMANDS.contains(&crate::rename::REPOINT_CMD));
        assert!(include_str!("main.rs").contains(&format!("Some(\"{}\") =>", crate::rename::REPOINT_CMD)));
    }

    /// 0.12.1 — 제거기는 **사용자가 연 제거에서만** settings.json 의 우리 훅 줄을 뺀다(하위 명령 `uninstall-own-hooks`). 업데이트(`/UPDATE`)와
    /// 설치기가 업그레이드·재설치 중에 부른 제거기(늘 `_?=<설치 폴더>` — 설치 폴더 안에서 돈다: 제거기 옆에 실행 파일이 있다)는 부르지 않고,
    /// 실행 중인 앱을 끝낸 **뒤**(끝내기를 거절하면 제거가 멈추고 훅도 그대로), 종료 코드는 보지 않는다. 이 구분은 NSIS 템플릿이 제거기를
    /// `_?=` 를 붙여 부른다는 사실(Tauri CLI 2.11.5 의 installer.nsi PageLeaveReinstall)에 기댄다 — 템플릿은 CLI 에 들어 있어 CLI 판이 바뀌면
    /// 이 시험이 멈춘다(그 판의 템플릿에서 `reinst_uninstall` 이 여전히 `_?=` 를 붙이는지 본 뒤 판을 고친다)
    #[test]
    fn windows_uninstaller_removes_the_hooks_only_when_the_user_uninstalls() {
        let hook = include_str!("../windows/hooks.nsh");
        let lines: Vec<&str> = hook.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(';')).collect();
        let start = lines.iter().position(|l| *l == "!macro NSIS_HOOK_PREUNINSTALL").expect("제거 전 매크로");
        let stop = start + lines[start..].iter().position(|l| *l == "!macroend").unwrap();
        let body = &lines[start + 1..stop];
        let cmd = crate::rename::UNINSTALL_OWN_CMD;
        let call = format!(r#"ExecWait '"$INSTDIR\${{MAINBINARYNAME}}.exe" {cmd}' $R0"#);
        let at = body.iter().position(|l| *l == call).unwrap_or_else(|| panic!("없음: {call}"));
        assert_eq!(lines.iter().filter(|l| l.contains(cmd)).count(), 1, "제거 매크로에서 한 번만");
        // 세 조건을 모두 본 안쪽에서만
        let cond = &body[..at];
        let opened = cond.iter().position(|l| *l == "${If} $UpdateMode <> 1").expect("업데이트가 아닐 때만");
        assert_eq!(cond[opened + 1], r#"${AndIfNot} ${FileExists} "$EXEDIR\${MAINBINARYNAME}.exe""#, "제거기 옆에 실행 파일이 없을 때(사용자가 연 제거)만");
        assert_eq!(cond[opened + 2], r#"${AndIf} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe""#);
        let kill = cond.iter().position(|l| l.starts_with("!insertmacro CheckIfAppIsRunning")).expect("앱을 먼저 끝낸다");
        assert!(opened + 2 < kill, "조건 안에서 앱을 끝낸 뒤 훅을 뺀다");
        assert!(body[at + 1..].iter().position(|l| *l == "${EndIf}").is_some_and(|e| body[at + 1..at + 1 + e].iter().all(|l| *l == "ClearErrors")), "결과를 보지 않는다");
        assert_eq!(&body[..5], &["Push $0", "Push $R0", "Push $R1", "Push $R2", "Push $R3"]);
        assert_eq!(&body[body.len() - 5..], &["Pop $R3", "Pop $R2", "Pop $R1", "Pop $R0", "Pop $0"]);
        assert!(crate::rename::CLI_SUBCOMMANDS.contains(&cmd));
        assert!(include_str!("main.rs").contains(&format!("Some(\"{cmd}\") =>")));
        assert!(include_str!("main.rs").contains("install::uninstall_own()"));
        // 데이터 폴더·다른 파일을 지우는 명령이 없다
        for bad in ["RmDir", "RMDir", "Delete ", "DeleteReg", "uninstall-hooks'"] {
            assert!(!body.iter().any(|l| l.contains(bad)), "제거 매크로에 {bad}");
        }
        let lock: serde_json::Value = serde_json::from_str(include_str!("../../package-lock.json")).unwrap();
        assert_eq!(
            lock["packages"]["node_modules/@tauri-apps/cli"]["version"], "2.11.5",
            "NSIS 템플릿(CLI 에 든 installer.nsi)이 바뀌었다 — 설치기가 제거기를 여전히 `_?=` 로 부르는지 확인하고 판을 고친다"
        );
    }

    /// 옛 제거기의 종료 코드를 보고, 실패하면(실행 중인 옛 프로세스를 못 끔 등) 제거기·폴더·옛 설치 기록을 **지우지 않고**
    /// 사용자에게 알린 뒤 계속한다 — 예전엔 실패해도 uninstall.exe 를 지워 프로그램 목록 항목만 남고 제거할 길이 사라졌다.
    /// 알림은 조용한 설치(/S)에서 막지 않게 `/SD IDOK`. 문법은 makensis 로 따로 본다(보고서)
    #[test]
    fn windows_installer_hook_keeps_the_old_install_when_its_uninstaller_fails() {
        let hook = include_str!("../windows/hooks.nsh");
        let lines: Vec<&str> = hook.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(';')).collect();
        let at = |needle: &str| lines.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("없음: {needle}"));
        let exec = at(r#"ExecWait '"$R1\uninstall.exe" /S /UPDATE _?=$R1' $R3"#);
        let ok = at("${If} $R3 == 0");
        let fail = ok + lines[ok..].iter().position(|l| *l == "${Else}").expect("실패 분기");
        let end = fail + lines[fail..].iter().position(|l| *l == "${EndIf}").unwrap();
        assert!(exec < ok, "종료 코드를 받은 뒤에 판단");
        assert!(lines[exec..ok].iter().any(|l| l.contains("${Errors}")), "실행조차 못 한 경우(오류 표시)도 실패로");
        let success = &lines[ok..fail];
        for must in [r#"Delete "$R1\uninstall.exe""#, r#"RMDir "$R1""#, r#"DeleteRegKey HKCU "${CONOTI_LEGACY_MANUPRODUCTKEY}""#] {
            assert!(success.iter().any(|l| l.contains(must)), "성공 분기에만: {must}");
            assert_eq!(lines.iter().filter(|l| l.contains(must)).count(), 1, "성공 분기 밖에서도 지운다: {must}");
        }
        let failure = &lines[fail..end];
        assert!(!failure.iter().any(|l| l.starts_with("Delete") || l.starts_with("RMDir") || l.starts_with("DeleteRegKey")), "실패면 아무것도 지우지 않는다");
        assert!(failure.iter().any(|l| l.starts_with("MessageBox") && l.ends_with("/SD IDOK")), "사용자 안내(조용한 설치에서는 막지 않음)");
        // 쓰는 $R 레지스터를 매크로 앞뒤에서 모두 돌려 놓는다(템플릿 매크로와 섞이지 않게)
        let start = at("!macro NSIS_HOOK_POSTINSTALL");
        let stop = at("!macroend");
        assert_eq!(&lines[start + 1..start + 5], &["Push $R0", "Push $R1", "Push $R2", "Push $R3"]);
        assert_eq!(&lines[stop - 4..stop], &["Pop $R3", "Pop $R2", "Pop $R1", "Pop $R0"]);
    }

    #[test]
    fn holder_is_written_the_same_in_every_file() {
        let c = conf();
        assert_eq!(c["bundle"]["copyright"], format!("© 2026 {HOLDER}"));
        assert_eq!(c["bundle"]["publisher"], HOLDER);
        assert_eq!(env!("CARGO_PKG_AUTHORS"), HOLDER);
        assert!(LICENSE.lines().any(|l| l == format!("Copyright (c) 2026 {HOLDER}")), "LICENSE 저작권 줄");
        for text in [CONF, LICENSE] {
            assert!(!text.contains("YeoJeongHun\""), "개인 이름 표기가 남았다");
            assert!(!text.contains("2026 YeoJeongHun"), "개인 이름 표기가 남았다");
        }
    }

    /// 0.12.0 부터 MIT 가 아니라 ELD 이용 조건 — Cargo `license-file`·package.json 이 레포 루트 `LICENSE`(요약)를 가리키고,
    /// LICENSE 는 전문(릴리스 저장소 루트의 TERMS.md)·오픈소스 고지 파일·0.10.1 까지의 MIT 배포분을 안내한다
    #[test]
    fn license_fields_point_to_the_terms() {
        assert_eq!(env!("CARGO_PKG_LICENSE"), "", "SPDX 식별자(MIT 등) 대신 license-file");
        assert_eq!(env!("CARGO_PKG_LICENSE_FILE"), "../LICENSE");
        let pkg: Value = serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(pkg["license"], "SEE LICENSE IN LICENSE");
        assert!(!LICENSE.starts_with("MIT License"), "MIT 본문이 남았다");
        let repo = UPDATE_ENDPOINT.split_once("/releases/").expect("업데이트 주소").0;
        let terms = format!("{repo}/blob/main/TERMS.md");
        for must in [terms.as_str(), "THIRD-PARTY-NOTICES.md", "0.10.1", "MIT 라이선스"] {
            assert!(LICENSE.contains(must), "LICENSE 에 {must}");
        }
    }
}
