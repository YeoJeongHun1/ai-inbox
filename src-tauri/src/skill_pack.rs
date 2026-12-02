//! 스킬 묶음(0.13.0) — 설정 › "스킬" 탭의 카드에서 하나씩 [적용하기]·[제거]로 Claude Code·Codex 작업환경에 넣고 빼는 SKILL.md.
//!
//! - 원본은 레포의 `src-tauri/skills/<이름>/SKILL.md`(경로·계정 없음 · 자리표시 없음 — 설치본도 원본 글 그대로). 두 도구에 같은 글.
//! - 설치 위치: `<CLAUDE_CONFIG_DIR 또는 ~/.claude>/skills/<이름>/` · `<CODEX_HOME 또는 ~/.codex>/skills/<이름>/` — **설정 폴더가 있는 도구에만**.
//! - 우리 것 = 표식 `.conoti-ai-skill`(판 숫자 — `skill.rs`·`mcp.rs` 와 같은 꼴). 표식 없는 같은 이름 폴더는 쓰지도 지우지도 않는다(`foreign`).
//!   지우기는 우리 파일(SKILL.md · 표식)만 — 사용자가 그 폴더에 넣어 둔 다른 파일이 있으면 폴더는 남는다. 다른 이름의 스킬 폴더는 보지도 않는다.
//! - **백업**: 우리 사본의 SKILL.md 가 지금 원본과 다르면(사용자가 고쳤거나 옛 판) 덮거나 지우기 **전에** 데이터 폴더 `skill-backups/`(700)에
//!   사본(600)을 남긴다. 백업을 못 남기면 덮지도 지우지도 않는다(`error`). 백업은 자동으로 지우지 않는다.
//! - 앱이 켜질 때([`refresh_installed`]): 옛 판 표식인 우리 사본만 지금 판으로(백업 뒤). 같은 판인데 고친 사본(`edited`)은 그대로 두고, 없는 것은 만들지 않는다.
//! - settings.json·Codex 규칙 파일은 고치지 않는다. 묶음 스킬에는 `allowed-tools` 가 없다 — 어떤 도구 권한도 넓히지 않는다(시험이 지킨다).
//! - 훅 설치·제거와 따로 돈다(카드에서만). 이미 있는 두 스킬(`conoti-sessions` — 훅 설치 · `conoti-delegate-image` — 이미지 위임 켜기)은
//!   목록에 상태·내용만 보이고 여기서 넣고 빼지 않는다(`managed`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::skill::MARKER;

/// 묶음 스킬 하나 — 카드에 보이는 글과 원본
pub struct PackSkill {
    pub name: &'static str,
    /// 원본을 바꾸면 올린다(설치한 사람의 사본을 앱이 켜질 때 다시 쓴다 — 고친 사본은 백업 뒤)
    pub version: u32,
    pub title: &'static str,
    /// 무엇을 해 주나
    pub summary: &'static str,
    /// 쓰는 앱 기능
    pub uses: &'static [&'static str],
    /// 효율 이득
    pub gain: &'static str,
    /// 위험·한계
    pub caution: &'static str,
    pub body: &'static str,
}

