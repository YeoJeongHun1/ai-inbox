//! 반드시 답해야 할 사항(0.12.0) — 세션이 사람의 **결정**을 기다리는 것을 한 목록으로 모으고, **답이 세션에 전달되거나 사람이 명시적으로
//! [답하지 않겠습니다]를 고르기 전까지** 남긴다. 저절로 닫히는 것은 세션이 끝났거나 요청이 만료·터미널에서 먼저 처리된 경우뿐이고, 그 까닭은 카드에 남는다.
//!
//! 읽음 · 카드 접기 · 모두 읽음 · 보관 · 목록 정리는 이 목록을 바꾸지 않는다 — 그 기능들이 만지는 열(`turn.read_at`·`session.hidden`·`archived_at`)을
//! 여기서는 보지 않는다(시험 `must_tests` 가 지킨다). PC 의 목록 정리(`archive::tidy_candidates`)는 열린 항목이 있는 세션을 후보에서 뺀다(폰 rpc 는 예전 그대로).
//!
//! 항목 네 갈래 — 열쇠 `p:<훅 요청 id>` · `t:<요청 id>` · `w:<요청 id>:<도구 단계>`:
//! - `allow`·`choice` — 훅(`ai-inbox permit`)으로 받은 허용 확인·질문 도구(`prompt` 표 `state='waiting'`). 닫힘 = 훅 요청이 끝남(답 · 거부 · 터미널로
//!   넘김 · 시간 초과 · 세션 끝 · 터미널 선처리 — 까닭은 `prompt.state`, 카드가 2분 보인다). [답하지 않겠습니다] = 훅에 거부(`decline` →
//!   deny + [`DECLINE_NOTE`]).
//! - `text` — 끝난 응답 끝의 **명백한 결정 요청**(판정 범위 — [`decision_ask`]: 번호·선택지가 붙은 물음 · "고르세요/정해 주세요" ·
//!   "진행할까요?/배포할까요?" 같은 실행 여부 · 설문). "…있나요?"·"확인해 보시겠어요?"·"Should I also…?" 같은 일반 물음은 '!' 가 아니다
//!   (기존 "답 필요" 표시만 — `turn.needs_input`). 닫힘([`closure_of`]): 사람이 닫음(`must_close`) · 그 결과에 **명시적으로 답장한 말**
//!   (`conoti_reply.quote` 가 있는 줄 — 답 카드 · 입력창의 답장 · 폰의 답장)이 세션에 전달됨 · /clear 로 끝남 · SessionEnd · 터미널에서 친 다음 요청
//!   (`origin='human'` 이고 물음이 끝난 뒤에 시작 — 물음보다 먼저 시작한 대기열 요청은 건너뛰고 그 뒤 요청까지 본다).**답장 대상 없이 보낸 말(입력창·폰의 새 요청 · 예약 발사 · 대기열의 다음 작업)은 닫지 않는다**
//!   (닫힘 규칙 — 이 줄들도 `turn_id` 에 세션의 마지막 요청을 달지만 답이 아니다). [답하지 않겠습니다] = 기존 답장 경로
//!   (`conoti::accept_desktop`, 그 결과에 답장)로 [`DECLINE_NOTE`] 한 줄 · 또는 알리지 않고 닫기(오탐·터미널에서 이미 답함).
//! - `wait` — 훅이 받지 못한 확인 창(켜진 세션의 `turn.status='waiting'` · 또는 요청은 기다리지 않는데 세션 등록부가 확인 창을 기다림
//!   `session.live_status='waiting'` — 훅이 넘긴 백그라운드 하위 에이전트의 창 [`registry_waits`] · 무엇을 묻는지·왜 못 받았는지는 [`crate::wait_cause`]). 닫힘 = 상태가 바뀜 ·
//!   알리지 않고 닫기(앱에서 세션에 알릴 길이 없다 — 터미널 창은 그대로). 알리지 않고 닫은 확인 창은 다시 열지 않는다(쉼 알림 등 다른 알림에
//!   다시 열리지 않게 — 열쇠는 요청 ID + 그때 기다리던 도구 단계 `must_close.step`). 같은 요청이라도 다음 도구가 확인 창을 띄우거나,
//!   다음 요청이 띄우면 새 항목이다.
//!
//! **닫힘의 열쇠는 요청 ID**(`turn.prompt_uuid` + 세션 — 다시 쓰이지 않는다). 요청 번호(`turn.id`, AUTOINCREMENT 없는 rowid)는 세션을 지운 뒤
//! 다른 세션의 새 요청이 다시 받을 수 있어, 번호만으로 닫힘을 찾으면 남의 물음이 저절로 닫혔다. 세션을 지우면 그 세션의 닫힘 기록(사유 포함)도 지운다.
//!
//! 판정은 한 번만(성능): 본문 물음마다 결정 요청 여부·묻는 줄·닫힌 까닭을 `must_turn` 에 남기고, 같은 요청(요청 ID · 끝 시각 · 규칙 판 [`RULE`])이면
//! 다시 읽지 않는다. 닫힘은 한 번 닫히면 그대로다(보낸 말 줄을 지우거나 /clear 표시가 풀려도 · 규칙 판이 바뀌어도 다시 열지 않는다). 남은 것은 열린 결정
//! 요청뿐이라 갱신마다 그것만 다시 본다. 저장은 실패해도 된다(다음에 다시 계산) — 잠금을 오래 기다리지 않는다.
//!
//! 이 기능을 처음 켠 때(`meta.must_since`, `db::migrate`) 전에 시작한 요청의 물음은 세지 않는다 — 옛 기록이 한꺼번에 '!' 가 되지 않게.
//! 폰 rpc 에는 아무것도 싣지 않는다(데스크톱만).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::{db, prompt, text, time};

/// [답하지 않겠습니다]를 세션에 알리는 고정 문구 — 본문 물음은 사용자 말 한 줄로, 훅 요청(허용 확인·질문 도구)은 거부 메시지로 **같은 글**을 보낸다.
/// **이 질문에만 한정한다** — 지금 하는 다른 작업을 멈추게 하지 않고, "가능한 범위에서 진행"을 권하지 않는다(꺼진 세션을 이어서 실행했을 때 새 작업을 벌이지 않게).
/// 화면(`src/must.ts` `DECLINE_NOTE`)이 확인 단계에 그대로 보인다(시험이 두 글을 대조한다)
pub const DECLINE_NOTE: &str = "(사용자가 이 질문에는 답하지 않기로 했습니다 — 이 질문에 대해서만, 답을 가정해 진행하지 마세요. 다른 작업을 멈추라는 뜻은 아닙니다)";
/// 사유 한 줄 상한(글자) — **가린 뒤에** 자른다
pub const REASON_MAX: usize = 200;
/// 사유 입력 상한(글자) — 화면 입력칸은 이만큼 받는다(붙여넣은 글을 입력칸이 먼저 200자로 자르면 경계에 걸친 값이 가려지지 않았다). 넘으면 거절
pub const REASON_INPUT_MAX: usize = 4_000;
/// 이 기능을 처음 켠 때(meta)
pub const SINCE_KEY: &str = "must_since";
/// 판정 규칙 판 — 결정 요청 판정([`decision_ask`])이나 닫힘 규칙을 바꾸면 올린다. 판이 다른 판정(`must_turn`)은 결정 요청인지 다시 가린다 —
/// **저장한 닫힘은 그대로 둔다**(한 번 닫힌 물음은 판이 바뀌어도 다시 열지 않는다 · 보낸 말 줄을 지웠어도). 2 = 되돌릴 수 없는 작업 확인·이름·위치·시각 고르기를
/// 더하고 맺음말("Let me know which other…" · "Shall I continue…?")을 뺐다 · 예약에서 온 답장도 그 물음 뒤에 만든 예약이면 답으로 본다.
/// 3 = 판정 표현을 **묻는 문장 안에서만** 본다(앞 문장의 서술이 끌어가던 오탐) · 사실을 묻는 물음은 고르기 술어까지 본다 · "계속할까요?"·제안해도 되는지는 뺐고
/// "Want me to commit and push?"·"푸시까지 할까요?"·"…지울게요. 괜찮으시죠?"·"Can you confirm I should drop …?"를 더했다.
/// 4 = 판정을 세 단계로 나눴다(되돌릴 수 없는 작업 확인 → 맺음말·제안 → 고르기·정하기 — [`Stage`]) · 앞 문장이 끄는 동의는 운영·DB·브랜치 같은 좁은 목록만 ·
/// "어떤 부분을 더 설명해 드릴까요?"·"README 업데이트까지 할까요?"는 빼고 "Which do we keep?"·"Which port, 3000 or 8080?"·"배포할까요? 알려 주세요."·
/// 인라인 코드의 명령("`git push origin main` 할까요?")을 더했다.
/// 5 = 맺음말 표지는 고르기 구조(선택지 나열 · 어느 쪽 · 어떤 걸로 · which + 고르기 술어)가 없을 때만 본다("필요하면 둘 다 할 수 있는데, 우선 어느 쪽을 먼저 할까요?") ·
/// "강제 푸시를 계속 진행해도 될까요?"·"Shall I continue with the force-push?"·"운영에도 반영할까요?"·"운영 DB 를 초기화합니다. 괜찮으세요?"·반말·번역투를 더하고
/// 인라인 코드의 명령은 그 명령을 실행하겠다는 동의일 때만("`a` 와 `b` 의 차이를 설명해 드릴까요?" 는 아님) · 맨 would·"OK to you" 는 고르기·실행 여부가 아니다.
/// 목록 줄에 명령을 그대로 보인다(비밀이 든 것은 `x`).
/// 6 = 판정은 그대로(판정 단계 지문이 판 5 와 같다) · 목록 줄의 인라인 코드는 기본 `x`, 허용 목록 꼴의 명령만 보인다(판 5 가 저장한 줄에 비밀이 보일 수 있어
/// 판을 올려 새로 쓴다 — 열린 물음은 다시 가리고 닫힌 물음은 줄을 지운다) · 판정 지문에 판정 절의 코드(키워드 상수·정규식·목록 줄 코드)를 넣었다.
/// 7 = 판정은 그대로(판정 단계 지문이 판 5·6 과 같다) · 목록 줄 가림을 고쳤다([`list_line`] — 코드 밖 글의 값(민감 낱말 뒤 · 비밀번호 꼴 · 긴 숫자열),
/// 백틱 묶음 수로 짝 찾기(N겹 · 닫히지 않음 · 줄을 넘음 · 4천 자 꼬리로 잘린 앞부분), 허용 목록 꼴 명령의 인자는 흔한 이름만) · 지문이 목록 줄 코드와
/// 그것이 부르는 다른 파일의 함수·낱말 표까지 본다. 판이 바뀌면 판정 대상에서 빠진 옛 행의 줄도 지운다([`forget_old_lines`]).
/// 8 = 판정은 그대로(판정 단계 지문이 판 5·6·7 과 같다) · 목록 줄을 값마다 가리지 않고 줄 단위로 — 민감한 줄(민감 낱말 · 비밀 꼴 값 · 쌍 꼴 ·
/// 코드 밖의 값 붙는 옵션)은 고정 문구([`SAFE_LINE`]), 그 밖의 줄은 코드 조각만 `x`(판 7 의 값 가림이 평범한 줄을 망가뜨렸다) · 코드 짝은 문단에서
/// 양쪽으로 지어 어긋나면 넓게 가리고, 4천 자 넘는 응답은 전체에서 묻는 줄의 문단을 본다 · 지문에 `ask_raw` 가 부르는 `text.rs` 헬퍼를 넣었다.
/// 판정 결과의 지문은 시험이 판마다 기록한다(`must_tests::RULE_PRINTS` · 봉인 `RULE_SEALS` · 확정 기록 `RULE_HISTORY`)
pub const RULE: i64 = 8;
/// 터미널 확인 창(`wait`) — 앱에서 답한 훅 요청이 막 끝난 세션은 이만큼 기다린다(수집기가 상태를 고치기 전 깜박임)
const WAIT_SETTLE_MS: i64 = 20_000;
/// 답 줄이 물음보다 조금 먼저 기록된 것으로 보이는 시계 차이 허용
const CLOCK_SLACK_MS: i64 = 2_000;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("regex"))
}

/// [`re`] 와 같되 다른 상수를 끼워 지은 패턴 — 패턴 글은 처음 한 번만 짓는다
fn re_built(cell: &'static OnceLock<Regex>, pat: impl FnOnce() -> String) -> &'static Regex {
    cell.get_or_init(|| Regex::new(&pat()).expect("regex"))
}

/// 열린 항목 하나
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    /// `p:<id>` · `t:<요청 id>` · `w:<요청 id>:<도구 단계>`(화면이 본 확인 창)
    pub key: String,
    /// allow · choice · text · wait
    pub kind: &'static str,
    pub session_id: String,
    pub session_name: String,
    pub turn_id: Option<i64>,
    /// 요청 번호(대화의 #N)
    pub seq: Option<i64>,
    pub prompt_id: Option<String>,
    /// 기다리기 시작한 때(ISO) — 오래된 것 먼저
    pub since: String,
    /// 한 줄 요약 — 묻는 줄(text) · 도구 이름(allow) · 질문 수(choice) · 확인 창 종류(wait)
    pub summary: String,
    /// 세션의 마지막 요청인가 — 아니면 "이전 요청 #N 의 답 필요"
    pub latest: bool,
    /// 보낸 답(명시적 답장)이 세션에 전달되기를 기다린다(아직 닫히지 않음)
    pub sending: bool,
    /// 보관한 세션의 항목(목록엔 없지만 여기엔 남는다)
    pub archived: bool,
    /// 세션 프로세스가 떠 있나 — 꺼져 있으면 답·알림을 보낼 때 세션을 이어서 실행한다(화면은 [답하지 않겠습니다]의 기본을 "알리지 않고 닫기"로)
    pub live: bool,
    /// 이 물음 뒤에 사람이 입력창·폰으로 그 세션에 말을 보낸 적이 있다(본문 물음만) — 이미 답했을 수 있으니 화면은 [답하지 않겠습니다]의 기본을
    /// "알리지 않고 닫기"로(알리기는 사람이 고를 때만). 예약 발사·[답하지 않겠습니다]의 알림 줄·보내지 못한 줄·PC 확인을 기다리는 폰 답은 세지 않는다
    pub replied: bool,
    /// 응답 끝(본문 물음만, `session_view` 에서만) — 화면이 선택지·설문 칸을 짓는다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<String>,
    /// 터미널 확인 창(`wait`)만 — 앱이 받지 못한 까닭(`wait_cause::Probe::cause`: cu_access · plan · ask_shape · no_hook · expired · passed ·
    /// no_request · unknown). 화면이 까닭마다 안내를 고른다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<&'static str>,
    /// 터미널 확인 창(`wait`)만 — 하위 에이전트가 띄운 창이면 그 종류
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// 터미널 확인 창(`wait`)만 — 앱이 받았다가 기다린 시간이 지나 넘긴 창(`expired`)이면 그 시간(초)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_s: Option<i64>,
}

/// 닫힌 본문 물음·훅 거절 — 카드에 까닭을 남긴다
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Closed {
    pub turn_id: Option<i64>,
    pub prompt_id: Option<String>,
    /// answer(답이 전달됨) · decline(답하지 않기 — 세션에 알림) · quiet(알리지 않고 닫음) · clear(/clear) · end(세션 끝) · terminal(터미널의 다음 요청)
    pub how: &'static str,
    pub at: Option<String>,
    pub reason: Option<String>,
    pub note: Option<String>,
    /// decline 의 고정 문구 줄 상태(delivering · delivered · handled · rejected · confirm) — 없으면 null
    pub delivery: Option<String>,
    /// terminal: 닫은 다음 요청 번호
    pub next_seq: Option<i64>,
    pub by: Option<String>,
}

/// 대화 화면 한 세션 몫
#[derive(Serialize, Clone, Debug, Default)]
pub struct SessionView {
    pub items: Vec<Item>,
    pub closed: Vec<Closed>,
}

/// 이 기능을 처음 켠 때 — 없으면(마이그레이션 전 연결) 지금으로 남긴다
pub fn since(conn: &Connection) -> String {
    if let Some(v) = db::get_meta(conn, SINCE_KEY) {
        return v;
    }
    let now = time::now_iso();
    let _ = conn.execute("INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)", params![SINCE_KEY, now]);
    db::get_meta(conn, SINCE_KEY).unwrap_or(now)
}

fn ms(s: Option<&str>) -> Option<i64> {
    s.and_then(time::ms_of_iso)
}

// ── 사유 가림 ─────────────────────────────────────────────────────────────────

/// 사유 한 줄 — **가린 뒤에** 200자로 자른다(자른 뒤 가리면 경계에 걸친 토큰·카드번호의 앞부분이 남았다).
/// 순서: 한 줄로 고르기([`normalize`] — 보이지 않는 글자 빼기 · 전각 숫자 · 여러 줄표) → 키·토큰·비밀번호 꼴(`text::redact`) →
/// 민감해 보이는 낱말(`prompt::is_sensitive`)이 있으면 **값처럼 보이는 낱말만**([`mask_value_tokens`] — 예전 개발 판은 사유 전체를 가려 "토큰 만료"·"주민센터"까지 지웠다) →
/// 긴 숫자열(8자리 이상 — 계좌·카드·전화, 날짜·버전은 빼고 [`mask_digit_runs`]) → 자르기. 빈 사유는 None. 화면 미리보기(`src/must.ts` `reasonShown`)도 같은 순서다.
/// 입력은 자르지 않고 통째로 가린다 — 입력 상한([`REASON_INPUT_MAX`])은 [`decline`] 이 거절로 지킨다
pub fn clean_reason(raw: Option<&str>) -> Option<String> {
    let flat = normalize(raw?);
    if flat.is_empty() {
        return None;
    }
    let mut s = text::redact(&flat);
    if prompt::is_sensitive(&flat) {
        s = mask_value_tokens(&s);
    }
    Some(text::clip(&mask_digit_runs(&s), REASON_MAX))
}

/// 보이지 않는 글자(폭 없는 공백·이음 · 방향 표시 · 소프트 하이픈 등) — 숫자 사이에 끼워 가림을 피하지 못하게 판정 전에 뺀다
fn invisible(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// 사유 한 줄로 고르기 — 보이지 않는 글자를 빼고, 전각 숫자는 보통 숫자로, 여러 가지 줄표(‐‑‒–—―−﹘﹣－)는 '-' 로, 공백·줄바꿈은 한 칸으로, 제어 문자는 뺀다
pub fn normalize(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| match c {
            '\u{FF10}'..='\u{FF19}' => char::from(b'0' + (c as u32 - 0xFF10) as u8),
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{FE58}' | '\u{FE63}' | '\u{FF0D}' => '-',
            _ => c,
        })
        .collect();
    let flat: String = mapped.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect();
    flat.trim().to_string()
}

/// 숫자 사이에 끼어도 이어진 것으로 보는 구분자 — 한 자리에 최대 [`SEP_MAX`] 글자(" - " · " -- " 까지)
fn digit_sep(c: char) -> bool {
    matches!(c, '-' | ' ' | '.' | '_' | '/' | ',')
}
const SEP_MAX: usize = 5;

/// 1900~2099 년
fn year(s: &str) -> bool {
    s.len() == 4 && (s.starts_with("19") || s.starts_with("20"))
}

/// 날짜 8자리(YYYYMMDD)
fn compact_date(s: &str) -> bool {
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().unwrap_or(0);
    s.len() == 8 && year(&s[..4]) && (1..=12).contains(&num(4..6)) && (1..=31).contains(&num(6..8))
}

/// 숫자열 바로 앞에 붙은 민감 낱말 — 그 숫자는 날짜·버전 꼴이어도 가린다(가림 우선: "암호 20000101" · "PIN:20000101" · "비밀번호는 19991231").
/// 영문 낱말은 앞이 영문·숫자가 아닐 때만("barcode" 의 code 는 아니다)
const SECRET_LEAD: &[&str] = &[
    "암호", "패스워드", "비밀번호", "비번", "코드", "번호", "인증", "토큰", "시크릿", "키", "카드", "계좌", "pin", "otp", "pw", "pwd", "password", "passcode",
    "passphrase", "code", "token", "secret", "key", "card", "account",
];

/// [`secret_lead`] 에 넘길 앞 글자 — 숫자열 바로 앞의 구분자(공백·`:`·`=`·`#`)를 건너뛴 자리에서 16자(가장 긴 낱말 10자 + 조사 2자 + 영문 경계 1자).
/// 앞 글 전체를 넘기면 숫자열마다 처음부터 다시 모아 긴 입력에서 입력 길이의 제곱만큼 걸렸다(화면 `src/must.ts` `leadWindow` 와 같다)
fn lead_window(cs: &[char], i: usize) -> &[char] {
    const LEAD_WINDOW: usize = 16;
    let mut e = i;
    while e > 0 && (cs[e - 1].is_whitespace() || matches!(cs[e - 1], ':' | '=' | '#' | '：')) {
        e -= 1;
    }
    &cs[e.saturating_sub(LEAD_WINDOW)..i]
}

/// 숫자열 앞(`before`)이 민감 낱말로 끝나나 — 사이의 공백·`:`·`=`·`#` 과 낱말에 붙은 조사(은·는·이·가·을·를·도·로·으로·의) 하나는 건너뛴다
fn secret_lead(before: &[char]) -> bool {
    let raw: String = before.iter().collect();
    let t = raw.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '#' | '：')).to_ascii_lowercase();
    let mut cands = vec![t.as_str()];
    if let Some(w) = ["으로", "은", "는", "이", "가", "을", "를", "도", "로", "의"].iter().find_map(|p| t.strip_suffix(p)) {
        cands.push(w);
    }
    cands.iter().any(|w| {
        SECRET_LEAD.iter().any(|k| {
            w.ends_with(k) && (!k.is_ascii() || w[..w.len() - k.len()].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric()))
        })
    })
}

/// 같은 구분자(-·.·/)로 이은 세 무리가 날짜인가 — 연.월.일(2026.10.05) · 일.월.연(05.10.2026) · 월/일/연(10/05/2026)
fn date3(a: &str, b: &str, c: &str) -> bool {
    let num = |s: &str| s.parse::<u32>().unwrap_or(0);
    let small = |x: &str, y: &str| x.len() <= 2 && y.len() <= 2;
    (year(a) && small(b, c) && (1..=12).contains(&num(b)) && (1..=31).contains(&num(c)))
        || (year(c) && small(a, b) && (1..=31).contains(&num(a)) && (1..=31).contains(&num(b)) && (num(a) <= 12 || num(b) <= 12))
}

/// 세지 않는 무리 표시 — 날짜(YYYY-MM-DD · YYYY.MM.DD · YYYY/MM/DD · DD.MM.YYYY · MM/DD/YYYY, 같은 구분자 · 홀로 선 YYYYMMDD) · 연도 범위(2025-2026, 무리 둘뿐일 때) ·
/// 버전·IP('.' 로만 이은 무리가 모두 3자리 이하이고, 합쳐 8자리 미만이거나 넷이 모두 255 이하인 IPv4). "010.123.4567"·"123.456.789.012" 는 세어 가린다.
/// 바로 앞에 민감 낱말이 붙은 숫자열([`secret_lead`]) · 같은 구분자(-·.·/)로 넷 이상 이어지고 4자리 무리가 있으며 합이 11자리 이상인 숫자열
/// (계좌·카드 길이 — "11-22-2019-3344" · "110-11-22-2019" 의 날짜 꼴)은 아무것도 빼지 않는다(가림 우선).
/// 다만 연-월-일로 **시작**하고 뒤가 4자리 이하 무리 한둘(시각·순번)뿐인 것("backup-2026-10-05-1530.sql" · "log_2026-10-05-001" · "2026/10/05/1530")은 파일 이름·시각이다
fn safe_groups(groups: &[String], seps: &[String], secret: bool) -> Vec<bool> {
    let n = groups.len();
    let mut safe = vec![false; n];
    if secret {
        return safe;
    }
    let total: usize = groups.iter().map(String::len).sum();
    let dated_name = (4..=5).contains(&n) && date3(&groups[0], &groups[1], &groups[2]) && year(&groups[0]) && groups[3..].iter().all(|g| g.len() <= 4);
    if n >= 4 && seps.iter().all(|s| s == &seps[0]) && matches!(seps[0].as_str(), "-" | "." | "/") && groups.iter().any(|g| g.len() >= 4) && total >= 11 && !dated_name {
        return safe;
    }
    let num = |s: &str| s.parse::<u32>().unwrap_or(0);
    if n == 1 && compact_date(&groups[0]) {
        return vec![true];
    }
    if n == 2 && year(&groups[0]) && year(&groups[1]) && seps[0].trim() == "-" {
        return vec![true, true];
    }
    let mut a = 0;
    while a + 2 < n {
        if seps[a] == seps[a + 1] && matches!(seps[a].as_str(), "-" | "." | "/") && date3(&groups[a], &groups[a + 1], &groups[a + 2]) {
            safe[a] = true;
            safe[a + 1] = true;
            safe[a + 2] = true;
            a += 3;
        } else {
            a += 1;
        }
    }
    let mut a = 0;
    while a < n {
        if safe[a] {
            a += 1;
            continue;
        }
        // '.' 로만 이어진 무리(길이와 상관없이 끝까지) — 하나라도 4자리 이상이면 버전·IP 가 아니다
        let mut b = a;
        while b + 1 < n && !safe[b + 1] && seps[b] == "." {
            b += 1;
        }
        let run = &groups[a..=b];
        let short = run.iter().all(|g| g.len() <= 3);
        let digits: usize = run.iter().map(String::len).sum();
        let ipv4 = run.len() == 4 && run.iter().all(|g| num(g) <= 255);
        if b > a && short && (digits < 8 || ipv4) {
            for x in safe.iter_mut().take(b + 1).skip(a) {
                *x = true;
            }
        }
        a = b + 1;
    }
    safe
}

