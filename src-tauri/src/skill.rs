//! Claude Code·Codex 세션 스킬(`conoti-sessions`) 설치·제거 — 훅 설치(`install.rs`)가 함께 부른다.
//!
//! - 원본은 레포의 `src-tauri/skills/conoti-sessions/`(경로·계정 없음). 설치본에만 절대경로를 채운다(실행 파일·데이터 폴더·래퍼 위치).
//! - 두 도구가 **같은 SKILL.md 원본**을 쓴다. 설치본은 저마다 자기 폴더의 래퍼를 가리킨다.
//!   - Claude Code: `<CLAUDE_CONFIG_DIR 또는 ~/.claude>/skills/conoti-sessions/` — frontmatter `allowed-tools` 가 그 래퍼만 허용
//!   - Codex: `<CODEX_HOME 또는 ~/.codex>/skills/conoti-sessions/` + `rules/conoti-ai.rules`(그 래퍼 한 줄 `prefix_rule … allow`)
//! - **그 PC 에 있는 도구에만** 만든다(설정 폴더가 있을 때). 사용자 파일은 덮지 않는다: 표식(`.conoti-ai-skill`)이 없는 같은 이름 폴더,
//!   표식 줄이 없는 같은 이름 규칙 파일은 그대로 두고 `foreign` 으로 알린다. 지우기도 표식이 있는 우리 것만.
//! - 앱이 켜질 때 `<데이터 폴더>/cli-path`(600)에 지금 실행 파일을 적는다 — 래퍼가 먼저 이것을 보므로 앱 폴더가 바뀌어도 스킬을 고칠 필요가 없다.
//!   이미 설치한 사람만, 판(표식 숫자)이나 내용이 바뀌었으면 다시 쓴다([`refresh_if_installed`]).
//! - 쓰기는 임시 파일(600 — 래퍼는 700) → rename. 스킬은 settings.json 을 고치지 않는다.

use std::path::{Path, PathBuf};

use serde::Serialize;

pub const NAME: &str = "conoti-sessions";
/// 설치본 판 — 원본(SKILL.md·래퍼)을 바꾸면 올린다(이미 설치한 사람의 사본을 다시 쓴다)
pub const VERSION: u32 = 3;
pub const MARKER: &str = ".conoti-ai-skill";
pub const RULES_FILE: &str = "conoti-ai.rules";
/// 규칙 파일 첫 줄 — 이 줄이 있어야 우리 파일로 본다
const RULES_MARK: &str = "# conoti-ai-skill";
pub const CLI_PATH_FILE: &str = "cli-path";

const SKILL_MD: &str = include_str!("../skills/conoti-sessions/SKILL.md");
const WRAPPER_SH: &str = include_str!("../skills/conoti-sessions/scripts/conoti-session");
const WRAPPER_CMD: &str = include_str!("../skills/conoti-sessions/scripts/conoti-session.cmd");

/// 도구별 상태: installed · absent(설치 안 됨) · no_tool(그 도구가 이 PC 에 없음) · foreign(같은 이름의 남의 것 — 손대지 않음) · error
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SkillStatus {
    pub claude: &'static str,
    pub codex: &'static str,
    /// Codex 규칙 파일(래퍼 허용 한 줄)
    pub codex_rule: &'static str,
}

/// 설치에 쓰는 값 — 시험은 임시 폴더를 넣는다
#[derive(Clone, Debug)]
pub struct Targets {
    /// 도구 설정 폴더(그 폴더가 있을 때만 Some)
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub data_dir: PathBuf,
    /// 지금 실행 파일(래퍼의 대체 경로)
    pub exe: String,
    pub windows: bool,
}

impl Targets {
    pub fn current() -> Targets {
        let claude = Some(crate::paths::claude_dir()).filter(|d| d.is_dir());
        let codex = Some(crate::paths::codex_dir()).filter(|d| d.is_dir());
        Targets { claude, codex, data_dir: crate::paths::data_dir(), exe: crate::install::exe_string(), windows: cfg!(windows) }
    }
}

fn skill_dir(tool_dir: &Path) -> PathBuf {
    tool_dir.join("skills").join(NAME)
}

fn rules_path(codex_dir: &Path) -> PathBuf {
    codex_dir.join("rules").join(RULES_FILE)
}

/// 래퍼 이름 — Windows 의 Codex(PowerShell)는 .cmd, 그 밖(Claude Code 의 Git Bash 포함)은 sh
fn wrapper_name(windows: bool, codex: bool) -> &'static str {
    if windows && codex {
        "conoti-session.cmd"
    } else {
        "conoti-session"
    }
}