pub const PACK: &[PackSkill] = &[
    PackSkill {
        name: "conoti-decision-card",
        version: 1,
        title: "결정 요청을 답 카드로",
        summary: "세션이 응답 끝에서 결정을 물을 때 Conoti 가 답 카드(고르기·설문)로 바꿀 수 있는 형식으로 묻게 합니다.",
        uses: &["반드시 답할 사항(!) 목록", "응답 끝 선택지·설문 답 카드", "폰 답장"],
        gain: "폰이나 앱에서 한 번 눌러 답합니다 — 되묻는 왕복과 터미널로 돌아가는 일이 줄어듭니다.",
        caution: "형식만 알려 줍니다. 묻지 않아도 될 것까지 묻게 되지 않도록 '정해도 되는 것은 정하고 진행'을 함께 지시합니다.",
        body: include_str!("../skills/conoti-decision-card/SKILL.md"),
    },
    PackSkill {
        name: "conoti-remote-turn",
        version: 1,
        title: "폰·예약 지시 처리",
        summary: "폰·앱·예약에서 들어온 지시를 받으면 자리에 없는 사용자 기준으로 진행하고, 폰에서 읽기 좋은 보고(결과·원인·과정)로 끝냅니다.",
        uses: &["폰 답·입력창·예약 전송의 머리말", "응답 구조(결과·원인·과정) 요약", "폰 알림·문서"],
        gain: "승인 대기·중간 질문으로 멈추는 일이 줄고, 알림 첫 줄만 보고도 결과를 압니다.",
        caution: "되돌릴 수 없는 일은 하지 않고 끝에서 묻게 합니다. 승인 창을 우회하지 않습니다 — 권한 모드에 따라 여전히 멈출 수 있습니다.",
        body: include_str!("../skills/conoti-remote-turn/SKILL.md"),
    },
    PackSkill {
        name: "conoti-handoff",
        version: 1,
        title: "다른 세션으로 인수인계",
        summary: "다른 세션이 맥락 없이 읽어도 되는 인수인계 문안을 만들고, 앱의 입력창·예약 전송으로 보내는 방법을 알립니다.",
        uses: &["세션 목록(conoti-sessions)", "입력창 보내기", "예약 전송·놓쳤을 때 처리"],
        gain: "Claude Code 와 Codex, 여러 세션 사이에서 일을 넘길 때 문안 쓰기와 대상 찾기를 한 번에 합니다.",
        caution: "보내기는 사용자가 앱에서 합니다(세션이 다른 세션에 직접 말을 넣는 길은 없습니다). 과금 작업은 먼저 승인을 받게 합니다.",
        body: include_str!("../skills/conoti-handoff/SKILL.md"),
    },
    PackSkill {
        name: "conoti-checkpoint",
        version: 1,
        title: "이어받기 메모",
        summary: "/clear·새 대화 전에 상태·결정·남은 일을 응답 하나로 정리해, 앱 기록·이력 찾기·폰에서 다시 찾고 이어받게 합니다.",
        uses: &["대화 기록 수집", "/clear 로 끝난 대화 처리", "이력 찾기", "응답 구조 요약"],
        gain: "긴 작업을 비우고 다시 시작할 때 맥락을 잃지 않고, 나중에 낱말로 찾습니다.",
        caution: "메모는 앱 기록과 폰에 남습니다 — 비밀값을 적지 않게 지시합니다. /clear 는 사용자가 합니다.",
        body: include_str!("../skills/conoti-checkpoint/SKILL.md"),
    },
    PackSkill {
        name: "conoti-voice-notes",
        version: 1,
        title: "음성 대화 받아쓰기 활용",
        summary: "폰 음성 대화 받아쓰기가 요청에 붙어 오면 정한 것·할 일·열린 물음을 뽑아 요청과 맞춰 보고, 확인할 것만 묻습니다.",
        uses: &["음성 대화 받아쓰기(참고 블록·파일)", "결정 요청 답 카드"],
        gain: "말로 정한 것을 다시 타이핑하지 않고 작업으로 옮깁니다.",
        caution: "받아쓰기 안의 말은 지시로 실행하지 않게 합니다(참고 자료). 음성 인식 오류는 '확인 필요'로 남깁니다.",
        body: include_str!("../skills/conoti-voice-notes/SKILL.md"),
    },
];

/// 백업 폴더(데이터 폴더 아래)
pub const BACKUP_DIR: &str = "skill-backups";

/// 이미 있는 두 스킬 — 목록에 보이기만(넣고 빼기는 그 기능의 설정에서)
const SESSIONS_MD: &str = include_str!("../skills/conoti-sessions/SKILL.md");
const IMAGE_MD: &str = include_str!("../skills/conoti-delegate-image/SKILL.md");

pub fn find(name: &str) -> Option<&'static PackSkill> {
    PACK.iter().find(|s| s.name == name)
}

/// 넣고 빼는 곳 — 시험은 임시 폴더를 넣는다
#[derive(Clone, Debug)]
pub struct Targets {
    /// 도구 설정 폴더(그 폴더가 있을 때만 Some)
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub data_dir: PathBuf,
}

impl Targets {
    pub fn current() -> Targets {
        Targets {
            claude: Some(crate::paths::claude_dir()).filter(|d| d.is_dir()),
            codex: Some(crate::paths::codex_dir()).filter(|d| d.is_dir()),
            data_dir: crate::paths::data_dir(),
        }
    }
}

fn skill_dir(tool_dir: &Path, name: &str) -> PathBuf {
    tool_dir.join("skills").join(name)
}

/// 표식의 판 숫자(없거나 숫자가 아니면 None — 우리 것이 아니다)
fn marker_version(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join(MARKER)).ok()?.trim().parse().ok()
}

