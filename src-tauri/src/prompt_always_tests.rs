//! prompt_always.rs 시험 — Claude Code 2.1.296 이 훅 입력에 실제로 준 제안 목록(격리 HOME · 가짜 API 실측, 경로만 바꿈)의 꼴 · 좁은 꼴 검사 ·
//! 넓은 규칙 · 모드·저장 위치 · 폰 범위(기본 3 모두) · 숨김(숨은 글자 · 질문 도구 · 읽을 수 없음) · 등급 C 는 넓은 단계 + 경고 ·
//! 감사 기록에 규칙 글 없음 · 앱 쪽 답(응답 파일엔 digest 만).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::*;
use crate::prompt::{self, AnswerErr, AnsweredBy, Req};

const HOME: &str = "/Users/me";
const SID: &str = "0f0e0d0c-0000-4000-8000-0000000000c3";
const NOW: i64 = 1_790_000_000_000;

// 2.1.296 실측 — 복합 Bash · MCP 도구 · 작업 폴더 밖 읽기 · WebFetch · 파일 만드는 Bash(작업 폴더 + acceptEdits)
const S_COMPOUND: &str = r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]"#;
const S_MCP: &str = r#"[{"type":"addRules","rules":[{"toolName":"mcp__mocksrv__echo_tool"}],"behavior":"allow","destination":"localSettings"}]"#;
const S_READ: &str = r#"[{"type":"addRules","rules":[{"toolName":"Read","ruleContent":"//Users/me/outside/**"}],"behavior":"allow","destination":"session"}]"#;
const S_FETCH: &str = r#"[{"type":"addRules","destination":"localSettings","rules":[{"toolName":"WebFetch","ruleContent":"domain:example.com"}],"behavior":"allow"}]"#;
const S_TOUCH: &str = r#"[{"type":"addDirectories","directories":["/Users/me/proj"],"destination":"session"},{"type":"setMode","mode":"acceptEdits","destination":"session"}]"#;
const COPY: &str = r#"{"command":"mkdir -p out && cp a.txt out/","description":"copy"}"#;

fn rules(tool_content: &[(&str, Option<&str>)], dest: &str) -> String {
    let rs: Vec<Value> = tool_content
        .iter()
        .map(|(t, c)| match c {
            Some(c) => json!({"toolName": t, "ruleContent": c}),
            None => json!({"toolName": t}),
        })
        .collect();
    json!([{"type": "addRules", "rules": rs, "behavior": "allow", "destination": dest}]).to_string()
}

fn of(raw: &str) -> Offer {
    offer_of(raw, HOME).unwrap_or_else(|| panic!("받아야 한다: {raw}"))
}

#[test]
fn real_suggestions_parse_and_map_to_needs() {
    let o = of(S_COMPOUND);
    assert_eq!((o.need, o.persist, o.confirm, o.mode.as_deref()), (Need::Persist, true, true, None));
    assert_eq!(o.lines[0].items, vec!["Bash(mkdir -p out)", "Bash(cp a.txt out/)"], "규칙 글은 원문 그대로");
    assert!(o.lines[0].dest_label.contains(".claude/settings.local.json") && o.lines[0].text.contains("묻지 않고 허용"));
    assert!(o.warn.is_empty() && o.pc_why.is_empty());
    assert_eq!(o.raw, S_COMPOUND);

    let o = of(S_MCP);
    assert_eq!((o.need, o.lines[0].broad), (Need::Persist, false), "MCP 도구 하나는 좁은 규칙");
    assert_eq!(o.lines[0].items, vec!["mcp__mocksrv__echo_tool"]);

    let o = of(S_READ);
    assert_eq!((o.need, o.persist, o.confirm), (Need::Session, false, false), "이 세션 동안만 · 넓지 않음 → 보통 확인");

    let o = of(S_FETCH);
    assert_eq!((o.need, o.lines[0].items[0].as_str()), (Need::Persist, "WebFetch(domain:example.com)"));

    let o = of(S_TOUCH);
    assert_eq!((o.need, o.mode.as_deref(), o.confirm, o.persist), (Need::Persist, Some("acceptEdits"), true, false), "이 세션의 모드 바꾸기 = 저장까지 단계");
    assert_eq!((o.lines[0].ty, o.lines[1].ty), ("addDirectories", "setMode"));
    assert!(o.lines[1].text.contains("acceptEdits") && o.lines[1].text.contains("이 세션 동안만"));
}

