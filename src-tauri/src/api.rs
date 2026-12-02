//! 화면(React)이 부르는 명령. 읽기는 UI 전용 연결 하나로, 쓰기는 읽음·별표 같은 사용자 상태뿐이다.

use std::sync::atomic::Ordering;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::{db, install, paths, relay, time, AppState};

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

pub(crate) const FINISHED_SQL: &str = "('done','interrupted','stopped')";

// ── 세션 목록 ────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct SessionItem {
    id: String,
    name: String,
    named: bool,
    project_dir: Option<String>,
    project_name: Option<String>,
    git_branch: Option<String>,
    live_status: Option<String>,
    pinned: bool,
    cost_usd: Option<f64>,
    model: Option<String>,
    turns: i64,
    unread: i64,
    attention: i64,
    active: i64,
    last_turn_id: i64,
    last_status: String,
    last_needs_input: bool,
    last_origin: Option<String>,
    last_preview: String,
    /// 마지막 결과가 답을 기다리면 그 묻는 줄(`text::ask_line`) — 데스크톱 목록 줄이 미리보기 대신 보인다. 폰 목록(`rpc::session_row`)엔 싣지 않는다
    last_ask: Option<String>,
    last_from_ai: bool,
    last_at: Option<String>,
    /// 보관한 세션(`filter = "archived"` 로만 나온다)
    archived: bool,
    /// claude | codex
    agent: &'static str,
    /// /clear 로 끝난 대화면 그 처리(삭제 예약·보관·미정) — 화면이 흐리게 그린다
    ended: Option<crate::lifecycle::Ended>,
    /// 대표 태그 id(요청 태그에서 파생 — 큰 태그·요청 수 순, 최대 3)
    tags: Vec<i64>,
    /// 반드시 답해야 할 사항 수(`must::open_items`, PC 목록만 · 폰 목록 `rpc::session_row` 엔 싣지 않는다). 읽음과 무관
    must: i64,
    /// 그중 가장 오래된 항목의 한 줄(목록 줄이 미리보기 대신 보인다)
    must_ask: Option<String>,
}

/// 세션 표의 agent 값 → 화면·폰에 싣는 이름
pub(crate) fn agent_of(v: Option<String>) -> &'static str {
    if v.as_deref() == Some(crate::codex::AGENT) { "codex" } else { "claude" }
}

pub(crate) fn project_name(dir: &Option<String>) -> Option<String> {
    dir.as_ref().and_then(|d| {
        let d = d.trim_end_matches(['/', '\\']);
        d.rsplit(['/', '\\']).next().map(str::to_string)
    })
}

pub(crate) fn display_name(live: Option<String>, title: Option<String>, agent: Option<String>, first_prompt: Option<String>, dir: &Option<String>) -> (String, bool) {
    if let Some(n) = live.or(title).or(agent).filter(|s| !s.trim().is_empty()) {
        return (n, true);
    }
    if let Some(p) = first_prompt.filter(|s| !s.trim().is_empty()) {
        let line = crate::text::first_line(&p).to_string();
        return (crate::text::clip(&line, 28), false);
    }
    (project_name(dir).unwrap_or_else(|| "이름 없는 세션".into()), false)
}

/// 목록 줄의 미리보기 — 끝난 결과면 결과 요약(모델 요약 → Claude Code 요약 → 응답 앞 4,000자의 규칙 요약 — `digest::preview_line`,
/// 목록 행마다 응답 전체(12만 자)를 나누지 않는다), 아니면 보낸 말
fn preview(status: &str, prompt: Option<String>, response: Option<String>, summary: Option<String>, digest: Option<String>) -> (String, bool) {
    let from_ai = matches!(status, "done" | "interrupted" | "stopped" | "background") && (response.is_some() || summary.is_some());
    let body = if from_ai {
        crate::digest::preview_line(response.as_deref(), summary.as_deref(), digest.as_deref())
            .or(summary)
            .or_else(|| response.map(|r| crate::text::clip(&r, 2_000)))
    } else {
        prompt
    };
    let mut body = body.unwrap_or_default();
    // 폰에서 온 답: 머리말·원래 요청 줄을 떼고 "폰 답:" 으로
    if let Some(rest) = crate::conoti::strip_reply_header(&body) {
        let reply = rest.split_once("\n\n").map(|(_, r)| r).unwrap_or(rest);
        body = format!("폰 답: {}", crate::text::split_quote(reply).1.trim());
    } else if let (Some(_), rest) = crate::text::split_quote(&body) {
        body = rest.to_string();
    }
    let flat: String = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace("**", "")
        .replace('`', "");
    (crate::text::clip(&flat, 120), from_ai)
}

/// 마지막 도구가 질문 도구면 그 물음 첫 줄(`[이름, 글]` JSON)
fn waiting_question(step: Option<&str>) -> Option<String> {
    let (name, text): (Option<String>, Option<String>) = serde_json::from_str(step?).ok()?;
    if name.as_deref() != Some("AskUserQuestion") {
        return None;
    }
    let line = crate::text::first_line(text.as_deref()?.trim()).trim().to_string();
    (!line.is_empty()).then(|| crate::text::clip(&line, 140))
}

/// 비동기 명령 — 화면(주 스레드)을 막지 않고 작업 스레드에서 돈다
#[tauri::command]
pub async fn list_sessions(state: State<'_, AppState>, filter: String, query: String) -> R<Vec<SessionItem>> {
    let conn = state.conn.lock().map_err(e)?;
    list_sessions_for(&conn, &filter, &query, false)
}

/// 폰(코노티)이 보는 목록 — 이력으로 보관한 세션도 보통 세션처럼 들어 있다(폰은 이력 탭이 없다)
pub fn list_sessions_on(conn: &Connection, filter: &str, query: &str) -> R<Vec<SessionItem>> {
    list_sessions_for(conn, filter, query, true)
}

/// `filter`: all | unread | attention | active | archived(보관함) | history(/clear 뒤 이력으로 보관한 것).
/// `with_kept` 가 false 면 이력 보관 세션은 history 에서만 나온다.
pub fn list_sessions_for(conn: &Connection, filter: &str, query: &str, with_kept: bool) -> R<Vec<SessionItem>> {
    let q = query.trim().to_string();
    let like = format!("%{}%", q.replace('%', "\\%").replace('_', "\\_"));
    let sql = format!(
        "SELECT s.id, s.live_name, s.title, s.agent_name, s.project_dir, s.git_branch, s.live_status, s.pinned,
                s.cost_usd, s.model,
                (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0),
                (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 AND t.read_at IS NULL
                     AND t.status IN {f}),
                (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0
                     AND (t.status = 'waiting' OR (t.needs_input = 1 AND t.read_at IS NULL AND t.status = 'done'))),
                (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0
                     AND t.status IN ('running','background','waiting')),
                lt.id, lt.status, lt.needs_input, lt.origin, lt.prompt_text,
                -- 응답은 미리보기에 앞 4,000자만 쓴다 — 모델 요약의 지문 확인·묻는 줄(끝 부분)이 필요할 때만 전부
                CASE WHEN lt.digest IS NOT NULL OR (lt.needs_input = 1 AND lt.status = 'done') THEN lt.response_text
                     ELSE substr(lt.response_text, 1, 4100) END,
                lt.summary,
                COALESCE(lt.ended_at, lt.last_activity_at, lt.prompt_at),
                (SELECT prompt_text FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 ORDER BY seq LIMIT 1),
                s.hidden, s.agent, s.cleared_at, s.clear_state, s.purge_at, s.clear_asked, lt.digest,
                (SELECT json_array(st.name, substr(st.text, 1, 600)) FROM turn_step st
                  WHERE st.turn_id = lt.id AND st.kind = 'tool' ORDER BY st.seq DESC LIMIT 1)
           FROM session s
           JOIN turn lt ON lt.id = (SELECT id FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 ORDER BY seq DESC LIMIT 1)
          WHERE ((?3 = 'history' AND s.clear_state = 'keep')
                 OR (?3 = 'archived' AND s.hidden = 1)
                 OR (?3 NOT IN ('history','archived') AND s.hidden = 0 AND (?4 = 1 OR COALESCE(s.clear_state, '') <> 'keep')))
            AND (?1 = '' OR s.live_name LIKE ?2 ESCAPE '\\' OR s.title LIKE ?2 ESCAPE '\\'
                 OR s.agent_name LIKE ?2 ESCAPE '\\' OR s.project_dir LIKE ?2 ESCAPE '\\'
                 OR EXISTS (SELECT 1 FROM turn t WHERE t.session_id = s.id AND t.hidden = 0
                            AND (t.prompt_text LIKE ?2 ESCAPE '\\' OR t.response_text LIKE ?2 ESCAPE '\\')))
          ORDER BY s.pinned DESC, COALESCE(lt.ended_at, lt.last_activity_at, lt.prompt_at) DESC
          LIMIT 400",
        f = FINISHED_SQL
    );
    let mut st = conn.prepare(&sql).map_err(e)?;
    let rows = st
        .query_map(params![q, like, filter, with_kept as i64], |r| {
            let dir: Option<String> = r.get(4)?;
            let (name, named) = display_name(r.get(1)?, r.get(2)?, r.get(3)?, r.get(22)?, &dir);
            let status: String = r.get(15)?;
            let needs_input = r.get::<_, i64>(16)? != 0;
            let response: Option<String> = r.get(19)?;
            let last_ask = if needs_input && status == "done" {
                response.as_deref().and_then(crate::text::ask_line)
            } else if status == "waiting" {
                // 질문 도구로 묻는 중이면 그 물음(첫 줄) — 목록 줄이 미리보기 대신 보인다
                waiting_question(r.get::<_, Option<String>>(30)?.as_deref())
            } else {
                None
            };
            let (pv, from_ai) = preview(&status, r.get(18)?, response, r.get(20)?, r.get(29)?);
            Ok(SessionItem {
                id: r.get(0)?,
                name,
                named,
                project_name: project_name(&dir),
                project_dir: dir,
                git_branch: r.get(5)?,
                live_status: r.get(6)?,
                pinned: r.get::<_, i64>(7)? != 0,
                cost_usd: r.get(8)?,
                model: r.get(9)?,
                turns: r.get(10)?,
                unread: r.get(11)?,
                attention: r.get(12)?,
                active: r.get(13)?,
                last_turn_id: r.get(14)?,
                last_status: status,
                last_needs_input: needs_input,
                last_origin: r.get(17)?,
                last_preview: pv,
                last_ask,
                last_from_ai: from_ai,
                last_at: r.get(21)?,
                archived: r.get::<_, i64>(23)? != 0,
                agent: agent_of(r.get(24)?),
                ended: crate::lifecycle::ended_of(r.get(25)?, r.get(26)?, r.get(27)?, r.get(28)?),
                tags: Vec::new(),
                must: 0,
                must_ask: None,
            })
        })
        .map_err(e)?;
    let mut out: Vec<SessionItem> = rows.flatten().collect();
    let top = crate::tags::session_top_tags(conn, 3);
    for s in &mut out {
        if let Some(t) = top.get(&s.id) {
            s.tags = t.clone();
        }
    }
    // PC 목록: 반드시 답해야 할 사항이 있는 세션을 맨 위에(고정보다 위 · 그 안은 원래 순서) — 새 활동 순서에 밀려 내려가지 않게.
    // 폰 목록(`with_kept`)은 순서·필드를 바꾸지 않는다(운영 코노티 호환)
    if !with_kept {
        let must = crate::must::by_session(&crate::must::open_items(conn, chrono::Utc::now().timestamp_millis()));
        for s in &mut out {
            if let Some((n, ask)) = must.get(&s.id) {
                s.must = *n;
                s.must_ask = Some(ask.clone());
            }
        }
        out.sort_by_key(|s| s.must == 0);
    }
    match filter {
        "unread" => out.retain(|s| s.unread > 0),
        // PC 의 "확인 필요"엔 반드시 답해야 할 세션도(읽어서 확인 필요 수가 0 이 되어도 남는다)
        "attention" => out.retain(|s| s.attention > 0 || s.must > 0),
        "active" => out.retain(|s| s.active > 0),
        _ => {}
    }
    Ok(out)
}

// ── 채팅(요청 목록) ──────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct TurnBubble {
    id: i64,
    seq: i64,
    origin: Option<String>,
    prompt_source: Option<String>,
    peer_name: Option<String>,
    prompt_at: String,
    prompt_text: Option<String>,
    slash_command: Option<String>,
    understanding: Option<String>,
    summary: Option<String>,
    response_text: Option<String>,
    status: String,
    needs_input: bool,
    ended_at: Option<String>,
    last_activity_at: Option<String>,
    duration_ms: Option<i64>,
    active_ms: Option<i64>,
    ttfr_ms: Option<i64>,
    model: Option<String>,
    effort: Option<String>,
    api_calls: i64,
    input_tokens: i64,
    output_tokens: i64,
    thinking_tokens: i64,
    cache_create_5m: i64,
    cache_create_1h: i64,
    cache_read: i64,
    web_search: i64,
    web_fetch: i64,
    context_tokens: i64,
    tool_calls: i64,
    files_changed: i64,
    subagent_count: i64,
    task_notifications: i64,
    error_count: i64,
    pending_bg: i64,
    cwd: Option<String>,
    git_branch: Option<String>,
    plan_json: Option<String>,
    read_at: Option<String>,
    starred: bool,
    /// 진행 중 표시용: 마지막 작업 과정 (kind, name, text)
    last_step: Option<(String, Option<String>, Option<String>)>,
    /// 요청에 붙은 이미지 id — 본문 끝의 경로 목록을 떼어 낸 것(`attach::split_block`)
    atts: Vec<String>,
    /// 요청에 참고로 붙여 보낸 음성 대화 노트 번호 — 본문 끝의 참고 블록을 떼어 낸 것(`voice::split_ref`, 0.13.0). 폰 말풍선에는 싣지 않는다
    voice: Vec<i64>,
    /// 요청 태그(뗀 것 제외) — 수동·자동·모델 제안 순
    tags: Vec<crate::tags::TurnTag>,
    /// 가벼운 모델이 만든 응답 요약(설정에서 켰을 때만 · 지금 응답과 같은 글에 대한 것만 — `digest::stored`). 폰 목록 행에는 싣지 않는다
    digest: Option<crate::digest::ModelDigest>,
    /// 아직 도는 백그라운드 하위 수(입력칸 위 알약). 데스크톱 말풍선만(폰 대화는 따로 만든다)
    subs_live: i64,
    /// 하위 완료 뒤 부모가 자동으로 이어 쓴 횟수
    followups: i64,
}

// 마지막 단계 글 — 질문 도구는 물음·선택지 전부(`text::ASK_TEXT_MAX` + 안내 한 줄 — 예전 2,400자에서 선택지가 잘렸다)
const BUBBLE_COLS: &str = "id, seq, origin, prompt_source, peer_name, prompt_at, prompt_text, slash_command, understanding,
    summary, response_text, status, needs_input, ended_at, last_activity_at, duration_ms, active_ms, ttfr_ms, model,
    effort, api_calls, input_tokens, output_tokens, thinking_tokens, cache_create_5m, cache_create_1h, cache_read,
    web_search, web_fetch, context_tokens, tool_calls, files_changed, subagent_count, task_notifications, error_count,
    pending_bg, cwd, git_branch, plan_json, read_at, starred,
    (SELECT json_array(s.kind, s.name, substr(s.text, 1, CASE WHEN s.name = 'AskUserQuestion' THEN 20100 ELSE 300 END))
       FROM turn_step s WHERE s.turn_id = turn.id ORDER BY s.seq DESC LIMIT 1),
    digest,
    (SELECT COUNT(*) FROM turn_subagent ts WHERE ts.turn_id = turn.id AND ts.background = 1 AND ts.status = 'running'),
    followups";

fn bubble(r: &Row) -> rusqlite::Result<TurnBubble> {
    let digest_json: Option<String> = r.get(42)?;
    let raw: Option<String> = r.get(6)?;
    let (prompt_text, atts) = match raw {
        Some(t) => {
            let (body, ids) = crate::attach::split_block(&t);
            (Some(body), ids)
        }
        None => (None, vec![]),
    };
    Ok(TurnBubble {
        id: r.get(0)?,
        seq: r.get(1)?,
        origin: r.get(2)?,
        prompt_source: r.get(3)?,
        peer_name: r.get(4)?,
        prompt_at: r.get(5)?,
        prompt_text,
        slash_command: r.get(7)?,
        understanding: r.get(8)?,
        summary: r.get(9)?,
        response_text: r.get(10)?,
        status: r.get(11)?,
        needs_input: r.get::<_, i64>(12)? != 0,
        ended_at: r.get(13)?,
        last_activity_at: r.get(14)?,
        duration_ms: r.get(15)?,
        active_ms: r.get(16)?,
        ttfr_ms: r.get(17)?,
        model: r.get(18)?,
        effort: r.get(19)?,
        api_calls: r.get(20)?,
        input_tokens: r.get(21)?,
        output_tokens: r.get(22)?,
        thinking_tokens: r.get(23)?,
        cache_create_5m: r.get(24)?,
        cache_create_1h: r.get(25)?,
        cache_read: r.get(26)?,
        web_search: r.get(27)?,
        web_fetch: r.get(28)?,
        context_tokens: r.get(29)?,
        tool_calls: r.get(30)?,
        files_changed: r.get(31)?,
        subagent_count: r.get(32)?,
        task_notifications: r.get(33)?,
        error_count: r.get(34)?,
        pending_bg: r.get(35)?,
        cwd: r.get(36)?,
        git_branch: r.get(37)?,
        plan_json: r.get(38)?,
        read_at: r.get(39)?,
        starred: r.get::<_, i64>(40)? != 0,
        last_step: r
            .get::<_, Option<String>>(41)?
            .and_then(|j| serde_json::from_str::<(String, Option<String>, Option<String>)>(&j).ok()),
        atts,
        voice: Vec::new(),
        tags: Vec::new(),
        digest: None,
        subs_live: r.get(43)?,
        followups: r.get(44)?,
    })
    .map(|mut b| {
        b.digest = crate::digest::stored(digest_json.as_deref(), b.response_text.as_deref());
        b
    })
}