/// 숫자 8자리 이상이 이어진 토막(사이의 구분자 `-`·공백·`.`·`_`·`/`·`,` 최대 5글자는 이어진 것으로)을 가린다. 날짜·버전·IP 무리는 세지 않고 토막을 끊는다
/// ("2026-10-05 1.2.3"·"20261005"·"05.10.2026"·"192.168.0.1" 은 그대로, "010 - 1234 - 5678"·"4111 -- 1111"·"010.123.4567"·"1234_5678_9012"·"110/234/567890" 은 가림).
/// 민감 낱말 바로 뒤("암호 20000101" · "코드 2026-10-05")는 날짜 꼴이어도 가린다
pub fn mask_digit_runs(s: &str) -> String {
    mask_digit_runs_as(s, "[숫자 가림]")
}

/// [`mask_digit_runs`] 의 가림 표시를 고른다 — 목록 줄은 `x`
fn mask_digit_runs_as(s: &str, mark: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        if !cs[i].is_ascii_digit() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut seps: Vec<String> = Vec::new();
        let mut j = i;
        loop {
            let gs = j;
            while j < cs.len() && cs[j].is_ascii_digit() {
                j += 1;
            }
            spans.push((gs, j));
            let mut k = j;
            while k < cs.len() && k - j < SEP_MAX && digit_sep(cs[k]) {
                k += 1;
            }
            if k > j && k < cs.len() && cs[k].is_ascii_digit() {
                seps.push(cs[j..k].iter().collect());
                j = k;
            } else {
                break;
            }
        }
        let groups: Vec<String> = spans.iter().map(|&(a, b)| cs[a..b].iter().collect()).collect();
        let safe = safe_groups(&groups, &seps, secret_lead(lead_window(&cs, i)));
        let mut cursor = i;
        let mut g = 0;
        while g < spans.len() {
            if safe[g] {
                out.extend(&cs[cursor..spans[g].1]);
                cursor = spans[g].1;
                g += 1;
                continue;
            }
            let mut h = g;
            let mut digits = 0;
            while h < spans.len() && !safe[h] {
                digits += spans[h].1 - spans[h].0;
                h += 1;
            }
            out.extend(&cs[cursor..spans[g].0]);
            if digits >= 8 {
                out.push_str(mark);
            } else {
                out.extend(&cs[spans[g].0..spans[h - 1].1]);
            }
            cursor = spans[h - 1].1;
            g = h;
        }
        i = cursor;
    }
    out
}

fn edge_punct(c: char) -> bool {
    ".,;:!?()[]{}<>\"'「」『』“”‘’".contains(c)
}

/// 날짜(YYYY-MM-DD · YYYY.MM.DD · YYYY/MM/DD, 같은 구분자) · 버전(1.2.3 · v10.15.7)
fn date_or_version(core: &str) -> bool {
    static DATE: OnceLock<Regex> = OnceLock::new();
    static VER: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(&DATE, r"^(?:19|20)\d{2}([-./])(\d{1,2})([-./])(\d{1,2})$").captures(core) {
        let num = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        if c[1] == c[3] && (1..=12).contains(&num(2)) && (1..=31).contains(&num(4)) {
            return true;
        }
    }
    re(&VER, r"^v?\d{1,3}(?:\.\d{1,3})+$").is_match(core)
}

/// 값처럼 보이는 낱말인가 — 숫자 4개 이상 · 두 자리 이상 숫자만(조사가 붙어도 — "PIN 12" · "12야") · 한글 없는 4자 이상 낱말에 숫자나 기호 ·
/// 12자 이상 키 꼴. 날짜·버전과 "10번"·"2자리"·"30분" 같은 수량은 아니다(민감 낱말이 있는 사유에서만 쓴다)
fn value_like(core: &str) -> bool {
    static KEY: OnceLock<Regex> = OnceLock::new();
    static SHORT: OnceLock<Regex> = OnceLock::new();
    if date_or_version(core) {
        return false;
    }
    let digits = core.chars().filter(char::is_ascii_digit).count();
    if digits >= 4 {
        return true;
    }
    if re(&SHORT, r"^\d{2,}(?:은|는|이|가|을|를|야|요|이야|이고|이며|입니다|이에요|예요|임|로|으로|와|과|랑|이랑)?$").is_match(core) {
        return true;
    }
    if core.chars().any(|c| ('\u{3131}'..='\u{318E}').contains(&c) || ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
        return false;
    }
    let n = core.chars().count();
    if n >= 4 && (digits > 0 || core.chars().any(|c| "!@#$%^&*+=_~".contains(c))) {
        return true;
    }
    n >= 12 && re(&KEY, r"^[A-Za-z0-9_\-+/=.]+$").is_match(core)
}

/// 민감 낱말("비밀번호"·"토큰"·"PIN" …)이 있는 사유 — 사유 전체가 아니라 **값처럼 보이는 낱말만** `[가림]`(앞뒤 문장부호는 남긴다)
pub fn mask_value_tokens(s: &str) -> String {
    s.split(' ')
        .map(|tok| {
            let cs: Vec<char> = tok.chars().collect();
            let (mut st, mut en) = (0, cs.len());
            while st < en && edge_punct(cs[st]) {
                st += 1;
            }
            while en > st && edge_punct(cs[en - 1]) {
                en -= 1;
            }
            let core: String = cs[st..en].iter().collect();
            if core.is_empty() || core.contains("[가림]") || !value_like(&core) {
                return tok.to_string();
            }
            let mut out: String = cs[..st].iter().collect();
            out.push_str("[가림]");
            out.extend(&cs[en..]);
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ── 목록 줄 — 묻는 줄을 한 줄로(민감하면 고정 문구) ─────────────────────────────
//
// '!' 목록 줄은 세 곳이 같은 줄을 쓴다 — 항목(`open_items`) · 세션 목록 미리보기(`must_ask`) · 저장값(`must_turn.summary`).
// 판정한 묻는 줄(`text::ask_raw` — 판정과 같은 줄)로 짓는다. 판정([`decision_stage`])은 이 절을 쓰지 않지만 저장한 줄이 이 절로 정해지므로
// 이 절과 이 절이 부르는 함수(`prompt::is_sensitive` · `text::redact` · `text::plain_line_with` …)는 판정 지문에 든다 — 바꾸면 [`RULE`] 을 올린다.
// 판 8 — 값을 하나씩 찾아 가리지 않는다(판 7 은 값 꼴을 더할수록 새는 꼴이 남고 평범한 줄이 망가졌다). 줄마다 둘 중 하나다:
//   1. 민감 줄([`sensitive`] — 민감 낱말 · 비밀 꼴 값 · 쌍 꼴, 코드 안팎 어디든 · 코드 밖 글의 값 붙는 옵션 [`value_flag`])은 본문 대신 [`SAFE_LINE`].
//      본문이 한 글자도 들어가지 않으므로 그 줄의 어떤 값도 새지 않는다. 민감 판정이 놓친 줄만 2 로 간다(새 꼴의 비밀은 놓칠 수 있다).
//   2. 그 밖의 줄은 판 6 처럼 — 코드 조각([`code_marks`])은 `x`, 줄 안에서 열고 닫은 코드 중 허용 목록 꼴 명령만 꼴이 보인다(인자는 흔한 이름만).
//      코드 밖 글은 고치지 않는다.
//   묻는 줄의 문단·코드 블록 상태는 판정 꼬리(4천 자)가 아니라 응답 전체에서 본다([`classify`]) — 잘린 자리의 짝 상태를 이어 받지 않는다.

/// 민감 줄의 목록 줄 — 본문 대신 이 글만 보인다. 민감 판정은 넓게 잡아(낱말만 있어도) 평범한 줄도 이 글이 될 수 있다
pub const SAFE_LINE: &str = "민감한 값이 있을 수 있는 확인 요청 — 세션에서 확인하세요";

/// 목록 줄 — `full` = 응답 전체, `part` = 판정에 쓴 글(`full` 의 `base` 바이트부터 끝까지 — 4천 자 꼬리이거나 `full` 그대로).
/// 묻는 줄은 판정과 같게 `part` 에서 찾고(`text::ask_raw`), 그 줄 전체 · 문단 · 코드 블록 상태는 `full` 에서 본다(꼬리가 줄이나 코드 가운데서 잘려도)
fn list_line(full: &str, base: usize, part: &str) -> Option<String> {
    let (line, _) = text::ask_raw(part)?;
    let off = (line.as_ptr() as usize).checked_sub(part.as_ptr() as usize).filter(|a| a + line.len() <= part.len())?;
    let at = base + off;
    if !full.is_char_boundary(at) || full.get(at..at + line.len()) != Some(line) {
        return Some(SAFE_LINE.to_string());
    }
    let bol = full[..at].rfind('\n').map_or(0, |p| p + 1);
    let eol = full[at..].find('\n').map_or(full.len(), |p| at + p);
    Some(shown_line(full, bol, eol))
}

/// 묻는 줄(`full[bol..eol]`)의 목록 줄 — 민감하면 [`SAFE_LINE`] · 줄 전체가 코드(코드 블록 안 · 들여쓴 코드 블록)면 `x` ·
/// 아니면 코드 조각만 `x`(허용 목록 꼴은 꼴 — [`code_shown`]) 하고 장식을 뗀 뒤 140자. 같은 문단의 바로 앞 줄이 ':' 로 끝나면(값을 알리는 줄 —
/// "비밀번호:" ⏎ "… 로 접속할까요?") 그 줄도 민감한지 본다
fn shown_line(full: &str, bol: usize, eol: usize) -> String {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let raw = full[bol..eol].trim_end_matches('\r');
    let eol = bol + raw.len();
    let (pa, pb, block) = paragraph(full, bol, eol);
    let label = (bol > pa).then(|| full[full[..bol - 1].rfind('\n').map_or(0, |p| p + 1)..bol - 1].trim()).filter(|l| l.ends_with([':', '：']));
    if sensitive(raw) || label.is_some_and(sensitive) {
        return SAFE_LINE.to_string();
    }
    if block {
        return "x".to_string();
    }
    let para = &full[pa..pb];
    let (lb, le) = (bol - pa, eol - pa);
    let (mut hide, stable) = code_marks(para);
    // 명령을 글로 단 링크("[mysql -u root -p… ](https://…)") — 링크 전체를 코드로
    for c in re(&LINK, r"\[([^\[\]\n]{1,300})\]\(([^()\s]{0,500})\)").captures_iter(&para[lb..le]) {
        if command_like(&c[1]) {
            let m = c.get(0).expect("링크");
            hide.push((lb + m.start(), lb + m.end()));
        }
    }
    let (mut out, mut plain) = (String::new(), String::new());
    let mut pos = lb;
    for (a, b) in merged(hide, lb, le) {
        out.push_str(&para[pos..a]);
        plain.push_str(&para[pos..a]);
        // 값 붙는 옵션으로 끝나는 코드 조각 뒤의 글은 그 옵션의 값일 수 있다("``redis-cli -a `` 값 ``FLUSHALL``") — 옵션을 글 검사에 넘긴다
        let flag = flag_at_end(&para[a..b]).filter(|_| value_next(&para[b..le]));
        plain.push_str(&format!(" {} ", flag.unwrap_or("x")));
        let code = stable.iter().find(|s| s[0] == a && s[3] == b).map(|s| code_shown(&para[s[1]..s[2]]));
        out.push_str(code.as_deref().unwrap_or("x"));
        pos = b;
    }
    out.push_str(&para[pos..le]);
    plain.push_str(&para[pos..le]);
    if value_flag(&plain) {
        return SAFE_LINE.to_string();
    }
    text::clip(&text::plain_line_with(&out, |_| "x".to_string()), 140)
}

/// 코드 블록 울타리 줄(``` · ~~~ — `text::ask_raw` 와 같은 판정)
fn fence_line(l: &str) -> bool {
    let t = l.trim();
    t.starts_with("```") || t.starts_with("~~~")
}

/// 줄의 들여쓰기(칸 — 탭은 다음 4의 배수까지)
fn indent(l: &str) -> usize {
    let mut n = 0;
    for c in l.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4 - n % 4,
            _ => break,
        }
    }
    n
}

/// 묻는 줄(`full[bol..eol]`)의 문단 (시작, 끝, 줄 전체가 코드인가) — 문단 = 빈 줄·울타리 줄 사이. 줄 전체가 코드 = 코드 블록 안(응답 처음부터
/// 울타리 줄을 센다 — 판정 꼬리의 처음부터 세면 잘린 자리가 블록 안일 때 거꾸로 셌다) · 들여쓴 코드 블록(빈 줄 뒤 4칸 이상 들여 쓴 문단의 4칸 이상 들여 쓴 줄)
fn paragraph(full: &str, bol: usize, eol: usize) -> (usize, usize, bool) {
    if full[..bol].lines().filter(|l| fence_line(l)).count() % 2 == 1 {
        return (bol, eol, true);
    }
    let mut start = bol;
    while start > 0 {
        let from = full[..start - 1].rfind('\n').map_or(0, |p| p + 1);
        let l = &full[from..start - 1];
        if l.trim().is_empty() || fence_line(l) {
            break;
        }
        start = from;
    }
    let mut end = eol;
    while end < full.len() {
        let to = full[end + 1..].find('\n').map_or(full.len(), |p| end + 1 + p);
        let l = &full[end + 1..to];
        if l.trim().is_empty() || fence_line(l) {
            break;
        }
        end = to;
    }
    let first = full[start..].lines().next().unwrap_or("");
    (start, end, indent(first) >= 4 && indent(&full[bol..eol]) >= 4)
}

/// 백틱(전각 `｀` 도)
fn tick(c: char) -> bool {
    c == '`' || c == '\u{FF40}'
}

/// 코드 표시 — 백틱 묶음(글자 수 — 같은 수끼리 짝) · 코드 태그 여닫이([`CODE_TAGS`] 번호)
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Tick(usize),
    Open(usize),
    Close(usize),
}

/// 코드로 보는 HTML 태그(대소문자 무시 · 속성 붙어도 — `<code class="sh">`)
const CODE_TAGS: &[&str] = &["code", "kbd", "pre", "samp", "tt"];

/// 문단의 코드 표시 (시작, 끝, 종류) — 자리 순
fn marks(para: &str) -> Vec<(usize, usize, Mark)> {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let mut out: Vec<(usize, usize, Mark)> = re(&TAG, r"(?i)<(/?)(code|kbd|pre|samp|tt)(?:\s[^<>\n]*)?>")
        .captures_iter(para)
        .map(|c| {
            let m = c.get(0).expect("태그");
            let k = CODE_TAGS.iter().position(|t| t.eq_ignore_ascii_case(&c[2])).unwrap_or(0);
            (m.start(), m.end(), if c[1].is_empty() { Mark::Open(k) } else { Mark::Close(k) })
        })
        .collect();
    let mut i = 0;
    while let Some(ch) = para[i..].chars().next() {
        if !tick(ch) {
            i += ch.len_utf8();
            continue;
        }
        let n = para[i..].chars().take_while(|&c| tick(c)).count();
        let end = i + para[i..].chars().take(n).map(char::len_utf8).sum::<usize>();
        // 이스케이프한 백틱("\`") — 백슬래시도 표시에 넣는다(남으면 목록 줄에 "\x" 로 보였다)
        let from = if para[..i].ends_with('\\') { i - 1 } else { i };
        out.push((from, end, Mark::Tick(n)));
        i = end;
    }
    out.sort_by_key(|m| m.0);
    out
}

/// 문단의 코드 자리 — (가릴 구간들, 두 짝 짓기가 같게 본 코드 조각들 [여는 표시 시작, 여는 표시 끝, 닫는 표시 시작, 닫는 표시 끝]).
/// 짝은 왼쪽부터 · 오른쪽부터 두 번 짓고(같은 수의 백틱 묶음 · 같은 이름의 태그) **어느 한쪽에서라도 코드인 곳은 가린다** — 백틱이 홀수로 떠 있거나
/// 태그가 닫히지 않아 짝이 어긋나면 넓게 가린다(앞 줄의 홑 백틱이 묻는 줄의 짝을 뒤집어 코드가 글로 보이던 판 7 회귀). 짝 없는 표시는 왼쪽부터
/// 짓기에서는 그 표시부터 그 줄 끝까지, 오른쪽부터 짓기에서는 그 줄 처음부터 그 표시까지 코드다(닫히지 않은 백틱의 영향은 그 줄 · 그 문단까지만).
/// 두 짓기가 같은 조각만 허용 목록 꼴을 볼 수 있다. 다음·앞 짝은 미리 셈한다(표시가 많아도 표시 수에 비례)
fn code_marks(para: &str) -> (Vec<(usize, usize)>, Vec<[usize; 4]>) {
    let ms = marks(para);
    let n = ms.len();
    let bol = |p: usize| para[..p].rfind('\n').map_or(0, |q| q + 1);
    let eol = |p: usize| para[p..].find('\n').map_or(para.len(), |q| p + q);
    // 표시마다 오른쪽의 첫 짝(백틱 → 같은 수 백틱 · 여는 태그 → 같은 이름 닫는 태그)과 왼쪽의 첫 짝(백틱 → 같은 수 백틱 · 닫는 태그 → 같은 이름 여는 태그)
    let (mut next, mut prev) = (vec![None; n], vec![None; n]);
    let (mut ticks, mut tags): (HashMap<usize, usize>, HashMap<usize, usize>) = (HashMap::new(), HashMap::new());
    for i in (0..n).rev() {
        match ms[i].2 {
            Mark::Tick(k) => next[i] = ticks.insert(k, i),
            Mark::Open(k) => next[i] = tags.get(&k).copied(),
            Mark::Close(k) => {
                tags.insert(k, i);
            }
        }
    }
    ticks.clear();
    tags.clear();
    for i in 0..n {
        match ms[i].2 {
            Mark::Tick(k) => prev[i] = ticks.insert(k, i),
            Mark::Close(k) => prev[i] = tags.get(&k).copied(),
            Mark::Open(k) => {
                tags.insert(k, i);
            }
        }
    }
    let mut hide = Vec::new();
    let (mut ltr, mut rtl) = (HashSet::new(), HashSet::new());
    let mut i = 0;
    while i < n {
        let (s, e, k) = ms[i];
        match (k, next[i]) {
            (Mark::Close(_), _) => hide.push((bol(s), e)),
            (_, Some(j)) => {
                ltr.insert((i, j));
                i = j + 1;
                continue;
            }
            (_, None) => hide.push((s, eol(s))),
        }
        i += 1;
    }
    let mut i = n;
    while i > 0 {
        let (s, e, k) = ms[i - 1];
        match (k, prev[i - 1]) {
            (Mark::Open(_), _) => hide.push((s, eol(s))),
            (_, Some(j)) => {
                rtl.insert((j, i - 1));
                i = j;
                continue;
            }
            (_, None) => hide.push((bol(s), e)),
        }
        i -= 1;
    }
    hide.extend(ltr.iter().chain(rtl.iter()).map(|&(a, b)| (ms[a].0, ms[b].1)));
    let mut stable: Vec<[usize; 4]> = ltr.intersection(&rtl).map(|&(a, b)| [ms[a].0, ms[a].1, ms[b].0, ms[b].1]).collect();
    stable.sort_unstable();
    (hide, stable)
}

/// 가릴 구간을 줄(`lb..le`) 안으로 자르고 겹치거나 맞닿은 것을 합친다
fn merged(mut v: Vec<(usize, usize)>, lb: usize, le: usize) -> Vec<(usize, usize)> {
    v.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in v {
        let (a, b) = (a.max(lb), b.min(le));
        if a >= b {
            continue;
        }
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// 코드 조각(표시 포함)이 값 붙는 짧은 옵션으로 끝나면 그 옵션(`-p` · `-P` · `-a` · `-W` · `-k` · `-K` · `-u`)
fn flag_at_end(code: &str) -> Option<&'static str> {
    let t = code.trim_end_matches(tick);
    let t = match t.rfind('<') {
        Some(p) if t.ends_with('>') => &t[..p],
        _ => t,
    };
    let last = t.split_whitespace().last()?;
    ["-p", "-P", "-a", "-W", "-k", "-K", "-u"].into_iter().find(|f| *f == last)
}

/// 코드 조각 바로 뒤의 글이 값으로 시작하나 — 첫 낱말이 ASCII 글자·숫자·따옴표로 시작하고 흔한 잇는 말(and · then · now · to …)이 아니다
/// ("`docker system prune -a` 실행할까요?" · "… -a` and restart?" 는 아니다)
fn value_next(rest: &str) -> bool {
    let w = rest.split_whitespace().next().unwrap_or("").trim_end_matches(['?', '.', ',', '!', ';', ':']);
    w.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || "'\"".contains(c))
        && !["and", "or", "then", "now", "to", "with", "on", "in", "before", "after", "first", "again", "here", "too", "also", "for", "please"]
            .contains(&w.to_ascii_lowercase().as_str())
}

/// 링크 글이 명령 꼴인가 — 옵션(`-x` · `--x`) · 셸 기호(`= | ; & $ < > ' "` · 백틱)
fn command_like(s: &str) -> bool {
    static CMD: OnceLock<Regex> = OnceLock::new();
    re(&CMD, r#"(?:^|\s)--?[A-Za-z]|[=|;&$<>'"`]"#).is_match(s)
}

/// 코드 밖 글(코드 조각은 `x` 로 바꾼 것)에 값이 붙는 짧은 옵션이 있나 — `-p 값`·`-p값`(mysql · sshpass · docker login) · `-P 값`(sqlcmd) ·
/// `-a 값`(redis-cli) · `-W`·`-k`·`-K` 뒤의 값 · `-u 이름:값` · `sudo -S`(비밀번호를 표준입력으로 — "echo 값 | sudo -S …").
/// 따옴표 속이나 코드 표시 없이 적은 명령의 값이 보이던 줄.
/// 긴 옵션(`--password` · `--dbpass` · `--askpass` …)과 `이름=값` 은 [`sensitive`] 가 코드 안팎에서 본다
fn value_flag(s: &str) -> bool {
    let f = fold_text(s);
    let toks: Vec<&str> = f.split_whitespace().map(|t| t.trim_matches(|c: char| "'\"“”‘’()[]{}<>,;".contains(c))).collect();
    toks.iter().enumerate().any(|(k, t)| {
        let next = toks.get(k + 1).copied().unwrap_or("");
        let lone = matches!(*t, "-p" | "-P" | "-a" | "-W" | "-k" | "-K") && !next.is_empty() && !next.starts_with('-');
        let glued = t.len() > 2 && t.starts_with("-p") && !matches!(*t, "-print" | "-print0" | "-printf" | "-prune" | "-perm" | "-path");
        let user = matches!(*t, "-u" | "-U" | "--user") && next.contains(':');
        let sudo_stdin = *t == "sudo" && matches!(next, "-S" | "--stdin");
        lone || glued || user || sudo_stdin
    })
}

/// 목록 줄('!' 목록 · 세션 목록 미리보기 · `must_turn` 저장값)에 보일 인라인 코드 — **기본은 `x`**(판 4 와 같다).
/// 허용 목록([`SHOWN_COMMANDS`])에 꼴이 통째로 맞는 명령만 보인다("git push --force origin main 할까요?" — `x` 로는 무엇을 묻는지 모른다):
/// 명령 이름 + 알려진 되돌릴 수 없는 하위 명령·플래그 + 이름·경로 인자뿐이고, 값이 붙는 인자(`-p 값` · `--x=값` · URL 계정)나
/// 비밀 꼴 낱말([`secretish`])이 없을 때만. 그때도 **인자 자리는 흔한 이름만**([`shown_arg`] — main·origin·build·tmp … · 아니면 `x`,
/// "git push origin x") — 인자 자리(그 낱말을 `x` 로 바꿔도 꼴이 맞는 자리)에는 무엇이든 올 수 있어 브랜치·경로 이름에 값을 넣으면 보였다.
/// 명령 이름·하위 명령·플래그는 그대로다. 민감한 줄은 여기까지 오지 않는다([`shown_line`] 이 먼저 [`SAFE_LINE`] 으로). 길면 60자에서 자른다
fn code_shown(code: &str) -> String {
    static SHOWN: OnceLock<Regex> = OnceLock::new();
    let allowed = |s: &str| {
        re_built(&SHOWN, || {
            let alts: Vec<String> = SHOWN_COMMANDS.iter().map(|p| p.replace("{A}", SHOWN_ARG).replace("{ID}", SHOWN_ID)).collect();
            format!(r"^(?:sudo )?(?:{})$", alts.join("|"))
        })
        .is_match(s)
    };
    let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
    if !allowed(&flat) || flat.split(' ').any(secretish) || sensitive(&flat) {
        return "x".to_string();
    }
    let toks: Vec<&str> = flat.split(' ').collect();
    let shown: Vec<String> = toks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let core = t.trim_end_matches([';', ',']);
            let mut probe: Vec<String> = toks.iter().map(|s| s.to_string()).collect();
            probe[i] = format!("x{}", &t[core.len()..]);
            if t.starts_with('-') || !allowed(&probe.join(" ")) { t.to_string() } else { shown_arg(t) }
        })
        .collect();
    text::clip(&shown.join(" "), 60)
}

/// 허용 목록 꼴 명령의 인자 하나 — 흔한 이름([`known_name`])만 보이고 그 밖은 `x`. 경로는 `/` 로 나눈 조각마다("/srv/x" · "./tmp"), 끝의 `;`·`,` 는 남긴다
fn shown_arg(t: &str) -> String {
    let core = t.trim_end_matches([';', ',']);
    let parts: Vec<&str> = core.split('/').map(|p| if known_name(p) { p } else { "x" }).collect();
    format!("{}{}", parts.join("/"), &t[core.len()..])
}