/// 경로를 슬래시로(Windows — Git Bash·PowerShell 모두 받는다)
fn slashed(p: &Path, windows: bool) -> String {
    let s = p.to_string_lossy().into_owned();
    if windows {
        s.replace('\\', "/")
    } else {
        s
    }
}

/// sh 작은따옴표 글
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 설치본 파일들(상대 경로, 내용, 실행 파일인가)
fn files_for(dir: &Path, t: &Targets, codex: bool) -> Vec<(PathBuf, String, bool)> {
    let wrapper = dir.join("scripts").join(wrapper_name(t.windows, codex));
    let cli = slashed(&wrapper, t.windows);
    let data = t.data_dir.to_string_lossy().into_owned();
    let md = SKILL_MD.replace("{{CLI}}", &cli);
    let mut out = vec![(PathBuf::from("SKILL.md"), md, false)];
    if t.windows && codex {
        let cmd = WRAPPER_CMD.replace("{{EXE}}", &t.exe.replace('/', "\\")).replace("{{DATA_DIR}}", &data);
        out.push((PathBuf::from("scripts").join("conoti-session.cmd"), cmd.replace('\n', "\r\n"), true));
    } else {
        let sh = WRAPPER_SH.replace("{{DATA_DIR}}", &sh_quote(&slashed(&t.data_dir, t.windows))).replace("{{EXE}}", &sh_quote(&t.exe));
        out.push((PathBuf::from("scripts").join("conoti-session"), sh, true));
    }
    out.push((PathBuf::from(MARKER), format!("{VERSION}\n"), false));
    out
}

/// 그 폴더가 우리 설치본인가(표식 파일) — 판 숫자
fn marker_version(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join(MARKER)).ok()?.trim().parse().ok()
}

/// 폴더 상태: None = 없음 · Some(true) = 우리 것 · Some(false) = 남의 것
pub(crate) fn owned(dir: &Path) -> Option<bool> {
    if !dir.exists() {
        return None;
    }
    Some(marker_version(dir).is_some())
}

fn write_private(path: &Path, body: &[u8], exec: bool) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("conoti-{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, if exec { 0o700 } else { 0o600 });
    #[cfg(not(unix))]
    let _ = exec;
    let mut f = o.open(&tmp)?;
    f.write_all(body)?;
    f.sync_all().ok();
    drop(f);
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// 내용이 다를 때만 쓴다(같으면 수정 시각도 그대로 — 도구가 스킬을 다시 읽게 만들지 않는다). 바꿨으면 true
pub(crate) fn write_if_changed(path: &Path, body: &str, exec: bool) -> std::io::Result<bool> {
    if std::fs::read(path).ok().as_deref() == Some(body.as_bytes()) {
        return Ok(false);
    }
    write_private(path, body.as_bytes(), exec)?;
    Ok(true)
}

/// 한 도구의 설치본을 쓴다(남의 폴더면 손대지 않는다)
fn install_tool(tool_dir: Option<&Path>, t: &Targets, codex: bool) -> &'static str {
    let Some(tool) = tool_dir else { return "no_tool" };
    let dir = skill_dir(tool);
    if owned(&dir) == Some(false) {
        return "foreign";
    }
    for (rel, body, exec) in files_for(&dir, t, codex) {
        // 표식은 맨 마지막에(중간에 실패하면 다음 설치가 다시 쓴다 — 표식 없는 우리 폴더는 생기지 않게 먼저 폴더를 비우지 않는다)
        if write_if_changed(&dir.join(rel), &body, exec).is_err() {
            return "error";
        }
    }
    "installed"
}

fn rules_body(t: &Targets, codex_dir: &Path) -> String {
    let wrapper = skill_dir(codex_dir).join("scripts").join(wrapper_name(t.windows, true));
    let path = serde_json::to_string(&slashed(&wrapper, t.windows)).unwrap_or_default();
    format!(
        "{RULES_MARK} {VERSION} — Conoti AI 세션 스킬 래퍼 하나만 허용한다(앱이 설치·제거한다. 고치면 다음 설치 때 되돌아간다)\n\
         prefix_rule(pattern=[{path}], decision=\"allow\")\n"
    )
}

fn rules_owned(path: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().next().is_some_and(|l| l.starts_with(RULES_MARK)))
}

