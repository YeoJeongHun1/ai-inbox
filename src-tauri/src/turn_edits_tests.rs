// 요청별 변경 보기 — 합성 JSONL 벡터(실제 기록을 복사하지 않는다)
use super::*;
use serde_json::json;

fn line(v: Value) -> String {
    v.to_string()
}

fn human(uuid: &str, text: &str) -> String {
    line(json!({"type":"user","uuid":uuid,"timestamp":"2026-11-09T00:00:00Z","message":{"role":"user","content":text},"origin":{"kind":"human"}}))
}

fn tool(name: &str, input: Value, side: bool) -> String {
    line(json!({"type":"assistant","uuid":"x","isSidechain":side,"timestamp":"2026-11-09T00:00:01Z",
        "message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":name,"input":input}]}}))
}

/// 줄들 → (바이트 자리, 글)
fn with_offsets(lines: &[String]) -> Vec<(u64, String)> {
    let mut at = 0u64;
    lines
        .iter()
        .map(|l| {
            let o = at;
            at += l.len() as u64 + 1;
            (o, l.clone())
        })
        .collect()
}

fn run(agent: &str, lines: &[String], start: &str, next: Option<&str>) -> Option<(Vec<EditOp>, bool)> {
    let v = with_offsets(lines);
    collect(agent, v.iter().map(|(o, l)| (*o, l.as_str())), start, next)
}

fn claude_fixture() -> Vec<String> {
    vec![
        human("u1", "고쳐 줘"),
        tool("Read", json!({"file_path":"/w/a.rs"}), false),
        tool("Edit", json!({"file_path":"/w/a.rs","old_string":"let x = 1;","new_string":"let x = 2;"}), false),
        tool("MultiEdit", json!({"file_path":"/w/b.rs","edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":"d","replace_all":true}]}), false),
        tool("Write", json!({"file_path":"/w/new.md","content":"# 제목\n본문\n"}), false),
        tool("Edit", json!({"file_path":"/w/side.rs","old_string":"s","new_string":"t"}), true),
        tool("NotebookEdit", json!({"notebook_path":"/w/n.ipynb","new_source":"print(1)"}), false),
        human("u2", "다음"),
        tool("Edit", json!({"file_path":"/w/c.rs","old_string":"1","new_string":"2"}), false),
    ]
}

#[test]
fn claude_edit_multiedit_write_notebook_until_next_prompt() {
    let (ops, clipped) = run("claude", &claude_fixture(), "u1", Some("u2")).expect("시작 줄");
    assert!(!clipped);
    let got: Vec<(&str, &str)> = ops.iter().map(|o| (o.tool.as_str(), o.path.as_str())).collect();
    assert_eq!(
        got,
        vec![("Edit", "/w/a.rs"), ("MultiEdit", "/w/b.rs"), ("MultiEdit", "/w/b.rs"), ("Write", "/w/new.md"), ("NotebookEdit", "/w/n.ipynb")],
        "Read·사이드체인(하위) 편집은 빠지고, 다음 요청의 편집은 안 들어온다"
    );
    assert_eq!(ops[0].old.as_deref(), Some("let x = 1;"));
    assert_eq!(ops[0].new.as_deref(), Some("let x = 2;"));
    assert!(ops[2].replace_all && !ops[1].replace_all);
    assert_eq!(ops[3].old, None, "Write 는 바꾸기 전 내용이 기록에 없다");
    assert_eq!(ops[3].new.as_deref(), Some("# 제목\n본문\n"));
    assert!(ops.iter().all(|o| !o.path.is_empty()), "경로는 늘 있다");
}

#[test]
fn claude_last_turn_runs_to_end_and_missing_start_is_none() {
    let (ops, _) = run("claude", &claude_fixture(), "u2", None).unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].path, "/w/c.rs");
    assert!(run("claude", &claude_fixture(), "nope", None).is_none(), "기록에 그 요청이 없으면 None");
}

#[test]
fn claude_position_ids_are_byte_offsets() {
    let mut lines = claude_fixture();
    // uuid 없는 요청 줄 — 위치 ID 로 찾는다
    lines[0] = line(json!({"type":"user","timestamp":"2026-11-09T00:00:00Z","message":{"role":"user","content":"고쳐 줘"}}));
    let offs = with_offsets(&lines);
    let start = format!("pos-{}", offs[0].0);
    let next = format!("pos-{}", offs[7].0);
    let (ops, _) = run("claude", &lines, &start, Some(&next)).unwrap();
    assert_eq!(ops.len(), 5);
}