#[derive(Serialize)]
pub struct SessionHeader {
    id: String,
    name: String,
    named: bool,
    project_dir: Option<String>,
    project_name: Option<String>,
    git_branch: Option<String>,
    live_status: Option<String>,
    cc_version: Option<String>,
    model: Option<String>,
    cost_usd: Option<f64>,
    lines_added: Option<i64>,
    lines_removed: Option<i64>,
    first_at: Option<String>,
    last_at: Option<String>,
    transcript_path: Option<String>,
    pinned: bool,
    /// 보관한 세션(목록·폰에 없다)
    archived: bool,
    turns: i64,
    unread: i64,
    active_ms: i64,
    output_tokens: i64,
    input_total: i64,
    api_calls: i64,
    resume_command: String,
    /// Windows 에서만: 셸별 이어가기 명령(PowerShell · 명령 프롬프트 · Git Bash). 다른 OS 는 비어 있다
    resume_shells: Vec<ShellCommand>,
    /// 폰 답: 0 받음(기본) · 1 막음
    conoti_mode: i64,
    /// Conoti AI 채널과 함께 실행 중
    channel_live: bool,
    /// 입력창에서 보내면 어떻게 들어가나: live(바로) · queue(일하는 중) · approve(권한 승인 대기) · connecting(다시 잇는 중)
    /// · resume(꺼진 세션 이어서 실행) · terminal(대기 훅 미설치 — 못 넣음)
    send_mode: &'static str,
    /// 실행 중인 백그라운드 세션이면 터미널에서 여는 명령
    attach_command: Option<String>,
    /// claude | codex
    agent: &'static str,
    /// /clear 로 끝난 대화면 그 처리
    ended: Option<crate::lifecycle::Ended>,
}

fn send_mode_of(sid: &str) -> (&'static str, Option<String>) {
    use crate::deliver::{route, short_of, Route};
    if crate::codex::is_codex(sid) {
        let mode = match route(sid) {
            Route::Live => "live",
            Route::Busy(_) => "queue",
            _ => "resume",
        };
        return (mode, None);
    }
    let bg = crate::deliver::live_entry(sid).map(|l| l.background).unwrap_or(false);
    let attach = bg.then(|| format!("claude attach {}", short_of(sid)));
    let mode = match route(sid) {
        Route::Channel | Route::Live => "live",
        Route::Busy(Some(_)) => "approve",
        Route::Busy(None) => "queue",
        Route::Unarmed => "connecting",
        Route::Idle | Route::Ended => "resume",
        Route::Terminal => "terminal",
    };
    (mode, attach)
}

fn session_header(conn: &Connection, sid: &str) -> R<SessionHeader> {
    let mut h = session_header_row(conn, sid)?;
    let valid = crate::channel::valid_session_id(&h.id);
    let (mode, attach) = if valid { send_mode_of(&h.id) } else { ("terminal", None) };
    h.send_mode = mode;
    h.attach_command = attach;
    Ok(h)
}

fn session_header_row(conn: &Connection, sid: &str) -> R<SessionHeader> {
    conn.query_row(
        &format!(
            "SELECT s.id, s.live_name, s.title, s.agent_name, s.project_dir, s.git_branch, s.live_status, s.cc_version,
                    s.model, s.cost_usd, s.lines_added, s.lines_removed, s.first_at, s.last_at, s.transcript_path, s.pinned,
                    (SELECT prompt_text FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 ORDER BY seq LIMIT 1),
                    (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0),
                    (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 AND t.read_at IS NULL AND t.status IN {f}),
                    (SELECT CAST(TOTAL(active_ms) AS INTEGER) FROM turn t WHERE t.session_id = s.id),
                    (SELECT CAST(TOTAL(output_tokens) AS INTEGER) FROM turn t WHERE t.session_id = s.id),
                    (SELECT CAST(TOTAL(input_tokens + cache_create_5m + cache_create_1h + cache_read) AS INTEGER) FROM turn t WHERE t.session_id = s.id),
                    (SELECT CAST(TOTAL(api_calls) AS INTEGER) FROM turn t WHERE t.session_id = s.id),
                    (SELECT CASE WHEN mode = 1 THEN 1 ELSE 0 END FROM conoti_session c WHERE c.session_id = s.id),
                    s.hidden, s.agent, s.cleared_at, s.clear_state, s.purge_at, s.clear_asked
               FROM session s WHERE s.id = ?1",
            f = FINISHED_SQL
        ),
        params![sid],
        |r| {
            let dir: Option<String> = r.get(4)?;
            let (name, named) = display_name(r.get(1)?, r.get(2)?, r.get(3)?, r.get(16)?, &dir);
            let id: String = r.get(0)?;
            let agent = agent_of(r.get(25)?);
            let base = if agent == "codex" { "codex resume" } else { "claude --resume" };
            let resume = if agent == "codex" { resume_command_with(dir.as_deref(), &id, base) } else { resume_command(dir.as_deref(), &id) };
            let resume_shells = if cfg!(windows) { resume_commands_windows(dir.as_deref(), &id, base) } else { vec![] };
            Ok(SessionHeader {
                name,
                named,
                project_name: project_name(&dir),
                project_dir: dir,
                git_branch: r.get(5)?,
                live_status: r.get(6)?,
                cc_version: r.get(7)?,
                model: r.get(8)?,
                cost_usd: r.get(9)?,
                lines_added: r.get(10)?,
                lines_removed: r.get(11)?,
                first_at: r.get(12)?,
                last_at: r.get(13)?,
                transcript_path: r.get(14)?,
                pinned: r.get::<_, i64>(15)? != 0,
                turns: r.get(17)?,
                unread: r.get(18)?,
                active_ms: r.get(19)?,
                output_tokens: r.get(20)?,
                input_total: r.get(21)?,
                api_calls: r.get(22)?,
                resume_command: resume,
                resume_shells,
                conoti_mode: r.get::<_, Option<i64>>(23)?.unwrap_or(0),
                archived: r.get::<_, i64>(24)? != 0,
                channel_live: crate::channel::channel_alive(&id),
                send_mode: "",
                attach_command: None,
                agent,
                ended: crate::lifecycle::ended_of(r.get(26)?, r.get(27)?, r.get(28)?, r.get(29)?),
                id,
            })
        },
    )
    .map_err(e)
}

/// 셸에 붙여 넣을 이어가기 명령. 경로·ID 는 대화 기록에서 온 **신뢰할 수 없는 값**이므로
/// 경로는 작은따옴표로 감싸 안의 문자를 전부 글자로 만들고, 세션 ID 는 형식이 맞을 때만 넣는다.
pub fn resume_command(dir: Option<&str>, id: &str) -> String {
    resume_command_with(dir, id, "claude --resume")
}

/// `base` 는 이 앱이 정한 고정 문자열(`claude --resume` · `codex resume`)만 넘긴다
pub fn resume_command_with(dir: Option<&str>, id: &str, base: &str) -> String {
    let resume = resume_part(id, base);
    let Some(d) = usable_dir(dir) else { return resume };
    if cfg!(windows) {
        in_powershell(d, &resume)
    } else {
        in_sh(d, &resume)
    }
}

fn resume_part(id: &str, base: &str) -> String {
    let id_ok = (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if id_ok { format!("{base} {id}") } else { base.to_string() }
}

fn usable_dir(dir: Option<&str>) -> Option<&str> {
    dir.filter(|d| !d.is_empty() && !d.chars().any(char::is_control))
}

/// PowerShell 이 작은따옴표로 치는 글자 — ASCII `'` 말고도 ‘ ’ ‚ ‛(U+2018~201B). 어느 것이든 작은따옴표 문자열을 닫는다
fn ps_single_quote(c: char) -> bool {
    matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}')
}

/// PowerShell: 작은따옴표 안에서는 작은따옴표(위 다섯 글자)만 특별하다 — 두 번 쓰면 그 글자 하나가 된다
fn in_powershell(d: &str, resume: &str) -> String {
    let mut q = String::with_capacity(d.len() + 8);
    for c in d.chars() {
        if ps_single_quote(c) {
            q.push(c);
        }
        q.push(c);
    }
    format!("Set-Location -LiteralPath '{q}'; {resume}")
}

/// sh/bash/zsh: 작은따옴표 안에서는 아무것도 해석되지 않는다. ' 는 '\'' 로 끊어 넣는다
fn in_sh(d: &str, resume: &str) -> String {
    format!("cd '{}' && {resume}", d.replace('\'', "'\\''"))
}

#[derive(Serialize)]
pub struct ShellCommand {
    /// powershell | cmd | bash
    shell: &'static str,
    command: String,
}

/// Windows: 셸마다 문법이 달라 셸별 이어가기 명령 — PowerShell(기본) · 명령 프롬프트 · Git Bash.
/// 명령 프롬프트는 큰따옴표 안에서도 `%이름%` 을 풀어 버리므로 `%`·`"` 가 든 경로면 빼고, 안전하게 못 만드는 셸은 목록에 없다
pub fn resume_commands_windows(dir: Option<&str>, id: &str, base: &str) -> Vec<ShellCommand> {
    let resume = resume_part(id, base);
    let Some(d) = usable_dir(dir) else {
        return ["powershell", "cmd", "bash"].into_iter().map(|shell| ShellCommand { shell, command: resume.clone() }).collect();
    };
    let mut out = vec![ShellCommand { shell: "powershell", command: in_powershell(d, &resume) }];
    if !d.contains(['%', '"']) {
        out.push(ShellCommand { shell: "cmd", command: format!("cd /d \"{d}\" && {resume}") });
    }
    // Git Bash 는 `C:/…` 를 받는다 — 역슬래시는 bash 에서도 작은따옴표 안이라 글자지만, 슬래시가 어디서나 통한다
    out.push(ShellCommand { shell: "bash", command: in_sh(&d.replace('\\', "/"), &resume) });
    out
}

#[derive(Serialize)]
pub struct ChatPage {
    session: SessionHeader,
    turns: Vec<TurnBubble>,
    has_more: bool,
}

#[tauri::command]
pub fn get_chat(state: State<AppState>, session_id: String, before_seq: Option<i64>, limit: Option<i64>) -> R<ChatPage> {
    let conn = state.conn.lock().map_err(e)?;
    get_chat_on(&conn, &session_id, before_seq, limit)
}

pub fn get_chat_on(conn: &Connection, session_id: &str, before_seq: Option<i64>, limit: Option<i64>) -> R<ChatPage> {
    get_chat_filtered(conn, session_id, before_seq, limit, None)
}

/// 태그로 거른 대화(고른 태그가 붙은 요청만). `filter` 가 없거나 비었으면 전체.
#[tauri::command]
pub fn get_chat_tagged(state: State<AppState>, session_id: String, filter: crate::tags::TagFilter, before_seq: Option<i64>, limit: Option<i64>) -> R<ChatPage> {
    let conn = state.conn.lock().map_err(e)?;
    get_chat_filtered(&conn, &session_id, before_seq, limit, Some(&filter))
}

pub fn get_chat_filtered(conn: &Connection, session_id: &str, before_seq: Option<i64>, limit: Option<i64>, filter: Option<&crate::tags::TagFilter>) -> R<ChatPage> {
    let limit = limit.unwrap_or(80).clamp(1, 500);
    let before = before_seq.unwrap_or(i64::MAX);
    let extra = filter.and_then(|f| f.sql("turn")).map(|w| format!(" AND {w}")).unwrap_or_default();
    let mut st = conn
        .prepare(&format!(
            "SELECT {BUBBLE_COLS} FROM turn WHERE session_id = ?1 AND hidden = 0 AND seq < ?2{extra} ORDER BY seq DESC LIMIT ?3"
        ))
        .map_err(e)?;
    let mut turns: Vec<TurnBubble> = st
        .query_map(params![session_id, before, limit + 1], bubble)
        .map_err(e)?
        .flatten()
        .collect();
    let has_more = turns.len() as i64 > limit;
    turns.truncate(limit as usize);
    turns.reverse();
    fill_tags(conn, &mut turns);
    fill_voice(conn, &mut turns);
    Ok(ChatPage { session: session_header(conn, session_id)?, turns, has_more })
}

/// 요청 글 끝에 앱이 붙인 음성 대화 참고 블록을 뗀다(첨부 목록을 뗀 뒤 — 블록은 첨부 목록 앞에 붙는다). 화면·폰 말풍선·문서가 모두 이 값을 쓴다
fn fill_voice(conn: &Connection, turns: &mut [TurnBubble]) {
    for t in turns {
        if let Some(p) = t.prompt_text.as_deref() {
            let (body, ids) = crate::voice::split_ref(conn, p);
            if !ids.is_empty() {
                t.prompt_text = Some(body);
                t.voice = ids;
            }
        }
    }
}

fn fill_tags(conn: &Connection, turns: &mut [TurnBubble]) {
    let ids: Vec<i64> = turns.iter().map(|t| t.id).collect();
    let mut map = crate::tags::tags_of_turns(conn, &ids);
    for t in turns {
        t.tags = map.remove(&t.id).unwrap_or_default();
    }
}

// ── 요청 하나 상세 ──────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct StepRow {
    seq: i64,
    at: Option<String>,
    kind: String,
    name: Option<String>,
    text: Option<String>,
}

#[derive(Serialize)]
pub struct SubRow {
    agent_type: Option<String>,
    description: Option<String>,
    background: bool,
    started_at: Option<String>,
    ended_at: Option<String>,
    duration_ms: Option<i64>,
    /// 하위 줄 상태(running | completed | failed | stopped | unknown) — 옛 행은 NULL(화면이 끝 시각으로 가늠)
    status: Option<String>,
    /// 알림이 알려 준 하위 토큰(표시용 — 요청 토큰에 더하지 않는다)
    tokens: Option<i64>,
    /// 알림 요약 한 줄(가림)
    result: Option<String>,
    /// Claude agentId — 승인 카드(PromptView.agent_id)와 잇는다
    agent_key: Option<String>,
}

#[derive(Serialize)]
pub struct HookRow {
    event: String,
    at: String,
    detail: Value,
}

#[derive(Serialize)]
pub struct TurnDetail {
    turn: TurnBubble,
    session: SessionHeader,
    steps: Vec<StepRow>,
    tools: Vec<(String, i64)>,
    files: Vec<(String, i64)>,
    subagents: Vec<SubRow>,
    hooks: Vec<HookRow>,
    prev_id: Option<i64>,
    next_id: Option<i64>,
    /// 이어진 요청(같은 세션의 다음 요청) 본문 — 문서의 "이어진 요청" 절
    next_prompt: Option<String>,
    next_at: Option<String>,
}

#[tauri::command]
pub fn get_turn(state: State<AppState>, turn_id: i64) -> R<TurnDetail> {
    let conn = state.conn.lock().map_err(e)?;
    get_turn_on(&conn, turn_id)
}

