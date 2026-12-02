//! Codex 설정 파일 사본 — 남기기 · 상한 · 권한 · 같은 내용 · 이름 꼴 · 우리 표 밖 비교. 실제 `~/.codex`·데이터 폴더는 건드리지 않는다(임시 폴더만).

use super::*;

const T0: i64 = 1_791_000_000_000;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-ccfg-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn snapshot_keeps_the_newest_five_and_skips_same_content() {
    let root = tmp("cap");
    let (src, dir) = (root.join("config.toml"), root.join("bk"));
    assert_eq!(snapshot_at(&src, &dir, When::Add, T0), Snap::NoFile, "설정 파일이 없으면 남길 것 없음");
    let mut saved = Vec::new();
    for i in 0..8 {
        std::fs::write(&src, format!("model = \"m{i}\"\n")).unwrap();
        let Snap::Saved(n) = snapshot_at(&src, &dir, When::Add, T0 + i * 1000) else { panic!("{i}") };
        saved.push(n);
    }
    let left = list(&dir);
    assert_eq!(left.len(), KEEP);
    assert_eq!(left, saved[3..].to_vec(), "오래된 것부터 지운다");
    assert_eq!(std::fs::read_to_string(dir.join(&left[KEEP - 1])).unwrap(), "model = \"m7\"\n");
    // 같은 때의 가장 최근 사본과 같으면 새로 만들지 않는다 · 다른 때(remove)는 따로 센다
    assert_eq!(snapshot_at(&src, &dir, When::Add, T0 + 9000), Snap::Same(saved[7].clone()));
    assert!(matches!(snapshot_at(&src, &dir, When::Remove, T0 + 9000), Snap::Saved(n) if n.ends_with("-remove.toml")));
    assert_eq!(list(&dir).len(), KEEP);
    // 같은 밀리초에 또 — 이름이 겹치지 않는다
    std::fs::write(&src, "model = \"z\"\n").unwrap();
    let Snap::Saved(a) = snapshot_at(&src, &dir, When::Remove, T0 + 9000) else { panic!() };
    assert!(a.ends_with("-remove-1.toml"), "{a}");
    // 앱이 지은 이름이 아닌 파일은 세지도 지우지도 않는다
    std::fs::write(dir.join("메모.txt"), "x").unwrap();
    std::fs::write(dir.join("codex-config-x.toml"), "x").unwrap();
    std::fs::write(&src, "model = \"zz\"\n").unwrap();
    assert!(snapshot_at(&src, &dir, When::Add, T0 + 20_000).ok());
    assert_eq!(list(&dir).len(), KEEP);
    assert!(dir.join("메모.txt").exists() && dir.join("codex-config-x.toml").exists());
}

#[cfg(unix)]
#[test]
fn snapshot_is_private_even_when_the_source_is_not() {
    use std::os::unix::fs::PermissionsExt;
    let root = tmp("perm");
    let (src, dir) = (root.join("config.toml"), root.join("bk"));
    std::fs::write(&src, "[mcp_servers.x.env]\nTOKEN = \"t\"\n").unwrap();
    std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o644)).unwrap();
    let Snap::Saved(n) = snapshot_at(&src, &dir, When::Add, T0) else { panic!() };
    assert_eq!(std::fs::metadata(dir.join(&n)).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&src).unwrap().permissions().mode() & 0o777, 0o644, "원본 권한은 그대로");
}

#[test]
fn snapshot_fails_closed() {
    let root = tmp("fail");
    let src = root.join("config.toml");
    std::fs::write(&src, "model = \"x\"\n").unwrap();
    let blocked = root.join("blocked");
    std::fs::write(&blocked, "폴더 자리에 파일").unwrap();
    assert_eq!(snapshot_at(&src, &blocked, When::Add, T0), Snap::Failed);
    assert_eq!(snapshot_at(&root, &root.join("bk"), When::Add, T0), Snap::Failed, "폴더는 사본으로 남기지 않는다");
    std::fs::write(&src, vec![b'a'; (MAX_BYTES + 1) as usize]).unwrap();
    assert_eq!(snapshot_at(&src, &root.join("bk"), When::Add, T0), Snap::Failed, "너무 크면 남기지 않음");
    assert!(list(&root.join("bk")).is_empty());
}

