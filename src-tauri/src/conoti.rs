//! 폰 답 처리 — 코노티 앱에서 종단간 통로(`relay`)로 들어온 답을 검사하고 세션에 넣는다.
//!
//! 🚨 폰 답은 곧 원격 명령이다(권한 확인을 끈 세션이면 코드 실행). 그래서 겹으로 막는다:
//!   PC 에서 허용한 기기(페어링 때 사용자 확인)의 암호 통로로 온 답만 · 기기별 "답 보내기" ·
//!   세션별 차단 · 전체 멈춤 스위치 · 데스크톱 확인 옵션 · 길이·제어문자 검사 · 전달 기록.
//! 중계 서버는 답을 읽을 수도 만들 수도 없다(암호문만 넘긴다) — 서버를 믿지 않아도 된다.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::deliver::Route;
use crate::{attach, db, text, time};

/// 세션에 넣을 때 폰 답을 감싸는 머리말. 화면은 이 머리말로 "폰에서 온 요청"을 알아본다.
pub const REPLY_HEADER: &str = "폰에서 온 사용자 답 (Conoti AI · 코노티)";
/// 데스크톱 입력창에서 보낸 말의 머리말. 수집할 때 떼고 요청 출처를 `inbox` 로 남긴다(`ingest.rs`).
pub const INBOX_HEADER: &str = "Conoti AI 앱에서 보낸 사용자 메시지";
/// 예약 전송(`sched.rs`)이 시각이 되어 넣는 말의 머리말. 수집할 때 떼고 요청 출처를 `sched` 로 남긴다 — 모델이 "지금 사람이 친 말"이 아님을 알게 한다.
pub const SCHED_HEADER: &str = "Conoti AI 예약 메시지 (사용자가 미리 예약해 둔 시각에 자동으로 전달됨)";
/// 0.11 이하(옛 이름 AI Inbox)가 넣은 머리말. DB(`turn.prompt_text`)와 대화 기록 JSONL 에 **영구히** 남아 다시 읽히므로
/// 읽을 때는 언제나 알아본다(머리말을 다루는 곳은 아래 도우미만 쓴다). 새로 보내는 글에는 쓰지 않는다.
pub const LEGACY_REPLY_HEADER: &str = "폰에서 온 사용자 답 (AI Inbox · 코노티)";
pub const LEGACY_INBOX_HEADER: &str = "AI Inbox 앱에서 보낸 사용자 메시지";
pub const LEGACY_SCHED_HEADER: &str = "AI Inbox 예약 메시지 (사용자가 미리 예약해 둔 시각에 자동으로 전달됨)";
/// 읽을 때 알아보는 머리말(새 것 먼저). 어느 것도 다른 것의 접두사가 아니다(시험이 본다)
pub const REPLY_HEADERS: [&str; 2] = [REPLY_HEADER, LEGACY_REPLY_HEADER];
pub const INBOX_HEADERS: [&str; 2] = [INBOX_HEADER, LEGACY_INBOX_HEADER];
pub const SCHED_HEADERS: [&str; 2] = [SCHED_HEADER, LEGACY_SCHED_HEADER];
/// 앱이 넣는 머리말 전부(새·옛) — 기록 안에서 머리말 자리를 찾을 때(`text::rewake_message`)
/// 이미지 위임 결과(`image_job.rs`) — 이 세션이 MCP 도구로 낸 요청이 끝났을 때(완료·실패·거절·취소) 앱이 넣는 말. 결과와 무관하게 맞는 중립 문구.
/// 옛 이름 판은 없다(공개 전 내부 시험 빌드의 옛 문구는 읽지 않는다)
pub const IMAGE_HEADER: &str = "Conoti AI 이미지 위임 결과 (이 세션이 이미지 위임 도구로 낸 요청의 결과 — 앱이 자동 전달, 사용자가 친 말 아님)";
/// 작업 위임 결과(`delegate_job.rs`, 0.13.0) — 이 세션이 MCP 도구로 낸 작업 위임이 끝났을 때 앱이 넣는 말. 결과와 무관하게 맞는 중립 문구
pub const TASK_HEADER: &str = "Conoti AI 작업 위임 결과 (이 세션이 작업 위임 도구로 낸 요청의 결과 — 앱이 자동 전달, 사용자가 친 말 아님)";
pub const ALL_HEADERS: [&str; 8] = [INBOX_HEADER, SCHED_HEADER, REPLY_HEADER, LEGACY_INBOX_HEADER, LEGACY_SCHED_HEADER, LEGACY_REPLY_HEADER, IMAGE_HEADER, TASK_HEADER];
pub const MAX_REPLY_CHARS: usize = 4000;
/// 데스크톱 입력창에서 보낸 말의 `conoti_reply.device`
pub const DESKTOP: &str = "desktop";
/// 데스크톱 확인 모드에서 PC 가 폰 말(폰이 건 예약 포함)을 거절했을 때의 `conoti_reply.note`
pub const DENIED_NOTE: &str = "데스크톱에서 거절";
/// PC 확인 대기(`confirm`)의 최대 시간 — 넘으면 넣지 않는다([`expire_confirm`])
pub const CONFIRM_TTL_MIN: i64 = 60;
/// [`expire_confirm`] 이 남기는 `conoti_reply.note` — 폰은 "거절됨"과 이 글을 본다(응답 모양은 기존 거절과 같다)
pub const CONFIRM_STALE_NOTE: &str = "PC 확인을 오래 기다려 넣지 않음 — 필요하면 다시 보내 주세요";
pub const CONFIRM_SUPERSEDED_NOTE: &str = "뒤에 보낸 말이 먼저 들어가 넣지 않음";
pub const CONFIRM_UNNEEDED_NOTE: &str = "PC 확인이 필요 없게 바뀌어 넣지 않음 — 필요하면 다시 보내 주세요";

pub fn flag(conn: &Connection, key: &str) -> bool {
    db::get_meta(conn, key).as_deref() == Some("1")
}

/// 세션에 넣을 글. 원래 요청 제목과 답을 **데이터로** 감싼다.
pub fn wrap_reply(title: &str, kind: &str, reply: &str) -> String {
    let what = if kind == "choice" { format!("선택: {reply}") } else { reply.to_string() };
    format!("{REPLY_HEADER}\n요청: {}\n\n{what}", text::clip(title, 80))
}

/// 데스크톱에서 보낸 말. 사용자가 친 그대로, 머리말만 붙인다.
pub fn wrap_desk(body: &str) -> String {
    format!("{INBOX_HEADER}\n\n{}", body.trim())
}

/// 예약에서 넣는 말. 사용자가 예약할 때 쓴 그대로, 예약 머리말만 붙인다.
pub fn wrap_sched(body: &str) -> String {
    format!("{SCHED_HEADER}\n\n{}", body.trim())
}

/// 이미지 위임 결과. 앱이 지은 글에 머리말만 붙인다.
pub fn wrap_image(body: &str) -> String {
    format!("{IMAGE_HEADER}\n\n{}", body.trim())
}

/// 작업 위임 결과. 앱이 지은 글에 머리말만 붙인다(위임받은 쪽 출력은 넣지 않는다 — 결과는 파일 경로로만)
pub fn wrap_task(body: &str) -> String {
    format!("{TASK_HEADER}\n\n{}", body.trim())
}

/// 데스크톱에서 보낸 말이면 머리말을 뗀 본문
pub fn strip_inbox(s: &str) -> Option<&str> {
    strip_header(s).map(|(rest, _)| rest)
}

/// 앱이 보낸 말(입력창 · 예약 — 새·옛 머리말 · 이미지·작업 위임 결과)이면 (머리말을 뗀 본문, 요청 출처 `inbox` | `sched` | `image` | `task`)
pub fn strip_header(s: &str) -> Option<(&str, &'static str)> {
    let (rest, origin) = match INBOX_HEADERS.iter().find_map(|h| s.strip_prefix(h)) {
        Some(r) => (r, "inbox"),
        None => match SCHED_HEADERS.iter().find_map(|h| s.strip_prefix(h)) {
            Some(r) => (r, "sched"),
            None => match s.strip_prefix(IMAGE_HEADER) {
                Some(r) => (r, "image"),
                None => (s.strip_prefix(TASK_HEADER)?, "task"),
            },
        },
    };
    Some((rest.trim_start_matches(['\n', '\r']), origin))
}

/// 폰 답(새·옛 머리말)이면 머리말 뒤의 나머지
pub fn strip_reply_header(s: &str) -> Option<&str> {
    REPLY_HEADERS.iter().find_map(|h| s.strip_prefix(h))
}

/// 폰 답 머리말(새·옛)로 시작하나
pub fn is_phone_reply(s: &str) -> bool {
    strip_reply_header(s).is_some()
}

/// 앱이 넣은 머리말(폰 답·입력창·예약, 새·옛)로 시작하나
pub fn has_app_header(s: &str) -> bool {
    ALL_HEADERS.iter().any(|h| s.starts_with(h))
}

/// SQL `LIKE` 로 폰 답(새·옛 머리말)을 찾을 때 넣는 두 값 — 머리말에 `%`·`_` 가 없어 그대로 앞붙임 비교가 된다(시험이 본다)
pub fn reply_like() -> [String; 2] {
    REPLY_HEADERS.map(|h| format!("{h}%"))
}

pub fn valid_quote(q: &str) -> bool {
    matches!(q, "prompt" | "response")
}

/// 답장 대상 한 줄(`text::quote_line`) — 그 요청의 본문(폰·데스크톱 머리말·앞 답장 줄·첨부 목록을 뗀 것) 또는 결과
pub fn quote_line_for(conn: &Connection, turn_id: i64, part: &str) -> Option<String> {
    let (seq, prompt, response): (i64, Option<String>, Option<String>) = conn
        .query_row(
            "SELECT seq, prompt_text, COALESCE(NULLIF(TRIM(response_text), ''), summary, understanding) FROM turn WHERE id = ?1",
            params![turn_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    let src = if part == "response" {
        response.unwrap_or_default()
    } else {
        let p = attach::split_block(&prompt.unwrap_or_default()).0;
        let p = crate::voice::split_ref(conn, &p).0;
        let p = crate::doc::phone_reply(Some(&p)).map(|x| x.1).unwrap_or(p);
        text::split_quote(&p).1.to_string()
    };
    Some(text::quote_line(seq, part, &src))
}

/// 답장이면 본문 앞에 답장 줄을 붙인다
fn with_quote(line: Option<String>, body: &str) -> String {
    match line {
        Some(l) => format!("{l}\n\n{body}"),
        None => body.to_string(),
    }
}

/// 보낸 말 본문 검사 — 이미지를 붙였으면 글은 비어도 된다
pub fn check_body(s: &str, has_images: bool) -> Result<(), String> {
    if has_images && s.trim().is_empty() {
        return Ok(());
    }
    check_reply_text(s)
}

/// 폰 답 본문 검사 — 길이·제어문자
pub fn check_reply_text(s: &str) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err("빈 답".into());
    }
    if s.chars().count() > MAX_REPLY_CHARS {
        return Err("답이 너무 깁니다".into());
    }
    if s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err("제어 문자가 들어 있습니다".into());
    }
    Ok(())
}

// ── 세션에 전달 ──────────────────────────────────────────────────────────────

pub struct Target {
    pub session_id: String,
    pub cwd: Option<String>,
}

/// 전달 방식은 바꿀 수 있게 떼어 둔다. `from_desktop`: PC 앞의 사용자가 보냈다(꺼진 세션 이어서 실행을 따로 묻지 않는다).
pub trait Deliver {
    fn deliver(&self, target: &Target, reply_id: &str, text: &str, from_desktop: bool) -> Outcome;

    /// 예약에서 온 말(`scheduled`)은 **꺼진 세션을 이어서 실행하지 않는다**(정책: 못 받으면 알림만) — 이 경로를 구현하는 쪽이 지킨다.
    /// 기본 구현은 옛 시그니처로 넘긴다(시험용 가짜들).
    fn deliver_opts(&self, target: &Target, reply_id: &str, text: &str, opts: Opts) -> Outcome {
        self.deliver(target, reply_id, text, opts.from_desktop && !opts.scheduled)
    }

    /// 요청이 끝난 뒤 이어서 띄운 백그라운드 세션을 멈춘다(`claude stop <짧은 ID>`). 시험용 가짜는 부른 것만 기록한다
    fn stop_background(&self, short: &str) {
        crate::deliver::stop_background(short)
    }
}

#[derive(Clone, Copy)]
pub struct Opts {
    pub from_desktop: bool,
    pub scheduled: bool,
}

pub use crate::deliver::Outcome;

// ── 답을 받을 수 있는가 ──────────────────────────────────────────────────────