pub fn get_turn_on(conn: &Connection, turn_id: i64) -> R<TurnDetail> {
    let sid: String = conn
        .query_row("SELECT session_id FROM turn WHERE id = ?1", params![turn_id], |r| r.get(0))
        .map_err(e)?;
    let mut turn = conn
        .query_row(&format!("SELECT {BUBBLE_COLS} FROM turn WHERE id = ?1"), params![turn_id], bubble)
        .map_err(e)?;
    fill_tags(conn, std::slice::from_mut(&mut turn));
    fill_voice(conn, std::slice::from_mut(&mut turn));

    let mut st = conn
        .prepare("SELECT seq, at, kind, name, text FROM turn_step WHERE turn_id = ?1 ORDER BY seq")
        .map_err(e)?;
    let steps = st
        .query_map(params![turn_id], |r| {
            Ok(StepRow { seq: r.get(0)?, at: r.get(1)?, kind: r.get(2)?, name: r.get(3)?, text: r.get(4)? })
        })
        .map_err(e)?
        .flatten()
        .collect();
    let mut st = conn
        .prepare("SELECT tool_name, calls FROM turn_tool WHERE turn_id = ?1 ORDER BY calls DESC, tool_name")
        .map_err(e)?;
    let tools = st.query_map(params![turn_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.flatten().collect();
    let mut st = conn
        .prepare("SELECT path, edits FROM turn_file WHERE turn_id = ?1 ORDER BY path")
        .map_err(e)?;
    let files = st.query_map(params![turn_id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.flatten().collect();
    let mut st = conn
        .prepare(
            "SELECT agent_type, description, background, started_at, ended_at, duration_ms, status, tokens, result, agent_key
               FROM turn_subagent WHERE turn_id = ?1 ORDER BY seq",
        )
        .map_err(e)?;
    let subagents = st
        .query_map(params![turn_id], |r| {
            Ok(SubRow {
                agent_type: r.get(0)?,
                description: r.get(1)?,
                background: r.get::<_, i64>(2)? != 0,
                started_at: r.get(3)?,
                ended_at: r.get(4)?,
                duration_ms: r.get(5)?,
                status: r.get(6)?,
                tokens: r.get(7)?,
                result: r.get(8)?,
                agent_key: r.get(9)?,
            })
        })
        .map_err(e)?
        .flatten()
        .collect();

    // 이 요청이 도는 동안 들어온 훅 이벤트
    let until = turn
        .ended_at
        .clone()
        .or(turn.last_activity_at.clone())
        .map(|t| time::parse(&t).map(|d| (d + chrono::Duration::seconds(90)).to_rfc3339()).unwrap_or(t))
        .unwrap_or_else(|| "9999".into());
    let from = time::parse(&turn.prompt_at)
        .map(|d| (d - chrono::Duration::seconds(5)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_else(|| turn.prompt_at.clone());
    let mut st = conn
        .prepare("SELECT event, at, detail FROM hook_event WHERE session_id = ?1 AND at >= ?2 AND at <= ?3 ORDER BY at LIMIT 200")
        .map_err(e)?;
    let hooks = st
        .query_map(params![sid, from, until], |r| {
            let d: Option<String> = r.get(2)?;
            Ok(HookRow {
                event: r.get(0)?,
                at: r.get(1)?,
                detail: d.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null),
            })
        })
        .map_err(e)?
        .flatten()
        .collect();

    let prev_id = conn
        .query_row(
            "SELECT id FROM turn WHERE session_id = ?1 AND hidden = 0 AND seq < ?2 ORDER BY seq DESC LIMIT 1",
            params![sid, turn.seq],
            |r| r.get(0),
        )
        .optional()
        .map_err(e)?;
    let next: Option<(i64, Option<String>, String)> = conn
        .query_row(
            "SELECT id, prompt_text, prompt_at FROM turn WHERE session_id = ?1 AND hidden = 0 AND seq > ?2 ORDER BY seq LIMIT 1",
            params![sid, turn.seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(e)?;
    let next_id = next.as_ref().map(|n| n.0);
    // 음성 대화 참고 블록만 뗀다(첨부 목록은 예전처럼 둔다 — 문서 시험값)
    let next_prompt = next.as_ref().and_then(|n| n.1.as_deref()).map(|t| crate::voice::strip_ref_keep_atts(conn, t));
    let next_at = next.as_ref().map(|n| n.2.clone());

    Ok(TurnDetail {
        session: session_header(conn, &sid)?,
        turn,
        steps,
        tools,
        files,
        subagents,
        hooks,
        prev_id,
        next_id,
        next_prompt,
        next_at,
    })
}

#[cfg(test)]
mod tests {
    use super::resume_command;

    #[test]
    #[cfg(unix)]
    fn resume_is_quoted() {
        let id = "00000000-1111-4222-8333-444455556666";
        assert_eq!(resume_command(Some("/tmp/a b"), id), format!("cd '/tmp/a b' && claude --resume {id}"));
        let evil = resume_command(Some("/tmp/proj\"; touch X; echo \"$(id)`id`'x"), id);
        assert_eq!(evil, format!("cd '/tmp/proj\"; touch X; echo \"$(id)`id`'\\''x' && claude --resume {id}"));
        // 실제 셸에 넣어 봐도 인자 하나로 남는지
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("printf '%s' {}", &evil[3..evil.find(" && ").unwrap()]))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "/tmp/proj\"; touch X; echo \"$(id)`id`'x");
        assert_eq!(resume_command(Some("/x"), "abc; rm -rf ~"), "cd '/x' && claude --resume");
        assert_eq!(resume_command(Some("/x\n/y"), id), format!("claude --resume {id}"));
    }

    #[test]
    fn windows_resume_commands_per_shell() {
        use super::resume_commands_windows;
        let id = "00000000-1111-4222-8333-444455556666";
        let get = |v: &[super::ShellCommand], s: &str| v.iter().find(|c| c.shell == s).map(|c| c.command.clone());
        let v = resume_commands_windows(Some(r"C:\work\it's mine"), id, "claude --resume");
        assert_eq!(get(&v, "powershell").unwrap(), format!(r"Set-Location -LiteralPath 'C:\work\it''s mine'; claude --resume {id}"));
        assert_eq!(get(&v, "cmd").unwrap(), format!(r#"cd /d "C:\work\it's mine" && claude --resume {id}"#));
        assert_eq!(get(&v, "bash").unwrap(), format!(r"cd 'C:/work/it'\''s mine' && claude --resume {id}"));
        // 명령 프롬프트는 %이름% 을 따옴표 안에서도 푼다 — 그런 경로면 명령 프롬프트용은 없다
        let v = resume_commands_windows(Some(r"C:\a%PATH%b"), id, "claude --resume");
        assert!(get(&v, "cmd").is_none() && get(&v, "powershell").is_some());
        // 폴더를 모르면 이어가기 명령만
        let v = resume_commands_windows(None, id, "codex resume");
        assert!(v.iter().all(|c| c.command == format!("codex resume {id}")));
    }

    /// PowerShell 토크나이저의 작은따옴표 문자열 읽기(ScanStringLiteral)를 흉내 낸다 — 여는 따옴표부터 읽어 (문자열 값, 닫는 따옴표 뒤)
    fn ps_literal(s: &str) -> Option<(String, &str)> {
        use super::ps_single_quote;
        let mut it = s.char_indices().peekable();
        if !ps_single_quote(it.next()?.1) {
            return None;
        }
        let mut out = String::new();
        while let Some((i, c)) = it.next() {
            if ps_single_quote(c) {
                match it.peek() {
                    // 따옴표 둘 = 뒤의 글자 하나
                    Some(&(_, n)) if ps_single_quote(n) => {
                        it.next();
                        out.push(n);
                        continue;
                    }
                    _ => return Some((out, &s[i + c.len_utf8()..])),
                }
            }
            out.push(c);
        }
        None // 닫히지 않았다
    }

    #[test]
    fn powershell_path_cannot_escape_with_curly_single_quotes() {
        use super::resume_commands_windows;
        let id = "00000000-1111-4222-8333-444455556666";
        // PowerShell 은 ‘ ’ ‚ ‛ 도 작은따옴표로 친다 — ASCII ' 만 겹쳐 쓰면 `’; calc; ’` 가 명령으로 샌다
        for d in [r"C:\w\x’; calc; ’", r"C:\w\x‘; calc; ‘", r"C:\w\‚a‛'b’’c", r"C:\it's", r"C:\plain"] {
            let v = resume_commands_windows(Some(d), id, "claude --resume");
            let ps = v.iter().find(|c| c.shell == "powershell").unwrap().command.clone();
            let rest = ps.strip_prefix("Set-Location -LiteralPath ").unwrap_or_else(|| panic!("{ps}"));
            let (lit, after) = ps_literal(rest).unwrap_or_else(|| panic!("닫히지 않은 문자열: {ps}"));
            assert_eq!(lit, d, "{ps}");
            assert_eq!(after, format!("; claude --resume {id}"), "경로가 명령으로 새지 않는다: {ps}");
        }
        assert_eq!(super::in_powershell("C:\\w\\x’; calc; ’", "claude"), "Set-Location -LiteralPath 'C:\\w\\x’’; calc; ’’'; claude");
    }

    #[test]
    #[cfg(windows)]
    fn powershell_curly_quote_folder_is_a_literal_on_windows() {
        use super::resume_commands_windows;
        let dir = std::env::temp_dir().join(format!("aiinbox-ps ’; Write-Output PWNED; ’ {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("here.txt"), "").unwrap();
        let d = dir.to_string_lossy().into_owned();
        let v = resume_commands_windows(Some(&d), "x", "Test-Path here.txt");
        let ps = v.iter().find(|c| c.shell == "powershell").unwrap();
        let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ps.command]).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim(), "True", "{}", String::from_utf8_lossy(&out.stderr));
        assert!(!stdout.contains("PWNED"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn windows_resume_commands_land_in_the_folder() {
        use super::resume_commands_windows;
        use std::os::windows::process::CommandExt;
        let dir = std::env::temp_dir().join(format!("aiinbox-resume it's {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("here.txt"), "").unwrap();
        let d = dir.to_string_lossy().into_owned();
        // 세션 ID 가 형식에 안 맞으면 base 만 붙는다 — base 자리에 "이 폴더에 왔나" 확인을 넣어 본다
        let v = resume_commands_windows(Some(&d), "x", "Test-Path here.txt");
        let ps = v.iter().find(|c| c.shell == "powershell").unwrap();
        let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ps.command]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "True", "{}", String::from_utf8_lossy(&out.stderr));
        let v = resume_commands_windows(Some(&d), "x", "if exist here.txt echo yes");
        let cmd = v.iter().find(|c| c.shell == "cmd").unwrap();
        let out = std::process::Command::new("cmd").raw_arg(format!("/C {}", cmd.command)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "yes", "{}", cmd.command);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ── 사용자 상태 ──────────────────────────────────────────────────────────────

/// 읽음이 바뀌었다 — 트레이·Dock 배지와 연결된 폰(목록 배지·읽음 표시)에 알린다
fn read_changed(app: &tauri::AppHandle) {
    use tauri::Manager;
    app.state::<std::sync::Arc<relay::Shared>>().bump_changed();
    crate::refresh_badges(app);
}

#[tauri::command]
pub fn mark_read(app: tauri::AppHandle, state: State<AppState>, turn_ids: Vec<i64>) -> R<()> {
    let n = {
        let conn = state.conn.lock().map_err(e)?;
        mark_read_on(&conn, &turn_ids)?
    };
    if n > 0 {
        read_changed(&app);
    }
    Ok(())
}

/// 읽음 표시. 바뀐 줄 수를 돌려준다.
pub fn mark_read_on(conn: &Connection, turn_ids: &[i64]) -> R<usize> {
    let now = time::now_iso();
    let mut n = 0;
    for id in turn_ids {
        n += conn
            .execute(
                &format!("UPDATE turn SET read_at = ?2 WHERE id = ?1 AND read_at IS NULL AND status IN {FINISHED_SQL}"),
                params![id, now],
            )
            .map_err(e)?;
    }
    Ok(n)
}

pub fn mark_session_read_on(conn: &Connection, sid: &str) -> R<usize> {
    mark_all_read_on(conn, Some(sid)).map(|b| b.ids.len())
}

/// 한꺼번에 읽음으로 바꾼 것 — 되돌리기(`restore_unread`)에 그대로 넘긴다
#[derive(Serialize, Debug)]
pub struct ReadBatch {
    pub ids: Vec<i64>,
    /// 이번에 찍은 읽은 시각 — 되돌릴 때 이 시각인 것만 되돌린다(그사이 따로 읽은 것은 건드리지 않게)
    pub at: String,
}

/// 끝난 안 읽은 결과를 모두 읽음으로. `sid` 가 없으면 모든 세션(트레이 메뉴 "모두 읽음"과 같다).
pub fn mark_all_read_on(conn: &Connection, sid: Option<&str>) -> R<ReadBatch> {
    let at = time::now_iso();
    let mut st = conn
        .prepare(&format!(
            "UPDATE turn SET read_at = ?1
             WHERE read_at IS NULL AND status IN {FINISHED_SQL} AND (?2 IS NULL OR session_id = ?2)
             RETURNING id"
        ))
        .map_err(e)?;
    let ids = st
        .query_map(params![at, sid], |r| r.get::<_, i64>(0))
        .map_err(e)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(e)?;
    Ok(ReadBatch { ids, at })
}

/// 방금 한 "모두 읽음"을 되돌린다 — 그 시각으로 읽음이 찍힌 것만. 되돌린 줄 수.
pub fn restore_unread_on(conn: &Connection, ids: &[i64], at: &str) -> R<usize> {
    let mut n = 0;
    for id in ids {
        n += conn.execute("UPDATE turn SET read_at = NULL WHERE id = ?1 AND read_at = ?2", params![id, at]).map_err(e)?;
    }
    Ok(n)
}

#[tauri::command]
pub fn mark_unread(app: tauri::AppHandle, state: State<AppState>, turn_id: i64) -> R<()> {
    {
        let conn = state.conn.lock().map_err(e)?;
        conn.execute("UPDATE turn SET read_at = NULL WHERE id = ?1", params![turn_id]).map_err(e)?;
    }
    read_changed(&app);
    Ok(())
}

/// 세션 하나(`session_id`) 또는 모든 세션(없으면)의 안 읽은 결과를 모두 읽음으로
#[tauri::command]
pub fn mark_session_read(app: tauri::AppHandle, state: State<AppState>, session_id: Option<String>) -> R<ReadBatch> {
    let batch = {
        let conn = state.conn.lock().map_err(e)?;
        mark_all_read_on(&conn, session_id.as_deref())?
    };
    if !batch.ids.is_empty() {
        read_changed(&app);
    }
    Ok(batch)
}

/// "모두 읽음" 되돌리기 — `mark_session_read` 가 돌려준 그대로
#[tauri::command]
pub fn restore_unread(app: tauri::AppHandle, state: State<AppState>, ids: Vec<i64>, at: String) -> R<usize> {
    let n = {
        let conn = state.conn.lock().map_err(e)?;
        let tx = conn.unchecked_transaction().map_err(e)?;
        let n = restore_unread_on(&tx, &ids, &at)?;
        tx.commit().map_err(e)?;
        n
    };
    if n > 0 {
        read_changed(&app);
    }
    Ok(n)
}

// ── 세션 안 요청 목차 ────────────────────────────────────────────────────────

/// 목차 한 줄 — 대화 전체를 받지 않고도 긴 세션의 요청을 훑고 골라 가게
#[derive(Serialize, Debug)]
pub struct OutlineRow {
    pub id: i64,
    pub seq: i64,
    pub prompt_at: String,
    /// 요청 본문 앞부분(첨부 경로 목록을 뗀 것, 최대 `OUTLINE_HEAD` 글자)
    pub head: String,
    pub slash_command: Option<String>,
    pub origin: Option<String>,
    pub peer_name: Option<String>,
    pub status: String,
    pub needs_input: bool,
    pub unread: bool,
    pub summary: Option<String>,
    /// 붙인 이미지 수
    pub atts: usize,
    /// 요청 태그(뗀 것 제외)
    pub tags: Vec<crate::tags::TurnTag>,
}

const OUTLINE_HEAD: usize = 240;

#[tauri::command]
pub fn session_outline(state: State<AppState>, session_id: String) -> R<Vec<OutlineRow>> {
    let conn = state.conn.lock().map_err(e)?;
    session_outline_on(&conn, &session_id)
}

/// 대화(`get_chat_on`)와 같은 요청들을 같은 순서로 — 가린 요청은 뺀다
pub fn session_outline_on(conn: &Connection, sid: &str) -> R<Vec<OutlineRow>> {
    let mut st = conn
        .prepare(&format!(
            "SELECT id, seq, prompt_at, prompt_text, slash_command, origin, peer_name, status, needs_input,
                    read_at IS NULL AND status IN {FINISHED_SQL}, substr(summary, 1, 200)
             FROM turn WHERE session_id = ?1 AND hidden = 0 ORDER BY seq"
        ))
        .map_err(e)?;
    let rows = st
        .query_map(params![sid], |r| {
            let raw: Option<String> = r.get(3)?;
            let (body, ids) = raw.map(|t| crate::attach::split_block(&t)).unwrap_or_default();
            let body = crate::voice::split_ref(conn, &body).0;
            Ok(OutlineRow {
                id: r.get(0)?,
                seq: r.get(1)?,
                prompt_at: r.get(2)?,
                head: body.trim_start().chars().take(OUTLINE_HEAD).collect(),
                slash_command: r.get(4)?,
                origin: r.get(5)?,
                peer_name: r.get(6)?,
                status: r.get(7)?,
                needs_input: r.get::<_, i64>(8)? != 0,
                unread: r.get::<_, i64>(9)? != 0,
                summary: r.get(10)?,
                atts: ids.len(),
                tags: Vec::new(),
            })
        })
        .map_err(e)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(e)?;
    let mut rows = rows;
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let mut map = crate::tags::tags_of_turns(conn, &ids);
    for r in &mut rows {
        r.tags = map.remove(&r.id).unwrap_or_default();
    }
    Ok(rows)
}

#[cfg(test)]
mod read_tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        for sid in ["s1", "s2"] {
            c.execute(
                "INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, '/tmp/p', '2026-09-29T00:00:00Z', '2026-09-29T00:00:00Z')",
                params![sid],
            )
            .unwrap();
        }
        // s1: 끝남 셋(하나는 이미 읽음) · 진행 중 하나 · 가린 요청 하나, s2: 끝남 둘
        let rows: [(&str, i64, &str, Option<&str>, i64, &str); 7] = [
            ("s1", 1, "done", None, 0, "첫 요청\n둘째 줄"),
            ("s1", 2, "done", Some("2026-09-29T01:00:00.000Z"), 0, "둘째 요청"),
            ("s1", 3, "interrupted", None, 0, "셋째 요청"),
            ("s1", 4, "running", None, 0, "넷째 요청"),
            ("s1", 5, "done", None, 1, "/clear"),
            ("s2", 1, "done", None, 0, "다른 세션 1"),
            ("s2", 2, "stopped", None, 0, "다른 세션 2"),
        ];
        for (sid, seq, status, read_at, hidden, text) in rows {
            c.execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, read_at, hidden)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![sid, format!("{sid}-{seq}"), seq, format!("2026-09-29T0{seq}:00:00Z"), text, status, read_at, hidden],
            )
            .unwrap();
        }
        c
    }

    fn unread(c: &Connection, sid: Option<&str>) -> i64 {
        c.query_row(
            &format!("SELECT COUNT(*) FROM turn WHERE read_at IS NULL AND status IN {FINISHED_SQL} AND (?1 IS NULL OR session_id = ?1)"),
            params![sid],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn session_read_all_touches_only_that_session_and_finished_turns() {
        let c = mem();
        let b = mark_all_read_on(&c, Some("s1")).unwrap();
        assert_eq!(b.ids.len(), 3, "끝난 안 읽음 셋(가린 요청 포함, 진행 중 제외)");
        assert_eq!(unread(&c, Some("s1")), 0);
        assert_eq!(unread(&c, Some("s2")), 2, "다른 세션은 그대로");
        let running: Option<String> = c.query_row("SELECT read_at FROM turn WHERE session_id = 's1' AND seq = 4", [], |r| r.get(0)).unwrap();
        assert!(running.is_none(), "진행 중인 요청은 읽음으로 찍지 않는다");
        assert_eq!(mark_session_read_on(&c, "s1").unwrap(), 0, "두 번째는 바꿀 게 없다");
    }

    #[test]
    fn global_read_all_then_undo_restores_only_that_batch() {
        let c = mem();
        let b = mark_all_read_on(&c, None).unwrap();
        assert_eq!(b.ids.len(), 5);
        assert_eq!(unread(&c, None), 0);
        // 되돌리기 전에 따로 다시 읽은 것(다른 시각)은 되돌리지 않는다
        c.execute("UPDATE turn SET read_at = '2026-09-29T09:00:00.000Z' WHERE session_id = 's2' AND seq = 1", []).unwrap();
        assert_eq!(restore_unread_on(&c, &b.ids, &b.at).unwrap(), 4);
        assert_eq!(unread(&c, None), 4);
        let kept: Option<String> = c.query_row("SELECT read_at FROM turn WHERE session_id = 's1' AND seq = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(kept.as_deref(), Some("2026-09-29T01:00:00.000Z"), "원래 읽었던 것은 그대로 읽음");
    }

    #[test]
    fn outline_lists_visible_turns_in_order_with_unread_flags() {
        let c = mem();
        let rows = session_outline_on(&c, "s1").unwrap();
        assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2, 3, 4], "가린 요청은 빠진다");
        assert_eq!(rows[0].head, "첫 요청\n둘째 줄");
        assert_eq!(rows.iter().map(|r| r.unread).collect::<Vec<_>>(), vec![true, false, true, false], "진행 중은 안 읽음이 아니다");
        assert_eq!(rows[3].status, "running");
        let long = "가".repeat(OUTLINE_HEAD + 50);
        c.execute("UPDATE turn SET prompt_text = ?1 WHERE session_id = 's1' AND seq = 1", params![long]).unwrap();
        assert_eq!(session_outline_on(&c, "s1").unwrap()[0].head.chars().count(), OUTLINE_HEAD);
    }
}

#[tauri::command]
pub fn set_starred(state: State<AppState>, turn_id: i64, starred: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    conn.execute("UPDATE turn SET starred = ?2 WHERE id = ?1", params![turn_id, starred as i64]).map_err(e)?;
    Ok(())
}

#[tauri::command]
pub fn set_pinned(state: State<AppState>, session_id: String, pinned: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    conn.execute("UPDATE session SET pinned = ?2 WHERE id = ?1", params![session_id, pinned as i64]).map_err(e)?;
    Ok(())
}

#[tauri::command]
pub fn set_hidden(app: tauri::AppHandle, state: State<AppState>, session_id: String, hidden: bool) -> R<()> {
    {
        let conn = state.conn.lock().map_err(e)?;
        crate::archive::set_archived(&conn, std::slice::from_ref(&session_id), hidden)?;
    }
    crate::sessions_changed(&app, vec![session_id]);
    Ok(())
}

#[derive(Serialize, Clone, Default)]
pub struct Counts {
    pub unread: i64,
    pub attention: i64,
    pub active: i64,
    /// /clear 뒤 이력으로 보관한 세션 수(이력 탭)
    pub kept: i64,
    /// /clear 됐는데 아직 확인·결정하지 않은 세션 수
    pub undecided: i64,
    /// 반드시 답해야 할 사항(`must::count`, PC 만 · 보관한 세션 포함 · 읽음과 무관). 폰(`counts_on`)은 0 — rpc 에 싣지 않는다
    pub must: i64,
}

pub fn counts_of(conn: &Connection) -> Counts {
    let mut c = counts_for(conn, false);
    c.must = crate::must::count(conn, chrono::Utc::now().timestamp_millis());
    c
}

/// 폰(코노티)이 보는 개수 — 폰 목록엔 이력으로 보관한 세션도 보통 세션처럼 들어 있으므로(`list_sessions_on`)
/// 배지 수도 그 세션을 센다. 0.8.0 과 같은 값이다(옛 폰은 항목 합과 배지를 나란히 그린다).
pub fn counts_on(conn: &Connection) -> Counts {
    counts_for(conn, true)
}

fn counts_for(conn: &Connection, with_kept: bool) -> Counts {
    let keep = if with_kept { "" } else { "AND COALESCE(s.clear_state, '') <> 'keep'" };
    conn.query_row(
        &format!(
            "SELECT
               (SELECT COUNT(*) FROM turn t JOIN session s ON s.id = t.session_id
                 WHERE s.hidden = 0 {keep} AND t.hidden = 0 AND t.read_at IS NULL AND t.status IN {f}),
               (SELECT COUNT(*) FROM turn t JOIN session s ON s.id = t.session_id
                 WHERE s.hidden = 0 {keep} AND t.hidden = 0
                   AND (t.status = 'waiting' OR (t.needs_input = 1 AND t.read_at IS NULL AND t.status = 'done'))),
               (SELECT COUNT(*) FROM turn t JOIN session s ON s.id = t.session_id
                 WHERE s.hidden = 0 {keep} AND t.hidden = 0 AND t.status IN ('running','background','waiting')),
               (SELECT COUNT(*) FROM session s WHERE s.clear_state = 'keep'
                  AND EXISTS (SELECT 1 FROM turn t WHERE t.session_id = s.id AND t.hidden = 0)),
               (SELECT COUNT(*) FROM session s WHERE s.cleared_at IS NOT NULL AND s.clear_asked = 0 AND s.hidden = 0
                  AND EXISTS (SELECT 1 FROM turn t WHERE t.session_id = s.id AND t.hidden = 0))",
            f = FINISHED_SQL
        ),
        [],
        |r| Ok(Counts { unread: r.get(0)?, attention: r.get(1)?, active: r.get(2)?, kept: r.get(3)?, undecided: r.get(4)?, must: 0 }),
    )
    .unwrap_or_default()
}

#[tauri::command]
pub fn get_counts(state: State<AppState>) -> R<Counts> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(counts_of(&conn))
}

// ── 설정·훅·앱 정보 ──────────────────────────────────────────────────────────

#[tauri::command]
pub fn hook_status() -> R<install::HookStatus> {
    install::status()
}

#[tauri::command]
pub fn install_hooks() -> R<install::HookStatus> {
    let st = install::install()?;
    // 쓴 직후의 변경은 새 훅을 부르지 않는다 — 잠시 뒤 수정 시각만 한 번 더 갱신해 실행 중인 세션들이 대기 훅을 띄우게
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(2));
        install::rearm_after_write();
    });
    Ok(st)
}

#[tauri::command]
pub fn uninstall_hooks() -> R<install::HookStatus> {
    install::uninstall()
}

/// 허용 확인 훅 자동 맞추기 안내(앱 안 띠). 자동 맞추기는 **기본 켬**(저장값 없음) — 앱이 켜질 때 맞추고, 저장값 없이 맞췄으면 `notice` 로 한 번 알린다.
/// `ask` 는 맞춰야 하는데(우리 훅 설치 ∧ permit 빠짐·옛 꼴) 저장값이 없고 아직 맞추지 못했을 때(시작 때 쓰기 실패 등)
#[derive(Serialize)]
pub struct PermitOffer {
    /// 맞춰야 한다(빠짐 · 옛 꼴)
    pub needed: bool,
    /// 앱 안 띠로 물어야 한다(필요 ∧ 저장값 없음)
    pub ask: bool,
    /// missing(빠짐) · outdated(옛 꼴) · null
    pub reason: Option<&'static str>,
    /// 저장값 — null 없음(기본 켬) · true 켬 · false 끔
    pub auto: Option<bool>,
    /// 지금 켜져 있나(저장값 없음 = 켬)
    pub on: bool,
    /// 저장값 없이(기본으로) 앱이 permit 한 줄을 맞췄다 — 한 번 알린다(사용자가 답하면 사라진다)
    pub notice: bool,
}

#[tauri::command]
pub fn permit_offer(state: State<AppState>) -> R<PermitOffer> {
    let st = install::status()?;
    let auto = {
        let conn = state.conn.lock().map_err(e)?;
        install::permit_auto(&conn)
    };
    let notice = {
        let conn = state.conn.lock().map_err(e)?;
        auto.is_none() && db::get_meta(&conn, install::PERMIT_NOTICE).is_some()
    };
    let needed = install::permit_needs_update(&st);
    let reason = needed.then_some(if st.permit_missing { "missing" } else { "outdated" });
    // 저장값이 없으면(기본 켬) 시작 때 맞추기가 먼저 — 그 뒤에도 맞추지 못했을 때만 묻는다
    let ask = needed && auto.is_none() && install::permit_startup_done();
    Ok(PermitOffer { needed, ask, reason, auto, on: auto != Some(false), notice })
}

/// 앱 안 띠의 답 — 켜기(맞추기 · 알림 확인)면 설정에 남기고 지금 permit 한 줄을 맞춘다(쓴 뒤 실행 중인 세션이 다시 읽게 수정 시각을 한 번 더).
/// 끄면 다시 묻지 않는다. 어느 쪽이든 기본으로 맞췄다는 알림은 지운다
#[tauri::command]
pub fn permit_consent(state: State<AppState>, yes: bool) -> R<install::HookStatus> {
    {
        let conn = state.conn.lock().map_err(e)?;
        db::set_meta(&conn, &format!("setting.{}", install::PERMIT_AUTO), if yes { "1" } else { "0" }).map_err(e)?;
        clear_permit_notice(&conn);
    }
    if yes && install::install_permit()? {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            install::rearm_after_write();
        });
    }
    install::status()
}

/// 화면 한쪽에 늘 보이는 "버전 · 빌드 시각" 과 정보 창 — 문제 신고에 쓰는 값만(경로는 사용자 화면용)
#[derive(Serialize)]
pub struct About {
    /// tauri.conf.json 의 version (Cargo.toml·package.json 과 같아야 한다 — `about_versions_agree` 시험)
    pub version: String,
    /// 컴파일 시각 "YYYY-MM-DD HH:mm" — UTC(`build.rs`). 화면은 사용자 시간대로 바꿔 보여 준다
    pub build_time: String,
    /// 열려 있는 DB 의 스키마 버전
    pub schema_version: i64,
    pub data_dir: String,
}

pub const BUILD_TIME: &str = env!("AI_INBOX_BUILD_AT");

#[tauri::command]
pub fn about(app: tauri::AppHandle, state: State<AppState>) -> R<About> {
    let schema_version = {
        let conn = state.conn.lock().map_err(e)?;
        db::get_meta(&conn, "schema_version").and_then(|v| v.parse().ok()).unwrap_or(db::SCHEMA_VERSION)
    };
    Ok(About {
        version: app.package_info().version.to_string(),
        build_time: BUILD_TIME.to_string(),
        schema_version,
        data_dir: paths::data_dir().to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod about_tests {
    /// 버전의 원천은 tauri.conf.json — Cargo.toml·package.json 이 어긋나면 화면·업데이트 판정이 갈린다
    #[test]
    fn about_versions_agree() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let pkg: serde_json::Value = serde_json::from_str(include_str!("../../package.json")).unwrap();
        let v = conf["version"].as_str().unwrap();
        assert_eq!(v, env!("CARGO_PKG_VERSION"), "tauri.conf.json ≠ Cargo.toml");
        assert_eq!(v, pkg["version"].as_str().unwrap(), "tauri.conf.json ≠ package.json");
    }

    #[test]
    fn build_time_shape() {
        let t = super::BUILD_TIME;
        assert_eq!(t.len(), 16, "{t}");
        assert!(t.as_bytes()[4] == b'-' && t.as_bytes()[10] == b' ' && t.as_bytes()[13] == b':', "{t}");
    }
}

#[derive(Serialize)]
pub struct AppInfo {
    version: String,
    data_dir: String,
    db_path: String,
    db_bytes: u64,
    projects_dir: String,
    sessions: i64,
    turns: i64,
    installed_at: Option<String>,
    hook_last_at: Option<String>,
    backfill_days: i64,
    notify: bool,
    notify_body: bool,
    notify_min_sec: i64,
    /// 알림 뒤 30초 안에 앱으로 돌아오면 그 세션 열기(기본 켬 · `notice_jump.rs`) — 끄면 목록에서 표시만
    notice_jump: bool,
    /// 1회성 요청(`claude -p`) 처리 — 0 세션으로 · 1 알림만(기본) · 2 무시(`oneshot.rs` · Codex 몫은 `codex_status`)
    oneshot_claude: i64,
    /// 허용 확인·질문 대기(`prompt::settings`): 자리 비움 · 그 밖 모드 대기(초) · manual 모드 대기(초)
    prompt_away: bool,
    prompt_wait_other: i64,
    prompt_wait_manual: i64,
    /// 하위 에이전트 확인 창을 터미널에 먼저 띄우기(`setting.prompt_agent_terminal`, 기본 꺼짐 = 앱·폰 먼저 · 긴 대기 — `prompt::AppBeat::hook_wait`)
    prompt_agent_terminal: bool,
    /// 대기 시간 선택지(초) — 화면은 이 표만 보인다(검증 `prompt::setting_ok`·훅 상한과 같은 상수 `prompt::WAIT_*_CHOICES`)
    prompt_wait_other_choices: Vec<i64>,
    prompt_wait_manual_choices: Vec<i64>,
    /// 허용 확인·질문을 폰에서도 답하기(`setting.prompt_phone`, 기본 켬 — 저장값 없을 때 · RELAY §4-11)
    prompt_phone: bool,
    /// 권한 창의 "항상 허용" 선택지 보이기(`setting.prompt_always`, 기본 켬 — 저장값 없을 때 · `prompt_always`)
    prompt_always: bool,
    /// 폰에서 대화 압축·비우기 받기(`setting.cmd_phone`, 기본 켬 — RELAY §4-12) · 비우기도(`setting.cmd_phone_clear`, 기본 켬 — 저장값 없을 때)
    cmd_phone: bool,
    cmd_phone_clear: bool,
    /// 폰에서 세션 설정(모드·모델·effort) 보기·바꾸기(`relay::ctl_rpc`, 기본 켬)
    ctl_phone: bool,
    ctl_phone_confirm: bool,
    /// 세션 설정을 실행 중인 터미널 세션(tmux)에 바로 넣기(`session_live`, 기본 켬)
    ctl_live: bool,
    /// 허용 확인 훅 자동 맞추기 저장값 — null 없음(기본 켬) · true · false
    permit_auto: Option<bool>,
    /// 지금 켜져 있나(저장값 없음 = 켬)
    permit_auto_on: bool,
}

#[tauri::command]
pub fn app_info(app: tauri::AppHandle, state: State<AppState>) -> R<AppInfo> {
    let conn = state.conn.lock().map_err(e)?;
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let db_path = paths::db_path();
    let db_bytes = ["", "-wal"]
        .iter()
        .map(|s| std::fs::metadata(format!("{}{}", db_path.display(), s)).map(|m| m.len()).unwrap_or(0))
        .sum();
    Ok(AppInfo {
        version: app.package_info().version.to_string(),
        data_dir: paths::data_dir().to_string_lossy().into_owned(),
        db_path: db_path.to_string_lossy().into_owned(),
        db_bytes,
        projects_dir: paths::projects_dir().to_string_lossy().into_owned(),
        sessions: count("SELECT COUNT(*) FROM session"),
        turns: count("SELECT COUNT(*) FROM turn WHERE hidden = 0"),
        installed_at: db::get_meta(&conn, "installed_at"),
        hook_last_at: db::get_meta(&conn, "hook_last_at"),
        backfill_days: db::setting_i64(&conn, "backfill_days", 7),
        notify: db::setting_i64(&conn, "notify", 1) != 0,
        notify_body: db::setting_i64(&conn, "notify_body", 1) != 0,
        notify_min_sec: db::setting_i64(&conn, "notify_min_sec", 0),
        notice_jump: crate::notice_jump::auto_enabled(&conn),
        oneshot_claude: crate::oneshot::claude_mode(&conn) as i64,
        prompt_away: crate::prompt::settings(&conn).away,
        prompt_wait_other: crate::prompt::settings(&conn).wait_other_s,
        prompt_wait_manual: crate::prompt::settings(&conn).wait_manual_s,
        prompt_agent_terminal: crate::prompt::settings(&conn).agent_terminal,
        prompt_wait_other_choices: crate::prompt::WAIT_OTHER_CHOICES.to_vec(),
        prompt_wait_manual_choices: crate::prompt::WAIT_MANUAL_CHOICES.to_vec(),
        prompt_phone: crate::relay::perm_rpc::phone_on(&conn),
        prompt_always: crate::prompt_always::enabled(&conn),
        cmd_phone: crate::relay::cmd_rpc::phone_on(&conn),
        cmd_phone_clear: crate::relay::cmd_rpc::clear_on(&conn),
        ctl_phone: crate::relay::ctl_rpc::phone_on(&conn),
        ctl_phone_confirm: crate::relay::ctl_rpc::confirm_on(&conn),
        ctl_live: crate::session_live::enabled(&conn),
        permit_auto: install::permit_auto(&conn),
        permit_auto_on: install::permit_auto_on(&conn),
    })
}

/// 업그레이드 때 만든 백업 사본(데이터 폴더의 `inbox.db.bak-*`) — 수·바이트
#[derive(Serialize)]
pub struct BackupCopies {
    count: usize,
    bytes: u64,
}

#[tauri::command]
pub fn backup_copies() -> R<BackupCopies> {
    let v = db::backup_copies(&paths::db_path());
    Ok(BackupCopies { count: v.len(), bytes: v.iter().map(|(_, b)| *b).sum() })
}

/// 사용자가 설정에서 [지우기]를 눌렀을 때만(화면이 먼저 확인을 받는다) — 지운 수·바이트
#[tauri::command]
pub fn backup_copies_delete() -> R<BackupCopies> {
    let (count, bytes) = db::delete_backup_copies(&paths::db_path());
    Ok(BackupCopies { count, bytes })
}

#[tauri::command]
pub fn set_setting(state: State<AppState>, key: String, value: i64) -> R<()> {
    check_setting(&key, value)?;
    let conn = state.conn.lock().map_err(e)?;
    db::set_meta(&conn, &format!("setting.{key}"), &value.to_string()).map_err(e)?;
    if key == install::PERMIT_AUTO {
        clear_permit_notice(&conn);
    }
    Ok(())
}

fn clear_permit_notice(conn: &rusqlite::Connection) {
    let _ = conn.execute("DELETE FROM meta WHERE key = ?1", rusqlite::params![install::PERMIT_NOTICE]);
}

/// "CLI 설정 따르기"(`cli_prefs`) 화면 — 지금 앱 설정 · 고를 수 있는 값 · 사용자 CLI 설정 파일에 적힌 값(표시용)
#[derive(Serialize)]
pub struct CliPrefsView {
    prefs: crate::cli_prefs::CliPrefs,
    claude_modes: Vec<&'static str>,
    codex_sandboxes: Vec<&'static str>,
    seen: crate::cli_prefs::CliSeen,
}

#[tauri::command]
pub fn cli_prefs_get(state: State<AppState>) -> R<CliPrefsView> {
    let prefs = {
        let conn = state.conn.lock().map_err(e)?;
        crate::cli_prefs::load(&conn)
    };
    Ok(CliPrefsView {
        prefs,
        claude_modes: crate::cli_prefs::CLAUDE_MODES.to_vec(),
        codex_sandboxes: crate::cli_prefs::CODEX_SANDBOXES.to_vec(),
        seen: crate::cli_prefs::seen(),
    })
}

/// 덮어쓰기 칸(글) 저장 — 허용 목록의 키·값만. 빈 값 = 덮어쓰지 않음(CLI 설정 따름)
#[tauri::command]
pub fn cli_prefs_set(state: State<AppState>, key: String, value: String) -> R<crate::cli_prefs::CliPrefs> {
    let v = value.trim();
    if !crate::cli_prefs::text_ok(&key, v) {
        return Err(format!("허용하지 않는 값: {key}"));
    }
    let conn = state.conn.lock().map_err(e)?;
    db::set_meta(&conn, &format!("setting.{key}"), v).map_err(e)?;
    Ok(crate::cli_prefs::load(&conn))
}

/// 숫자 설정의 허용 목록 — 여기 없는 키는 쓰지 않는다. 모델 호출의 하루 상한(`setting.llm_daily_cap`·`setting.digest_daily_cap`)은
/// 여기서 쓰지 못한다 — 자기 검증(`llm::store_cap`)을 거치는 `history_set`·`digest_set_cap` 으로만
fn check_setting(key: &str, value: i64) -> R<()> {
    let ok = match key {
        "backfill_days" => (1..=365).contains(&value),
        "notify" | "notify_body" | crate::notice_jump::SETTING => value == 0 || value == 1,
        "notify_min_sec" => (0..=86_400).contains(&value),
        "codex_enabled" => value == 0 || value == 1,
        // 1회성 요청(codex exec · claude -p) 처리 — 소스마다 따로: 0 세션으로 · 1 알림만(기본 — 저장값 없을 때) · 2 무시 — `oneshot.rs`
        k if crate::oneshot::setting_ok(k, value).is_some() => crate::oneshot::setting_ok(k, value) == Some(true),
        // /clear 된 대화의 기본 처리: 0 매번 묻기(정할 때까지 자동 삭제 없음) · 1 삭제 예약(기본) · 2 이력으로 보관
        "clear_default" => (0..=2).contains(&value),
        // 허용 확인·질문 대기: 자리 비움 0/1 · 하위 에이전트 터미널 먼저 0/1 · 짧은 대기·긴 대기는 화면 선택지 값만(`prompt::WAIT_*_CHOICES`)
        k if crate::prompt::setting_ok(k, value).is_some() => crate::prompt::setting_ok(k, value) == Some(true),
        // 세션 정리(0.13.0): 자동 방식 0 끄기 · 1 제안만 · 2 권장 항목 자동 보관 · 기준 일수 1~365
        k if crate::session_tidy::setting_ok(k, value).is_some() => crate::session_tidy::setting_ok(k, value) == Some(true),
        // 구독 사용량 표시(0.13.0): 표시 0/1 · 폰에도 0/1
        k if crate::usage::setting_ok(k, value).is_some() => crate::usage::setting_ok(k, value) == Some(true),
        // 이미지 위임 요청을 폰에서도 허용·거부(0.13.0): 0/1 — 켜도 기기 관리 권한이 있는 기기만
        k if crate::relay::img_rpc::setting_ok(k, value).is_some() => crate::relay::img_rpc::setting_ok(k, value) == Some(true),
        // 작업 위임 요청을 폰에서도 허용·거부(0.13.0): 0/1 — 켜도 기기 관리 권한이 있는 기기만 · 쓰기 범위는 폰에서 거부만
        k if crate::relay::dlg_rpc::setting_ok(k, value).is_some() => crate::relay::dlg_rpc::setting_ok(k, value) == Some(true),
        // 허용 확인·질문을 폰에서도 답하기(0.14.0): 0/1, 기본 켬(저장값 없을 때) — 켜도 기기 관리 권한이 있는 기기만 · 인자를 읽을 수 없는 요청은 폰에서 거부만
        k if crate::relay::perm_rpc::setting_ok(k, value).is_some() => crate::relay::perm_rpc::setting_ok(k, value) == Some(true),
        // 권한 창의 "항상 허용" 선택지 보이기(0.14.0): 0/1, 기본 켬(저장값 없을 때) — 끄면 PC 카드·폰 모두 안 보이고 답도 받지 않는다
        k if crate::prompt_always::setting_ok(k, value).is_some() => crate::prompt_always::setting_ok(k, value) == Some(true),
        // 폰에서 대화 압축·비우기(0.14.0): 0/1 — 둘 다 기본 켬(저장값 없을 때). 켜도 기기 관리 권한이 있는 기기만
        k if crate::relay::cmd_rpc::setting_ok(k, value).is_some() => crate::relay::cmd_rpc::setting_ok(k, value) == Some(true),
        // 폰에서 세션 설정(모드·모델·effort) 보기·바꾸기(0.14.0): 0/1, 기본 켬(저장값 없을 때). 켜도 기기 관리 권한이 있는 기기만
        k if crate::relay::ctl_rpc::setting_ok(k, value).is_some() => crate::relay::ctl_rpc::setting_ok(k, value) == Some(true),
        // 세션 설정을 실행 중인 터미널 세션(tmux)에 바로 넣기(0.14.0): 0/1, 기본 켬(저장값 없을 때) — 끄면 다음 이어 실행 때만
        k if crate::session_live::setting_ok(k, value).is_some() => crate::session_live::setting_ok(k, value) == Some(true),
        // 허용 확인 훅 자동 맞추기(0.14.0): 0 끔 · 1 켬(저장값 없음 = 켬 — 설정 화면·앱 안 띠 `permit_consent`)
        k if k == crate::install::PERMIT_AUTO => value == 0 || value == 1,
        // CLI 설정 따르기(0.14.0): 0 끔(이전 방식 — 이어 실행 권한 모드·샌드박스를 앱이 고정) · 1 켬(기본)
        k if crate::cli_prefs::setting_ok(k, value).is_some() => crate::cli_prefs::setting_ok(k, value) == Some(true),
        _ => return Err(format!("알 수 없는 설정: {key}")),
    };
    if !ok {
        return Err(format!("허용 범위를 벗어난 값: {key}={value}"));
    }
    Ok(())
}

#[cfg(test)]
mod setting_tests {
    /// 숫자 설정 명령(`set_setting`)으로는 모델 호출 하루 상한을 쓰지 못한다(검증을 거치는 전용 명령으로만)
    #[test]
    fn numeric_setting_whitelist_excludes_daily_caps() {
        for key in ["llm_daily_cap", "digest_daily_cap", "daily_cap", "history_daily_cap", "tags_daily_cap"] {
            for v in [0, 1, 100, 5_000, -1, i64::MAX] {
                assert!(super::check_setting(key, v).is_err(), "{key}={v}");
            }
        }
        assert!(super::check_setting("notify", 1).is_ok() && super::check_setting("notify", 2).is_err());
        // 1회성 요청 처리(Codex·Claude 따로) — 0 세션으로 · 1 알림만 · 2 무시만(화면 선택지 `src/oneshot.ts`)
        for key in [crate::oneshot::KEY_CODEX, crate::oneshot::KEY_CLAUDE] {
            for v in 0..=2 {
                assert!(super::check_setting(key, v).is_ok(), "{key}={v}");
            }
            assert!(super::check_setting(key, 3).is_err() && super::check_setting(key, -1).is_err(), "{key}");
        }
        // 허용 확인 대기 — 화면 선택지에 있는 값만(그 밖 모드 0~2분 · manual 1~12시간)
        assert!(super::check_setting("prompt_away", 1).is_ok() && super::check_setting("prompt_away", 2).is_err());
        assert!(super::check_setting("prompt_wait_other", 0).is_ok() && super::check_setting("prompt_wait_other", 121).is_err());
        assert!(super::check_setting("prompt_wait_other", 600).is_err(), "예전 개발 판이 받던 10분");
        assert!(super::check_setting("prompt_wait_manual", 43_200).is_ok() && super::check_setting("prompt_wait_manual", 43_201).is_err());
        assert!(super::check_setting("prompt_wait_manual", 59).is_err() && super::check_setting("prompt_wait_other", -1).is_err());
        for v in crate::prompt::WAIT_OTHER_CHOICES {
            assert!(super::check_setting("prompt_wait_other", v).is_ok());
        }
        for v in crate::prompt::WAIT_MANUAL_CHOICES {
            assert!(super::check_setting("prompt_wait_manual", v).is_ok());
        }
    }
}

#[derive(Serialize)]
pub struct CodexStatus {
    /// Codex 기록도 모으나(설정)
    enabled: bool,
    /// codex 실행 파일(없으면 새 작업·꺼진 세션 이어서 실행을 못 한다 — 모으기는 된다)
    bin: Option<String>,
    version: Option<String>,
    sessions_dir: String,
    /// 기록 폴더가 있나
    found: bool,
    sessions: i64,
    /// 지금 열려 있는 Codex 세션 수(macOS·Linux — Windows 는 null)
    live: Option<usize>,
    /// 1회성 요청(`codex exec`) 처리 — 0 세션으로 · 1 알림만(기본) · 2 무시(`oneshot.rs`)
    oneshot: i64,
}

/// 설정 화면의 Codex 절. 실행 파일 찾기·버전 확인에 수백 ms 걸릴 수 있어 DB 잠금 밖에서
#[tauri::command]
pub async fn codex_status(app: tauri::AppHandle) -> R<CodexStatus> {
    use tauri::Manager;
    let (enabled, sessions, oneshot) = {
        let state = app.state::<AppState>();
        let conn = state.conn.lock().map_err(e)?;
        (
            db::setting_i64(&conn, "codex_enabled", 1) != 0,
            conn.query_row("SELECT COUNT(*) FROM session WHERE agent = 'codex'", [], |r| r.get::<_, i64>(0)).unwrap_or(0),
            crate::oneshot::codex_mode(&conn) as i64,
        )
    };
    tauri::async_runtime::spawn_blocking(move || {
        let dir = paths::codex_sessions_dir();
        let bin = crate::codex::find_codex();
        Ok(CodexStatus {
            enabled,
            version: bin.as_ref().and_then(|_| crate::codex::version()),
            bin: bin.map(|p| p.to_string_lossy().into_owned()),
            found: dir.is_dir(),
            sessions_dir: dir.to_string_lossy().into_owned(),
            sessions,
            live: (!cfg!(windows)).then(|| crate::codex::live_threads().len()),
            oneshot,
        })
    })
    .await
    .map_err(e)?
}

/// 수집을 처음부터 다시 (읽음·별표는 보존)
#[tauri::command]
pub fn rescan(state: State<AppState>) -> R<()> {
    state.rescan.store(true, Ordering::SeqCst);
    Ok(())
}

/// 요청 문서를 .md 로 저장. 경로는 **사용자가 저장 대화상자에서 고른 곳뿐**이다
/// (화면 쪽에 임의 경로 쓰기 권한을 주지 않기 위해 대화상자도 여기서 띄운다).
#[tauri::command]
pub async fn save_markdown(app: tauri::AppHandle, default_name: String, content: String) -> R<bool> {
    use tauri_plugin_dialog::DialogExt;
    if content.len() > 32 * 1024 * 1024 {
        return Err("문서가 너무 큽니다".into());
    }
    let mut name: String = default_name
        .chars()
        .map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(120)
        .collect();
    if name.is_empty() {
        name = "요청.md".into();
    }
    if !name.to_lowercase().ends_with(".md") {
        name.push_str(".md");
    }
    let picked = app
        .dialog()
        .file()
        .set_file_name(&name)
        .add_filter("Markdown", &["md"])
        .blocking_save_file();
    let Some(picked) = picked else { return Ok(false) };
    let mut path = picked.into_path().map_err(e)?;
    if path.extension().and_then(|x| x.to_str()).map(|x| !x.eq_ignore_ascii_case("md")).unwrap_or(true) {
        // 확장자를 붙여 이름이 바뀌었으면, 대화상자가 확인하지 않은 기존 파일을 덮지 않는다
        let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".md");
        path.set_file_name(name);
        if path.exists() {
            return Err(format!("같은 이름의 파일이 이미 있습니다: {}", path.display()));
        }
    }
    std::fs::write(&path, content).map_err(e)?;
    Ok(true)
}

/// 데이터 폴더를 Finder/탐색기에서 연다 (이 앱의 DB 위치만)
#[tauri::command]
pub fn reveal_data_dir(app: tauri::AppHandle) -> R<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().reveal_item_in_dir(paths::db_path()).map_err(e)
}

// ── 폰 연결(선택 기능) ────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct ReplyRow {
    reply_id: String,
    session_id: Option<String>,
    session_name: Option<String>,
    card_title: Option<String>,
    kind: Option<String>,
    text: Option<String>,
    received_at: String,
    state: String,
    note: Option<String>,
    device: Option<String>,
    /// 붙은 이미지 — 확인 막대에서 무엇을 전달하는지 보이게
    atts: Vec<String>,
}

fn reply_rows(conn: &Connection, where_sql: &str, p: &[&dyn rusqlite::ToSql]) -> R<Vec<ReplyRow>> {
    let sql = format!(
        "SELECT r.reply_id, r.session_id, COALESCE(s.live_name, s.title, s.agent_name), t.prompt_text, r.kind, r.text,
                r.received_at, r.state, r.note, d.name
           FROM conoti_reply r
      LEFT JOIN session s ON s.id = r.session_id
      LEFT JOIN turn t ON t.id = r.turn_id
      LEFT JOIN relay_device d ON d.pid = r.device
          WHERE {where_sql}
          ORDER BY r.received_at DESC LIMIT 30"
    );
    let mut st = conn.prepare(&sql).map_err(e)?;
    let rows = st
        .query_map(p, |r| {
            let title: Option<String> = r.get(3)?;
            Ok(ReplyRow {
                reply_id: r.get(0)?,
                session_id: r.get(1)?,
                session_name: r.get(2)?,
                card_title: title.map(|t| crate::text::clip(crate::text::first_line(&t), 60)),
                kind: r.get(4)?,
                text: r.get(5)?,
                received_at: r.get(6)?,
                state: r.get(7)?,
                note: r.get(8)?,
                device: r.get(9)?,
                atts: vec![],
            })
        })
        .map_err(e)?;
    let mut out: Vec<ReplyRow> = rows.flatten().collect();
    for row in &mut out {
        row.atts = crate::attach::for_reply(conn, &row.reply_id);
    }
    Ok(out)
}

#[derive(Serialize)]
pub struct OfferView {
    uri: String,
    svg: String,
    expires_in: u64,
    /// 계정에 등록한 PC 의 12자 코드(방법 B, "ABCD-EFGH-JKMN") — 단독 PC 는 null
    code: Option<String>,
    /// 이 제안에 들어온 시도 수(코드가 새었을 수 있다는 안내용)
    attempts: u32,
}

#[derive(Serialize)]
pub struct PendingView {
    name: String,
    sas: String,
    waited_sec: u64,
    /// 연결 요청의 사정(출처·기기/서버가 알린 종류·나라 — 표시만, 미리 고르지 않는다). 연결 스레드가 채우기 전엔 null
    ctx: Option<relay::approve::PairContext>,
}

/// 환경 쪽 스위치(설계 §5-7)
#[derive(Serialize)]
pub struct RemoteSwitches {
    /// 계정 기기 접속(기본 켬)
    account: bool,
    /// 원격으로 새 기기 들이기(방법 C, 기본 켬)
    link: bool,
    /// 직접 연결 설정(0.12.0 은 기본 꺼짐 — 실제로 켜지는지는 빌드·서버·허가증 조건도 본다)
    p2p: bool,
    /// 이 빌드에 직접 연결 기능이 들어 있나(Cargo 기능 `p2p`, 기본 빌드는 없음) — 없으면 화면이 설정을 숨긴다(§7-8)
    p2p_build: bool,
    /// 원격 활동 알림: "1" · "0" · null(기본 — 계정 기기가 답 이상이면 켬)
    notify: Option<String>,
    /// QR 기기에도 전권·확인 불가 세션 PC 확인
    qr_perm_confirm: bool,
    /// 지금 중계 연결이 이 PC 의 환경으로 묶였나(서버 `ready.env` == 로컬 환경 id) — 화면의 "왜 서버 경유인가" 한 줄용(판정은 `p2p_enabled`)
    env_bound: bool,
    /// 서버가 직접 연결을 막지 않았나(`ready.p2p` — 킬 스위치는 낮추기 전용). 화면 안내용
    p2p_server: bool,
}

/// 방법 C 의 묶인 제안(원격 승인 대기) — 화면 표시용. 비밀(`s`)·새 기기 키는 싣지 않는다
#[derive(Serialize)]
pub struct BoundView {
    /// 취소할 때 쓰는 번호(hex — mode 0x01 의 pid 자리 값, 비밀 아님)
    id: String,
    /// 표준화된 이름(새 기기가 알린 값)
    name: String,
    /// 승인한 기기가 알린 종류(힌트 — 글로만)
    kind_hint: Option<relay::grants::Kind>,
    want_reply: bool,
    /// 들이는 기기(기기 관리 권한 기기) 이름 — 해제됐으면 null
    by_name: Option<String>,
    expires_in: u64,
}

#[derive(Serialize)]
pub struct RelayStatus {
    enabled: bool,
    env: String,
    host: String,
    status: relay::Status,
    devices: Vec<relay::Device>,
    offer: Option<OfferView>,
    pending: Option<PendingView>,
    /// QR 기기를 계정 기기로 바꾸는 허용 대기(0.12.0)
    claim: Option<relay::approve::ClaimView>,
    /// 허용 창을 한 시간에 10번 넘게 열어 자동 거절 중
    windows_blocked: bool,
    /// 이 PC 가 계정에 등록됐나(코드·계정 기기 기능)
    account_env: bool,
    /// 원격 승인(방법 C) 대기 — PC 전체 3개까지, 120초
    bound: Vec<BoundView>,
    remote: RemoteSwitches,
    push: bool,
    paused: bool,
    confirm: bool,
    bg_resume: bool,
    /// 음성 대화 받아쓰기 받기 · 다음 요청에 자동으로 붙이기 · 저장된 노트 수(0.13.0)
    voice: bool,
    voice_auto: bool,
    voice_notes: i64,
    pending_confirm: i64,
    replies: Vec<ReplyRow>,
    mcp_add_command: String,
    start_command: String,
    /// 채널 등록이 사라진 실행 파일을 가리킨다(앱 폴더 이름·설치 폴더가 바뀜 — 개명 이행 M3). 다시 등록할 명령
    channel_stale: Option<crate::rename::ChannelStale>,
}

type Relay<'a> = State<'a, std::sync::Arc<relay::Shared>>;

#[tauri::command]
pub fn relay_status(state: State<AppState>, shared: Relay) -> R<RelayStatus> {
    let conn = state.conn.lock().map_err(e)?;
    relay_status_on(&conn, &shared)
}

pub fn relay_status_on(conn: &Connection, shared: &relay::Shared) -> R<RelayStatus> {
    let flag = |k: &str| db::get_meta(conn, k).as_deref() == Some("1");
    let env = relay::env_of(conn);
    let (mcp_add_command, start_command) = crate::deliver::setup_commands();
    let offer = {
        let o = shared.offer.lock().map_err(e)?;
        o.as_ref()
            .filter(|o| !o.used && o.expires > std::time::Instant::now())
            .map(|o| OfferView {
                uri: o.uri.clone(),
                svg: relay::qr_svg(&o.uri).unwrap_or_default(),
                expires_in: o.expires.saturating_duration_since(std::time::Instant::now()).as_secs(),
                code: o.code.as_deref().map(relay::approve::display_code),
                attempts: o.attempts,
            })
    };
    let ctx = shared.pair_ctx.lock().map_err(e)?.clone();
    let pending = shared
        .pending
        .lock()
        .map_err(e)?
        .as_ref()
        .filter(|p| p.decision.is_none())
        .map(|p| PendingView {
            name: p.name.clone(),
            sas: p.sas.clone(),
            waited_sec: p.requested.elapsed().as_secs(),
            ctx: ctx.filter(|c| c.sas == p.sas),
        });
    let now = std::time::Instant::now();
    let switch = |k: &str| relay::grants::switch_on(conn, k);
    let (env_bound, p2p_server) = shared.net.lock().map(|n| (n.server.env_bound, n.server.p2p_ok)).unwrap_or((false, false));
    let bound = shared
        .bound
        .lock()
        .map_err(e)?
        .iter()
        .filter(|b| b.expires > now)
        .map(|b| BoundView {
            id: relay::hex(&b.id),
            name: b.name.clone(),
            kind_hint: b.kind_hint,
            want_reply: b.want_reply,
            by_name: relay::grants::load(conn, &b.by).map(|g| g.name),
            expires_in: b.expires.saturating_duration_since(now).as_secs(),
        })
        .collect();
    Ok(RelayStatus {
        enabled: relay::enabled(conn),
        host: relay::host(&env).to_string(),
        env,
        status: shared.status.lock().map_err(e)?.clone(),
        devices: with_live_paths(relay::devices(conn), shared),
        offer,
        pending,
        claim: relay::approve::claim_view(shared, now),
        windows_blocked: shared.windows.lock().map(|w| w.blocked(now)).unwrap_or(false),
        account_env: relay::approve::account_env(conn).is_some(),
        bound,
        remote: RemoteSwitches {
            account: switch(relay::grants::ACCOUNT_SWITCH),
            link: switch(relay::grants::LINK_SWITCH),
            p2p: relay::grants::p2p_switch_on(conn),
            p2p_build: cfg!(feature = "p2p"),
            notify: db::get_meta(conn, relay::grants::NOTIFY_SETTING),
            qr_perm_confirm: db::get_meta(conn, relay::grants::QR_PERM_CONFIRM).as_deref() == Some("1"),
            env_bound,
            p2p_server,
        },
        push: relay::push_enabled(conn),
        paused: flag("conoti.paused"),
        confirm: flag("conoti.confirm"),
        bg_resume: flag("conoti.bg_resume"),
        voice: crate::voice::accepting(conn),
        voice_auto: crate::voice::auto(conn),
        voice_notes: crate::voice::summary(conn).notes,
        pending_confirm: conn.query_row("SELECT COUNT(*) FROM conoti_reply WHERE state = 'confirm'", [], |r| r.get(0)).unwrap_or(0),
        replies: reply_rows(conn, "r.device IS NOT NULL", &[])?,
        mcp_add_command,
        channel_stale: crate::rename::channel_check_cached(),
        start_command,
    })
}

/// 기기 목록에 지금 경로(전송 쪽 메모리 — `relay_paths`)를 얹는다: 연결 중이면 relay·direct·lan, 아니면 None(마지막 경로는 `path`)
fn with_live_paths(mut devs: Vec<relay::Device>, shared: &relay::Shared) -> Vec<relay::Device> {
    let live = shared.paths();
    for d in devs.iter_mut() {
        d.live_path = live.iter().find(|p| p.pid == d.pid && p.path != "offline").map(|p| p.path.clone());
    }
    devs
}

/// 폰 연결 설정. enabled·env 는 중계 연결을 다시 맺는다.
#[tauri::command]
pub fn relay_set(state: State<AppState>, shared: Relay, key: String, value: String) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    let meta_key = relay_setting_key(&key, &value)?;
    if value.is_empty() {
        conn.execute("DELETE FROM meta WHERE key = ?1", params![meta_key]).map_err(e)?;
    } else {
        db::set_meta(&conn, meta_key, &value).map_err(e)?;
    }
    if key == "account" && value == "0" {
        // 계정 기기 접속을 껐다 — 열린 통로를 닫는다(QR 기기는 그대로)
        let held: Vec<String> = relay::grants::load_all(&conn).into_iter().filter(|g| g.origin == relay::grants::Origin::Account).map(|g| g.pid).collect();
        shared.dropped.lock().map_err(e)?.extend(held);
    }
    if key == "enabled" || key == "env" {
        *shared.offer.lock().map_err(e)? = None;
        shared.kick.store(true, Ordering::SeqCst);
    }
    if key == "voice_auto" && value == "0" {
        // 자동으로 붙이기를 껐다 — 아직 붙지 않은 노트도 붙이지 않는다(카드에서 하나씩 다시 붙일 수 있다)
        crate::voice::skip_pending(&conn);
    }
    shared.bump_changed();
    Ok(())
}

