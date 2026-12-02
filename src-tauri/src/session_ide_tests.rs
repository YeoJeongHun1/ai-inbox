//! IDE 확장 통로 시험 — 알림 파일 믿기(형식·권한·산 PID) · 가짜 확장(유닉스 소켓)으로 `session_live::inject` 를 끝까지(같은 넣기 판단 · via `ide`)
//! · 찾기·까닭 · IDE 찾기·설치 판 · 확장 파일(vsix — 원본 그대로 · 같은 바이트). 실제 IDE 로 도는 시험은 `live_e2e_ide_*`(#[ignore] —
//! 격리 IDE 를 띄운 실측 도구가 환경 변수로 부른다).
use super::*;
#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
use crate::session_live::{inject, Term};
use serde_json::json;

struct Tmp(PathBuf);
impl Tmp {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp_dir(name: &str) -> Tmp {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("cib-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    Tmp(p)
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn file_json(pid: i64, sock: &Path, app: &str) -> String {
    json!({"v": 1, "ide": "Cursor", "app": app, "ver": "1.128.0", "ext": "0.1.0", "pid": pid, "sock": sock, "token": TOKEN, "at": "2026-10-14T00:00:00Z"})
        .to_string()
}

#[cfg(unix)]
fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn notice_file_needs_the_exact_shape() {
    let me = std::process::id() as i64;
    let ok = parse_file(&file_json(me, Path::new("/x/ide-bridge/cursor-1.sock"), "cursor")).unwrap();
    assert_eq!((ok.ide.as_str(), ok.app.as_str(), ok.pid), ("Cursor", "cursor", me));
    let base: Value = serde_json::from_str(&file_json(me, Path::new("/x/s.sock"), "cursor")).unwrap();
    let bad = |k: &str, v: Value| {
        let mut b = base.clone();
        b[k] = v;
        parse_file(&b.to_string())
    };
    assert!(bad("v", json!(2)).is_none());
    assert!(bad("token", json!("short")).is_none());
    assert!(bad("token", json!("z".repeat(64))).is_none());
    assert!(bad("sock", json!("relative.sock")).is_none());
    assert!(bad("app", json!("Cursor App")).is_none());
    assert!(bad("app", json!("")).is_none());
    assert!(bad("pid", json!(1)).is_none());
    assert!(bad("ide", json!("a\u{1b}[31m")).is_some_and(|b| b.ide.is_empty()), "제어 글자가 든 이름은 비운다");
    assert!(parse_file("not json").is_none());
}

#[cfg(unix)]
#[test]
fn only_private_files_of_live_windows_are_trusted() {
    let d = tmp_dir("trust");
    let dir = d.path().join(DIR);
    std::fs::create_dir_all(&dir).unwrap();
    chmod(&dir, 0o700);
    let me = std::process::id() as i64;
    let write = |name: &str, body: &str, mode: u32| {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        chmod(&p, mode);
    };
    write("cursor-1.json", &file_json(me, &dir.join("a.sock"), "cursor"), 0o600);
    write("vscode-2.json", &file_json(me, &dir.join("b.sock"), "vscode"), 0o644); // 남이 읽을 수 있음
    write("windsurf-3.json", &file_json(999_999, &dir.join("c.sock"), "windsurf"), 0o600); // 꺼진 창
    write("big-4.json", &format!("{}{}", file_json(me, &dir.join("d.sock"), "vscode"), " ".repeat(9000)), 0o600);
    std::os::unix::fs::symlink(dir.join("cursor-1.json"), dir.join("link-5.json")).unwrap();
    let got = bridges_in(&dir);
    assert_eq!(got.iter().map(|b| b.app.as_str()).collect::<Vec<_>>(), vec!["cursor"]);
    // 폴더가 남에게 열려 있으면 아무것도 믿지 않는다
    chmod(&dir, 0o755);
    assert!(bridges_in(&dir).is_empty());
    assert!(bridges_in(&d.path().join("none")).is_empty());
}

// ── 가짜 확장: 유닉스 소켓 · 같은 규격 · Claude Code 입력 칸 흉내 ─────────────────

#[cfg(unix)]
#[derive(Default)]
struct Ext {
    input: String,
    mode: usize,
    lines: Vec<String>,
    ops: Vec<String>,
    screen: bool,
    why: &'static str,
    /// 화면 줄 수(없으면 전부) — history 를 주면 전부
    rows: Option<usize>,
    /// 다시 그리기로 지난 줄이 지워지는 꼴
    no_history: bool,
}

#[cfg(unix)]
const CYCLE: [&str; 4] = ["? for shortcuts", "⏵⏵ accept edits on (shift+tab to cycle)", "⏸ plan mode on (shift+tab to cycle)", "⏵⏵ auto mode on (shift+tab to cycle)"];

#[cfg(unix)]
impl Ext {
    fn render(&self) -> String {
        let rule = "─".repeat(40);
        format!("{}\n\n{rule}\n❯ {}\n{rule}\n  {}", self.lines.join("\n"), self.input, CYCLE[self.mode])
    }
    fn handle(&mut self, req: &Value) -> Value {
        if req["v"] != json!(1) || req["token"] != json!(TOKEN) {
            return json!({"ok": false, "error": "unauthorized"});
        }
        let op = req["op"].as_str().unwrap_or("");
        self.ops.push(match op {
            "text" => format!("text:{}", req["data"].as_str().unwrap_or("")),
            "key" => format!("key:{}", req["key"].as_str().unwrap_or("")),
            "screen" if req.get("history").is_some() => "screen+history".into(),
            o => o.to_string(),
        });
        match op {
            "find" => {
                if req["pids"].as_array().is_some_and(|a| a.contains(&json!(4242))) {
                    let mut t = json!({"id": "t1", "name": "zsh", "shell_pid": 4242, "screen": self.screen});
                    if !self.screen {
                        t["why"] = json!(self.why);
                    }
                    json!({"ok": true, "term": t})
                } else {
                    json!({"ok": true, "term": null})
                }
            }
            "screen" if self.screen => {
                let all = self.render();
                let text = match (self.rows, req.get("history")) {
                    (Some(n), None) => {
                        let lines: Vec<&str> = all.lines().collect();
                        lines[lines.len().saturating_sub(n)..].join("\n")
                    }
                    _ => all,
                };
                json!({"ok": true, "text": text, "cols": 40, "rows": 12})
            }
            "screen" => json!({"ok": false, "error": "no_screen", "why": self.why}),
            "text" if self.screen => {
                self.input.push_str(req["data"].as_str().unwrap_or(""));
                json!({"ok": true})
            }
            "key" if self.screen => {
                match req["key"].as_str() {
                    Some("Enter") => {
                        let cmd = std::mem::take(&mut self.input);
                        if let Some(v) = cmd.strip_prefix("/effort ") {
                            if self.no_history {
                                // 화면이 넘치면 Claude Code 가 지난 줄을 지우고 다시 그린다 — 옛 결과는 사라진다
                                self.lines.clear();
                            }
                            self.lines.push(format!("❯ {cmd}"));
                            self.lines.push(format!("  ⎿  Set effort level to {v} (saved as your default for new sessions):"));
                            self.lines.push("     Comprehensive implementation".into());
                        }
                    }
                    Some("BTab") => self.mode = (self.mode + 1) % CYCLE.len(),
                    Some("BSpace") => {
                        self.input.pop();
                    }
                    _ => {}
                }
                json!({"ok": true})
            }
            _ => json!({"ok": false, "error": "no_screen"}),
        }
    }
}

#[cfg(unix)]
fn serve(dir: &Path, ext: std::sync::Arc<std::sync::Mutex<Ext>>) -> Bridge {
    use std::os::unix::net::UnixListener;
    let sock = dir.join("cursor-1.sock");
    let l = UnixListener::bind(&sock).unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let ext = ext.clone();
            std::thread::spawn(move || {
                let mut w = s.try_clone().unwrap();
                for line in BufReader::new(s).lines().map_while(Result::ok) {
                    let req: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let res = ext.lock().unwrap().handle(&req);
                    if writeln!(w, "{res}").is_err() {
                        break;
                    }
                }
            });
        }
    });
    let f = dir.join("cursor-1.json");
    std::fs::write(&f, file_json(std::process::id() as i64, &sock, "cursor")).unwrap();
    chmod(&f, 0o600);
    chmod(dir, 0o700);
    parse_file(&std::fs::read_to_string(&f).unwrap()).unwrap()
}