/// 이 기기가 이 세션에 지금 답을 넣을 수 있으면 빈 문자열, 아니면 사유 코드(폰이 번역한다).
pub fn reply_block(conn: &Connection, device_can_reply: bool, sid: &str) -> &'static str {
    if !device_can_reply {
        return "device_off";
    }
    if flag(conn, "conoti.paused") {
        return "paused";
    }
    let row: Option<(i64, i64, Option<String>)> = conn
        .query_row(
            "SELECT COALESCE((SELECT mode FROM conoti_session c WHERE c.session_id = s.id), 0), s.hidden, s.agent FROM session s WHERE s.id = ?1",
            params![sid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    let Some((mode, hidden, agent)) = row else { return "no_session" };
    if agent.as_deref() == Some(crate::codex::AGENT) {
        crate::codex::remember(sid); // 전달 경로가 Codex 쪽 길을 고르게
    }
    if hidden != 0 {
        // 보관한 세션은 폰 답을 받지 않는다. 기록 관리를 허용하지 않은 폰이 보관 여부를 알아내지 못하게 "없는 세션"과 같게 답한다
        // (허용한 폰의 대화 머리에는 rpc::head 가 "archived" 를 따로 싣는다)
        return "no_session";
    }
    if mode == 1 {
        return "session_blocked";
    }
    match crate::deliver::route(sid) {
        Route::Channel | Route::Live | Route::Unarmed => "",
        Route::Terminal => "no_channel",
        // 대기 훅 없는 백그라운드 세션·꺼진 세션은 Conoti AI 가 claude 를 띄워 이어서 실행한다 — 사용자가 허락했을 때만
        Route::Idle | Route::Ended if !flag(conn, "conoti.bg_resume") => "offline_no_resume",
        _ => "",
    }
}

/// 폰이 건 예약이 발사된 뒤, 전달 전에 그 기기의 예약 허용이 꺼졌을 때
const SCHED_OFF_TEXT: &str = "PC 에서 이 기기의 예약 허용을 꺼 둠";

fn block_text(code: &str) -> &'static str {
    match code {
        "device_off" => "PC 에서 이 기기의 답 보내기를 꺼 둠",
        "paused" => "PC 에서 폰 답 받기를 멈춤",
        "session_blocked" => "PC 에서 이 세션의 폰 답을 막아 둠",
        "no_session" => "세션을 찾을 수 없음",
        "no_channel" => "실행 중인 세션에 넣는 훅이 설치되지 않음 — PC 설정에서 훅을 다시 설치하세요",
        "offline_no_resume" => "세션이 꺼져 있음 — 설정에서 '꺼진 세션 이어서 실행'을 켜면 자동으로 이어집니다",
        _ => "받을 수 없음",
    }
}

fn reply_out(conn: &Connection, rid: &str) -> Option<Value> {
    type Row = (String, Option<String>, String, Option<String>, String, Option<String>, Option<i64>);
    let (rid, text, state, note, at, quote, turn): Row = conn
        .query_row(
            "SELECT reply_id, text, state, note, received_at, quote, turn_id FROM conoti_reply WHERE reply_id = ?1",
            params![rid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    let atts = attach::for_reply(conn, &rid);
    Some(reply_json(conn, ReplyView { rid: &rid, text, state: &state, note, at: &at, quote: quote.as_deref(), turn, atts }))
}

/// 폰에 돌려주는 답 하나(`Reply`, RELAY.md §4)의 재료 — 저장한 줄(`reply_out`)과 저장하지 않는 거절(`accept_reply`)이 같은 모양을 쓴다
struct ReplyView<'a> {
    rid: &'a str,
    text: Option<String>,
    state: &'a str,
    note: Option<String>,
    at: &'a str,
    quote: Option<&'a str>,
    turn: Option<i64>,
    atts: Vec<String>,
}

fn reply_json(conn: &Connection, r: ReplyView) -> Value {
    // 답장이면 대상(번호·부분·발췌) — 폰이 앱을 다시 켜도 보낸 말 위에 인용을 그린다
    let q = match (r.turn, r.quote) {
        (Some(t), Some(part)) if valid_quote(part) => quote_line_for(conn, t, part),
        _ => None,
    };
    let quote = match q.as_deref().map(text::split_quote) {
        Some((Some(q), _)) => json!({"seq": q.seq, "part": q.part, "text": q.text}),
        _ => Value::Null,
    };
    json!({"rid": r.rid, "text": r.text, "state": r.state, "note": r.note, "at": r.at, "atts": r.atts, "quote": quote})
}

/// 기기 하나가 남길 수 있는 거절된 폰 답 줄 — 넘는 것은 오래된 것부터 정리한다(`prune_rejected`)
pub const REJECTED_KEEP_PER_DEVICE: i64 = 100;
/// 폰 대화 화면(`chat.replies`)에 싣는 거절된 답의 나이 한도 — 더 오래된 거절은 싣지 않는다(PC 의 보낸 메시지 기록에는 남는다)
const REJECTED_SHOW_MS: i64 = 7 * 86_400_000;

/// 거절된 폰 답 줄 정리(마이그레이션 없음 — 파이프라인 틱이 10분마다): (1) 세션 표에 없는 세션의 거절 줄(0.10.1 까지
/// 없는 세션 id 로도 거절 줄이 생겼다) (2) 기기별 [`REJECTED_KEEP_PER_DEVICE`] 를 넘는 오래된 거절 줄. 예약에서 온 줄·데스크톱 줄은 건드리지 않는다.
/// 이미지는 다른 메시지가 쓰지 않으면 함께 지운다(`archive::delete_messages`). 지운 줄 수
pub fn prune_rejected(conn: &Connection) -> usize {
    fn ids(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Vec<String> {
        conn.prepare(sql).and_then(|mut st| st.query_map(p, |r| r.get(0)).map(|r| r.flatten().collect())).unwrap_or_default()
    }
    let phone_rejected = format!("r.state = 'rejected' AND r.device IS NOT NULL AND r.device <> '{DESKTOP}' AND NOT {FROM_SCHED}");
    let mut gone = ids(
        conn,
        &format!("SELECT r.reply_id FROM conoti_reply r WHERE {phone_rejected} AND NOT EXISTS (SELECT 1 FROM session s WHERE s.id = r.session_id) LIMIT 5000"),
        [],
    );
    gone.extend(ids(
        conn,
        &format!(
            "SELECT reply_id FROM (SELECT r.reply_id, ROW_NUMBER() OVER (PARTITION BY r.device ORDER BY r.received_at DESC, r.reply_id DESC) AS n
                FROM conoti_reply r WHERE {phone_rejected}) WHERE n > ?1 LIMIT 5000"
        ),
        params![REJECTED_KEEP_PER_DEVICE],
    ));
    gone.sort();
    gone.dedup();
    gone.chunks(500).map(|c| crate::archive::delete_messages(conn, c).unwrap_or(0)).sum()
}

/// PC 확인 대기(`confirm`)가 끝없이 남지 않게 한다. 폰 화면에는 "PC 확인 대기"만 보이고 PC 앞에 사람이 없으면 끝나지 않았다(10-22: 확인 규칙이
/// 처음 켜진 판을 설치한 뒤 폰 답 3건이 두 시간 넘게 남았고, 그사이 사용자는 다음 말로 넘어갔다). 아래 셋 중 하나면 **넣지 않는다**
/// (`rejected` + 까닭 한 줄 — 폰은 "거절됨"과 그 글을 본다. 늦게 넣어 낡은 말이 실행되는 것보다 다시 보내게 하는 쪽이 안전하다).
/// 1) 받은 지 [`CONFIRM_TTL_MIN`]분이 지남
/// 2) 같은 기기가 같은 세션에 **뒤에** 보낸 말이 이미 들어감(전달 중·전달됨·처리됨) — 사람이 다음 말로 넘어갔다(끊겼다 다시 붙은 뒤 등)
/// 3) 확인할 까닭이 없어짐 — 데스크톱 확인 모드가 꺼져 있고 `grants::needs_pc_confirm` 도 거짓(설정 `ctl_phone_confirm` 을 껐거나
///    세션 모드·기기 설정이 바뀌었거나 기기가 없어짐). 전달 직전 검사가 까닭을 남긴 확인 대기(`note` 있음 — 서버 보류 등)는 1·2 로만
/// 예약에서 온 줄(`sched::sync_fired` 가 자기 규칙으로 거둔다)·이미지·작업 위임 결과 줄(앱이 지은 글)·데스크톱 줄은 건드리지 않는다.
/// 바뀐 세션을 돌려준다(폰에 바뀜 알림)
pub(crate) fn expire_confirm(conn: &Connection, now_ms: i64, confirm_on: bool) -> Vec<String> {
    type Row = (String, String, Option<String>, String, Option<String>);
    let cutoff = time::iso_from_ms(now_ms - CONFIRM_TTL_MIN * 60_000);
    let rows: Vec<Row> = conn
        .prepare(&format!(
            "SELECT r.reply_id, r.session_id, r.device, r.received_at, r.note FROM conoti_reply r
              WHERE r.state = 'confirm' AND COALESCE(r.device, '') <> '{DESKTOP}' AND NOT {FROM_SCHED} ORDER BY r.received_at"
        ))
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut changed = Vec::new();
    for (rid, sid, device, received, note) in rows {
        if crate::image_job::is_image_reply(&rid, device.as_deref()) || crate::delegate_job::is_task_reply(&rid, device.as_deref()) {
            continue;
        }
        let superseded = || {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM conoti_reply n WHERE n.session_id = ?1 AND n.device IS ?2 AND n.received_at > ?3
                                   AND n.state IN ('delivering', 'delivered', 'handled'))",
                params![sid, device, received],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false)
        };
        let unneeded = || note.is_none() && !confirm_on && !device.as_deref().is_some_and(|d| crate::relay::grants::needs_pc_confirm(conn, d, &sid));
        let why = if received < cutoff {
            CONFIRM_STALE_NOTE
        } else if superseded() {
            CONFIRM_SUPERSEDED_NOTE
        } else if unneeded() {
            CONFIRM_UNNEEDED_NOTE
        } else {
            continue;
        };
        if conn.execute("UPDATE conoti_reply SET state = 'rejected', note = ?2 WHERE reply_id = ?1 AND state = 'confirm'", params![rid, why]).unwrap_or(0) > 0 {
            changed.push(sid);
        }
    }
    changed
}

/// 세션의 최근 폰 답(폰 화면의 상태 표시용). 요청으로 잡힌 답은 빠진다 — 그때부터는 대화의 요청 카드가 그 말이고,
/// 작업 중이면 "작업 중", 답이 오면 그 카드가 채워진다(보낸 말풍선과 카드가 겹쳐 보이지 않게, 09-28).
/// 예약에서 온 줄은 폰이 건 것·폰이 보내기로 넣은 것(`device`=그 기기)이어도 싣지 않는다 — 예약은 `sched_list` 로 보고, 폰 화면은 예전과 같다.
pub fn replies_for(conn: &Connection, sid: &str, limit: i64) -> Vec<Value> {
    // 오래된 거절(7일 넘게 지난 것)은 싣지 않는다 — 정리(`prune_rejected`)를 기다리지 않고 조회에서 뺀다
    let old = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - REJECTED_SHOW_MS);
    let Ok(mut st) = conn.prepare(&format!(
        "SELECT r.reply_id FROM conoti_reply r WHERE r.session_id = ?1 AND r.device IS NOT NULL AND r.device <> 'desktop' AND NOT {FROM_SCHED}
            AND (r.result_turn IS NULL OR r.state = 'rejected') AND NOT (r.state = 'rejected' AND r.received_at < ?3)
          ORDER BY r.received_at DESC LIMIT ?2"
    )) else {
        return vec![];
    };
    let ids: Vec<String> = st.query_map(params![sid, limit, old], |r| r.get(0)).map(|r| r.flatten().collect()).unwrap_or_default();
    ids.iter().rev().filter_map(|id| reply_out(conn, id)).collect()
}