#[test]
fn narrow_shape_rejects_unknown_fields_kinds_and_values() {
    let bad = [
        // 모르는 칸(항목 · 규칙)
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls"}],"behavior":"allow","destination":"session","extra":1}]"#.to_string(),
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls","x":true}],"behavior":"allow","destination":"session"}]"#.to_string(),
        // 받지 않는 종류 — 지우기·바꿔 끼우기는 무엇을 푸는지 보장할 수 없다
        r#"[{"type":"replaceRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"}]"#.to_string(),
        r#"[{"type":"removeRules","rules":[{"toolName":"Bash"}],"behavior":"deny","destination":"session"}]"#.to_string(),
        r#"[{"type":"removeDirectories","directories":["/tmp/x"],"destination":"session"}]"#.to_string(),
        r#"[{"type":"grantAll","destination":"session"}]"#.to_string(),
        // 모르는 값
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls"}],"behavior":"allow","destination":"everywhere"}]"#.to_string(),
        r#"[{"type":"setMode","mode":"yolo","destination":"session"}]"#.to_string(),
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls"}],"behavior":"maybe","destination":"session"}]"#.to_string(),
        // 칸이 빠짐 · 꼴이 다름
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"ls"}],"destination":"session"}]"#.to_string(),
        r#"[{"type":"addRules","rules":[],"behavior":"allow","destination":"session"}]"#.to_string(),
        r#"[{"type":"addRules","rules":[{"toolName":""}],"behavior":"allow","destination":"session"}]"#.to_string(),
        r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":5}],"behavior":"allow","destination":"session"}]"#.to_string(),
        r#"[{"type":"addDirectories","directories":[],"destination":"session"}]"#.to_string(),
        r#"[{"type":"addDirectories","directories":[""],"destination":"session"}]"#.to_string(),
        // 숨은 글자(방향 바꾸기 · 폭 없는 공백 · NBSP)
        rules(&[("Bash", Some("ls\u{202E}txt"))], "session"),
        rules(&[("Bash\u{200B}", Some("ls"))], "session"),
        r#"[{"type":"addDirectories","directories":["/tmp/a b"],"destination":"session"}]"#.replace("a b", "a\u{A0}b"),
        // 중복 키 · 배열이 아님 · 빈 배열 · 깨짐
        r#"[{"type":"addRules","type":"setMode","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"}]"#.to_string(),
        r#"{"type":"setMode","mode":"plan","destination":"session"}"#.to_string(),
        "[]".to_string(),
        "[{".to_string(),
    ];
    for b in &bad {
        assert!(parse(b).is_none(), "받으면 안 된다: {b}");
        assert!(offer_of(b, HOME).is_none());
    }
    // 상한 — 항목 수 · 규칙 수 · 바이트
    let one = r#"{"type":"setMode","mode":"plan","destination":"session"}"#;
    assert!(parse(&format!("[{}]", [one; MAX_ENTRIES].join(","))).is_some());
    assert!(parse(&format!("[{}]", [one; MAX_ENTRIES + 1].join(","))).is_none());
    let many: Vec<(&str, Option<&str>)> = (0..=MAX_ITEMS).map(|_| ("Bash", Some("ls"))).collect();
    assert!(parse(&rules(&many, "session")).is_none());
    assert!(parse(&rules(&many[..MAX_ITEMS], "session")).is_some());
    let long = "a".repeat(MAX_BYTES);
    assert!(parse(&rules(&[("Bash", Some(&long))], "session")).is_none());
    // 줄바꿈·탭은 숨은 글자가 아니다(여러 줄 명령의 규칙)
    assert!(parse(&rules(&[("Bash", Some("echo a\necho\tb"))], "session")).is_some());
}