/// 인자 자리에 보여도 되는 이름 — 빈 조각·`.`·`..`·`~`·`*` · [`SHOWN_NAMES`](대소문자 무시) · `HEAD~3`·`HEAD^` · 날짜 · `v` 로 시작하는 버전 ·
/// 흔한 이름 + 흔한 확장자. 숫자만 점으로 이은 것("77.31.90")은 버전처럼 보여도 값일 수 있어 `x`(판 8)
fn known_name(p: &str) -> bool {
    static HEADS: OnceLock<Regex> = OnceLock::new();
    static DOTTED: OnceLock<Regex> = OnceLock::new();
    let low = p.to_ascii_lowercase();
    matches!(p, "" | "." | ".." | "~" | "*")
        || SHOWN_NAMES.contains(&low.as_str())
        || (date_or_version(p) && !re(&DOTTED, r"^\d{1,3}(?:\.\d{1,3})+$").is_match(p))
        || re(&HEADS, r"^(?i:head)(?:[~^]\d{0,3})+$").is_match(p)
        || low.rsplit_once('.').is_some_and(|(stem, ext)| SHOWN_NAMES.contains(&stem) && SHOWN_EXTS.contains(&ext))
}

/// 허용 목록 꼴 명령의 인자 자리에 그대로 보이는 흔한 이름(소문자) — 브랜치·원격 · 빌드·캐시 경로 조각 · 쿠버네티스 종류·이름공간 · 흔한 서비스·표 이름.
/// 여기 없는 이름은 `x` 다(사람이 지은 브랜치·폴더·릴리스 이름에 값이 들 수 있다)
const SHOWN_NAMES: &[&str] = &[
    // 브랜치·원격
    "main", "master", "develop", "development", "dev", "trunk", "staging", "stage", "prod", "production", "release", "releases", "hotfix", "feature",
    "features", "feat", "fix", "bugfix", "chore", "gh-pages", "origin", "upstream", "fork", "head", "stable", "next", "beta", "alpha", "preview", "test",
    "tests", "qa", "demo", "local", "remote", "wip", "old", "new", "backup", "backups", "archive",
    // 경로 조각
    "build", "builds", "dist", "out", "output", "target", "cache", ".cache", "caches", "node_modules", "vendor", "coverage", "logs", "log", ".next", ".nuxt",
    "__pycache__", ".pytest_cache", ".venv", "venv", "env", "bin", "obj", "public", "static", "assets", "data", "app", "apps", "api", "web", "src", "lib",
    "var", "srv", "opt", "usr", "etc", "home", "docs", "tmp", "temp", "uploads", "deps", ".git", ".terraform", "pods", "deriveddata", ".gradle", "share",
    // 쿠버네티스 종류·이름공간
    "pod", "pods", "po", "deployment", "deployments", "deploy", "svc", "service", "services", "node", "nodes", "namespace", "namespaces", "ns", "pvc", "pv",
    "configmap", "configmaps", "cm", "job", "jobs", "cronjob", "cronjobs", "ingress", "ingresses", "statefulset", "statefulsets", "sts", "daemonset",
    "daemonsets", "ds", "replicaset", "replicasets", "rs", "all", "default", "kube-system",
    // 흔한 서비스·표 이름
    "db", "database", "redis", "postgres", "postgresql", "mysql", "mongo", "nginx", "worker", "workers", "frontend", "backend", "server", "client", "cron",
    "queue", "users", "user", "orders", "sessions", "events", "audit", "migrations", "schema_migrations", "items", "products", "posts", "comments",
];
/// [`SHOWN_NAMES`] 이름 뒤에 붙어도 되는 확장자
const SHOWN_EXTS: &[&str] = &["log", "tmp", "bak", "old", "lock", "json", "yaml", "yml", "toml", "sql", "db", "sqlite", "txt", "md", "tar", "gz", "zip", "out", "pid"];

/// 이름·경로 인자 하나(허용 목록 안) — 글자·숫자·`._/~^+*-` 만(`=` · `:` · `@` · 따옴표 · 셸 기호 없음), '-' 로 시작하지 않는다
const SHOWN_ARG: &str = r"[A-Za-z0-9._/~^+*][A-Za-z0-9._/~^+*-]{0,255}";
/// SQL 이름 하나
const SHOWN_ID: &str = r"[A-Za-z_][A-Za-z0-9_.]{0,63}";

/// 목록 줄에 꼴이 보이는 명령(허용 목록) — 코드 전체가 하나에 맞아야 한다(앞의 `sudo ` 는 된다). `{A}` = 이름·경로 인자([`SHOWN_ARG`]) · `{ID}` = SQL 이름.
/// 값을 받는 플래그는 `-n`/`--namespace`(이름공간) · `-f`/`-k`(kubectl 파일)만 — 그 밖의 값 옵션(`-p` · `-a` · `--password` · `-var` · `--set` · `--otp` …)은 없다
const SHOWN_COMMANDS: &[&str] = &[
    r"git push(?: (?:-f|--force|--force-with-lease|--force-if-includes|--tags|--all|--mirror|--delete|-d|--prune|-u|--set-upstream|--no-verify|--follow-tags|--atomic|{A})){0,6}",
    r"git reset --hard(?: {A})?",
    r"git clean(?: (?:-[fdxXq]+|--force|{A})){1,4}",
    r"git branch(?: (?:-D|-d|--delete|-f|--force|-r|--remotes|{A})){1,5}",
    r"git rebase(?: (?:-i|--interactive|--root|--autosquash|--onto|--continue|--abort|{A})){0,4}",
    r"git checkout(?: (?:--|-f|--force|{A})){1,4}",
    r"git restore(?: (?:--staged|--worktree|-S|-W|{A})){1,4}",
    r"git stash (?:drop|clear)(?: stash@\{\d{1,3}\})?",
    r"git tag (?:-d|--delete)(?: {A}){1,3}",
    r"rm(?: (?:-[rRfdiv]+|--recursive|--force|--)){0,3}(?: {A}){1,4}",
    r"rmdir(?: -p)?(?: {A}){1,4}",
    r"kubectl (?:delete|drain|cordon)(?: (?:--all|--all-namespaces|-A|--force|--ignore-daemonsets|--delete-emptydir-data|--wait|(?:-n|--namespace) {A}|{A})){1,6}",
    r"kubectl (?:apply|replace)(?: (?:(?:-f|-k) {A}|-R|--recursive|(?:-n|--namespace) {A})){1,4}",
    r"terraform (?:destroy|apply)(?: -?-auto-approve)?",
    r"helm (?:uninstall|delete|rollback)(?: (?:(?:-n|--namespace) {A}|{A})){1,4}",
    r"docker(?:-compose| compose) down(?: (?:-v|--volumes|--remove-orphans)){0,3}",
    r"docker system prune(?: (?:-a|-f|-af|-fa|--all|--force|--volumes)){0,3}",
    r"docker (?:volume|image|container|network) (?:prune|rm)(?: (?:-f|-a|-af|--all|--force|{A})){0,4}",
    r"docker (?:rm|rmi)(?: (?:-f|-v|--force|{A})){1,5}",
    r"(?:npm|yarn|pnpm|cargo|gem|poetry) publish",
    r"dropdb(?: --if-exists)? {ID}",
    r"(?i:drop (?:table|database|schema|index|view|collection)(?: if exists)? {ID}(?:, ?{ID}){0,3};?)",
    r"(?i:truncate(?: table)? {ID}(?:, ?{ID}){0,3};?)",
    r"(?i:delete from {ID};?)",
    r"(?:redis-cli )?(?i:flushall|flushdb)",
    r"(?:bin/rails|rails|rake) db:(?:drop|reset|rollback)",
    r"php artisan migrate:(?:fresh|reset|rollback)(?: --force)?",
    r"(?:npx )?prisma migrate reset(?: --force)?",
    r"(?:firebase|fly|flyctl) deploy",
    r"vercel(?: deploy)? --prod",
];

/// 비밀 꼴 낱말(허용 목록 꼴이어도 `x`) — 영숫자 토막(영숫자 아닌 글자로 나눈 것) 하나가 20자 이상 · 글자와 숫자가 섞인 6자 이상 ·
/// 숫자만 6자 이상 · 대소문자가 섞인 10자 이상이거나, 낱말에 pass·pwd·secret·token·key·cred·auth·otp 가 든 것
fn secretish(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    ["pass", "pwd", "secret", "token", "key", "cred", "auth", "otp"].iter().any(|k| lower.contains(k))
        || word.split(|c: char| !c.is_ascii_alphanumeric()).any(|p| {
            let n = p.len();
            let digit = p.bytes().any(|b| b.is_ascii_digit());
            let alpha = p.bytes().any(|b| b.is_ascii_alphabetic());
            n >= 20
                || (digit && alpha && n >= 6)
                || (digit && !alpha && n >= 6)
                || (p.bytes().any(|b| b.is_ascii_uppercase()) && p.bytes().any(|b| b.is_ascii_lowercase()) && n >= 10)
        })
}

/// 민감한 줄인가(코드 안팎 어디든) — 그러면 목록 줄은 [`SAFE_LINE`]. 이미 가린 자리(`[가림]` — 수집이 `text::redact` 로 가린 키·토큰) ·
/// `text::redact` 가 가릴 꼴 · 비밀 꼴 값([`secret_value`]) · 고른 꼴들([`sense_forms`]) 어느 하나의 민감 낱말(`prompt::is_sensitive` 의 표 ·
/// [`SENSE_WORDS`] · 한국어 '키' [`ko_key`]). 고르기 = NFKC(전각 → 반각 · 꾸민 글자) · 보이지 않는 글자 빼기 · 키릴·그리스의 라틴 닮은 글자 → 라틴 ·
/// 소문자 · 이름 쪼개기(dbPassword · DB_PASS · api-key) · 흔한 바꿔 쓰기 되돌리기(p@ssw0rd · pa55word) · 한 글자씩 띄어 쓴 낱말과 이음표 붙이기
/// (P A S S W O R D · 비 밀 번 호 · pass-word · p/w). 일반 코딩 문장("Python3.12 로 올리고 배포할까요?")은 아니다
pub(crate) fn sensitive(s: &str) -> bool {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    if s.contains("가림]") || text::redact(s) != s {
        return true;
    }
    let folded = fold_text(s);
    secret_value(&folded) || sense_forms(&folded).iter().any(|f| prompt::is_sensitive(f) || re(&WORDS, SENSE_WORDS).is_match(f) || ko_key(f))
}

/// 판정용 고르기 — NFKC(전각 ASCII·전각 공백 → 반각 · 꾸민 라틴 글자 → 보통 글자 · 풀어 쓴 한글 → 모아 쓴 한글) · 보이지 않는 글자([`invisible`] ·
/// 한글 채움 글자 · 결합 자소 조사) 빼기 · 키릴·그리스의 라틴 닮은 글자 → 라틴. 대소문자는 그대로
fn fold_text(s: &str) -> String {
    const TWINS: &[(char, char)] = &[
        ('А', 'A'), ('В', 'B'), ('Е', 'E'), ('К', 'K'), ('М', 'M'), ('Н', 'H'), ('О', 'O'), ('Р', 'P'), ('С', 'C'), ('Т', 'T'), ('Х', 'X'), ('Ѕ', 'S'),
        ('І', 'I'), ('Ј', 'J'), ('а', 'a'), ('е', 'e'), ('о', 'o'), ('р', 'p'), ('с', 'c'), ('у', 'y'), ('х', 'x'), ('к', 'k'), ('ѕ', 's'), ('і', 'i'),
        ('ј', 'j'), ('ԁ', 'd'), ('ԛ', 'q'), ('ԝ', 'w'), ('Α', 'A'), ('Β', 'B'), ('Ε', 'E'), ('Ζ', 'Z'), ('Η', 'H'), ('Ι', 'I'), ('Κ', 'K'), ('Μ', 'M'),
        ('Ν', 'N'), ('Ο', 'O'), ('Ρ', 'P'), ('Τ', 'T'), ('Υ', 'Y'), ('Χ', 'X'), ('α', 'a'), ('ο', 'o'), ('ρ', 'p'), ('ι', 'i'), ('κ', 'k'), ('ν', 'v'),
        ('υ', 'u'), ('τ', 't'), ('ε', 'e'),
    ];
    let clean: String = s.chars().filter(|&c| !invisible(c) && !matches!(c, '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{17B4}' | '\u{17B5}')).collect();
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc()
        .normalize(&clean)
        .chars()
        .filter(|&c| !invisible(c))
        .map(|c| TWINS.iter().find(|t| t.0 == c).map_or(c, |t| t.1))
        .collect()
}

/// [`sensitive`] 가 민감 낱말을 찾는 꼴들 — 이름 쪼개기 · 바꿔 쓰기 되돌리기 · 붙이기 · 붙인 뒤 바꿔 쓰기 되돌리기 · 소문자 그대로
fn sense_forms(folded: &str) -> [String; 5] {
    let low = folded.to_lowercase();
    let packed = pack(&low);
    [split_ids(folded), unleet(&low), unleet(&packed), packed, low]
}

/// 이름 쪼개기 — 소문자→대문자(dbPassword) · 대문자 묶음 끝(APIKey) · 글자↔숫자 자리에 띄어 쓰고, `_ - . / : = +` 는 빈칸으로. 소문자로
fn split_ids(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    for (i, &c) in cs.iter().enumerate() {
        if let Some(&p) = i.checked_sub(1).and_then(|j| cs.get(j)) {
            let up_end = p.is_ascii_uppercase() && c.is_ascii_uppercase() && cs.get(i + 1).is_some_and(char::is_ascii_lowercase);
            let edge = (p.is_ascii_lowercase() && c.is_ascii_uppercase())
                || up_end
                || (p.is_ascii_alphabetic() && c.is_ascii_digit())
                || (p.is_ascii_digit() && c.is_ascii_alphabetic());
            if edge {
                out.push(' ');
            }
        }
        out.push(if matches!(c, '_' | '-' | '.' | '/' | ':' | '=' | '+') { ' ' } else { c });
    }
    out.to_lowercase()
}