pub fn valid_rid(rid: &str) -> bool {
    (8..=64).contains(&rid.len()) && rid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 폰에서 온 답을 받아 기록한다. 같은 `rid` 는 처음 결과를 돌려준다(재전송 대비).
/// 실제 전달은 `Pipeline::tick` 이 한다 — 여기서는 검사하고 상태만 정한다.
#[allow(clippy::too_many_arguments)]
pub fn accept_reply(
    conn: &Connection,
    device: &str,
    device_can_reply: bool,
    sid: &str,
    turn_id: Option<i64>,
    body: &str,
    rid: &str,
    atts: &[String],
    quote: Option<&str>,
) -> Result<Value, String> {
    if !valid_rid(rid) {
        return Err("rid 형식 오류".into());
    }
    // 답장은 고른 요청이 있어야 한다 — 없는 요청에 단 답장을 마지막 요청으로 바꿔 넣지 않는다
    if quote.is_some_and(|q| !valid_quote(q)) || (quote.is_some() && turn_id.is_none()) {
        return Err("답장 대상 형식 오류".into());
    }
    if let Some(dev) = conn
        .query_row("SELECT COALESCE(device, '') FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get::<_, String>(0))
        .optional()
        .map_err(|e| e.to_string())?
    {
        if dev != device {
            return Err("다른 기기의 답 번호".into());
        }
        return reply_out(conn, rid).ok_or_else(|| "기록을 읽지 못함".into());
    }
    // 이미지는 이 기기가 같은 답 번호로 올린 것만
    attach::check_phone_ids(conn, device, rid, atts)?;
    // 답을 단 요청(없으면 세션의 마지막 요청)
    let turn: Option<i64> = match turn_id {
        Some(t) => conn
            .query_row("SELECT id FROM turn WHERE id = ?1 AND session_id = ?2", params![t, sid], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?,
        None => conn
            .query_row("SELECT id FROM turn WHERE session_id = ?1 AND hidden = 0 ORDER BY seq DESC LIMIT 1", params![sid], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?,
    };
    let block = reply_block(conn, device_can_reply, sid);
    let verdict: Result<(), String> = if !block.is_empty() {
        Err(block_text(block).to_string())
    } else if turn.is_none() {
        Err("요청을 찾을 수 없음".into())
    } else {
        check_body(body, !atts.is_empty())
    };
    let (state, note) = match &verdict {
        Ok(()) if flag(conn, "conoti.confirm") => ("confirm", None),
        // 계정 기기의 말이 전권·권한 모드 확인 불가 세션으로 가면 PC 확인(0.12.0, RELAY.md §7-6) — QR 기기는 설정으로만
        Ok(()) if crate::relay::grants::needs_pc_confirm(conn, device, sid) => ("confirm", None),
        Ok(()) => ("delivering", None),
        Err(why) => ("rejected", Some(why.clone())),
    };
    let now = time::now_iso();
    let sent = text::clip(&text::redact(body), MAX_REPLY_CHARS + 10);
    if state == "rejected" {
        // 받지 않은 답의 이미지는 남기지 않는다(기기별 한도를 비우고 영구 보관되는 길이 되지 않게).
        // 폰이 올린 뒤에 같은 이미지(같은 해시)를 데스크톱 초안에 붙였으면 남긴다 — 올린 시각 기준
        let uploaded: Option<String> = conn
            .query_row("SELECT MIN(at) FROM att_upload WHERE device = ?1 AND rid = ?2", params![device, rid], |r| r.get(0))
            .ok()
            .flatten();
        let _ = conn.execute("DELETE FROM att_upload WHERE device = ?1 AND rid = ?2", params![device, rid]);
        let since = uploaded.unwrap_or_else(|| now.clone());
        for id in atts {
            attach::delete_if_orphan_since(conn, id, &since);
        }
        // 거절한 답은 **저장하지 않는다** — 답을 허용받지 않은 기기·없는 세션·막힌 세션이 같은 거절을 되풀이해 DB 를 불리고
        // 폰 대화(`chat.replies`)에 쌓지 못하게(보안 점검: 2,000번 → 2,001행). 응답은 예전(저장한 거절 줄)과 같은 모양이다 —
        // 운영 폰은 `state:"rejected"`·`note` 로 그린다(COMPAT 기준선 `reply_no_session`). 같은 rid 를 다시 보내면 다시 판정한다
        return Ok(reply_json(conn, ReplyView { rid, text: Some(sent), state, note, at: &now, quote, turn, atts: vec![] }));
    }
    conn.execute(
        "INSERT INTO conoti_reply (reply_id, card_id, request_id, turn_id, session_id, kind, text, created_at, received_at, state, note, device, quote)
         VALUES (?1, NULL, NULL, ?2, ?3, 'text', ?4, ?5, ?5, ?6, ?7, ?8, ?9)",
        params![rid, turn, sid, sent, now, state, note, device, quote],
    )
    .map_err(|e| e.to_string())?;
    attach::link(conn, rid, atts)?;
    record_tag_hint(conn, sid, body);
    reply_out(conn, rid).ok_or_else(|| "기록을 읽지 못함".into())
}

/// 앱이 보낸 말(입력창·폰)은 세션에 채널·대기 훅으로 들어가 UserPromptSubmit 훅이 안 불릴 수 있다 — 보내는 시점에 태그 재료(`#태그`·폴더)를 직접 기록한다.
/// 대화 기록에서 이 요청을 읽으면 지문이 같을 때 이어진다(`tags::attach_for_turn`). 실패해도 전달을 막지 않는다.
pub(crate) fn record_tag_hint(conn: &Connection, sid: &str, body: &str) {
    let sent = text::clip(&text::redact(body), MAX_REPLY_CHARS + 10);
    if sent.trim().is_empty() {
        return;
    }
    let hp = crate::tags::HookPrompt::from_app(conn, sid, &sent);
    let _ = crate::tags::record_prompt(conn, &hp);
}

/// 데스크톱 입력창에서 보낸 말을 기록한다. 사용자가 PC 앞에 있으므로 폰용 겹(기기 허용·멈춤·세션 차단·확인)은
/// 거치지 않는다. 지금 넣을 수 없는 세션(터미널에서 채널 없이 실행 중)이면 기록하지 않고 이유를 돌려준다.
pub fn accept_desktop(conn: &Connection, sid: &str, body: &str, atts: &[String], quote: Option<(i64, &str)>) -> Result<Value, String> {
    check_body(body, !atts.is_empty())?;
    if quote.is_some_and(|(_, q)| !valid_quote(q)) {
        return Err("답장 대상 형식 오류".into());
    }
    attach::check_desktop_ids(conn, atts)?;
    // 보관한 세션도 PC 앞에서는 보낼 수 있다(보내면 목록으로 되돌린다) — 폰 경로는 보관 세션을 없는 것으로 본다
    let exists: bool = conn
        .query_row("SELECT COUNT(*) FROM session WHERE id = ?1", params![sid], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)
        .map_err(|e| e.to_string())?;
    if !exists || !crate::channel::valid_session_id(sid) {
        return Err("세션을 찾을 수 없습니다".into());
    }
    if crate::deliver::route(sid) == Route::Terminal {
        return Err(crate::deliver::TERMINAL_TEXT.into());
    }
    let turn = reply_turn(conn, sid, quote)?;
    let rid = format!("dk{}", crate::relay::hex(&crate::relay::random::<8>()));
    let now = time::now_iso();
    conn.execute(
        "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device, quote)
         VALUES (?1, ?2, ?3, 'text', ?4, ?5, ?5, 'delivering', ?6, ?7)",
        params![rid, turn, sid, text::clip(&text::redact(body), MAX_REPLY_CHARS + 10), now, DESKTOP, quote.map(|q| q.1)],
    )
    .map_err(|e| e.to_string())?;
    attach::link(conn, &rid, atts)?;
    // 태그 지문은 수집 때 읽을 글(민감 칸을 가린 글)과 같은 글로(가리지 않은 말은 그대로)
    record_tag_hint(conn, sid, &crate::prompt::mask_secrets(body));
    // 보관한 세션에 말을 보냈다 = 다시 쓰는 세션 — 목록으로 되돌린다
    conn.execute("UPDATE session SET hidden = 0, archived_at = NULL WHERE id = ?1 AND hidden = 1", params![sid])
        .map_err(|e| e.to_string())?;
    reply_out(conn, &rid).ok_or_else(|| "기록을 읽지 못함".into())
}

/// 보낸 말을 붙일 요청: 답장이면 그 요청(없으면 오류), 아니면 세션의 마지막 요청
fn reply_turn(conn: &Connection, sid: &str, quote: Option<(i64, &str)>) -> Result<Option<i64>, String> {
    match quote {
        Some((t, _)) => {
            let found = conn
                .query_row("SELECT id FROM turn WHERE id = ?1 AND session_id = ?2", params![t, sid], |r| r.get(0))
                .optional()
                .map_err(|e| e.to_string())?;
            Ok(Some(found.ok_or("답장할 요청을 찾을 수 없습니다")?))
        }
        None => conn
            .query_row("SELECT id FROM turn WHERE session_id = ?1 AND hidden = 0 ORDER BY seq DESC LIMIT 1", params![sid], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string()),
    }
}

/// 폰이 누른 예약 "보내기"(`sched_act send`) — 받지 못해 대기 중인 예약의 글을 **그 기기의 폰 답 줄**(`device`=pid, 머리말도 폰 답)로 넣는다.
/// 그래서 전달 직전의 기기 허용·전체 멈춤·세션 차단·데스크톱 확인 재검사와 기기 해제 때의 회수를 폰 답과 똑같이 탄다.
/// 확인 모드면 처음부터 확인 대기 — **상태까지 INSERT 한 번에**(넣은 뒤에 바꾸면 그 사이 전달 스레드가 다른 연결로 집어 갈 수 있다).
/// 누를 때의 검사(`reply_block`)·태그 기록은 부르는 쪽(`sched::act_by`)이 한다. 돌려주는 값 = 줄 번호(폰 rid 가 쓸 수 없는 `_` 를 넣는다).
pub fn accept_phone_send(conn: &Connection, device: &str, sid: &str, body: &str, atts: &[String], quote: Option<(i64, &str)>) -> Result<String, String> {
    check_body(body, !atts.is_empty())?;
    if quote.is_some_and(|(_, q)| !valid_quote(q)) {
        return Err("답장 대상 형식 오류".into());
    }
    // 예약에 묶여 이미 저장된 이미지(만들 때 이 기기·PC 의 것으로 검사했다)
    attach::check_desktop_ids(conn, atts)?;
    let turn = reply_turn(conn, sid, quote)?;
    let rid = format!("ps_{}", crate::relay::hex(&crate::relay::random::<8>()));
    let state = if flag(conn, "conoti.confirm") || crate::relay::grants::needs_pc_confirm(conn, device, sid) { "confirm" } else { "delivering" };
    let now = time::now_iso();
    conn.execute(
        "INSERT INTO conoti_reply (reply_id, turn_id, session_id, kind, text, created_at, received_at, state, device, quote)
         VALUES (?1, ?2, ?3, 'text', ?4, ?5, ?5, ?6, ?7, ?8)",
        params![rid, turn, sid, text::clip(&text::redact(body), MAX_REPLY_CHARS + 10), now, state, device, quote.map(|q| q.1)],
    )
    .map_err(|e| e.to_string())?;
    attach::link(conn, &rid, atts)?;
    Ok(rid)
}

/// 예약에서 온 줄인가 — 발사한 줄(`sched` 표식) 또는 대기 예약을 "보내기"로 넣은 줄(회차가 이 줄을 가리킨다)
const FROM_SCHED: &str = "(r.sched IS NOT NULL OR EXISTS (SELECT 1 FROM schedule_run x WHERE x.reply_id = r.reply_id))";

/// 새 작업을 띄운 기록 — 첫 요청이 끝나면 백그라운드 세션을 멈추도록 `link_results` 가 이어받는다.
pub fn record_started(conn: &Connection, sid: Option<&str>, body: &str, how: &str, atts: &[String]) -> Result<(), String> {
    let rid = format!("dk{}", crate::relay::hex(&crate::relay::random::<8>()));
    let now = time::now_iso();
    conn.execute(
        "INSERT INTO conoti_reply (reply_id, session_id, kind, text, created_at, received_at, state, note, delivered_at, device)
         VALUES (?1, ?2, 'text', ?3, ?4, ?4, 'delivered', ?5, ?4, ?6)",
        params![rid, sid, text::clip(&text::redact(body), MAX_REPLY_CHARS + 10), now, how, DESKTOP],
    )
    .map_err(|e| e.to_string())?;
    attach::link(conn, &rid, atts)?;
    Ok(())
}

/// 채팅 화면 아래에 보일 "보낸 말" — 아직 요청으로 잡히지 않은 것(대기·전달 중·전달됐지만 기록 전·거절)
pub fn outbox_for(conn: &Connection, sid: &str) -> Vec<Value> {
    let since = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 15 * 60_000);
    let Ok(mut st) = conn.prepare(&format!(
        "SELECT r.reply_id, r.text, r.state, r.note, r.received_at, r.device, r.quote, t.seq, {FROM_SCHED},
                EXISTS (SELECT 1 FROM prompt p WHERE p.reply_id = r.reply_id AND p.source = 'text') FROM conoti_reply r
           LEFT JOIN turn t ON t.id = r.turn_id
          WHERE r.session_id = ?1 AND r.result_turn IS NULL
            AND (r.state IN ('confirm', 'delivering') OR (r.state IN ('delivered', 'rejected') AND r.received_at >= ?2))
          ORDER BY r.received_at LIMIT 20"
    )) else {
        return vec![];
    };
    st.query_map(params![sid, since], |r| {
        Ok(json!({
            "rid": r.get::<_, String>(0)?,
            // 설문 답의 민감 칸은 화면에 내지 않는다(전달 전이어도 — 전달 뒤엔 DB 에서도 지운다)
            "text": r.get::<_, Option<String>>(1)?.map(|t| crate::prompt::mask_secrets(&t)),
            "state": r.get::<_, String>(2)?,
            "note": r.get::<_, Option<String>>(3)?,
            "at": r.get::<_, String>(4)?,
            "from_phone": r.get::<_, Option<String>>(5)?.as_deref() != Some(DESKTOP),
            "sched": r.get::<_, i64>(8)? != 0,
            // 답 카드(본문 선택지·설문)에서 보낸 줄 — 보내지 못했으면 답 카드에서 고쳐 다시 보낸다. 화면은 이 줄에 [다시 쓰기](입력창에 넣기)를
            // 내지 않는다: 입력창으로 보내면 민감 표시·가림 없이 나간다
            "answer": r.get::<_, i64>(9)? != 0,
            // 답장이면 대상 요청 번호·부분(화면이 보낸 말 위에 인용으로)
            "quote": match (r.get::<_, Option<String>>(6)?, r.get::<_, Option<i64>>(7)?) {
                (Some(part), Some(seq)) => json!({"seq": seq, "part": part}),
                _ => Value::Null,
            },
        }))
    })
    .map(|rows| {
        rows.flatten()
            .map(|mut v: Value| {
                let rid = v["rid"].as_str().unwrap_or("").to_string();
                v["atts"] = json!(attach::metas(conn, &attach::for_reply(conn, &rid)));
                v
            })
            .collect()
    })
    .unwrap_or_default()
}

/// 데스크톱 확인 모드에서 PC 가 폰 말(폰이 건 예약·폰이 누른 예약 보내기 포함)을 전달하거나 거절한다.
/// 허용 = `acked='approved'`(전달 직전에 "확인 모드인데 확인을 거쳤나"를 다시 본다) + `wait_from`=지금(못 넣은 시간은 허용한 때부터 센다).
/// 거절 문구는 상수 — 예약 회차는 이 문구를 보고 끝낸다(`sched::sync_fired`).
pub fn decide(conn: &Connection, reply_id: &str, approve: bool) -> Result<(), String> {
    let (next, note) = if approve { ("delivering", None) } else { ("rejected", Some(DENIED_NOTE)) };
    let n = conn
        .execute(
            "UPDATE conoti_reply SET state = ?2, note = COALESCE(?3, note), acked = CASE WHEN ?2 = 'delivering' THEN 'approved' ELSE acked END,
                    wait_from = CASE WHEN ?2 = 'delivering' THEN ?4 ELSE wait_from END
              WHERE reply_id = ?1 AND state = 'confirm'",
            params![reply_id, next, note, time::now_iso()],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("이미 처리된 답입니다".into());
    }
    Ok(())
}

/// 보낸 말 지우기(대기·거절된 것만) — 사용자가 마음을 바꿨을 때. 예약에서 온 줄은 폰이 건 것·폰이 보내기로 넣은 것도 PC 에서 거둘 수 있다
/// (그 줄들이 그 기기의 줄로 들어가게 된 뒤에도 PC 화면의 "취소"가 예전처럼 듣게)
pub fn cancel_desktop(conn: &Connection, rid: &str) -> Result<(), String> {
    let mine = format!("r.reply_id = ?1 AND (r.device = ?2 OR {FROM_SCHED})");
    let n = conn
        .execute(&format!("UPDATE conoti_reply AS r SET state = 'rejected', note = '보내기 취소' WHERE {mine} AND r.state = 'delivering'"), params![rid, DESKTOP])
        .map_err(|e| e.to_string())?;
    if n == 0 {
        let gone = conn
            .execute(&format!("DELETE FROM conoti_reply AS r WHERE {mine} AND r.state = 'rejected'"), params![rid, DESKTOP])
            .map_err(|e| e.to_string())?;
        // 이미지 연결만 푼다 — 파일은 "다시 쓰기"로 다시 붙일 수 있게 두고, 7일 안에 안 쓰면 정리된다(attach::gc)
        if gone > 0 {
            attach::touch(conn, &attach::for_reply(conn, rid));
            conn.execute("DELETE FROM reply_attachment WHERE reply_id = ?1", params![rid]).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

// ── 전달 ─────────────────────────────────────────────────────────────────────

/// 보낸 말의 요청이 답 없이(API 호출 0) "끝남"으로 보일 때 처리됨으로 넘기기 전에 기다리는 시간(`link_results`) · 그 끝남 알림을
/// 미루는 시간(`ingest`). 기본 60초 — 첫 답이 늦게 오는 환경(Windows 기동·긴 생각)을 실측해 맞출 수 있게 숨은 설정값
/// `setting.empty_result_grace_ms`(10초~10분)로 둔다
const EMPTY_RESULT_GRACE_MS: i64 = 60_000;

pub fn empty_grace_ms(conn: &Connection) -> i64 {
    db::setting_i64(conn, "empty_result_grace_ms", EMPTY_RESULT_GRACE_MS).clamp(10_000, 600_000)
}
/// 유예가 끝나도 답이 없어 처리됨으로 넘긴 말의 `conoti_reply.note` — 폰의 "내 답"·PC 전달 기록에 그대로 보인다(필드는 그대로, 값만)
pub const NO_ANSWER_NOTE: &str = "답을 받지 못했습니다 — 세션이 응답 없이 끝났습니다. 다시 보내 보세요";

pub struct Pipeline {
    conn: Connection,
    /// 방금 claude 를 띄운 세션 — 등록부에 올라오기 전에 한 번 더 띄우지 않게
    launched: std::collections::HashMap<String, std::time::Instant>,
    /// 보내지 않은 첨부 이미지 정리(10분마다)
    last_gc: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct PipelineReport {
    pub changed_sessions: Vec<String>,
    pub needs_confirm: usize,
}

impl Pipeline {
    pub fn new(conn: Connection) -> Pipeline {
        Pipeline { conn, launched: Default::default(), last_gc: None }
    }

    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// 예약 전송 틱(`sched.rs`) — 시각이 된 예약을 대기열에 넣고 결과를 따라간다. 파이프라인 틱 앞에 부른다(넣은 줄을 같은 틱에 전달)
    pub fn tick_schedule(&mut self, now: chrono::DateTime<chrono::Utc>, probe: &dyn crate::sched::Probe) -> crate::sched::TickReport {
        crate::sched::tick(&self.conn, now, probe)
    }

    pub fn tick(&mut self, deliverer: &dyn Deliver) -> PipelineReport {
        let mut rep = PipelineReport::default();
        if self.last_gc.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(600)) {
            // 거절 줄 정리가 먼저 — 지운 줄의 이미지도 같은 틱에 거둔다
            prune_rejected(&self.conn);
            attach::gc(&self.conn);
            // DB 에 없는 노트의 음성 받아쓰기 파일(지우는 사이에 쓴 파일 등)
            crate::voice::sweep_files(&self.conn);
            self.last_gc = Some(std::time::Instant::now());
        }
        self.deliver_ready(deliverer, &mut rep);
        self.link_results(deliverer, &mut rep);
        rep.needs_confirm = self
            .conn
            .query_row("SELECT COUNT(*) FROM conoti_reply WHERE state = 'confirm'", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        rep
    }

    fn deliver_ready(&mut self, deliverer: &dyn Deliver, rep: &mut PipelineReport) {
        // 오래 묵은 말은 넣지 않는다 — 상황이 바뀐 뒤 늦게 도착한 명령이 실행되지 않게.
        // 폰 · 데스크톱 모두 앞 작업이 끝나길 기다리는 대기열이라 받은 뒤 3시간까지는 기다린다.
        // 폰 말은 여기에 더해, 세션이 받을 수 있는데도 못 넣은 시간이 10분을 넘으면 넣지 않는다 —
        // 세션이 일하는 동안(Outcome::Busy)은 wait_from 이 밀려 이 시계가 멈춘다(09-25 실사고: 18분짜리 작업 뒤에 줄 선 폰 말이 버려졌다)
        // 예약 줄(`sched`)은 폰이 건 것이어도 10분 규칙 대신 예약 쪽 정체 규칙(sched::sync_fired — 10분 못 받으면 held)을 따른다
        let now_ms = chrono::Utc::now().timestamp_millis();
        let stale_phone = time::iso_from_ms(now_ms - 10 * 60_000);
        let stale_all = time::iso_from_ms(now_ms - 3 * 3_600_000);
        const STALE: &str =
            "state = 'delivering' AND (received_at < ?2 OR (COALESCE(device, '') <> 'desktop' AND sched IS NULL AND COALESCE(wait_from, received_at) < ?1))";
        let stale_sids: Vec<String> = self
            .conn
            .prepare(&format!("SELECT DISTINCT session_id FROM conoti_reply WHERE {STALE}"))
            .and_then(|mut st| st.query_map(params![stale_phone, stale_all], |r| r.get(0)).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        if !stale_sids.is_empty() {
            let _ = self.conn.execute(
                &format!("UPDATE conoti_reply SET state = 'rejected', note = '오래 기다려도 전달하지 못해 넣지 않음' WHERE {STALE}"),
                params![stale_phone, stale_all],
            );
            rep.changed_sessions.extend(stale_sids);
        }
        self.launched.retain(|_, at| at.elapsed() < std::time::Duration::from_secs(20));
        let confirm_on = flag(&self.conn, "conoti.confirm");
        // PC 확인 대기가 끝없이 남지 않게(받은 지 오래됨 · 같은 기기가 뒤에 보낸 말이 들어감 · 확인할 까닭이 없어짐) — 폰에 바뀜 알림
        rep.changed_sessions.extend(expire_confirm(&self.conn, now_ms, confirm_on));
        type Row = (String, String, String, String, Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>);
        let rows: Vec<Row> = {
            let Ok(mut st) = self.conn.prepare(
                "SELECT r.reply_id, r.session_id, r.kind, r.text, r.turn_id, r.device, r.acked, r.note, r.sched FROM conoti_reply r
                  WHERE r.state = 'delivering' ORDER BY r.received_at LIMIT 20",
            ) else {
                return;
            };
            let Ok(rows) = st.query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, x.get(6)?, x.get(7)?, x.get(8)?)))
            else {
                return;
            };
            rows.flatten().collect()
        };
        // 한 세션에는 한 번에 하나씩, 앞의 것이 들어가 요청이 시작된 뒤에 다음 것
        let mut busy: std::collections::HashSet<String> = self.launched.keys().cloned().collect();
        for (reply_id, sid, kind, reply_text, turn_id, device, acked, old_note, sched) in rows {
            let desk = device.as_deref() == Some(DESKTOP);
            // 이미지 위임 결과 줄(앱이 지은 글) — 예약 줄처럼 꺼진·쉬는 백그라운드 세션을 이어서 실행하지 않는다(못 넣으면 held 알림 — image_job::sync_notify)
            let image = crate::image_job::is_image_reply(&reply_id, device.as_deref());
            // 작업 위임 결과 줄(0.13.0 — 앱이 지은 고정 문구) — 이미지 결과와 같은 정책
            let task = crate::delegate_job::is_task_reply(&reply_id, device.as_deref());
            if busy.contains(&sid) {
                // 같은 세션의 앞 말 뒤에 줄 서 있다 — 앞 말이 들어가거나 세션이 일하는 동안 이 말의 시계도 멈춘다
                if !desk {
                    let _ = self.conn.execute("UPDATE conoti_reply SET wait_from = ?2 WHERE reply_id = ?1", params![reply_id, time::now_iso()]);
                }
                continue;
            }
            if desk {
                let exists: bool = self
                    .conn
                    .query_row("SELECT COUNT(*) FROM session WHERE id = ?1", params![sid], |r| r.get::<_, i64>(0))
                    .map(|n| n > 0)
                    .unwrap_or(false);
                if !exists {
                    let _ = self.conn.execute("UPDATE conoti_reply SET state = 'rejected', note = '세션을 찾을 수 없음' WHERE reply_id = ?1", params![reply_id]);
                    rep.changed_sessions.push(sid);
                    continue;
                }
            } else {
                let approved = acked.as_deref() == Some("approved");
                // 확인 모드를 그사이 켰다면, 데스크톱에서 허용하지 않은 답은 확인 대기로 되돌린다.
                // 계정 기기의 말이 전권·확인 불가 세션으로 가는 것도 같다(PC 확인 — 0.12.0)
                let needs_confirm = confirm_on || device.as_deref().is_some_and(|d| crate::relay::grants::needs_pc_confirm(&self.conn, d, &sid));
                if needs_confirm && !approved {
                    let _ = self.conn.execute("UPDATE conoti_reply SET state = 'confirm' WHERE reply_id = ?1", params![reply_id]);
                    rep.changed_sessions.push(sid);
                    continue;
                }
                // 예약에서 온 줄(폰이 건 예약의 발사 · 폰이 누른 대기 예약 보내기)은 그 기기의 예약 허용도 본다
                let from_sched = sched.is_some()
                    || self
                        .conn
                        .query_row("SELECT EXISTS (SELECT 1 FROM schedule_run WHERE reply_id = ?1)", params![reply_id], |r| r.get::<_, bool>(0))
                        .unwrap_or(false);
                // 전달 직전에 한 번 더: 기기 허용(실효 권한 — 계정 기기는 서버 보류·허가증 최근성·상한까지)·세션 차단·전체 멈춤·전달 경로
                // (폰이 건 예약이면 그 기기의 예약 허용까지). 서버가 해제한 계정 기기의 대기 답은 PC 확인으로, 예약 줄은 넣지 않는다(회차 held)
                use crate::relay::grants::{self, DeliverGate};
                // 계정 기기의 말이면 (온라인일 때) 서버 상태 조회 — revoked 면 보류되어 아래가 PC 확인·거절로 돌린다(설계 §5-3, 낮추기만)
                if let Some(d) = device.as_deref().filter(|d| *d != DESKTOP) {
                    crate::relay::account::before_device_line(&self.conn, d);
                }
                let flags = match device.as_deref() {
                    Some(d) => grants::deliver_gate(&self.conn, d, chrono::Utc::now(), from_sched, approved, &grants::DbPermitClock),
                    None => DeliverGate::Pass(grants::Flags::NONE),
                };
                let (can_reply, can_schedule) = match flags {
                    DeliverGate::Pass(f) => (f.reply, f.schedule),
                    DeliverGate::Confirm(note) => {
                        let _ = self.conn.execute("UPDATE conoti_reply SET state = 'confirm', acked = NULL, note = ?2 WHERE reply_id = ?1", params![reply_id, note]);
                        rep.changed_sessions.push(sid);
                        continue;
                    }
                    DeliverGate::Reject(note) => {
                        let _ = self.conn.execute("UPDATE conoti_reply SET state = 'rejected', note = ?2 WHERE reply_id = ?1", params![reply_id, note]);
                        rep.changed_sessions.push(sid);
                        continue;
                    }
                };
                let note = match reply_block(&self.conn, can_reply, &sid) {
                    "" if from_sched && !can_schedule => Some(SCHED_OFF_TEXT),
                    "" => None,
                    block => Some(block_text(block)),
                };
                if let Some(note) = note {
                    let _ = self.conn.execute("UPDATE conoti_reply SET state = 'rejected', note = ?2 WHERE reply_id = ?1", params![reply_id, note]);
                    rep.changed_sessions.push(sid);
                    continue;
                }
            }
            let cwd: Option<String> = self
                .conn
                .query_row("SELECT project_dir FROM session WHERE id = ?1", params![sid], |x| x.get(0))
                .optional()
                .ok()
                .flatten()
                .flatten();
            let quote: Option<String> = self
                .conn
                .query_row("SELECT quote FROM conoti_reply WHERE reply_id = ?1", params![reply_id], |x| x.get(0))
                .optional()
                .ok()
                .flatten()
                .flatten();
            let quote_line = match (turn_id, quote.as_deref()) {
                (Some(t), Some(q)) if valid_quote(q) => quote_line_for(&self.conn, t, q),
                _ => None,
            };
            let reply_text = with_quote(quote_line, &reply_text);
            let wrapped = if image {
                wrap_image(&reply_text)
            } else if task {
                wrap_task(&reply_text)
            } else if sched.is_some() {
                wrap_sched(&reply_text)
            } else if desk {
                wrap_desk(&reply_text)
            } else {
                let title: String = turn_id
                    .and_then(|t| {
                        self.conn
                            .query_row("SELECT COALESCE(prompt_text, '') FROM turn WHERE id = ?1", params![t], |x| x.get(0))
                            .optional()
                            .ok()
                            .flatten()
                    })
                    .unwrap_or_default();
                // 앞 요청이 이미지·음성 참고를 붙인 말이면 경로 목록·참고 블록을 떼고 본다
                let title = crate::voice::split_shape(&attach::split_block(&title).0);
                let title = crate::doc::phone_reply(Some(&title)).map(|p| p.1).filter(|b| !b.trim().is_empty()).unwrap_or(title);
                wrap_reply(text::first_line(&title), &kind, &reply_text)
            };
            let block = attach::block(&self.conn, &attach::for_reply(&self.conn, &reply_id));
            // 끝난 음성 대화의 참고 블록(0.13.0, voice.rs) — 입력창·폰 답에만 한 번. 예약에서 온 줄(만들 때 정한 글 그대로)과 답 카드의 답·
            // [답하지 않겠습니다] 고정 문구 줄(답 글 형식·메아리 가림이 그 글을 본다)에는 붙이지 않는다. 첨부 목록 **앞**에(첨부 떼기는 끝에서부터).
            // 붙였다는 표시는 넣기가 끝났을 때만 — 기다림·바쁨이면 다음 틱에 다시 짓는다
            let typed = text::split_quote(&reply_text).1.trim();
            let not_a_request = sched.is_some()
                || image
                || task
                || typed.starts_with(crate::prompt::ANSWER_HEAD)
                || typed == crate::must::DECLINE_NOTE
                || self
                    .conn
                    .query_row(
                        "SELECT EXISTS (SELECT 1 FROM schedule_run WHERE reply_id = ?1) OR EXISTS (SELECT 1 FROM prompt WHERE reply_id = ?1)
                             OR EXISTS (SELECT 1 FROM must_close WHERE reply_id = ?1)",
                        params![reply_id],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(true);
            let voice = if not_a_request { None } else { crate::voice::prepare(&self.conn, &sid, chrono::Utc::now().timestamp_millis()) };
            let wrapped = crate::voice::append(&wrapped, voice.as_ref());
            if reply_text.trim().is_empty() && block.is_none() {
                // 이미지만 붙인 말인데 그 이미지를 지웠다 — 빈 말은 넣지 않는다
                let _ = self.conn.execute(
                    "UPDATE conoti_reply SET state = 'rejected', note = '보낼 내용이 없음(붙인 이미지가 지워짐)' WHERE reply_id = ?1",
                    params![reply_id],
                );
                rep.changed_sessions.push(sid);
                continue;
            }
            let wrapped = attach::append_block(&wrapped, block);
            // 앞 말을 전달하는 동안(백그라운드 세션 멈추기 등 수십 초) 지우거나 취소했을 수 있다 — 넣기 직전에 한 번 더
            let still: bool = self
                .conn
                .query_row("SELECT state = 'delivering' FROM conoti_reply WHERE reply_id = ?1", params![reply_id], |r| r.get(0))
                .unwrap_or(false);
            if !still {
                continue;
            }
            let target = Target { session_id: sid.clone(), cwd };
            busy.insert(sid.clone());
            match deliverer.deliver_opts(&target, &reply_id, &wrapped, Opts { from_desktop: desk, scheduled: sched.is_some() || image || task }) {
                Outcome::Done(how) => {
                    let _ = self.conn.execute(
                        "UPDATE conoti_reply SET state = 'delivered', delivered_at = ?2, note = ?3 WHERE reply_id = ?1",
                        params![reply_id, time::now_iso(), how],
                    );
                    if let Some(v) = &voice {
                        crate::voice::mark_attached(&self.conn, &v.ids, &reply_id, chrono::Utc::now().timestamp_millis());
                    }
                    self.launched.insert(sid.clone(), std::time::Instant::now());
                }
                Outcome::Wait(why) => {
                    if old_note.as_deref() == Some(why.as_str()) {
                        continue;
                    }
                    let _ = self.conn.execute("UPDATE conoti_reply SET note = ?2 WHERE reply_id = ?1", params![reply_id, why]);
                }
                Outcome::Busy(why) => {
                    // 세션이 앞 작업을 하는 중 — 폰 말의 10분 시계를 멈춘다(받은 뒤 3시간 상한은 그대로)
                    if !desk {
                        let _ = self.conn.execute("UPDATE conoti_reply SET wait_from = ?2 WHERE reply_id = ?1", params![reply_id, time::now_iso()]);
                    }
                    if old_note.as_deref() == Some(why.as_str()) {
                        continue;
                    }
                    let _ = self.conn.execute("UPDATE conoti_reply SET note = ?2 WHERE reply_id = ?1", params![reply_id, why]);
                }
                Outcome::Fail(why) => {
                    let _ = self.conn.execute("UPDATE conoti_reply SET state = 'rejected', note = ?2 WHERE reply_id = ?1", params![reply_id, why]);
                }
            }
            rep.changed_sessions.push(sid);
        }
    }

    /// 전달한 답으로 시작된 요청을 대화 기록에서 찾고, 끝나면 handled 로 표시한다.
    fn link_results(&mut self, deliverer: &dyn Deliver, rep: &mut PipelineReport) {
        let rows: Vec<(String, String, String, Option<i64>)> = {
            let Ok(mut st) = self.conn.prepare(
                "SELECT reply_id, session_id, delivered_at, result_turn FROM conoti_reply
                  WHERE state = 'delivered' AND delivered_at >= ?1",
            ) else {
                return;
            };
            let since = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 3 * 86_400_000);
            let Ok(rows) = st.query_map(params![since], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?))) else { return };
            rows.flatten().collect()
        };
        let grace = empty_grace_ms(&self.conn);
        for (reply_id, sid, delivered_at, result_turn) in rows {
            let turn = match result_turn {
                Some(t) => Some(t),
                None => {
                    let from = time::parse(&delivered_at)
                        .map(|d| (d - chrono::Duration::seconds(5)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                        .unwrap_or(delivered_at.clone());
                    let [like_new, like_old] = reply_like();
                    let found: Option<i64> = self
                        .conn
                        .query_row(
                            "SELECT id FROM turn WHERE prompt_at >= ?2 AND (prompt_text LIKE ?3 OR prompt_text LIKE ?4 OR origin IN ('inbox', 'sched', 'image', 'task'))
                               AND (session_id = ?1 OR session_id IN (SELECT id FROM session WHERE first_at >= ?2))
                               AND id NOT IN (SELECT result_turn FROM conoti_reply WHERE result_turn IS NOT NULL)
                             ORDER BY prompt_at LIMIT 1",
                            params![sid, from, like_new, like_old],
                            |x| x.get(0),
                        )
                        .optional()
                        .ok()
                        .flatten();
                    if let Some(t) = found {
                        let _ = self.conn.execute("UPDATE conoti_reply SET result_turn = ?2 WHERE reply_id = ?1", params![reply_id, t]);
                        rep.changed_sessions.push(sid.clone());
                    }
                    found
                }
            };
            let Some(t) = turn else { continue };
            let done: Option<(String, String, bool)> = self
                .conn
                .query_row(
                    "SELECT status, session_id, api_calls = 0 AND TRIM(COALESCE(response_text, '')) = '' FROM turn WHERE id = ?1",
                    params![t],
                    |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)),
                )
                .optional()
                .ok()
                .flatten();
            if let Some((status, tsid, empty)) = done {
                // 모델이 한 마디도 안 한 채 "끝남" — 이어서 띄운 직후의 오판일 수 있다. 잠시는 처리됨으로 넘기지도, 세션을 멈추지도 않는다
                // (멈추면 모델이 움직이기 전에 죽어 답이 끝내 오지 않는다 — 0.10.1 Windows 점검 문제 1). 답이 오면 그때, 끝내 없으면 이 시간 뒤에
                if crate::doc::is_finished(&status) && empty && time::age_ms(&delivered_at).is_some_and(|a| a < grace) {
                    continue;
                }
                if crate::doc::is_finished(&status) {
                    // 유예가 지나도 답이 없으면 처리됨 + 답을 받지 못했다는 안내(폰 "내 답"·PC 전달 기록에 보인다 — note 값만, 필드는 그대로)
                    let _ = if empty && status != "interrupted" {
                        self.conn.execute("UPDATE conoti_reply SET state = 'handled', note = ?2 WHERE reply_id = ?1", params![reply_id, NO_ANSWER_NOTE])
                    } else {
                        self.conn.execute("UPDATE conoti_reply SET state = 'handled' WHERE reply_id = ?1", params![reply_id])
                    };
                    // 백그라운드로 이어서 띄운 세션이면 멈춘다(계속 살아 있으면 다음 답이 막힌다). 단 그 세션에 이 요청보다 뒤의 요청이나
                    // 뒤에 전달된 말이 있으면 그 말이 일하는 중일 수 있다 — 멈추지 않고 표식을 남겨 그 말이 끝날 때 멈춘다(리뷰 필수 1:
                    // 답 없는 말의 유예가 끝나는 틱에 그 사이 같은 세션으로 들어간 다음 말이 끊겼다)
                    let later: bool = self
                        .conn
                        .query_row(
                            "SELECT EXISTS (SELECT 1 FROM turn WHERE session_id = ?1 AND seq > (SELECT seq FROM turn WHERE id = ?2))
                                 OR EXISTS (SELECT 1 FROM conoti_reply WHERE session_id = ?3 AND reply_id <> ?4
                                              AND state = 'delivered' AND delivered_at > ?5)",
                            params![tsid, t, sid, reply_id, delivered_at],
                            |r| r.get(0),
                        )
                        .unwrap_or(true);
                    let bg_key = format!("conoti.bg.{tsid}");
                    if !later {
                        if let Some(short) = db::get_meta(&self.conn, &bg_key) {
                            deliverer.stop_background(&short);
                            let _ = self.conn.execute("DELETE FROM meta WHERE key = ?1", params![bg_key]);
                        }
                    }
                    rep.changed_sessions.push(tsid);
                }
            }
        }
    }
}

/// v3(평문 카드) 시절의 설정값을 지운다. 옛 연결 키(키체인 `com.yeojeonghun.ai-inbox.conoti`)는 건드리지 않는다 —
/// 앱이 다시 서명되면 옛 항목에 손대는 순간 macOS 허용 창이 떠서 이 스레드가 멈춘다. 쓰이지 않는 항목일 뿐이다.
pub fn cleanup_legacy(conn: &Connection) {
    if db::get_meta(conn, "conoti.endpoint").is_none() && db::get_meta(conn, "conoti.connected").is_none() {
        return;
    }
    let _ = conn.execute(
        "DELETE FROM meta WHERE key IN ('conoti.endpoint', 'conoti.connected', 'conoti.connected_at', 'conoti.since',
             'conoti.key_hint', 'conoti.key_version', 'conoti.last_error', 'conoti.last_poll_at', 'conoti.body',
             'conoti.body_blocked')",
        [],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at) VALUES ('s1', '/tmp', '2026-09-24T00:00:00Z', '2026-09-24T00:00:00Z')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES ('s1', 'u1', 1, '2026-09-24T00:00:00Z', '캐시를 지울까요?', 'done')",
            [],
        )
        .unwrap();
        c
    }

    /// 개명(AI Inbox → Conoti AI): 보낼 때는 새 머리말, 읽을 때는 새·옛 둘 다. 옛 머리말은 DB·대화 기록에 영구히 남는다
    #[test]
    fn legacy_headers_are_read_but_never_sent() {
        for h in ALL_HEADERS {
            for other in ALL_HEADERS {
                assert!(h == other || !h.starts_with(other), "머리말끼리 접두사 관계면 strip_prefix 가 잘못 뗀다: {h} / {other}");
            }
            assert!(!h.contains(['%', '_']), "LIKE 특수문자: {h}");
        }
        for h in [REPLY_HEADER, INBOX_HEADER, SCHED_HEADER] {
            assert!(h.contains("Conoti AI") && !h.contains("AI Inbox"), "{h}");
        }
        assert!(wrap_desk("x").starts_with(INBOX_HEADER) && wrap_sched("x").starts_with(SCHED_HEADER) && wrap_reply("t", "text", "x").starts_with(REPLY_HEADER));
        // 옛 머리말도 같은 출처·본문으로
        assert_eq!(strip_header(&format!("{LEGACY_INBOX_HEADER}\n\n옛 말")), Some(("옛 말", "inbox")));
        assert_eq!(strip_header(&format!("{LEGACY_SCHED_HEADER}\n\n옛 예약")), Some(("옛 예약", "sched")));
        assert_eq!(strip_header(&format!("{INBOX_HEADER}\n\n새 말")), Some(("새 말", "inbox")));
        assert_eq!(strip_reply_header(&format!("{LEGACY_REPLY_HEADER}\n요청: x\n\ny")), Some("\n요청: x\n\ny"));
        assert!(is_phone_reply(&wrap_reply("t", "text", "y")));
        for h in ALL_HEADERS {
            assert!(has_app_header(&format!("{h}\n\n본문")), "{h}");
        }
        assert!(!has_app_header("-rf 로 시작하는 글") && strip_header("그냥 말").is_none() && !is_phone_reply("그냥 말"));
        // 폰 문서·화면 풀이도 옛 머리말을 읽는다
        let (title, body) = crate::doc::phone_reply(Some(&format!("{LEGACY_REPLY_HEADER}\n요청: 빌드\n\n배포해 줘"))).unwrap();
        assert_eq!((title.as_deref(), body.as_str()), (Some("빌드"), "배포해 줘"));
        assert_eq!(reply_like(), [format!("{REPLY_HEADER}%"), format!("{LEGACY_REPLY_HEADER}%")]);
    }

    /// 옛 머리말로 들어간 폰 답 요청도 전달한 답과 이어진다(`link_results` 의 SQL LIKE 두 조건)
    #[test]
    fn delivered_reply_links_to_its_turn_with_either_header() {
        let at = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        for (i, prompt) in [format!("{REPLY_HEADER}\n요청: 빌드\n\n새 답"), format!("{LEGACY_REPLY_HEADER}\n요청: 빌드\n\n옛 답"), "터미널에서 친 말".to_string()]
            .into_iter()
            .enumerate()
        {
            let c = mem();
            c.execute(
                "INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, delivered_at) VALUES ('rid-link0001', 's1', 'text', 'x', ?1, 'delivered', ?1)",
                params![at(-10)],
            )
            .unwrap();
            c.execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES ('s1', 'u9', 9, ?1, ?2, 'running')",
                params![at(-8), prompt],
            )
            .unwrap();
            let mut p = Pipeline::new(c);
            let cap = Capture(Default::default());
            p.link_results(&cap, &mut PipelineReport::default());
            let linked: Option<i64> = p.conn.query_row("SELECT result_turn FROM conoti_reply WHERE reply_id = 'rid-link0001'", [], |r| r.get(0)).unwrap();
            assert_eq!(linked.is_some(), i < 2, "{prompt}");
        }
    }

    #[test]
    fn reply_checks() {
        assert!(check_reply_text("계속 진행해").is_ok());
        assert!(check_reply_text("  ").is_err());
        assert!(check_reply_text("a\u{1b}[31m").is_err());
        assert!(check_reply_text(&"가".repeat(4001)).is_err());
        let w = wrap_reply("캐시를 지울까요?", "choice", "1. 지워");
        assert!(w.starts_with(REPLY_HEADER));
        assert!(w.contains("선택: 1. 지워"));
    }

    #[test]
    fn layered_blocks() {
        let c = mem();
        // 세션이 꺼져 있고 이어서 실행이 꺼져 있으면 받지 않는다
        assert_eq!(reply_block(&c, true, "s1"), "offline_no_resume");
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        assert_eq!(reply_block(&c, true, "s1"), "");
        assert_eq!(reply_block(&c, false, "s1"), "device_off");
        c.execute("INSERT INTO conoti_session (session_id, mode) VALUES ('s1', 1)", []).unwrap();
        assert_eq!(reply_block(&c, true, "s1"), "session_blocked");
        c.execute("UPDATE conoti_session SET mode = 0", []).unwrap();
        db::set_meta(&c, "conoti.paused", "1").unwrap();
        assert_eq!(reply_block(&c, true, "s1"), "paused");
        assert_eq!(reply_block(&c, true, "nope"), "paused");
        db::set_meta(&c, "conoti.paused", "0").unwrap();
        assert_eq!(reply_block(&c, true, "nope"), "no_session");
    }

    /// PC 확인 대기가 끝없이 남지 않는다(10-22 실사고) — 받은 지 60분 · 같은 기기가 같은 세션에 뒤에 보낸 말이 들어감 · 확인할 까닭이 없어짐.
    /// 넣지 않고 거절(까닭 한 줄)로 바꾸며 바뀐 세션을 알린다. 까닭이 남은 새 확인 대기 · 예약 줄 · 다른 기기의 말 · 전달 직전 검사가 남긴 확인 대기는 그대로
    #[test]
    fn confirm_waits_do_not_stay_forever() {
        let c = mem();
        for (pid, pubk) in [("d1", "ab"), ("d2", "cd")] {
            c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES (?1, '폰', ?2, 1, 'x')", params![pid, pubk]).unwrap();
        }
        let now = chrono::Utc::now().timestamp_millis();
        let put = |rid: &str, dev: &str, state: &str, min_ago: i64, note: Option<&str>, sched: Option<&str>| {
            let at = time::iso_from_ms(now - min_ago * 60_000);
            c.execute(
                "INSERT INTO conoti_reply (reply_id, session_id, kind, text, created_at, received_at, state, note, device, sched)
                 VALUES (?1, 's1', 'text', 'x', ?2, ?2, ?3, ?4, ?5, ?6)",
                params![rid, at, state, note, dev, sched],
            )
            .unwrap();
        };
        let st = |rid: &str| {
            c.query_row("SELECT state, COALESCE(note, '') FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .unwrap()
        };
        let rej = |note: &str| ("rejected".to_string(), note.to_string());
        // 데스크톱 확인 모드 켬 — 까닭이 남아 있는 동안은 시간·뒤의 말로만 정리한다
        db::set_meta(&c, "conoti.confirm", "1").unwrap();
        put("rid-old-0001", "d1", "confirm", 61, None, None);
        put("rid-new-0001", "d1", "confirm", 5, None, None);
        put("rid-sch-0001", "d1", "confirm", 90, None, Some("k1"));
        put("rid-oth-0001", "d2", "confirm", 4, None, None);
        assert_eq!(expire_confirm(&c, now, true), vec!["s1".to_string()]);
        assert_eq!(st("rid-old-0001"), rej(CONFIRM_STALE_NOTE), "1) 60분 넘은 확인 대기");
        assert_eq!(st("rid-new-0001").0, "confirm");
        assert_eq!(st("rid-sch-0001").0, "confirm", "예약 줄은 예약 쪽 규칙(3시간)으로");
        // 2) 뒤의 말도 확인 대기면 대신하지 않는다 → 같은 기기의 뒤의 말이 들어가면 앞의 확인 대기는 모두 넣지 않는다(다른 기기의 말은 그대로)
        put("rid-cfm-0002", "d1", "confirm", 3, None, None);
        assert!(expire_confirm(&c, now, true).is_empty());
        put("rid-dlv-0001", "d1", "handled", 2, None, None);
        assert_eq!(expire_confirm(&c, now, true), vec!["s1".to_string(), "s1".to_string()]);
        assert_eq!(st("rid-new-0001"), rej(CONFIRM_SUPERSEDED_NOTE));
        assert_eq!(st("rid-cfm-0002"), rej(CONFIRM_SUPERSEDED_NOTE));
        assert_eq!(st("rid-oth-0001").0, "confirm", "다른 기기의 말은 그대로");
        // 3) 확인할 까닭이 없어짐(데스크톱 확인 모드 끔 · 이 기기·세션에 PC 확인 규칙 없음). 전달 직전 검사가 까닭을 남긴 확인 대기는 1·2 로만
        put("rid-gate-0001", "d2", "confirm", 1, Some("서버가 해제한 기기"), None);
        db::set_meta(&c, "conoti.confirm", "0").unwrap();
        expire_confirm(&c, now, false);
        assert_eq!(st("rid-oth-0001"), rej(CONFIRM_UNNEEDED_NOTE));
        assert_eq!(st("rid-gate-0001").0, "confirm");
        assert_eq!(st("rid-sch-0001").0, "confirm");
        // 파이프라인 틱이 부르고 바뀐 세션을 알린다(폰에 바뀜 알림)
        put("rid-old-0003", "d2", "confirm", 70, Some("서버가 해제한 기기"), None);
        let mut p = Pipeline::new(c);
        let rep = p.tick(&Busy);
        assert!(rep.changed_sessions.iter().any(|s| s == "s1"));
        let state: String = p.conn().query_row("SELECT state FROM conoti_reply WHERE reply_id = 'rid-old-0003'", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "rejected");
        assert_eq!(rep.needs_confirm, 2, "남은 확인 대기 = 예약 줄 · 까닭이 남은 새 줄");
    }

    struct Fake;
    impl Deliver for Fake {
        fn deliver(&self, t: &Target, _id: &str, text: &str, from_desktop: bool) -> Outcome {
            if from_desktop {
                assert_eq!(t.session_id, DESK_SID);
                assert_eq!(text, format!("{INBOX_HEADER}\n\n이어서 테스트도 돌려 줘"));
            } else {
                assert_eq!(t.session_id, "s1");
                assert!(text.starts_with(REPLY_HEADER) && text.contains("요청: 캐시를 지울까요?") && text.ends_with("지워 줘"));
            }
            Outcome::Done("시험 전달".into())
        }
    }

    /// 앞 작업이 끝나길 기다리는 세션
    struct Busy;
    impl Deliver for Busy {
        fn deliver(&self, _t: &Target, _id: &str, _text: &str, _d: bool) -> Outcome {
            Outcome::Busy("앞 작업이 끝나면 보냅니다".into())
        }
    }

    /// 세션은 쉬는데 아직 못 넣는 중(연결을 잇는 중 등)
    struct Stuck;
    impl Deliver for Stuck {
        fn deliver(&self, _t: &Target, _id: &str, _text: &str, _d: bool) -> Outcome {
            Outcome::Wait("세션 연결을 잇는 중".into())
        }
    }

    /// 넣은 글을 모아 둔다
    struct Capture(std::sync::Mutex<Vec<String>>);
    impl Deliver for Capture {
        fn deliver(&self, _t: &Target, _id: &str, text: &str, _d: bool) -> Outcome {
            self.0.lock().unwrap().push(text.to_string());
            Outcome::Done("시험 전달".into())
        }
    }

    #[test]
    fn reply_to_a_chosen_turn_carries_a_quote_line() {
        // 한 세션에 요청이 여럿 — 폰에서 앞 요청의 결과를 골라 답장한다
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("UPDATE turn SET response_text = '**캐시 12개**를 찾았어요.\n지울까요?' WHERE seq = 1", []).unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, response_text)
             VALUES ('s1', 'u2', 2, '2026-09-24T00:05:00Z', '로그도 봐 줘', 'running', NULL)",
            [],
        )
        .unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        let first: i64 = c.query_row("SELECT id FROM turn WHERE seq = 1", [], |r| r.get(0)).unwrap();
        // 형식이 틀리거나 대상 없는 답장은 받지 않는다
        assert!(accept_reply(&c, "d1", true, "s1", Some(first), "x", "rid-00000031", &[], Some("title")).is_err());
        assert!(accept_reply(&c, "d1", true, "s1", None, "x", "rid-00000032", &[], Some("response")).is_err());
        accept_reply(&c, "d1", true, "s1", Some(first), "그거 지워 줘", "rid-00000033", &[], Some("response")).unwrap();
        let mut p = Pipeline::new(c);
        let cap = Capture(Default::default());
        p.tick(&cap);
        let sent = cap.0.lock().unwrap().clone();
        assert_eq!(
            sent,
            vec![format!("{REPLY_HEADER}\n요청: 캐시를 지울까요?\n\n답장: #1 결과 「캐시 12개를 찾았어요. 지울까요?」\n\n그거 지워 줘")]
        );
        // 화면이 쓰는 폰 답 풀이 → 답장 줄 풀이
        let (_, body) = crate::doc::phone_reply(Some(&sent[0])).unwrap();
        let (q, rest) = text::split_quote(&body);
        assert_eq!((q.map(|q| (q.seq, q.part)), rest), (Some((1, "response")), "그거 지워 줘"));
    }

    #[test]
    fn desktop_reply_quotes_a_request() {
        let c = mem();
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, '/tmp', '2026-09-24T00:00:00Z', '2026-09-24T00:00:00Z')",
            params![DESK_SID],
        )
        .unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES (?1, 'd1', 4, '2026-09-24T00:00:00Z', ?2, 'done')",
            params![DESK_SID, format!("{}\n\n그 전 요청", text::quote_line(2, "prompt", "더 앞 요청"))],
        )
        .unwrap();
        let t: i64 = c.query_row("SELECT id FROM turn WHERE prompt_uuid = 'd1'", [], |r| r.get(0)).unwrap();
        // 다른 세션의 요청에는 답장할 수 없다
        let other: i64 = c.query_row("SELECT id FROM turn WHERE session_id = 's1'", [], |r| r.get(0)).unwrap();
        assert!(accept_desktop(&c, DESK_SID, "이것도", &[], Some((other, "prompt"))).is_err());
        accept_desktop(&c, DESK_SID, "이것도", &[], Some((t, "prompt"))).unwrap();
        let mut p = Pipeline::new(c);
        let cap = Capture(Default::default());
        p.tick(&cap);
        // 앞 요청의 답장 줄은 발췌에 넣지 않는다
        assert_eq!(cap.0.lock().unwrap().clone(), vec![format!("{INBOX_HEADER}\n\n답장: #4 요청 「그 전 요청」\n\n이것도")]);
    }

    #[test]
    fn phone_reply_waits_through_a_long_job() {
        // 09-25 실사고: 18분 걸린 작업 뒤에 폰에서 이어서 시킨 말이 "오래 기다려도 전달하지 못해"로 버려졌다
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        accept_reply(&c, "d1", true, "s1", None, "지워 줘", "rid-00000011", &[], None).unwrap();
        accept_reply(&c, "d1", true, "s1", None, "그다음 이것도", "rid-00000012", &[], None).unwrap();
        let mut p = Pipeline::new(c);
        p.tick(&Busy);
        // 받은 지 30분 — 그동안 세션은 계속 일했다
        let ago = |min: i64| time::iso_from_ms(chrono::Utc::now().timestamp_millis() - min * 60_000);
        p.conn.execute("UPDATE conoti_reply SET received_at = ?1", params![ago(30)]).unwrap();
        p.tick(&Busy);
        let st = |p: &Pipeline, rid: &str| -> String {
            p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get(0)).unwrap()
        };
        assert_eq!(st(&p, "rid-00000011"), "delivering", "일하는 동안 기다린 시간은 10분에 넣지 않는다");
        assert_eq!(st(&p, "rid-00000012"), "delivering", "앞 말 뒤에 줄 선 말도 같이 기다린다");
        // 작업이 끝나면 들어간다
        p.tick(&Fake);
        assert_eq!(st(&p, "rid-00000011"), "delivered");
    }

    #[test]
    fn phone_reply_expires_when_session_is_free_but_unreachable_or_after_three_hours() {
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        accept_reply(&c, "d1", true, "s1", None, "지워 줘", "rid-00000013", &[], None).unwrap();
        let ago = |min: i64| time::iso_from_ms(chrono::Utc::now().timestamp_millis() - min * 60_000);
        let mut p = Pipeline::new(c);
        // 세션이 일을 마친 지 11분, 그 뒤로 계속 못 넣었다
        p.conn.execute("UPDATE conoti_reply SET received_at = ?1, wait_from = ?2", params![ago(40), ago(11)]).unwrap();
        p.tick(&Stuck);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "rejected");
        // 세션이 계속 일해도 받은 뒤 3시간이 넘으면 넣지 않는다
        p.conn.execute("UPDATE conoti_reply SET state = 'delivering', received_at = ?1, wait_from = ?2", params![ago(181), ago(0)]).unwrap();
        p.tick(&Busy);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "rejected");
    }

    /// 입력창은 실제 세션 ID 형식만 받는다(인자로 claude 에 넘긴다)
    const DESK_SID: &str = "0f0e0d0c-0000-4000-8000-000000000001";

    fn mem_desk() -> Connection {
        let c = mem();
        c.execute(
            "INSERT INTO session (id, project_dir, first_at, last_at) VALUES (?1, '/tmp', '2026-09-24T00:00:00Z', '2026-09-24T00:00:00Z')",
            params![DESK_SID],
        )
        .unwrap();
        c
    }

    #[test]
    fn desktop_message_skips_phone_layers_and_queues() {
        let c = mem_desk();
        // 폰 겹(멈춤·확인·이어서 실행 꺼짐)이 켜져 있어도 데스크톱에서 보낸 말은 들어간다
        db::set_meta(&c, "conoti.paused", "1").unwrap();
        db::set_meta(&c, "conoti.confirm", "1").unwrap();
        assert!(accept_desktop(&c, DESK_SID, "  ", &[], None).is_err());
        assert!(accept_desktop(&c, "0f0e0d0c-0000-4000-8000-00000000ffff", "해 줘", &[], None).is_err());
        assert!(accept_desktop(&c, "s1", "형식이 틀린 세션 ID", &[], None).is_err());
        let r = accept_desktop(&c, DESK_SID, "이어서 테스트도 돌려 줘", &[], None).unwrap();
        assert_eq!(r["state"], "delivering");
        let rid = r["rid"].as_str().unwrap().to_string();
        let mut p = Pipeline::new(c);
        // 세션이 일하는 중이면 기다린다(상태 그대로, 사유만)
        p.tick(&Busy);
        let (st, note): (String, Option<String>) =
            p.conn.query_row("SELECT state, note FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((st.as_str(), note.as_deref()), ("delivering", Some("앞 작업이 끝나면 보냅니다")));
        assert_eq!(outbox_for(&p.conn, DESK_SID).len(), 1);
        p.tick(&Fake);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get(0)).unwrap();
        assert_eq!(st, "delivered");
        // 폰 화면의 "내 답" 목록에는 데스크톱에서 보낸 말이 섞이지 않는다
        assert!(replies_for(&p.conn, DESK_SID, 10).is_empty());
        // 요청으로 잡히면(origin = inbox) 보낸 말 목록에서 빠진다 · 답이 와서 끝나면 처리됨
        p.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin, response_text, api_calls)
                 VALUES (?2, 'u2', 2, ?1, '이어서 테스트도 돌려 줘', 'done', 'inbox', '돌렸습니다', 1)",
                params![time::now_iso(), DESK_SID],
            )
            .unwrap();
        p.tick(&Fake);
        assert!(outbox_for(&p.conn, DESK_SID).is_empty());
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get(0)).unwrap();
        assert_eq!(st, "handled");
    }

    /// 꺼진 세션으로 보내 이어서 띄운 백그라운드 세션 — 멈춘 것만 기록한다
    struct Resumed(std::sync::Mutex<Vec<String>>);
    impl Deliver for Resumed {
        fn deliver(&self, _t: &Target, _id: &str, _text: &str, _d: bool) -> Outcome {
            Outcome::Done("꺼진 세션을 백그라운드로 이어서 실행".into())
        }
        fn stop_background(&self, short: &str) {
            self.0.lock().unwrap().push(short.to_string());
        }
    }

    /// 보내고 이어서 띄운 세션에 대해 "모델이 한 마디도 안 한 채 끝남"을 받으면(수집기 오판·띄우자마자 끝남) 바로 처리됨으로
    /// 넘기고 그 세션을 멈추지 않는다 — 모델이 움직이기 전에 멈춰 답이 끝내 오지 않았다(0.10.1 Windows 점검 문제 1).
    /// 답이 오면 그때 처리됨·멈춤, 1분이 지나도 답이 없으면 처리됨(요청은 "응답 없이 끝남"으로 화면에 남는다).
    #[test]
    fn empty_result_right_after_resume_does_not_stop_the_session() {
        let c = mem_desk();
        let rid = accept_desktop(&c, DESK_SID, "3+3 의 답을 숫자 하나로만", &[], None).unwrap()["rid"].as_str().unwrap().to_string();
        let stops = Resumed(Default::default());
        let mut p = Pipeline::new(c);
        p.tick(&stops);
        db::set_meta(&p.conn, &format!("conoti.bg.{DESK_SID}"), "0f0e0d0c").unwrap();
        let state = |p: &Pipeline| -> String { p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get(0)).unwrap() };
        assert_eq!(state(&p), "delivered");
        // 수집기가 "보낸 순간 끝남 · API 호출 0 · 답 없음"으로 적은 요청
        p.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES (?2, 'u2', 2, ?1, '3+3 의 답을 숫자 하나로만', 'done', 'inbox')",
                params![time::now_iso(), DESK_SID],
            )
            .unwrap();
        p.tick(&stops);
        assert_eq!(state(&p), "delivered", "답이 아직 없으면 처리됨으로 넘기지 않는다");
        assert!(stops.0.lock().unwrap().is_empty(), "모델이 움직이기 전에 세션을 멈추지 않는다");
        // 답이 오면 처리됨 + 백그라운드 세션 멈춤
        p.conn.execute("UPDATE turn SET response_text = '6', api_calls = 1 WHERE prompt_uuid = 'u2'", []).unwrap();
        p.tick(&stops);
        assert_eq!(state(&p), "handled");
        assert_eq!(*stops.0.lock().unwrap(), vec!["0f0e0d0c".to_string()]);

        // 1분이 지나도 답이 없으면 처리됨(멈춤 포함) — 영영 "전달됨"에 머물지 않는다
        let c = mem_desk();
        let rid2 = accept_desktop(&c, DESK_SID, "하나 더", &[], None).unwrap()["rid"].as_str().unwrap().to_string();
        let stops = Resumed(Default::default());
        let mut p = Pipeline::new(c);
        p.tick(&stops);
        let long_ago = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 2 * 60_000);
        p.conn.execute("UPDATE conoti_reply SET delivered_at = ?2 WHERE reply_id = ?1", params![rid2, long_ago]).unwrap();
        db::set_meta(&p.conn, &format!("conoti.bg.{DESK_SID}"), "0f0e0d0c").unwrap();
        p.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES (?2, 'u3', 3, ?1, '하나 더', 'stopped', 'inbox')",
                params![long_ago, DESK_SID],
            )
            .unwrap();
        p.tick(&stops);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid2], |r| r.get(0)).unwrap();
        assert_eq!(st, "handled");
        assert_eq!(stops.0.lock().unwrap().len(), 1);
    }

    /// 답 없이 끝난 말 A 의 유예가 끝나는 틱에, 그 사이 같은 백그라운드 세션으로 들어가 일하는 말 B 를 멈추지 않는다(리뷰 필수 1).
    /// A 는 처리됨(답을 받지 못했다는 안내와 함께)으로 넘기되 세션 멈춤은 B 가 끝날 때로 미룬다
    #[test]
    fn grace_end_of_an_empty_message_does_not_stop_a_later_one() {
        let c = mem_desk();
        let rid1 = accept_desktop(&c, DESK_SID, "첫 말", &[], None).unwrap()["rid"].as_str().unwrap().to_string();
        let stops = Resumed(Default::default());
        let mut p = Pipeline::new(c);
        p.tick(&stops);
        db::set_meta(&p.conn, &format!("conoti.bg.{DESK_SID}"), "0f0e0d0c").unwrap();
        // A: API 오류로 답 없이 끝남(호출 0·답 없음)
        p.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES (?2, 'u1', 2, ?1, '첫 말', 'done', 'inbox')",
                params![time::now_iso(), DESK_SID],
            )
            .unwrap();
        p.tick(&stops);
        // 유예 안에 B 를 보냄 → 같은 백그라운드 세션에서 일하는 중
        let rid2 = accept_desktop(&p.conn, DESK_SID, "둘째 말", &[], None).unwrap()["rid"].as_str().unwrap().to_string();
        p.conn
            .execute("UPDATE conoti_reply SET state = 'delivered', delivered_at = ?2 WHERE reply_id = ?1", params![rid2, time::now_iso()])
            .unwrap();
        p.conn
            .execute(
                "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status, origin) VALUES (?2, 'u2', 3, ?1, '둘째 말', 'running', 'inbox')",
                params![time::now_iso(), DESK_SID],
            )
            .unwrap();
        // A 의 유예가 끝남
        let long_ago = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 2 * 60_000);
        p.conn.execute("UPDATE conoti_reply SET delivered_at = ?2 WHERE reply_id = ?1", params![rid1, long_ago]).unwrap();
        p.tick(&stops);
        let st = |p: &Pipeline, rid: &str| -> (String, Option<String>) {
            p.conn.query_row("SELECT state, note FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        assert_eq!(st(&p, &rid1).0, "handled");
        assert!(stops.0.lock().unwrap().is_empty(), "B 가 일하는 중에 세션을 멈추지 않는다");
        assert_eq!(st(&p, &rid1).1.as_deref(), Some(NO_ANSWER_NOTE), "답을 받지 못했다는 안내(폰·PC 기록에 보인다)");
        // B 가 답을 받고 끝나면 그때 멈춘다
        p.conn.execute("UPDATE turn SET status = 'done', response_text = '네', api_calls = 1 WHERE prompt_uuid = 'u2'", []).unwrap();
        p.tick(&stops);
        assert_eq!(st(&p, &rid2).0, "handled");
        assert_ne!(st(&p, &rid2).1.as_deref(), Some(NO_ANSWER_NOTE));
        assert_eq!(*stops.0.lock().unwrap(), vec!["0f0e0d0c".to_string()]);
    }

    #[test]
    fn one_message_per_session_per_tick() {
        let c = mem_desk();
        accept_desktop(&c, DESK_SID, "이어서 테스트도 돌려 줘", &[], None).unwrap();
        accept_desktop(&c, DESK_SID, "이어서 테스트도 돌려 줘", &[], None).unwrap();
        let mut p = Pipeline::new(c);
        p.tick(&Fake);
        let n: i64 = p.conn.query_row("SELECT COUNT(*) FROM conoti_reply WHERE state = 'delivered'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "두 번째 말은 첫 말이 요청으로 잡힌 뒤에");
    }

    #[test]
    fn inbox_header_round_trip() {
        let w = wrap_desk("  고쳐 줘\n");
        assert_eq!(strip_inbox(&w), Some("고쳐 줘"));
        assert_eq!(strip_inbox("그냥 말"), None);
    }

    #[test]
    fn accept_is_idempotent_and_delivers() {
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        let r = accept_reply(&c, "d1", true, "s1", None, "지워 줘", "rid-00000001", &[], None).unwrap();
        assert_eq!(r["state"], "delivering");
        // 같은 rid 다시 → 같은 결과, 다른 기기가 같은 rid → 거절
        assert_eq!(accept_reply(&c, "d1", true, "s1", None, "딴말", "rid-00000001", &[], None).unwrap()["text"], "지워 줘");
        assert!(accept_reply(&c, "d2", true, "s1", None, "딴말", "rid-00000001", &[], None).is_err());
        assert!(accept_reply(&c, "d1", true, "s1", None, "x", "bad rid!", &[], None).is_err());
        // 전달
        let mut p = Pipeline::new(c);
        let rep = p.tick(&Fake);
        assert_eq!(rep.changed_sessions, vec!["s1".to_string()]);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = 'rid-00000001'", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "delivered");
        assert_eq!(replies_for(&p.conn, "s1", 10).len(), 1);
    }

    #[test]
    fn stale_and_hidden_are_not_delivered() {
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        accept_reply(&c, "d1", true, "s1", None, "지워 줘", "rid-00000009", &[], None).unwrap();
        c.execute("UPDATE conoti_reply SET received_at = '2026-01-01T00:00:00.000Z'", []).unwrap();
        let mut p = Pipeline::new(c);
        p.tick(&Fake);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "rejected");
        p.conn.execute("UPDATE session SET hidden = 1", []).unwrap();
        assert_eq!(reply_block(&p.conn, true, "s1"), "no_session");
    }

    #[test]
    fn blocked_reply_is_recorded_as_rejected() {
        let c = mem();
        let r = accept_reply(&c, "d1", false, "s1", None, "해 줘", "rid-00000002", &[], None).unwrap();
        assert_eq!(r["state"], "rejected");
        assert!(r["note"].as_str().unwrap().contains("기기"));
    }

    fn rows(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM conoti_reply", [], |r| r.get(0)).unwrap()
    }

    /// 보안 점검: 거절한 답은 **저장하지 않는다** — 답을 허용받지 않은 기기가 몇 번을 보내도·없는 세션 id 로 보내도 줄이 늘지 않고
    /// 폰 대화(`replies_for`)에도 쌓이지 않는다. 응답 모양은 예전(state·note·at·atts []·quote null)과 같다(운영 폰 호환)
    #[test]
    fn rejected_replies_are_not_stored() {
        let c = mem();
        let big = "가".repeat(MAX_REPLY_CHARS);
        for i in 0..300 {
            let r = accept_reply(&c, "d1", false, "s1", None, &big, &format!("rid-flood-{i:05}"), &[], None).unwrap();
            assert_eq!(r["state"], "rejected");
            if i == 0 {
                let keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
                assert_eq!(keys, ["rid", "text", "state", "note", "at", "atts", "quote"], "응답 필드는 예전 그대로");
                assert_eq!((r["atts"].clone(), r["quote"].clone()), (json!([]), Value::Null));
                assert!(r["at"].as_str().is_some_and(|a| !a.is_empty()));
            }
        }
        // 없는 세션 id(허용받은 기기여도) · 답장 대상 요청이 없는 세션
        let r = accept_reply(&c, "d1", true, "sess-nope-0001", None, "x", "rid-nosess-0001", &[], None).unwrap();
        assert_eq!((r["state"].as_str(), r["note"].as_str()), (Some("rejected"), Some("세션을 찾을 수 없음")));
        assert_eq!(rows(&c), 0, "거절은 한 줄도 남기지 않는다");
        assert!(replies_for(&c, "s1", 20).is_empty());
        // 같은 rid 를 다시 보내면 다시 판정한다(저장된 첫 결과가 없다) — 허용받은 뒤에는 받는다
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        assert_eq!(accept_reply(&c, "d1", true, "s1", None, "해 줘", "rid-flood-00000", &[], None).unwrap()["state"], "delivering");
        assert_eq!(rows(&c), 1);
    }

    /// 0.10.1 까지 쌓인 거절 줄 정리(마이그레이션 없이): 없는 세션의 거절 줄 · 기기별 상한을 넘는 오래된 거절 줄은 파이프라인 틱이 지우고,
    /// 폰 대화에는 7일 넘은 거절을 싣지 않는다. 받은 답·데스크톱 줄·예약 줄은 그대로
    #[test]
    fn old_rejected_rows_are_pruned_and_hidden() {
        let c = mem();
        let put = |rid: &str, sid: &str, device: &str, state: &str, at: &str, sched: Option<&str>| {
            c.execute(
                "INSERT INTO conoti_reply (reply_id, session_id, kind, text, created_at, received_at, state, note, device, sched)
                 VALUES (?1, ?2, 'text', 'x', ?3, ?3, ?4, '막힘', ?5, ?6)",
                params![rid, sid, at, state, device, sched],
            )
            .unwrap();
        };
        let recent = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 60_000);
        for i in 0..(REJECTED_KEEP_PER_DEVICE + 30) {
            let at = time::iso_from_ms(chrono::Utc::now().timestamp_millis() - 120_000 - i * 1000);
            put(&format!("rid-old-{i:05}"), "s1", "d1", "rejected", &at, None);
        }
        for i in 0..40 {
            put(&format!("rid-ghost-{i:04}"), "sess-ghost-1", "d2", "rejected", &recent, None);
        }
        put("rid-keep-desk-1", "sess-ghost-1", DESKTOP, "rejected", &recent, None);
        put("rid-keep-sched-1", "sess-ghost-1", "d2", "rejected", &recent, Some("sc1_1"));
        put("rid-keep-ok-0001", "s1", "d1", "delivered", "2026-01-01T00:00:00.000Z", None);
        put("rid-week-old-01", "s1", "d3", "rejected", "2026-01-01T00:00:00.000Z", None);
        let before = rows(&c);
        let n = prune_rejected(&c);
        assert_eq!(n, 30 + 40, "기기별 상한을 넘는 30 + 없는 세션 40");
        assert_eq!(rows(&c), before - 70);
        let left = |like: &str| c.query_row("SELECT COUNT(*) FROM conoti_reply WHERE reply_id LIKE ?1", [like], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(left("rid-old-%"), REJECTED_KEEP_PER_DEVICE);
        assert_eq!(left("rid-old-0000%"), 10, "새것부터 남긴다");
        assert_eq!(left("rid-keep-%"), 3, "데스크톱·예약·받은 답은 그대로");
        assert_eq!(prune_rejected(&c), 0, "두 번째는 할 일이 없다");
        // 폰 대화에는 7일 넘은 거절을 싣지 않는다(PC 기록에는 남는다)
        let shown: Vec<String> = replies_for(&c, "s1", 500).iter().map(|v| v["rid"].as_str().unwrap().to_string()).collect();
        assert!(!shown.contains(&"rid-week-old-01".to_string()), "{shown:?}");
        assert_eq!(left("rid-week-old-%"), 1);
        assert!(shown.contains(&"rid-old-00000".to_string()));
    }

    #[test]
    fn confirm_mode_waits_and_device_revocation_blocks_at_delivery() {
        let c = mem();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        db::set_meta(&c, "conoti.confirm", "1").unwrap();
        c.execute("INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES ('d1', '폰', 'ab', 1, 'x')", []).unwrap();
        assert_eq!(accept_reply(&c, "d1", true, "s1", None, "지워 줘", "rid-00000003", &[], None).unwrap()["state"], "confirm");
        // 확인 모드에서 허용 없이 delivering 이 된 답은 확인 대기로 되돌린다
        c.execute("UPDATE conoti_reply SET state = 'delivering'", []).unwrap();
        let mut p = Pipeline::new(c);
        p.tick(&Fake);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "confirm");
        let c = p.conn;
        // 허용한 뒤 전달 직전에 기기 허용을 껐다면 막는다
        c.execute("UPDATE conoti_reply SET state = 'delivering', acked = 'approved'", []).unwrap();
        c.execute("UPDATE relay_device SET can_reply = 0", []).unwrap();
        let mut p = Pipeline::new(c);
        p.tick(&Fake);
        let st: String = p.conn.query_row("SELECT state FROM conoti_reply", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "rejected");
    }
}