#[test]
fn secrets_are_redacted() {
    let lines = vec![
        human("u1", "키 넣어"),
        tool("Edit", json!({"file_path":"/w/.env","old_string":concat!("API_KEY=plac", "eholder"),"new_string":concat!("API_KEY=sk-", "ant-abcdefghijklmnopqrstuvwxyz0123")}), false),
        tool("Write", json!({"file_path":"/w/cfg.json","content":"{\"password\": \"hunter2hunter2\"}\n"}), false),
    ];
    let (ops, _) = run("claude", &lines, "u1", None).unwrap();
    let new0 = ops[0].new.as_deref().unwrap();
    assert!(!new0.contains("abcdefghijklmnopqrstuvwxyz0123"), "{new0}");
    assert!(new0.contains("가림"));
    assert!(!ops[1].new.as_deref().unwrap().contains("hunter2hunter2"));
}

fn codex(v: Value) -> String {
    line(v)
}

#[test]
fn codex_apply_patch_both_shapes_within_turn() {
    let p1 = "*** Begin Patch\n*** Update File: /w/a.py\n@@\n-x = 1\n+x = 2\n*** End Patch";
    let p2 = "*** Begin Patch\n*** Add File: /w/b.py\n+print(1)\n*** End Patch";
    let p3 = "*** Begin Patch\n*** Delete File: /w/c.py\n*** End Patch";
    let lines = vec![
        codex(json!({"timestamp":"t","type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}})),
        codex(json!({"timestamp":"t","type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","input":p1}})),
        codex(json!({"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"apply_patch","arguments":json!({"input":p2}).to_string()}})),
        codex(json!({"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}"}})),
        codex(json!({"timestamp":"t","type":"event_msg","payload":{"type":"task_started","turn_id":"t2"}})),
        codex(json!({"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"apply_patch","arguments":json!({"command":["apply_patch",p3]}).to_string()}})),
    ];
    let (ops, _) = run("codex", &lines, "t1", None).unwrap();
    assert_eq!(ops.iter().map(|o| o.path.as_str()).collect::<Vec<_>>(), vec!["/w/a.py", "/w/b.py"]);
    assert!(ops.iter().all(|o| o.tool == "apply_patch" && o.patch.is_some()));
    let (ops2, _) = run("codex", &lines, "t2", None).unwrap();
    assert_eq!(ops2.len(), 1);
    assert_eq!(ops2[0].path, "/w/c.py");
    assert!(run("codex", &lines, "t9", None).is_none());
}

#[test]
fn ops_cap_marks_clipped() {
    let mut lines = vec![human("u1", "많이")];
    for i in 0..(OPS_MAX + 5) {
        lines.push(tool("Edit", json!({"file_path":format!("/w/{i}.rs"),"old_string":"a","new_string":"b"}), false));
    }
    let (ops, clipped) = run("claude", &lines, "u1", None).unwrap();
    assert_eq!(ops.len(), OPS_MAX);
    assert!(clipped);
}

#[test]
fn read_file_and_missing_reasons() {
    let dir = std::env::temp_dir().join(format!("conoti-turn-edits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("s.jsonl");
    std::fs::write(&f, claude_fixture().join("\n") + "\n").unwrap();
    let p = f.to_string_lossy().to_string();
    let (ops, _) = read_file(&p, "claude", "u1", Some("u2")).unwrap().unwrap();
    assert_eq!(ops.len(), 5);
    let w = |path: Option<String>, uuid: &str| Where { path, uuid: uuid.into(), next: None, agent: "claude", cwd: Some("/w".into()) };
    let ok = edits_of(w(Some(p.clone()), "u2"));
    assert!(ok.missing.is_none() && ok.ops.len() == 1 && ok.cwd.as_deref() == Some("/w"));
    assert!(edits_of(w(None, "u1")).missing.is_some(), "기록 위치 없음");
    assert!(edits_of(w(Some(dir.join("없음.jsonl").to_string_lossy().into()), "u1")).missing.is_some(), "파일 없음");
    assert!(edits_of(w(Some(p), "zz")).missing.is_some(), "요청 줄 없음");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn where_of_reads_next_prompt_and_agent() {
    let c = Connection::open_in_memory().unwrap();
    crate::db::migrate(&c).unwrap();
    c.execute_batch(
        "INSERT INTO session (id, transcript_path, project_dir) VALUES ('s1', '/x/s1.jsonl', '/w');
         INSERT INTO turn (id, session_id, prompt_uuid, seq, prompt_at, status) VALUES (1, 's1', 'u1', 1, '2026-11-09T00:00:00Z', 'done');
         INSERT INTO turn (id, session_id, prompt_uuid, seq, prompt_at, status) VALUES (2, 's1', 'u2', 2, '2026-11-09T00:01:00Z', 'done');",
    )
    .unwrap();
    let w = where_of(&c, 1).unwrap();
    assert_eq!((w.uuid.as_str(), w.next.as_deref(), w.agent, w.path.as_deref()), ("u1", Some("u2"), "claude", Some("/x/s1.jsonl")));
    assert_eq!(where_of(&c, 2).unwrap().next, None);
    assert!(where_of(&c, 99).is_err());
}