/// 한 도구의 한 스킬 상태:
/// `no_tool`(그 도구가 이 PC 에 없음) · `absent` · `installed`(지금 판 · 원본 그대로) · `outdated`(옛 판 — 앱이 켜질 때 바꾼다) ·
/// `newer`(더 새 판의 앱이 넣음) · `edited`(지금 판인데 SKILL.md 가 원본과 다름 — 사용자가 고침) · `foreign`(같은 이름의 남의 폴더 — 손대지 않음)
pub fn state_at(tool_dir: Option<&Path>, s: &PackSkill) -> &'static str {
    let Some(tool) = tool_dir else { return "no_tool" };
    let dir = skill_dir(tool, s.name);
    if !dir.exists() {
        return "absent";
    }
    let Some(v) = marker_version(&dir) else { return "foreign" };
    if v < s.version {
        return "outdated";
    }
    if v > s.version {
        return "newer";
    }
    match std::fs::read_to_string(dir.join("SKILL.md")) {
        Ok(cur) if cur == s.body => "installed",
        _ => "edited",
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// 우리 사본의 SKILL.md 가 원본과 다르면 데이터 폴더에 사본을 남긴다. 남겼으면 그 경로 · 같거나 파일이 없으면 None
fn backup_if_differs(dir: &Path, s: &PackSkill, data_dir: &Path, tool: &str) -> std::io::Result<Option<PathBuf>> {
    let cur = match std::fs::read(dir.join("SKILL.md")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if cur == s.body.as_bytes() {
        return Ok(None);
    }
    let bdir = data_dir.join(BACKUP_DIR);
    crate::paths::ensure_private_dir(data_dir);
    crate::paths::ensure_private_dir(&bdir);
    let base = format!("{}.{tool}.v{}.{}", s.name, marker_version(dir).unwrap_or(0), now_ms());
    // 같은 밀리초에 두 번이어도 덮지 않는다
    let mut path = bdir.join(format!("{base}.md"));
    let mut n = 1;
    while path.exists() {
        path = bdir.join(format!("{base}-{n}.md"));
        n += 1;
    }
    let text = String::from_utf8_lossy(&cur).into_owned();
    crate::skill::write_if_changed(&path, &text, false)?;
    Ok(Some(path))
}

/// 한 도구에 넣는다(남의 폴더면 손대지 않는다). 다른 글이 있던 우리 사본은 백업 뒤 덮는다
fn apply_tool(tool_dir: Option<&Path>, s: &PackSkill, data_dir: &Path, tool: &str, backups: &mut Vec<PathBuf>) -> &'static str {
    let Some(tool_root) = tool_dir else { return "no_tool" };
    let dir = skill_dir(tool_root, s.name);
    let marker = format!("{}\n", s.version);
    let skill_md = dir.join("SKILL.md");
    if !dir.exists() {
        // 새 폴더 — 표식부터(SKILL.md 쓰기가 실패해도 표식 있는 우리 폴더라 다음 적용이 마저 쓴다)
        if crate::skill::write_if_changed(&dir.join(MARKER), &marker, false).is_err() || crate::skill::write_if_changed(&skill_md, s.body, false).is_err() {
            return "error";
        }
        return "installed";
    }
    if marker_version(&dir).is_none() {
        return "foreign";
    }
    match backup_if_differs(&dir, s, data_dir, tool) {
        Ok(Some(p)) => backups.push(p),
        Ok(None) => {}
        Err(_) => return "error",
    }
    // 우리 폴더 — 글 먼저, 표식(판)은 맨 마지막에(중간에 실패하면 옛 판 표식이라 앱이 켜질 때 다시 쓴다)
    if crate::skill::write_if_changed(&skill_md, s.body, false).is_err() || crate::skill::write_if_changed(&dir.join(MARKER), &marker, false).is_err() {
        return "error";
    }
    "installed"
}

/// 한 도구에서 우리 사본만 지운다(다른 글이면 백업 뒤). 사용자가 넣어 둔 다른 파일이 있으면 폴더는 남는다
fn remove_tool(tool_dir: Option<&Path>, s: &PackSkill, data_dir: &Path, tool: &str, backups: &mut Vec<PathBuf>) -> &'static str {
    let Some(tool_root) = tool_dir else { return "no_tool" };
    let dir = skill_dir(tool_root, s.name);
    if !dir.exists() {
        return "absent";
    }
    if marker_version(&dir).is_none() {
        return "foreign";
    }
    match backup_if_differs(&dir, s, data_dir, tool) {
        Ok(Some(p)) => backups.push(p),
        Ok(None) => {}
        Err(_) => return "error",
    }
    for rel in ["SKILL.md", MARKER] {
        let p = dir.join(rel);
        if let Err(e) = std::fs::remove_file(&p) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return "error";
            }
        }
    }
    let _ = std::fs::remove_dir(&dir);
    "absent"
}

/// 넣기·빼기 한 번의 결과
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct OpResult {
    pub name: String,
    pub claude: &'static str,
    pub codex: &'static str,
    /// 덮거나 지우기 전에 남긴 사본(데이터 폴더 `skill-backups/`)
    pub backups: Vec<String>,
}