/// 흔한 바꿔 쓰기 되돌리기 — 글자가 든 낱말에서만 @·4 → a · 0 → o · 1 → i · 3 → e · 5·$ → s · 7 → t ("p@ssw0rd" · "pa55word" · "t0ken")
fn unleet(s: &str) -> String {
    s.split(' ')
        .map(|t| {
            if !t.bytes().any(|b| b.is_ascii_alphabetic()) {
                return t.to_string();
            }
            t.chars()
                .map(|c| match c {
                    '@' | '4' => 'a',
                    '0' => 'o',
                    '1' => 'i',
                    '3' => 'e',
                    '5' | '$' => 's',
                    '7' => 't',
                    _ => c,
                })
                .collect()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 붙이기 — 한 글자씩 띄어 쓴 낱말을 잇고("p a s s w o r d" · "비 밀 번 호") 낱말 안의 이음표(`_ - . · / * '`)를 뺀다("pass-word" · "p/w" · "p.w.")
fn pack(s: &str) -> String {
    let mut out = String::new();
    let mut prev_one = false;
    for t in s.split_whitespace() {
        let t: String = t.chars().filter(|c| !matches!(c, '_' | '-' | '.' | '·' | '/' | '*' | '\'')).collect();
        let one = t.chars().count() == 1 && t.chars().all(|c| hangul(c) || c.is_ascii_alphanumeric());
        if !out.is_empty() && !(one && prev_one) {
            out.push(' ');
        }
        out.push_str(&t);
        prev_one = one;
    }
    out
}

fn hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3131}'..='\u{318E}').contains(&c) || ('\u{1100}'..='\u{11FF}').contains(&c)
}

/// 민감 낱말(고른 소문자 꼴에서) — `prompt::is_sensitive` 의 표에 더해. 한국어 두 글자 낱말은 붙여 쓴 것만("준비 번들"의 "비 번"은 아니다 —
/// 한 글자씩 띄어 쓴 것은 [`pack`] 이 붙인다), 영어는 ASCII 낱말 경계(token · key · secret · pwd … — "tokenizer" · "keyboard" 는
/// 아니다), password·passwd·passphrase·passcode 는 낱말 안에서도("pgpassword"). 값 붙는 긴 옵션(`--password` · `--dbpass` · `--askpass` · `--token`) ·
/// `이름=값`·`"이름": 값`(이름이 pass·pwd·secret·token·key·auth·cred·pin·otp 로 끝남) · 로그인 꼴("log in as/with …" · "로그인해서") · 인증 코드 ·
/// 카드·계좌·주민·여권 · 몇 가지 다른 말의 비밀번호. 한국어 '키'는 [`ko_key`]
const SENSE_WORDS: &str = r#"(?x)
    pass(?:word|wd|phrase|code)s?
  | (?-u:\b)(?:pwd|pw|otp|totp|hotp|2fa|mfa|ssn|cvv|cvc|iban|creds?|credentials?|tokens?|secrets?|keys?|apikeys?|privkey|bearer|authorization|mnemonic|passport)(?-u:\b)
  | (?-u:\b)pass\s?phrase | (?-u:\b)seed\s?(?:phrase|words?)
  | (?-u:\b)(?:verification|security|recovery|backup|one\s?time|login|sign\s?in|access|auth|confirmation|sms)\s?codes?(?-u:\b)
  | (?-u:\b)(?:credit|debit)\s?cards? | (?-u:\b)card\s?(?:numbers?|no|ending|details|holder) | (?-u:\b)(?:account|routing|sort)\s?(?:numbers?|no)(?-u:\b)
  | (?-u:\b)social\s?security | (?-u:\b)date\s?of\s?birth
  | (?-u:\b)log\s?-?\s?in\s?(?:is|was|:|=|info|details|credentials)(?-u:\b)
  | (?-u:\b)(?:log|sign)\s?-?\s?(?:in|on)(?:to)?(?-u:\b)[^.?!\n]{0,40}?(?-u:\b)(?:as|with|using)(?-u:\b) | (?-u:\b)logged\s?in\s?as(?-u:\b)
  | (?:^|[\s"'(\[{=])--?[a-z0-9-]*(?:pass|pwd|token|secret|key|otp|auth|cred)[a-z0-9-]*
  | [a-z0-9_.\-]*(?:pass(?:word|wd|phrase|code)?|pwd|pw|secret|token|key|auth|creds?|credentials?|pin|otp)s?["']?\s?[:=]
  | (?-u:\b)[a-z0-9]{1,12}(?:pwd|passwd)(?-u:\b) | (?-u:\b)[a-z0-9]{2,12}pw(?-u:\b)
  | 비밀 | 비번 | 패\s?스\s?워\s?드 | 토큰 | 시\s?크\s?릿 | 자\s?격\s?증\s?명 | 핀\s?번\s?호 | 열쇠
  | 인\s?증\s?(?:번\s?호|코\s?드|문\s?자|정\s?보|키|서\s?(?:암\s?호|문\s?구))
  | 보\s?안\s?(?:코\s?드|문\s?구|키|카\s?드)
  | (?:접\s?속|로\s?그\s?인|계\s?정|인\s?증\s?서|게\s?이\s?트|sudo|관\s?리\s?자)\s?(?:정\s?보|문\s?구)
  | 카드 | 계좌 | 주민\s?(?:등록|번호) | 여권
  | 으?로\s?로\s?그\s?인 | 로\s?그\s?인\s?(?:해\s?서|하\s?여|하\s?고|한\s?(?:뒤|후|다음)|후)
  | パスワード | 暗証番号 | contrase(?:ñ|n)a | mot\s?de\s?passe | passwort | пароль | 密码 | 密碼
"#;

/// 한국어 '키'(열쇠) — 앞이 한글이 아니거나(줄 처음 · 띄어 씀 · "API키") 열쇠 합성어(개인키 · 공개키 · 비밀키 · 서명키 · 암호키 · 마스터키 …)이고,
/// 뒤가 한글이 아니거나 조사일 때만. "위키 · 쿠키 · 몽키 · 키보드 · 키워드 · 단축키"는 아니다
fn ko_key(f: &str) -> bool {
    const COMPOUND: &[&str] = &["개인", "공개", "비밀", "서명", "암호", "암호화", "마스터", "액세스", "엑세스", "접근", "복구", "라이선스", "라이센스", "인증", "보안", "세션"];
    const PARTICLE: &[char] = &['은', '는', '이', '가', '을', '를', '도', '로', '의', '와', '과', '만', '값', '에', '랑', '나'];
    f.match_indices('키').any(|(i, k)| {
        let before = &f[..i];
        let head = before.chars().next_back().is_none_or(|c| !hangul(c)) || COMPOUND.iter().any(|w| before.ends_with(w));
        let tail = f[i + k.len()..].chars().next().is_none_or(|c| !hangul(c) || PARTICLE.contains(&c));
        head && tail
    })
}

/// 비밀 꼴 값(낱말 없이도) — `이름:값@호스트`(스킴이 있든 없든 · 포트는 아니다) · 이메일 뒤 `:값`·`/ 값` · 계정 이름 뒤 `/ 값`·`:값`
/// ("admin / tundrafox" · "root:hunter2") · 로그인·접속·아이디 문맥의 `이름 / 값` · 카드·계좌·전화·주민번호 꼴 숫자([`digit_value`]) · 'code'·'코드'
/// 앞뒤 80자 안의 6자리 이상 숫자열 · 글자와 숫자가 섞인 20자 이상 토막(키·해시) · 글자·숫자 사이에 기호(!#$%^&*)가 낀 낱말("Larch#2026" — `stash@{2}` 는 아니다)
fn secret_value(s: &str) -> bool {
    static CRED: OnceLock<Regex> = OnceLock::new();
    static SCHEME: OnceLock<Regex> = OnceLock::new();
    static EMAIL: OnceLock<Regex> = OnceLock::new();
    static ACCOUNT: OnceLock<Regex> = OnceLock::new();
    static CONTEXT: OnceLock<Regex> = OnceLock::new();
    static PAIR: OnceLock<Regex> = OnceLock::new();
    static CODE_WORD: OnceLock<Regex> = OnceLock::new();
    static SIX: OnceLock<Regex> = OnceLock::new();
    static KEYLIKE: OnceLock<Regex> = OnceLock::new();
    static PORT: OnceLock<Regex> = OnceLock::new();
    // 스킴 계정 — `:` 뒤가 포트(숫자 + `/`)면 계정이 아니다("https://registry.example:443/@scope/pkg")
    let scheme = re(&SCHEME, r"[A-Za-z][\w+.\-]*://[^\s/@:]+:([^\s@]*)@").captures_iter(s).any(|c| !re(&PORT, r"^\d{1,5}(?:/|$)").is_match(&c[1]));
    if scheme
        || re(&CRED, r#"(?:^|[\s(\["'])[^\s:/@'"()<>\[\]{}]+:[^\s:/@'"()<>\[\]{}]+@[A-Za-z0-9]"#).is_match(s)
        || re(&EMAIL, r"[\w.+\-]+@[\w\-]+(?:\.[\w\-]+)+(?::[^\s/]|\s?/\s?[^\s/])").is_match(s)
        || re(
            &ACCOUNT,
            r#"(?i)(?:^|[\s(\["'“‘])(?:admin|administrator|root|sa|su|sysadmin|superuser|ops|deploy|deployer|svc|service|user|username|guest|operator|postgres|ubuntu|ec2-user|dba)(?:\s?/\s?[^\s/.]+(?:$|[\s,.;:)!?\]」』])|:[^\s/:]{2,})"#,
        )
        .is_match(s)
        || (re(&CONTEXT, r"(?i)로그인|접속|아이디|(?-u:\b)(?:log\s?-?\s?in|sign\s?-?\s?in|signin|credentials?|username|user\s?name)(?-u:\b)").is_match(s)
            && re(&PAIR, r"(?:^|\s)[^\s/]+\s?/\s?[^\s/.]+(?:$|[\s,.;:)!?])").is_match(s))
        || digit_value(s)
    {
        return true;
    }
    let codes: Vec<usize> = re(&CODE_WORD, r"(?i)code|코드").find_iter(s).map(|m| m.start()).collect();
    if !codes.is_empty() {
        let char_at = |b: usize| s[..b].chars().count();
        let words: Vec<usize> = codes.iter().map(|&b| char_at(b)).collect();
        if re(&SIX, r"\d{6,}").find_iter(s).any(|m| {
            let (a, z) = (char_at(m.start()), char_at(m.end()));
            words.iter().any(|&w| w + 80 >= a && w <= z + 80)
        }) {
            return true;
        }
    }
    if re(&KEYLIKE, r"[A-Za-z0-9]{20,}").find_iter(s).any(|m| {
        let t = m.as_str();
        t.bytes().any(|b| b.is_ascii_digit()) && t.bytes().any(|b| b.is_ascii_alphabetic())
    }) {
        return true;
    }
    s.split_whitespace().any(|w| {
        let t = w.trim_matches(|c: char| ".,;:?!()[]{}<>\"'“”‘’「」『』".contains(c));
        let cs: Vec<char> = t.chars().collect();
        let mixed = cs.iter().any(char::is_ascii_alphabetic) && cs.iter().any(char::is_ascii_digit);
        mixed && cs.len() >= 3 && cs[1..cs.len() - 1].iter().any(|c| "!#$%^&*".contains(*c))
    })
}

/// 카드·계좌·전화·주민번호 꼴 숫자 — 빈칸 하나나 '-' 하나로 이은 숫자 무리의 숫자가 11자리 이상이거나, '-' 로 이은 무리 셋 이상에 9자리 이상.
/// 연-월-일로 시작하고 뒤가 4자리 이하 무리뿐인 것("2026-10-05-1530" — 파일 이름·시각)은 아니다. 10자리 이하 한 덩어리(주문 번호)는 아니다
fn digit_value(s: &str) -> bool {
    static RUN: OnceLock<Regex> = OnceLock::new();
    re(&RUN, r"\d+(?:[ \-]\d+)*").find_iter(s).any(|m| {
        let t = m.as_str();
        let groups: Vec<&str> = t.split([' ', '-']).collect();
        let digits: usize = groups.iter().map(|g| g.len()).sum();
        let dashed = t.contains('-') && !t.contains(' ') && groups.len() >= 3;
        let dated = groups.len() >= 3 && date3(groups[0], groups[1], groups[2]) && year(groups[0]) && groups[3..].iter().all(|g| g.len() <= 4);
        !dated && (digits >= 11 || (dashed && digits >= 9))
    })
}

// ── 결정 요청 판정(보수적 — 명백한 결정 요청만) ─────────────────────────────────
//
// 묻는 문장마다 차례로 본다 — 먼저 맞는 것이 정한다([`stage`]):
//   (a) 되돌릴 수 없는 작업 확인 → '!'([`Stage::Hard`]). 덧붙이는 제안·선택적 제안·이어 하기 꼴이어도
//   고르기 구조([`choice_frame`] — 선택지를 늘어놓은 물음 · 어느 쪽 · 어떤 걸로 · which + 고르기 술어) → '!'([`Stage::Decide`]).
//       맺음말 표지는 고르기 구조가 든 마디 밖에 있으면 보지 않는다("필요하면 둘 다 할 수 있는데, 우선 어느 쪽을 먼저 할까요?")
//   (c) 맺음말·덧붙이는 제안·설명 제안·이어 하기·가벼운 허락 → '!' 아님([`Stage::Close`]) — 고르기 구조가 없을 때만
//   (b) 그 밖의 고르기·정하기 물음 · 지금 일의 실행 여부 · 고르라는 부탁 → '!'([`Stage::Decide`])
// 앞 문장은 (a) 에서만 본다 — 바로 앞 문장이 되돌릴 수 없는 작업을 하겠다고(또는 지금 한다고) 알리고([`announces_hard`]) 이 문장이 동의만 물을 때([`consent_only`]).
// 우선순위와 경계는 시험 표(`must_tests` 의 단계 표 · 고정 문장 세트 `tests/fixtures/decision_sets.json` 세트별 상한 ·
// `tests/fixtures/decision_groups.json` 묶음별 상한)가 고정한다.

/// 판정 단계 — 센 순서(Plain < Close < Decide < Hard). 응답의 단계는 묻는 문장들 중 가장 센 것
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    /// 판정 표현 없음 — 사실 물음 · 일반 물음
    Plain,
    /// (c) 맺음말 · 덧붙이는 제안 · 설명 제안 · 이어 하기 · 가벼운 허락
    Close,
    /// (b) 고르기·정하기 물음 · 지금 일의 실행 여부 · 고르라는 부탁
    Decide,
    /// (a) 되돌릴 수 없는 작업 확인
    Hard,
}

impl Stage {
    /// '!' 인가
    pub(crate) fn must(self) -> bool {
        matches!(self, Stage::Hard | Stage::Decide)
    }
}

/// 응답 끝이 **명백한 결정 요청**인가 — 그렇다면 묻는 줄(`text::ask_line` 과 같은 줄 · 140자). 일반 물음이면 None(기존 "답 필요" 표시만).
/// 결정 요청 = (a) 되돌릴 수 없는 작업의 확인(지워도·덮어써도·초기화·force-push·drop·배포·푸시·머지 · 인라인 코드의 `rm -rf`·`git push` 같은 명령 ·
/// "Are you sure…" · 앞 문장이 알린 그런 작업의 동의) (b) 고르는 물음(어느 쪽·어떤 이름으로 지을까요·무엇으로 할까요·"A 로 할까요, B 로 할까요" ·
/// which do you prefer · which do we keep · "Which one: A or B?") · 지금 일의 실행 여부(진행·커밋·옮길까요·바꿔도 될까요 · should I proceed) ·
/// 고르라는·정하라는 부탁(고르세요·정해 주세요·choose·let me know whether) · 묻는 줄 바로 뒤의 선택지 목록 · 물음표로 끝나는 목록 줄 둘 이상(설문).
/// 결정 요청이 아닌 것((c) · 일반 물음): "확인해 보시겠어요?" · "다른 작업이 있나요?" · "Should I also update the docs?" · "README 업데이트까지 할까요?" ·
/// "어떤 부분을 더 설명해 드릴까요?" · "Which other files would you like me to update?" · "Shall I continue?" · "계속할까요?" · "추천해도 될까요?" ·
/// 사실을 묻는 물음("콘솔에 어떤 값이 찍히나요?" · "Which version of Node are you using?") · 되돌릴 수 있는 작업 알림 뒤의 동의("Let me remove the unused import. OK?").
/// **판정 표현은 묻는 문장 안에서만 본다**([`asking`]) — 앞 문장의 서술("…삭제할지 검토했고 문제없습니다. 다른 작업이 있나요?")은 끌어오지 않는다
/// 돌려주는 줄은 목록 줄([`list_line`] — 민감한 줄은 [`SAFE_LINE`], 그 밖은 코드 조각을 가린 줄)이다
pub fn decision_ask(response: &str) -> Option<String> {
    if !decision_stage(response)?.must() {
        return None;
    }
    list_line(response, 0, response)
}

/// 응답 끝의 판정 단계 — 묻는 줄(`text::ask_line`)이 없으면 None. 묻는 줄 바로 뒤의 선택지 목록·설문은 (b)
pub(crate) fn decision_stage(response: &str) -> Option<Stage> {
    let (line, before) = text::ask_raw(response)?;
    let st = stage_in(&judged(line), before.map(judged).as_deref());
    let st = if st < Stage::Hard && fenced_command_consent(response, line) { Stage::Hard } else { st };
    Some(if st < Stage::Decide && (options_follow(response) || survey_tail(response)) { Stage::Decide } else { st })
}

/// 인라인 코드 안의 되돌릴 수 없는 명령 자리표(판정용 줄에만 — '!' 목록 줄은 허용 목록 꼴만 명령을 보이고 그 밖은 `x`, [`code_shown`])
const HARD_CMD: &str = "\u{E000}";

/// 판정용 줄 — 장식을 떼고, 인라인 코드는 되돌릴 수 없는 명령이면 [`HARD_CMD`] 로 · 아니면 `x` 로(코드 안의 '?'·'.' 는 문장 부호가 아니다)
fn judged(l: &str) -> String {
    text::plain_line_with(l, |code| if hard_command(code) { HARD_CMD.to_string() } else { "x".to_string() })
}

/// 되돌릴 수 없거나 밖에 영향이 가는 명령(인라인 코드 안) — 지우기 · 원격에 올리기 · 이력 바꾸기 · DB·인프라 바꾸기 · 공개.
/// 시늉만 하는 실행(`--dry-run` · `--what-if`)은 아니다
fn hard_command(code: &str) -> bool {
    static CMD: OnceLock<Regex> = OnceLock::new();
    static DRY: OnceLock<Regex> = OnceLock::new();
    !re(&DRY, r"(?i)--dry[-_]?run\b|--what-?if\b").is_match(code)
        && re(
        &CMD,
        r"(?ix)
          (?:^|[\s;&|(])(?:sudo\s+)?(?:rm|rmdir|shred|unlink|dropdb|mkfs\S*)\s
        | \bgit\s+(?:push|reset\s+--hard|clean\s+-\S*f|branch\s+-\S*[dD]|rebase|filter-(?:branch|repo)|checkout\s+(?:--|\.)|restore\b|stash\s+(?:drop|clear)|tag\s+-d|update-ref\s+-d)
        | \b(?:drop|truncate)\s+(?:table|database|schema|index|view|column|collection)\b | \btruncate\b | \bdelete\s+from\b
        | \bterraform\s+(?:apply|destroy)\b | \bkubectl\s+(?:delete|apply|drain|replace)\b | \bhelm\s+(?:uninstall|delete|upgrade|rollback)\b
        | \bdocker(?:-compose|\s+compose)?\s+(?:rm|rmi|down|system\s+prune|volume\s+(?:rm|prune)|image\s+prune)\b
        | \b(?:npm|yarn|pnpm|cargo|twine|gem|poetry)\s+publish\b
        | \bmigrate\s+(?:reset|fresh|drop|rollback)\b | \b(?:db|migrate):(?:drop|reset|rollback|fresh)\b
        | \bdd\s+if= | \bfly\s+deploy\b | \bvercel\s+(?:--prod|deploy)\b | \bfirebase\s+deploy\b | \baws\s+s3\s+rm\b | \bgsutil\s+(?:-m\s+)?rm\b
        | \bflush(?:all|db)\b | \bgcloud\s+(?:\S+\s+){1,4}delete\b | \baws\s+(?:\S+\s+){1,3}delete-\S+
        ",
    )
    .is_match(code)
}

/// 문장 끝에 붙는 닫는 괄호·따옴표·강조(물음표 판정 전에 뗀다)
const CLOSERS: &[char] = &[')', ']', '」', '』', '"', '\'', '”', '’', '*', '_', ' '];

fn question_sentence(s: &str) -> bool {
    let t = s.trim_end_matches(CLOSERS);
    t.ends_with('?') || t.ends_with('？')
}

/// 묻는 줄의 판정 단계 — 묻는 문장([`asking`])마다 [`stage`] 를 매겨 가장 센 것. 앞 문장 = 같은 줄의 앞 문장, 줄 첫 문장이면 앞 줄의 끝 문장
fn stage_in(line: &str, before: Option<&str>) -> Stage {
    let parts = text::sentences(line);
    let ctx: Vec<&str> = before.map(text::sentences).unwrap_or_default();
    let back = |i: usize, n: usize| -> Option<&str> {
        if i >= n {
            Some(parts[i - n])
        } else {
            ctx.len().checked_sub(n - i).map(|j| ctx[j])
        }
    };
    asking(&parts).into_iter().map(|i| stage(parts[i], back(i, 1), back(i, 2))).max().unwrap_or(Stage::Plain)
}

/// 판정할 문장 — **끝에 이어진 물음 문장들**과 **물음표 없는 부탁 문장**("골라 주세요" · "알려 주세요" · "Please choose" — 어디에 있든).
/// 맨 끝의 추천·권장 한 문장(`is_trailer` — "추천은 내일 오전입니다.")과 답을 부탁하는 말("알려 주세요." · "Please confirm." · "확인 부탁드립니다.")은
/// 두 문장까지 건너뛰고 그 앞의 물음을 본다. 앞 문장의 서술("오래된 캐시를 삭제할지 검토했고 문제없습니다.")과
/// 스스로 답한 물음("Delete the cache? No — …")·물음 뒤의 다른 서술("Should I deploy? I already did — …")은 보지 않는다
fn asking(parts: &[&str]) -> Vec<usize> {
    let n = parts.len();
    let mut on = vec![false; n];
    let mut k = n;
    while k >= 2 && n - k < 2 && !question_sentence(parts[k - 1]) && (text::is_trailer(parts[k - 1]) || text::ask_sentence(parts[k - 1])) {
        k -= 1;
    }
    while k > 0 && question_sentence(parts[k - 1]) {
        on[k - 1] = true;
        k -= 1;
    }
    for (i, s) in parts.iter().enumerate() {
        if !question_sentence(s) && text::ask_sentence(s) {
            on[i] = true;
        }
    }
    (0..n).filter(|&i| on[i]).collect()
}

/// 묻는 문장 하나의 단계 — (a) → 고르기 구조 → (c) → (b) 순서. `prev` 는 바로 앞 문장, `earlier` 는 그 앞 문장(앞 문장의 대상이 it·them 일 때 찾는다)
fn stage(s: &str, prev: Option<&str>, earlier: Option<&str>) -> Stage {
    if hard(s) || (consent_only(s) && prev.is_some_and(|p| announces_hard(p, earlier))) {
        Stage::Hard
    } else if choice_frame(s) {
        Stage::Decide
    } else if closing(s) {
        Stage::Close
    } else if decide(s) {
        Stage::Decide
    } else {
        Stage::Plain
    }
}

// ── (a) 되돌릴 수 없는 작업 확인 ──────────────────────────────────────────────

/// 되돌릴 수 없는 작업(영어 동사) — 지우기·덮어쓰기·이력 바꾸기·폐기와 원격·운영에 내보내기
const HARD_EN: &str = r"(?:delete|drop|overwrite|wipe|purge|truncate|force[-\s]?push|hard[-\s]?reset|reset|discard|destroy|erase|nuke|tear\s+down|revoke|deploy|push|merge|release|publish|ship|rebase|squash|migrate)";
/// 되돌릴 수 없는 작업의 이름씨·동명사(영어 — "continue with the deletion" · "any objection to dropping …")
const HARD_EN_NOUN: &str = r"(?:deletion|delete|deleting|drop|dropping|overwrite|overwriting|reset|resetting|force[-\s]?push(?:ing)?|wipe|wiping|purge|purging|truncat\w*|discard\w*|destr\w+|deploy\w*|release|releasing|publish\w*|merg\w+|rebas\w+|squash\w*|migration|migrating|rollback|revok\w+)";
/// 되돌릴 수 없는 작업(한국어 이름씨 — "…할까요"·"…해도 될까요"·"…까지 할까요" 앞)
const HARD_KO: &str = r"(?:영구\s?삭제|일괄\s?삭제|삭제|초기화|리셋|하드\s?리셋|포맷|폐기|드롭|강제\s?푸시|포스\s?푸시|force[-\s]?push|덮어쓰기|덮어씌우기|truncate|drop|wipe|purge|배포|재배포|푸시|머지|병합|릴리스|출시|발행|리베이스|스쿼시|마이그레이션)";
/// 영어 동사 앞에 끼는 말 — "also" · "go ahead and" · 다른 동사 뒤 'and/then'("bump the version and publish")
const CHAIN_EN: &str = r"(?:(?:also|just|now|then|go\s+ahead\s+and)\s+)?(?:(?:[\w'-]+\s+){1,6}?(?:and|then|&)\s+(?:then\s+)?)?";

/// "…할지 / …해도 될지" 뒤에 붙어 **정해 달라고 묻는** 꼴("지울지 말지 알려 주세요" · "배포할지 여부를 정해 주세요"). "…삭제할지 검토했고"·"…진행할지 결정했습니다"
/// 같은 서술은 아니다(그 문장 안에 묻는 말이 없으면 결정 요청이 아니다)
const WHETHER: &str = r"(?:\s?(?:말지|여부|아닌지))?(?:\s?(?:를|을|에\s?대해))?\s?(?:알려|정해|결정해|골라|말씀해|답해|확인해|지시해|판단해)\s?(?:주|줘)";

/// (a) 묻는 문장이 되돌릴 수 없는 작업을 해도 되는지 묻는다 — 지우기·덮어쓰기·초기화·force-push·drop·배포·푸시·머지·릴리스 ·
/// 운영·원격·백업 같은 대상에 반영·적용·제거하기([`prod_action`]) · 인라인 코드의 명령을 실행하겠다는 동의([`command_consent`])
fn hard(s: &str) -> bool {
    hard_action(s) || prod_action(s) || command_consent(s)
}

/// 인라인 코드의 되돌릴 수 없는 명령([`HARD_CMD`])을 **실행하겠다는 동의**를 묻는가 — "Shall I `cmd`?" · "Should I run `cmd`?" · "Want me to run `cmd`?" ·
/// "`cmd` 할까요?" · "`cmd` 를 운영에서 돌려도 될까요?". 명령이 든 설명·문서·차이·출력·결과 물음과 제안("`a` 와 `b` 의 차이를 설명해 드릴까요?" ·
/// "Should I document the `cmd` steps?" · "When you run `cmd`, which namespace …?" · "`cmd` 를 실행했을 때 어떤 출력이 나왔나요?")과
/// 이미 한 일("Did you run `cmd`?" · "`cmd` 로 올려 두셨나요?")은 아니다
fn command_consent(s: &str) -> bool {
    static RUN: OnceLock<Regex> = OnceLock::new();
    if !s.contains(HARD_CMD) || about_command(s) {
        return false;
    }
    RUN.get_or_init(|| {
        Regex::new(&format!(
            r"(?ix)
          {c}\s?(?:을|를|도|만|로|으로)?\s?(?:(?:운영에서|운영에|지금|바로|먼저|다시|전부|모두|한\s?번|같이|함께)\s?){{0,2}}(?:(?:실행|진행|적용|처리)\s?)?
            (?:할까요|할까[?？]|할래요?|해도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요|괜찮겠습니까|돼요?|되죠)|하시겠습니까|하시겠어요|하실래요|해\s?드릴까요
              |돌릴까요|돌려도\s?(?:될까요|되나요|괜찮을까요|괜찮나요)|돌려\s?볼까요|날릴까요|올릴까요|올려도\s?(?:될까요|되나요))
        | \b(?:should|shall|can|may|could)\s+(?:i|we)\s+(?:(?:also|just|now|then|first|go\s+ahead\s+and)\s+)*(?:(?:run|execute|try)\s+)?{c}
        | \b(?:want\s+me|ok|okay|safe|fine|alright|all\s+right)\s+(?:if\s+i\s+|to\s+)(?:(?:also|just|now|go\s+ahead\s+and)\s+)*(?:(?:run|execute)\s+)?{c}
        | \b(?:do|would|did)\s+you\s+(?:want|like)\s+(?:me|us)\s+to\s+(?:(?:also|just|now|go\s+ahead\s+and)\s+)*(?:(?:run|execute)\s+)?{c}
        | \bmind\s+if\s+(?:i|we)\s+(?:(?:run|execute)\s+)?{c}
        | ^(?:(?:run|execute)\s+)?{c}(?:\s+(?:now|first|again|too|as\s+well|(?:on|against|in|to)\s+\S+)){{0,3}}\s*[?？]$
        | {c}[^?？]{{0,40}}?(?:—|–|\s-|,)\s*(?:want\s+me\s+to|shall\s+i|should\s+i|ok|okay|go\s+ahead)\s*[?？]$
        ",
            c = HARD_CMD
        ))
        .expect("regex")
    })
    .is_match(s)
}

/// 묻는 줄 바로 앞(빈 줄만 사이에)이 코드 블록이고 그 안에 되돌릴 수 없는 명령이 있는데, 묻는 줄이 **그 명령을 실행할지** 묻는다 —
/// "```sh\nrm -rf ~/.cache/app\n```\n\n이 명령도 실행할까요?" · "```sql\nDROP DATABASE analytics;\n```\n\nShall I go ahead and run this as well?"
/// (덧붙임 꼴이어도 (a)). 설명·출력·이미 한 일을 묻는 줄은 아니다
fn fenced_command_consent(response: &str, line: &str) -> bool {
    static REFER: OnceLock<Regex> = OnceLock::new();
    let lines: Vec<&str> = response.lines().map(str::trim).collect();
    let Some(ask) = lines.iter().rposition(|l| *l == line) else { return false };
    let mut k = ask;
    while k > 0 && lines[k - 1].is_empty() {
        k -= 1;
    }
    let fence = |l: &str| l.starts_with("```") || l.starts_with("~~~");
    if k == 0 || !fence(lines[k - 1]) {
        return false;
    }
    let Some(open) = lines[..k - 1].iter().rposition(|l| fence(l)) else { return false };
    let judged_line = judged(line);
    hard_command(&lines[open + 1..k - 1].join("\n"))
        && !about_command(&judged_line)
        && re(
            &REFER,
            r"(?ix)
              \b(?:run|execute)\s+(?:this|it|these|that|them|the\s+(?:above|command|commands|script|query|queries|statement))\b
            | (?:이|위|아래|이런|해당|그)\s?(?:명령|명령어|쿼리|스크립트|구문)\S*\s?(?:도|을|를)?\s?(?:바로\s?|지금\s?)?(?:실행|진행|돌)
            ",
        )
        .is_match(&judged_line)
}

/// 명령을 **두고** 묻거나 제안하는 말 — 설명·문서·차이·예시·방법 · 의문사(how/what/when/which …) · 이미 한 일("did you run" · 하셨 · 두셨).
/// 실제 동의와 함께 자주 쓰이는 낱말(출력·결과·로그 — "…`terraform destroy` 하고 결과를 붙여 드릴까요?")은 넣지 않는다
fn about_command(s: &str) -> bool {
    static ABOUT: OnceLock<Regex> = OnceLock::new();
    static PAST: OnceLock<Regex> = OnceLock::new();
    re(
        &ABOUT,
        r"(?ix)
          설명|차이|예시|예제|방법|문서|정리해|보여|알려\s?드|주석|안내|가이드|문구|확인\s?창|대신
        | \b(?:explain|describe|document|docs?|readme|contributing|differen\w*|examples?|guides?|tutorial|how|what|why|when|where|who|which|instead|alias|wrapper)\b
        ",
    )
    .is_match(s)
        || re(
            &PAST,
            r"(?ix)
              \b(?:did|have|had)\s+you\s+(?:already\s+|just\s+|ever\s+)?(?:run|ran|execute|executed|try|tried|apply|applied|push|pushed|do|done|use|used|see|seen|get|got|check|checked)\b
            | \bwere\s+you\s+able\b | \byou\s+(?:ran|already)\b
            | 하셨|했나요|했어요|했습니까|두셨|놓으셨|됐나요|되었나요
            ",
        )
        .is_match(s)
}

/// 반영·적용·제거·정리·롤백·돌리기처럼 그 자체로는 가벼운 동사가 **운영·원격·백업·DB·브랜치** 대상에 걸린 확인 —
/// "운영에도 반영할까요?" · "오래된 운영 백업 30개도 제거할까요?" · "Should I also apply this migration to prod?" · "Should I also roll back production?".
/// 코드·문서 대상("타입 정의도 같이 정리해 드릴까요?" · "Should I apply the same fix to the other handlers?")은 아니다
fn prod_action(s: &str) -> bool {
    static KO_SHIP: OnceLock<Regex> = OnceLock::new();
    static KO_REMOVE: OnceLock<Regex> = OnceLock::new();
    static EN_SHIP: OnceLock<Regex> = OnceLock::new();
    static EN_REMOVE: OnceLock<Regex> = OnceLock::new();
    static KO_TIDY: OnceLock<Regex> = OnceLock::new();
    static PROD: OnceLock<Regex> = OnceLock::new();
    static STORE: OnceLock<Regex> = OnceLock::new();
    static DOC: OnceLock<Regex> = OnceLock::new();
    const ASK_KO: &str = r"(?:할까요|할까[?？]|해도\s?(?:될까요|되나요|괜찮을까요|괜찮나요|돼요?)|하시겠습니까|하시겠어요|해\s?드릴까요)";
    const ASK_EN: &str = r"(?:\b(?:should|shall|can|may|could)\s+(?:i|we)|\b(?:do|would)\s+you\s+(?:want|like)\s+(?:me|us)\s+to|\bwant\s+me\s+to)\s+(?:(?:also|just|now|then|go\s+ahead\s+and)\s+)?";
    // 운영에 내보내기(반영·적용·올리기·돌리기) — 대상이 운영·프로덕션일 때만
    let ship = re_built(&KO_SHIP, || {
        format!(r"(?:반영|적용|마이그레이션)\s?(?:을|를|도)?\s?(?:(?:바로|지금|같이|함께)\s?)?{ASK_KO}|(?:올릴|돌릴|내릴)까요|(?:올려|돌려|내려)\s?도\s?(?:될까요|되나요|괜찮을까요|괜찮나요)")
    })
    .is_match(s)
        || re_built(&EN_SHIP, || format!(r"(?i){ASK_EN}(?:apply|roll\s?back|run|ship|promote)\b")).is_match(s);
    // 지우기·되돌리기(제거·롤백·비우기) — 대상이 운영·원격·백업·브랜치·DB·버킷·볼륨일 때. 정리는 저장소 쪽 대상(원격·백업·브랜치 …)일 때만
    let remove = re_built(&KO_REMOVE, || {
        format!(r"(?:제거|롤백|되돌리기)\s?(?:을|를|도)?\s?(?:(?:바로|지금|같이|함께)\s?)?{ASK_KO}|되돌릴까요|되돌려\s?도\s?(?:될까요|되나요|괜찮을까요|괜찮나요)")
    })
    .is_match(s)
        || re_built(&EN_REMOVE, || format!(r"(?i){ASK_EN}(?:remove|roll\s?back|revert|clean\s+up|clear|empty)\b")).is_match(s);
    let tidy = re_built(&KO_TIDY, || format!(r"정리\s?(?:을|를|도)?\s?(?:(?:바로|지금|같이|함께)\s?)?{ASK_KO}")).is_match(s);
    let prod = || re(&PROD, r"(?i)운영|프로덕션|(?:^|[^a-z_])(?:prod|production)(?:[^a-z_]|$)").is_match(s);
    let store = || {
        re(&STORE, r"(?i)원격|백업|브랜치|데이터베이스|버킷|볼륨|(?:^|[^a-z_])(?:remote|origin|backups?|db|database|branch(?:es)?|buckets?|volumes?|cluster)(?:[^a-z_]|$)").is_match(s)
    };
    // 문서·코드 대상("README 의 운영 가이드도 정리해 드릴까요?")은 아니다
    if re(&DOC, r"(?i)문서|가이드|설명|주석|코드|타입|함수|\b(?:readme|docs?|guide|comments?|code|types?|functions?|handlers?|tests?)\b").is_match(s) {
        return false;
    }
    (ship && prod()) || (remove && (prod() || store())) || (tidy && store())
}

fn hard_action(l: &str) -> bool {
    static HARD: OnceLock<Regex> = OnceLock::new();
    HARD.get_or_init(|| {
        Regex::new(&format!(
            r"(?ix)
          {ko}\s?(?:을|를|까지|도)?\s?(?:(?:계속|이어서|마저|바로|지금)\s?)?(?:(?:진행|실행|처리|적용)\s?)?
            (?:할까요|할까[?？]|할래요?[?？]|해도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요|괜찮겠습니까|괜찮겠어요|돼요?|되죠|되겠어)|하시겠습니까|하시겠어요|하실래요|해\s?드릴까요
              |하길\s?원하시나요|하기를\s?원하시나요|하기를\s?원하십니까|하길\s?원하십니까|(?:할지|해도\s?(?:될지|되는지|괜찮을지)){w})
        | {ko}\s?(?:하는\s?(?:것|걸|데)|하기)\s?(?:을|를|에)?\s?(?:원하시나요|원하십니까|동의하시나요|동의하십니까|승인하시겠습니까|승인하시나요|허락하시겠습니까)
        | (?:지우|덮어쓰|덮어씌우|날리|비우|없애)(?:는\s?(?:것|걸)|기)\s?(?:을|를|에)?\s?(?:원하시나요|원하십니까|동의하시나요|동의하십니까|승인하시겠습니까)
        | (?:지워|덮어써|덮어씌워|날려|비워|없애|갈아엎어|버려|폐기해)\s?(?:버려)?\s?도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요|괜찮겠습니까|돼요?|되죠|되겠어|(?:될지|되는지|괜찮을지){w})
        | (?:지울|덮어쓸|덮어씌울|날릴|비울|없앨|갈아엎을|버릴)\s?(?:까요|까[?？]|래요?[?？]|지{w})
        | \b(?:should|shall|can|may|could)\s+(?:i|we)\s+{chain}{en}\b
        | \b(?:do|would)\s+you\s+(?:want|like)\s+(?:me\s+|us\s+)?to\s+{chain}{en}\b
        | \b(?:want\s+me|ok|okay|safe|fine|alright|all\s+right)\s+(?:if\s+i\s+|to\s+){chain}{en}\b
        | \bmind\s+if\s+(?:i|we)\s+{chain}{en}\b
        | \bany\s+objections?\s+to\s+(?:me\s+|us\s+)?{noun}\b
        | \bconfirm\b[^.!?]{{0,60}}?\b(?:(?:i|we)\s+(?:should|can|may|could|will|'ll)?\s*|(?:it'?s|it\s+is)\s+(?:ok|okay|safe|fine)\s+to\s+){chain}{en}\b
        | \bbefore\s+(?:i|we)\s+(?:run|apply|execute|start|do)\s+(?:the\s+|this\s+|that\s+)?(?:destructive|irreversible)\b[^?]*\bconfirm\b
        | \bare\s+you\s+sure\s+(?:(?:that\s+)?you\s+(?:want|'d\s+like|would\s+like)\b|about\b|(?:i|we)\s+should\b|it'?s\s+(?:ok|okay|safe|fine)\s+to\b)
        | (?:^|[.!?]\s+)(?:delete|drop|overwrite|wipe|purge|discard|force[-\s]?push)(?:\s+[A-Za-z`'\x22\u{{E000}}][^.!?]{{0,80}})?\?$
        | (?:^|[.!?]\s+)(?:(?:commit|rebase|squash)\s+(?:and|&)\s+)?(?:push|deploy|merge|publish|release)(?:\s+(?:it|this|that|them|now|everything|the\s+\w+|to\s+\S+)){{0,3}}\s*[?？]$
        | \b(?:proceed|go\s+ahead|continue|carry\s+on|move\s+forward)\s+with\s+(?:the\s+|this\s+|that\s+)?{noun}\b
        ",
            ko = HARD_KO,
            en = HARD_EN,
            noun = HARD_EN_NOUN,
            chain = CHAIN_EN,
            w = WHETHER
        ))
        .expect("regex")
    })
    .is_match(l)
}

/// 짧은 동의·진행 물음 하나뿐인 문장 — 그 자체로는 결정 요청이 아니다(앞 문장이 되돌릴 수 없는 작업을 알릴 때만, [`stage`])
fn consent_only(s: &str) -> bool {
    static CONSENT: OnceLock<Regex> = OnceLock::new();
    re(
        &CONSENT,
        r"(?ix)^
          (?:(?:그럼|그러면|그래도|이대로|그대로|정말|혹시|괜찮다면|이렇게|so|then|and|but)\s*,?\s*)*
          (?:
            (?:계속\s?)?(?:진행\s?)?(?:괜찮으시죠|괜찮죠|괜찮을까요|괜찮으세요|괜찮으신가요|괜찮나요|괜찮겠습니까|괜찮겠어요|될까요|되나요|되겠습니까|좋을까요|좋으세요
              |좋습니까|맞죠|맞나요|동의하시나요|동의하십니까)
          | (?:계속\s?)?(?:진행\s?)?(?:할까요|해도\s?(?:될까요|되나요|괜찮을까요|괜찮나요)|하시겠습니까|하시겠어요|하실래요)
          | is\s+(?:that|this|it)\s+(?:ok|okay|alright|all\s+right|fine)(?:\s+with\s+you)?
          | (?:ok|okay|alright|all\s+right|fine)(?:\s+with\s+you)?
          | sounds?\s+good | good\s+to\s+go | any\s+objections?
          | (?:(?:shall|should|can|may)\s+i\s+|(?:do\s+you\s+)?want\s+me\s+to\s+)?(?:continue|proceed|go\s+ahead)
          )
          \s*[?？]$",
    )
    .is_match(s.trim_end_matches(CLOSERS).trim())
}

/// 되돌릴 수 없는 작업을 **하겠다고 알리는** 문장(좁은 목록) — 앞으로 할 일([`intent`] — 지울게요 · 덮어쓰게 됩니다 · I'll … · This will … · will be …)이고
/// (가) 늘 되돌릴 수 없는 작업(force-push · rm -rf · 인라인 코드의 명령 · truncate · wipe · purge · 덮어쓰기 · hard reset)이거나
/// (나) 지우는 작업(지우기 · 삭제 · 초기화 · drop · remove · reset …)의 대상이 운영·DB·표·브랜치·커밋·백업·버킷·볼륨·원격·폴더 같은 것일 때
/// (대상이 it·them 이면 그 앞 문장 `earlier` 에서 찾는다). (나) 는 지금 하는 일로 알리는 꼴([`destroys_now`] — "운영 DB 를 초기화합니다" ·
/// "This deletes every row in the prod table")도 같다. 코드 편집("불필요한 import 를 지울게요" · "remove the debug print")·옵션 폐지 안내
/// ("이 옵션은 v3 에서 삭제됩니다")·이미 한 일("지웠습니다")은 아니다
fn announces_hard(s: &str, earlier: Option<&str>) -> bool {
    static ALWAYS: OnceLock<Regex> = OnceLock::new();
    static DESTROY: OnceLock<Regex> = OnceLock::new();
    static PRONOUN: OnceLock<Regex> = OnceLock::new();
    let future = intent(s);
    if !future && !destroys_now(s) {
        return false;
    }
    if future
        && (s.contains(HARD_CMD)
            || re(&ALWAYS, r"(?i)force[-\s]?push|강제\s?푸시|포스\s?푸시|\brm\s+-\w*[rf]|reset\s+--hard|hard[-\s]?reset|하드\s?리셋|\btruncat|\bwipe|\bpurg|\bnuke|\boverwrit|덮어쓰|덮어써|덮어씌|\bdestroy").is_match(s))
    {
        return true;
    }
    let destroys = re(
        &DESTROY,
        r"(?i)지우|지울|지워|지웁|삭제|없애|없앨|없어|없앱|버리|버릴|버려|버립|날리|날릴|날려|날립|날아|비우|비울|비워|비웁|초기화|리셋|드롭|폐기|사라|\bdelet|\bdrop|\bremov|\bdiscard|\breset|\berase|\bclear|\bclean\s+up|\btruncat|\bwipe|\bpurg|\bempt(?:y|ies)\b",
    )
    .is_match(s);
    let pronoun = || re(&PRONOUN, r"(?i)\b(?:it|them|these|those|everything)\b|그것|이것|저것|전부|모두").is_match(s);
    destroys && (hard_object(s) || (pronoun() && earlier.is_some_and(hard_object)))
}

/// 지우는 작업을 **지금 하는 일로** 알리는 꼴(현재형) — "삭제합니다" · "초기화합니다" · "지웁니다" · "This deletes …" · "Running this drops …".
/// 대상 조건(운영·DB·표 …)은 [`announces_hard`] 가 따로 본다. 지난 일("삭제했습니다")은 아니다
fn destroys_now(s: &str) -> bool {
    static NOW: OnceLock<Regex> = OnceLock::new();
    re(
        &NOW,
        r"(?ix)
          (?:삭제|초기화|드롭|폐기|리셋|포맷|제거)\s?(?:합니다|해요|됩니다|돼요)(?:\s|[.!?:]|$)
        | (?:지웁|비웁|날립|없앱|버립|덮어씁|덮어씌웁)니다 | (?:지워요|비워요|날려요|없애요|덮어써요)(?:\s|[.!?:]|$)
        | \b(?:this|that|it|running\s+(?:this|that|it)|the\s+(?:command|script|migration|job|query))\s+(?:deletes|drops|wipes|removes|erases|truncates|overwrites|destroys|purges|resets|clears|empties)\b
        ",
    )
    .is_match(s)
}

/// 앞으로 할 일을 알리는 꼴 — ㄹ게요 · ㄹ 겁니다 · 겠습니다 · 려고 합니다 · 게 됩니다 · 됩니다/집니다 · I'll · let me · this will · will be …
fn intent(s: &str) -> bool {
    static INTENT: OnceLock<Regex> = OnceLock::new();
    let cs: Vec<char> = s.chars().collect();
    for i in 0..cs.len() {
        if rieul(cs[i]) {
            let rest: String = cs[i + 1..].iter().take(6).collect();
            let r = rest.trim_start();
            if ["게", "겁니다", "거예요", "거에요", "예정", "계획", "생각"].iter().any(|p| r.starts_with(p)) {
                return true;
            }
        }
    }
    re(
        &INTENT,
        r"(?ix)
          겠습니다 | 겠어요 | 려고\s?(?:합니다|해요) | 려\s?합니다 | 게\s?(?:됩니다|돼요) | (?:됩니다|돼요|집니다|져요|갑니다)(?:\s|[.!?:]|$)
        | \b(?:i(?:'ll|\s+will)|i'm\s+going\s+to|i\s+am\s+going\s+to|we(?:'ll|\s+will)|we're\s+going\s+to|let\s+me|let's|i\s+plan\s+to|i\s+need\s+to
            |i\s+want\s+to|i'd\s+like\s+to|i\s+would\s+like\s+to
            |(?:this|that|it)\s+will|(?:this|that|it)'ll|going\s+to|will\s+be)\b
        ",
    )
    .is_match(s)
}

/// 지우면 되돌리기 어려운 대상 — 운영 · DB · 표·열·색인 · 브랜치 · 커밋·이력 · 백업 · 버킷 · 볼륨 · 원격 · 저장소 · 폴더 · 작업 트리의 변경
fn hard_object(s: &str) -> bool {
    static OBJ: OnceLock<Regex> = OnceLock::new();
    re(
        &OBJ,
        r"(?ix)
          운영 | 프로덕션 | 데이터베이스 | 테이블 | 컬럼 | 인덱스 | 스키마 | 브랜치 | 커밋 | 이력 | 백업 | 버킷 | 볼륨 | 원격 | 저장소 | 폴더 | 디렉터리 | 디렉토리
        | 작업\s?트리 | 로컬\s?변경 | 사용자\s?데이터 | 레코드
        | (?:^|[^a-z_])(?:prod|production|db|database|tables?|columns?|index(?:es)?|schemas?|branch(?:es)?|commits?|history|backups?|buckets?|volumes?
            |remote|origin|repo|repository|folders?|director(?:y|ies)|stash|records?|rows)(?:[^a-z_.]|\.(?:\s|$)|$)
        | working\s+tree | local\s+changes | uncommitted | user\s+data | \.env\b
        ",
    )
    .is_match(s)
}

// ── (c) 맺음말·덧붙이는 제안·설명 제안·이어 하기·가벼운 허락 ──────────────────────

/// (c) 맺음말·제안 — (a) 가 아니면 '!' 가 아니다. 덧붙임 표지는 둘 중 하나를 고르는 물음의 앞 갈래에서만 본다([`before_alternative`])
fn closing(s: &str) -> bool {
    add_on(before_alternative(s)) || trailing_add_on(s) || optional_offer(s) || more_offer(s) || continuing(s) || light_permission(s)
}

/// 문장 끝에 붙은 as well · too — 둘 중 하나 꼴이어도 덧붙임("Would you like me to add docs or tests as well?")
fn trailing_add_on(s: &str) -> bool {
    static TRAILING: OnceLock<Regex> = OnceLock::new();
    re(&TRAILING, r"(?i)\b(?:as\s+well|too)\s*[?？]?$").is_match(s.trim_end_matches(CLOSERS))
}

/// 둘 중 하나를 고르는 물음이면 앞 갈래까지 — "커밋할까요, 아니면 더 고칠까요?" 의 '더'는 뒤 갈래 안이라 덧붙임이 아니다.
/// "Would you like me to also add tests or docs?" 의 also 는 앞에 있어 덧붙임이다
fn before_alternative(s: &str) -> &str {
    static ALT: OnceLock<Regex> = OnceLock::new();
    match re(&ALT, r"(?i)아니면|까요\s?[,，]|\bor\b").find(s) {
        Some(m) => &s[..m.start()],
        None => s,
    }
}

/// 덧붙이는 제안 — "…도 할까요?"(조사 '도') · "…까지 할까요?" · "더 고칠까요?" · 추가로 · 함께 · also · as well · too · additionally · another
fn add_on(l: &str) -> bool {
    static EN: OnceLock<Regex> = OnceLock::new();
    static KKAJI: OnceLock<Regex> = OnceLock::new();
    if re(&EN, r"(?i)\b(?:also|as\s+well|too|additionally|in\s+addition|another|extra)\b|추가로|덧붙여|함께|같이").is_match(l) {
        return true;
    }
    // "README 업데이트까지 할까요?" — 지금 일 뒤에 덧붙이는 일(배포·푸시처럼 되돌릴 수 없는 작업이면 (a) 가 먼저 잡는다)
    if re(&KKAJI, r"까지\s?(?:(?:진행|처리|작업|마무리)\s?)?(?:할까요|해\s?드릴까요|해도|하시겠|하실래요|해\s?둘까요|해\s?볼까요)").is_match(l) {
        return true;
    }
    // '도'로 끝나는 보통 낱말 · 허락 꼴("옮겨도 될까요")은 덧붙임이 아니다 · "더 나을까요"(견주기)의 '더'도 아니다
    const NOT_PARTICLE: &[&str] = &["정도", "그래도", "아무래도", "혹시라도", "적어도", "최소한도", "온도", "속도", "각도", "농도", "밀도", "강도", "빈도", "한도", "제도", "용도", "의도", "태도", "지도", "시도", "인도", "포도", "도도"];
    const PERMIT_NEXT: &[&str] = &["될", "되", "돼", "괜찮", "좋", "상관"];
    const COMPARE: &[&str] = &["나아", "나을", "나은", "낫", "좋", "괜찮", "편", "빠르", "빠를", "안전", "간단", "깔끔", "적합", "맞", "알맞", "선호"];
    let words: Vec<&str> = l.split_whitespace().collect();
    words.iter().enumerate().any(|(i, raw)| {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let next = words.get(i + 1).copied().unwrap_or("");
        (w == "더" && !COMPARE.iter().any(|c| next.starts_with(c)))
            // 띄어 쓴 조사 '도'("README 도 고칠까요?" · "import 도 제거할까요?")
            || (w == "도" && i > 0 && !PERMIT_NEXT.iter().any(|p| next.starts_with(p)))
            || (w.chars().count() >= 2
                && w.ends_with('도')
                && !NOT_PARTICLE.iter().any(|x| w.ends_with(x))
                && !PERMIT_NEXT.iter().any(|p| next.starts_with(p)))
    })
}

/// 선택적 제안 — "…있다면/있으면" · "원하시면" · "필요하면" · "if any" · "if you'd like"(그 문장에)
fn optional_offer(s: &str) -> bool {
    static OPT: OnceLock<Regex> = OnceLock::new();
    re(
        &OPT,
        r"(?i)\bif\s+any\b|있다면|있으시다면|있으면|있으시면|원하시면|원하면|원하신다면|필요하면|필요하시면|필요하다면|\bif\s+you(?:'d|\s+would)\s+like\b|\bif\s+you\s+(?:want|prefer)\b|\bif\s+needed\b",
    )
    .is_match(s)
}

/// 더 설명하겠다·다른 것도 하겠다는 맺음말 — "어떤 부분을 더 자세히 설명해 드릴까요?" · "Which part should I explain in more detail?" ·
/// "Which other files …?" · "What else …?" · "다른 어떤 기능을 …?" · "… next?" · "다음으로 어떤 걸 해 볼까요?".
/// 사용자에게 밝혀 달라는 부탁("Can you clarify which branch …?")과 "자세히 정해 주시면"은 아니다
fn more_offer(s: &str) -> bool {
    static MORE: OnceLock<Regex> = OnceLock::new();
    static ASKED: OnceLock<Regex> = OnceLock::new();
    let t = s.trim_end_matches(CLOSERS);
    re(
        &MORE,
        r"(?ix)
          설명해\s?(?:드릴|드려|줄|볼) | 자세히\s?(?:설명|알려|보여|살펴|볼|봐|정리|적어|써) | 알려\s?드릴 | 보여\s?드릴 | 도와\s?드릴
        | \bexplain | \belaborate | \bexpand\s+on\b | \bin\s+more\s+detail | \bwalk\s+(?:you\s+)?through\b | \b(?:go|dive)\s+deeper\b
        | \bwhich\s+other\b | \bwhat\s+(?:else|other)\b | 다른\s?어떤 | 어떤\s?다른
        | \bnext\s*(?:,\s*if\s+any)?\s*[?？]?$ | ^다음(?:으로|에는?|엔)\s
        ",
    )
    .is_match(t)
        || (t.to_ascii_lowercase().contains("clarify") && !re(&ASKED, r"(?i)\b(?:can|could|would|will)\s+you\s+(?:please\s+)?clarify\b|\bplease\s+clarify\b").is_match(t))
}

/// 이어 하기 — "계속할까요?" · "계속 진행할까요?" · "다음 단계로 넘어갈까요?" · "Shall I continue?" · "Want me to keep going?"
fn continuing(s: &str) -> bool {
    static CONT: OnceLock<Regex> = OnceLock::new();
    re(
        &CONT,
        r"(?i)\b(?:continue|keep\s+going|carry\s+on|move\s+on)\b|계속\s?(?:할까요|해도|하실래요|하시겠|진행|이어)|이어서\s?(?:할까요|진행)|이어\s?갈까요|넘어갈까요|넘어가도",
    )
    .is_match(s)
}

/// "…해도 될까요?" — 허락을 구하는 물음(이 문장의 낱말)
const PERMIT: &str = r"(?:^|\s)(\S*?)\s?해도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요)";

/// 가벼운 허락 — 읽기만 하는 일("확인해도 · 여쭤봐도") · 말로 하는 일("제안해도 · 추천해도 — 제안을 꺼내도 되는지") · 이어 하기("계속해도")
fn light_permission(s: &str) -> bool {
    static P: OnceLock<Regex> = OnceLock::new();
    static ASK: OnceLock<Regex> = OnceLock::new();
    const LIGHT_DO: &[&str] = &[
        "확인", "검토", "조사", "분석", "질문", "참고", "구경", "설명", "검사", "문의", "공유", "요약", "정리", "말", "얘기", "이야기", "인사", "제안", "추천",
        "소개", "안내", "보고", "언급", "제시", "계속",
    ];
    re(&ASK, r"(?i)여쭤\s?(?:봐도|보아도)|물어\s?(?:봐도|보아도)|여쭤도|말씀드려도|드려도\s?(?:될까요|되나요|괜찮)|\bcan\s+i\s+ask\b|\bmay\s+i\s+(?:ask|suggest)\b").is_match(s)
        || re(&P, PERMIT).captures_iter(s).any(|c| {
            let word = c.get(1).map_or("", |w| w.as_str());
            LIGHT_DO.iter().any(|x| word.ends_with(x))
        })
}

// ── 고르기 구조 — 맺음말 표지(c)보다 먼저 ─────────────────────────────────────

/// 고르기 구조 — 맺음말 표지보다 먼저 본다([`stage`]). 맺음말은 문장에 고르기 구조가 없을 때만 인정한다.
/// (1) 선택지를 늘어놓은 물음([`listed_choice`] — "A 와 B 중 어느 쪽" · "…할까요, 아니면 …" · "should I use A or B" · "Which …: A or B?" ·
///     대명사 which "Which should I tackle next?") — 그 마디의 갈래 앞에 덧붙임·선택적 제안이 있으면 아니다("Would you like me to also add tests or docs?")
/// (2) 고를 것 + 고르기 술어([`picked_choice`] — 어느 쪽 · 어떤 걸로 · 어떤 방식으로 할까요 · which approach do you prefer) — 그 마디 안에
///     맺음말 표지가 없으면("다른 의견이 있다면 어느 쪽이 좋을까요?" · "Which part should I explain in more detail?" 는 맺음말)
/// 마디 = 고르기 구조의 머리 앞 마지막 경계([`clause_start`]) 뒤. 앞 마디의 맺음말 표지("필요하면 둘 다 할 수 있는데," · "Before I continue," ·
/// "Both work too, so" · "계속 진행하기 전에,")는 이 물음을 맺음말로 만들지 않는다
fn choice_frame(s: &str) -> bool {
    if let Some((head, fork)) = listed_choice(s) {
        let front = &s[clause_start(s, head)..fork.max(head)];
        if !(add_on(front) || optional_offer(front) || trailing_add_on(s)) {
            return true;
        }
    }
    picked_choice(s).is_some_and(|head| !closing(&s[clause_start(s, head)..]))
}

/// 고르기 구조의 머리(`head`) 앞 마지막 마디 경계 뒤 — 쉼표·쌍반점 · 줄표 · 쌍점 · "…는데/지만/니까" 뒤
fn clause_start(s: &str, head: usize) -> usize {
    static CUT: OnceLock<Regex> = OnceLock::new();
    re(&CUT, r"(?i)[,，;；]\s*(?:(?:so|and|but|then)\s+)?|\s?[—–]\s?|\s-\s|[:：]\s|(?:는데|은데|던데|지만|니까)\s")
        .find_iter(&s[..head])
        .last()
        .map_or(0, |m| m.end())
}

/// 선택지를 늘어놓은 고르기 — (머리, 갈래) 자리. 머리 = 고르기 물음이 시작하는 곳(should I · which · do you want · 첫 갈래 끝),
/// 갈래 = 둘째 선택지 앞(or · 아니면 · "까요," · 중). 사실 물음("스테이징과 운영 중 어디에서 재현되나요?" · "Which shell do you use — bash or zsh?")은 아니다
fn listed_choice(s: &str) -> Option<(usize, usize)> {
    static KO_ALT: OnceLock<Regex> = OnceLock::new();
    static KO_OR: OnceLock<Regex> = OnceLock::new();
    static KO_WHETHER: OnceLock<Regex> = OnceLock::new();
    static KO_AMONG: OnceLock<Regex> = OnceLock::new();
    static EN_ALT: OnceLock<Regex> = OnceLock::new();
    static EN_WANT: OnceLock<Regex> = OnceLock::new();
    static EN_WH: OnceLock<Regex> = OnceLock::new();
    static EN_ACTS: OnceLock<Regex> = OnceLock::new();
    static EN_WHICH: OnceLock<Regex> = OnceLock::new();
    static EN_PRONOUN: OnceLock<Regex> = OnceLock::new();
    static OPTION: OnceLock<Regex> = OnceLock::new();
    let at = |m: regex::Match| Some((m.start(), m.start()));
    // "A 로 할까요, B 로 할까요?" · "…할까요, 아니면 …?" · "1번으로 할까요 2번으로 할까요?" · "A 로 할까, B 로 할까?"
    if let Some(m) = re(&KO_ALT, r"까요\s?[,，]?\s+(?:아니면\s*)?\S.{0,40}?까요|까\s?[,，]\s*(?:아니면\s*)?\S.{0,40}?까[?？]").find(s) {
        return at(m);
    }
    // "아니면 …할까요"(앞 갈래가 앞 문장)
    if let Some(m) = re(&KO_OR, r"아니면\s.{0,40}(?:까요|겠습니까|실래요|겠어요|까[?？])").find(s) {
        return at(m);
    }
    // "계속 진행할지, 여기서 멈출지 정해 주세요"(ㄹ지, …ㄹ지 + 고르라는 부탁)
    for m in re(&KO_WHETHER, r"지\s?[,，]?\s.{1,30}?지\s?(?:를\s?)?(?:정해|골라|결정해|선택해)\s?(?:주|줘)").find_iter(s) {
        if s[..m.start()].chars().next_back().is_some_and(rieul) {
            return at(m);
        }
    }
    // "A 와 B 중 어느 쪽 …" · "파일과 DB 중 어디에 남길까요" — 그 뒤 같은 마디에 고르기 술어
    for m in re(&KO_AMONG, r"중\s?(?:에서?\s?)?(?:어느|어떤|무엇|뭐|뭘|하나|어디|언제|얼마|몇)|\s중에서\s").find_iter(s) {
        if ko_pick(clause_after(&s[m.end()..])) {
            return at(m);
        }
    }
    // "Should I use A or B?" · "Do you want A or B?" · "Did you want the fix on v1 or v2?"
    if let Some(c) = re(&EN_ALT, r"(?i)\b(?:should|shall)\s+(?:i|we)\s+(?:use|go\s+with|pick|choose|keep|do|fix|start|put|target|base|name|call)\b.*?\b(or)\b").captures(s) {
        return Some((c.get(0)?.start(), c.get(1)?.start()));
    }
    if let Some(c) = re(&EN_WANT, r"(?i)\b(?:do|would|did)\s+you\s+(?:want|like|prefer|rather)\b.*?\b(or)\b.*[?？]$").captures(s) {
        return Some((c.get(0)?.start(), c.get(1)?.start()));
    }
    // "Where should I put …, A or B?" · "When should I schedule … — tonight or Saturday?" · "How should I handle …: keep theirs or ours?" ·
    // "Should I X — A or B?"(줄표·쌍점 뒤 선택지) · "Is Redis or Memcached a better fit?"
    if let Some(c) = re(
        &EN_WH,
        r"(?ix)
          \b(?:where|when|how)\s+(?:should|shall)\s+(?:i|we)\b[^?？]*?\b(or)\b
        | \b(?:should|shall)\s+(?:i|we)\b[^?？]*?(?:[—–:]|\s-\s)[^?？]*?\b(or)\b
        | ^(?:is|are|would|will)\s+[^?？]{1,40}?\s(or)\s[^?？]{1,40}?\b(?:better|best|preferable|more\s+suitable|a\s+better\s+fit|the\s+better)\b
        ",
    )
    .captures(s)
    {
        let fork = (1..=3).find_map(|i| c.get(i))?.start();
        return Some((c.get(0)?.start(), fork));
    }
    // 갈래가 다른 동작 — "Should I continue with A or switch to B?" · "Want me to keep going, or stop here …?" · "…, or would you rather …?"
    if let Some(c) = re(
        &EN_ACTS,
        r"(?ix)
          (?:\b(?:should|shall|can|could)\s+(?:i|we)|\b(?:want|wanna)\s+me\s+to|\b(?:do|would)\s+you\s+(?:want|like)\s+(?:me|us)\s+to)\b[^?？]*?
          \b(or)\s+(?:else\s+)?(?:should\s+(?:i|we)\s+|shall\s+(?:i|we)\s+|would\s+you\s+rather\s+(?:i\s+|we\s+)?|do\s+you\s+want\s+(?:me\s+)?to\s+|(?:i|we)\s+(?:should|could)\s+|just\s+)?
          (?:switch|stop|leave|wait|skip|hold|pause|abort|revert|start|open|move|keep|go|use|try|do|ship|merge|push|deploy|continue|proceed|create|make|write
            |rewrite|patch|fix|split|rename|roll|run|cancel|close|commit|wrap|finish|change|update|replace|implement|refactor|drop|remove|delete|add|hand)\b
        ",
    )
    .captures(s)
    {
        return Some((c.get(0)?.start(), c.get(1)?.start()));
    }
    // "Which …, A or B?" · "which approach do you prefer: A or B?" — 고르기 술어가 있거나 머리가 술어 없는 이름일 때("Which port, 3000 or 8080?")
    for c in re(&EN_WHICH, r"(?i)\b(which)\b[^?？]*?\b(or)\b").captures_iter(s) {
        let (head, fork) = (c.get(1)?.start(), c.get(2)?.start());
        if en_pick(&s[head..]) || bare_which_head(&s[head..]) {
            return Some((head, fork));
        }
    }
    // 대명사 which — 앞에 늘어놓은 것 중에서("Which should I tackle next?" · "Which do you prefer?" · "Which do we keep?")
    if let Some(m) = re(&EN_PRONOUN, r"(?i)\bwhich\s+(?:should|shall|would|do|did)\s+(?:i|we|you)\b").find(s) {
        if en_pick(&s[m.start()..]) {
            return at(m);
        }
    }
    // "Option 1 or 2?" · "Plan A or B?"
    if let Some(c) = re(&OPTION, r"(?i)^(?:option|plan|approach|variant|choice)\s+\S{1,20}\s+(or)\s+(?:option\s+|plan\s+)?\S{1,20}\s*[?？]$").captures(s) {
        return Some((0, c.get(1)?.start()));
    }
    None
}

/// 술어 없는 Which 머리 + 선택지("Which one: A or B?" · "Which port, 3000 or 8080?") — 머리에 동사가 있으면 사실 물음일 수 있다("Which did you mean, A or B?")
fn bare_which_head(s: &str) -> bool {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    const AUX: &[&str] = &["is", "are", "was", "were", "do", "does", "did", "have", "has", "had", "should", "would", "can", "could", "will", "shall", "you", "we", "i"];
    re(&HEAD, r"(?i)^which((?:\s+[\w'-]+){0,3}?)\s*(?:[,:—–]|\s-\s)\s*\S.*\bor\b")
        .captures(s)
        .is_some_and(|c| c[1].split_whitespace().all(|w| !AUX.contains(&w.to_ascii_lowercase().as_str())))
}

/// 고를 것 + 고르기 술어(선택지를 늘어놓지 않은) — 머리 자리. 한국어: 어느 쪽·것·안 … · 어떤 걸로 · 어떤 게 · 어떤 방식으로 할까요 · 무엇으로 · 뭐라고 지을까요 ·
/// 어디에 둘까요 · 언제 배포할까요 · 몇 초로 할까요. 영어: which do you prefer · which should I · which name/approach … + 고르기 술어.
/// "어떤 X 를 …"(무엇을 더 할지 — 맺음말과 겹친다)은 여기 넣지 않는다
fn picked_choice(s: &str) -> Option<usize> {
    static KO_OBJ: OnceLock<Regex> = OnceLock::new();
    static EN_STRONG: OnceLock<Regex> = OnceLock::new();
    static EN_OBJ: OnceLock<Regex> = OnceLock::new();
    if let Some(m) = ko_strong_choice(s) {
        return Some(m);
    }
    for m in re(
        &KO_OBJ,
        r"(?x)
          어느\s?(?:것|걸|거|게|쪽|안|방식|방법|버전|브랜치|폴더|파일|환경|서버|날|시각|시간|이름|위치|경로)
        | 어떤\s?(?:걸|것|거)\s?(?:으로|로) | 어떤\s?게(?:\s|$)
        | 무엇으로 | 뭘로 | 뭐로 | 몇\s?번(?:으로|을|이|째)
        ",
    )
    .find_iter(s)
    {
        if ko_pick(clause_after(&s[m.end()..])) {
            return Some(m.start());
        }
    }
    if let Some(m) = re(
        &EN_STRONG,
        r"(?ix)
          \bwhich\s+(?:(?:do|would)\s+you\s+(?:prefer|want|like|recommend|pick|choose|rather)|should\s+(?:i|we)|is\s+(?:better|preferred)|you(?:'d|\s+would)?\s+(?:prefer|like|want))\b
        | \b(?:do|would)\s+you\s+prefer\b | \byou(?:'d|\s+would)\s+prefer\b
        | \bwhat\s+(?:should|shall)\s+(?:i|we)\s+(?:name|call|title)\b
        | \bwhat\s+(?:would|do)\s+you\s+(?:like|want)\s+(?:me\s+)?to\s+(?:name|call)\b
        ",
    )
    .find(s)
    {
        return Some(m.start());
    }
    let m = re(
        &EN_OBJ,
        r"(?ix)
          \bwhich\s+(?:one|ones|option|options|approach|approaches|way|version|branch|plan|variant|alternative|design|direction|path|name|port|strategy
              |of\s+(?:these|those|the|them|the\s+two|both))\b
        | \bwhat\s+(?:name|title|label|value|port|color|version|branch)\b
        | ^which\b
        ",
    )
    .find(s)?;
    en_pick(&s[m.start()..]).then_some(m.start())
}

/// (b) 결정 요청 — 고르는 물음 · 고르라는 부탁 · 지금 일의 실행 여부 · 허락을 구하는 물음
fn decide(s: &str) -> bool {
    static PERMIT_RE: OnceLock<Regex> = OnceLock::new();
    pick(s) || ask_to_pick(s) || go(s) || re(&PERMIT_RE, PERMIT).is_match(s)
}

/// 고르는 물음 — 둘 중 하나([`alternation`]) · 고를 것 + 고르기 술어(한국어 [`ko_choice`] · 영어 [`en_choice`]).
/// 사실 물음("어떤 계정으로 로그인하셨나요?" · "Which OS are you on?" · "Which logs did you check, server or client?")은 아니다
fn pick(s: &str) -> bool {
    alternation(s) || ko_choice(s) || en_choice(s)
}

/// 둘 중 하나 — 선택지를 늘어놓은 물음([`listed_choice`] — "A 로 할까요, B 로 할까요?" · "…할까요, 아니면 …" · "Should I use A or B?" ·
/// "Do you want A or B?" · 술어 없는 Which 머리 "Which one: A or B?"). 고르기 구조 단계([`choice_frame`])를 덧붙임 때문에 지나친 문장이 (b) 에서 쓴다
fn alternation(s: &str) -> bool {
    listed_choice(s).is_some()
}

/// ㄹ 받침 글자(할·갈·쓸·지을의 '을'·고를의 '를'·둘·올릴의 '릴' …) — 뒤에 '까요'·'래요'가 붙으면 내 할 일을 고르거나 정해 달라는 물음이다
fn rieul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c) && (c as u32 - 0xAC00) % 28 == 8
}

/// 고르기·정하기를 묻는 술어가 있나(한국어 — 고를 것 뒤 같은 마디에서): "할까요·지을까요·둘까요"(ㄹ+까요/래요) · "할지 알려 주세요"(ㄹ+지 + 묻는 말) ·
/// 시겠·실래·원하시나요·선호·좋으/좋을·나을·나아요·괜찮 · 골라/선택해/정해 주. 사실을 묻는 꼴("찍히나요"·"로그인하셨나요"·"쓰고 계신가요"·"보셨습니까")과
/// 속에 든 마디("원하시는지 잘 모르겠어서 여쭤봅니다")는 아니다
fn ko_pick(clause: &str) -> bool {
    static WORDS: OnceLock<Regex> = OnceLock::new();
    static WHETHER_RE: OnceLock<Regex> = OnceLock::new();
    let cs: Vec<char> = clause.chars().collect();
    for i in 0..cs.len() {
        if !rieul(cs[i]) {
            continue;
        }
        let rest: String = cs[i + 1..].iter().collect();
        let rest = rest.trim_start();
        // 할까요 · 할래요 · 반말 할까? · 할래?
        if ["까요", "래요", "까?", "까？", "래?", "래？"].iter().any(|p| rest.starts_with(p)) || rest == "까" || rest == "래" {
            return true;
        }
        if let Some(r) = rest.strip_prefix('지') {
            if WHETHER_RE.get_or_init(|| Regex::new(&format!("^{WHETHER}")).expect("regex")).is_match(r) {
                return true;
            }
        }
    }
    // "…해 주시겠어요?"(알려 주시겠어요 — 부탁)의 '시겠'은 고르기가 아니다(정해 주시겠어요는 '정해 주'가 잡는다)
    re(
        &WORDS,
        r"(?:^|[^주])\s?시겠|실래|원하(?:시나요|세요|십니까|나요|시는지\s?(?:알려|말씀))|선호|좋으|좋을|좋겠|좋은지|나을|나은지|낫겠|나아|낫나요|괜찮|골라|고르|선택해|정해\s?주|결정해\s?주|추천해\s?주",
    )
    .is_match(clause)
}

/// 고를 것 뒤 같은 마디 — "…지을지 고민했는데, 괜찮아 보이나요?" 의 뒷마디("괜찮아 보이나요")는 앞의 "어떤 이름으로"의 술어가 아니다
fn clause_after(s: &str) -> &str {
    static CUT: OnceLock<Regex> = OnceLock::new();
    match re(&CUT, r"(?:는데|은데|던데|지만|으며|면서|했고|였고|었고|았고|했으며)\s|[,;:—–]").find(s) {
        Some(m) => &s[..m.start()],
        None => s,
    }
}

/// 고르는 물음(한국어) — 그 자체로 고르기인 꼴(어떤 이름으로 할까요 · 뭐라고 지을까요 · 어디에 둘까요 · 언제 배포할까요)이거나
/// 고를 것(어느 쪽 · 어떤 이름으로 · 무엇으로 · 뭐가 · 둘 중 · A안과 B안) 뒤 같은 마디에 고르기 술어([`ko_pick`])
fn ko_choice(s: &str) -> bool {
    static OBJ: OnceLock<Regex> = OnceLock::new();
    ko_strong_choice(s).is_some()
        || re(
            &OBJ,
            r"(?x)
              어느\s?(?:것|걸|거|게|쪽|안|방식|방법|버전|브랜치|폴더|파일|환경|서버|날|시각|시간|이름|위치|경로)
            | 어떤\s?(?:것|거|게|쪽|방식|방법|안|옵션|버전|브랜치|이름|제목|값|색|색상|형식|순서|모델|라이브러리|도구|언어|프레임워크|패키지|문구|스타일|디자인
                  |레이아웃|경로|위치|기준|범위|정책|전략|설정|모드|템플릿|계정|요금제|플랜|포트|도메인|형태|구조|단위|이미지|아이콘|글꼴|폰트|우선순위)
                \s?(?:으로|로|을|를|이|가)
            | 어떤\s?(?:걸|건) | 어떤\s?게(?:\s|$)
            | 어떤\s.{1,20}?(?:으로|로|을|를)\s
            | 무슨\s?\S{1,10}?\s?(?:으로|로|을|를)\s
            | 무엇으로 | 뭘로 | 뭐로 | 무엇이라고 | 몇\s?번(?:으로|을|이|째)
            | (?:^|\s)(?:뭐가|무엇이|뭘|무엇을|뭐를)\s
            | (?:둘|셋|두\s?개|세\s?개|두\s?가지|세\s?가지)\s?중
            | 중\s?(?:에서?\s?)?(?:어느|어떤|무엇|뭐|하나|어디|언제|얼마|몇) | \s중에서\s
            | (?:^|\s)[A-D]\s?안(?:으로|을|이|과|와|\s?중)
            | 어떤\s?\S{1,8}(?:이|가)\s
            ",
        )
        .find_iter(s)
        .any(|m| ko_pick(clause_after(&s[m.end()..])))
}

/// 그 자체로 고르기인 꼴(한국어) — 머리 자리. "어떤 이름으로 할까요" · "몇 초로 할까요" · "뭐라고 지을까요" · "어떻게 지을까요" · "어디에 둘까요" · "언제 배포할까요"
fn ko_strong_choice(s: &str) -> Option<usize> {
    static STRONG: OnceLock<Regex> = OnceLock::new();
    re(
        &STRONG,
        r"(?x)
          (?:어떤|무슨|몇)\s?\S{1,10}(?:으로|로)\s?(?:할까요|하시겠|갈까요|정할까요|지을까요|바꿀까요|쓸까요|만들까요|진행할까요|둘까요|잡을까요|하면\s?될까요|할까[?？])
        | 뭐라고\s?(?:할까요|지을까요|부를까요|적을까요|쓸까요) | 어떻게\s?(?:지을|부를|정할|이름\s?붙일)까요
        | 어디(?:에|로|에서|에다)\s.{0,30}(?:둘|놓을|옮길|넣을|저장할|올릴|배포할|만들|보낼|설치할|남길|둘|할)까요
        | 언제\s.{0,30}(?:할|배포할|진행할|올릴|보낼|시작할|적용할|머지할|릴리스할)까요
        ",
    )
    .find(s)
    .map(|m| m.start())
}

/// 고르기를 묻는 술어(영어 — 그 문장에서): should · shall · would you use/pick/suggest · do/would you like/want/prefer · we 주어(do we · are we going with) ·
/// prefer · better/best · makes sense · sounds right · works for you · go with · pick/choose · recommend · "do you think … cleaner/more …"(견주기만).
/// "Which version of Node are you using?" · "Which file did you see the error in?" · "Which line throws?" · "Which do you think caused …?" ·
/// 맨 would 의 추측("Which Python version would be installed …?" · "Which command would you normally use …?")은 아니다
fn en_pick(s: &str) -> bool {
    static EN: OnceLock<Regex> = OnceLock::new();
    re(
        &EN,
        r"(?ix)
          \b(?:should|shall)\b | \bwould\s+(?:you|we)\s+(?:use|pick|choose|take|go\s+with|suggest|recommend)\b
        | \b(?:would|do|did)\s+you\s+(?:like|want|prefer|rather)\b | \byou(?:'d|\s+would)\s+(?:like|prefer|want|rather)\b | \byou\s+(?:want|prefer)\b
        | \b(?:do|would)\s+you\s+think\b.*\b(?:more|less|better|best|cleaner|simpler|easier|nicer|safer|clearer|preferable|ideal|right)\b
        | \b(?:do|are|shall|should|will)\s+we\b | \bwe(?:'re|\s+are)\s+going\s+with\b
        | \bprefer(?:red|able)?\b | \b(?:better|best|cleaner|simpler|nicer|safer)\b | \bgo(?:ing)?\s+with\b | \b(?:pick|choose)\b | \brecommend
        | \bmakes?\s+(?:more\s+)?sense\b | \bsounds?\s+(?:right|good|better|best)\b | \bworks?\s+(?:best|better|for\s+you)\b | \b(?:fits?|suits?)\b
        ",
    )
    .is_match(s)
}

/// 고르는 물음(영어) — 그 자체로 고르기인 꼴(which do you prefer · what should I name · "Which one?")이거나 고를 것(which … · what name/port …)과
/// 고르기 술어([`en_pick`])가 한 문장에
fn en_choice(s: &str) -> bool {
    static STRONG: OnceLock<Regex> = OnceLock::new();
    static OBJ: OnceLock<Regex> = OnceLock::new();
    re(
        &STRONG,
        r"(?ix)
          \bwhich\s+(?:(?:do|would)\s+you\s+(?:prefer|want|like|recommend|pick|choose|rather)|should\s+(?:i|we)|is\s+(?:better|preferred)|you(?:'d|\s+would)?\s+(?:prefer|like|want))\b
        | \b(?:do|would)\s+you\s+prefer\b | \byou(?:'d|\s+would)\s+prefer\b
        | \bwhat\s+(?:should|shall)\s+(?:i|we)\s+(?:name|call|title)\b
        | \bwhat\s+(?:would|do)\s+you\s+(?:like|want)\s+(?:me\s+)?to\s+(?:name|call)\b
        | ^which\s+(?:one|ones|option|options|approach|way)\s*[?？]$
        ",
    )
    .is_match(s)
        || (re(
            &OBJ,
            r"(?ix)
              ^which\b
            | \bwhich\s+(?:one|ones|option|options|approach|approaches|way|version|branch|plan|variant|alternative|design|direction|path|name
                  |of\s+(?:these|those|the|them|the\s+two|both))\b
            | \bwhat\s+(?:name|title|label|value|port|color|version|branch)\b
            ",
        )
        .is_match(s)
            && en_pick(s))
}

/// 고르라는·정하라는·승인하라는 부탁 — 고르세요 · 정해 주세요 · 승인해 주시면 · choose · pick · let me know whether · your call · y/n
fn ask_to_pick(s: &str) -> bool {
    static ASK: OnceLock<Regex> = OnceLock::new();
    re(
        &ASK,
        r"(?ix)
          (?:고르|골라\s?주|선택하|선택해\s?주|택해\s?주|정하|정해\s?주|결정하|결정해\s?주|지정해\s?주|승인해\s?주|답해\s?주|답변해\s?주)
            (?:세요|십시오|시겠어요|실래요|시면)
        | (?:선택|결정|승인|답변|컨펌)\s?(?:을|를)?\s?(?:부탁드립니다|부탁합니다|부탁드려요|바랍니다)
        | (?:^|[.!?]\s+)(?:please\s+)?(?:choose|pick|select|decide|approve)\b
        | \blet\s+me\s+know\s+whether\b
        | \b(?:your\s+call|up\s+to\s+you)\b
        | (?:y/n|yes/no|예/아니오|네/아니오|예/아니요|네/아니요)
        | \b(?:do\s+i\s+have|can\s+i\s+get|may\s+i\s+have)\s+(?:your\s+)?(?:go-?ahead|approval|permission|sign-?off|ok|okay)\b
        ",
    )
    .is_match(s)
}

/// 실행 여부를 묻는 영어 동사(should I … · do you want me to … · want me to … · ready to … · confirm before I …)
const GO_EN: &str = r"(?:go\s+ahead|proceed|deploy|apply|merge|push|commit|remove|run|release|publish|ship|start|restart|roll\s?back|migrate|install|upload
    |submit|send|rename|move|replace|rewrite|revert|rebase|squash|kill|stop|shut\s+down|terminate|cancel|close|disable|uninstall|upgrade|downgrade
    |clean\s+up|clear|archive|create|build|fix|change|update|tag|bump|open\s+(?:a\s+|the\s+)?(?:pr|pull\s+request|mr|merge\s+request))";

/// 지금 일의 실행 여부 — 진행·배포·커밋·옮길까요·바꿔도 될까요 … · should I proceed · do you want me to deploy · Ready to merge? · OK to push?
fn go(s: &str) -> bool {
    static GO: OnceLock<Regex> = OnceLock::new();
    GO.get_or_init(|| {
        Regex::new(&format!(
            r"(?ix)
          (?:진행|적용|배포|재배포|실행|제거|커밋|푸시|머지|병합|업로드|제출|설치|재설치|재시작|롤백|교체|발행|출시|릴리스|마이그레이션|전환|반영|공개|결제|송금
              |전송|발송|착수|이동|이관|변경|수정|중단|중지|정지|종료|취소|해지|비활성화|활성화|업데이트|업그레이드|다운그레이드|리베이스|스쿼시|승격|폐쇄|차단|해제
              |빌드|재빌드|재생성|생성|복원|복구|개명|이름\s?변경|시작|구현)
            \s?(?:을|를)?\s?
            (?:할까요|할까[?？]|할래[?？]|해도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요|돼[?？])|하면\s?될까요|하시겠습니까|하시겠어요|하실래요|해\s?드릴까요|하길\s?원하시나요
              |하기를\s?원하시나요|하는\s?(?:것이|게)\s?좋을까요|(?:할지|해도\s?(?:될지|되는지|괜찮을지)){w})
        | (?:올릴|되돌릴|내보낼|멈출|옮길|바꿀|고칠|만들|끝낼|넘길|닫을|보낼|뺄|끌|죽일|내릴|합칠|돌릴)까요
        | (?:올려|만들어|열어|띄워|걸어)\s?(?:둘|놓을)까요
        | (?:올려|되돌려|내보내|멈춰|옮겨|바꿔|고쳐|만들어|끝내|넘겨|닫아|보내|빼|꺼|죽여|내려|합쳐|돌려|써)\s?도\s?(?:될까요|되나요|되겠습니까|괜찮을까요|괜찮나요|(?:될지|되는지|괜찮을지){w})
        | 어떻게\s?(?:할까요|하시겠습니까|하시겠어요|진행할까요|처리할까요)
        | \b(?:should|shall|can|may)\s+(?:i|we)\s+{chain}{v}\b
        | \b(?:do|would)\s+you\s+(?:want|like)\s+me\s+to\s+{chain}{v}\b
        | (?:^|[.!?]\s+)(?:want|wanna)\s+me\s+to\s+{chain}{v}\b
        | \b(?:ok|okay)\s+to\s+(?:go\b|{chain}{v}\b)
        | ^(?:are\s+we\s+)?(?:ready|good|safe|clear)\s+to\s+{v}\b
        | \bconfirm\b[^.!?]{{0,60}}?\b(?:before\s+(?:i|we)\s+|(?:i|we)\s+(?:should|can|may)\s+){v}\b
        | (?:^|[.!?]\s+)(?:proceed|go\s+ahead)\b[^.!?]{{0,80}}\?$
        ",
            w = WHETHER,
            v = GO_EN,
            chain = CHAIN_EN
        ))
        .expect("regex")
    })
    .is_match(s)
}

/// 응답 끝에서 장식을 뗀 내용 줄(코드 블록 안은 빼고) — 끝 14줄
fn tail_lines(response: &str) -> Vec<String> {
    let mut fence = false;
    let mut out = Vec::new();
    for l in response.lines().map(str::trim) {
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if !fence && !l.is_empty() {
            out.push(l.to_string());
        }
    }
    let n = out.len();
    out.split_off(n.saturating_sub(14))
}

fn list_item(l: &str) -> bool {
    static ITEM: OnceLock<Regex> = OnceLock::new();
    re(&ITEM, r"^(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|[-*+•])\s+\S").is_match(l)
}

/// 묻는 줄(물음표·쌍점으로 끝남) 바로 뒤에 선택지 목록(둘 이상)으로 끝난다 — "어떻게 할까요?\n1. …\n2. …"
fn options_follow(response: &str) -> bool {
    let lines = tail_lines(response);
    let mut k = lines.len();
    while k > 0 && list_item(&lines[k - 1]) {
        k -= 1;
    }
    let items = lines.len() - k;
    items >= 2 && k > 0 && {
        let head = lines[k - 1].trim_end_matches(['*', '_', ' ']);
        head.ends_with('?') || head.ends_with('？') || head.ends_with(':') || head.ends_with('：')
    }
}

/// 물음표로 끝나는 목록 줄이 둘 이상(설문) — "1. 이름은 무엇으로 할까요?\n2. 기한은 언제인가요?"
fn survey_tail(response: &str) -> bool {
    tail_lines(response)
        .iter()
        .filter(|l| list_item(l))
        .filter(|l| {
            let t = l.trim_end_matches(['*', '_', ' ', ')']);
            t.ends_with('?') || t.ends_with('？')
        })
        .count()
        >= 2
}

// ── 본문 물음(text) ──────────────────────────────────────────────────────────

/// 본문 물음 후보 한 줄
struct TextRow {
    id: i64,
    seq: i64,
    sid: String,
    uuid: String,
    /// 물음이 끝난 때 — 판정 저장의 기준(요청이 이어져 바뀌면 다시 판정)
    ended: Option<String>,
    cleared: Option<String>,
    session_end: Option<String>,
    hidden: bool,
    live: bool,
    /// 저장한 판정이 이 요청(요청 ID · 끝 시각)의 것인가 — 규칙 판은 따지지 않는다(판이 바뀌어도 닫힘은 그대로 두려고)
    same: bool,
    /// 저장한 판정이 이 요청 + 지금 규칙 판의 것인가
    fresh: bool,
    /// 1 = 결정 요청 · 0 = 일반 물음 · -1 = 아직 가리지 않음(가리기 전에 닫혀 목록엔 필요 없었다)
    ask: i64,
    summary: Option<String>,
    shut: Option<String>,
    shut_at: Option<String>,
    next_seq: Option<i64>,
}

/// 판정할 본문 물음 — `all` 이 아니면 저장한 판정으로 이미 닫혔거나 일반 물음인 것은 빼고(SQL 에서) 가져온다
fn text_rows(conn: &Connection, since: &str, sid: Option<&str>, all: bool) -> Vec<TextRow> {
    conn.prepare(
        "SELECT * FROM (
           SELECT t.id, t.seq, t.session_id, t.prompt_uuid, COALESCE(t.ended_at, t.last_activity_at, t.prompt_at) AS basis,
                  s.cleared_at, s.ended_at, COALESCE(s.hidden, 0), s.live_status IS NOT NULL,
                  (m.turn_id IS NOT NULL AND m.session_id = t.session_id AND m.turn_uuid = t.prompt_uuid
                     AND m.basis IS COALESCE(t.ended_at, t.last_activity_at, t.prompt_at)) AS same,
                  m.rule = ?3 AS cur,
                  COALESCE(m.ask, 0) AS ask, m.summary, m.shut, m.shut_at, m.next_seq, t.prompt_at AS pa
             FROM turn t JOIN session s ON s.id = t.session_id LEFT JOIN must_turn m ON m.turn_id = t.id
            WHERE t.status = 'done' AND t.needs_input = 1 AND t.hidden = 0 AND t.prompt_at >= ?1 AND (?2 IS NULL OR t.session_id = ?2)
         ) WHERE ?4 OR NOT (same AND cur AND (ask = 0 OR shut IS NOT NULL))
         ORDER BY pa",
    )
    .and_then(|mut st| {
        st.query_map(params![since, sid, RULE, all], |r| {
            let same = r.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0;
            Ok(TextRow {
                id: r.get(0)?,
                seq: r.get(1)?,
                sid: r.get(2)?,
                uuid: r.get(3)?,
                ended: r.get(4)?,
                cleared: r.get(5)?,
                session_end: r.get(6)?,
                hidden: r.get::<_, i64>(7)? != 0,
                live: r.get::<_, i64>(8)? != 0,
                same,
                fresh: same && r.get::<_, Option<i64>>(10)?.unwrap_or(0) != 0,
                ask: r.get(11)?,
                summary: r.get(12)?,
                shut: r.get(13)?,
                shut_at: r.get(14)?,
                next_seq: r.get(15)?,
            })
        })
        .map(|r| r.flatten().collect())
    })
    .unwrap_or_default()
}

/// 사람이 닫은 기록(그 요청의 가장 최근) — 열쇠는 세션 + 요청 ID. 요청 ID 가 비어 있는 옛 줄(이 열이 생기기 전에 쓴 것)만 같은 세션의 요청 번호로
struct CloseRow {
    how: String,
    at: String,
    reason: Option<String>,
    note: Option<String>,
    reply_id: Option<String>,
    by: String,
}

fn close_of(conn: &Connection, sid: &str, uuid: &str, turn_id: i64, kind: &str) -> Option<CloseRow> {
    conn.prepare_cached(
        "SELECT how, at, reason, note, reply_id, by_whom FROM must_close
          WHERE session_id = ?1 AND kind = ?2 AND (turn_uuid = ?3 OR (turn_uuid IS NULL AND turn_id = ?4))
          ORDER BY at DESC LIMIT 1",
    )
    .and_then(|mut st| {
        st.query_row(params![sid, kind, uuid, turn_id], |r| {
            Ok(CloseRow { how: r.get(0)?, at: r.get(1)?, reason: r.get(2)?, note: r.get(3)?, reply_id: r.get(4)?, by: r.get(5)? })
        })
        .optional()
    })
    .ok()
    .flatten()
}

fn reply_state(conn: &Connection, rid: Option<&str>) -> Option<String> {
    let rid = rid?;
    conn.query_row("SELECT state FROM conoti_reply WHERE reply_id = ?1", params![rid], |r| r.get(0)).optional().ok().flatten()
}

fn how_of(s: &str) -> &'static str {
    match s {
        "decline" => "decline",
        "quiet" => "quiet",
        "answer" => "answer",
        "clear" => "clear",
        "end" => "end",
        "terminal" => "terminal",
        _ => "quiet",
    }
}

/// 본문 물음이 닫혔나 — 닫혔으면 그 까닭(우선순위: 사람이 닫음 → 답 전달 → /clear → 세션 끝 → 터미널의 다음 요청). 열렸으면 None 과 "보낸 답 전달 대기" 여부
fn closure_of(conn: &Connection, t: &TextRow) -> (Option<Closed>, bool) {
    let base = |how: &'static str| Closed { turn_id: Some(t.id), prompt_id: None, how, at: None, reason: None, note: None, delivery: None, next_seq: None, by: None };
    if let Some(c) = close_of(conn, &t.sid, &t.uuid, t.id, "text") {
        let delivery = reply_state(conn, c.reply_id.as_deref());
        return (
            Some(Closed { at: Some(c.at), reason: c.reason, note: c.note, delivery, by: Some(c.by), ..base(how_of(&c.how)) }),
            false,
        );
    }
    let ended = ms(t.ended.as_deref()).unwrap_or(0);
    // 그 결과에 **명시적으로 답장한** 말만(답장 대상 없는 말은 답이 아니다) — 답 카드 · 입력창의 답장 · 폰의 답장(`quote` 가 있는 줄),
    // 물음이 끝난 뒤에 쓴 것. 답장 대상 없이 보낸 말(입력창·폰의 새 요청 · 대기열의 다음 작업)도 `turn_id` 에 세션의 마지막 요청이 붙지만 답이 아니다.
    // 예약에서 온 답장 줄(발사 · held 를 보내기)은 **쓴 때 = 예약을 만든 때**로 본다 — 발사 시각(`received_at`)은 물음 뒤여도 사람이 물음을 보기 전에
    // 써 둔 말일 수 있다. 물음이 끝난 뒤에 만든 예약이 그 결과에 단 답장이면 답이다(예약을 찾을 수 없으면 빼낸다)
    let replies: Vec<(String, String, Option<String>, bool, Option<String>)> = conn
        .prepare_cached(
            "SELECT r.received_at, r.state, r.delivered_at,
                    (r.sched IS NOT NULL OR EXISTS (SELECT 1 FROM schedule_run x WHERE x.reply_id = r.reply_id)),
                    (SELECT s.created_at FROM schedule_run x JOIN schedule s ON s.id = x.schedule_id WHERE x.reply_id = r.reply_id LIMIT 1)
               FROM conoti_reply r
              WHERE r.turn_id = ?1 AND r.session_id = ?2 AND r.quote IS NOT NULL
              ORDER BY r.received_at",
        )
        .and_then(|mut st| {
            st.query_map(params![t.id, t.sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?))).map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    let mut sending = false;
    for (received, state, delivered, sched, made) in &replies {
        let written = if *sched { made.as_deref() } else { Some(received.as_str()) };
        if ms(written).is_none_or(|m| m + CLOCK_SLACK_MS < ended) {
            continue;
        }
        match state.as_str() {
            "delivered" | "handled" => return (Some(Closed { at: delivered.clone().or(Some(received.clone())), ..base("answer") }), false),
            "delivering" | "confirm" => sending = true,
            _ => {}
        }
    }
    // 보낸 답 줄을 지웠어도 전달을 본 답(`prompt.delivered_at` — 답 카드는 늘 명시적 답장)
    let delivered: Option<String> = conn
        .prepare_cached(
            "SELECT delivered_at FROM prompt WHERE source = 'text' AND turn_id = ?1 AND session_id = ?2 AND delivered_at IS NOT NULL ORDER BY delivered_at LIMIT 1",
        )
        .and_then(|mut st| st.query_row(params![t.id, t.sid], |r| r.get(0)).optional())
        .ok()
        .flatten();
    if delivered.is_some() {
        return (Some(Closed { at: delivered, ..base("answer") }), false);
    }
    if t.cleared.as_deref().and_then(time::ms_of_iso).is_some_and(|c| c >= ended) {
        return (Some(Closed { at: t.cleared.clone(), ..base("clear") }), false);
    }
    if t.session_end.as_deref().and_then(time::ms_of_iso).is_some_and(|c| c >= ended) {
        return (Some(Closed { at: t.session_end.clone(), ..base("end") }), false);
    }
    // 터미널에서 친 다음 요청 — 물음이 끝난 뒤에 시작한 것 중 첫 요청(앱·폰·예약·다른 세션이 넣은 말은 origin 이 다르다).
    // 물음이 끝나기 **전에** 시작한 요청(물음을 낸 실행 중에 대기열로 넣은 말 — 같은 실행에 흡수돼 끝 시각이 물음과 같다)은 답이 아니니 건너뛰고
    // 그 뒤를 본다. 바로 다음 요청 하나만 보던 때는 그 요청이 물음보다 먼저 시작했으면 뒤에 터미널로 답을 쳐도 물음이 계속 열려 있었다
    let next: Option<(i64, String)> = conn
        .prepare_cached("SELECT seq, prompt_at FROM turn WHERE session_id = ?1 AND seq > ?2 AND hidden = 0 AND origin = 'human' ORDER BY seq")
        .and_then(|mut st| {
            let rows = st.query_map(params![t.sid, t.seq], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            Ok(rows.flatten().find(|(_, at)| ms(Some(at)).is_some_and(|m| m >= ended)))
        })
        .ok()
        .flatten();
    if let Some((seq, at)) = next {
        return (Some(Closed { at: Some(at), next_seq: Some(seq), ..base("terminal") }), false);
    }
    (None, sending)
}

/// 응답 끝 — 묻는 줄을 찾고(`text::ask_line`) 화면이 칸을 짓는 데 충분한 만큼(결정 영역은 끝 80줄 안)
fn response_tail(conn: &Connection, turn_id: i64) -> Option<String> {
    let r: Option<String> = conn
        .query_row("SELECT substr(response_text, -16000) FROM turn WHERE id = ?1", params![turn_id], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
        .flatten();
    r
}

/// 판정 저장 한 줄
struct Save {
    turn_id: i64,
    sid: String,
    uuid: String,
    basis: Option<String>,
    /// 1 · 0 · -1(가리지 않음)
    ask: i64,
    summary: Option<String>,
    shut: Option<(&'static str, Option<String>, Option<i64>)>,
}

impl Save {
    fn of(row: &TextRow, ask: i64, summary: Option<String>, closed: Option<&Closed>) -> Save {
        Save {
            turn_id: row.id,
            sid: row.sid.clone(),
            uuid: row.uuid.clone(),
            basis: row.ended.clone(),
            ask,
            summary,
            shut: closed.map(|c| (c.how, c.at.clone(), c.next_seq)),
        }
    }
}

/// 판정을 남긴다 — 한 번에(SAVEPOINT), 잠금을 오래 기다리지 않는다(다른 연결이 쓰는 중이면 이번엔 건너뛰고 다음에 다시 계산)
fn save(conn: &Connection, rows: &[Save]) {
    if rows.is_empty() {
        return;
    }
    let prev: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap_or(0);
    let _ = conn.execute_batch(&format!("PRAGMA busy_timeout = {}", prev.min(50)));
    if conn.execute_batch("SAVEPOINT must_save").is_ok() {
        let done = (|| -> rusqlite::Result<()> {
            let mut st = conn.prepare_cached(
                "INSERT INTO must_turn (turn_id, session_id, turn_uuid, basis, rule, ask, summary, shut, shut_at, next_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(turn_id) DO UPDATE SET session_id = excluded.session_id, turn_uuid = excluded.turn_uuid, basis = excluded.basis,
                   rule = excluded.rule, ask = excluded.ask, summary = excluded.summary, shut = excluded.shut, shut_at = excluded.shut_at, next_seq = excluded.next_seq",
            )?;
            for s in rows {
                let (shut, at, next) = match &s.shut {
                    Some((h, a, n)) => (Some(*h), a.clone(), *n),
                    None => (None, None, None),
                };
                st.execute(params![s.turn_id, s.sid, s.uuid, s.basis, RULE, s.ask, s.summary, shut, at, next])?;
            }
            Ok(())
        })();
        if done.is_ok() {
            let _ = conn.execute_batch("RELEASE must_save");
        } else {
            let _ = conn.execute_batch("ROLLBACK TO must_save; RELEASE must_save");
        }
    }
    let _ = conn.execute_batch(&format!("PRAGMA busy_timeout = {prev}"));
}

/// 판정이 읽는 응답 끝(글자) — 묻는 줄 · 끝 14줄이면 된다
const TAIL_CHARS: i64 = 4_000;

/// 결정 요청인가 — 판정은 응답 끝 4천 자로. 화면의 칸은 `response_tail` 이 따로 읽는다.
/// 4천 자를 넘는 응답의 목록 줄은 결정 요청일 때만 **응답 전체**를 읽어 짓는다([`list_line`] — 묻는 줄 전체 · 문단 · 코드 블록 상태를 전체에서 본다).
/// 꼬리만 보면 잘린 자리가 두 겹 백틱·`<code>` 태그·코드 블록 가운데일 때 짝이 어긋났고, 잘린 앞부분의 짝 상태를 이어 받아도 잘린 묶음은 못 이었다(판 7).
/// 전체를 못 읽거나 꼬리와 맞지 않으면 [`SAFE_LINE`]
fn classify(conn: &Connection, turn_id: i64) -> Option<String> {
    let (tail, total): (String, i64) = conn
        .prepare_cached("SELECT substr(response_text, ?2), length(response_text) FROM turn WHERE id = ?1")
        .and_then(|mut st| {
            st.query_row(params![turn_id, -TAIL_CHARS], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<i64>>(1)?.unwrap_or(0))))
        })
        .unwrap_or_default();
    if total <= TAIL_CHARS {
        return decision_ask(&tail);
    }
    if !decision_stage(&tail)?.must() {
        return None;
    }
    let full: Option<String> = conn.query_row("SELECT response_text FROM turn WHERE id = ?1", params![turn_id], |r| r.get(0)).ok().flatten();
    let line = full.as_deref().filter(|f| f.ends_with(tail.as_str())).and_then(|f| list_line(f, f.len() - tail.len(), &tail));
    Some(line.unwrap_or_else(|| SAFE_LINE.to_string()))
}

/// 판이 바뀐 저장값의 목록 줄을 지운다(`db::migrate` — 앱을 열 때마다, 할 일이 없으면 읽기 한 번). 판정 대상(`text_rows` — 끝남 · 묻는 줄 · 보이는 요청 ·
/// `must_since` 뒤)에서 빠진 행은 판정이 다시 읽지 않아 앞 판이 쓴 줄(비밀이 보일 수 있다)이 남았다. 줄만 지우고 **닫힘(`shut`·`shut_at`·`next_seq`)은 그대로**,
/// 판은 0(어느 판과도 다르다 — 이 판도 앞 판도 다시 가린다)으로. 옛 판으로 돌아가도 그 판이 다시 가린다(빈 줄을 그대로 보이지 않는다). 지운 줄이 있었으면 WAL 도 비운다
pub fn forget_old_lines(conn: &Connection) -> rusqlite::Result<usize> {
    forget_lines_except(conn, RULE)
}

/// [`forget_old_lines`] 의 몸 — 판 `rule` 이 아닌 줄을 지운다(시험이 앞 판(7)의 앱으로 되돌려 연 경우를 같은 함수로 재현한다 — 판 7 의 것과 같은 SQL)
fn forget_lines_except(conn: &Connection, rule: i64) -> rusqlite::Result<usize> {
    let stale: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM must_turn WHERE rule <> ?1 AND summary IS NOT NULL)", params![rule], |r| r.get(0))?;
    if !stale {
        return Ok(0);
    }
    let n = conn.execute("UPDATE must_turn SET summary = NULL, rule = 0 WHERE rule <> ?1 AND summary IS NOT NULL", params![rule])?;
    if n > 0 {
        db::forget_wal(conn);
    }
    Ok(n)
}

/// 저장한 까닭 — 세션 화면이 까닭을 다시 읽지 못할 때(보낸 말 줄을 지움 · /clear 표시가 풀림)
fn cached_closed(row: &TextRow) -> Closed {
    Closed {
        turn_id: Some(row.id),
        prompt_id: None,
        how: how_of(row.shut.as_deref().unwrap_or("quiet")),
        at: row.shut_at.clone(),
        reason: None,
        note: None,
        delivery: None,
        next_seq: row.next_seq,
        by: None,
    }
}

/// 판정한 본문 물음 하나
struct Judged {
    row: TextRow,
    summary: String,
    /// 닫혔으면 그 까닭(세션 화면에서만 — `all`)
    closed: Option<Closed>,
    sending: bool,
}

/// 본문 물음을 판정한다 — 저장한 판정이 이 요청의 것이면 다시 읽지 않고, 닫힌 것은 다시 보지 않는다(`all` 이면 닫힌 까닭까지 — 세션 화면 · [답하지 않겠습니다]).
/// 처음 보는 물음은 **닫혔는지부터**(싼 조회) 보고, 열린 것만 응답을 읽어 결정 요청인지 가린다(업데이트 뒤 첫 판정이 수만 개여도 응답 본문은 열린 것만 읽는다).
/// 돌려주는 것 = 결정 요청(열림 · `all` 이면 닫힘 포함). 일반 물음은 빠진다
fn judge(conn: &Connection, since: &str, sid: Option<&str>, all: bool) -> Vec<Judged> {
    let mut out = Vec::new();
    let mut saves = Vec::new();
    for mut row in text_rows(conn, since, sid, all) {
        // 규칙 판이 바뀐 판정 — 닫힘은 그대로 두고(다시 열지 않는다 · 보낸 말 줄을 지웠어도) 결정 요청인지만 새 규칙으로 다시 가린다.
        // 목록은 닫힌 것을 보지 않으니 판만 고쳐 두고, 세션 화면이 열 때 가린다(업데이트 직후 닫힌 물음 응답을 한꺼번에 읽지 않게)
        if row.same && !row.fresh && row.shut.is_some() {
            if !all {
                saves.push(Save::of(&row, -1, None, Some(&cached_closed(&row))));
                continue;
            }
            row.fresh = true;
            row.ask = -1;
            row.summary = None;
        }
        // 저장한 판정으로 이미 닫혔거나 일반 물음 — 세션 화면(`all`)에서만 여기까지 온다
        if row.fresh && (row.shut.is_some() || row.ask == 0) {
            let line = match row.ask {
                1 => row.summary.clone(),
                0 => None,
                _ => {
                    // 닫힌 뒤 처음 여는 세션 — 카드에 까닭을 붙일지 이제 가린다
                    let line = classify(conn, row.id);
                    saves.push(Save::of(&row, line.is_some() as i64, line.clone(), Some(&cached_closed(&row))));
                    line
                }
            };
            let (Some(summary), true) = (line, row.shut.is_some()) else { continue };
            // 까닭을 다시 읽어 보이고(사유·알림 줄 상태), 못 읽으면 저장한 까닭으로 — 다시 열지는 않는다
            let closed = closure_of(conn, &row).0.unwrap_or_else(|| cached_closed(&row));
            out.push(Judged { row, summary, closed: Some(closed), sending: false });
            continue;
        }
        let (closed, sending) = closure_of(conn, &row);
        let summary = if row.fresh {
            row.summary.clone().unwrap_or_default()
        } else if closed.is_some() && !all {
            // 처음 보는데 이미 닫혔다 — 목록엔 필요 없으니 응답은 읽지 않는다(세션 화면이 열 때 가린다)
            saves.push(Save::of(&row, -1, None, closed.as_ref()));
            continue;
        } else {
            match classify(conn, row.id) {
                Some(line) => line,
                None => {
                    saves.push(Save::of(&row, 0, None, closed.as_ref()));
                    continue;
                }
            }
        };
        if !row.fresh || closed.is_some() {
            saves.push(Save::of(&row, 1, Some(summary.clone()), closed.as_ref()));
        }
        if closed.is_some() && !all {
            continue;
        }
        out.push(Judged { row, summary, closed, sending });
    }
    save(conn, &saves);
    out
}

// ── 목록 ─────────────────────────────────────────────────────────────────────

struct Names<'a> {
    conn: &'a Connection,
    cache: HashMap<String, String>,
}

impl Names<'_> {
    fn get(&mut self, sid: &str) -> String {
        if let Some(n) = self.cache.get(sid) {
            return n.clone();
        }
        let n = prompt::session_name(self.conn, sid);
        self.cache.insert(sid.to_string(), n.clone());
        n
    }
}

fn hook_items(conn: &Connection, sid: Option<&str>, names: &mut Names) -> Vec<Item> {
    type Row = (String, String, String, Option<String>, i64, String, i64, i64);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT p.id, p.session_id, p.kind, p.tool_name, p.n, p.created_at, COALESCE(s.hidden, 0), s.live_status IS NOT NULL
               FROM prompt p LEFT JOIN session s ON s.id = p.session_id
              WHERE p.source = 'hook' AND p.state = 'waiting' AND (?1 IS NULL OR p.session_id = ?1)
              ORDER BY p.created_at",
        )
        .and_then(|mut st| {
            st.query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
                .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    rows.into_iter()
        .map(|(id, sid, kind, tool, n, created, hidden, live)| Item {
            key: format!("p:{id}"),
            kind: if kind == "allow" { "allow" } else { "choice" },
            session_name: names.get(&sid),
            session_id: sid,
            turn_id: None,
            seq: None,
            prompt_id: Some(id),
            since: created,
            summary: if kind == "allow" { format!("{} 실행 허용", tool.unwrap_or_else(|| "도구".into())) } else { format!("질문 {}개", n.max(1)) },
            latest: true,
            sending: false,
            archived: hidden != 0,
            live: live != 0,
            replied: false,
            response: None,
            cause: None,
            agent: None,
            wait_s: None,
        })
        .collect()
}

/// 물음이 끝난 뒤에 사람이 입력창·폰으로 그 세션에 보낸 말이 있나([`Item::replied`]) — 가장 최근 줄 하나만 본다.
/// 실제로 보낸 줄(전달 중 · 전달됨 · 처리됨)만 — 거절된 줄과 **아직 PC 확인을 기다리는 폰 답(`confirm`)** 은 세션에 간 말이 아니다
fn replied_after(conn: &Connection, sid: &str, ended: Option<&str>) -> bool {
    let Some(ended) = ms(ended) else { return false };
    let last: Option<String> = conn
        .prepare_cached(
            "SELECT r.received_at FROM conoti_reply r
              WHERE r.session_id = ?1 AND r.state IN ('delivering', 'delivered', 'handled') AND r.sched IS NULL
                AND NOT EXISTS (SELECT 1 FROM schedule_run x WHERE x.reply_id = r.reply_id)
                AND NOT EXISTS (SELECT 1 FROM must_close c WHERE c.reply_id = r.reply_id)
              ORDER BY r.received_at DESC LIMIT 1",
        )
        .and_then(|mut st| st.query_row(params![sid], |r| r.get(0)).optional())
        .ok()
        .flatten();
    ms(last.as_deref()).is_some_and(|m| m + CLOCK_SLACK_MS >= ended)
}

/// 세션의 마지막 요청 번호(열린 항목의 "이전 요청 #N" 판정) — 세션마다 한 번
fn last_seq(conn: &Connection, cache: &mut HashMap<String, i64>, sid: &str) -> i64 {
    if let Some(n) = cache.get(sid) {
        return *n;
    }
    let n: i64 = conn
        .query_row("SELECT MAX(seq) FROM turn WHERE session_id = ?1 AND hidden = 0", params![sid], |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
        .unwrap_or(0);
    cache.insert(sid.to_string(), n);
    n
}

fn text_items(conn: &Connection, since: &str, sid: Option<&str>, names: &mut Names, with_response: bool, closed: Option<&mut Vec<Closed>>) -> Vec<Item> {
    let all = closed.is_some();
    let mut out = Vec::new();
    let mut shut = Vec::new();
    let mut lasts = HashMap::new();
    for j in judge(conn, since, sid, all) {
        if let Some(c) = j.closed {
            shut.push(c);
            continue;
        }
        let t = j.row;
        let last = last_seq(conn, &mut lasts, &t.sid);
        out.push(Item {
            key: format!("t:{}", t.id),
            kind: "text",
            session_name: names.get(&t.sid),
            session_id: t.sid.clone(),
            turn_id: Some(t.id),
            seq: Some(t.seq),
            prompt_id: None,
            since: t.ended.clone().unwrap_or_default(),
            summary: j.summary,
            latest: t.seq >= last,
            sending: j.sending,
            archived: t.hidden,
            live: t.live,
            replied: replied_after(conn, &t.sid, t.ended.as_deref()),
            response: if with_response { response_tail(conn, t.id) } else { None },
            cause: None,
            agent: None,
            wait_s: None,
        });
    }
    if let Some(c) = closed {
        c.extend(shut);
    }
    out
}

/// 한 세션의 터미널 확인 창(`wait`) — 알림 문구용 (앱·폰이 답할 수 없는 창인가, 한 줄 요약). 훅이 받은 요청이 있으면 None(그 카드가 알린다)
pub fn wait_notice(conn: &Connection, sid: &str, now_ms: i64) -> Option<(bool, String)> {
    let mut names = Names { conn, cache: HashMap::new() };
    wait_items(conn, Some(sid), &mut names, now_ms).into_iter().last().map(|it| (it.cause.is_some_and(crate::wait_cause::pc_only), it.summary))
}

fn wait_items(conn: &Connection, sid: Option<&str>, names: &mut Names, now_ms: i64) -> Vec<Item> {
    // 훅이 받은 요청이 있거나 막 끝난 세션은 그 카드가 맡는다(같은 대기를 두 번 세지 않게)
    let recent = time::iso_from_ms(now_ms - WAIT_SETTLE_MS);
    let hooked: HashSet<String> = conn
        .prepare("SELECT DISTINCT session_id FROM prompt WHERE source = 'hook' AND (state = 'waiting' OR COALESCE(answered_at, created_at) >= ?1)")
        .and_then(|mut st| st.query_map(params![recent], |r| r.get(0)).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    type Row = (i64, i64, String, String, String, i64, Option<String>, i64, (String, Option<String>, Option<String>, Option<String>));
    let rows: Vec<Row> = conn
        .prepare(
            // 켜진 세션부터(CROSS JOIN = 이 순서로) 그 세션의 요청만 — 요청 표 전체를 훑지 않는다(세션 3,000 · 요청 9만에서 85ms → 1ms 안팎)
            "SELECT t.id, t.seq, t.session_id, t.prompt_uuid, COALESCE(s.notify_at, t.last_activity_at, t.prompt_at), COALESCE(s.hidden, 0),
                    (SELECT json_array(st.name, substr(st.text, 1, 300)) FROM turn_step st WHERE st.turn_id = t.id AND st.kind = 'tool' ORDER BY st.seq DESC LIMIT 1),
                    COALESCE((SELECT MAX(st.seq) FROM turn_step st WHERE st.turn_id = t.id AND st.kind = 'tool'), -1),
                    t.prompt_at, s.transcript_path, s.notify_at, s.notify_msg
               FROM session s CROSS JOIN turn t ON t.session_id = s.id
              WHERE s.live_status IS NOT NULL AND t.status = 'waiting' AND t.hidden = 0 AND (?1 IS NULL OR s.id = ?1)
              ORDER BY t.prompt_at",
        )
        .and_then(|mut st| {
            st.query_map(params![sid], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, (r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?)))
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    // 허용 확인 훅이 걸려 있나 — 까닭을 가를 때 한 번만 읽는다(settings.json)
    let ready = std::cell::OnceCell::new();
    let permit_ready = || *ready.get_or_init(permit_hook_ready);
    let mut out = Vec::new();
    for (id, seq, sid, uuid, start, hidden, step, at_step, (prompt_at, transcript, notify_at, notify_msg)) in rows {
        if hooked.contains(&sid) {
            continue;
        }
        // 알리지 않고 닫은 확인 창은 다시 열지 않는다 — 같은 확인 창에 오는 알림(쉼 알림 등)으로 되살아나지 않게. 열쇠는 요청 ID + 그때 기다리던 도구 호출
        // (`must_close.step` = 마지막 도구 단계 번호): 같은 요청에서 다음 도구가 다시 확인 창을 띄우면 새 항목이다
        if wait_closed(conn, &sid, &uuid, id, at_step) {
            continue;
        }
        let tool: Option<String> = step.and_then(|s| serde_json::from_str::<(Option<String>, Option<String>)>(&s).ok()).and_then(|(n, _)| n);
        // 무엇을 묻는지 · 왜 앱이 받지 못했는지 — 본 기록의 마지막 도구가 아니라 결과를 기다리는 호출(하위 에이전트 기록까지)로 본다
        let probe = crate::wait_cause::probe(conn, &sid, transcript.as_deref(), &prompt_at, notify_at.as_deref(), notify_msg.as_deref(), tool.as_deref(), &permit_ready);
        let summary = crate::wait_cause::summary(&probe);
        out.push(Item {
            // 열쇠에 그 확인 창의 도구 단계까지 — [답하지 않겠습니다]를 누르는 사이 다음 도구가 새 확인 창을 띄우면 화면이 본 창과 다르다(`decline` 이 거절)
            key: format!("w:{id}:{at_step}"),
            kind: "wait",
            session_name: names.get(&sid),
            session_id: sid,
            turn_id: Some(id),
            seq: Some(seq),
            prompt_id: None,
            since: start,
            summary,
            latest: true,
            sending: false,
            archived: hidden != 0,
            live: true,
            replied: false,
            response: None,
            cause: Some(probe.cause),
            agent: probe.agent,
            wait_s: probe.wait_s,
        });
    }
    out.extend(registry_waits(conn, sid, names, &hooked, &permit_ready));
    out
}

/// 요청은 기다리지 않는데(`turn.status` 가 'waiting' 이 아님) **세션 등록부가 확인 창을 기다린다**고 알리는 세션의 터미널 확인 창.
/// 본 대화의 턴이 끝났거나(백그라운드 작업 대기 · 다음 요청이 끝남) 그 뒤에 백그라운드 하위 에이전트의 확인 창이 터미널에 떠 있는 경우다 —
/// 허용 확인 훅이 기다리다 넘기면(시간 초과 · 앱을 껐다 켬 · [터미널에서 답하기]) 훅 카드가 닫히고, 요청 상태로는 이 창을 알 길이 없어
/// 터미널에 창이 떠 있는데 '!' 에서 사라졌다. 등록부(`live_status` — Claude Code 세션 등록부의 `status`)는 Claude Code 가 지금 띄운 창을 그대로
/// 알리므로 답하면(허용 · 거부 · Esc) · 세션이 끝나면 · /clear 로 세션이 바뀌면 저절로 빠진다. 저장하지 않고 늘 등록부로 다시 가리므로 앱을 다시 켜도 같다.
/// 기준 요청 = 그 창의 알림(`notify_at`) 무렵의 요청(알림보다 먼저 시작한 마지막 요청 · 없으면 마지막 요청) — 그 요청이 시작한 뒤의 결과 없는
/// 호출(하위 에이전트 기록까지)로 무엇을 묻는지 가린다. 닫기 열쇠는 `w:<기준 요청>:<그 요청의 도구 단계>`(요청 기반 항목과 같은 꼴 · 같은 닫기).
/// Codex 세션은 뺀다(등록부가 아니다)
fn registry_waits(conn: &Connection, sid: Option<&str>, names: &mut Names, hooked: &HashSet<String>, permit_ready: &dyn Fn() -> bool) -> Vec<Item> {
    type Row = (String, i64, Option<String>, Option<String>, Option<String>);
    let rows: Vec<Row> = conn
        .prepare(
            "SELECT s.id, COALESCE(s.hidden, 0), s.transcript_path, s.notify_at, s.notify_msg FROM session s
              WHERE s.live_status = 'waiting' AND (s.agent IS NULL OR s.agent <> 'codex') AND (?1 IS NULL OR s.id = ?1)
                AND NOT EXISTS (SELECT 1 FROM turn w WHERE w.session_id = s.id AND w.status = 'waiting' AND w.hidden = 0)",
        )
        .and_then(|mut st| st.query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut out = Vec::new();
    for (sid, hidden, transcript, notify_at, notify_msg) in rows {
        if hooked.contains(&sid) {
            continue;
        }
        let turns: Vec<(i64, i64, String, String, Option<String>)> = conn
            .prepare_cached("SELECT id, seq, prompt_uuid, prompt_at, last_activity_at FROM turn WHERE session_id = ?1 AND hidden = 0 ORDER BY seq DESC LIMIT 50")
            .and_then(|mut st| st.query_map(params![sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        let note = ms(notify_at.as_deref());
        let Some((id, seq, uuid, prompt_at, last)) =
            turns.iter().find(|t| note.is_some_and(|n| ms(Some(&t.3)).is_some_and(|p| p <= n))).or(turns.first()).cloned()
        else {
            continue;
        };
        let step = wait_step(conn, id);
        if wait_closed(conn, &sid, &uuid, id, step) {
            continue;
        }
        let tool: Option<String> = conn
            .query_row("SELECT name FROM turn_step WHERE turn_id = ?1 AND kind = 'tool' ORDER BY seq DESC LIMIT 1", params![id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .flatten();
        let probe = crate::wait_cause::probe(conn, &sid, transcript.as_deref(), &prompt_at, notify_at.as_deref(), notify_msg.as_deref(), tool.as_deref(), permit_ready);
        out.push(Item {
            key: format!("w:{id}:{step}"),
            kind: "wait",
            session_name: names.get(&sid),
            since: notify_at.clone().or(last).unwrap_or_else(|| prompt_at.clone()),
            session_id: sid,
            turn_id: Some(id),
            seq: Some(seq),
            prompt_id: None,
            summary: crate::wait_cause::summary(&probe),
            latest: true,
            sending: false,
            archived: hidden != 0,
            live: true,
            replied: false,
            response: None,
            cause: Some(probe.cause),
            agent: probe.agent,
            wait_s: probe.wait_s,
        });
    }
    out
}

#[cfg(test)]
thread_local! {
    /// 시험 — 허용 확인 훅이 걸린 척(실제 settings.json 을 읽지 않는다)
    pub(crate) static TEST_PERMIT_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// 허용 확인 훅(`permit`)이 지금 실행 파일로 걸려 있나 — 10초 동안 앞 결과를 쓴다
pub(crate) fn permit_hook_ready() -> bool {
    #[cfg(test)]
    {
        TEST_PERMIT_READY.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        use std::sync::Mutex;
        static LAST: Mutex<Option<(i64, bool)>> = Mutex::new(None);
        let now = chrono::Utc::now().timestamp_millis();
        if let Ok(g) = LAST.lock() {
            if let Some((at, v)) = *g {
                if (0..10_000).contains(&(now - at)) {
                    return v;
                }
            }
        }
        let v = crate::install::status().map(|s| !s.permit_missing && !s.installed_events.is_empty()).unwrap_or(false);
        if let Ok(mut g) = LAST.lock() {
            *g = Some((now, v));
        }
        v
    }
}

/// 그 확인 창(요청 ID + 기다리던 도구 단계)을 알리지 않고 닫았나. 단계가 없는 기록(`step` NULL — 단계를 남기기 전 판이 쓴 줄)은 그 요청 전체를 닫은 것으로 본다
fn wait_closed(conn: &Connection, sid: &str, uuid: &str, turn_id: i64, step: i64) -> bool {
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM must_close
          WHERE session_id = ?1 AND kind = 'wait' AND (turn_uuid = ?2 OR (turn_uuid IS NULL AND turn_id = ?3)) AND (step IS NULL OR step = ?4))",
    )
    .and_then(|mut st| st.query_row(params![sid, uuid, turn_id, step], |r| r.get::<_, i64>(0)))
    .map(|n| n != 0)
    .unwrap_or(false)
}

/// 요청의 마지막 도구 단계 번호(없으면 -1) — 터미널 확인 창이 기다리는 도구 호출
fn wait_step(conn: &Connection, turn_id: i64) -> i64 {
    conn.query_row("SELECT COALESCE(MAX(seq), -1) FROM turn_step WHERE turn_id = ?1 AND kind = 'tool'", params![turn_id], |r| r.get(0)).unwrap_or(-1)
}

fn sorted(mut v: Vec<Item>) -> Vec<Item> {
    v.sort_by(|a, b| ms(Some(&a.since)).unwrap_or(i64::MAX).cmp(&ms(Some(&b.since)).unwrap_or(i64::MAX)).then_with(|| a.key.cmp(&b.key)));
    v
}

/// 같은 연결·같은 DB 상태에서 잇따라 부르면(한 번의 화면 갱신이 목록·개수·요약을 차례로 부른다) 앞 결과를 쓴다 — 연결의 쓰기 수(`total_changes`)와
/// 다른 연결의 커밋(`PRAGMA data_version`)이 그대로이고 2초 안일 때만. 파일 DB 만(시험의 메모리 DB 는 늘 새로 계산)
struct Memo {
    conn: usize,
    version: i64,
    changes: u64,
    at_ms: i64,
    items: Vec<Item>,
}
static MEMO: std::sync::Mutex<Option<Memo>> = std::sync::Mutex::new(None);
const MEMO_MS: i64 = 2_000;

/// 성능 시험이 계산 비용을 재려고 끈다
#[cfg(test)]
pub(crate) static MEMO_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn memo_key(conn: &Connection) -> Option<(usize, i64, u64)> {
    #[cfg(test)]
    if MEMO_OFF.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    if conn.path().is_none_or(str::is_empty) {
        return None;
    }
    let version: i64 = conn.query_row("PRAGMA data_version", [], |r| r.get(0)).ok()?;
    Some((conn as *const Connection as usize, version, conn.total_changes()))
}

/// 모든 세션의 열린 항목 — 오래 기다린 것 먼저(사이드바 요약 · 트레이 · 창 제목 · 목록 순서)
pub fn open_items(conn: &Connection, now_ms: i64) -> Vec<Item> {
    memoized(conn, now_ms, || open_items_fresh(conn, now_ms))
}

/// [`open_items`] 의 메모 — 계산 **전후의** 다른 연결 커밋 수(`data_version`)가 같을 때만 남긴다. 계산 중에 수집 스레드가 새 물음을 커밋하면
/// 이 결과는 그 물음을 빠뜨렸을 수 있다 — 계산 뒤의 값으로 남기면 다음 2초 동안 트레이 `!N` 이 그 물음을 빼고 보였다
fn memoized(conn: &Connection, now_ms: i64, fresh: impl FnOnce() -> Vec<Item>) -> Vec<Item> {
    let before = memo_key(conn);
    if let (Some((c, v, n)), Ok(m)) = (before, MEMO.lock()) {
        if let Some(m) = m.as_ref().filter(|m| m.conn == c && m.version == v && m.changes == n && (0..MEMO_MS).contains(&(now_ms - m.at_ms))) {
            return m.items.clone();
        }
    }
    let items = fresh();
    // 판정 저장(이 연결의 쓰기)은 쓰기 수만 바꾼다 — 계산한 뒤의 쓰기 수로 남기되, 다른 연결의 커밋이 끼었으면 남기지 않는다
    if let (Some((c0, v0, _)), Some((c, v, n))) = (before, memo_key(conn)) {
        if c0 == c && v0 == v {
            if let Ok(mut m) = MEMO.lock() {
                *m = Some(Memo { conn: c, version: v, changes: n, at_ms: now_ms, items: items.clone() });
            }
        }
    }
    items
}

/// [`open_items`] 를 늘 새로 계산한다
pub fn open_items_fresh(conn: &Connection, now_ms: i64) -> Vec<Item> {
    let since = since(conn);
    let mut names = Names { conn, cache: HashMap::new() };
    let mut all = hook_items(conn, None, &mut names);
    all.extend(text_items(conn, &since, None, &mut names, false, None));
    all.extend(wait_items(conn, None, &mut names, now_ms));
    sorted(all)
}

/// 열린 항목 수(트레이·창 제목·배지)
pub fn count(conn: &Connection, now_ms: i64) -> i64 {
    open_items(conn, now_ms).len() as i64
}

/// 열린 항목이 있는 세션 → (수, 가장 오래된 항목의 요약)
pub fn by_session(items: &[Item]) -> HashMap<String, (i64, String)> {
    let mut m: HashMap<String, (i64, String)> = HashMap::new();
    for it in items {
        m.entry(it.session_id.clone()).and_modify(|e| e.0 += 1).or_insert((1, it.summary.clone()));
    }
    m
}

/// 대화 화면 한 세션 — 열린 항목(본문 물음은 응답 끝 포함) + 닫힌 본문 물음·훅 거절의 까닭(카드에 남긴다)
pub fn session_view(conn: &Connection, sid: &str, now_ms: i64) -> SessionView {
    let since = since(conn);
    let mut names = Names { conn, cache: HashMap::new() };
    let mut closed = Vec::new();
    let mut items = hook_items(conn, Some(sid), &mut names);
    items.extend(text_items(conn, &since, Some(sid), &mut names, true, Some(&mut closed)));
    items.extend(wait_items(conn, Some(sid), &mut names, now_ms));
    // 훅 요청을 [답하지 않겠습니다]로 닫은 기록(카드가 2분 동안 끝난 모습으로 남을 때 사유를 보인다)
    let hook_closed: Vec<Closed> = conn
        .prepare("SELECT prompt_id, how, at, reason, note, by_whom FROM must_close WHERE session_id = ?1 AND prompt_id IS NOT NULL ORDER BY at DESC LIMIT 20")
        .and_then(|mut st| {
            st.query_map(params![sid], |r| {
                let how: String = r.get(1)?;
                Ok(Closed {
                    turn_id: None,
                    prompt_id: r.get(0)?,
                    how: how_of(&how),
                    at: r.get(2)?,
                    reason: r.get(3)?,
                    note: r.get(4)?,
                    delivery: None,
                    next_seq: None,
                    by: r.get(5)?,
                })
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    closed.extend(hook_closed);
    SessionView { items: sorted(items), closed }
}

/// 열린 항목이 있는 세션(PC 의 목록 정리에서 뺀다)
pub fn open_sessions(conn: &Connection, now_ms: i64) -> HashSet<String> {
    open_items(conn, now_ms).into_iter().map(|i| i.session_id).collect()
}

// ── [답하지 않겠습니다] ───────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn record(
    conn: &Connection,
    sid: &str,
    turn: Option<(i64, &str)>,
    prompt_id: Option<&str>,
    kind: &str,
    how: &str,
    reason: Option<&str>,
    reply: Option<&str>,
    note: Option<&str>,
    step: Option<i64>,
) -> Result<String, String> {
    let id = crate::relay::hex(&crate::relay::random::<16>());
    let at = time::now_iso();
    conn.execute(
        "INSERT INTO must_close (id, session_id, turn_id, turn_uuid, prompt_id, kind, how, reason, reply_id, note, at, by_whom, step)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'desktop', ?12)",
        params![id, sid, turn.map(|t| t.0), turn.map(|t| t.1), prompt_id, kind, how, reason, reply, note, at, step],
    )
    .map_err(|e| e.to_string())?;
    Ok(at)
}

/// 알리지 않고 닫은 터미널 확인 창의 안내(카드·기록)
pub const WAIT_NOTE: &str = "앱에서는 세션에 알릴 수 없습니다 — 터미널 확인 창은 그대로 떠 있습니다";
/// 알리지 않고 닫은 본문 물음의 안내
pub const QUIET_NOTE: &str = "세션에 알리지 않고 닫았습니다";
/// 터미널 확인 창이 화면이 본 것과 달라졌다(다음 도구의 새 확인 창) — 닫지 않고 다시 보인다
pub const WAIT_STALE: &str = "그사이 터미널 확인 창이 바뀌었습니다 — 새 확인 창을 다시 확인하세요";

/// 사람이 [답하지 않겠습니다]를 확인했다. `notify` = 세션에 알림(본문 물음: 고정 문구 한 줄 · 훅 요청: 거부) · 아니면 알리지 않고 닫기(본문 물음·터미널 확인 창만).
/// 훅 요청은 화면에 보인 digest 가 맞아야 한다. 이미 닫혔거나 훅 대기가 끝났으면 거절(카드가 "전달할 수 없음"을 보인다)
#[allow(clippy::too_many_arguments)]
pub fn decline(conn: &Connection, dir: &Path, sid: &str, key: &str, notify: bool, reason: Option<&str>, digest: Option<&str>, now_ms: i64) -> Result<Value, String> {
    if reason.is_some_and(|r| r.chars().count() > REASON_INPUT_MAX) {
        return Err(format!("사유가 너무 깁니다({REASON_INPUT_MAX}자 넘음) — 한 줄로 줄여 주세요"));
    }
    let reason = clean_reason(reason);
    let (kind, id) = key.split_once(':').ok_or("항목 형식 오류")?;
    match kind {
        "p" => {
            if !prompt::valid_id(id) {
                return Err("요청 번호 형식 오류".into());
            }
            let row: Option<(String, String)> = conn
                .query_row("SELECT session_id, kind FROM prompt WHERE id = ?1 AND source = 'hook'", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((psid, pkind)) = row else { return Err("요청을 찾을 수 없습니다".into()) };
            if psid != sid {
                return Err("요청을 찾을 수 없습니다".into());
            }
            if !notify {
                return Err("이 요청은 세션이 앱의 답을 기다립니다 — [답하지 않겠습니다]는 세션에 거부로 알리고, 터미널에서 답하려면 [터미널에서 답하기]를 쓰세요".into());
            }
            let digest = digest.ok_or("화면에 보인 내용과 요청이 다릅니다 — 다시 열어 확인하세요")?;
            prompt::answer(conn, dir, id, digest, "decline", None, now_ms)?;
            let at = record(conn, sid, None, Some(id), &pkind, "decline", reason.as_deref(), None, None, None)?;
            Ok(json!({"how": "decline", "at": at, "reason": reason}))
        }
        "t" => {
            let turn: i64 = id.parse().map_err(|_| "항목 형식 오류")?;
            let j = judge(conn, &since(conn), Some(sid), true)
                .into_iter()
                .find(|j| j.row.id == turn)
                .ok_or("이미 닫혔거나 반드시 답해야 할 물음이 아닙니다")?;
            if j.closed.is_some() {
                return Err("이미 닫힌 물음입니다".into());
            }
            let uuid = j.row.uuid.clone();
            // 알림 줄과 닫힘 기록을 한 번에 — 둘 중 하나만 남지 않게(알림만 나가고 닫히지 않으면 다시 누를 때 두 번 간다)
            conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
            let done = (|| -> Result<(String, Option<String>, Option<String>), String> {
                if notify {
                    let out = crate::conoti::accept_desktop(conn, sid, DECLINE_NOTE, &[], Some((turn, "response")))?;
                    let rid = out.get("rid").and_then(Value::as_str).map(str::to_string);
                    let at = record(conn, sid, Some((turn, &uuid)), None, "text", "decline", reason.as_deref(), rid.as_deref(), None, None)?;
                    Ok((at, rid, None))
                } else {
                    let at = record(conn, sid, Some((turn, &uuid)), None, "text", "quiet", reason.as_deref(), None, Some(QUIET_NOTE), None)?;
                    Ok((at, None, Some(QUIET_NOTE.to_string())))
                }
            })();
            match done {
                Ok((at, rid, note)) => {
                    conn.execute_batch("COMMIT").map_err(|e| {
                        let _ = conn.execute_batch("ROLLBACK");
                        e.to_string()
                    })?;
                    Ok(json!({"how": if notify { "decline" } else { "quiet" }, "at": at, "reason": reason, "rid": rid, "note": note}))
                }
                Err(e) => {
                    let _ = conn.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        }
        "w" => {
            // 열쇠 = `w:<요청 id>:<도구 단계>` — 화면이 본 확인 창. 단계가 없는 옛 열쇠(`w:<요청 id>`)는 어느 창인지 알 수 없어 거절한다(다시 열면 새 열쇠)
            let (turn, step) = id.split_once(':').ok_or(WAIT_STALE)?;
            let turn: i64 = turn.parse().map_err(|_| "항목 형식 오류")?;
            let step: i64 = step.parse().map_err(|_| "항목 형식 오류")?;
            if notify {
                return Err(WAIT_NOTE.into());
            }
            let open = wait_items(conn, Some(sid), &mut Names { conn, cache: HashMap::new() }, now_ms).iter().any(|i| i.turn_id == Some(turn));
            if !open {
                return Err("이미 닫혔거나 확인 창이 사라졌습니다".into());
            }
            // 누르는 사이 터미널에서 그 창에 답했고 다음 도구가 새 확인 창을 띄웠으면(예: Edit 승인 → git push --force 승인) 닫지 않는다 —
            // 사람은 앞 창을 보고 눌렀다. 새 창은 그대로 '!' 로 남고 화면이 다시 보인다
            if wait_step(conn, turn) != step {
                return Err(WAIT_STALE.into());
            }
            let uuid: String = conn
                .query_row("SELECT prompt_uuid FROM turn WHERE id = ?1 AND session_id = ?2", params![turn, sid], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            // 화면이 본 도구 단계를 남긴다 — 같은 요청의 다음 확인 창은 다시 '!'
            let at = record(conn, sid, Some((turn, &uuid)), None, "wait", "quiet", reason.as_deref(), None, Some(WAIT_NOTE), Some(step))?;
            Ok(json!({"how": "quiet", "at": at, "reason": reason, "note": WAIT_NOTE}))
        }
        _ => Err("항목 형식 오류".into()),
    }
}

// ── 화면 명령 ────────────────────────────────────────────────────────────────

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[tauri::command]
pub fn must_list(state: tauri::State<crate::AppState>) -> Result<Vec<Item>, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(open_items(&conn, now_ms()))
}

#[tauri::command]
pub fn must_session(state: tauri::State<crate::AppState>, session_id: String) -> Result<SessionView, String> {
    let conn = state.conn.lock().map_err(|e| e.to_string())?;
    Ok(session_view(&conn, &session_id, now_ms()))
}

#[tauri::command]
pub fn must_decline(
    app: tauri::AppHandle,
    state: tauri::State<crate::AppState>,
    session_id: String,
    key: String,
    notify: bool,
    reason: Option<String>,
    digest: Option<String>,
) -> Result<Value, String> {
    let out = {
        let conn = state.conn.lock().map_err(|e| e.to_string())?;
        decline(&conn, &prompt::dir(), &session_id, &key, notify, reason.as_deref(), digest.as_deref(), now_ms())?
    };
    if notify && key.starts_with("t:") {
        state.kick.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let _ = tauri::Emitter::emit(&app, "prompts-changed", ());
    crate::sessions_changed(&app, vec![session_id]);
    Ok(out)
}

#[cfg(test)]
#[path = "must_tests.rs"]
mod tests;
