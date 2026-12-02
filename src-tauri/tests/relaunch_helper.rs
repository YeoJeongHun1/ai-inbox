//! 개명 이행 M7 — 앱 폴더 이름을 바꾼 앱이 띄우는 다시 띄우기 도우미(`ai-inbox relaunch-bundle`)를 **실제 실행 파일**로 돌려 본다.
//! 없는 번들 경로라 아무것도 열리거나 이름이 바뀌지 않고, 데이터 폴더도 건드리지 않는다(되돌리기에 실패하면 표식을 쓰지 않는다).

#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ai_inbox_lib::rename::{relaunch_ready, RELAUNCH_CMD};

#[test]
fn helper_says_ready_then_waits_for_the_old_process_and_gives_up_on_a_missing_bundle() {
    let dir = std::env::temp_dir().join(format!("aiinbox-relaunch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 이름을 바꾼 앞 프로세스 대신 — 3초 뒤 끝난다
    let mut old = Command::new("/bin/sleep").arg("3").spawn().unwrap();
    let pid = old.id();
    let t = Instant::now();
    let mut helper = Command::new(env!("CARGO_BIN_EXE_ai-inbox"))
        .arg(RELAUNCH_CMD)
        .arg(pid.to_string())
        .arg(dir.join("새 이름.app"))
        .arg(dir.join("옛 이름.app"))
        .arg("0.0.0-test")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(helper.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert!(relaunch_ready(&line), "준비 신호를 먼저: {line:?}");
    assert!(old.try_wait().unwrap().is_none(), "준비 신호는 앞 프로세스가 끝나기를 기다리기 전에(앞 프로세스는 이 신호를 받아야 끝난다)");
    // 앞 프로세스가 끝나면 바로 거둔다 — 안 거두면 좀비라 살아 있는 것으로 보인다(실제 앱은 launchd 가 거둔다)
    let reaper = std::thread::spawn(move || old.wait());
    let status = helper.wait().unwrap();
    let _ = reaper.join();
    // 새 번들을 세 번 열지 못하고(없음) 되돌리기도 못한다(옛 이름으로 바꿀 것이 없다) → 4
    assert_eq!(status.code(), Some(4), "{status:?}");
    assert!(t.elapsed() >= Duration::from_millis(4500), "앞 프로세스(3초)를 기다리고 1초 간격으로 다시 열어 본다: {:?}", t.elapsed());
    assert!(!dir.join("옛 이름.app").exists() && !dir.join("새 이름.app").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn helper_refuses_bad_arguments() {
    let st = Command::new(env!("CARGO_BIN_EXE_ai-inbox")).arg(RELAUNCH_CMD).arg("not-a-pid").stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
    assert_eq!(st.code(), Some(2));
}