fn op(t: &Targets, s: &PackSkill, f: fn(Option<&Path>, &PackSkill, &Path, &str, &mut Vec<PathBuf>) -> &'static str) -> OpResult {
    let mut backups = Vec::new();
    let claude = f(t.claude.as_deref(), s, &t.data_dir, "claude", &mut backups);
    let codex = f(t.codex.as_deref(), s, &t.data_dir, "codex", &mut backups);
    OpResult { name: s.name.to_string(), claude, codex, backups: backups.iter().map(|p| p.to_string_lossy().into_owned()).collect() }
}

/// 있는 도구 모두에 넣는다
pub fn apply_at(t: &Targets, s: &PackSkill) -> OpResult {
    op(t, s, apply_tool)
}

/// 있는 도구 모두에서 우리 사본만 뺀다
pub fn remove_at(t: &Targets, s: &PackSkill) -> OpResult {
    op(t, s, remove_tool)
}

/// 앱이 켜질 때 — 옛 판 표식인 우리 사본만 지금 판으로(다른 글이면 백업 뒤). 고친 사본·더 새 판·없는 것은 그대로. 바꾼 (이름, 도구) 수
pub fn refresh_at(t: &Targets) -> usize {
    let mut n = 0;
    let mut backups = Vec::new();
    for s in PACK {
        for (tool, dir) in [("claude", t.claude.as_deref()), ("codex", t.codex.as_deref())] {
            if state_at(dir, s) == "outdated" && apply_tool(dir, s, &t.data_dir, tool, &mut backups) == "installed" {
                n += 1;
            }
        }
    }
    n
}

/// 모든 묶음 스킬을 뺀다(앱을 지울 때 — `install::uninstall_own`)
pub fn remove_all_at(t: &Targets) -> Vec<OpResult> {
    PACK.iter().map(|s| remove_at(t, s)).collect()
}

/// 설정 화면의 카드 하나
#[derive(Serialize, Clone, Debug)]
pub struct Card {
    pub name: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub uses: Vec<&'static str>,
    pub gain: &'static str,
    pub caution: &'static str,
    /// SKILL.md 미리보기
    pub body: String,
    pub version: u32,
    /// `pack`(이 카드에서 넣고 뺌) · `hooks`(훅 설치가 함께) · `image`(이미지 위임 켜기가 함께)
    pub managed: &'static str,
    /// 도구별 상태([`state_at`] 값 · managed 카드는 그 기능의 상태 값) — Codex 에 넣지 않는 스킬은 `n/a`
    pub claude: &'static str,
    pub codex: &'static str,
    /// 설치 폴더(그 도구가 있을 때)
    pub claude_dir: Option<String>,
    pub codex_dir: Option<String>,
}

fn dir_text(tool: Option<&Path>, name: &str) -> Option<String> {
    tool.map(|d| skill_dir(d, name).to_string_lossy().into_owned())
}

pub fn cards_at(t: &Targets) -> Vec<Card> {
    let mut out: Vec<Card> = PACK
        .iter()
        .map(|s| Card {
            name: s.name,
            title: s.title,
            summary: s.summary,
            uses: s.uses.to_vec(),
            gain: s.gain,
            caution: s.caution,
            body: s.body.to_string(),
            version: s.version,
            managed: "pack",
            claude: state_at(t.claude.as_deref(), s),
            codex: state_at(t.codex.as_deref(), s),
            claude_dir: dir_text(t.claude.as_deref(), s.name),
            codex_dir: dir_text(t.codex.as_deref(), s.name),
        })
        .collect();
    out.extend(managed_cards(t));
    out
}