/// 폰 연결 설정 이름·값 검사 → 저장할 meta 키. 서버(`env`)는 이 빌드가 붙을 수 있는 값만 — 운영 빌드는 `prod` 하나(개발 서버 거절, `relay::env_allowed`)
pub(crate) fn relay_setting_key(key: &str, value: &str) -> R<&'static str> {
    let bit = value == "0" || value == "1";
    if key == "env" && !relay::env_allowed(value) {
        return Err(if relay::DEV_SERVER_BUILD { format!("허용 범위를 벗어난 값: env={value}") } else { "이 빌드는 운영 서버에만 연결합니다".into() });
    }
    let (meta_key, ok) = match key {
        "enabled" => ("relay.enabled", bit),
        "env" => ("relay.env", true),
        "push" => ("relay.push", bit),
        "paused" => ("conoti.paused", bit),
        "confirm" => ("conoti.confirm", bit),
        "bg_resume" => ("conoti.bg_resume", bit),
        // 0.13.0 음성 대화 받아쓰기(voice.rs) — 받기(끄면 `voice1` 을 알리지 않음) · 끝난 대화를 다음 요청에 자동으로 붙이기(없으면 켬)
        "voice" => (crate::voice::ACCEPT_KEY, bit),
        "voice_auto" => (crate::voice::AUTO_KEY, bit),
        // 0.12.0 환경 쪽 스위치(설계 §5-7) — 계정 기기 접속 · 원격으로 새 기기 들이기 · 직접 연결 · 원격 활동 알림(빈 값 = 기본) · QR 기기 전권 세션 PC 확인
        "account" => (relay::grants::ACCOUNT_SWITCH, bit),
        "link" => (relay::grants::LINK_SWITCH, bit),
        "p2p" => (relay::grants::P2P_SWITCH, bit),
        "notify" => (relay::grants::NOTIFY_SETTING, bit || value.is_empty()),
        "qr_perm_confirm" => (relay::grants::QR_PERM_CONFIRM, bit),
        _ => return Err(format!("알 수 없는 설정: {key}")),
    };
    if !ok {
        return Err(format!("허용 범위를 벗어난 값: {key}={value}"));
    }
    Ok(meta_key)
}