#[test]
fn digest_is_a_tagged_sha256_of_the_raw_bytes() {
    assert_eq!(digest(S_COMPOUND), "a8643a8654662d73be0a3092147f8ecfdb53210b917b4963dcd81dd0f759145d");
    // 뜻이 같아도 바이트가 다르면 다른 digest — 훅이 받은 바이트 그대로만 낸다
    assert_ne!(digest(S_COMPOUND), digest(&S_COMPOUND.replace(",\"behavior\"", ", \"behavior\"")));
    assert_eq!(of(S_COMPOUND).digest, digest(S_COMPOUND));
}

#[test]
fn broad_rules_are_the_wide_step_with_a_warning() {
    let broad: Vec<String> = vec![
        rules(&[("Bash", None)], "session"),
        rules(&[("Bash", Some("*"))], "session"),
        rules(&[("Bash", Some(":*"))], "session"),
        rules(&[("Bash", Some("* --force"))], "session"),
        rules(&[("PowerShell", Some("*"))], "session"),
        rules(&[("WebSearch", None)], "localSettings"),
        rules(&[("Read", Some("//**"))], "session"),
        rules(&[("Read", Some("~/**"))], "session"),
        rules(&[("Read", Some("//Users/me/**"))], "session"),
        rules(&[("Read", Some("//Users/**"))], "session"),
        rules(&[("Edit", Some("/**"))], "localSettings"),
        rules(&[("Edit", Some("**"))], "localSettings"),
        rules(&[("mcp__srv", None)], "localSettings"),
        rules(&[("mcp__srv__*", None)], "localSettings"),
        rules(&[("*", None)], "session"),
        rules(&[("WebFetch", Some("domain:*"))], "localSettings"),
        rules(&[("WebFetch", Some("domain:*.com"))], "localSettings"),
        rules(&[("Bash", Some("git status")), ("Bash", None)], "session"),
        // 셸·인터프리터·다른 명령을 띄우는 명령의 접두 규칙 — 뒤에 붙는 글로 무엇이든 실행한다
        rules(&[("Bash", Some("python3:*"))], "session"),
        rules(&[("Bash", Some("python3.12 -c:*"))], "session"),
        rules(&[("Bash", Some("bash:*"))], "session"),
        rules(&[("Bash", Some("sh -c:*"))], "session"),
        rules(&[("Bash", Some("node:*"))], "session"),
        rules(&[("Bash", Some("env:*"))], "session"),
        rules(&[("Bash", Some("xargs:*"))], "session"),
        rules(&[("Bash", Some("/usr/bin/sudo:*"))], "session"),
        rules(&[("PowerShell", Some("pwsh.exe:*"))], "session"),
        r#"[{"type":"addDirectories","directories":["/"],"destination":"session"}]"#.into(),
        r#"[{"type":"addDirectories","directories":["/Users"],"destination":"session"}]"#.into(),
        r#"[{"type":"addDirectories","directories":["/Users/me"],"destination":"session"}]"#.into(),
        r#"[{"type":"addDirectories","directories":["~"],"destination":"session"}]"#.into(),
        r#"[{"type":"addDirectories","directories":["/Users/me/proj","/tmp"],"destination":"session"}]"#.into(),
    ];
    for b in &broad {
        let o = of(b);
        assert_eq!(o.need, Need::Wide, "넓은 단계: {b}");
        assert!(o.confirm && !o.warn.is_empty() && o.lines.iter().any(|l| l.broad), "경고: {b}");
        // 넓은 항목마다 경고 한 줄 — 그 뒤로 무슨 일이 생기는지(사실만)
        assert!(o.warn.iter().any(|w| w.contains("이 뒤로")), "뒤에 생길 일: {b} {:?}", o.warn);
    }
    let narrow: Vec<String> = vec![
        rules(&[("Bash", Some("npm run build:*"))], "session"),
        rules(&[("Bash", Some("git status"))], "session"),
        rules(&[("Bash", Some("python3 scripts/check.py"))], "session"),
        rules(&[("Bash", Some("pythonic-tool:*"))], "session"),
        rules(&[("Read", Some("//Users/me/proj/**"))], "session"),
        rules(&[("Read", Some("~/proj/**"))], "session"),
        rules(&[("Edit", Some("src/**"))], "session"),
        rules(&[("mcp__srv__tool", None)], "session"),
        rules(&[("WebFetch", Some("domain:docs.example.com"))], "session"),
        r#"[{"type":"addDirectories","directories":["/Users/me/proj"],"destination":"session"}]"#.into(),
        r#"[{"type":"addDirectories","directories":["/tmp/x"],"destination":"session"}]"#.into(),
    ];
    for n in &narrow {
        let o = of(n);
        assert_eq!(o.need, Need::Session, "좁은 규칙: {n}");
        assert!(o.warn.is_empty() && !o.confirm, "{n}");
    }
}