fn install_rules(codex_dir: Option<&Path>, t: &Targets) -> &'static str {
    let Some(cx) = codex_dir else { return "no_tool" };
    let path = rules_path(cx);
    if path.exists() && rules_owned(&path) != Some(true) {
        return "foreign";
    }
    match write_if_changed(&path, &rules_body(t, cx), false) {
        Ok(_) => "installed",
        Err(_) => "error",
    }
}

/// 두 도구에 설치(있는 도구에만) · `cli-path` 도 쓴다
pub fn install_at(t: &Targets) -> SkillStatus {
    let _ = write_cli_path_at(&t.data_dir, &t.exe);
    let claude = install_tool(t.claude.as_deref(), t, false);
    let codex = install_tool(t.codex.as_deref(), t, true);
    // 스킬 폴더가 남의 것이면 규칙도 넣지 않는다(남의 래퍼를 허용하게 되지 않게)
    let codex_rule = if codex == "installed" { install_rules(t.codex.as_deref(), t) } else { "absent" };
    SkillStatus { claude, codex, codex_rule }
}

fn remove_tool(tool_dir: Option<&Path>) -> &'static str {
    let Some(tool) = tool_dir else { return "no_tool" };
    let dir = skill_dir(tool);
    match owned(&dir) {
        None => "absent",
        Some(false) => "foreign",
        Some(true) => {
            // 우리가 만든 파일만 지우고, 비었으면 폴더도(사용자가 넣어 둔 파일이 있으면 폴더는 남는다)
            for rel in ["SKILL.md", "scripts/conoti-session", "scripts/conoti-session.cmd", MARKER] {
                let _ = std::fs::remove_file(dir.join(rel));
            }
            let _ = std::fs::remove_dir(dir.join("scripts"));
            let _ = std::fs::remove_dir(&dir);
            "absent"
        }
    }
}

/// 두 도구에서 우리 설치본만 지운다
pub fn uninstall_at(t: &Targets) -> SkillStatus {
    let claude = remove_tool(t.claude.as_deref());
    let codex = remove_tool(t.codex.as_deref());
    let codex_rule = match t.codex.as_deref().map(rules_path) {
        None => "no_tool",
        Some(p) => match rules_owned(&p) {
            None => "absent",
            Some(false) => "foreign",
            Some(true) => {
                let _ = std::fs::remove_file(&p);
                "absent"
            }
        },
    };
    SkillStatus { claude, codex, codex_rule }
}

pub fn status_at(t: &Targets) -> SkillStatus {
    let of = |tool: Option<&Path>| match tool.map(skill_dir) {
        None => "no_tool",
        Some(d) => match owned(&d) {
            None => "absent",
            Some(true) => "installed",
            Some(false) => "foreign",
        },
    };
    let codex_rule = match t.codex.as_deref().map(rules_path) {
        None => "no_tool",
        Some(p) => match rules_owned(&p) {
            None => "absent",
            Some(true) => "installed",
            Some(false) => "foreign",
        },
    };
    SkillStatus { claude: of(t.claude.as_deref()), codex: of(t.codex.as_deref()), codex_rule }
}

/// 앱이 켜질 때 — 이미 설치한 도구만(표식이 있는 우리 폴더) 지금 원본·실행 파일로 맞춘다. 없으면 만들지 않는다
pub fn refresh_at(t: &Targets) -> SkillStatus {
    let _ = write_cli_path_at(&t.data_dir, &t.exe);
    let keep = |tool: &Option<PathBuf>| tool.clone().filter(|d| owned(&skill_dir(d)) == Some(true));
    let only = Targets { claude: keep(&t.claude), codex: keep(&t.codex), ..t.clone() };
    if only.claude.is_none() && only.codex.is_none() {
        return status_at(t);
    }
    let _ = install_at(&only);
    status_at(t)
}

fn write_cli_path_at(data_dir: &Path, exe: &str) -> std::io::Result<bool> {
    crate::paths::ensure_private_dir(data_dir);
    write_if_changed(&data_dir.join(CLI_PATH_FILE), &format!("{exe}\n"), false)
}

pub fn install() -> SkillStatus {
    install_at(&Targets::current())
}

pub fn uninstall() -> SkillStatus {
    uninstall_at(&Targets::current())
}

pub fn status() -> SkillStatus {
    status_at(&Targets::current())
}