#[cfg(unix)]
fn ext_with(screen: bool, why: &'static str) -> (Tmp, PathBuf, std::sync::Arc<std::sync::Mutex<Ext>>) {
    let d = tmp_dir("ext");
    let dir = d.path().join(DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let ext = std::sync::Arc::new(std::sync::Mutex::new(Ext { screen, why, lines: vec!["claude".into()], ..Default::default() }));
    serve(&dir, ext.clone());
    (d, dir, ext)
}

#[cfg(unix)]
#[test]
fn find_asks_every_window_and_reports_why_a_screen_is_unreadable() {
    let (_d, dir, ext) = ext_with(false, "untracked");
    assert!(find_in(&dir, &[1111, 2222]).is_none(), "조상 셸이 없는 PID");
    assert!(find_in(&dir, &[]).is_none());
    let f = find_in(&dir, &[5555, 4242, 300]).unwrap();
    assert_eq!((f.ide.as_str(), f.screen, f.why.as_deref(), f.term.id.as_str()), ("Cursor", false, Some("untracked"), "t1"));
    assert!(why_text(f.why.as_deref(), &f.ide).contains("확장이 켜지기 전에 시작한 세션"));
    assert_eq!(why_code(Some("untracked")), "untracked");
    assert_eq!(why_code(Some("no_size")), "unreadable");
    // 화면을 못 읽는 터미널에는 넣기 요청도 거절된다(확장 쪽 규칙)
    assert!(!f.term.text("/model opus"));
    assert!(f.term.screen().is_none());
    assert_eq!(f.term.via(), "ide");
    assert!(ext.lock().unwrap().ops.iter().all(|o| !o.starts_with("key")));
}

#[cfg(unix)]
#[test]
fn a_wrong_token_is_refused_by_the_extension() {
    let (_d, dir, _ext) = ext_with(true, "");
    let mut b = bridges_in(&dir).pop().unwrap();
    b.token = "f".repeat(64);
    assert_eq!(call(&b, json!({"op": "hello"})).unwrap_err(), "unauthorized");
}

#[cfg(unix)]
#[test]
fn effort_and_mode_go_through_the_extension_with_the_same_checks() {
    let (d, dir, ext) = ext_with(true, "");
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let f = find_in(&dir, &[4242]).unwrap();
    assert!(f.screen);
    let a = inject(&f.term, "effort", "low", None, &settings);
    assert_eq!((a.applied, a.via), ("now", Some("ide")), "{a:?}");
    let a = inject(&f.term, "mode", "plan", None, &settings);
    assert_eq!((a.applied, a.via), ("now", Some("ide")), "{a:?}");
    let e = ext.lock().unwrap();
    let typed: Vec<&String> = e.ops.iter().filter(|o| o.starts_with("text") || o.starts_with("key")).collect();
    assert_eq!(typed, vec!["text:/effort low", "key:Enter", "key:BTab", "key:BTab"]);
    assert_eq!(e.mode, 2);
    assert_eq!(serde_json::to_value(&a).unwrap()["via"], json!("ide"));
}

/// 기록 파일이 늦게 써져도(실측 — Cursor 에서 4초 넘게) 화면에 새 결과 문구가 보이면 들어간 것으로 본다
#[cfg(unix)]
#[test]
fn a_late_transcript_falls_back_to_the_result_line_on_screen() {
    let (d, dir, _ext) = ext_with(true, "");
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let transcript = d.path().join("t.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let f = find_in(&dir, &[4242]).unwrap();
    let a = inject(&f.term, "effort", "high", Some(&transcript), &settings);
    assert_eq!((a.applied, a.via), ("now", Some("ide")), "{a:?}");
}

/// 좁은 화면에서 새 결과가 옛 결과를 화면 위로 밀어내도(화면 속 문구 수 그대로) 지난 줄까지 세어 들어간 것으로 본다(실측 — Cursor 61×16)
#[cfg(unix)]
#[test]
fn a_result_that_pushes_the_old_one_off_screen_is_still_counted() {
    let (d, dir, ext) = ext_with(true, "");
    ext.lock().unwrap().rows = Some(7);
    ext.lock().unwrap().lines = vec!["  ⎿  Set effort level to low".into(), "x".into()];
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let transcript = d.path().join("t.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let f = find_in(&dir, &[4242]).unwrap();
    let a = inject(&f.term, "effort", "high", Some(&transcript), &settings);
    assert_eq!((a.applied, a.via), ("now", Some("ide")), "{a:?}");
    assert!(ext.lock().unwrap().ops.iter().any(|o| o == "screen+history"), "결과 문구는 지난 줄까지 센다");
}

/// 화면이 넘쳐 지난 줄이 지워지고(결과 문구 수가 그대로 · 기록도 늦음) 다시 그려져도, 입력 칸 바로 위의 "❯ 친 명령 / ⎿ 결과" 로 들어간 것을 안다(실측 — Cursor 61×16)
#[cfg(unix)]
#[test]
fn a_redrawn_screen_is_judged_by_the_echo_and_result_above_the_input() {
    let (d, dir, ext) = ext_with(true, "");
    {
        let mut e = ext.lock().unwrap();
        e.no_history = true;
        e.lines = vec!["❯ /effort low".into(), "  ⎿  Set effort level to low (saved as your default for new sessions):".into()];
    }
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let transcript = d.path().join("t.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let f = find_in(&dir, &[4242]).unwrap();
    let a = inject(&f.term, "effort", "high", Some(&transcript), &settings);
    assert_eq!((a.applied, a.via), ("now", Some("ide")), "{a:?}");
}

#[test]
fn screen_verdict_needs_the_echo_of_the_typed_command() {
    use crate::session_live::{above_input, screen_verdict};
    let rule = "─".repeat(30);
    let screen = |body: &str| format!("{body}\n\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts");
    let ok = above_input(&screen("❯ /effort high\n  ⎿  Set effort level to high (saved as your default\n     for new sessions)\n                ● high · /effort"));
    assert_eq!(screen_verdict(&ok, "/effort high", "effort"), Some(Ok(())));
    assert_eq!(screen_verdict(&ok, "/effort low", "effort"), None, "다른 명령의 결과");
    let bad = above_input(&screen("❯ /effort ultra\n  ⎿  Invalid argument: ultra. Valid options are: low, medium"));
    assert!(screen_verdict(&bad, "/effort ultra", "effort").unwrap().unwrap_err().contains("Invalid argument"));
    let none = above_input(&screen("hello"));
    assert_eq!(screen_verdict(&none, "/effort high", "effort"), None);
    assert!(above_input("no input box here").is_empty());
}

#[cfg(unix)]
#[test]
fn a_draft_in_the_ide_input_is_not_sent_as_a_prompt() {
    let (d, dir, ext) = ext_with(true, "");
    ext.lock().unwrap().input = "쓰던 글".into();
    let settings = d.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let f = find_in(&dir, &[4242]).unwrap();
    // 가짜 확장은 Ctrl+S(보관)를 모른다 — 쓰던 글을 비켜 두지 못하면 친 만큼 지우고 넣지 않는다(Enter 없음 · 쓰던 글 그대로)
    let a = inject(&f.term, "effort", "low", None, &settings);
    assert_eq!(a.applied, "failed", "{a:?}");
    let e = ext.lock().unwrap();
    assert!(!e.ops.iter().any(|o| o == "key:Enter"), "{:?}", e.ops);
    assert_eq!(e.input, "쓰던 글");
}

// ── 까닭 글 · 터미널 이름 ─────────────────────────────────────────────────────

#[test]
fn reasons_point_vscode_family_terminals_to_the_extension() {
    for h in ["Cursor", "VS Code", "Windsurf", "VSCodium"] {
        assert!(vscode_family(h));
        let r = crate::session_live::no_path_reason(h);
        assert!(r.contains("IDE 확장") && r.contains("다음 이어 실행 때"), "{r}");
    }
    for h in ["iTerm2", "Terminal", "JetBrains", "이 터미널", "tmux"] {
        assert!(!vscode_family(h));
        assert!(crate::session_live::no_path_reason(h).contains("tmux 안에서 실행하면"));
    }
    use crate::session_live::host_name;
    assert_eq!(host_name("/Applications/Windsurf.app/Contents/Frameworks/Windsurf Helper.app/Contents/MacOS/Windsurf Helper"), Some("Windsurf"));
    assert_eq!(host_name("/Applications/VSCodium.app/Contents/Frameworks/VSCodium Helper.app/Contents/MacOS/VSCodium Helper"), Some("VSCodium"));
    assert_eq!(host_name("/Applications/Cursor.app/Contents/Frameworks/Cursor Helper (Plugin).app/Contents/MacOS/Cursor Helper (Plugin)"), Some("Cursor"));
    assert_eq!(host_name("/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper"), Some("VS Code"));
    for why in [Some("untracked"), Some("no_shell_integration"), Some("no_size"), None] {
        assert!(why_text(why, "Cursor").contains("다음 이어 실행 때") || why == Some("untracked"));
    }
}

#[test]
fn ancestors_start_at_the_pid_and_stop_before_init() {
    let me = std::process::id() as i64;
    let a = ancestors(me);
    assert_eq!(a.first(), Some(&me));
    assert!(a.len() >= 2 && a.len() <= 16, "{a:?}");
    assert!(!a.contains(&1) && !a.contains(&0));
    assert!(ancestors(1).is_empty());
}

// ── IDE 찾기 · 설치된 판 ───────────────────────────────────────────────────────

#[test]
fn installed_version_skips_obsolete_and_incomplete_folders() {
    let d = tmp_dir("extdir");
    let ext = d.path();
    for (v, complete) in [("0.1.0", true), ("0.2.0", true), ("0.10.1", true), ("0.11.0", false)] {
        let p = ext.join(format!("{EXT_ID}-{v}"));
        std::fs::create_dir_all(&p).unwrap();
        if complete {
            std::fs::write(p.join("package.json"), "{}").unwrap();
        }
    }
    std::fs::create_dir_all(ext.join("other.ext-9.9.9")).unwrap();
    assert_eq!(installed_in(ext).as_deref(), Some("0.10.1"));
    std::fs::write(ext.join(".obsolete"), json!({format!("{EXT_ID}-0.10.1"): true}).to_string()).unwrap();
    assert_eq!(installed_in(ext).as_deref(), Some("0.2.0"));
    assert_eq!(installed_in(&ext.join("none")), None);
}

#[test]
fn rows_list_only_ides_present_on_this_pc() {
    let d = tmp_dir("rows");
    let home = d.path();
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("windsurf"), "#!/bin/sh\n").unwrap();
    let cur = home.join(".cursor/extensions").join(format!("{EXT_ID}-0.0.9"));
    std::fs::create_dir_all(&cur).unwrap();
    std::fs::write(cur.join("package.json"), "{}").unwrap();
    let b = parse_file(&file_json(std::process::id() as i64, Path::new("/x/a.sock"), "cursor")).unwrap();
    let path = std::ffi::OsString::from(bin.as_os_str());
    let rows = rows(home, Some(&path), &[b.clone(), b]);
    let cursor = rows.iter().find(|r| r.id == "cursor").unwrap();
    assert_eq!((cursor.installed.as_deref(), cursor.connected), (Some("0.0.9"), 2));
    assert_eq!(cursor.bundled, bundled_version());
    let ws = rows.iter().find(|r| r.id == "windsurf").unwrap();
    assert!(ws.cli && ws.installed.is_none() && ws.connected == 0);
    assert!(rows.iter().all(|r| r.id != "codium" || r.cli), "이 PC 에 없는 IDE 는 줄이 없다");
}

// ── 확장 파일(vsix) ────────────────────────────────────────────────────────────

/// 압축 없는 zip 읽기(시험용) — 중앙 목록에서 (이름, 내용) · CRC 대조
fn unzip(z: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u16_at = |i: usize| u16::from_le_bytes([z[i], z[i + 1]]) as usize;
    let u32_at = |i: usize| u32::from_le_bytes([z[i], z[i + 1], z[i + 2], z[i + 3]]) as usize;
    let eocd = z.len() - 22;
    assert_eq!(u32_at(eocd), 0x0605_4b50);
    let (n, mut p) = (u16_at(eocd + 10), u32_at(eocd + 16));
    let mut out = Vec::new();
    for _ in 0..n {
        assert_eq!(u32_at(p), 0x0201_4b50);
        let (method, crc, size, nlen, off) = (u16_at(p + 10), u32_at(p + 16), u32_at(p + 24), u16_at(p + 28), u32_at(p + 42));
        assert_eq!(method, 0);
        let name = String::from_utf8(z[p + 46..p + 46 + nlen].to_vec()).unwrap();
        assert_eq!(u32_at(off), 0x0403_4b50);
        let data_at = off + 30 + u16_at(off + 26) + u16_at(off + 28);
        let data = z[data_at..data_at + size].to_vec();
        assert_eq!(crc32(&data) as usize, crc, "{name}");
        out.push((name, data));
        p += 46 + nlen;
    }
    out
}

#[test]
fn crc32_matches_the_standard_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}

#[test]
fn vsix_holds_the_extension_sources_unchanged_and_is_reproducible() {
    let z = vsix();
    assert_eq!(z, vsix(), "같은 원본이면 같은 바이트");
    let files = unzip(&z);
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names[..2], ["extension.vsixmanifest", "[Content_Types].xml"]);
    assert!(names.contains(&"extension/package.json") && names.contains(&"extension/LICENSE.txt"));
    // 원본 폴더와 바이트 단위로 같다(묶을 때 빠뜨리거나 바꾼 파일이 없다)
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("ide").join("vscode");
    for (name, data) in &files {
        if let Some(rel) = name.strip_prefix("extension/").filter(|r| *r != "LICENSE.txt") {
            assert_eq!(&std::fs::read(root.join(rel)).unwrap(), data, "{rel}");
        }
    }
    // 확장이 부르는 파일(lib · vendor)이 전부 들어 있다 — 원본 폴더의 .js 를 빠짐없이
    for sub in ["lib", "vendor"] {
        for e in std::fs::read_dir(root.join(sub)).unwrap().flatten() {
            let n = format!("extension/{sub}/{}", e.file_name().to_string_lossy());
            assert!(names.contains(&n.as_str()), "{n} 가 vsix 에 없다");
        }
    }
    let manifest = String::from_utf8(files[0].1.clone()).unwrap();
    let ver = bundled_version();
    assert!(!ver.is_empty());
    assert!(manifest.contains(&format!(r#"Id="conoti-ide-bridge" Version="{ver}" Publisher="conoti""#)), "{manifest}");
    assert!(manifest.contains(r#"Microsoft.VisualStudio.Code.Engine" Value="^1.93.0""#));
    let pkg: Value = serde_json::from_slice(EXT_PACKAGE_JSON).unwrap();
    assert_eq!(format!("{}.{}", pkg["publisher"].as_str().unwrap(), pkg["name"].as_str().unwrap()), EXT_ID);
    assert_eq!(pkg["main"], json!("./extension.js"));
}

#[test]
fn extension_sources_hold_no_personal_paths() {
    for (name, data) in EXT_FILES.iter() {
        if name.contains("vendor/") {
            continue;
        }
        // 유지 이름(identifier `com.yeojeonghun.ai-inbox`)은 빼고 본다 — 로그인 이름이 그 일부일 수 있다
        let t = String::from_utf8_lossy(data).replace(crate::paths::IDENTIFIER, "");
        let me = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let mine: &[&str] = if me.chars().count() >= 3 { &[me.as_str()] } else { &[] };
        for bad in ["/Users/", "/home/", "Desktop/", ".cache/", "@gmail"].iter().chain(mine) {
            assert!(!t.contains(bad), "{name} 에 {bad}");
        }
    }
}

// ── 실측(격리 IDE · 실제 claude — 실측 도구가 부른다) ─────────────────────────────

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// 격리 IDE 의 통합 터미널에서 도는 실제 claude 에 앱의 넣기 전 과정(`session_live::apply`)을 돌린다 —
/// CLAUDE_CONFIG_DIR(격리 HOME 의 .claude) · AI_INBOX_DATA_DIR(확장이 알린 폴더) · CONOTI_LIVE_SID · CONOTI_LIVE_SETTINGS
#[test]
#[ignore]
fn live_e2e_ide_apply_full_path() {
    let (Some(sid), Some(settings)) = (env("CONOTI_LIVE_SID"), env("CONOTI_LIVE_SETTINGS")) else { return };
    let transcript = crate::session_live::find_transcript(&crate::paths::projects_dir(), &sid);
    let before: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap_or_default()).unwrap_or(Value::Null);
    let t = crate::session_live::term_of(&sid);
    println!("term_of = {t:?}");
    for (field, value) in [("effort", "low"), ("mode", "plan"), ("model", "claude-haiku-5-5"), ("mode", "default"), ("effort", "high")] {
        let a = crate::session_live::Ask {
            sid: sid.clone(),
            field: field.into(),
            value: Some(value.into()),
            agent: crate::session_ctl::Agent::Claude,
            on: true,
            transcript: transcript.clone(),
        };
        let r = crate::session_live::apply(&a);
        println!("{field}={value} → {r:?}");
        assert_eq!((r.applied, r.via), ("now", Some("ide")), "{field}={value}: {r:?}");
        if field == "mode" {
            let t = crate::session_live::term_of(&sid).unwrap();
            assert_eq!(t.mode, Some(value), "화면 아래 줄의 모드");
        }
    }
    let after: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap_or_default()).unwrap_or(Value::Null);
    assert_eq!(before.get("model"), after.get("model"), "새 세션 기본값(model)은 넣기 전 값");
    assert_eq!(before.get("modelSettings"), after.get("modelSettings"), "새 세션 기본값(modelSettings)은 넣기 전 값");
    let t = crate::session_live::term_of(&sid).unwrap();
    assert!(t.can && t.ide_ext == Some("ok"), "{t:?}");
}

/// 실측 도구용 — 앱이 묶는 확장 파일을 CONOTI_VSIX_OUT 에 쓴다(격리 IDE 에 `--install-extension` 으로 넣어 본다)
#[test]
#[ignore]
fn live_write_vsix() {
    let Some(out) = env("CONOTI_VSIX_OUT") else { return };
    std::fs::write(&out, vsix()).unwrap();
}

/// 실측 도구용 — 확장이 없거나(`missing`) 세션보다 늦게 켜진(`untracked`) IDE 터미널: 보기의 `ide_ext` 와 바로 넣기의 까닭 · 키를 넣지 않음.
/// CLAUDE_CONFIG_DIR · AI_INBOX_DATA_DIR · CONOTI_LIVE_SID · CONOTI_LIVE_EXPECT(missing|untracked)
#[test]
#[ignore]
fn live_e2e_ide_expect_state() {
    let (Some(sid), Some(expect)) = (env("CONOTI_LIVE_SID"), env("CONOTI_LIVE_EXPECT")) else { return };
    let t = crate::session_live::term_of(&sid).unwrap();
    println!("term_of = {t:?}");
    assert_eq!((t.can, t.ide_ext), (false, Some(if expect == "missing" { "missing" } else { "untracked" })));
    let a = crate::session_live::Ask {
        sid: sid.clone(),
        field: "effort".into(),
        value: Some("low".into()),
        agent: crate::session_ctl::Agent::Claude,
        on: true,
        transcript: None,
    };
    let r = crate::session_live::apply(&a);
    println!("apply = {r:?}");
    assert_eq!(r.applied, "failed");
    let why = r.reason.unwrap_or_default();
    assert!(why.contains(if expect == "missing" { "IDE 확장" } else { "확장이 켜지기 전에 시작한 세션" }), "{why}");
}

/// 실측 도구용 — IDE 입력 칸에 쓰던 글이 있을 때: Ctrl+S 로 비켜 두고 넣은 뒤 글이 그대로 돌아온다(보내지 않음).
/// CLAUDE_CONFIG_DIR · AI_INBOX_DATA_DIR · CONOTI_LIVE_SID · CONOTI_LIVE_SETTINGS · CONOTI_LIVE_DRAFT
#[test]
#[ignore]
fn live_e2e_ide_draft_is_kept() {
    let (Some(sid), Some(settings), Some(draft)) = (env("CONOTI_LIVE_SID"), env("CONOTI_LIVE_SETTINGS"), env("CONOTI_LIVE_DRAFT")) else { return };
    let reg = crate::session_live::reg_in(&crate::paths::registry_dir(), &sid).unwrap();
    let f = find(reg.pid).unwrap();
    assert!(f.screen);
    assert!(f.term.text(&draft));
    std::thread::sleep(std::time::Duration::from_millis(500));
    let input = |t: &IdeTerm| crate::session_live::parse(&t.screen().unwrap_or_default()).input;
    assert_eq!(input(&f.term).as_deref(), Some(draft.as_str()), "쓰던 글이 입력 칸에");
    let transcript = crate::session_live::find_transcript(&crate::paths::projects_dir(), &sid);
    let r = inject(&f.term, "effort", "medium", transcript.as_deref(), Path::new(&settings));
    println!("draft → {r:?}");
    assert_eq!((r.applied, r.via), ("now", Some("ide")), "{r:?}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(input(&f.term).as_deref(), Some(draft.as_str()), "쓰던 글이 그대로 돌아온다(보내지 않음)");
    for _ in 0..draft.chars().count() {
        f.term.key("BSpace");
    }
}

/// 확장 파일은 데이터 폴더(700) 아래 새 무작위 이름 · 600 · 새로 만들 때만(있는 파일·링크는 따르지 않는다)
#[test]
fn vsix_tmp_is_private_new_and_unique() {
    let d = tmp_dir("vsixtmp");
    let a = write_vsix_tmp(d.path()).unwrap();
    let b = write_vsix_tmp(d.path()).unwrap();
    assert_ne!(a, b);
    assert!(a.starts_with(d.path().join("ide-vsix")));
    assert_eq!(std::fs::read(&a).unwrap(), vsix());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(d.path().join("ide-vsix")).unwrap().permissions().mode() & 0o777, 0o700);
    }
}
