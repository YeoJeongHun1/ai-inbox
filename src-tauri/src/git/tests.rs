//! git 패널 시험 — 전부 임시 폴더에 만든 합성 저장소로만(실제 저장소·사용자 설정을 읽지 않는다: `run.rs` 의 시험 환경변수)

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{params, Connection};

use super::commit;
use super::run::{self, End, Git, Opts};
use super::status::{self, Load};
use super::worktree;
use super::*;

/// 지워지는 임시 폴더(정규화한 경로) — 시험에서 "홈" 역할도 한다
struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("conoti-git-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Tmp(std::fs::canonicalize(&d).unwrap())
}

fn exe() -> PathBuf {
    run::find_git().expect("시험에 git 이 필요하다")
}

/// 저장소 준비용 git(시험 환경변수 적용) — 실패하면 시험 실패
fn g(dir: &Path, args: &[&str]) -> String {
    let o = run::run_in(&exe(), dir, args, &Opts::write(Duration::from_secs(60))).unwrap();
    assert!(o.ok(), "git {args:?} 실패: {}", o.stderr_text());
    o.stdout_text()
}

fn write(p: &Path, s: &str) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, s).unwrap();
}

/// 첫 커밋까지 한 저장소(브랜치 main) — `a.txt`·`b.txt`·`gone.txt`
fn repo(home: &Path, name: &str) -> Git {
    let d = home.join(name);
    std::fs::create_dir_all(&d).unwrap();
    g(&d, &["init", "-q", "-b", "main"]);
    g(&d, &["config", "user.name", "Test"]);
    g(&d, &["config", "user.email", "test@example.invalid"]);
    g(&d, &["config", "commit.gpgsign", "false"]);
    write(&d.join("a.txt"), "a1\n");
    write(&d.join("b.txt"), "b1\n");
    write(&d.join("gone.txt"), "g\n");
    g(&d, &["add", "."]);
    g(&d, &["commit", "-q", "-m", "init"]);
    Git { exe: exe(), root: std::fs::canonicalize(&d).unwrap() }
}

fn git_dir(git: &Git) -> PathBuf {
    PathBuf::from(g(&git.root, &["rev-parse", "--absolute-git-dir"]).trim())
}

fn parsed(git: &Git) -> status::Parsed {
    match status::status(git, run::LIMIT_READ, None) {
        Load::Ok(p) => p,
        other => panic!("상태 읽기 실패: {other:?}"),
    }
}

fn kinds(p: &status::Parsed) -> Vec<(String, &'static str, bool)> {
    p.files.iter().map(|f| (f.path.clone(), f.kind, f.staged)).collect()
}