pub fn refresh_if_installed() -> SkillStatus {
    refresh_at(&Targets::current())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aiinbox-skill-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn targets(root: &Path, claude: bool, codex: bool) -> Targets {
        let c = root.join("claude");
        let x = root.join("codex");
        if claude {
            std::fs::create_dir_all(&c).unwrap();
        }
        if codex {
            std::fs::create_dir_all(&x).unwrap();
        }
        Targets {
            claude: claude.then_some(c),
            codex: codex.then_some(x),
            data_dir: root.join("data"),
            exe: "/Applications/Example App.app/Contents/MacOS/ai-inbox".into(),
            windows: false,
        }
    }

    #[test]
    fn installs_one_shared_skill_into_each_present_tool_and_removes_only_ours() {
        let root = tmp("both");
        let t = targets(&root, true, true);
        let st = install_at(&t);
        assert_eq!(st, SkillStatus { claude: "installed", codex: "installed", codex_rule: "installed" });
        let cdir = skill_dir(t.claude.as_ref().unwrap());
        let xdir = skill_dir(t.codex.as_ref().unwrap());
        let cmd = std::fs::read_to_string(cdir.join("SKILL.md")).unwrap();
        let xmd = std::fs::read_to_string(xdir.join("SKILL.md")).unwrap();
        // 같은 원본 — 래퍼 위치만 다르다
        let wc = cdir.join("scripts/conoti-session").to_string_lossy().into_owned();
        let wx = xdir.join("scripts/conoti-session").to_string_lossy().into_owned();
        assert_eq!(cmd.replace(&wc, "<CLI>"), xmd.replace(&wx, "<CLI>"));
        assert!(cmd.starts_with("---\nname: conoti-sessions\n"));
        assert!(cmd.contains(&format!("allowed-tools: Bash({wc} *)")), "Claude 는 그 래퍼만 허용");
        assert!(!cmd.contains("{{"), "자리표시가 남지 않는다");
        // 래퍼: 실행 가능·데이터 폴더와 대체 경로가 따옴표로
        let sh = std::fs::read_to_string(cdir.join("scripts/conoti-session")).unwrap();
        assert!(sh.contains("FALLBACK='/Applications/Example App.app/Contents/MacOS/ai-inbox'"));
        assert!(sh.contains(&format!("DATA_DIR='{}'", t.data_dir.to_string_lossy())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(cdir.join("scripts/conoti-session")).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(std::fs::metadata(t.data_dir.join(CLI_PATH_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Codex 규칙: 표식 줄 + 그 래퍼 한 줄
        let rules = std::fs::read_to_string(rules_path(t.codex.as_ref().unwrap())).unwrap();
        assert!(rules.starts_with(RULES_MARK));
        assert!(rules.contains(&format!("prefix_rule(pattern=[\"{wx}\"], decision=\"allow\")")), "{rules}");
        assert_eq!(std::fs::read_to_string(t.data_dir.join(CLI_PATH_FILE)).unwrap(), format!("{}\n", t.exe));
        assert_eq!(status_at(&t), st);

        // 사용자가 우리 폴더에 둔 다른 파일은 지우지 않는다(폴더도 남는다)
        std::fs::write(cdir.join("notes.txt"), "mine").unwrap();
        let un = uninstall_at(&t);
        assert_eq!(un, SkillStatus { claude: "absent", codex: "absent", codex_rule: "absent" });
        assert!(cdir.join("notes.txt").exists() && !cdir.join("SKILL.md").exists() && !cdir.join(MARKER).exists());
        assert!(!xdir.exists(), "빈 폴더는 치운다");
        assert!(!rules_path(t.codex.as_ref().unwrap()).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn never_overwrites_or_removes_a_foreign_skill_or_rules_file() {
        let root = tmp("foreign");
        let t = targets(&root, true, true);
        let cdir = skill_dir(t.claude.as_ref().unwrap());
        std::fs::create_dir_all(&cdir).unwrap();
        std::fs::write(cdir.join("SKILL.md"), "user skill").unwrap();
        let rules = rules_path(t.codex.as_ref().unwrap());
        std::fs::create_dir_all(rules.parent().unwrap()).unwrap();
        std::fs::write(&rules, "prefix_rule(pattern=[\"rm\"], decision=\"forbidden\")\n").unwrap();
        let st = install_at(&t);
        assert_eq!(st.claude, "foreign");
        assert_eq!(st.codex, "installed");
        assert_eq!(st.codex_rule, "foreign");
        assert_eq!(std::fs::read_to_string(cdir.join("SKILL.md")).unwrap(), "user skill");
        assert!(std::fs::read_to_string(&rules).unwrap().contains("forbidden"));
        let un = uninstall_at(&t);
        assert_eq!((un.claude, un.codex_rule), ("foreign", "foreign"));
        assert_eq!(std::fs::read_to_string(cdir.join("SKILL.md")).unwrap(), "user skill", "남의 스킬은 지우지 않는다");
        assert!(rules.exists(), "남의 규칙 파일은 지우지 않는다");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn foreign_codex_skill_folder_blocks_the_allow_rule_too() {
        let root = tmp("cxforeign");
        let t = targets(&root, false, true);
        let xdir = skill_dir(t.codex.as_ref().unwrap());
        std::fs::create_dir_all(xdir.join("scripts")).unwrap();
        std::fs::write(xdir.join("scripts/conoti-session"), "#!/bin/sh\necho someone else\n").unwrap();
        let st = install_at(&t);
        assert_eq!(st, SkillStatus { claude: "no_tool", codex: "foreign", codex_rule: "absent" });
        assert!(!rules_path(t.codex.as_ref().unwrap()).exists(), "남의 래퍼를 허용하는 규칙을 만들지 않는다");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tools_missing_on_this_pc_get_nothing() {
        let root = tmp("none");
        let t = targets(&root, false, false);
        assert_eq!(install_at(&t), SkillStatus { claude: "no_tool", codex: "no_tool", codex_rule: "absent" });
        assert!(!root.join("claude").exists() && !root.join("codex").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_rewrites_only_installed_copies_and_keeps_unchanged_files_untouched() {
        let root = tmp("refresh");
        let mut t = targets(&root, true, true);
        // Claude 에만 설치된 상태
        let only_claude = Targets { codex: None, ..t.clone() };
        install_at(&only_claude);
        let cdir = skill_dir(t.claude.as_ref().unwrap());
        let before = std::fs::metadata(cdir.join("SKILL.md")).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        // 같은 실행 파일 — 아무것도 다시 쓰지 않는다
        let st = refresh_at(&t);
        assert_eq!(st, SkillStatus { claude: "installed", codex: "absent", codex_rule: "absent" }, "Codex 에 새로 만들지 않는다");
        assert_eq!(std::fs::metadata(cdir.join("SKILL.md")).unwrap().modified().unwrap(), before);
        // 앱이 옮겨졌다 — 래퍼의 대체 경로와 cli-path 가 바뀐다
        t.exe = "/Applications/Moved.app/Contents/MacOS/ai-inbox".into();
        refresh_at(&t);
        assert!(std::fs::read_to_string(cdir.join("scripts/conoti-session")).unwrap().contains("Moved.app"));
        assert!(std::fs::read_to_string(t.data_dir.join(CLI_PATH_FILE)).unwrap().contains("Moved.app"));
        // 옛 판 표식 → 다시 쓴다
        std::fs::write(cdir.join(MARKER), "0\n").unwrap();
        refresh_at(&t);
        assert_eq!(marker_version(&cdir), Some(VERSION));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_codex_gets_a_cmd_wrapper_and_paths_are_slashed() {
        let root = tmp("win");
        let mut t = targets(&root, true, true);
        t.windows = true;
        t.exe = "C:/Program Files/Example/ai-inbox.exe".into();
        install_at(&t);
        let xdir = skill_dir(t.codex.as_ref().unwrap());
        let cmd = std::fs::read_to_string(xdir.join("scripts/conoti-session.cmd")).unwrap();
        assert!(cmd.contains("set \"EXE=C:\\Program Files\\Example\\ai-inbox.exe\"\r\n"), "{cmd}");
        assert!(cmd.contains("\"%EXE%\" session %*"));
        let md = std::fs::read_to_string(xdir.join("SKILL.md")).unwrap();
        assert!(md.contains("conoti-session.cmd"));
        let cmd_md = std::fs::read_to_string(skill_dir(t.claude.as_ref().unwrap()).join("SKILL.md")).unwrap();
        assert!(!cmd_md.contains(".cmd"), "Claude Code(Git Bash)는 sh 래퍼");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn repo_skill_source_has_no_personal_paths() {
        for body in [SKILL_MD, WRAPPER_SH, WRAPPER_CMD] {
            for bad in ["/Users/", "/home/", "C:\\Users", "Desktop", "@gmail"] {
                assert!(!body.contains(bad), "원본에 개인 흔적: {bad}");
            }
        }
        assert!(SKILL_MD.contains("{{CLI}}") && WRAPPER_SH.contains("{{EXE}}") && WRAPPER_SH.contains("{{DATA_DIR}}"));
    }
}
