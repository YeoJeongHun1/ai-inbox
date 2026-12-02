//! 요청별 변경 보기(읽기 전용) — 그 요청의 대화 기록(JSONL)을 **필요할 때 다시 읽어** 편집 도구 입력을 모은다. 저장하지 않는다.
//!
//! - Claude: 요청 줄(`uuid` = `prompt_uuid`, 위치 ID `pos-<바이트>` 면 그 자리)부터 다음 요청 줄 앞까지의 어시스턴트 `tool_use` 중
//!   Edit · MultiEdit · Write · NotebookEdit. 하위 에이전트(사이드체인) 줄은 뺀다(하위 편집은 다른 파일이라 아직 모으지 않는다).
//! - Codex: `task_started`(turn_id) 부터 다음 `task_started` 앞까지의 `apply_patch`(custom_tool_call 의 input · function_call 의 arguments).
//! - 기록에 남은 변경만 잡힌다(셸 명령으로 바꾼 파일은 빠진다) — 화면이 "기록 기준"이라고 알린다.
//! - 값은 `text::redact` 로 가린다(시크릿처럼 보이는 값). 조각마다 글자 수 상한이 있고, 넘치면 `clipped`.
//! - 폰으로는 보내지 않는다(데스크톱 명령만).

use std::fs::File;
use std::io::{BufRead, BufReader};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::text;

type R<T> = Result<T, String>;

/// 조각 하나(바꾸기 전·뒤 · 덮어쓴 내용 · 패치)의 글자 수 상한
pub const PIECE_MAX: usize = 400_000;
/// 요청 하나에서 모으는 편집 수 상한
pub const OPS_MAX: usize = 400;

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct EditOp {
    /// Edit · MultiEdit · Write · NotebookEdit · apply_patch
    pub tool: String,
    /// 대상 경로(apply_patch 는 패치 안의 첫 파일 — 화면이 패치를 파일별로 다시 나눈다)
    pub path: String,
    /// 바꾸기 전 조각(Edit·MultiEdit). Write·NotebookEdit·apply_patch 는 없음
    pub old: Option<String>,
    /// 바꾼 뒤 조각 · 덮어쓴 전체(Write) · 새 셀 내용(NotebookEdit)
    pub new: Option<String>,
    /// apply_patch 원문
    pub patch: Option<String>,
    pub replace_all: bool,
    pub at: Option<String>,
}

#[derive(Serialize, Debug, Default)]
pub struct TurnEdits {
    /// claude | codex
    pub agent: String,
    pub ops: Vec<EditOp>,
    /// 원본을 못 읽은 까닭(없으면 정상) — 기록 파일이 없음 · 그 요청 줄을 못 찾음
    pub missing: Option<String>,
    /// 상한에 걸려 자른 것이 있다
    pub clipped: bool,
    /// 경로를 줄여 보일 작업 폴더
    pub cwd: Option<String>,
}