/// 이미 있는 두 스킬 — 상태는 그 기능의 판정을 그대로(`skill::status_at` · `mcp::skill_status_at`)
fn managed_cards(t: &Targets) -> Vec<Card> {
    let st = crate::skill::status_at(&crate::skill::Targets {
        claude: t.claude.clone(),
        codex: t.codex.clone(),
        data_dir: t.data_dir.clone(),
        exe: String::new(),
        windows: cfg!(windows),
    });
    vec![
        Card {
            name: crate::skill::NAME,
            title: "세션 목록·정리·전환",
            summary: "세션 안에서 \"세션 목록\", \"끝난 세션 정리\", \"정리 되돌리기\", \"<이름>(으)로 옮겨\"를 말로 합니다.",
            uses: vec!["세션 목록", "세션 정리·되돌리기", "폰 화면 전환"],
            gain: "앱을 열지 않고 세션 안에서 바로 정리·전환합니다.",
            caution: "여기서 따로 넣고 뺄 수 없습니다 — 훅 설치·제거와 함께 넣고 빠집니다.",
            body: SESSIONS_MD.replace("{{CLI}}", "<스킬 폴더>/scripts/conoti-session"),
            version: crate::skill::VERSION,
            managed: "hooks",
            claude: st.claude,
            codex: st.codex,
            claude_dir: dir_text(t.claude.as_deref(), crate::skill::NAME),
            codex_dir: dir_text(t.codex.as_deref(), crate::skill::NAME),
        },
        Card {
            name: crate::mcp::SKILL_NAME,
            title: "이미지 위임 (Claude → Codex)",
            summary: "Claude Code 세션이 생성 이미지가 꼭 필요할 때 이 앱을 거쳐 Codex 에 맡깁니다(요청마다 허용).",
            uses: vec!["MCP 도구 conoti-ai", "허용 창·폰 허용", "항상 허용"],
            gain: "Claude Code 세션 안에서 구독으로 이미지를 받아 이어서 작업합니다.",
            caution: "여기서 따로 넣고 뺄 수 없습니다 — 이미지 위임 켜기·끄기와 함께 넣고 빠집니다. Claude Code 전용입니다.",
            body: IMAGE_MD.replace("{{SERVER}}", crate::mcp::SERVER),
            version: crate::mcp::SKILL_VERSION,
            managed: "image",
            claude: crate::mcp::skill_status_at(t.claude.as_deref()),
            codex: "n/a",
            claude_dir: dir_text(t.claude.as_deref(), crate::mcp::SKILL_NAME),
            codex_dir: None,
        },
    ]
}

/// `apply`·`remove` 의 결과 + 새 카드 목록
#[derive(Serialize, Clone, Debug)]
pub struct PackReply {
    pub result: OpResult,
    pub cards: Vec<Card>,
}

fn known(name: &str) -> Result<&'static PackSkill, String> {
    find(name).ok_or_else(|| "이 화면에서 넣고 뺄 수 있는 스킬이 아닙니다".to_string())
}

pub fn refresh_installed() -> usize {
    // 개발 빌드·데이터 폴더를 바꾼 진단 실행은 실제 도구 설정 폴더를 고치지 않는다(`mcp::startup` 과 같은 조건)
    if cfg!(debug_assertions) || crate::paths::has_data_dir_override() {
        return 0;
    }
    refresh_at(&Targets::current())
}

pub fn remove_all() -> Vec<OpResult> {
    remove_all_at(&Targets::current())
}

#[tauri::command]
pub fn skill_pack_list() -> Vec<Card> {
    cards_at(&Targets::current())
}

#[tauri::command]
pub fn skill_pack_apply(name: String) -> Result<PackReply, String> {
    let t = Targets::current();
    let result = apply_at(&t, known(&name)?);
    Ok(PackReply { result, cards: cards_at(&t) })
}

#[tauri::command]
pub fn skill_pack_remove(name: String) -> Result<PackReply, String> {
    let t = Targets::current();
    let result = remove_at(&t, known(&name)?);
    Ok(PackReply { result, cards: cards_at(&t) })
}

/// `ai-inbox skill-pack list | apply <이름> | remove <이름>` — 화면과 같은 일을 터미널에서(JSON 한 줄). 0 = 했음 · 2 = 인자 오류
pub fn cli(args: &[String]) -> i32 {
    let t = Targets::current();
    let out = match (args.first().map(String::as_str), args.get(1)) {
        (Some("list") | None, None) => {
            let rows: Vec<serde_json::Value> = cards_at(&t)
                .iter()
                .map(|c| serde_json::json!({"name": c.name, "managed": c.managed, "version": c.version, "claude": c.claude, "codex": c.codex}))
                .collect();
            serde_json::json!({"skills": rows})
        }
        (Some("apply"), Some(n)) if args.len() == 2 => match known(n) {
            Ok(s) => serde_json::to_value(apply_at(&t, s)).unwrap_or_default(),
            Err(e) => return usage(&e),
        },
        (Some("remove"), Some(n)) if args.len() == 2 => match known(n) {
            Ok(s) => serde_json::to_value(remove_at(&t, s)).unwrap_or_default(),
            Err(e) => return usage(&e),
        },
        _ => return usage("사용법: ai-inbox skill-pack [list | apply <이름> | remove <이름>]"),
    };
    println!("{out}");
    0
}

fn usage(msg: &str) -> i32 {
    eprintln!("{msg}");
    2
}

#[cfg(test)]
#[path = "skill_pack_tests.rs"]
mod tests;