#[test]
fn modes_and_destinations_set_the_need() {
    let mode = |m: &str, dest: &str| of(&format!(r#"[{{"type":"setMode","mode":"{m}","destination":"{dest}"}}]"#));
    for m in ["bypassPermissions", "auto", "dontAsk"] {
        let o = mode(m, "session");
        assert_eq!((o.need, o.confirm), (Need::Wide, true), "{m}");
        assert!(o.pc_why.iter().any(|w| w.contains(m)));
    }
    assert!(mode("bypassPermissions", "session").warn.iter().any(|w| w.contains("확인 창 없이 모든 도구를 실행합니다")));
    assert!(mode("dontAsk", "session").warn.iter().any(|w| w.contains("묻지 않고 거부합니다")));
    assert!(mode("auto", "session").warn.iter().any(|w| w.contains("묻지 않고 실행합니다")));
    for m in ["bypassPermissions", "auto", "dontAsk"] {
        assert_eq!(mode(m, "session").warn.len(), 1, "모드마다 경고 한 줄: {m}");
    }
    let saved = mode("acceptEdits", "localSettings");
    assert!(saved.warn.iter().any(|w| w.contains("다음 세션부터도 acceptEdits")), "{:?}", saved.warn);
    let both = mode("bypassPermissions", "userSettings");
    assert_eq!((both.need, both.warn.len(), both.pc_why.len()), (Need::Wide, 3, 2), "넓은 모드 + 저장 + 사용자 설정: {:?}", both.warn);
    assert!(of(&rules(&[("Bash", Some("ls"))], "cliArg")).warn.iter().any(|w| w.contains("명령줄 인자처럼")));
    let deny_all = of(r#"[{"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"deny","destination":"session"}]"#);
    assert!(deny_all.warn.iter().any(|w| w.contains("묻지 않고 거부됩니다")) && !deny_all.warn.iter().any(|w| w.contains("실행됩니다")), "{:?}", deny_all.warn);
    assert_eq!(mode("acceptEdits", "userSettings").need, Need::Wide, "기본 모드를 설정 파일에 저장");
    assert_eq!(mode("acceptEdits", "localSettings").need, Need::Wide);
    assert_eq!(mode("plan", "session").need, Need::Persist);
    assert_eq!(mode("default", "session").need, Need::Persist);
    assert_eq!(of(&rules(&[("Bash", Some("ls"))], "cliArg")).need, Need::Wide, "cliArg 는 넓은 단계");
    let p = of(&rules(&[("Bash", Some("ls"))], "projectSettings"));
    assert_eq!(p.need, Need::Persist);
    assert!(p.warn.iter().any(|w| w.contains("공유") || w.contains("다른 사람")), "{:?}", p.warn);
    let u = of(&rules(&[("Bash", Some("ls"))], "userSettings"));
    assert!(u.warn.iter().any(|w| w.contains("모든 프로젝트")));
    // deny·ask 규칙(조이는 쪽)도 저장 위치를 따른다
    let deny = of(r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm:*"}],"behavior":"deny","destination":"session"}]"#);
    assert_eq!((deny.need, deny.lines[0].text.contains("거부")), (Need::Session, true));
}

fn mem() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    crate::db::migrate(&c).unwrap();
    c.execute(
        "INSERT INTO session (id, project_dir, live_name, first_at, last_at) VALUES (?1, '/tmp/x', '정리 작업', '2026-10-01T00:00:00Z', '2026-10-01T00:00:00Z')",
        params![SID],
    )
    .unwrap();
    c
}

#[test]
fn phone_scope_gates_the_need() {
    let c = mem();
    let (session, persist, wide) = (of(S_READ), of(S_COMPOUND), of(&rules(&[("Bash", None)], "session")));
    let bypass = of(r#"[{"type":"setMode","mode":"bypassPermissions","destination":"session"}]"#);
    // 저장값이 없으면 가장 넓은 값(모두) — 모든 단계를 폰에서도 고른다
    assert_eq!((PHONE_DEFAULT, phone_scope(&c, "p1")), (3, 3), "저장값 없음 = 모두");
    for o in [&session, &persist, &wide, &bypass, &of(S_TOUCH)] {
        assert!(phone_allows(&c, "p1", o).is_ok(), "{:?}", o.lines);
    }
    // 사용자가 고른 저장값은 그대로 따른다(기본이 바뀌어도 덮어쓰지 않는다)
    set_phone_scope(&c, "p1", 1).unwrap();
    assert_eq!(phone_scope(&c, "p1"), 1);
    assert!(phone_allows(&c, "p1", &session).is_ok());
    let e = phone_allows(&c, "p1", &persist).unwrap_err();
    assert!(e.contains("'이 세션 동안만'") && e.contains("범위를 넓히면"), "{e}");
    let e = phone_allows(&c, "p1", &wide).unwrap_err();
    assert!(e.contains("넓은 선택지(넓은 규칙)") && e.contains("'모두'"), "{e}");
    set_phone_scope(&c, "p1", 2).unwrap();
    assert!(phone_allows(&c, "p1", &persist).is_ok() && phone_allows(&c, "p1", &of(S_TOUCH)).is_ok());
    assert!(phone_allows(&c, "p1", &wide).unwrap_err().contains("'설정에 저장·모드 바꾸기까지'"), "저장까지면 넓은 단계는 안 된다");
    assert!(phone_allows(&c, "p1", &bypass).is_err(), "저장까지면 bypass 로 올리지 못한다");
    set_phone_scope(&c, "p1", 3).unwrap();
    assert!(phone_allows(&c, "p1", &wide).is_ok() && phone_allows(&c, "p1", &bypass).is_ok(), "모두면 넓은 단계도");
    set_phone_scope(&c, "p1", 0).unwrap();
    assert!(phone_allows(&c, "p1", &session).unwrap_err().contains("꺼 두었습니다"));
    assert!(phone_allows(&c, "p1", &wide).unwrap_err().contains("꺼 두었습니다"));
    assert!(set_phone_scope(&c, "p1", 4).is_err() && set_phone_scope(&c, "p1", -1).is_err());
    assert!(set_phone_scope(&c, "../x", 1).is_err() && set_phone_scope(&c, "", 1).is_err());
    assert_eq!(phone_scope(&c, "p1"), 0, "끈 값은 그대로");
    // 깨진 저장값은 기본으로
    crate::db::set_meta(&c, "perm.always.p2", "9").unwrap();
    assert_eq!(phone_scope(&c, "p2"), PHONE_DEFAULT);
    assert!(setting_ok(SETTING, 0) == Some(true) && setting_ok(SETTING, 2) == Some(false) && setting_ok("x", 1).is_none());
    assert_eq!((scope_label(0), scope_label(1), scope_label(2), scope_label(3)), ("끔", "이 세션 동안만", "설정에 저장·모드 바꾸기까지", "모두"));
}

#[test]
fn audit_has_no_rule_text_or_paths() {
    let a = audit(&of(S_COMPOUND));
    assert!(a.contains("addRules@localSettings") && !a.contains("mkdir") && !a.contains("out/"), "{a}");
    assert!(a.contains(&digest(S_COMPOUND)[..16]) && !a.contains(&digest(S_COMPOUND)[16..]));
    let t = audit(&of(S_TOUCH));
    assert!(t.contains("setMode:acceptEdits@session") && t.contains("addDirectories@session") && !t.contains("/Users"), "{t}");
}

// ── 요청 파일 · 앱 쪽 답 ─────────────────────────────────────────────────────

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aiinbox-always-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn req_with(dir: &Path, kind: &str, tool: &str, input: &str, cwd: &str, sugg: Option<&str>) -> Req {
    let id = crate::relay::hex(&crate::relay::random::<16>());
    let canonical = prompt::canonical(kind, tool, input, cwd, SID, "toolu_01");
    let r = Req {
        v: 1,
        digest: prompt::digest_of(&canonical),
        id: id.clone(),
        nonce: crate::relay::hex(&crate::relay::random::<32>()),
        canonical,
        kind: kind.into(),
        session_id: SID.into(),
        tool_name: tool.into(),
        tool_use_id: "toolu_01".into(),
        mode: Some("default".into()),
        cwd: cwd.into(),
        transcript_path: None,
        transcript_start: None,
        agent_id: None,
        agent_type: None,
        agent_shape: None,
        hook_pid: 4242,
        claude_pid: None,
        created_ms: NOW,
        expires_ms: NOW + 600_000,
        suggestions: sugg.map(str::to_string),
    };
    prompt::write_atomic(&prompt::file(dir, &id, "req"), &serde_json::to_vec(&r).unwrap()).unwrap();
    r
}

#[test]
fn offer_for_hides_only_unreadable_hidden_and_questions_and_widens_grade_c() {
    let d = tmp("hide");
    let ok = req_with(&d, "allow", "Bash", COPY, "/w/shop", Some(S_COMPOUND));
    let base = offer_for(&ok, HOME).expect("B 등급 · 꼴 맞음");
    assert_eq!((base.need, base.warn.len()), (Need::Persist, 0));
    // 위험 등급 C — 숨기지 않고 넓은 단계 + 맨 앞 경고 한 줄(까닭 · 뒤에 생길 일) + 한 번 더 확인
    let rm = req_with(&d, "allow", "Bash", r#"{"command":"rm -rf build"}"#, "/w/shop", Some(S_COMPOUND));
    let c = offer_for(&rm, HOME).expect("등급 C 도 선택지가 있다");
    assert_eq!((c.need, c.confirm, c.digest.as_str(), c.raw.as_str()), (Need::Wide, true, digest(S_COMPOUND).as_str(), S_COMPOUND));
    assert!(c.warn[0].starts_with("위험 등급 C 요청(") && c.warn[0].contains("묻지 않고 실행됩니다"), "{:?}", c.warn);
    assert!(c.pc_why.contains(&"위험 등급 C 요청".to_string()));
    let mcp = req_with(&d, "allow", "mcp__mocksrv__echo_tool", r#"{"text":"hi"}"#, "/w/shop", Some(S_MCP));
    let m = offer_for(&mcp, HOME).expect("MCP 도구(등급 C)도 선택지가 있다");
    assert!(m.need == Need::Wide && m.warn[0].contains("MCP 도구"), "{:?}", m.warn);
    let deny = r#"[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"rm -rf build"}],"behavior":"deny","destination":"session"}]"#;
    let rm_deny = req_with(&d, "allow", "Bash", r#"{"command":"rm -rf build"}"#, "/w/shop", Some(deny));
    let w = offer_for(&rm_deny, HOME).unwrap().warn;
    assert!(w[0].contains("그대로 적용") && !w[0].contains("실행됩니다"), "거부 규칙은 실행된다고 쓰지 않는다: {w:?}");
    let hidden = req_with(&d, "allow", "Bash", "{\"command\":\"ls \\u202e x\"}", "/w/shop", Some(S_COMPOUND));
    assert!(offer_for(&hidden, HOME).is_none(), "인자의 숨은 글자");
    let cwd_hidden = req_with(&d, "allow", "Bash", COPY, "/w/sh\u{200B}op", Some(S_COMPOUND));
    assert!(offer_for(&cwd_hidden, HOME).is_none(), "작업 폴더의 숨은 글자");
    let ask = r#"{"questions":[{"question":"어느 쪽?","options":[{"label":"A"},{"label":"B"}]}]}"#;
    let choice = req_with(&d, "choice", "AskUserQuestion", ask, "/w/shop", Some(S_COMPOUND));
    assert!(offer_for(&choice, HOME).is_none(), "질문 도구");
    let none = req_with(&d, "allow", "Bash", COPY, "/w/shop", None);
    assert!(offer_for(&none, HOME).is_none(), "제안 없음");
    let mut unreadable = req_with(&d, "allow", "Bash", COPY, "/w/shop", Some(S_COMPOUND));
    unreadable.canonical = unreadable.canonical.replace("\"copy\"", "\"\\ud800\"");
    assert!(offer_for(&unreadable, HOME).is_none(), "인자를 읽을 수 없음");
    let _ = std::fs::remove_dir_all(&d);
}

fn res_value(dir: &Path, id: &str) -> (Value, String) {
    let b = std::fs::read(prompt::file(dir, id, "res")).unwrap();
    (serde_json::from_slice(&b).unwrap(), String::from_utf8(b).unwrap())
}

#[test]
fn desktop_answer_writes_only_the_digest_and_records_an_audit() {
    let c = mem();
    let d = tmp("desk");
    let alive = |_: i64| true;
    let r = req_with(&d, "allow", "Bash", COPY, "/w/shop", Some(S_COMPOUND));
    prompt::tick(&c, &d, NOW + 100, &alive);
    let l = prompt::list(&c, &d, NOW + 200);
    let a = l[0].always.as_ref().expect("카드에 '항상 허용' 선택지");
    assert_eq!((a.digest.as_str(), a.need, a.raw.as_str()), (digest(S_COMPOUND).as_str(), Need::Persist, S_COMPOUND));
    // 다른 digest(사람이 본 것과 다른 목록) — 받지 않는다
    assert_eq!(
        prompt::answer_by(&c, &d, &r.id, &r.digest, "allow", None, Some(&"0".repeat(64)), NOW + 300, AnsweredBy::Desktop),
        Err(AnswerErr::Mismatch)
    );
    // 거부·터미널에는 실을 수 없다
    assert!(matches!(prompt::answer_by(&c, &d, &r.id, &r.digest, "deny", None, Some(&a.digest), NOW + 300, AnsweredBy::Desktop), Err(AnswerErr::Bad(_))));
    assert!(matches!(prompt::answer_by(&c, &d, &r.id, &r.digest, "pass", None, Some(&a.digest), NOW + 300, AnsweredBy::Desktop), Err(AnswerErr::Bad(_))));
    assert_eq!(prompt::answer_by(&c, &d, &r.id, &r.digest, "allow", None, Some(&a.digest), NOW + 300, AnsweredBy::Desktop).unwrap(), "answered");
    let (v, raw) = res_value(&d, &r.id);
    assert_eq!((v["decision"].as_str(), v["always"].as_str()), (Some("allow"), Some(a.digest.as_str())));
    assert!(!raw.contains("updatedPermissions") && !raw.contains("mkdir") && !raw.contains("addRules"), "응답 파일엔 digest 만: {raw}");
    let audit_col: Option<String> = c.query_row("SELECT always FROM prompt WHERE id = ?1", params![r.id], |x| x.get(0)).unwrap();
    let audit_col = audit_col.expect("감사 기록");
    assert!(audit_col.contains("addRules@localSettings") && !audit_col.contains("mkdir"), "{audit_col}");
    let after = prompt::list(&c, &d, NOW + 400);
    assert!(after[0].always_applied && after[0].always.is_none());
    // 한 번 허용은 감사 기록 없음
    let r2 = req_with(&d, "allow", "Bash", COPY, "/w/shop", Some(S_COMPOUND));
    prompt::tick(&c, &d, NOW + 500, &alive);
    prompt::answer_by(&c, &d, &r2.id, &r2.digest, "allow", None, None, NOW + 600, AnsweredBy::Desktop).unwrap();
    let (v2, _) = res_value(&d, &r2.id);
    assert!(v2.get("always").is_none());
    let none: Option<String> = c.query_row("SELECT always FROM prompt WHERE id = ?1", params![r2.id], |x| x.get(0)).unwrap();
    assert!(none.is_none());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn grade_c_is_answerable_with_the_wide_step_and_setting_off_and_phone_scope_refuse() {
    let c = mem();
    let d = tmp("refuse");
    let alive = |_: i64| true;
    // 등급 C — 카드에 넓은 단계로 보이고 PC 에서 답할 수 있다
    let rm = req_with(&d, "allow", "Bash", r#"{"command":"rm -rf build"}"#, "/w/shop", Some(S_COMPOUND));
    prompt::tick(&c, &d, NOW + 100, &alive);
    let l = prompt::list(&c, &d, NOW + 150);
    let a = l.iter().find_map(|v| v.always.clone()).expect("등급 C 카드에 선택지");
    assert_eq!(a.need, Need::Wide);
    // 폰 — 범위 2 면 거절, 기본(모두)이면 된다
    set_phone_scope(&c, "p1", 2).unwrap();
    let e = prompt::answer_by(&c, &d, &rm.id, &rm.digest, "allow", None, Some(&a.digest), NOW + 160, AnsweredBy::Phone("p1")).unwrap_err();
    assert!(matches!(&e, AnswerErr::Bad(m) if m.contains("위험 등급 C")), "{e:?}");
    assert_eq!(prompt::answer_by(&c, &d, &rm.id, &rm.digest, "allow", None, Some(&a.digest), NOW + 200, AnsweredBy::Desktop).unwrap(), "answered");
    let (v, _) = res_value(&d, &rm.id);
    assert_eq!(v["always"].as_str(), Some(digest(S_COMPOUND).as_str()));
    // 설정 끔 — 선택지 없음 · 답 거절
    let r = req_with(&d, "allow", "Bash", COPY, "/w/shop", Some(S_COMPOUND));
    prompt::tick(&c, &d, NOW + 300, &alive);
    crate::db::set_meta(&c, &format!("setting.{SETTING}"), "0").unwrap();
    assert!(prompt::list(&c, &d, NOW + 350).iter().all(|v| v.always.is_none()));
    assert!(matches!(
        prompt::answer_by(&c, &d, &r.id, &r.digest, "allow", None, Some(&digest(S_COMPOUND)), NOW + 400, AnsweredBy::Desktop),
        Err(AnswerErr::Bad(_))
    ));
    crate::db::set_meta(&c, &format!("setting.{SETTING}"), "1").unwrap();
    // 폰 — 이 세션만으로 고른 폰은 저장되는 규칙을 거절, 저장까지면 된다
    set_phone_scope(&c, "p1", 1).unwrap();
    let e = prompt::answer_by(&c, &d, &r.id, &r.digest, "allow", None, Some(&digest(S_COMPOUND)), NOW + 500, AnsweredBy::Phone("p1")).unwrap_err();
    assert!(matches!(&e, AnswerErr::Bad(m) if m.contains("이 세션 동안만")), "{e:?}");
    set_phone_scope(&c, "p1", 2).unwrap();
    assert_eq!(prompt::answer_by(&c, &d, &r.id, &r.digest, "allow", None, Some(&digest(S_COMPOUND)), NOW + 600, AnsweredBy::Phone("p1")).unwrap(), "answered");
    let by: String = c.query_row("SELECT answered_by FROM prompt WHERE id = ?1", params![r.id], |x| x.get(0)).unwrap();
    assert_eq!(by, "phone:p1");
    let _ = std::fs::remove_dir_all(&d);
}