fn piece(s: &str, clipped: &mut bool) -> String {
    let out = text::redact(s);
    if out.chars().count() > PIECE_MAX {
        *clipped = true;
        return out.chars().take(PIECE_MAX).collect();
    }
    out
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// 요청 경계 — 줄의 `uuid` 또는 위치 ID(`pos-<바이트 자리>`)
fn is_mark(id: &str, line: &str, offset: u64, key: &str) -> bool {
    if let Some(pos) = id.strip_prefix("pos-") {
        return pos.parse::<u64>().ok() == Some(offset);
    }
    if !line.contains(id) {
        return false;
    }
    serde_json::from_str::<Value>(line).ok().and_then(|v| v.get(key).and_then(Value::as_str).map(|u| u == id)).unwrap_or(false)
}

/// Codex 요청 경계 줄 — `event_msg` 의 `task_started` 이고 turn_id 가 id(또는 위치 ID 가 그 자리)
fn codex_start(line: &str, offset: u64, id: Option<&str>) -> bool {
    if !line.contains("task_started") {
        return false;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return false };
    let p = v.get("payload");
    if str_of(&v, "type") != Some("event_msg") || p.and_then(|p| str_of(p, "type")) != Some("task_started") {
        return false;
    }
    match id {
        None => true,
        Some(id) => match id.strip_prefix("pos-") {
            Some(pos) => pos.parse::<u64>().ok() == Some(offset),
            None => p.and_then(|p| str_of(p, "turn_id")) == Some(id),
        },
    }
}

/// 줄 하나(Claude 어시스턴트 줄)의 편집 도구 → ops
fn claude_line(v: &Value, ops: &mut Vec<EditOp>, clipped: &mut bool) {
    if v.get("isSidechain").and_then(Value::as_bool) == Some(true) || str_of(v, "type") != Some("assistant") {
        return;
    }
    let at = str_of(v, "timestamp").map(str::to_string);
    let Some(blocks) = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else { return };
    for b in blocks {
        if str_of(b, "type") != Some("tool_use") {
            continue;
        }
        let name = str_of(b, "name").unwrap_or("");
        let Some(input) = b.get("input") else { continue };
        let path = str_of(input, "file_path").or_else(|| str_of(input, "notebook_path")).unwrap_or("").to_string();
        let base = EditOp { tool: name.to_string(), path: path.clone(), at: at.clone(), ..Default::default() };
        match name {
            "Edit" => ops.push(EditOp {
                old: Some(piece(str_of(input, "old_string").unwrap_or(""), clipped)),
                new: Some(piece(str_of(input, "new_string").unwrap_or(""), clipped)),
                replace_all: input.get("replace_all").and_then(Value::as_bool).unwrap_or(false),
                ..base
            }),
            "MultiEdit" => {
                for ed in input.get("edits").and_then(Value::as_array).into_iter().flatten() {
                    ops.push(EditOp {
                        old: Some(piece(str_of(ed, "old_string").unwrap_or(""), clipped)),
                        new: Some(piece(str_of(ed, "new_string").unwrap_or(""), clipped)),
                        replace_all: ed.get("replace_all").and_then(Value::as_bool).unwrap_or(false),
                        ..base.clone()
                    });
                }
            }
            "Write" => ops.push(EditOp { new: Some(piece(str_of(input, "content").unwrap_or(""), clipped)), ..base }),
            "NotebookEdit" => ops.push(EditOp { new: Some(piece(str_of(input, "new_source").unwrap_or(""), clipped)), ..base }),
            _ => {}
        }
    }
}

/// apply_patch 의 패치 글(형식 두 가지: custom_tool_call 의 input · function_call 의 arguments JSON)
fn codex_patch(p: &Value) -> Option<String> {
    let kind = str_of(p, "type")?;
    if !matches!(kind, "custom_tool_call" | "function_call") || str_of(p, "name") != Some("apply_patch") {
        return None;
    }
    if let Some(i) = str_of(p, "input") {
        return Some(i.to_string());
    }
    let args: Value = serde_json::from_str(str_of(p, "arguments")?).ok()?;
    if let Some(i) = str_of(&args, "input") {
        return Some(i.to_string());
    }
    // {"command": ["apply_patch", "<패치>"]}
    args.get("command").and_then(Value::as_array).and_then(|c| c.get(1)).and_then(Value::as_str).map(str::to_string)
}

fn first_patch_path(patch: &str) -> String {
    patch
        .lines()
        .find_map(|l| ["*** Add File: ", "*** Update File: ", "*** Delete File: "].iter().find_map(|pre| l.strip_prefix(pre)))
        .map(|x| x.trim().to_string())
        .unwrap_or_default()
}

/// 기록 줄들(바이트 자리, 글)에서 요청 하나의 편집을 모은다. 시작 줄을 못 찾으면 None
pub fn collect<'a>(agent: &str, lines: impl Iterator<Item = (u64, &'a str)>, start: &str, next: Option<&str>) -> Option<(Vec<EditOp>, bool)> {
    let codex = agent == "codex";
    let mut ops = Vec::new();
    let mut clipped = false;
    let mut on = false;
    for (offset, line) in lines {
        if !on {
            on = if codex { codex_start(line, offset, Some(start)) } else { is_mark(start, line, offset, "uuid") };
            continue;
        }
        let end = if codex { codex_start(line, offset, None) } else { next.is_some_and(|n| is_mark(n, line, offset, "uuid")) };
        if end {
            break;
        }
        if ops.len() >= OPS_MAX {
            clipped = true;
            break;
        }
        if codex {
            if !line.contains("apply_patch") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if str_of(&v, "type") != Some("response_item") {
                continue;
            }
            let Some(patch) = v.get("payload").and_then(codex_patch) else { continue };
            ops.push(EditOp {
                tool: "apply_patch".into(),
                path: first_patch_path(&patch),
                patch: Some(piece(&patch, &mut clipped)),
                at: str_of(&v, "timestamp").map(str::to_string),
                ..Default::default()
            });
        } else {
            if !line.contains("\"tool_use\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            claude_line(&v, &mut ops, &mut clipped);
        }
    }
    on.then_some((ops, clipped))
}

/// 기록 파일을 줄 단위로 읽어 `collect` 에 넘긴다(바이트 자리를 센다 — 위치 ID 가 바이트 자리다)
pub fn read_file(path: &str, agent: &str, start: &str, next: Option<&str>) -> Result<Option<(Vec<EditOp>, bool)>, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut rd = BufReader::new(f);
    let mut buf = String::new();
    let mut offset: u64 = 0;
    let mut lines: Vec<(u64, String)> = Vec::new();
    let mut started = false;
    // 시작 줄 전은 버리고, 시작 뒤 줄만 모은다(큰 기록 파일도 요청 하나 몫만 붙든다)
    loop {
        buf.clear();
        let n = match rd.read_line(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        let line = buf.trim_end_matches(['\n', '\r']);
        if !started {
            let hit = if agent == "codex" { codex_start(line, offset, Some(start)) } else { is_mark(start, line, offset, "uuid") };
            if hit {
                started = true;
                lines.push((offset, line.to_string()));
            }
        } else {
            let end = if agent == "codex" { codex_start(line, offset, None) } else { next.is_some_and(|x| is_mark(x, line, offset, "uuid")) };
            if end {
                break;
            }
            lines.push((offset, line.to_string()));
        }
        offset += n as u64;
    }
    Ok(collect(agent, lines.iter().map(|(o, l)| (*o, l.as_str())), start, next))
}

struct Where {
    path: Option<String>,
    uuid: String,
    next: Option<String>,
    agent: &'static str,
    cwd: Option<String>,
}

fn where_of(conn: &Connection, turn_id: i64) -> R<Where> {
    conn.query_row(
        "SELECT s.transcript_path, t.prompt_uuid, s.agent, s.project_dir,
                (SELECT n.prompt_uuid FROM turn n WHERE n.session_id = t.session_id AND n.seq > t.seq ORDER BY n.seq LIMIT 1)
           FROM turn t JOIN session s ON s.id = t.session_id WHERE t.id = ?1",
        params![turn_id],
        |r| {
            Ok(Where {
                path: r.get(0)?,
                uuid: r.get(1)?,
                agent: crate::api::agent_of(r.get(2)?),
                cwd: r.get(3)?,
                next: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "요청을 찾지 못했습니다".to_string())
}

fn edits_of(w: Where) -> TurnEdits {
    let mut out = TurnEdits { agent: w.agent.to_string(), cwd: w.cwd, ..Default::default() };
    let Some(path) = w.path.filter(|p| !p.is_empty()) else {
        out.missing = Some("이 세션의 대화 기록 파일 위치가 없습니다".into());
        return out;
    };
    match read_file(&path, w.agent, &w.uuid, w.next.as_deref()) {
        Err(_) => out.missing = Some("대화 기록 파일을 읽지 못했습니다(옮겨졌거나 지워졌을 수 있습니다)".into()),
        Ok(None) => out.missing = Some("대화 기록 파일에서 이 요청을 찾지 못했습니다".into()),
        Ok(Some((ops, clipped))) => {
            out.ops = ops;
            out.clipped = clipped;
        }
    }
    out
}

#[tauri::command]
pub async fn turn_edits(app: tauri::AppHandle, turn_id: i64) -> R<TurnEdits> {
    use tauri::Manager;
    let w = {
        let state = app.state::<crate::AppState>();
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        where_of(&conn, turn_id)?
    };
    tauri::async_runtime::spawn_blocking(move || edits_of(w)).await.map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "turn_edits_tests.rs"]
mod tests;
