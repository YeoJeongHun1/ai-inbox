//! 개명 이행 M1 — 0.11 이하가 켜 둔 옛 이름 로그인 항목(`~/Library/LaunchAgents/AI Inbox.plist`)을 새 판이 새 이름(`Conoti AI.plist`)으로
//! 옮기는지, **가짜 HOME** 에서 실제 자동 시작 라이브러리(auto-launch 0.5 — 플러그인이 쓰는 것)로 확인한다. 진짜 로그인 항목은 건드리지 않는다.
//! HOME 을 바꾸므로 다른 시험과 섞이지 않게 파일(= 프로세스)을 따로 둔다.

#![cfg(target_os = "macos")]

use ai_inbox_lib::brand::{LEGACY_PRODUCT, PRODUCT};
use ai_inbox_lib::rename::{mac_off, migrate_autostart_mac, plist_program, Autostart, MAC_REQUIRES_APPROVAL};
use auto_launch::AutoLaunchBuilder;

#[test]
fn old_login_item_moves_to_the_new_name_and_the_toggle_sees_it() {
    let home = std::env::temp_dir().join(format!("aiinbox-renamehome-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("Library")).unwrap();
    std::env::set_var("HOME", &home);
    let exe = env!("CARGO_BIN_EXE_ai-inbox");
    let agent = |name: &str| AutoLaunchBuilder::new().set_app_name(name).set_app_path(exe).set_use_launch_agent(true).build().unwrap();
    let (old, new) = (agent(LEGACY_PRODUCT), agent(PRODUCT));

    // 0.10.1 이 켜 둔 옛 이름 항목
    old.enable().unwrap();
    assert!(old.is_enabled().unwrap() && !new.is_enabled().unwrap());

    // 새 판 첫 실행 — 플러그인(새 이름)으로 켜고 옛 것을 지운다(로그인 항목에서 켜 둔 상태 — 상태 "켜짐")
    let dir = home.join("Library/LaunchAgents");
    let on = |_: &std::path::Path, text: &str| mac_off(text, Some(1));
    assert_eq!(migrate_autostart_mac(&dir, on, || new.enable().map_err(|e| e.to_string())), Ok(Autostart::Moved));
    assert!(!old.is_enabled().unwrap(), "옛 항목이 남으면 설정에서 끌 수 없다");
    assert!(new.is_enabled().unwrap(), "설정의 토글(새 이름)이 켜짐으로 보여야 한다");
    let body = std::fs::read_to_string(dir.join(format!("{PRODUCT}.plist"))).unwrap();
    assert_eq!(plist_program(&body).as_deref(), Some(exe));
    assert!(body.contains("RunAtLoad"), "{body}");

    // 다시 돌아도 그대로(살아 있는 경로)
    assert_eq!(migrate_autostart_mac(&dir, on, || panic!("다시 켜지 않는다")), Ok(Autostart::Unchanged));
    // 설정에서 끄면 새 항목만 지워진다
    new.disable().unwrap();
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "LaunchAgents 에 남은 항목이 없어야 한다");

    // 0.12.1 — 0.10.1 이 켰지만 사용자가 시스템 설정 → 로그인 항목에서 꺼 둔 옛 항목(상태 "승인 필요"): 새 판 첫 실행 뒤에도 꺼짐 —
    // 새 이름 항목을 만들지 않고 옛 것만 지운다. 설정의 토글(새 이름)도 꺼짐으로 보인다
    old.enable().unwrap();
    let off = |_: &std::path::Path, text: &str| mac_off(text, Some(MAC_REQUIRES_APPROVAL));
    assert_eq!(migrate_autostart_mac(&dir, off, || new.enable().map_err(|e| e.to_string())), Ok(Autostart::Moved));
    assert!(!old.is_enabled().unwrap() && !new.is_enabled().unwrap(), "꺼 둔 선택이 켜짐으로 바뀌었다");
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "새 이름 항목이 생겼다");
    let _ = std::fs::remove_dir_all(&home);
}