fn hook(git: &Git, name: &str, body: &str) {
    let p = git.root.join(".git/hooks").join(name);
    write(&p, body);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn db_with(session: &str, cwd: &Path) -> Mutex<Connection> {
    let c = Connection::open_in_memory().unwrap();
    crate::db::migrate(&c).unwrap();
    c.execute("INSERT INTO session (id, project_dir, title) VALUES (?1, ?2, '시험 세션')", params![session, cwd.to_string_lossy()]).unwrap();
    Mutex::new(c)
}

fn add_turn(db: &Mutex<Connection>, session: &str, seq: i64, status: &str, at_ms: i64, cwd: Option<&Path>) {
    let at = crate::time::iso_from_ms(at_ms);
    db.lock()
        .unwrap()
        .execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, last_activity_at, status, cwd) VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)",
            params![session, format!("u{seq}"), seq, at, status, cwd.map(|p| p.to_string_lossy().into_owned())],
        )
        .unwrap();
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn committed_files(git: &Git) -> Vec<String> {
    let mut v: Vec<String> = g(&git.root, &["show", "--name-only", "--format=", "HEAD"]).lines().filter(|l| !l.is_empty()).map(String::from).collect();
    v.sort();
    v
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// ── 해석(순수) ─────────────────────────────────────────────────────────────

#[test]
fn porcelain_v2_vectors() {
    let mut b = Vec::new();
    for f in [
        "# branch.oid 1111111111111111111111111111111111111111",
        "# branch.head feat/x",
        "# branch.upstream origin/feat/x",
        "# branch.ab +2 -3",
        "1 .M N... 100644 100644 100644 aaaa aaaa 띄어 쓴 이름.txt",
        "1 A. N... 000000 100644 100644 0000 bbbb new.rs",
        "1 D. N... 100644 000000 000000 cccc 0000 old.rs",
        "1 .D N... 100644 100644 000000 cccc cccc wt-del.rs",
        "1 M. S.M. 160000 160000 160000 dddd eeee sub",
        "2 R. N... 100644 100644 100644 ffff ffff R100 to.rs",
        "from.rs",
        "u UU N... 100644 100644 100644 100644 1111 2222 3333 both.rs",
        "? 새 폴더/",
        "? loose.txt",
        "! ignored.log",
    ] {
        b.extend_from_slice(f.as_bytes());
        b.push(0);
    }
    b.extend_from_slice(b"? cut-in-the-mid"); // NUL 없는 끝 — 잘린 조각
    let p = status::parse_porcelain_v2(&b, 100);
    assert_eq!(p.branch.head.as_deref(), Some("feat/x"));
    assert_eq!(p.branch.upstream.as_deref(), Some("origin/feat/x"));
    assert_eq!((p.branch.ahead, p.branch.behind), (Some(2), Some(3)));
    let got: Vec<(&str, &str, bool, bool, bool)> = p.files.iter().map(|f| (f.path.as_str(), f.kind, f.staged, f.dir, f.selectable)).collect();
    assert_eq!(
        got,
        vec![
            ("띄어 쓴 이름.txt", "modified", false, false, true),
            ("new.rs", "added", true, false, true),
            ("old.rs", "deleted", true, false, true),
            ("wt-del.rs", "deleted", false, false, true),
            ("sub", "modified", true, false, true),
            ("to.rs", "modified", true, false, true),
            ("both.rs", "conflict", false, false, false),
            ("새 폴더/", "untracked", false, true, true),
            ("loose.txt", "untracked", false, false, true),
        ]
    );
    assert!(p.files.iter().find(|f| f.path == "sub").unwrap().sub);
    assert!(!p.truncated);
    // 초기 저장소 · 분리된 HEAD
    let p = status::parse_porcelain_v2(b"# branch.oid (initial)\0# branch.head (detached)\0", 10);
    assert_eq!((p.branch.oid, p.branch.head), (None, None));
    // 상한
    let mut many = Vec::new();
    for i in 0..30 {
        many.extend_from_slice(format!("? f{i}").as_bytes());
        many.push(0);
    }
    let p = status::parse_porcelain_v2(&many, 10);
    assert_eq!(p.files.len(), 10);
    assert!(p.truncated);
}

#[test]
fn safe_rel_rejects_escape() {
    for ok in ["a.txt", "src/x.rs", "새 폴더/", "a b/c"] {
        assert!(status::safe_rel(ok), "{ok}");
    }
    for bad in ["", "../x", "a/../../x", "/etc/passwd", "./a", "a\0b", "\\\\srv\\x"] {
        assert!(!status::safe_rel(bad), "{bad}");
    }
}

#[test]
fn pick_entries_matches_exact_and_folders() {
    let e = commit::parse_ls_stage(b"100644 a 0\tdir/x.txt\x00100644 b 0\tdir2/y.txt\x00100644 c 0\ta.txt\x00100644 d 0\ta.txt.bak\x00");
    let got: Vec<String> = commit::pick_entries(e, &strs(&["dir/", "a.txt"])).into_iter().map(|e| e.path).collect();
    assert_eq!(got, strs(&["dir/x.txt", "a.txt"]));
}

#[test]
fn ls_stage_and_shown_command() {
    let e = commit::parse_ls_stage(b"100644 abcd 0\ta b.txt\x00100755 ef01 0\tx.sh\x00");
    assert_eq!(e.len(), 2);
    assert_eq!((e[0].mode.as_str(), e[0].path.as_str()), ("100644", "a b.txt"));
    assert_eq!(run::shown(&["commit", "-m", "고침 a b"]), "git commit -m '고침 a b'");
    assert_eq!(run::shown(&["commit", "-m", "it's"]), "git commit -m 'it'\\''s'");
}

#[test]
fn folder_names_are_one_plain_segment() {
    for ok in ["feat-1", "새 작업", "fix_2"] {
        assert!(worktree::check_folder(ok).is_ok(), "{ok}");
    }
    for bad in ["", " x", "..", ".", "../x", "a/b", "a\\b", "-x", ".hidden", "c:x", "a\nb"] {
        assert!(worktree::check_folder(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn worktree_list_and_suggestions() {
    let raw = b"worktree /w/main\0HEAD aaa\0branch refs/heads/main\0\0worktree /w/main.worktrees/old\0HEAD bbb\0branch refs/heads/old\0\0worktree /w/main.worktrees/gone\0HEAD ccc\0branch refs/heads/gone\0prunable gitdir file points to non-existent location\0\0worktree /w/main.worktrees/keep\0HEAD ddd\0detached\0locked\0\0";
    let v = worktree::parse_list(raw);
    assert_eq!(v.len(), 4);
    assert!(v[0].main && !v[1].main);
    assert_eq!(v[1].branch.as_deref(), Some("old"));
    assert!(v[2].prunable && v[3].locked && v[3].detached);
    let now = 1_800_000_000;
    assert!(worktree::suggestion(&v[0], true, Some("main"), Some("aaa"), now).is_none(), "주 작업 트리는 제안 없음");
    assert!(worktree::suggestion(&v[2], false, Some("main"), Some("aaa"), now).unwrap().contains("worktree prune"));
    assert!(worktree::suggestion(&v[3], true, Some("main"), Some("aaa"), now).is_none(), "잠긴 것은 제안 없음");
    let merged = worktree::suggestion(&v[1], true, Some("main"), Some("aaa"), now).unwrap();
    assert!(merged.contains("main 에 들어 있습니다") && merged.contains("git worktree remove /w/main.worktrees/old"));
    let mut fresh = v[1].clone();
    fresh.head = Some("aaa".into());
    assert!(worktree::suggestion(&fresh, true, Some("main"), Some("aaa"), now).is_none(), "막 만든(주 브랜치와 같은) 워크트리는 제안 없음");
    let mut old = v[1].clone();
    old.head_time = Some(now - 40 * 86_400);
    assert!(worktree::suggestion(&old, false, Some("main"), Some("aaa"), now).unwrap().contains("40일 전"));
    old.current = true;
    assert!(worktree::suggestion(&old, true, Some("main"), Some("aaa"), now).is_none(), "지금 세션이 있는 워크트리는 제안 없음");
}

// ── 실행(시간 제한·취소) ───────────────────────────────────────────────────

#[cfg(unix)]
#[test]
fn runner_times_out_and_cancels() {
    let t = tmp("run");
    let o = Opts { limit: Duration::from_millis(200), ..Opts::read() };
    let t0 = std::time::Instant::now();
    let out = run::run_prog(Path::new("/bin/sleep"), &["5".into()], &t.0, &o).unwrap();
    assert_eq!(out.end, End::TimedOut);
    assert!(t0.elapsed() < Duration::from_secs(3), "끊는 데 오래 걸림: {:?}", t0.elapsed());
    // 취소
    let o = Opts { limit: Duration::from_secs(10), cancel: Some(run::cancel_token()), ..Opts::read() };
    let h = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(150));
        run::cancel_all();
    });
    let t0 = std::time::Instant::now();
    let out = run::run_prog(Path::new("/bin/sleep"), &["5".into()], &t.0, &o).unwrap();
    h.join().unwrap();
    assert_eq!(out.end, End::Canceled);
    assert!(t0.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn runner_caps_output_without_hanging() {
    let t = tmp("cap");
    // 끝없이 쓰는 프로그램 — 상한에서 끊는다
    let o = Opts { out_cap: 4096, ..Opts::read() };
    let out = run::run_prog(Path::new("/usr/bin/yes"), &["0123456789".into()], &t.0, &o).unwrap();
    assert_eq!(out.end, End::Capped);
    assert_eq!(out.stdout.len(), 4096);
    // 끊지 않는 쓰기 모드는 끝까지 읽어 버린다(쓰는 쪽이 막혀 서지 않는다)
    let o = Opts { out_cap: 4096, ..Opts::write(Duration::from_secs(10)) };
    let out = run::run_prog(Path::new("/bin/sh"), &["-c".into(), "yes 0123456789 | head -c 3000000".into()], &t.0, &o).unwrap();
    assert_eq!((out.end, out.code), (End::Exited, Some(0)));
    assert!(out.out_clipped && out.stdout.len() == 4096);
}

/// 끝난 뒤에도 백그라운드 자식이 출력 파이프를 물고 있어도 멈추지 않는다(훅이 데몬을 띄운 경우)
#[cfg(unix)]
#[test]
fn runner_does_not_hang_on_inherited_pipe() {
    let t = tmp("pipe");
    let o = Opts::write(Duration::from_secs(20));
    let t0 = std::time::Instant::now();
    let out = run::run_prog(Path::new("/bin/sh"), &["-c".into(), "echo started; sleep 30 & exit 0".into()], &t.0, &o).unwrap();
    assert_eq!((out.end, out.code), (End::Exited, Some(0)));
    assert!(t0.elapsed() < Duration::from_secs(6), "{:?}", t0.elapsed());
}

#[test]
fn status_timeout_shows_timeout_state() {
    let home = tmp("tmo");
    let git = repo(&home.0, "r");
    let v = build_view(&git, &git_dir(&git), Duration::ZERO, None);
    assert_eq!(v.state, "timeout");
    assert!(v.files.is_empty());
}

// ── 저장소 읽기 ──────────────────────────────────────────────────────────

#[test]
fn status_reports_each_change_kind() {
    let home = tmp("kinds");
    let git = repo(&home.0, "r");
    let r = &git.root;
    write(&r.join("a.txt"), "a2\n"); // 수정(안 올림)
    write(&r.join("staged.txt"), "s\n");
    g(r, &["add", "staged.txt"]); // 추가(올림)
    std::fs::remove_file(r.join("gone.txt")).unwrap(); // 삭제
    write(&r.join("빈 칸 이름.md"), "x\n"); // 추적 안 됨(이름에 빈칸·한글)
    write(&r.join("newdir/one.txt"), "1\n"); // 추적 안 된 폴더
    write(&r.join("newdir/two.txt"), "2\n");
    let p = parsed(&git);
    let mut k = kinds(&p);
    k.sort();
    assert_eq!(
        k,
        vec![
            ("a.txt".into(), "modified", false),
            ("gone.txt".into(), "deleted", false),
            ("newdir/".into(), "untracked", false),
            ("staged.txt".into(), "added", true),
            ("빈 칸 이름.md".into(), "untracked", false),
        ]
    );
    assert_eq!(p.branch.head.as_deref(), Some("main"));
    assert!(p.branch.oid.is_some());
    assert!(status::repo_block(&git_dir(&git), &p).is_none());
}

#[test]
fn diff_per_file_with_redaction() {
    let home = tmp("diff");
    let git = repo(&home.0, "r");
    let r = &git.root;
    write(&r.join("a.txt"), "a2\n");
    write(&r.join("new.txt"), "hello\nworld\n");
    write(&r.join("cfg.env"), "api_key = \"abcdef1234567890XYZ\"\n");
    write(&r.join("dir/x.txt"), "x\n");
    write(&r.join("dir/y.txt"), "y\n");
    std::fs::write(r.join("bin.dat"), [0u8, 159, 146, 150, 0, 1, 2]).unwrap();
    let p = parsed(&git);
    let f = |path: &str| p.files.iter().find(|f| f.path == path).unwrap().clone();
    let d = status::file_diff(&git, &f("a.txt"), true, None);
    assert_eq!(d.state, "ok");
    assert!(d.text.contains("-a1") && d.text.contains("+a2"), "{}", d.text);
    let d = status::file_diff(&git, &f("new.txt"), true, None);
    assert!(d.text.contains("+hello") && d.text.contains("+world"), "{}", d.text);
    let d = status::file_diff(&git, &f("cfg.env"), true, None);
    assert!(d.redacted, "시크릿처럼 보이는 값은 가린다");
    assert!(!d.text.contains("abcdef1234567890XYZ"), "{}", d.text);
    assert!(d.text.contains("[가림]"));
    let d = status::file_diff(&git, &f("dir/"), true, None);
    assert_eq!(d.listing, strs(&["dir/x.txt", "dir/y.txt"]));
    let d = status::file_diff(&git, &f("bin.dat"), true, None);
    assert!(d.binary, "{}", d.text);
    // 상태 목록에 없는 경로·밖 경로는 diff 를 주지 않는다
    let db = db_with("s1", r);
    assert!(diff_checked(&db, "s1", &home.0, "../outside.txt", None).is_err());
    assert!(diff_checked(&db, "s1", &home.0, "b.txt", None).is_err(), "바뀌지 않은 파일");
    assert_eq!(diff_checked(&db, "s1", &home.0, "a.txt", None).unwrap().state, "ok");
}

#[test]
fn big_list_is_capped() {
    let home = tmp("big");
    let git = repo(&home.0, "r");
    for i in 0..(status::FILES_MAX + 300) {
        std::fs::write(git.root.join(format!("f{i:05}.txt")), "x").unwrap();
    }
    let t0 = std::time::Instant::now();
    let v = build_view(&git, &git_dir(&git), run::LIMIT_READ, None);
    assert_eq!(v.state, "ok");
    assert_eq!(v.files.len(), status::FILES_MAX);
    assert!(v.truncated);
    assert!(t0.elapsed() < run::LIMIT_READ);
}

/// 파일 10만 개 저장소 — 상태가 시간 제한 안에 끝나는지(느려서 기본 시험에서 뺀다: `cargo test big_repo_100k -- --ignored --nocapture`)
#[test]
#[ignore]
fn big_repo_100k_status_within_limit() {
    let home = tmp("100k");
    let git = repo(&home.0, "r");
    for d in 0..100 {
        let dir = git.root.join(format!("d{d:03}"));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..1000 {
            std::fs::write(dir.join(format!("f{i:04}.txt")), format!("{d} {i}\n")).unwrap();
        }
    }
    g(&git.root, &["add", "."]);
    g(&git.root, &["commit", "-q", "-m", "big"]);
    // 깨끗한 상태 · 파일 2만 개 수정
    for (label, touch) in [("clean", 0), ("20k modified", 20)] {
        for d in 0..touch {
            for i in 0..1000 {
                std::fs::write(git.root.join(format!("d{d:03}/f{i:04}.txt")), "changed\n").unwrap();
            }
        }
        let t0 = std::time::Instant::now();
        let v = build_view(&git, &git_dir(&git), run::LIMIT_READ, None);
        println!("{label}: state={} files={} truncated={} {:?}", v.state, v.files.len(), v.truncated, t0.elapsed());
        assert!(v.state == "ok" || v.state == "timeout");
        assert!(t0.elapsed() < run::LIMIT_READ + Duration::from_secs(2));
    }
}

// ── 가두기 ────────────────────────────────────────────────────────────────

#[test]
fn outside_home_and_non_repo_are_quiet() {
    let home = tmp("home");
    let other = tmp("other");
    let git_out = repo(&other.0, "r");
    // 홈 밖 저장소 · 홈 밖의 저장소 아닌 폴더(저장소 찾기 전에 막는다)
    assert_eq!(open_repo(Some(git_out.root.to_str().unwrap()), &home.0).unwrap_err().state, "outside");
    assert_eq!(open_repo(Some(other.0.to_str().unwrap()), &home.0).unwrap_err().state, "outside");
    // 홈 안 링크가 밖을 가리킴
    #[cfg(unix)]
    {
        let link = home.0.join("link");
        std::os::unix::fs::symlink(&git_out.root, &link).unwrap();
        assert_eq!(open_repo(Some(link.to_str().unwrap()), &home.0).unwrap_err().state, "outside");
    }
    // 저장소 아닌 홈 안 폴더 · 없는 폴더 · 상대 경로 · 빈 값
    let plain = home.0.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(open_repo(Some(plain.to_str().unwrap()), &home.0).unwrap_err().state, "none");
    assert_eq!(open_repo(Some(home.0.join("nope").to_str().unwrap()), &home.0).unwrap_err().state, "missing");
    assert_eq!(open_repo(Some("rel/path"), &home.0).unwrap_err().state, "outside");
    assert_eq!(open_repo(None, &home.0).unwrap_err().state, "none");
    // 홈이 더 큰 저장소 안 — 저장소 뿌리가 홈 밖이면 건드리지 않는다
    let inner_home = git_out.root.join("inner");
    std::fs::create_dir_all(&inner_home).unwrap();
    assert_eq!(open_repo(Some(inner_home.to_str().unwrap()), &inner_home).unwrap_err().state, "outside");
    // 세션 경유
    let db = db_with("s1", &git_out.root);
    assert_eq!(status_checked(&db, "s1", &home.0, run::LIMIT_READ, None).unwrap().state, "outside");
    let db = db_with("s2", &plain);
    assert_eq!(status_checked(&db, "s2", &home.0, run::LIMIT_READ, None).unwrap().state, "none");
}

// ── 커밋 ─────────────────────────────────────────────────────────────────

#[test]
fn commit_stages_and_commits_only_picked_files() {
    let home = tmp("pick");
    let git = repo(&home.0, "r");
    let r = &git.root;
    write(&r.join("a.txt"), "a2\n");
    write(&r.join("b.txt"), "b2\n");
    write(&r.join("c.txt"), "new\n");
    write(&r.join("other.txt"), "staged by someone\n");
    g(r, &["add", "other.txt"]); // 누가 미리 stage 한 다른 파일
    std::fs::remove_file(r.join("gone.txt")).unwrap();
    let db = db_with("s1", r);
    let out = commit_checked(&db, "s1", &home.0, &strs(&["a.txt", "c.txt", "gone.txt"]), "고른 것만", run::LIMIT_COMMIT).unwrap();
    assert_eq!(out.state, "done", "{out:?}");
    assert!(out.oid.is_some());
    assert_eq!(out.branch.as_deref(), Some("main"));
    assert_eq!(committed_files(&git), strs(&["a.txt", "c.txt", "gone.txt"]));
    let p = parsed(&git);
    let mut k = kinds(&p);
    k.sort();
    assert_eq!(k, vec![("b.txt".into(), "modified", false), ("other.txt".into(), "added", true)], "고르지 않은 것은 그대로(미리 stage 된 것은 stage 된 채)");
}

#[cfg(unix)]
#[test]
fn commit_does_not_expand_globs() {
    let home = tmp("glob");
    let git = repo(&home.0, "r");
    write(&git.root.join("f*.txt"), "star\n");
    write(&git.root.join("fa.txt"), "a\n");
    write(&git.root.join("fb.txt"), "b\n");
    let out = commit::commit(&git, &git_dir(&git), &strs(&["f*.txt"]), "별표 이름 하나", run::LIMIT_COMMIT);
    assert_eq!(out.state, "done", "{out:?}");
    assert_eq!(committed_files(&git), strs(&["f*.txt"]));
}

#[test]
fn commit_rejects_unlisted_and_empty() {
    let home = tmp("rej");
    let git = repo(&home.0, "r");
    write(&git.root.join("a.txt"), "a2\n");
    let gd = git_dir(&git);
    let head = g(&git.root, &["rev-parse", "HEAD"]);
    for (paths, msg) in [(vec![], "m"), (strs(&["a.txt"]), "  \n "), (strs(&["b.txt"]), "m"), (strs(&["../x"]), "m"), (strs(&["nope.txt"]), "m")] {
        let out = commit::commit(&git, &gd, &paths, msg, run::LIMIT_COMMIT);
        assert_eq!(out.state, "blocked", "{paths:?} {msg:?}");
    }
    assert_eq!(g(&git.root, &["rev-parse", "HEAD"]), head, "커밋이 생기지 않았다");
    assert!(parsed(&git).files.iter().all(|f| !f.staged), "아무것도 stage 하지 않았다");
}

#[test]
fn commit_initial_repo() {
    let home = tmp("init");
    let d = home.0.join("r");
    std::fs::create_dir_all(&d).unwrap();
    g(&d, &["init", "-q", "-b", "main"]);
    g(&d, &["config", "user.name", "Test"]);
    g(&d, &["config", "user.email", "test@example.invalid"]);
    write(&d.join("one.txt"), "1\n");
    write(&d.join("two.txt"), "2\n");
    let git = Git { exe: exe(), root: d.clone() };
    let v = build_view(&git, &git_dir(&git), run::LIMIT_READ, None);
    assert!(v.initial && v.blocked.is_none(), "{v:?}");
    let out = commit::commit(&git, &git_dir(&git), &strs(&["one.txt"]), "첫 커밋", run::LIMIT_COMMIT);
    assert_eq!(out.state, "done", "{out:?}");
    assert_eq!(committed_files(&git), strs(&["one.txt"]));
}

#[test]
fn hook_failure_keeps_output_and_asks_before_undo() {
    let home = tmp("hook");
    let git = repo(&home.0, "r");
    let r = &git.root;
    hook(&git, "pre-commit", "#!/bin/sh\necho \"훅 표준출력\"\necho \"pre-commit 시험 실패 token=abcdefgh12345678\" >&2\nexit 3\n");
    write(&r.join("a.txt"), "a2\n");
    write(&r.join("new.txt"), "n\n");
    g(r, &["add", "a.txt"]); // a.txt 는 미리 stage(같은 내용)
    write(&r.join("a.txt"), "a3\n"); // 그 뒤 더 고침
    let before = g(r, &["ls-files", "-s"]);
    let head = g(r, &["rev-parse", "HEAD"]);
    let out = commit::commit(&git, &git_dir(&git), &strs(&["a.txt", "new.txt"]), "훅이 막을 커밋", run::LIMIT_COMMIT);
    assert_eq!(out.state, "failed", "{out:?}");
    assert_eq!(out.code, Some(1));
    assert!(out.stderr.contains("pre-commit 시험 실패"), "{}", out.stderr);
    assert!(!out.stderr.contains("abcdefgh12345678"), "훅 출력도 가린다");
    assert!(out.stdout.contains("훅 표준출력") || out.stderr.contains("훅 표준출력"));
    let cmd = out.command.clone().unwrap();
    assert!(cmd.starts_with("git commit --only -m") && cmd.contains("new.txt"), "{cmd}");
    assert_eq!(g(r, &["rev-parse", "HEAD"]), head, "커밋은 생기지 않았다");
    // 자동으로 되돌리지 않는다 — stage 된 채
    assert_ne!(g(r, &["ls-files", "-s"]), before);
    let undo = out.undo.expect("되돌리기 손잡이");
    assert_eq!(commit::undo_count(r), 1);
    // 사용자가 고르면 그 전으로
    let u = commit::undo(&git, undo);
    assert_eq!(u.state, "done", "{u:?}");
    assert_eq!(g(r, &["ls-files", "-s"]), before, "stage 전 index 로 돌아왔다(미리 stage 한 a.txt 포함)");
    assert_eq!(commit::undo(&git, undo).state, "gone", "두 번은 없다");
}

#[test]
fn undo_refuses_when_index_changed_since() {
    let home = tmp("stale");
    let git = repo(&home.0, "r");
    hook(&git, "pre-commit", "#!/bin/sh\nexit 1\n");
    write(&git.root.join("a.txt"), "a2\n");
    let out = commit::commit(&git, &git_dir(&git), &strs(&["a.txt"]), "m", run::LIMIT_COMMIT);
    assert_eq!(out.state, "failed");
    write(&git.root.join("a.txt"), "a3\n");
    g(&git.root, &["add", "a.txt"]); // 그 사이 다른 누가 stage
    let after = g(&git.root, &["ls-files", "-s"]);
    assert_eq!(commit::undo(&git, out.undo.unwrap()).state, "stale");
    assert_eq!(g(&git.root, &["ls-files", "-s"]), after, "손대지 않았다");
}

#[cfg(unix)]
#[test]
fn commit_hook_timeout_is_cut() {
    let home = tmp("hooktmo");
    let git = repo(&home.0, "r");
    hook(&git, "pre-commit", "#!/bin/sh\nsleep 30\n");
    write(&git.root.join("a.txt"), "a2\n");
    let t0 = std::time::Instant::now();
    let out = commit::commit(&git, &git_dir(&git), &strs(&["a.txt"]), "m", Duration::from_millis(800));
    assert_eq!(out.state, "timeout", "{out:?}");
    assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    assert!(out.undo.is_some());
}

#[test]
fn merge_conflict_blocks_commit() {
    let home = tmp("conf");
    let git = repo(&home.0, "r");
    let r = &git.root;
    g(r, &["checkout", "-q", "-b", "side"]);
    write(&r.join("a.txt"), "side\n");
    g(r, &["commit", "-q", "-am", "side"]);
    g(r, &["checkout", "-q", "main"]);
    write(&r.join("a.txt"), "main\n");
    g(r, &["commit", "-q", "-am", "main"]);
    let o = run::run_in(&git.exe, r, &["merge", "side"], &Opts::write(Duration::from_secs(30))).unwrap();
    assert!(!o.ok(), "충돌이 나야 한다");
    write(&r.join("b.txt"), "b2\n");
    let v = build_view(&git, &git_dir(&git), run::LIMIT_READ, None);
    assert!(v.files.iter().any(|f| f.path == "a.txt" && f.kind == "conflict" && !f.selectable));
    assert!(v.blocked.as_deref().unwrap().contains("병합"), "{:?}", v.blocked);
    let out = commit::commit(&git, &git_dir(&git), &strs(&["b.txt"]), "m", run::LIMIT_COMMIT);
    assert_eq!(out.state, "blocked");
}

#[test]
fn detached_head_blocks_commit() {
    let home = tmp("det");
    let git = repo(&home.0, "r");
    g(&git.root, &["checkout", "-q", "--detach"]);
    write(&git.root.join("a.txt"), "a2\n");
    let v = build_view(&git, &git_dir(&git), run::LIMIT_READ, None);
    assert!(v.detached && v.blocked.as_deref().unwrap().contains("분리된 HEAD"));
    assert_eq!(commit::commit(&git, &git_dir(&git), &strs(&["a.txt"]), "m", run::LIMIT_COMMIT).state, "blocked");
}

// ── 실행 중 막기 ──────────────────────────────────────────────────────────

#[test]
fn running_session_blocks_commit() {
    let home = tmp("busy");
    let git = repo(&home.0, "r");
    let r = git.root.clone();
    write(&r.join("a.txt"), "a2\n");
    let head = g(&r, &["rev-parse", "HEAD"]);
    let db = db_with("s1", &r);
    add_turn(&db, "s1", 1, "done", now() - 60_000, Some(&r));
    add_turn(&db, "s1", 2, "running", now() - 5_000, Some(&r));
    let v = status_checked(&db, "s1", &home.0, run::LIMIT_READ, None).unwrap();
    assert!(v.busy.as_deref().unwrap().contains("일하는 중"), "{v:?}");
    let out = commit_checked(&db, "s1", &home.0, &strs(&["a.txt"]), "m", run::LIMIT_COMMIT).unwrap();
    assert_eq!(out.state, "blocked");
    assert!(out.reason.unwrap().contains("일하는 중"));
    assert_eq!(g(&r, &["rev-parse", "HEAD"]), head);
    assert!(parsed(&git).files.iter().all(|f| !f.staged), "막을 때는 stage 도 하지 않는다");
}

#[test]
fn busy_reasons_cover_waiting_live_and_same_repo() {
    let home = tmp("busy2");
    let git = repo(&home.0, "r");
    let r = git.root.clone();
    let sub = r.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let elsewhere = home.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let db = db_with("s1", &r);
    let busy = |db: &Mutex<Connection>| busy_reason(&db.lock().unwrap(), "s1", &r, now());
    assert!(busy(&db).is_none());
    // 끝 표시를 놓친 옛 "진행 중"(12시간 넘게 활동 없음)은 막지 않는다
    add_turn(&db, "s1", 1, "running", now() - BUSY_WINDOW_MS - 60_000, Some(&r));
    assert!(busy(&db).is_none());
    // 허용 대기
    add_turn(&db, "s1", 2, "waiting", now() - 1_000, Some(&r));
    assert!(busy(&db).unwrap().contains("허용 확인"));
    db.lock().unwrap().execute("UPDATE turn SET status = 'done' WHERE seq = 2", []).unwrap();
    // 등록부가 일하는 중
    db.lock().unwrap().execute("UPDATE session SET live_status = 'busy' WHERE id = 's1'", []).unwrap();
    assert!(busy(&db).unwrap().contains("이 세션"));
    db.lock().unwrap().execute("UPDATE session SET live_status = 'idle' WHERE id = 's1'", []).unwrap();
    assert!(busy(&db).is_none());
    // 다른 저장소의 다른 세션은 상관없다
    db.lock().unwrap().execute("INSERT INTO session (id, project_dir, title) VALUES ('s2', ?1, '다른 곳')", params![elsewhere.to_string_lossy()]).unwrap();
    add_turn(&db, "s2", 1, "background", now() - 1_000, None);
    assert!(busy(&db).is_none());
    // 같은 저장소(하위 폴더)의 다른 세션은 막는다
    db.lock().unwrap().execute("INSERT INTO session (id, project_dir, title) VALUES ('s3', ?1, '옆 세션')", params![sub.to_string_lossy()]).unwrap();
    add_turn(&db, "s3", 1, "running", now() - 1_000, Some(&sub));
    let why = busy(&db).unwrap();
    assert!(why.contains("다른 세션") && why.contains("옆 세션"), "{why}");
}

// ── 워크트리 ──────────────────────────────────────────────────────────────

#[test]
fn worktree_add_only_in_fixed_place() {
    let home = tmp("wt");
    let git = repo(&home.0, "proj");
    let out = worktree::add(&git, &home.0, "feat/one", "one");
    assert_eq!(out.state, "done", "{out:?}");
    let made = home.0.join("proj.worktrees/one");
    assert_eq!(out.path.as_deref(), Some(made.to_str().unwrap()));
    assert!(made.join("a.txt").is_file());
    assert_eq!(g(&made, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "feat/one");
    // 이미 있는 브랜치 · 이미 있는 경로 · 밖으로 나가는 이름 · 나쁜 브랜치 이름
    assert!(worktree::add(&git, &home.0, "feat/one", "two").reason.unwrap().contains("이미 있는 브랜치"));
    assert!(worktree::add(&git, &home.0, "feat/two", "one").reason.unwrap().contains("이미 있는 경로"));
    for bad in ["../escape", "a/b", "/abs", ".."] {
        assert_eq!(worktree::add(&git, &home.0, "feat/x", bad).state, "blocked", "{bad}");
    }
    assert_eq!(worktree::add(&git, &home.0, "bad..name", "x").state, "blocked");
    assert_eq!(worktree::add(&git, &home.0, "-x", "x").state, "blocked");
    assert!(!home.0.join("escape").exists());
    // 목록: 새 워크트리가 보이고, 주 브랜치가 앞서 나가면 정리 제안(지우는 동작은 없다)
    write(&git.root.join("a.txt"), "main moves\n");
    g(&git.root, &["commit", "-q", "-am", "move"]);
    let v = worktree::list(&git, &git.root, chrono::Utc::now().timestamp());
    assert_eq!(v.state, "ok");
    assert_eq!(v.items.len(), 2);
    assert!(v.items[0].main && v.items[0].current);
    assert!(v.items[1].suggest.as_deref().unwrap().contains("main 에 들어 있습니다"), "{:?}", v.items[1]);
    assert!(made.is_dir(), "목록·제안은 아무것도 지우지 않는다");
}

#[cfg(unix)]
#[test]
fn worktree_base_symlink_outside_home_is_refused() {
    let home = tmp("wtlink");
    let other = tmp("wtlink-out");
    let git = repo(&home.0, "proj");
    std::os::unix::fs::symlink(&other.0, home.0.join("proj.worktrees")).unwrap();
    let out = worktree::add(&git, &home.0, "feat/x", "x");
    assert_eq!(out.state, "blocked", "{out:?}");
    assert!(std::fs::read_dir(&other.0).unwrap().next().is_none(), "밖 폴더에 아무것도 만들지 않았다");
}

// ── 경계(소스 검사) ───────────────────────────────────────────────────────

/// 훅을 건너뛰는 옵션 · 원격 쓰기 · 워크트리 지우기를 인자로 쓰지 않는다
#[test]
fn no_hook_skip_remote_or_removal_args() {
    for (name, src) in [
        ("commit.rs", include_str!("commit.rs")),
        ("worktree.rs", include_str!("worktree.rs")),
        ("status.rs", include_str!("status.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("run.rs", include_str!("run.rs")),
    ] {
        for bad in ["\"--no-verify\"", "\"-n\"", "\"push\"", "\"pull\"", "\"fetch\"", "\"remove\"", "\"prune\"", "\"reset\"", "\"--force\"", "\"-f\""] {
            assert!(!src.contains(bad), "{name} 에 {bad} 인자가 있다");
        }
    }
    let c: Vec<&str> = commit::commit_args("m");
    assert!(c.contains(&"--only") && !c.iter().any(|a| *a == "--no-verify" || *a == "-n" || *a == "-a" || *a == "--all"));
    assert!(!commit::add_args().iter().any(|a| *a == "-A" || *a == "--all" || *a == "." || *a == "-u"));
    assert!(run::SAFE_ARGS.contains(&"--literal-pathspecs") && run::SAFE_ARGS.contains(&"core.fsmonitor=false"));
}

/// 폰 RPC 에는 잇지 않는다(데스크톱 화면 전용)
#[test]
fn not_reachable_from_phone() {
    for src in [
        include_str!("../relay/rpc.rs"),
        include_str!("../relay/sess_rpc.rs"),
        include_str!("../relay/cmd_rpc.rs"),
        include_str!("../relay/ctl_rpc.rs"),
        include_str!("../relay/mod.rs"),
    ] {
        assert!(!src.contains("crate::git::") && !src.contains("git_commit") && !src.contains("git_status"));
    }
}