#[cfg(test)]
mod relay_setting_tests {
    use super::relay_setting_key;
    use super::{db, enable_for_offer, relay, Ordering};

    /// 운영 빌드 규칙: 운영 빌드의 설정 저장은 개발 서버를 거절한다(화면을 거치지 않은 호출도)
    #[cfg(not(feature = "dev-server"))]
    #[test]
    fn release_build_refuses_dev_server_setting() {
        assert_eq!(relay_setting_key("env", "prod"), Ok("relay.env"));
        for bad in ["dev", "DEV", " dev", "staging", ""] {
            let err = relay_setting_key("env", bad).unwrap_err();
            assert!(err.contains("운영 서버에만"), "{bad}: {err}");
            assert!(!err.contains("dev."), "오류에 개발 서버 주소가 없다: {err}");
        }
        // 다른 설정은 그대로
        assert_eq!(relay_setting_key("enabled", "1"), Ok("relay.enabled"));
        assert!(relay_setting_key("enabled", "2").is_err());
        assert!(relay_setting_key("nope", "1").is_err());
    }

    /// 오프라인 스위치가 켜져 있으면 QR 만들기가 폰 연결을 켜지 않는다(설정·깨우기 그대로) · 꺼져 있으면 지금처럼 켠다
    #[test]
    fn offline_switch_offer_does_not_turn_relay_on() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        let shared = relay::Shared::new();
        {
            let _off = crate::net_gate::force(true);
            assert_eq!(enable_for_offer(&c, &shared).unwrap_err(), crate::net_gate::NOTE);
            assert!(!relay::enabled(&c), "켜지 않는다");
            assert!(!shared.kick.load(Ordering::SeqCst), "연결 스레드를 깨우지 않는다");
        }
        let _on = crate::net_gate::force(false);
        enable_for_offer(&c, &shared).unwrap();
        assert!(relay::enabled(&c) && shared.kick.load(Ordering::SeqCst), "스위치가 꺼져 있으면 지금처럼 켠다");
    }

    /// 내부 시험 빌드는 지금처럼 운영·개발 둘 다
    #[cfg(feature = "dev-server")]
    #[test]
    fn dev_server_build_accepts_both_servers() {
        assert_eq!(relay_setting_key("env", "prod"), Ok("relay.env"));
        assert_eq!(relay_setting_key("env", "dev"), Ok("relay.env"));
        assert!(relay_setting_key("env", "staging").is_err());
    }
}

