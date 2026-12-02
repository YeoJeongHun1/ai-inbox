// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `ai-inbox hook` — Claude Code 훅이 부른다. Tauri 를 띄우지 않고 바로 끝난다.
    match std::env::args().nth(1).as_deref() {
        Some("hook") => ai_inbox_lib::hook::run(),
        // Claude Code 가 띄우는 채널(MCP stdio) 서버 — 폰 답을 실행 중인 세션에 넣는다
        Some("channel") => ai_inbox_lib::channel::run(),
        // Claude Code 가 띄우는 MCP 도구 서버(사용자 범위 등록 `conoti-ai`) — 이미지 생성을 앱을 거쳐 Codex 에 맡긴다(mcp.rs · image_job.rs)
        Some("mcp") => ai_inbox_lib::mcp::run(),
        // 실행 중인 세션에 말을 넣는 대기 훅(asyncRewake) — 종료 코드 2 가 세션을 깨운다
        Some("wake") => std::process::exit(ai_inbox_lib::wake::run()),
        // 허용 확인·질문 창을 앱에서 답하게 하는 PermissionRequest 훅 — 답이 없으면 아무것도 출력하지 않아 기존 창이 그대로 뜬다
        Some("permit") => std::process::exit(ai_inbox_lib::prompt_hook::run()),
        Some("install-hooks") => {
            let r = ai_inbox_lib::install::install();
            let ok = r.is_ok();
            print_status(r);
            if ok {
                // 쓴 직후의 변경은 새 훅을 부르지 않는다 — 한 번 더(수정 시각만) 알려 실행 중인 세션들이 대기 훅을 띄우게
                std::thread::sleep(std::time::Duration::from_secs(2));
                ai_inbox_lib::install::rearm_after_write();
            }
        }
        // 개명 이행 M2 만 — Windows 설치기가 설치 끝에 부른다(windows/hooks.nsh). 쓸 수 없는 실행 파일을 가리키는 우리 훅의 경로만 지금
        // 실행 파일로 바꾸고 줄은 더하지 않는다(앱 첫 실행의 rename::startup_fixes 와 같은 함수). 바꿨으면 실행 중인 세션이 다시 읽게 한 번 더
        Some("repoint-hooks") => {
            let r = ai_inbox_lib::install::repoint_if_missing().and_then(|moved| {
                if moved {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    ai_inbox_lib::install::rearm_after_write();
                }
                ai_inbox_lib::install::status()
            });
            print_status(r);
        }
        Some("uninstall-hooks") => print_status(ai_inbox_lib::install::uninstall()),
        // Windows 제거기가 **사용자가 연 제거에서만** 부른다(windows/hooks.nsh NSIS_HOOK_PREUNINSTALL — 업데이트·재설치 중의 제거기는 부르지 않는다).
        // 이 설치본과 이미 쓸 수 없는 실행 파일을 가리키는 우리 훅 줄만 뺀다(다른 위치의 살아 있는 사본 줄·다른 도구의 훅은 그대로)
        Some("uninstall-own-hooks") => print_status(ai_inbox_lib::install::uninstall_own().and_then(|_| ai_inbox_lib::install::status())),
        Some("hook-status") => print_status(ai_inbox_lib::install::status()),
        // 사용자가 자기 Claude Code 상태줄에 이어 준 명령 — stdin JSON 의 `rate_limits` 숫자만 데이터 폴더에 남긴다. 출력 없음 · 늘 0(usage.rs)
        Some("usage-tap") => std::process::exit(ai_inbox_lib::usage::tap_main()),
        // Claude Code·Codex 세션 스킬(`conoti-sessions`)이 부르는 명령 — 목록·정리·되돌리기·폰 화면 옮기기(session_cli.rs). Tauri 를 띄우지 않는다
        Some("session") => {
            // 진단용: ingest-once 처럼 AI_INBOX_DATA_DIR 로 데이터 폴더 사본에서 돌릴 수 있다 — 공개 빌드에서도 받는다(앱 본체는 개발 빌드만, paths.rs)
            if let Ok(dir) = std::env::var("AI_INBOX_DATA_DIR") {
                if !dir.trim().is_empty() {
                    ai_inbox_lib::set_data_dir_override(dir.into());
                }
            }
            let args: Vec<String> = std::env::args().skip(2).collect();
            std::process::exit(ai_inbox_lib::session_cli::run(&args))
        }
        // 스킬 묶음(설정 › 스킬 탭)을 터미널에서 — list · apply <이름> · remove <이름>(skill_pack.rs). Tauri 를 띄우지 않는다
        Some("skill-pack") => {
            if let Ok(dir) = std::env::var("AI_INBOX_DATA_DIR") {
                if !dir.trim().is_empty() {
                    ai_inbox_lib::set_data_dir_override(dir.into());
                }
            }
            let args: Vec<String> = std::env::args().skip(2).collect();
            std::process::exit(ai_inbox_lib::skill_pack::cli(&args))
        }
        // macOS 앱 폴더 이름을 바꾼 앱이 띄우는 다시 띄우기 도우미(rename.rs M7) — 새 프로세스가 뜨는지 확인하고, 안 뜨면 이름을 되돌린다
        #[cfg(target_os = "macos")]
        Some(ai_inbox_lib::rename::RELAUNCH_CMD) => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            std::process::exit(ai_inbox_lib::rename::relaunch_main(&args))
        }
        Some("ingest-once") => {
            // 진단용: AI_INBOX_DATA_DIR 로 실제 데이터 폴더를 건드리지 않고 돌릴 수 있다 — 공개 빌드에서도 받는다(앱 본체는 개발 빌드만, paths.rs)
            if let Ok(dir) = std::env::var("AI_INBOX_DATA_DIR") {
                if !dir.trim().is_empty() {
                    ai_inbox_lib::set_data_dir_override(dir.into());
                }
            }
            ai_inbox_lib::ingest_once()
        }
        _ => ai_inbox_lib::run(),
    }
}

fn print_status(r: Result<ai_inbox_lib::install::HookStatus, String>) {
    match r {
        Ok(s) => println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default()),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
