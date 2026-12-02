use rusqlite::Connection;

use super::*;

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::migrate(&c).unwrap();
    c
}

fn put(c: &Connection, k: &str, v: &str) {
    db::set_meta(c, &format!("setting.{k}"), v).unwrap();
}

/// 저장값이 없으면 따르기 켬 · 덮어쓰기 없음. 저장값이 있으면(끈 값 포함) 그것을 따른다
#[test]
fn defaults_follow_cli_and_stored_values_win() {
    let c = mem();
    assert_eq!(load(&c), CliPrefs::inherit(), "저장값 없음 = 따르기 켬");
    put(&c, FOLLOW, "0");
    assert!(!load(&c).follow, "끈 값은 그대로");
    put(&c, FOLLOW, "1");
    put(&c, CLAUDE_MODE, "plan");
    put(&c, CLAUDE_MODEL, "haiku");
    put(&c, CODEX_SANDBOX, "read-only");
    put(&c, CODEX_MODEL, "gpt-x");
    let p = load(&c);
    assert_eq!(
        (p.follow, p.claude_mode.as_deref(), p.claude_model.as_deref(), p.codex_sandbox.as_deref(), p.codex_model.as_deref()),
        (true, Some("plan"), Some("haiku"), Some("read-only"), Some("gpt-x"))
    );
    // 빈 값 = 덮어쓰지 않음 · 허용 목록 밖의 값(직접 DB 를 고친 경우)은 무시
    put(&c, CLAUDE_MODE, "");
    put(&c, CODEX_SANDBOX, "danger-full-access");
    put(&c, CLAUDE_MODEL, "--dangerously-skip-permissions");
    let p = load(&c);
    assert_eq!((p.claude_mode, p.codex_sandbox, p.claude_model), (None, None, None));
}

/// 덮어쓰기 값 검증 — 전권 모드·전권 샌드박스는 고를 수 없고, 모델 이름은 옵션처럼 보이거나 따옴표가 든 값을 받지 않는다
#[test]
fn override_values_are_whitelisted() {
    for m in CLAUDE_MODES {
        assert!(text_ok(CLAUDE_MODE, m));
    }
    assert!(!text_ok(CLAUDE_MODE, "bypassPermissions"));
    assert!(!text_ok(CODEX_SANDBOX, "danger-full-access"));
    assert!(text_ok(CODEX_SANDBOX, "workspace-write") && text_ok(CODEX_SANDBOX, "read-only"));
    for ok in ["haiku", "sonnet", "claude-opus-5-5[1m]", "gpt-6.1-sol", "us.anthropic.x:1"] {
        assert!(text_ok(CLAUDE_MODEL, ok) && text_ok(CODEX_MODEL, ok), "{ok}");
    }
    for bad in ["-x", "--model", "a b", "a\"b", "a\\b", "a'b", "a=b", "a\nb", &"x".repeat(65)] {
        assert!(!text_ok(CLAUDE_MODEL, bad) && !text_ok(CODEX_MODEL, bad), "{bad:?}");
    }
    for k in TEXT_KEYS {
        assert!(text_ok(k, ""), "빈 값은 덮어쓰기 해제");
    }
    assert!(!text_ok("other", "") && !text_ok("other", "haiku"));
    assert_eq!((setting_ok(FOLLOW, 1), setting_ok(FOLLOW, 2), setting_ok("cli_x", 1)), (Some(true), Some(false), None));
}

/// 이어 실행 권한 모드: 덮어쓰기 > 따르기 끔이면 세션 마지막 모드 기준 고정 > 따르기면 없음. 압축·비우기는 따르기 끔이면 default
#[test]
fn resume_and_slash_modes() {
    let inherit = CliPrefs::inherit();
    let pinned = CliPrefs { follow: false, ..Default::default() };
    let over = CliPrefs { follow: false, claude_mode: Some("acceptEdits".into()), ..Default::default() };
    assert_eq!(claude_resume_mode(&inherit, Some("bypassPermissions")), None);
    assert_eq!(claude_resume_mode(&pinned, Some("bypassPermissions")).as_deref(), Some("default"));
    assert_eq!(claude_resume_mode(&pinned, Some("plan")).as_deref(), Some("plan"));
    assert_eq!(claude_resume_mode(&over, Some("plan")).as_deref(), Some("acceptEdits"));
    assert_eq!(claude_slash_mode(&inherit), None);
    assert_eq!(claude_slash_mode(&pinned).as_deref(), Some("default"));
    assert_eq!(claude_slash_mode(&over).as_deref(), Some("acceptEdits"));
    assert_eq!(claude_flags(&inherit, None), Vec::<String>::new());
    assert_eq!(codex_model_override(&CliPrefs { codex_model: Some("gpt-x".into()), ..Default::default() }).as_deref(), Some("model=\"gpt-x\""));
}

#[test]
fn toml_top_reads_only_top_level_lines() {
    let s = "# 주석\nmodel = \"gpt-6\"  # 뒤 주석\nsandbox_mode='workspace-write'\n[profiles.x]\nmodel = \"other\"\n";
    assert_eq!(toml_top(s, "model").as_deref(), Some("gpt-6"));
    assert_eq!(toml_top(s, "sandbox_mode").as_deref(), Some("workspace-write"));
    assert_eq!(toml_top("[a]\nmodel = \"x\"\n", "model"), None, "표 안의 값은 맨 위 값이 아니다");
    assert_eq!(toml_top("model_reasoning_effort = \"high\"\n", "model"), None);
}

/// 따르기 켬 ∧ 모드 덮어쓰기 없음이면, 세션 폴더의 프로젝트 설정이 전부 허용일 때 그 세션은 이어 실행에서 전부 허용을 물려받는다 —
/// 폰 말의 "전권 세션은 PC 확인" 규칙이 이것도 본다. 따르기를 끄거나 모드를 덮어쓰면 물려받지 않는다
#[test]
fn inherited_bypass_reads_project_settings_and_respects_overrides() {
    let c = mem();
    let dir = std::env::temp_dir().join(format!("aiinbox-cli-prefs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    let add = |id: &str, d: &std::path::Path| {
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, ?2, '2026-10-01T00:00:00Z', '2026-10-01T00:00:00Z')",
            rusqlite::params![id, d.to_string_lossy()],
        )
        .unwrap();
    };
    add("s-proj", &dir);
    add("s-other", &std::env::temp_dir().join("aiinbox-cli-prefs-none"));
    assert!(!inherited_bypass(&c, "s-proj"), "프로젝트 설정 없음");
    std::fs::write(dir.join(".claude/settings.local.json"), r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#).unwrap();
    assert!(inherited_bypass(&c, "s-proj"));
    assert!(!inherited_bypass(&c, "s-other"), "다른 폴더의 세션");
    put(&c, CLAUDE_MODE, "default");
    assert!(!inherited_bypass(&c, "s-proj"), "모드를 덮어쓰면 물려받지 않는다");
    put(&c, CLAUDE_MODE, "");
    put(&c, FOLLOW, "0");
    assert!(!inherited_bypass(&c, "s-proj"), "따르기를 끄면 세션 마지막 모드로 고정");
    let _ = std::fs::remove_dir_all(&dir);
}