/// QR 을 만들기 전에 폰 연결을 켠다(꺼져 있으면). 오프라인 스위치가 켜져 있으면 켜지 않고(설정 그대로) 고정 문구로 끝난다 —
/// 중계에 붙지 못하는 QR 은 쓸 수 없다
fn enable_for_offer(conn: &rusqlite::Connection, shared: &relay::Shared) -> R<()> {
    crate::net_gate::check()?;
    if !relay::enabled(conn) {
        db::set_meta(conn, "relay.enabled", "1").map_err(e)?;
        shared.kick.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// 페어링 QR 을 만든다(5분 · 한 번만). 폰 연결이 꺼져 있으면 켠다.
#[tauri::command]
pub async fn relay_new_offer(app: tauri::AppHandle) -> R<OfferView> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<std::sync::Arc<relay::Shared>>();
        let state = app.state::<AppState>();
        let env = {
            let conn = state.conn.lock().map_err(e)?;
            enable_for_offer(&conn, &shared)?;
            relay::env_of(&conn)
        };
        let id = shared.identity()?; // 처음이면 새로 만든다
        // 계정에 등록한 PC 는 12자 코드로 만든 제안(QR·코드가 같은 제안 — 방법 A·B), 단독 PC 는 지금처럼
        let eid = {
            let conn = state.conn.lock().map_err(e)?;
            relay::approve::account_env(&conn)
        };
        let uri = relay::new_offer_with(&shared, &env, &id, eid.as_deref());
        let code = shared.offer.lock().map_err(e)?.as_ref().and_then(|o| o.code.as_deref().map(relay::approve::display_code));
        Ok(OfferView { svg: relay::qr_svg(&uri)?, uri, expires_in: relay::OFFER_TTL.as_secs(), code, attempts: 0 })
    })
    .await
    .map_err(e)?
}

#[tauri::command]
pub fn relay_cancel_offer(shared: Relay) -> R<()> {
    *shared.offer.lock().map_err(e)? = None;
    Ok(())
}

/// 원격 승인(방법 C) 대기 하나를 PC 앞 사람이 거둔다 — 그 제안으로는 더 들어오지 못한다(낮추기만, 없으면 아무 일도 없다)
#[tauri::command]
pub fn relay_cancel_bound(shared: Relay, id: String) -> R<()> {
    let Some(want) = relay::unhex(&id).filter(|v| v.len() == 16) else { return Err("번호 형식 오류".into()) };
    shared.bound.lock().map_err(e)?.retain(|b| b.id[..] != want[..]);
    Ok(())
}

/// 새 기기 연결 요청에 답한다(PC 허용 창). `level` = 고른 단계(기본 view) · `kind` = 사람이 **고른** 종류(미리 선택 없음 —
/// 허용하려면 반드시 고른다). 옛 화면이 보내는 `can_reply` 는 무시한다(새 페어링은 단계로만).
#[tauri::command]
pub fn relay_decide_pair(shared: Relay, approve: bool, sas: String, level: Option<String>, kind: Option<String>) -> R<()> {
    let level = match level.as_deref() {
        None => relay::grants::Level::View,
        Some(l) => relay::grants::Level::parse(l).ok_or("단계 형식 오류")?,
    };
    decide_pair_on(&shared, approve, level, relay::grants::Kind::chosen(kind.as_deref()), &sas)
}

/// 허용·거절은 **화면에 보여 준 그 요청**(확인 코드)에만 적용한다. 창이 떠 있는 사이 요청이 바뀌었으면
/// 사용자가 코드를 본 적 없는 기기를 허용하게 되므로 거부한다(2026-09-24 보안 점검).
/// 허용은 종류(폰·웹·데스크톱)를 사람이 고른 뒤에만 된다(0.12.0 — 기기·서버가 알린 값으로 미리 고르지 않는다).
/// 연결 스레드가 읽는 옛 결정 튜플(`pending.decision` = (허용, 답 허용))의 둘째 값은 늘 거짓으로 둔다 — 단계·종류는 `pair_grant` 로
/// 넘기고, 연결 스레드가 그것을 아직 읽지 않는 판에서도 새 기기는 보기만으로 들어온다(가장 안전한 쪽).
pub fn decide_pair_on(shared: &relay::Shared, approve: bool, level: relay::grants::Level, kind: Option<relay::grants::Kind>, sas: &str) -> R<()> {
    if approve && kind.is_none() {
        return Err("이 기기의 종류(폰·웹·데스크톱)를 고른 뒤에 허용하세요".into());
    }
    let mut p = shared.pending.lock().map_err(e)?;
    match p.as_mut() {
        Some(pd) if pd.decision.is_none() && pd.sas == sas => {
            *shared.pair_grant.lock().map_err(e)? = approve.then(|| relay::grants::PairGrant { sas: sas.to_string(), level, kind });
            pd.decision = Some((approve, false));
            Ok(())
        }
        Some(pd) if pd.decision.is_none() => Err("연결 요청이 바뀌었습니다 — 새 확인 코드를 보고 다시 결정하세요".into()),
        _ => Err("기다리는 연결 요청이 없습니다".into()),
    }
}

/// PC 에서 기기 해제. `cascade` = 이 기기가 원격 승인으로 들인 기기도 함께(화면 기본 예 — 없으면 예)
#[tauri::command]
pub async fn relay_remove_device(app: tauri::AppHandle, pid: String, cascade: Option<bool>) -> R<Vec<String>> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<std::sync::Arc<relay::Shared>>();
        let conn = db::open(&paths::db_path()).map_err(e)?;
        let gone = relay::grants::pc_remove(&conn, &shared, &pid, cascade.unwrap_or(true))?;
        shared.bump_changed();
        Ok(gone)
    })
    .await
    .map_err(e)?
}