#[test]
fn names_are_ours_only() {
    assert_eq!(parse("codex-config-20261012-063045-123Z-add.toml"), Some("add"));
    assert_eq!(parse("codex-config-20261012-063045-123Z-remove-3.toml"), Some("remove"));
    for bad in ["codex-config-20261012-063045-123Z-other.toml", "codex-config-2026-063045-123Z-add.toml", "codex-config-20261012-063045-123-add.toml", "codex-config-20261012-063045-123Z-add.toml.bak", "x-20261012-063045-123Z-add.toml", "codex-config-20261012-063045-123Z-add-x.toml"] {
        assert_eq!(parse(bad), None, "{bad}");
    }
    assert_eq!(stamp(T0).len(), "20261012-063045-123Z".len());
    let a = format!("{PREFIX}{}-add{EXT}", stamp(T0));
    let b = format!("{PREFIX}{}-add{EXT}", stamp(T0 + 1));
    assert!(a < b, "이름 순 = 시각 순");
}

#[test]
fn compare_ignores_our_table_and_blank_lines_only() {
    let s = "conoti-ai";
    let base = "# 내 설정\nmodel = \"x\"\n\n[mcp_servers.other]\ncommand = \"o\"\n";
    let ours = format!("{base}\n[mcp_servers.conoti-ai]\ncommand = \"/A/ai-inbox\"\nargs = [\"mcp\"]\n[mcp_servers.conoti-ai.env]\nK = \"v\"\n");
    assert_eq!(outside_ours(&ours, s), outside_ours(base, s), "우리 표·하위 표는 뺀다");
    for head in ["[mcp_servers.\"conoti-ai\"]", "[ mcp_servers.'conoti-ai' ] # 주석"] {
        let t = format!("{base}{head}\nx = 1\n");
        assert_eq!(outside_ours(&t, s), outside_ours(base, s), "{head}");
    }
    let other = format!("{base}[mcp_servers.conoti-ai-2]\nx = 1\n");
    assert_ne!(outside_ours(&other, s), outside_ours(base, s), "이름이 이어지는 남의 표는 센다");
    assert_eq!(outside_ours("a = 1\r\n\r\n\nb = 2   \n", s), vec!["a = 1", "b = 2"], "빈 줄·줄 끝 공백·\\r 은 세지 않는다");
    assert_eq!(changed_lines(&["a", "b", "c"], &["a", "c"]), Some(1));
    assert_eq!(changed_lines(&["a", "b"], &["a", "B", "c"]), Some(3));
    assert_eq!(changed_lines(&[], &[]), Some(0));
    let big = vec!["x"; MAX_LINES + 1];
    assert_eq!(changed_lines(&big, &["x"]), None);
}

#[test]
fn compare_after_remove_tells_only_when_something_outside_changed() {
    let root = tmp("cmp");
    let (src, dir) = (root.join("config.toml"), root.join("bk"));
    let user = "# 내 설정\nmodel = \"x\"\n";
    assert_eq!(compare_after_remove(&src, &dir, "conoti-ai"), None, "사본이 없으면 견주지 않는다");
    std::fs::write(&src, user).unwrap();
    let Snap::Saved(n) = snapshot_at(&src, &dir, When::Add, T0) else { panic!() };
    std::fs::write(&src, format!("{user}\n[mcp_servers.conoti-ai]\ncommand = \"/A/ai-inbox\"\n")).unwrap();
    assert!(snapshot_at(&src, &dir, When::Remove, T0 + 1).ok());
    std::fs::write(&src, format!("{user}\n")).unwrap();
    assert_eq!(compare_after_remove(&src, &dir, "conoti-ai"), None, "빈 줄만 다르면 안내 없음");
    std::fs::write(&src, "model = \"x\"\n").unwrap();
    assert_eq!(compare_after_remove(&src, &dir, "conoti-ai"), Some(Note { ev: "differs", file: Some(n.clone()), lines: 1 }));
    std::fs::remove_file(&src).unwrap();
    assert_eq!(compare_after_remove(&src, &dir, "conoti-ai").map(|x| x.lines), Some(2), "파일이 사라졌으면 전부 다름");
}

#[test]
fn view_shows_where_and_how_many() {
    let root = tmp("view");
    let dir = root.join("bk");
    let v = view_at(&dir, None);
    assert_eq!((v.count, v.latest, v.keep), (0, None, KEEP));
    std::fs::write(root.join("c.toml"), "a = 1\n").unwrap();
    let Snap::Saved(n) = snapshot_at(&root.join("c.toml"), &dir, When::Add, T0) else { panic!() };
    let v = view_at(&dir, Some(Note { ev: "saved", file: Some(n.clone()), lines: 0 }));
    assert_eq!(v.count, 1);
    assert_eq!(v.latest.as_deref(), Some(n.as_str()));
    assert_eq!(v.dir, dir.display().to_string());
    let j = serde_json::to_value(&v).unwrap();
    assert_eq!(j["note"]["ev"], "saved");
    assert!(!j.to_string().contains("a = 1"), "화면에 내용을 싣지 않는다");
}