/// PC 앞 사람의 권한 바꾸기 뒤 공통: 낮췄으면 직접 통로를 닫게 적고, 폰들에 바뀜을 알린다
fn after_pc_change(shared: &relay::Shared, before: relay::grants::Flags, after: &relay::grants::Grant) {
    // 켜져 있던 것 하나라도 꺼졌으면(낮추기) 그 기기의 직접 통로를 닫게 적는다(R6)
    if !before.within(after.stored) {
        shared.note_demoted(std::slice::from_ref(&after.pid));
    }
    shared.bump_changed();
}

fn stored_flags(conn: &Connection, pid: &str) -> R<relay::grants::Flags> {
    relay::grants::load(conn, pid).map(|g| g.stored).ok_or_else(|| "그런 기기가 없습니다".into())
}

/// 기기 단계를 정한다(PC 사람만 — 올리기의 유일한 길). 올리려면 종류가 확정돼 있거나 `kind` 를 함께 고른다
#[tauri::command]
pub fn relay_set_device_level(state: State<AppState>, shared: Relay, pid: String, level: String, kind: Option<String>) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    let level = relay::grants::Level::parse(&level).ok_or("단계 형식 오류")?;
    let before = stored_flags(&conn, &pid)?;
    let g = relay::grants::pc_set_level(&conn, &pid, level, relay::grants::Kind::chosen(kind.as_deref()))?;
    after_pc_change(&shared, before, &g);
    Ok(())
}

/// 기기 종류를 확정한다(사람이 고른 값만)
#[tauri::command]
pub fn relay_confirm_kind(state: State<AppState>, shared: Relay, pid: String, kind: String) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    let k = relay::grants::Kind::chosen(Some(&kind)).ok_or("폰 · 웹 · 데스크톱 중 하나를 고르세요")?;
    relay::grants::pc_confirm_kind(&conn, &pid, k)?;
    shared.bump_changed();
    Ok(())
}

/// 기기 관리 권한을 주거나 뺀다 — 주기는 화면이 두 번 확인(경고 포함)한 뒤 `confirmed=true` 로
#[tauri::command]
pub fn relay_set_device_approve(state: State<AppState>, shared: Relay, pid: String, on: bool, confirmed: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    relay::grants::pc_set_approve(&conn, &pid, on, confirmed)?;
    if !on {
        shared.note_demoted(std::slice::from_ref(&pid));
    }
    shared.bump_changed();
    Ok(())
}

/// 0.14.0 기기 관리 권한의 넓어진 뜻 — [확인했습니다]
#[tauri::command]
pub fn relay_ack_approve_widen(state: State<AppState>) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    relay::grants::widen_ack(&conn);
    Ok(())
}

/// 계정 기기의 "전권 세션 바로 전달"
#[tauri::command]
pub fn relay_set_device_bypass(state: State<AppState>, shared: Relay, pid: String, on: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    relay::grants::pc_set_bypass_direct(&conn, &pid, on)?;
    shared.bump_changed();
    Ok(())
}

/// 서버 보류 풀기(PC 사람만)
#[tauri::command]
pub fn relay_clear_hold(state: State<AppState>, shared: Relay, pid: String) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    relay::grants::pc_clear_hold(&conn, &pid)?;
    shared.bump_changed();
    Ok(())
}

/// 원격 승인 기기의 "답하기 요청" — 허용(답 보내기, 종류 확정 필요) · 무시
#[tauri::command]
pub fn relay_decide_reply_request(state: State<AppState>, shared: Relay, pid: String, approve: bool, kind: Option<String>) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    relay::grants::pc_decide_reply_request(&conn, &pid, approve, relay::grants::Kind::chosen(kind.as_deref()))?;
    shared.bump_changed();
    Ok(())
}

/// QR 기기 → 계정 기기 허용 창의 결정(종류는 사람이 골라야 허용된다)
#[tauri::command]
pub fn relay_decide_claim(state: State<AppState>, shared: Relay, pid: String, approve: bool, level: String, kind: Option<String>) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    let level = relay::grants::Level::parse(&level).ok_or("단계 형식 오류")?;
    relay::approve::decide_claim(&conn, &shared, &pid, approve, level, relay::grants::Kind::chosen(kind.as_deref()), std::time::Instant::now(), chrono::Utc::now())
}

/// 세 열을 하나씩 바꾸는 0.10.x 화면 명령 — 단계와 같은 규칙(켜기 = 올리기는 종류 확정 뒤 · 보류 중엔 안 됨)
fn set_flag_on(conn: &Connection, shared: &relay::Shared, pid: &str, which: &str, on: bool) -> R<()> {
    let before = stored_flags(conn, pid)?;
    let g = relay::grants::pc_set_flag(conn, pid, which, on)?;
    after_pc_change(shared, before, &g);
    Ok(())
}

/// 이 기기가 폰에서 세션을 관리(보관함 보기·보관·고정·기록에서 지우기)할 수 있는지
#[tauri::command]
pub fn relay_set_device_manage(state: State<AppState>, shared: Relay, pid: String, can_manage: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    set_flag_on(&conn, &shared, &pid, "manage", can_manage)
}

/// 이 기기가 폰에서 예약 전송을 만들고·고치고·취소하고·처리할 수 있는지(기본 끔)
#[tauri::command]
pub fn relay_set_device_schedule(state: State<AppState>, shared: Relay, pid: String, can_schedule: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    set_flag_on(&conn, &shared, &pid, "schedule", can_schedule)
}

#[tauri::command]
pub fn relay_set_device_reply(state: State<AppState>, shared: Relay, pid: String, can_reply: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    set_flag_on(&conn, &shared, &pid, "reply", can_reply)
}

/// 세션별 폰 답: 0 받음(기본) · 1 막음
#[tauri::command]
pub fn conoti_set_session_mode(state: State<AppState>, shared: Relay, session_id: String, mode: i64) -> R<()> {
    if !(0..=1).contains(&mode) {
        return Err("mode 는 0·1".into());
    }
    let conn = state.conn.lock().map_err(e)?;
    conn.execute(
        "INSERT INTO conoti_session (session_id, mode, enabled_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(session_id) DO UPDATE SET mode = excluded.mode",
        params![session_id, mode, time::now_iso()],
    )
    .map_err(e)?;
    shared.bump_changed();
    Ok(())
}

/// 데스크톱 확인 모드에서 폰 답을 전달하거나 거절한다.
#[tauri::command]
pub fn conoti_decide(state: State<AppState>, shared: Relay, reply_id: String, approve: bool) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    crate::conoti::decide(&conn, &reply_id, approve)?;
    shared.bump_changed();
    Ok(())
}

#[tauri::command]
pub fn conoti_pending(state: State<AppState>, session_id: String) -> R<Vec<ReplyRow>> {
    let conn = state.conn.lock().map_err(e)?;
    reply_rows(&conn, "r.state = 'confirm' AND r.session_id = ?1", &[&session_id])
}

// ── 입력창: 세션에 말 보내기 · 새 작업 ─────────────────────────────────────────

/// 입력창에서 보낸 말. 기록만 하고 실제 전달은 폰 답과 같은 전달 스레드가 한다(채널 → 이어서 실행, 일하는 중이면 대기).
#[tauri::command]
pub fn send_message(
    state: State<AppState>,
    session_id: String,
    text: String,
    atts: Option<Vec<String>>,
    quote_turn: Option<i64>,
    quote_part: Option<String>,
) -> R<Value> {
    let conn = state.conn.lock().map_err(e)?;
    let quote = quote_turn.zip(quote_part.as_deref());
    let r = crate::conoti::accept_desktop(&conn, &session_id, &text, &atts.unwrap_or_default(), quote)?;
    state.kick.store(true, Ordering::SeqCst);
    Ok(r)
}

/// 아직 요청으로 잡히지 않은 보낸 말(데스크톱·폰)
#[tauri::command]
pub fn session_outbox(state: State<AppState>, session_id: String) -> R<Vec<Value>> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(crate::conoti::outbox_for(&conn, &session_id))
}

#[tauri::command]
pub fn cancel_message(state: State<AppState>, reply_id: String) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    crate::conoti::cancel_desktop(&conn, &reply_id)
}

/// 새 작업 폴더 후보: 최근 세션의 작업 폴더(지금 있는 것만)
#[tauri::command]
pub fn recent_dirs(state: State<AppState>) -> R<Vec<String>> {
    let conn = state.conn.lock().map_err(e)?;
    let mut st = conn
        .prepare(
            "SELECT project_dir FROM session WHERE project_dir IS NOT NULL AND project_dir <> '' AND hidden = 0
              GROUP BY project_dir ORDER BY MAX(COALESCE(last_at, first_at, '')) DESC LIMIT 40",
        )
        .map_err(e)?;
    let dirs: Vec<String> = st.query_map([], |r| r.get::<_, String>(0)).map_err(e)?.flatten().collect();
    Ok(dirs.into_iter().filter(|d| !d.chars().any(char::is_control) && std::path::Path::new(d).is_dir()).take(15).collect())
}

#[tauri::command]
pub async fn pick_folder(app: tauri::AppHandle) -> R<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = app.dialog().file().blocking_pick_folder();
    Ok(picked.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[derive(Serialize)]
pub struct Started {
    short_id: String,
    session_id: Option<String>,
}

/// 새 작업: 고른 폴더에서 백그라운드 세션을 띄운다.
/// Claude Code(`agent = "claude"`, 기본) = 사용자의 기본 권한 설정 그대로 ·
/// Codex(`"codex"`) = `codex exec` — 설정에 샌드박스가 없으면 폴더 안 쓰기 허용(workspace-write), 승인은 묻지 않는다(never).
#[tauri::command]
pub async fn start_task(
    app: tauri::AppHandle,
    cwd: String,
    text: String,
    atts: Option<Vec<String>>,
    agent: Option<String>,
    ctl: Option<crate::session_ctl::Ov>,
) -> R<Started> {
    use tauri::Manager;
    let atts = atts.unwrap_or_default();
    let codex = match agent.as_deref() {
        None | Some("claude") => false,
        Some("codex") => true,
        Some(_) => return Err("알 수 없는 에이전트".into()),
    };
    // 세션 제어(0.14.0) — 새 작업에서 고른 모드·모델·effort(빈 칸 = 설정 그대로). 값은 그 에이전트의 목록·형식만
    let ctl = ctl.unwrap_or_default();
    let ctl_agent = if codex { crate::session_ctl::Agent::Codex } else { crate::session_ctl::Agent::Claude };
    for (f, v) in [("mode", &ctl.mode), ("model", &ctl.model), ("effort", &ctl.effort)] {
        if let Some(v) = v.as_deref().filter(|v| !crate::session_ctl::valid(ctl_agent, f, v)) {
            return Err(format!("이 에이전트에 쓸 수 없는 값입니다: {}", crate::text::clip(v, 40)));
        }
    }
    crate::conoti::check_body(&text, !atts.is_empty())?;
    let dir = std::path::PathBuf::from(cwd.trim());
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("폴더가 없습니다".into());
    }
    let block = {
        let state = app.state::<AppState>();
        let conn = state.conn.lock().map_err(e)?;
        crate::attach::check_desktop_ids(&conn, &atts)?;
        crate::attach::block(&conn, &atts)
    };
    let prompt = crate::attach::append_block(&crate::conoti::wrap_desk(&text), block);
    let name = crate::deliver::task_name(if text.trim().is_empty() { "이미지 보기" } else { &text });
    if codex {
        let images = crate::attach::block_paths(&prompt);
        let dir2 = dir.clone();
        let ctl2 = ctl.clone();
        let sid = tauri::async_runtime::spawn_blocking(move || crate::codex::start_with(&dir2, &prompt, &images, &ctl2)).await.map_err(e)??;
        crate::codex::remember(&sid);
        let state = app.state::<AppState>();
        {
            let conn = state.conn.lock().map_err(e)?;
            // 기록 파일을 읽기 전에도 목록에 이름과 함께 보이게(Codex exec 는 이름을 받지 않는다)
            conn.execute(
                "INSERT INTO session (id, project_dir, title, agent, first_at, last_at) VALUES (?1, ?2, ?3, 'codex', ?4, ?4)
                 ON CONFLICT(id) DO UPDATE SET title = COALESCE(session.title, excluded.title), agent = 'codex'",
                params![sid, dir.to_string_lossy(), name, crate::time::now_iso()],
            )
            .map_err(e)?;
            crate::conoti::record_started(&conn, Some(&sid), &text, "새 Codex 작업을 백그라운드로 시작", &atts)?;
            crate::session_ctl::remember_task(&conn, &sid, crate::session_ctl::Agent::Codex, &ctl, &crate::time::now_iso());
        }
        state.kick.store(true, Ordering::SeqCst);
        return Ok(Started { short_id: sid.chars().take(8).collect(), session_id: Some(sid) });
    }
    let ctl2 = ctl.clone();
    let (short, sid) = tauri::async_runtime::spawn_blocking(move || crate::deliver::start_session_with(&dir, &name, &prompt, &ctl2))
        .await
        .map_err(e)??;
    let state = app.state::<AppState>();
    {
        let conn = state.conn.lock().map_err(e)?;
        crate::conoti::record_started(&conn, sid.as_deref(), &text, "새 작업을 백그라운드로 시작", &atts)?;
        // 고른 값을 그 세션의 덮어쓰기로 — 다음 이어 실행이 같은 옵션을 붙여 `--bg` 복사본이 생기지 않게(세션 행이 아직 없어도 남긴다)
        if let Some(sid) = sid.as_deref() {
            crate::session_ctl::remember_task(&conn, sid, crate::session_ctl::Agent::Claude, &ctl, &crate::time::now_iso());
        }
    }
    state.kick.store(true, Ordering::SeqCst);
    Ok(Started { short_id: short, session_id: sid })
}

// ── 이미지 첨부 ──────────────────────────────────────────────────────────────

/// 입력창에 붙인 이미지 한 장(원본 바이트를 그대로 받는다 — base64 로 부풀리지 않게). 헤더 `x-name` = 파일 이름(URI 인코딩)
/// 풀기·줄이기·형식 바꾸기(최대 수 초)는 DB 잠금 밖에서 — 그동안 화면·수집이 멈추지 않게.
#[tauri::command]
pub async fn attachment_put(app: tauri::AppHandle, request: tauri::ipc::Request<'_>) -> R<crate::attach::Meta> {
    use tauri::Manager;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("이미지 바이트가 아닙니다".into());
    };
    let bytes = bytes.clone();
    let name = request
        .headers()
        .get("x-name")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode);
    let prepared = tauri::async_runtime::spawn_blocking(move || crate::attach::prepare(bytes, name.as_deref(), "desktop"))
        .await
        .map_err(e)??;
    let state = app.state::<AppState>();
    let conn = state.conn.lock().map_err(e)?;
    crate::attach::commit(&conn, prepared)
}

/// `encodeURIComponent` 로 보낸 파일 이름 되돌리기(깨진 조각은 글자 그대로)
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 화면에 그릴 바이트 — `thumb` · `view` · `orig`
#[tauri::command]
pub fn attachment_get(state: State<AppState>, id: String, size: String) -> R<tauri::ipc::Response> {
    let conn = state.conn.lock().map_err(e)?;
    let (bytes, _mime) = crate::attach::read(&conn, &id, &size)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn attachment_meta(state: State<AppState>, ids: Vec<String>) -> R<Vec<crate::attach::Meta>> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(crate::attach::metas(&conn, &ids.into_iter().take(200).collect::<Vec<_>>()))
}

/// Finder(탐색기)에서 파일 위치 열기
#[tauri::command]
pub fn attachment_reveal(state: State<AppState>, id: String) -> R<()> {
    let path = {
        let conn = state.conn.lock().map_err(e)?;
        crate::attach::path_of(&conn, &id).ok_or("이미지 파일이 없습니다")?
    };
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(&path)).spawn();
    r.map(|_| ()).map_err(e)
}

// ── 기록 보관함 ──────────────────────────────────────────────────────────────

#[tauri::command]
pub fn archive_turns(state: State<AppState>, query: String, before: Option<String>, limit: Option<i64>, tags: Option<crate::tags::TagFilter>) -> R<crate::archive::Page<crate::archive::TurnHit>> {
    let conn = state.conn.lock().map_err(e)?;
    crate::archive::search_turns_tagged(&conn, &query, before.as_deref(), limit.unwrap_or(40), tags.as_ref())
}

#[tauri::command]
pub fn archive_messages(
    state: State<AppState>,
    query: String,
    device: String,
    images_only: bool,
    before: Option<String>,
    limit: Option<i64>,
) -> R<crate::archive::Page<crate::archive::Message>> {
    if !matches!(device.as_str(), "all" | "desktop" | "phone") {
        return Err("device".into());
    }
    let conn = state.conn.lock().map_err(e)?;
    crate::archive::messages(&conn, &query, &device, images_only, before.as_deref(), limit.unwrap_or(60))
}

#[tauri::command]
pub fn archive_images(state: State<AppState>, query: String, before: Option<String>, limit: Option<i64>) -> R<crate::archive::Page<crate::archive::Image>> {
    let conn = state.conn.lock().map_err(e)?;
    crate::archive::images(&conn, &query, before.as_deref(), limit.unwrap_or(120))
}

#[tauri::command]
pub fn archive_stats(state: State<AppState>) -> R<crate::archive::Stats> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(crate::archive::stats(&conn))
}

#[tauri::command]
pub fn archive_delete_messages(state: State<AppState>, rids: Vec<String>) -> R<usize> {
    let conn = state.conn.lock().map_err(e)?;
    let n = crate::archive::delete_messages(&conn, &rids)?;
    state.kick.store(true, Ordering::SeqCst);
    Ok(n)
}

#[tauri::command]
pub fn archive_delete_images(state: State<AppState>, ids: Vec<String>) -> R<usize> {
    let conn = state.conn.lock().map_err(e)?;
    crate::archive::delete_images(&conn, &ids)
}

#[tauri::command]
pub fn archive_sessions(
    state: State<AppState>,
    query: String,
    scope: String,
    short: bool,
    idle_days: Option<i64>,
    offset: Option<i64>,
) -> R<crate::archive::Page<crate::archive::SessionRow>> {
    if !matches!(scope.as_str(), "all" | "visible" | "archived") {
        return Err("scope".into());
    }
    let conn = state.conn.lock().map_err(e)?;
    crate::archive::sessions(&conn, &query, &scope, short, idle_days, offset.unwrap_or(0), 200)
}

#[tauri::command]
pub fn archive_set_archived(app: tauri::AppHandle, state: State<AppState>, ids: Vec<String>, archived: bool) -> R<usize> {
    let n = {
        let conn = state.conn.lock().map_err(e)?;
        crate::archive::set_archived(&conn, &ids, archived)?
    };
    crate::sessions_changed(&app, ids);
    Ok(n)
}

/// 정리 제안대로 한 번에 보관 — `kind`: short(요청 1개 이하) | idle(30일 넘게 조용함). 보관한 세션 수.
#[tauri::command]
pub fn archive_tidy(app: tauri::AppHandle, state: State<AppState>, kind: String) -> R<usize> {
    let (ids, n) = {
        let conn = state.conn.lock().map_err(e)?;
        let ids = match kind.as_str() {
            "short" => crate::archive::tidy_candidates(&conn, true, None)?,
            "idle" => crate::archive::tidy_candidates(&conn, false, Some(crate::archive::TIDY_IDLE_DAYS))?,
            _ => return Err("kind".into()),
        };
        let n = crate::archive::set_archived(&conn, &ids, true)?;
        (ids, n)
    };
    crate::sessions_changed(&app, ids);
    Ok(n)
}

#[tauri::command]
pub fn archive_delete_sessions(app: tauri::AppHandle, state: State<AppState>, ids: Vec<String>) -> R<crate::archive::Deleted> {
    let out = {
        let conn = state.conn.lock().map_err(e)?;
        crate::archive::delete_sessions(&conn, &ids)?
    };
    crate::sessions_changed(&app, out.deleted.clone());
    Ok(out)
}

#[cfg(test)]
mod pair_decision_tests {
    #[test]
    fn decision_applies_only_to_the_shown_request() {
        use crate::relay::grants::{Kind, Level, PairGrant};
        let shared = crate::relay::Shared::new();
        assert!(super::decide_pair_on(&shared, true, Level::Reply, Some(Kind::Phone), "123 456").is_err(), "요청 없음");
        *shared.pending.lock().unwrap() = Some(crate::relay::Pending {
            name: "폰".into(),
            sas: "111 222".into(),
            ch: 1,
            requested: std::time::Instant::now(),
            decision: None,
        });
        // 창에 떠 있던 코드와 다르면(그사이 요청이 바뀜) 거부
        assert!(super::decide_pair_on(&shared, true, Level::Reply, Some(Kind::Phone), "123 456").is_err());
        assert!(shared.pending.lock().unwrap().as_ref().unwrap().decision.is_none());
        // 종류를 고르지 않으면 허용이 안 된다(힌트로 미리 고르지 않는다 — 고르기 전엔 [허용] 비활성)
        assert!(super::decide_pair_on(&shared, true, Level::View, None, "111 222").is_err());
        assert!(shared.pending.lock().unwrap().as_ref().unwrap().decision.is_none());
        super::decide_pair_on(&shared, true, Level::Reply, Some(Kind::Phone), "111 222").unwrap();
        // 옛 결정 튜플의 "답 허용"은 늘 거짓 — 단계·종류는 따로(연결 스레드가 읽기 전 판에서도 새 기기는 보기만)
        assert_eq!(shared.pending.lock().unwrap().as_ref().unwrap().decision, Some((true, false)));
        assert_eq!(*shared.pair_grant.lock().unwrap(), Some(PairGrant { sas: "111 222".into(), level: Level::Reply, kind: Some(Kind::Phone) }));
    }

    #[test]
    fn denying_needs_no_kind_and_leaves_no_grant() {
        use crate::relay::grants::Level;
        let shared = crate::relay::Shared::new();
        *shared.pending.lock().unwrap() =
            Some(crate::relay::Pending { name: "폰".into(), sas: "111 222".into(), ch: 1, requested: std::time::Instant::now(), decision: None });
        super::decide_pair_on(&shared, false, Level::Manage, None, "111 222").unwrap();
        assert_eq!(shared.pending.lock().unwrap().as_ref().unwrap().decision, Some((false, false)));
        assert!(shared.pair_grant.lock().unwrap().is_none());
    }
}

#[cfg(test)]
mod relay_status_tests {
    /// 설정 화면의 폰 연결 칸이 부르는 조회를 실제 DB 복사본으로: AI_INBOX_SIM_DB=<복사본> cargo test relay_status_on_real_db -- --ignored --nocapture
    #[test]
    #[ignore]
    fn relay_status_on_real_db() {
        let path = std::env::var("AI_INBOX_SIM_DB").expect("AI_INBOX_SIM_DB");
        let conn = crate::db::open(std::path::Path::new(&path)).unwrap();
        crate::db::migrate(&conn).unwrap();
        let shared = crate::relay::Shared::new();
        let st = super::relay_status_on(&conn, &shared).expect("relay_status 실패");
        println!("{}", serde_json::to_string(&st).unwrap().chars().take(400).collect::<String>());
    }
}

// ── 새 버전 ──────────────────────────────────────────────────────────────────

// ── /clear 로 끝난 대화 ──────────────────────────────────────────────────────

/// 끝난 대화의 처리를 고른다 — keep(이력으로 보관) · purge(삭제 예약) · ask(보류). 바뀐 세션 수
#[tauri::command]
pub fn clear_decide(app: tauri::AppHandle, state: State<AppState>, ids: Vec<String>, decision: String) -> R<usize> {
    if ids.len() > 500 {
        return Err("한 번에 500개까지만 고를 수 있습니다".into());
    }
    let n = {
        let conn = state.conn.lock().map_err(e)?;
        crate::lifecycle::decide(&conn, &ids, &decision)?
    };
    crate::sessions_changed(&app, ids);
    Ok(n)
}

/// /clear 됐지만 아직 정하지 않은(결정 대기) 세션들 — 결정 창용
#[derive(Serialize)]
pub struct ClearRow {
    id: String,
    name: String,
    project_name: Option<String>,
    turns: i64,
    last_at: Option<String>,
    ended: crate::lifecycle::Ended,
}

/// `only_undecided`: true 면 아직 안내를 확인하지 않은 것만, false 면 삭제 예약·미정 전체(보관 제외)
#[tauri::command]
pub fn clear_list(state: State<AppState>, only_undecided: bool) -> R<Vec<ClearRow>> {
    let conn = state.conn.lock().map_err(e)?;
    let mut st = conn
        .prepare(
            "SELECT s.id, s.live_name, s.title, s.agent_name, s.project_dir,
                    (SELECT prompt_text FROM turn t WHERE t.session_id = s.id AND t.hidden = 0 ORDER BY seq LIMIT 1),
                    (SELECT COUNT(*) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0),
                    (SELECT MAX(COALESCE(ended_at, last_activity_at, prompt_at)) FROM turn t WHERE t.session_id = s.id AND t.hidden = 0),
                    s.cleared_at, s.clear_state, s.purge_at, s.clear_asked
               FROM session s
              WHERE s.cleared_at IS NOT NULL AND (?1 = 0 OR s.clear_asked = 0) AND (?1 = 1 OR COALESCE(s.clear_state,'') <> 'keep')
                AND EXISTS (SELECT 1 FROM turn t WHERE t.session_id = s.id AND t.hidden = 0)
              ORDER BY s.cleared_at DESC LIMIT 300",
        )
        .map_err(e)?;
    let rows = st
        .query_map(params![only_undecided as i64], |r| {
            let dir: Option<String> = r.get(4)?;
            let (name, _) = display_name(r.get(1)?, r.get(2)?, r.get(3)?, r.get(5)?, &dir);
            Ok(ClearRow {
                id: r.get(0)?,
                name,
                project_name: project_name(&dir),
                turns: r.get(6)?,
                last_at: r.get(7)?,
                ended: crate::lifecycle::ended_of(r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?).unwrap_or_default(),
            })
        })
        .map_err(e)?;
    Ok(rows.flatten().collect())
}

/// 안내를 확인만 하고 기본 처리를 그대로 두기 — 결정 대기에서 뺀다
#[tauri::command]
pub fn clear_ack(app: tauri::AppHandle, state: State<AppState>, ids: Vec<String>) -> R<()> {
    {
        let conn = state.conn.lock().map_err(e)?;
        for id in &ids {
            conn.execute("UPDATE session SET clear_asked = 1 WHERE id = ?1 AND cleared_at IS NOT NULL", params![id]).map_err(e)?;
        }
    }
    crate::sessions_changed(&app, ids);
    Ok(())
}

#[tauri::command]
pub fn clear_overview(state: State<AppState>) -> R<crate::lifecycle::Overview> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(crate::lifecycle::overview(&conn))
}

// ── 대화 이력 검색(채팅 모드) ──────────────────────────────────────────────────

#[tauri::command]
pub fn history_status(state: State<AppState>) -> R<crate::history::Status> {
    let conn = state.conn.lock().map_err(e)?;
    Ok(crate::history::status(&conn))
}

/// 설정 한 칸: enabled(0/1) · consent(0/1 — 대화 발췌가 고른 구독 서비스로 간다는 안내에 동의) · provider(auto|claude|codex) · model_claude · model_codex
#[tauri::command]
pub fn history_set(state: State<AppState>, key: String, value: String) -> R<()> {
    let conn = state.conn.lock().map_err(e)?;
    crate::history::set(&conn, &key, &value)
}

/// 설치·로그인된 구독 CLI(Claude Code · Codex)를 새로 감지한다 — CLI 를 몇 번 부르므로 1~2초 걸린다(앱 잠금을 잡지 않는다)
#[tauri::command]
pub async fn history_detect() -> R<crate::llm::Detection> {
    tauri::async_runtime::spawn_blocking(crate::llm::detect).await.map_err(e)
}

/// 이전 버전이 저장한 API 키 파일을 지운다(더는 쓰지 않는다)
#[tauri::command]
pub fn history_forget_key() -> R<()> {
    crate::history::forget_legacy_key()
}

#[tauri::command]
pub async fn history_ask(messages: Vec<crate::history::ChatMsg>, local_only: Option<bool>, tags: Option<crate::tags::TagFilter>) -> R<crate::history::Answer> {
    // 검색은 자기 DB 연결로, 네트워크를 기다리는 동안 앱 잠금을 잡지 않는다
    tauri::async_runtime::spawn_blocking(move || {
        let conn = db::open(&paths::db_path()).map_err(e)?;
        crate::history::ask(&conn, &messages, local_only.unwrap_or(false), tags.as_ref())
    })
    .await
    .map_err(e)?
}

#[tauri::command]
pub fn update_state(app: tauri::AppHandle) -> crate::update::UpdateState {
    crate::update::state(&app)
}

#[tauri::command]
pub fn update_ack(app: tauri::AppHandle) {
    crate::update::ack(&app)
}

#[tauri::command]
pub fn update_set_check(on: bool) {
    crate::update::set_check(on)
}

#[tauri::command]
pub fn update_skip(version: String) {
    crate::update::skip(&version)
}

#[tauri::command]
pub async fn update_check_now(app: tauri::AppHandle) -> R<Option<crate::update::Available>> {
    crate::update::check(&app).await
}

#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> R<()> {
    crate::update::install(&app).await
}

/// 디스크에 깔린 새 버전을 적용하려고 다시 시작
#[tauri::command]
pub fn app_restart(app: tauri::AppHandle) {
    app.restart()
}

#[cfg(test)]
mod perf_probe {
    use super::*;

    /// 매 틱·화면 새로고침마다 도는 쿼리의 비용 — 실제 DB 의 **복사본**으로만(수동 실행):
    /// `sqlite3 inbox.db ".backup /tmp/x.db"` 뒤 `AI_INBOX_DB_COPY=/tmp/x.db cargo test --release perf_hot_queries -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn perf_hot_queries() {
        let path = std::env::var("AI_INBOX_DB_COPY").expect("AI_INBOX_DB_COPY");
        assert!(!path.ends_with("/inbox.db") || !path.contains("com.yeojeonghun"), "실제 inbox.db 말고 복사본을 넘겨라");
        let c = Connection::open(path).unwrap();
        crate::db::migrate(&c).unwrap();
        let time = |name: &str, f: &mut dyn FnMut() -> usize| {
            let n = f();
            let t = std::time::Instant::now();
            for _ in 0..20 {
                f();
            }
            println!("{name:<28} {:>7.2}ms  ({n})", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        };
        time("counts_of", &mut || {
            counts_of(&c);
            1
        });
        time("list_sessions(all)", &mut || list_sessions_on(&c, "all", "").unwrap().len());
        let big: String = c.query_row("SELECT session_id FROM turn GROUP BY 1 ORDER BY COUNT(*) DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        time("get_chat(가장 긴 세션) 바이트", &mut || {
            let p = get_chat_on(&c, &big, None, None).unwrap();
            serde_json::to_vec(&p).unwrap().len()
        });
    }
}

/// 목록 미리보기·묻는 줄 — 끝난 결과는 결과 요약(모델 → Claude Code 요약 → 규칙), 질문 도구로 묻는 중이면 그 물음
#[cfg(test)]
mod digest_list_tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        c
    }

    fn add_turn(c: &Connection, sid: &str, status: &str, resp: Option<&str>, summary: Option<&str>) -> i64 {
        c.execute("INSERT OR IGNORE INTO session (id) VALUES (?1)", params![sid]).unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, summary, status, ended_at)
             VALUES (?1, ?1 || '-u', 1, '2026-10-03T00:00:00.000Z', '요청 본문', ?2, ?3, ?4, '2026-10-03T00:01:00.000Z')",
            params![sid, resp, summary, status],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    #[test]
    fn preview_is_result_summary_and_waiting_shows_question() {
        let c = mem();
        // 소제목으로 나뉜 응답 — 앞의 원인이 아니라 결과 칸 요약
        add_turn(&c, "a", "done", Some("## 원인\n키가 겹쳤습니다.\n\n## 결과\n고쳤고 시험이 통과했습니다."), None);
        // Claude Code 가 남긴 요약이 있으면 그것(0.8.0 기준선과 같은 값)
        add_turn(&c, "b", "done", Some("길게 쓴 응답입니다. 둘째 문장입니다. 셋째 문장입니다."), Some("요약 한 줄"));
        // 질문 도구로 묻는 중 — 미리보기는 보낸 말, 묻는 줄은 그 물음 첫 줄
        let w = add_turn(&c, "w", "waiting", Some("정리할 곳을 찾았습니다."), None);
        c.execute(
            "INSERT INTO turn_step (turn_id, seq, kind, name, text) VALUES (?1, 1, 'tool', 'AskUserQuestion', '어느 폴더부터 정리할까요?\n- 내려받기\n- 바탕화면')",
            params![w],
        )
        .unwrap();
        // 모델 요약 — 지금 응답과 지문이 맞을 때만
        let long = "모델이 요약할 긴 응답입니다. 둘째 문장입니다. 셋째 문장입니다.";
        let m = add_turn(&c, "m", "done", Some(long), None);
        let j = serde_json::json!({"v": 1, "s": "ok", "n": long.chars().count(), "h": crate::digest::fingerprint(long), "m": "haiku", "r": "모델이 만든 결과 요약"});
        c.execute("UPDATE turn SET digest = ?1 WHERE id = ?2", params![j.to_string(), m]).unwrap();

        let items = list_sessions_for(&c, "all", "", false).unwrap();
        let get = |id: &str| items.iter().find(|s| s.id == id).unwrap();
        assert_eq!(get("a").last_preview, "고쳤고 시험이 통과했습니다.");
        assert_eq!(get("b").last_preview, "요약 한 줄");
        assert_eq!(get("w").last_ask.as_deref(), Some("어느 폴더부터 정리할까요?"));
        assert!(!get("w").last_from_ai && get("w").last_preview == "요청 본문");
        assert_eq!(get("m").last_preview, "모델이 만든 결과 요약");
        let t = get_turn_on(&c, m).unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap()["turn"]["digest"]["result"], "모델이 만든 결과 요약");
        // 응답이 바뀌면 옛 모델 요약은 쓰지 않는다(규칙 요약으로) — 말풍선(TurnBubble)도 같다
        c.execute("UPDATE turn SET response_text = response_text || ' 덧붙임' WHERE id = ?1", params![m]).unwrap();
        let items = list_sessions_for(&c, "all", "", false).unwrap();
        assert_eq!(items.iter().find(|s| s.id == "m").unwrap().last_preview, "모델이 요약할 긴 응답입니다. 둘째 문장입니다.");
        let t = get_turn_on(&c, m).unwrap();
        assert!(serde_json::to_value(&t).unwrap()["turn"]["digest"].is_null());
    }

    /// 리뷰 8 측정(시간을 재는 것이라 기본 시험에서는 뺀다): 긴 응답(12만 자) 300행 목록 —
    /// `cargo test --lib list_preview_cost_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn list_preview_cost_probe() {
        let c = mem();
        let para = "로그를 읽고 원인을 찾았습니다. 캐시 키가 겹쳐 세션끼리 결과가 섞였습니다.\n\n- 항목을 하나 고쳤습니다.\n- 시험을 하나 더했습니다.\n\n";
        let body = para.repeat(120_000 / para.chars().count() + 1).chars().take(120_000).collect::<String>();
        for i in 0..300 {
            add_turn(&c, &format!("s{i}"), "done", Some(&body), None);
        }
        let t = std::time::Instant::now();
        let items = list_sessions_for(&c, "all", "", false).unwrap();
        eprintln!("list_sessions_for 300행 × 12만 자: {} ms ({}행)", t.elapsed().as_millis(), items.len());
    }
}
