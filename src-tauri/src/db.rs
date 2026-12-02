//! 내장 SQLite. 파일 하나(inbox.db)에 WAL 로 쌓는다.
//!
//! 정본은 Claude Code 대화 기록(~/.claude/projects/**/*.jsonl)과 Codex 대화 기록(~/.codex/sessions/**/rollout-*.jsonl)이고 이 DB 는 그걸
//! "요청 1건 = turn 1행" 으로 정리한 파생 저장소다. 단, 읽음·별표·고정 같은
//! **사용자 상태는 여기에만 있다** — 재수집해도 지워지지 않게 upsert 에서 건드리지 않는다.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

pub const SCHEMA_VERSION: i64 = 17;

/// 요청 1건 = 1행. v2: 요청 ID 는 세션 안에서만 유일하다(다른 세션의 같은 ID 가 덮어쓰지 않게).
const TURN_COLUMNS: &str = r#"
    id                 INTEGER PRIMARY KEY,
    session_id         TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    prompt_uuid        TEXT NOT NULL,
    seq                INTEGER NOT NULL,
    origin             TEXT,        -- human | peer
    prompt_source      TEXT,        -- typed | queued | suggestion_accepted | system
    peer_name          TEXT,
    prompt_at          TEXT NOT NULL,
    prompt_text        TEXT,
    slash_command      TEXT,
    understanding      TEXT,        -- 첫 도구 호출 전의 어시스턴트 말
    plan_json          TEXT,        -- TodoWrite/TaskCreate 항목
    summary            TEXT,        -- Claude Code 가 남긴 away_summary
    response_text      TEXT,        -- 마지막 어시스턴트 말 = 결과 보고
    first_reply_at     TEXT,
    last_activity_at   TEXT,
    stopped_at         TEXT,
    ended_at           TEXT,
    duration_ms        INTEGER,     -- 요청 → 끝 (벽시계)
    active_ms          INTEGER,     -- turn_duration 합 (모델이 실제로 일한 시간)
    ttfr_ms            INTEGER,
    status             TEXT NOT NULL DEFAULT 'running',
    needs_input        INTEGER NOT NULL DEFAULT 0,
    hidden             INTEGER NOT NULL DEFAULT 0,   -- /clear 같은 로컬 명령(API 호출 0)
    error_count        INTEGER NOT NULL DEFAULT 0,
    pending_bg         INTEGER NOT NULL DEFAULT 0,
    model              TEXT,
    effort             TEXT,
    api_calls          INTEGER NOT NULL DEFAULT 0,
    input_tokens       INTEGER NOT NULL DEFAULT 0,
    output_tokens      INTEGER NOT NULL DEFAULT 0,
    thinking_tokens    INTEGER NOT NULL DEFAULT 0,
    cache_create_5m    INTEGER NOT NULL DEFAULT 0,
    cache_create_1h    INTEGER NOT NULL DEFAULT 0,
    cache_read         INTEGER NOT NULL DEFAULT 0,
    web_search         INTEGER NOT NULL DEFAULT 0,
    web_fetch          INTEGER NOT NULL DEFAULT 0,
    context_tokens     INTEGER NOT NULL DEFAULT 0,
    tool_calls         INTEGER NOT NULL DEFAULT 0,
    files_changed      INTEGER NOT NULL DEFAULT 0,
    subagent_count     INTEGER NOT NULL DEFAULT 0,
    task_notifications INTEGER NOT NULL DEFAULT 0,
    cwd                TEXT,
    git_branch         TEXT,
    -- 사용자 상태 (재수집이 덮지 않는다)
    read_at            TEXT,
    starred            INTEGER NOT NULL DEFAULT 0,
    notified           INTEGER NOT NULL DEFAULT 0,
    updated_at         TEXT,
    UNIQUE (session_id, prompt_uuid)
"#;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT
);

-- 대화 기록 파일마다 어디까지 읽었나
CREATE TABLE IF NOT EXISTS source_file (
    path       TEXT PRIMARY KEY,
    session_id TEXT,
    size       INTEGER NOT NULL DEFAULT 0,
    mtime_ms   INTEGER NOT NULL DEFAULT 0,
    offset     INTEGER NOT NULL DEFAULT 0,   -- 다음 시작 위치 = 아직 열린 마지막 요청의 첫 줄
    skipped    INTEGER NOT NULL DEFAULT 0    -- 백필 기간 밖이라 그 뒤로 늘어난 부분만 따라가는 파일
);

CREATE TABLE IF NOT EXISTS session (
    id              TEXT PRIMARY KEY,
    transcript_path TEXT,
    project_dir     TEXT,
    title           TEXT,       -- /rename 으로 지은 이름(custom-title)
    agent_name      TEXT,
    live_name       TEXT,       -- 살아 있는 세션 등록부의 이름(nameSource=user)
    git_branch      TEXT,
    cc_version      TEXT,
    model           TEXT,
    first_at        TEXT,
    last_at         TEXT,
    cost_usd        REAL,
    lines_added     INTEGER,
    lines_removed   INTEGER,
    live_status     TEXT,       -- busy | idle | NULL(프로세스 없음)
    live_pid        INTEGER,
    notify_at       TEXT,       -- 마지막 Notification 훅
    notify_msg      TEXT,
    ended_at        TEXT,       -- SessionEnd 훅
    end_reason      TEXT,
    pinned          INTEGER NOT NULL DEFAULT 0,
    hidden          INTEGER NOT NULL DEFAULT 0,  -- 보관(목록·폰에서 뺌)
    archived_at     TEXT,       -- 보관한 시각(v6) — 이 뒤에 온 요청·결과가 있으면 목록으로 되돌린다
    agent           TEXT,       -- 어느 도구의 세션인가(v9): NULL = Claude Code · 'codex' = OpenAI Codex
    cleared_at      TEXT,       -- /clear 로 끝난 시각(v11, SessionEnd reason=clear) — NULL = 끝나지 않음
    cleared_to      TEXT,       -- /clear 뒤 이어서 시작된 새 세션(SessionStart source=clear)
    clear_state     TEXT,       -- 끝난 대화의 처리(v11): 'purge' 삭제 예약 · 'keep' 이력으로 보관 · 'ask' 아직 안 정함(자동 삭제 없음)
    purge_at        TEXT,       -- 삭제 예정 시각(clear_state = 'purge')
    clear_asked     INTEGER NOT NULL DEFAULT 0,  -- 사용자가 확인·결정했나 — 0 이면 "결정해 주세요" 안내를 띄운다
    kept_at         TEXT
);
-- (session_clear_state 인덱스는 열 추가 마이그레이션 뒤에 만든다 — 옛 DB 에서 이 묶음이 먼저 돌기 때문)

-- 삭제 예약 세션을 지운 기록(v11). 값(대화 내용·이름)은 남기지 않고 건수만
CREATE TABLE IF NOT EXISTS purge_log (
    id       INTEGER PRIMARY KEY,
    at       TEXT NOT NULL,
    sessions INTEGER NOT NULL,
    turns    INTEGER NOT NULL,
    reason   TEXT NOT NULL
);

-- 요청 태그(v12) — 한 세션 안에서 여러 주제를 다룰 때 주제별로 나눠 보려는 표식. 사용자 데이터라 이 표들은 재수집이 건드리지 않는다.
CREATE TABLE IF NOT EXISTS tag (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL COLLATE NOCASE UNIQUE,
    color      TEXT NOT NULL DEFAULT '',      -- '#rrggbb' · 빈 값 = 이름으로 정한 자동 색
    minor      INTEGER NOT NULL DEFAULT 0,    -- 1 = 작은 태그(종류 표식) — 사이드바·대표 태그에서 뒤로
    created_at TEXT NOT NULL
);
-- 자동 태깅 규칙: kind = path(요청이 건드린 경로·작업 폴더에 들어 있는 조각) | keyword(요청·응답 글 속 낱말)
CREATE TABLE IF NOT EXISTS tag_rule (
    id      INTEGER PRIMARY KEY,
    tag_id  INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
    kind    TEXT NOT NULL,
    pattern TEXT NOT NULL,
    source  TEXT NOT NULL DEFAULT 'user',     -- user | default | suggested
    UNIQUE (tag_id, kind, pattern)
);
-- 요청 ↔ 태그. state: auto(규칙) · manual(사용자가 붙임) · ai(모델 제안 — 사용자가 받아들이기 전) · off(사용자가 뗌 — 자동으로 다시 붙이지 않는다)
CREATE TABLE IF NOT EXISTS turn_tag (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
    state   TEXT NOT NULL,
    score   REAL NOT NULL DEFAULT 0,
    at      TEXT NOT NULL,
    src     TEXT,                              -- hook = 요청 시점 훅이 정함(0.9.1) · NULL = 0.9.0 의 뒤늦은 규칙 계산(v13 이 지운다)
    PRIMARY KEY (turn_id, tag_id)
);
CREATE INDEX IF NOT EXISTS turn_tag_tag ON turn_tag (tag_id, turn_id) WHERE state IN ('auto', 'manual');
-- 자동 태깅을 마친 요청: 규칙 판(meta tags.rev)이나 요청 내용(turn.updated_at)이 바뀌면 다시 본다
CREATE TABLE IF NOT EXISTS turn_tagged (
    turn_id      INTEGER PRIMARY KEY REFERENCES turn(id) ON DELETE CASCADE,
    rev          INTEGER NOT NULL,
    turn_updated TEXT,
    at           TEXT NOT NULL,
    ai_at        TEXT                          -- 모델에 제안을 물어본 시각(같은 요청을 두 번 묻지 않는다)
);
-- 요청 시점 훅 기록: 요청을 보낼 때 정한 태그(원문은 없다). 대화 기록에서 같은 요청을 읽으면 turn_id 로 이어진다
CREATE TABLE IF NOT EXISTS turn_hint (
    id         INTEGER PRIMARY KEY,
    session_id TEXT NOT NULL,
    key        TEXT NOT NULL,                  -- 프롬프트 지문(정규화한 앞 500자의 SHA-256 앞 8바이트)
    at_ms      INTEGER NOT NULL,
    src        TEXT NOT NULL,                  -- hashtag | rule | project | kind | inherit | none
    tag_ids    TEXT NOT NULL DEFAULT '',
    exact      INTEGER NOT NULL DEFAULT 0,     -- 1 = 앱이 직접 기록(입력창·폰) — 지문이 같을 때만 잇는다
    turn_id    INTEGER,                        -- 이어진 요청(아직 없으면 NULL)
    folder     TEXT                            -- 0.10.1: 폴더 규칙을 요청이 다룬 경로(turn_touch)로 볼 기록이면 '<git 최상위>\n<이름>'(저장소 밖이면 ''). NULL = 볼 일 없음(#태그·낱말로 정함, 또는 0.10.0 이하가 남긴 기록)
);
CREATE INDEX IF NOT EXISTS turn_hint_session ON turn_hint (session_id, at_ms);
CREATE INDEX IF NOT EXISTS turn_hint_turn ON turn_hint (turn_id) WHERE turn_id IS NOT NULL;
-- 요청이 읽거나 고친 경로(작업 폴더·Read·Edit·Grep·Bash 속 절대경로) — 태깅 신호. 이 PC 안에만 있다
CREATE TABLE IF NOT EXISTS turn_touch (
    turn_id INTEGER PRIMARY KEY REFERENCES turn(id) ON DELETE CASCADE,
    paths   TEXT NOT NULL
);

-- turn 표는 TURN_COLUMNS 로 만든다 (마이그레이션에서 재사용)
CREATE INDEX IF NOT EXISTS turn_session_seq ON turn (session_id, seq);
CREATE INDEX IF NOT EXISTS turn_unread ON turn (session_id) WHERE read_at IS NULL;
CREATE INDEX IF NOT EXISTS turn_prompt_at ON turn (prompt_at DESC);

CREATE TABLE IF NOT EXISTS turn_tool (
    turn_id   INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    calls     INTEGER NOT NULL,
    PRIMARY KEY (turn_id, tool_name)
);

CREATE TABLE IF NOT EXISTS turn_file (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    path    TEXT NOT NULL,
    edits   INTEGER NOT NULL,
    PRIMARY KEY (turn_id, path)
);

CREATE TABLE IF NOT EXISTS turn_subagent (
    turn_id     INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL,
    agent_type  TEXT,
    description TEXT,
    background  INTEGER NOT NULL DEFAULT 0,
    started_at  TEXT,
    ended_at    TEXT,
    duration_ms INTEGER,
    PRIMARY KEY (turn_id, seq)
);

-- 작업 과정: 중간 보고·도구 호출·백그라운드 완료 알림…  (append-only)
CREATE TABLE IF NOT EXISTS turn_step (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    seq     INTEGER NOT NULL,
    at      TEXT,
    kind    TEXT NOT NULL,   -- text | tool | task | compact | error | interrupt | continue | summary
    name    TEXT,
    text    TEXT,
    PRIMARY KEY (turn_id, seq)
);

-- 기록에서 지운 요청(v6). 원본을 다시 읽거나 이어서 실행해 생긴 복사본 세션에 같은 요청이 있어도 되살리지 않는다
-- (요청 ID 는 복사본에도 그대로 남는다). 지운 뒤에 새 활동이 붙은 요청과 새 요청은 들어온다.
-- 대화 기록에 ID 가 없어 줄 위치로 만든 ID(pos-…)는 세션 안에서만 같다.
CREATE TABLE IF NOT EXISTS turn_deleted (
    session_id  TEXT NOT NULL,
    prompt_uuid TEXT NOT NULL,
    deleted_at  TEXT NOT NULL,
    PRIMARY KEY (session_id, prompt_uuid)
);
CREATE INDEX IF NOT EXISTS turn_deleted_uuid ON turn_deleted (prompt_uuid);

CREATE TABLE IF NOT EXISTS hook_event (
    id         INTEGER PRIMARY KEY,
    session_id TEXT,
    event      TEXT NOT NULL,
    at         TEXT NOT NULL,
    detail     TEXT
);
CREATE INDEX IF NOT EXISTS hook_event_session ON hook_event (session_id, at);

-- ── 폰 연결(선택 기능) ────────────────────────────────────────────────────
-- 세션별 폰 답: 0 기본(기기 허용을 따름) · 1 이 세션은 폰 답 막음 · 2 받음(v3 의 값, 기본과 같다)
CREATE TABLE IF NOT EXISTS conoti_session (
    session_id TEXT PRIMARY KEY,
    mode       INTEGER NOT NULL DEFAULT 0,
    enabled_at TEXT
);

-- 페어링한 폰(v4). 비밀값(psk)은 여기 없고 데이터 폴더의 relay-identity.json(600)에 있다.
CREATE TABLE IF NOT EXISTS relay_device (
    pid        TEXT PRIMARY KEY,  -- 페어링 번호(16바이트 hex)
    name       TEXT NOT NULL,
    phone_pub  TEXT NOT NULL,     -- 폰 정적 공개키(hex)
    can_reply  INTEGER NOT NULL DEFAULT 1,
    can_manage INTEGER NOT NULL DEFAULT 0,  -- 폰에서 세션 관리(보관함 보기·보관·고정·기록에서 지우기) 허용(v7) — 페어링 때 답 보내기 허용 값을 따른다
    can_schedule INTEGER NOT NULL DEFAULT 0, -- 폰에서 예약 전송을 만들기·고치기·취소·처리(v14) — 기본 끔, PC 설정에서 기기마다 켠다
    created_at TEXT NOT NULL,
    last_seen  TEXT,
    ticket     TEXT,              -- 푸시 티켓(서버가 봉인한 값 — 알림만 보낼 수 있다)
    acct       TEXT,              -- 같은 계정 폰끼리 푸시를 한 번만 보내기 위한 표지(폰이 알린 값 — 권한 판단에 쓰지 않는다)
    -- v15(0.12.0) 승인·권한 — relay/grants.rs. 단계(level)는 열이 아니라 위 세 열의 내림으로 계산한다
    origin             TEXT NOT NULL DEFAULT 'qr',      -- qr(PC 화면 QR·코드) · account(계정 기기, 접속마다 허가증)
    kind               TEXT NOT NULL DEFAULT 'unknown', -- phone · web · desktop · unknown — PC 사람이 고른 값만
    kind_confirmed     INTEGER NOT NULL DEFAULT 0,      -- 1 = PC 사람이 종류를 골랐다(기기·서버 주장으로는 1 이 되지 않는다)
    can_approve        INTEGER NOT NULL DEFAULT 0,      -- 기기 관리 권한(원격 승인·다른 기기 낮추기·해제) — PC 사람만, 쓸 때마다 자격 확인
    approved_by        TEXT,                            -- 원격 승인으로 들였으면 승인한 기기 pid(연쇄 해제)
    server_hold        INTEGER NOT NULL DEFAULT 0,      -- 서버 해제 신호로 멈춤(사람만 푼다)
    hold_reason        TEXT,                            -- client_revoked · env_removed · lookup_revoked
    hold_at            TEXT,
    cid                TEXT,                            -- 계정 디렉터리의 클라이언트 id(계정 기기만)
    permit_acct        TEXT,                            -- 허가증으로 검증된 계정(hex16)
    last_permit_ok_at  TEXT,
    last_permit_cap    TEXT,                            -- view · reply · schedule · manage(서버 상한)
    last_permit_p2p    INTEGER,
    reply_requested_at TEXT,                            -- 원격 승인 기기의 "답하기 요청"
    app                TEXT,                            -- 마지막 hello.app(기기가 알린 값)
    path               TEXT                             -- 마지막 경로 relay · direct · lan
);

-- 기기 접속 기록(v15) — 경로만, IP 없음, 90일
CREATE TABLE IF NOT EXISTS relay_access (
    id   INTEGER PRIMARY KEY,
    pid  TEXT NOT NULL,
    at   TEXT NOT NULL,
    path TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS relay_access_pid ON relay_access (pid, at);

-- 폰에서 온 답. 받은 것은 전부 남긴다(전달 기록)
CREATE TABLE IF NOT EXISTS conoti_reply (
    reply_id     TEXT PRIMARY KEY,
    card_id      TEXT,
    request_id   TEXT,
    turn_id      INTEGER,        -- 답이 달린 카드의 요청
    session_id   TEXT,
    kind         TEXT,
    text         TEXT,
    created_at   TEXT,
    received_at  TEXT NOT NULL,
    state        TEXT NOT NULL,  -- confirm(데스크톱 확인 대기) · delivering · delivered · handled · rejected
    note         TEXT,
    delivered_at TEXT,
    result_turn  INTEGER,        -- 이 답으로 시작된 요청
    acked        TEXT,           -- (v3 평문 카드 시절) 서버에 알린 상태
    device       TEXT,           -- 보낸 폰(relay_device.pid)
    wait_from    TEXT,           -- 폰 말의 10분 시계 시작점. 세션이 앞 작업을 하는 동안은 계속 뒤로 밀린다(v8)
    quote        TEXT,           -- 답장 대상(v10): 'prompt' | 'response' — turn_id 의 요청·결과에 단 답. NULL = 그냥 이어서
    sched        TEXT            -- 예약 전송에서 온 줄(v14): 예약 회차 키(schedule_run). NULL = 예약이 아님 — 꺼진 세션을 이어서 실행하지 않는다
);
CREATE INDEX IF NOT EXISTS conoti_reply_state ON conoti_reply (state);
CREATE INDEX IF NOT EXISTS conoti_reply_received ON conoti_reply (received_at);

-- ── 예약 전송(v14) — 정본 문서는 docs/SCHEDULE.md ────────────────────────────
-- 예약은 대기열(conoti_reply) 밖에 둔다 — 시각이 되는 순간에만 대기열에 한 줄을 넣는다(그 줄의 received_at = 발사 시각이라 3시간 상한이 발사 기준)
CREATE TABLE IF NOT EXISTS schedule (
    id               TEXT PRIMARY KEY,           -- 'sc' + hex16
    rid              TEXT,                       -- 폰이 만든 예약의 멱등 키(같은 rid 로 다시 만들면 처음 것을 돌려준다)
    session_id       TEXT NOT NULL,
    text             TEXT NOT NULL,
    quote            TEXT,                       -- 답장 대상('prompt'|'response') · turn_id 의 요청
    turn_id          INTEGER,
    created_by       TEXT NOT NULL,              -- 'desktop' (폰 예약은 2단계)
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    rev              INTEGER NOT NULL DEFAULT 1, -- 낙관적 잠금
    kind             TEXT NOT NULL,              -- once | after (cron 은 2단계)
    tz               TEXT NOT NULL,              -- 만든 곳의 IANA 시간대
    cron             TEXT,                       -- 2단계
    until_at         TEXT,                       -- 2단계
    max_runs         INTEGER,                    -- 2단계
    runs             INTEGER NOT NULL DEFAULT 0,
    next_due_at      TEXT,                       -- UTC ISO. NULL = 더 발사할 회차 없음
    on_missed        TEXT NOT NULL,              -- run_once | skip | within (놓친 예약 처리 — 예약마다)
    missed_within_min INTEGER,
    busy_policy      TEXT,                       -- NULL(규칙을 따름) | interrupt | after_work | after_quiet (바쁜 세션 처리 — 예약마다 덮어쓰기)
    state            TEXT NOT NULL               -- active | done | cancelled | paused
);
-- 회차. 상태: pending(발사됨·판단 전) · deferred(바쁜 세션/방해금지 창 뒤로 미룸) · fired(대기열에 넣음) · delivered · handled ·
--            held(못 받아 대기 — 사용자가 보내기/버리기) · missed(놓침) · failed(정책상 막음) · cancelled
CREATE TABLE IF NOT EXISTS schedule_run (
    schedule_id   TEXT NOT NULL,
    occurrence_at TEXT NOT NULL,                 -- 원래 발사 시각(UTC ISO)
    created_at    TEXT NOT NULL,                 -- 발사 처리를 시작한 시각(미룸·3시간 상한의 기준)
    fired_at      TEXT,
    reply_id      TEXT,                          -- conoti_reply 로 넘긴 줄
    state         TEXT NOT NULL,
    reason        TEXT,                          -- held 사유 코드: ended | terminal | perm | busy_limit | stuck | policy | cap | rejected
    note          TEXT,
    notified_at   TEXT,                          -- 폰·화면 알림 1회(조건부 UPDATE 로 한 번만)
    renotified_at TEXT,                          -- 다시 받을 수 있게 됐을 때 알림 1회
    PRIMARY KEY (schedule_id, occurrence_at)
);
CREATE TABLE IF NOT EXISTS schedule_att (
    schedule_id TEXT NOT NULL,
    att_id      TEXT NOT NULL,
    ord         INTEGER NOT NULL,
    PRIMARY KEY (schedule_id, ord)
);
-- 방해금지 창(시간대 규칙). days = 월(1)~일(64) 비트
CREATE TABLE IF NOT EXISTS quiet_window (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL DEFAULT '',
    days     INTEGER NOT NULL DEFAULT 127,
    start_hm TEXT NOT NULL,
    end_hm   TEXT NOT NULL,
    tz       TEXT NOT NULL,
    enabled  INTEGER NOT NULL DEFAULT 1
);
-- 바쁜 세션 규칙: scope = session(key = 세션 ID) | tag(key = 태그 id) — action = interrupt | after_work | after_quiet
CREATE TABLE IF NOT EXISTS busy_rule (
    id     INTEGER PRIMARY KEY,
    scope  TEXT NOT NULL,
    key    TEXT NOT NULL,
    action TEXT NOT NULL,
    UNIQUE (scope, key)
);
-- 예약을 받을 수 있는 세션 목록(설정 "허용 세션 목록"일 때만 쓴다)
CREATE TABLE IF NOT EXISTS sched_allow (
    session_id TEXT PRIMARY KEY,
    added_at   TEXT NOT NULL
);

-- ── 이미지 첨부(v5) ─────────────────────────────────────────────────────────
-- 파일은 데이터 폴더 attachments/<id 앞 2자>/<id>.<ext>. id = 저장한 바이트의 SHA-256 → 같은 이미지는 한 벌(attach.rs)
CREATE TABLE IF NOT EXISTS attachment (
    id         TEXT PRIMARY KEY,
    mime       TEXT NOT NULL,
    ext        TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    name       TEXT,              -- 붙일 때의 파일 이름(있으면)
    source     TEXT NOT NULL,     -- desktop | phone (처음 올린 곳)
    created_at TEXT NOT NULL,
    touched_at TEXT NOT NULL,     -- 마지막으로 붙이거나 다시 올린 때 — 보내지 않은 이미지 정리 기준
    touched_by TEXT NOT NULL      -- 그때 어디서(폰 1시간 · 데스크톱 7일)
);
CREATE INDEX IF NOT EXISTS attachment_created ON attachment (created_at);

-- 보낸 말(conoti_reply) ↔ 이미지. 같은 이미지가 여러 말에 붙을 수 있다
CREATE TABLE IF NOT EXISTS reply_attachment (
    reply_id TEXT NOT NULL,
    att_id   TEXT NOT NULL,
    ord      INTEGER NOT NULL,
    PRIMARY KEY (reply_id, ord)
);
CREATE INDEX IF NOT EXISTS reply_attachment_att ON reply_attachment (att_id);

-- 폰이 답보다 먼저 올린 이미지(한 장씩). 답의 atts 는 같은 기기·같은 rid 로 올린 것만 쓸 수 있다
CREATE TABLE IF NOT EXISTS att_upload (
    device TEXT NOT NULL,
    rid    TEXT NOT NULL,
    ord    INTEGER NOT NULL,
    att_id TEXT NOT NULL,
    at     TEXT NOT NULL,
    PRIMARY KEY (device, rid, ord)
);

-- ── 응답 대기 요청(v16, 0.12.0) — prompt.rs ───────────────────────────────
-- 허용 확인(allow)·질문 도구(choice)는 훅(`ai-inbox permit`)이 데이터 폴더 prompts/<id>.req.json 에 쓴 요청(source 'hook'),
-- 본문 선택지·설문(choice·survey)은 데스크톱에서 보낸 답(source 'text', 보낸 말 줄 reply_id). 원문(도구 인자·질문)은 요청 파일에만 두고
-- 여기엔 상태·메타만 — 답 값(민감 칸 포함)은 저장하지 않는다. 상태는 대기 → 끝 한 번만(조건부 UPDATE). 끝난 행은 30일
CREATE TABLE IF NOT EXISTS prompt (
    id          TEXT PRIMARY KEY,
    session_id  TEXT NOT NULL,
    turn_id     INTEGER,
    kind        TEXT NOT NULL CHECK (kind IN ('allow', 'choice', 'survey')),
    source      TEXT NOT NULL CHECK (source IN ('hook', 'text')),
    tool_name   TEXT,
    tool_use_id TEXT,
    agent_id    TEXT,
    mode        TEXT,              -- 훅이 받은 permission_mode
    grade       TEXT,              -- 허용 확인의 위험 등급 A·B·C(prompt::grade)
    n           INTEGER NOT NULL DEFAULT 0,  -- 질문 수
    secret_n    INTEGER NOT NULL DEFAULT 0,  -- 민감 칸 수(text) — 전달 뒤 보낸 말 줄에서 값을 가린다
    questions   TEXT,              -- text 출처: 질문 문구 발췌·종류·민감 여부 JSON(답 없음)
    digest      TEXT,              -- 표준 바이트의 SHA-256(prompt::canonical) — 화면에 보인 것 = 답 대상
    nonce       TEXT,
    state       TEXT NOT NULL CHECK (state IN ('waiting', 'confirm', 'answered', 'cancelled', 'expired', 'elsewhere', 'gone')),
    decision    TEXT,              -- allow · deny · pass · answer
    created_at  TEXT NOT NULL,
    expires_at  TEXT,
    answered_at TEXT,
    answered_by TEXT,              -- desktop
    reply_id    TEXT,
    scrubbed    INTEGER NOT NULL DEFAULT 0,
    hook_pid    INTEGER,
    notified_n  INTEGER NOT NULL DEFAULT 0,
    last_notified_at TEXT,
    delivered_at TEXT,             -- text 출처: 보낸 답이 세션에 전달됐음을 본 때 — 보낸 말 줄을 지워도 카드가 "전달됨"으로 남게
    always      TEXT,              -- hook 출처: "항상 허용"(제안 적용)으로 답한 감사 기록(prompt_always::audit — digest 앞 16자·항목 수·종류@저장 위치, 규칙 글·경로 없음)
    ctl_mode    TEXT               -- hook 출처: [허용하고 모드 바꾸기](세션 제어 — 훅이 setMode 를 지어 냄)로 바꾼 권한 모드 이름
);
CREATE INDEX IF NOT EXISTS prompt_open ON prompt (state, created_at);
CREATE INDEX IF NOT EXISTS prompt_session ON prompt (session_id, created_at);

-- ── 민감 답 메아리 가림 규칙(0.12.0) — prompt.rs ─────────────────────────────
-- 답 카드에서 보낸 답 글마다 "응답에 다시 적히면 가릴 답"의 질문 번호(민감 표시를 켠 자유 입력 칸)만 둔다. 열쇠는 값을 뺀 답 글(mask_secrets)의
-- SHA-256 — 민감 값·답 글은 저장하지 않는다. 수집기는 대화 기록의 보낸 말 줄에서 값을 다시 읽어 가리므로 앱을 다시 켜도 가림이 유지된다.
-- 새 표만 더한다(스키마 버전 그대로 · 옛 판은 모르는 표를 지나친다 · 지우려면 DROP TABLE)
CREATE TABLE IF NOT EXISTS echo_rule (
    session_id TEXT NOT NULL,
    body_key   TEXT NOT NULL,
    numbers    TEXT NOT NULL,      -- 질문 번호 JSON 배열(1부터)
    created_at TEXT NOT NULL,
    PRIMARY KEY (session_id, body_key)
);

-- ── 반드시 답해야 할 사항을 사람이 닫은 기록(0.12.0) — must.rs ─────────────────────
-- [답하지 않겠습니다]를 고른 것만 남긴다(누가 · 언제 · 사유). 답을 보내 전달됐거나 세션이 끝나 저절로 닫힌 것은 다른 표(conoti_reply · session)에서 계산한다.
-- 사유는 한 줄·200자 · 가린 값만(must::clean_reason). 답 값은 없다. 세션을 지우면 함께 지운다(archive::delete_sessions).
-- 새 표만 더한다(스키마 버전 그대로 · 옛 판은 모르는 표를 지나친다 · 지우려면 DROP TABLE)
CREATE TABLE IF NOT EXISTS must_close (
    id         TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    turn_id    INTEGER,            -- 본문 물음(text) · 터미널 확인 창(wait)의 요청(번호 — 다시 쓰일 수 있어 찾을 때는 아래 요청 ID 로)
    turn_uuid  TEXT,               -- 그 요청의 ID(turn.prompt_uuid — 닫힘 열쇠. 이 열이 없는 옛 DB 에는 migrate 가 열을 더하고 채운다)
    prompt_id  TEXT,               -- 훅 요청(allow · choice)
    kind       TEXT NOT NULL,      -- allow · choice · text · wait
    how        TEXT NOT NULL,      -- decline(세션에 알림) · quiet(알리지 않고 닫음)
    reason     TEXT,               -- 사유 한 줄(가린 값)
    reply_id   TEXT,               -- 세션에 보낸 고정 문구 줄(conoti_reply)
    note       TEXT,               -- 세션에 알릴 수 없었던 까닭 등(고정 문구)
    at         TEXT NOT NULL,
    by_whom    TEXT NOT NULL,      -- desktop
    step       INTEGER             -- 터미널 확인 창(wait): 닫을 때 기다리던 도구 단계(turn_step.seq, 없으면 -1) — 같은 요청의 다음 확인 창은 다시 연다.
                                   -- NULL = 단계를 남기기 전 판이 쓴 줄(그 요청 전체를 닫은 것으로 본다). 옛 DB 에는 migrate 가 열을 더한다
);
CREATE INDEX IF NOT EXISTS must_close_turn ON must_close (turn_id) WHERE turn_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS must_close_session ON must_close (session_id, at);

-- ── 반드시 답해야 할 본문 물음의 판정 저장(0.12.0) — must.rs `judge` ─────────────────────
-- 결정 요청인가 · 묻는 줄 · 닫힌 까닭을 요청마다 한 번만 계산해 둔다(세션 3,000 · 요청 9만에서 갱신마다 0.5초 넘게 걸리던 것).
-- 다시 계산할 수 있는 값뿐이다(지워도 된다) — 같은 요청(요청 ID · 끝 시각 · 규칙 판)이 아니면 다시 판정. 요청을 지우면 함께 지워진다.
-- 새 표만 더한다(스키마 버전 그대로 · 옛 판은 모르는 표를 지나친다 · 지우려면 DROP TABLE)
CREATE TABLE IF NOT EXISTS must_turn (
    turn_id    INTEGER PRIMARY KEY REFERENCES turn(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    turn_uuid  TEXT NOT NULL,      -- 요청 번호가 다른 요청에 다시 쓰였으면 맞지 않아 다시 판정한다
    basis      TEXT,               -- 판정한 물음의 끝 시각 — 요청이 이어져 바뀌면 다시 판정
    rule       INTEGER NOT NULL,   -- 판정 규칙 판(must::RULE)
    ask        INTEGER NOT NULL,   -- 1 = 반드시 답할 결정 요청 · 0 = 일반 물음('!' 아님) · -1 = 가리기 전에 이미 닫힘(목록엔 필요 없어 응답을 읽지 않음)
    summary    TEXT,               -- 묻는 줄
    shut       TEXT,               -- 닫힌 까닭(answer · decline · quiet · clear · end · terminal) — NULL = 열림. 한 번 닫히면 다시 열지 않는다
    shut_at    TEXT,
    next_seq   INTEGER
);
CREATE INDEX IF NOT EXISTS must_turn_session ON must_turn (session_id);

-- ── 음성 대화 받아쓰기(v17, 0.13.0) — voice.rs · relay/voice_rpc.rs ─────────────────────────
-- 폰이 종단간 통로로 보낸 음성 대화 전사(`voice_transcript`). 음성 대화 하나 = (기기, vid) 노트 하나 · 말 하나 = 턴 한 줄(가린 글).
-- 세션을 지우면 함께 지워진다(외래 키 — 옛 판의 세션 지우기도). 자동 삭제는 없다(사용자가 지울 때까지). `turn` 표와 섞지 않는다.
-- 새 표만 더한다(옛 판은 모르는 표를 지나친다 · 지우려면 DROP TABLE voice_turn; DROP TABLE voice_note)
CREATE TABLE IF NOT EXISTS voice_note (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,   -- 지운 번호를 다시 쓰지 않게(받아쓰기 파일 이름·참고 블록이 이 번호를 쓴다)
    session_id  TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    device      TEXT NOT NULL,                       -- relay_device.pid
    vid         TEXT NOT NULL,                       -- 폰이 만든 음성 대화 표지
    started_at  TEXT NOT NULL,                       -- 첫 턴의 ts(폰 시각)
    last_at     TEXT NOT NULL,                       -- 마지막 턴의 ts(폰 시각)
    ended_at    TEXT,                                -- 끝 표지를 받은 때(PC 시각) · NULL = 진행 중
    received_at TEXT NOT NULL,                       -- 노트를 만든 때(PC 시각 — 기기당 하루 한도)
    updated_at  TEXT NOT NULL,                       -- 마지막으로 턴을 받은 때(PC 시각 — 끝 표지 없이 끝난 것으로 볼 때)
    n_turns     INTEGER NOT NULL DEFAULT 0,
    n_chars     INTEGER NOT NULL DEFAULT 0,
    ref_state   TEXT NOT NULL DEFAULT 'pending'
                CHECK (ref_state IN ('pending', 'attached', 'skipped', 'blocked')),
    ref_reply   TEXT,                                -- 붙여 보낸 conoti_reply.reply_id
    ref_block   TEXT,                                -- 붙인 참고 블록 글(화면·폰에서 뗄 때 바이트 대조)
    UNIQUE (device, vid)
);
CREATE INDEX IF NOT EXISTS voice_note_session ON voice_note (session_id, started_at);
CREATE INDEX IF NOT EXISTS voice_note_device ON voice_note (device, received_at);
CREATE TABLE IF NOT EXISTS voice_turn (
    note_id INTEGER NOT NULL REFERENCES voice_note(id) ON DELETE CASCADE,
    i       INTEGER NOT NULL,                        -- 0 부터(폰의 from/have 번호)
    role    TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'other')),
    text    TEXT NOT NULL,                           -- 가린 뒤의 글(text::redact)
    ts      TEXT,
    PRIMARY KEY (note_id, i)
);
-- 0.14.0 세션 제어(session_ctl.rs) — 세션별 권한 모드·모델·effort 덮어쓰기(이 앱이 다음에 시작·이어 실행할 때 붙는다).
-- 새 표만(스키마 버전 그대로 — 옛 판은 모르는 표를 지나칠 뿐 · 지우려면 DROP TABLE)
CREATE TABLE IF NOT EXISTS session_ctl (
    session_id TEXT PRIMARY KEY,
    mode       TEXT,                                 -- Claude 권한 모드 · Codex 샌드박스
    model      TEXT,
    effort     TEXT,
    updated_at TEXT NOT NULL,
    updated_by TEXT NOT NULL                         -- desktop · phone:<기기>
);
-- 세션 제어 감사 — 누가·어디서·무엇을(값은 모드·모델·effort 이름뿐). 최근 2,000줄
CREATE TABLE IF NOT EXISTS ctl_log (
    id         INTEGER PRIMARY KEY,
    session_id TEXT NOT NULL,
    at         TEXT NOT NULL,
    by         TEXT NOT NULL,                        -- desktop · phone:<기기>
    via        TEXT NOT NULL,                        -- session(다음 시작) · task(새 작업) · dialog(확인 창 — 즉시)
    field      TEXT NOT NULL,                        -- mode · model · effort
    value      TEXT                                  -- NULL = 덮어쓰기 지움
);
"#;

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        crate::paths::ensure_private_dir(dir);
    }
    let conn = Connection::open(path)?;
    // 대화 내용이 들어 있으므로 본인만 읽게 (WAL·SHM 은 SQLite 가 DB 파일 권한을 따라 만든다).
    // secure_delete = FAST: 지우거나 덮어쓴 값이 **같은 페이지 안** 빈 자리에 남지 않게 0 으로 채운다 — 추가 입출력이 드는 경우는 건너뛰는 판이라
    // 느려지지 않지만, 그래서 통째로 빈 페이지(빈 페이지 목록으로 가는 페이지 — 한 페이지(4KB)를 넘는 값이 넘쳐 담긴 overflow 페이지 등)는 지우지 않는다.
    // 그런 값의 흔적은 그 페이지가 다시 쓰이거나 VACUUM 할 때까지 DB 파일에 남을 수 있다(SECURITY.md "지운 값의 흔적")
    crate::paths::make_private_file(path);
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 8000;
         PRAGMA journal_size_limit = 4194304;
         PRAGMA secure_delete = FAST;",
    )?;
    // 옛 버전이 만든 보조 파일(-wal·-shm)도 본인 전용으로
    for suffix in ["-wal", "-shm"] {
        let side = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        if side.exists() {
            crate::paths::make_private_file(&side);
        }
    }
    Ok(conn)
}

#[cfg(test)]
mod migrate_tests {
    #[test]
    fn v7_gives_manage_only_to_devices_that_may_reply() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        super::migrate(&c).unwrap();
        // v6 모양으로 되돌린 뒤 기기 둘(답 허용·답 막음)
        c.execute_batch("ALTER TABLE relay_device DROP COLUMN can_manage;").unwrap();
        super::set_meta(&c, "schema_version", "6").unwrap();
        for (pid, can_reply) in [("aa", 1), ("bb", 0)] {
            c.execute(
                "INSERT INTO relay_device (pid, name, phone_pub, can_reply, created_at) VALUES (?1, '폰', 'ff', ?2, 't')",
                rusqlite::params![pid, can_reply],
            )
            .unwrap();
        }
        super::migrate(&c).unwrap();
        let m = |pid: &str| c.query_row("SELECT can_manage FROM relay_device WHERE pid = ?1", [pid], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((m("aa"), m("bb")), (1, 0), "답을 막아 둔 기기에 지우기 권한이 생기면 안 된다");
    }

    /// main(0.10.x)의 db.rs 를 그대로 실행해 뽑은 v14 스키마
    const SCHEMA_V14: &str = include_str!("../tests/fixtures/v14_schema.sql");

    const V15_COLS: &[&str] = &[
        "origin", "kind", "kind_confirmed", "can_approve", "approved_by", "server_hold", "hold_reason", "hold_at", "cid", "permit_acct",
        "last_permit_ok_at", "last_permit_cap", "last_permit_p2p", "reply_requested_at", "app", "path",
    ];

    fn has_col(c: &rusqlite::Connection, table: &str, col: &str) -> bool {
        c.query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, col], |r| r.get::<_, i64>(0)).unwrap() > 0
    }

    #[test]
    fn migration_v14_to_v15_adds_columns_keeps_devices_schedules_tags_reads_and_backs_up() {
        use rusqlite::params;
        let dir = std::env::temp_dir().join(format!("aiinbox-mig15-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(SCHEMA_V14).unwrap();
        super::set_meta(&c, "schema_version", "14").unwrap();
        assert!(!has_col(&c, "relay_device", "origin"), "픽스처는 v14 모양");
        // 옛 데이터: 세션·요청(읽음·별표)·기기 셋(옛 조합 포함)·폰 예약과 대기 회차·요청 태그·대기열 줄
        c.execute_batch(
            "INSERT INTO session (id, title, pinned) VALUES ('s-0001', '세션', 1);
             INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status, read_at, starred) VALUES ('s-0001', 'u1', 1, '2026-09-30T00:00:00.000Z', 'done', '2026-09-30T01:00:00.000Z', 1);
             INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status) VALUES ('s-0001', 'u2', 2, '2026-09-30T02:00:00.000Z', 'done');
             INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_manage, can_schedule, created_at, last_seen, ticket, acct)
               VALUES ('d-reply', '답 폰', 'aa', 1, 0, 0, '2026-08-01T00:00:00.000Z', '2026-09-30T00:00:00.000Z', 'pt1.x', '0123456789abcdef'),
                      ('d-combo', '옛 조합', 'bb', 0, 1, 0, '2026-08-02T00:00:00.000Z', NULL, NULL, NULL),
                      ('d-full', '전부', 'cc', 1, 1, 1, '2026-08-03T00:00:00.000Z', NULL, NULL, 'fedcba9876543210');
             INSERT INTO schedule (id, rid, session_id, text, created_by, created_at, updated_at, kind, tz, next_due_at, on_missed, state)
               VALUES ('sc0000000000000001', 'rid-0001', 's-0001', '예약 글', 'd-full', '2026-09-30T00:00:00.000Z', '2026-09-30T00:00:00.000Z', 'once', 'Asia/Seoul', NULL, 'within', 'active');
             INSERT INTO schedule_run (schedule_id, occurrence_at, created_at, state, reason) VALUES ('sc0000000000000001', '2026-09-30T03:00:00.000Z', '2026-09-30T03:00:00.000Z', 'held', 'ended');
             INSERT INTO tag (id, name, created_at) VALUES (1, '내태그', '2026-09-30T00:00:00.000Z');
             INSERT INTO turn_tag (turn_id, tag_id, state, at, src) VALUES (1, 1, 'manual', '2026-09-30T00:00:00.000Z', NULL);
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('r-0001', 's-0001', 'text', '폰 답', '2026-09-30T00:00:00.000Z', 'handled', 'd-reply');",
        )
        .unwrap();
        let dev_before: Vec<(String, i64, i64, i64, Option<String>, Option<String>, Option<String>)> = c
            .prepare("SELECT pid, can_reply, can_manage, can_schedule, last_seen, ticket, acct FROM relay_device ORDER BY pid")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .flatten()
            .collect();
        super::migrate(&c).unwrap();
        assert_eq!(super::get_meta(&c, "schema_version").as_deref(), Some(&*super::SCHEMA_VERSION.to_string()), "v15 단계 뒤 최신까지");
        for col in V15_COLS {
            assert!(has_col(&c, "relay_device", col), "{col}");
        }
        assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'relay_access'", [], |r| r.get(0)).unwrap(), 1);
        // 기존 기기: 세 권한 열·접속·티켓·계정 표지 그대로, 새 열은 기본값(QR 기기 · 종류 미확정 · 기기 관리 권한 0 · 보류 아님)
        let dev_after: Vec<(String, i64, i64, i64, Option<String>, Option<String>, Option<String>)> = c
            .prepare("SELECT pid, can_reply, can_manage, can_schedule, last_seen, ticket, acct FROM relay_device ORDER BY pid")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(dev_after, dev_before);
        let defaults: Vec<(String, String, i64, i64, i64, Option<String>, Option<String>, Option<String>)> = c
            .prepare("SELECT origin, kind, kind_confirmed, can_approve, server_hold, cid, permit_acct, approved_by FROM relay_device")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(defaults.len(), 3);
        for d in &defaults {
            assert_eq!(d, &("qr".to_string(), "unknown".to_string(), 0, 0, 0, None, None, None));
        }
        // 실효 권한 = 지금 권한 그대로(옛 조합 답 0·관리 1 포함 — 업데이트만으로 권한이 바뀌지 않는다)
        let eff: Vec<(String, bool, bool, bool, bool)> =
            crate::relay::devices(&c).into_iter().map(|d| (d.pid, d.can_reply, d.can_manage, d.can_schedule, d.approve_active)).collect();
        assert!(eff.contains(&("d-combo".to_string(), false, true, false, false)));
        assert!(eff.contains(&("d-full".to_string(), true, true, true, false)), "관리 기기라도 기기 관리 권한은 없다");
        // 예약·회차·태그·읽음·별표·대기열 그대로
        let one = |sql: &str| c.query_row::<String, _, _>(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(one("SELECT created_by || '/' || state FROM schedule"), "d-full/active");
        assert_eq!(one("SELECT state || '/' || reason FROM schedule_run"), "held/ended");
        assert_eq!(one("SELECT t.name || '/' || x.state FROM turn_tag x JOIN tag t ON t.id = x.tag_id"), "내태그/manual");
        assert_eq!(one("SELECT read_at || '/' || starred FROM turn WHERE prompt_uuid = 'u1'"), "2026-09-30T01:00:00.000Z/1");
        assert_eq!(one("SELECT state || '/' || device FROM conoti_reply"), "handled/d-reply");
        assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
        for idx in ["relay_device_cid", "relay_device_approved_by", "relay_access_pid"] {
            assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1", [idx], |r| r.get(0)).unwrap(), 1, "{idx}");
        }
        // 계정 클라이언트 하나 = 기기 행 하나(부분 UNIQUE). 중복이 없었으니 합치기 사본도 없다
        assert_eq!(c.query_row::<i64, _, _>("SELECT \"unique\" FROM pragma_index_list('relay_device') WHERE name = 'relay_device_cid'", [], |r| r.get(0)).unwrap(), 1);
        assert!(!dir.join("inbox.db.bak-dupcid").exists());
        // 바꾸기 전 사본(v14 모양, 같은 기기)
        let bak = dir.join("inbox.db.bak-v14");
        assert!(bak.exists(), "inbox.db.bak-v14 사본이 있어야 한다");
        let b = rusqlite::Connection::open(&bak).unwrap();
        assert!(!has_col(&b, "relay_device", "origin"), "사본은 v14 모양");
        assert_eq!(b.query_row::<i64, _, _>("SELECT COUNT(*) FROM relay_device", [], |r| r.get(0)).unwrap(), 3);
        drop(b);
        // 두 번째는 아무것도 다시 하지 않는다(사본도 덮지 않는다)
        let bak_len = std::fs::metadata(&bak).unwrap().len();
        super::migrate(&c).unwrap();
        assert_eq!(std::fs::metadata(&bak).unwrap().len(), bak_len);
        // 새 DB 는 처음부터 v15(열·표·인덱스 모두)
        let fresh = rusqlite::Connection::open_in_memory().unwrap();
        super::migrate(&fresh).unwrap();
        assert_eq!(super::get_meta(&fresh, "schema_version").as_deref(), Some(&*super::SCHEMA_VERSION.to_string()));
        for col in V15_COLS {
            assert!(has_col(&fresh, "relay_device", col), "새 DB {col}");
        }
        fresh
            .execute("INSERT INTO relay_device (pid, name, phone_pub, created_at) VALUES ('n', 'n', 'ab', 'x')", params![])
            .unwrap();
        assert_eq!(
            fresh.query_row::<(String, String, i64), _, _>("SELECT origin, kind, kind_confirmed FROM relay_device", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap(),
            ("qr".to_string(), "unknown".to_string(), 0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod migrate_v16_tests {
    use rusqlite::params;

    fn objects(c: &rusqlite::Connection) -> Vec<(String, String, Option<String>)> {
        c.prepare("SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'prompt%' AND name NOT LIKE 'sqlite_%' ORDER BY type, name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect()
    }

    /// v15 → v16: 새 표 `prompt` 만 더한다 — 다른 표·인덱스·데이터는 글자 하나 안 바뀌고(옛 판이 열어도 모르는 표를 지나칠 뿐),
    /// 바꾸기 전 사본(`.bak-v15`)이 남고, 두 번 돌아도 같다
    #[test]
    fn migration_v15_to_v16_only_adds_the_prompt_table_and_backs_up() {
        let dir = std::env::temp_dir().join(format!("aiinbox-mig16-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let c = rusqlite::Connection::open(&path).unwrap();
        super::migrate(&c).unwrap();
        // v15 모양으로 되돌린다(이 판에서 더한 것은 표 하나뿐)
        c.execute_batch("DROP TABLE prompt;").unwrap();
        super::set_meta(&c, "schema_version", "15").unwrap();
        c.execute_batch(
            "INSERT INTO session (id, title, pinned) VALUES ('s-0001', '세션', 1);
             INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status, read_at, starred) VALUES ('s-0001', 'u1', 1, '2026-10-01T00:00:00.000Z', 'done', '2026-10-01T01:00:00.000Z', 1);
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('dk01', 's-0001', 'text', '보낸 말', '2026-10-01T00:00:00.000Z', 'handled', 'desktop');",
        )
        .unwrap();
        let before = objects(&c);
        let rows = |c: &rusqlite::Connection| -> (String, String) {
            (
                c.query_row("SELECT read_at || '/' || starred FROM turn", [], |r| r.get(0)).unwrap(),
                c.query_row("SELECT text || '/' || state FROM conoti_reply", [], |r| r.get(0)).unwrap(),
            )
        };
        let data = rows(&c);
        super::migrate(&c).unwrap();
        assert_eq!(super::get_meta(&c, "schema_version").as_deref(), Some(&*super::SCHEMA_VERSION.to_string()), "v16 단계 뒤 최신까지");
        assert_eq!(objects(&c), before, "prompt 표 말고 바뀐 것이 있다");
        assert_eq!(rows(&c), data);
        for idx in ["prompt_open", "prompt_session"] {
            assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1", [idx], |r| r.get(0)).unwrap(), 1, "{idx}");
        }
        // 상태는 정한 값만
        c.execute(
            "INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p1', 's-0001', 'allow', 'hook', 'waiting', 'x')",
            params![],
        )
        .unwrap();
        assert!(c.execute("INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p2', 's-0001', 'perm', 'hook', 'waiting', 'x')", params![]).is_err());
        assert!(c.execute("INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p3', 's-0001', 'allow', 'hook', 'allowed', 'x')", params![]).is_err());
        let bak = dir.join("inbox.db.bak-v15");
        assert!(bak.exists(), "바꾸기 전 사본");
        let b = rusqlite::Connection::open(&bak).unwrap();
        // 사본은 바꾸기 전 데이터 그대로(새 표는 SCHEMA 묶음이 먼저 만들어 빈 채로 들어 있을 수 있다 — v11→v12 와 같은 꼴)
        assert_eq!(b.query_row::<String, _, _>("SELECT text || '/' || state FROM conoti_reply", [], |r| r.get(0)).unwrap(), "보낸 말/handled");
        assert_eq!(b.query_row::<i64, _, _>("SELECT COUNT(*) FROM prompt", [], |r| r.get(0)).unwrap_or(0), 0, "사본에 대기 요청 없음");
        drop(b);
        let len = std::fs::metadata(&bak).unwrap().len();
        super::migrate(&c).unwrap();
        assert_eq!(std::fs::metadata(&bak).unwrap().len(), len, "두 번째는 사본을 덮지 않는다");
        assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM prompt", [], |r| r.get(0)).unwrap(), 1);
        assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 메아리 가림 규칙을 더하는 마이그레이션: 표 `echo_rule`(가림 규칙 — 질문 번호만)과 열 `prompt.delivered_at` 만 더한다 — 스키마 버전은 그대로, 다른 표·인덱스·행은 그대로,
    /// 그 전 모양에서 쓰던 질의(열 이름을 적은 INSERT · 보낸 답 조회)는 그대로 돈다(옛 판이 열어도 무해). 되돌리기는 DROP 두 번(가역)이고 두 번 돌아도 같다
    #[test]
    fn migration_only_adds_echo_rule_and_delivered_at() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        super::migrate(&c).unwrap();
        let back_to_old = |c: &rusqlite::Connection| c.execute_batch("DROP TABLE echo_rule; ALTER TABLE prompt DROP COLUMN delivered_at;").unwrap();
        back_to_old(&c);
        c.execute_batch(
            "INSERT INTO session (id) VALUES ('s-0001');
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('dk01', 's-0001', 'text', '답', 't', 'delivered', 'desktop');
             INSERT INTO prompt (id, session_id, kind, source, state, created_at, reply_id) VALUES ('p1', 's-0001', 'survey', 'text', 'answered', 't', 'dk01');",
        )
        .unwrap();
        let others = |c: &rusqlite::Connection| -> Vec<(String, Option<String>)> {
            c.prepare("SELECT name, sql FROM sqlite_master WHERE name NOT IN ('echo_rule', 'prompt') AND name NOT LIKE 'sqlite_%' ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .flatten()
                .collect()
        };
        let before = others(&c);
        let version = super::get_meta(&c, "schema_version");
        super::migrate(&c).unwrap();
        super::migrate(&c).unwrap();
        assert_eq!(super::get_meta(&c, "schema_version"), version, "스키마 버전은 그대로");
        assert_eq!(others(&c), before, "다른 표·인덱스가 바뀌었다");
        let has = |sql: &str| c.query_row::<i64, _, _>(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(has("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'echo_rule'"), 1);
        assert_eq!(has("SELECT COUNT(*) FROM pragma_table_info('prompt') WHERE name = 'delivered_at'"), 1);
        assert_eq!(has("SELECT COUNT(*) FROM prompt WHERE id = 'p1' AND delivered_at IS NULL AND reply_id = 'dk01'"), 1, "기존 행 그대로(새 열은 NULL)");
        // 그 전 모양의 질의가 그대로 돈다
        c.execute(
            "INSERT INTO prompt (id, session_id, turn_id, kind, source, n, secret_n, questions, state, decision, created_at, answered_at, answered_by, reply_id)
             VALUES ('p2', 's-0001', NULL, 'choice', 'text', 1, 0, '[]', 'answered', 'answer', 't', 't', 'desktop', 'dk02')",
            params![],
        )
        .unwrap();
        let old_rows: Vec<Option<String>> = c
            .prepare("SELECT r.state FROM prompt p LEFT JOIN conoti_reply r ON r.reply_id = p.reply_id WHERE p.session_id = 's-0001' AND p.source = 'text' ORDER BY p.id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(old_rows, vec![Some("delivered".to_string()), None]);
        // 되돌리기(가역) — DROP 만으로 그 전 모양, 데이터 무결
        back_to_old(&c);
        assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
        assert_eq!(others(&c), before);
        assert_eq!(has("SELECT COUNT(*) FROM prompt"), 2);
    }
}

#[cfg(test)]
mod migrate_v17_tests {
    use rusqlite::params;

    fn others(c: &rusqlite::Connection) -> Vec<(String, String, Option<String>)> {
        c.prepare("SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'voice%' AND name NOT LIKE 'sqlite_%' ORDER BY type, name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect()
    }

    fn count(c: &rusqlite::Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn add_note(c: &rusqlite::Connection, sid: &str, vid: &str) -> i64 {
        c.execute(
            "INSERT INTO voice_note (session_id, device, vid, started_at, last_at, received_at, updated_at, n_turns, n_chars)
             VALUES (?1, 'd-voice', ?2, 't', 't', 't', 't', 2, 4)",
            params![sid, vid],
        )
        .unwrap();
        let id = c.last_insert_rowid();
        c.execute("INSERT INTO voice_turn (note_id, i, role, text, ts) VALUES (?1, 0, 'user', '말 하나', 't'), (?1, 1, 'assistant', '답 하나', 't')", params![id])
            .unwrap();
        id
    }

    /// v16 → v17(0.13.0): 새 표 `voice_note`·`voice_turn` 만 더한다 — 다른 표·인덱스·데이터는 글자 하나 안 바뀌고, 바꾸기 전 사본(`.bak-v16`)이 남고,
    /// 두 번 돌아도 같다. 세션을 지우면(이 판·옛 판의 `DELETE FROM session`) 음성 행도 외래 키로 함께 지워진다
    #[test]
    fn migration_v16_to_v17_only_adds_voice_tables_and_backs_up() {
        let dir = std::env::temp_dir().join(format!("aiinbox-mig17-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let c = super::open(&path).unwrap();
        super::migrate(&c).unwrap();
        // v16 모양으로 되돌린다(이 판에서 더한 것은 표 둘뿐)
        c.execute_batch("DROP TABLE voice_turn; DROP TABLE voice_note;").unwrap();
        super::set_meta(&c, "schema_version", "16").unwrap();
        c.execute_batch(
            "INSERT INTO session (id, title, pinned) VALUES ('s-0001', '세션', 1), ('s-0002', '둘째', 0);
             INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status, read_at, starred) VALUES ('s-0001', 'u1', 1, '2026-10-01T00:00:00.000Z', 'done', '2026-10-01T01:00:00.000Z', 1);
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('dk01', 's-0001', 'text', '보낸 말', '2026-10-01T00:00:00.000Z', 'handled', 'desktop');
             INSERT INTO prompt (id, session_id, kind, source, state, created_at) VALUES ('p1', 's-0001', 'allow', 'hook', 'answered', 't');",
        )
        .unwrap();
        let before = others(&c);
        let data = |c: &rusqlite::Connection| -> (String, String, String) {
            (
                c.query_row("SELECT read_at || '/' || starred FROM turn", [], |r| r.get(0)).unwrap(),
                c.query_row("SELECT text || '/' || state FROM conoti_reply", [], |r| r.get(0)).unwrap(),
                c.query_row("SELECT state FROM prompt", [], |r| r.get(0)).unwrap(),
            )
        };
        let rows = data(&c);
        super::migrate(&c).unwrap();
        assert_eq!(super::get_meta(&c, "schema_version").as_deref(), Some("17"));
        assert_eq!(others(&c), before, "음성 표 말고 바뀐 것이 있다");
        assert_eq!(data(&c), rows);
        for (kind, name) in [("table", "voice_note"), ("table", "voice_turn"), ("index", "voice_note_session"), ("index", "voice_note_device")] {
            assert_eq!(
                c.query_row::<i64, _, _>("SELECT COUNT(*) FROM sqlite_master WHERE type = ?1 AND name = ?2", [kind, name], |r| r.get(0)).unwrap(),
                1,
                "{name}"
            );
        }
        let bak = dir.join("inbox.db.bak-v16");
        assert!(bak.exists(), "바꾸기 전 사본");
        let len = std::fs::metadata(&bak).unwrap().len();
        let b = rusqlite::Connection::open(&bak).unwrap();
        assert_eq!(b.query_row::<String, _, _>("SELECT text || '/' || state FROM conoti_reply", [], |r| r.get(0)).unwrap(), "보낸 말/handled");
        drop(b);
        // 두 번째는 아무것도 다시 하지 않는다(사본도 덮지 않는다)
        super::migrate(&c).unwrap();
        assert_eq!(std::fs::metadata(&bak).unwrap().len(), len);
        assert_eq!(others(&c), before);
        // 정한 값만(역할 · 붙이기 상태) · (기기, vid) 는 하나
        let id = add_note(&c, "s-0001", "vid-0001");
        assert!(c.execute("INSERT INTO voice_turn (note_id, i, role, text) VALUES (?1, 5, 'system', 'x')", params![id]).is_err());
        assert!(c.execute("UPDATE voice_note SET ref_state = 'sent' WHERE id = ?1", params![id]).is_err());
        assert!(c
            .execute("INSERT INTO voice_note (session_id, device, vid, started_at, last_at, received_at, updated_at) VALUES ('s-0002', 'd-voice', 'vid-0001', 't', 't', 't', 't')", [])
            .is_err());
        // 없는 세션에는 붙지 않는다(외래 키)
        assert!(c
            .execute("INSERT INTO voice_note (session_id, device, vid, started_at, last_at, received_at, updated_at) VALUES ('nope', 'd-voice', 'vid-0009', 't', 't', 't', 't')", [])
            .is_err());
        // 옛 판의 세션 지우기(`DELETE FROM session` 만) — 음성 행도 함께
        add_note(&c, "s-0002", "vid-0002");
        c.execute("DELETE FROM session WHERE id = 's-0001'", []).unwrap();
        assert_eq!(count(&c, "SELECT COUNT(*) FROM voice_note WHERE session_id = 's-0001'"), 0);
        assert_eq!(count(&c, &format!("SELECT COUNT(*) FROM voice_turn WHERE note_id = {id}")), 0);
        assert_eq!(count(&c, "SELECT COUNT(*) FROM voice_note WHERE session_id = 's-0002'"), 1, "다른 세션의 노트는 그대로");
        // 되돌리기(가역) — DROP 둘로 v16 모양, 데이터 무결
        c.execute_batch("DROP TABLE voice_turn; DROP TABLE voice_note;").unwrap();
        assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
        assert_eq!(c.query_row::<String, _, _>("PRAGMA foreign_key_check", [], |r| r.get(0)).ok(), None, "외래 키 어긋남 없음");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.10.x(v14) DB 에서 이 판(v17)까지 한 번에 — 기존 세션·요청(읽음·별표)·기기·예약·태그·대기열은 그대로, 사본은 v14 한 벌(그 뒤 단계는
    /// 같은 실행에서 다시 사본을 만들지 않는다), 음성 표는 비어서 생기고 바로 쓸 수 있다
    #[test]
    fn migration_v14_through_v17_keeps_data_and_voice_tables_work() {
        let dir = std::env::temp_dir().join(format!("aiinbox-mig14-17-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let c = super::open(&path).unwrap();
        c.execute_batch(include_str!("../tests/fixtures/v14_schema.sql")).unwrap();
        super::set_meta(&c, "schema_version", "14").unwrap();
        c.execute_batch(
            "INSERT INTO session (id, title, pinned) VALUES ('s-0001', '세션', 1);
             INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, status, read_at, starred) VALUES ('s-0001', 'u1', 1, '2026-09-30T00:00:00.000Z', 'done', '2026-09-30T01:00:00.000Z', 1);
             INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_manage, can_schedule, created_at) VALUES ('d-reply', '답 폰', 'aa', 1, 0, 0, '2026-08-01T00:00:00.000Z');
             INSERT INTO schedule (id, rid, session_id, text, created_by, created_at, updated_at, kind, tz, next_due_at, on_missed, state)
               VALUES ('sc0000000000000001', 'rid-0001', 's-0001', '예약 글', 'd-reply', 't', 't', 'once', 'Asia/Seoul', NULL, 'within', 'active');
             INSERT INTO tag (id, name, created_at) VALUES (1, '내태그', 't');
             INSERT INTO turn_tag (turn_id, tag_id, state, at, src) VALUES (1, 1, 'manual', 't', NULL);
             INSERT INTO conoti_reply (reply_id, session_id, kind, text, received_at, state, device) VALUES ('r-0001', 's-0001', 'text', '폰 답', 't', 'handled', 'd-reply');",
        )
        .unwrap();
        assert_eq!(count(&c, "SELECT COUNT(*) FROM sqlite_master WHERE name = 'voice_note'"), 0, "픽스처는 v14 모양");
        super::migrate(&c).unwrap();
        assert_eq!(super::get_meta(&c, "schema_version").as_deref(), Some("17"));
        let one = |sql: &str| c.query_row::<String, _, _>(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(one("SELECT read_at || '/' || starred FROM turn WHERE prompt_uuid = 'u1'"), "2026-09-30T01:00:00.000Z/1");
        assert_eq!(one("SELECT created_by || '/' || state FROM schedule"), "d-reply/active");
        assert_eq!(one("SELECT t.name || '/' || x.state FROM turn_tag x JOIN tag t ON t.id = x.tag_id"), "내태그/manual");
        assert_eq!(one("SELECT state || '/' || device FROM conoti_reply"), "handled/d-reply");
        assert_eq!(one("SELECT name || '/' || can_reply FROM relay_device"), "답 폰/1");
        assert_eq!(count(&c, "SELECT COUNT(*) FROM voice_note"), 0);
        assert!(dir.join("inbox.db.bak-v14").exists());
        assert!(!dir.join("inbox.db.bak-v16").exists(), "v14 에서 온 실행은 v14 사본 한 벌");
        let id = add_note(&c, "s-0001", "vid-0001");
        assert_eq!(count(&c, &format!("SELECT COUNT(*) FROM voice_turn WHERE note_id = {id}")), 2);
        assert_eq!(c.query_row::<String, _, _>("PRAGMA integrity_check", [], |r| r.get(0)).unwrap(), "ok");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let had_turn: bool = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'turn'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    conn.execute_batch(&format!("CREATE TABLE IF NOT EXISTS turn ({TURN_COLUMNS});"))?;
    conn.execute_batch(SCHEMA)?;
    let current: i64 = get_meta(conn, "schema_version")
        .and_then(|v| v.parse().ok())
        .unwrap_or(if had_turn { 1 } else { SCHEMA_VERSION });
    if current < 2 {
        // v1 → v2: prompt_uuid 단독 UNIQUE → (session_id, prompt_uuid). 읽음·별표 등 사용자 상태는 그대로 옮긴다.
        conn.execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             BEGIN;
             CREATE TABLE turn_v2 ({TURN_COLUMNS});
             INSERT INTO turn_v2 SELECT * FROM turn;
             DROP TABLE turn;
             ALTER TABLE turn_v2 RENAME TO turn;
             COMMIT;
             PRAGMA foreign_keys = ON;"
        ))?;
        conn.execute_batch(SCHEMA)?; // 표와 함께 사라진 인덱스를 다시 만든다
    }
    if current < 4 && had_turn {
        // v3 → v4: 평문 카드(서버에 요약을 올리던 방식)를 걷어내고 종단간 중계로 바꿨다
        let has_device: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('conoti_reply') WHERE name = 'device'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_device {
            conn.execute_batch("ALTER TABLE conoti_reply ADD COLUMN device TEXT;")?;
        }
        conn.execute_batch("DROP TABLE IF EXISTS conoti_card;")?;
    }
    if current < 6 && had_turn {
        // v5 → v6: 보관 시각
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('session') WHERE name = 'archived_at'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            conn.execute_batch("ALTER TABLE session ADD COLUMN archived_at TEXT;")?;
        }
    }
    if current < 7 && had_turn {
        // v6 → v7: 기기별 기록 관리 허용
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('relay_device') WHERE name = 'can_manage'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            // 이미 연결된 기기는 "답 보내기 허용"을 그대로 따른다 — 답을 막아 둔 기기에 지우기 권한이 생기지 않게
            conn.execute_batch(
                "ALTER TABLE relay_device ADD COLUMN can_manage INTEGER NOT NULL DEFAULT 0;
                 UPDATE relay_device SET can_manage = can_reply;",
            )?;
        }
    }
    if current < 8 && had_turn {
        // v7 → v8: 폰 말의 대기 시계 — 세션이 일하는 동안 기다린 시간은 10분에 넣지 않는다
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('conoti_reply') WHERE name = 'wait_from'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            conn.execute_batch("ALTER TABLE conoti_reply ADD COLUMN wait_from TEXT;")?;
        }
    }
    if current < 9 && had_turn {
        // v8 → v9: Codex 세션도 모은다 — 세션마다 어느 도구의 것인지
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('session') WHERE name = 'agent'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            conn.execute_batch("ALTER TABLE session ADD COLUMN agent TEXT;")?;
        }
    }
    if current < 10 && had_turn {
        // v9 → v10: 메신저식 답장 — 어느 요청·결과에 단 말인가
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('conoti_reply') WHERE name = 'quote'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            conn.execute_batch("ALTER TABLE conoti_reply ADD COLUMN quote TEXT;")?;
        }
    }
    if current < 11 && had_turn {
        // v10 → v11: /clear 로 끝난 대화의 처리(삭제 예약·보관). 기존 데이터는 바꾸지 않고 열 추가만 한다 —
        // 그 전에 /clear 된 세션은 '아직 안 정함'(자동 삭제 없음)으로 표시만 한다(되돌릴 수 없는 삭제를 소급하지 않는다).
        // 바꾸기 전에 DB 사본을 한 벌 남긴다(이미 있으면 그대로).
        backup_before(conn, "v10");
        for (col, ddl) in [
            ("cleared_at", "ALTER TABLE session ADD COLUMN cleared_at TEXT;"),
            ("cleared_to", "ALTER TABLE session ADD COLUMN cleared_to TEXT;"),
            ("clear_state", "ALTER TABLE session ADD COLUMN clear_state TEXT;"),
            ("purge_at", "ALTER TABLE session ADD COLUMN purge_at TEXT;"),
            ("clear_asked", "ALTER TABLE session ADD COLUMN clear_asked INTEGER NOT NULL DEFAULT 0;"),
            ("kept_at", "ALTER TABLE session ADD COLUMN kept_at TEXT;"),
        ] {
            let has: bool = conn
                .query_row("SELECT COUNT(*) FROM pragma_table_info('session') WHERE name = ?1", [col], |r| r.get::<_, i64>(0))
                .map(|n| n > 0)?;
            if !has {
                conn.execute_batch(ddl)?;
            }
        }
        conn.execute_batch(
            "UPDATE session SET cleared_at = ended_at, clear_state = 'ask', clear_asked = 1
              WHERE end_reason = 'clear' AND cleared_at IS NULL AND ended_at IS NOT NULL;",
        )?;
    }
    if current < 12 && had_turn {
        // v11 → v12: 요청 태그 — 새 표만 추가한다(위 SCHEMA 가 이미 만들었다). 기존 데이터는 바꾸지 않으니 사본만 남긴다.
        backup_before(conn, "v11");
    }
    if current < 13 && had_turn {
        // v12 → v13: 태그를 요청 시점 훅이 정한다 — 0.9.0 이 뒤늦게 낱말·경로로 붙인 자동 표식(src 없는 auto)만 지운다.
        // 사용자가 붙이고 뗀 것(manual · off)과 모델 제안(ai)은 손대지 않는다. 열이 없을 때(= 처음 이 단계를 밟을 때)만 지워 두 번 돌아도 안전하다.
        // 지우기 전에 사본을 한 벌 남긴다(이미 있으면 그대로).
        let has_src: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('turn_tag') WHERE name = 'src'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_src {
            backup_before(conn, "v12");
            conn.execute_batch(
                "ALTER TABLE turn_tag ADD COLUMN src TEXT;
                 DELETE FROM turn_tag WHERE state = 'auto' AND src IS NULL;
                 DELETE FROM turn_tagged WHERE ai_at IS NULL;",
            )?;
            let _ = conn.execute("DELETE FROM meta WHERE key = 'tags.rev'", []);
        }
    }
    if current < 14 && had_turn {
        // 폰 예약 허용(기기별, 기본 끔)
        let has_dev: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('relay_device') WHERE name = 'can_schedule'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_dev {
            backup_before(conn, "v13");
            conn.execute_batch("ALTER TABLE relay_device ADD COLUMN can_schedule INTEGER NOT NULL DEFAULT 0;")?;
        }
        // v13 → v14: 예약 전송 — 새 표는 위 SCHEMA 가 만들었고, 대기열(conoti_reply)에 예약 표식 열 하나만 더한다. 기존 데이터는 바꾸지 않는다.
        // (새 열의 인덱스는 SCHEMA 묶음에 넣지 않았다 — 옛 DB 에서 묶음이 먼저 돈다.) 바꾸기 전에 사본을 한 벌 남긴다(이미 있으면 그대로).
        let has_col: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info('conoti_reply') WHERE name = 'sched'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has_col {
            backup_before(conn, "v13");
            conn.execute_batch("ALTER TABLE conoti_reply ADD COLUMN sched TEXT;")?;
        }
    }
    if current < 15 && had_turn {
        // v14 → v15: 기기 승인·권한(0.12.0) — relay_device 에 열만 더한다. 기존 값(세 권한 열·이름·키·계정 표지)은 바꾸지 않는다:
        // 기존 기기 = QR 기기(origin 'qr') · 종류 미확정 · 기기 관리 권한 0 — 지금 권한 그대로 유지된다. 새 표 relay_access 는 위 SCHEMA 가 만들었다.
        // 새 열의 인덱스는 SCHEMA 묶음에 넣지 않는다(옛 DB 에서 묶음이 먼저 돈다) — 아래에서 만든다. 바꾸기 전에 사본을 한 벌 남긴다.
        const V15: &[(&str, &str)] = &[
            ("origin", "TEXT NOT NULL DEFAULT 'qr'"),
            ("kind", "TEXT NOT NULL DEFAULT 'unknown'"),
            ("kind_confirmed", "INTEGER NOT NULL DEFAULT 0"),
            ("can_approve", "INTEGER NOT NULL DEFAULT 0"),
            ("approved_by", "TEXT"),
            ("server_hold", "INTEGER NOT NULL DEFAULT 0"),
            ("hold_reason", "TEXT"),
            ("hold_at", "TEXT"),
            ("cid", "TEXT"),
            ("permit_acct", "TEXT"),
            ("last_permit_ok_at", "TEXT"),
            ("last_permit_cap", "TEXT"),
            ("last_permit_p2p", "INTEGER"),
            ("reply_requested_at", "TEXT"),
            ("app", "TEXT"),
            ("path", "TEXT"),
        ];
        let mut backed_up = false;
        for (col, ty) in V15 {
            let has: bool = conn
                .query_row("SELECT COUNT(*) FROM pragma_table_info('relay_device') WHERE name = ?1", [col], |r| r.get::<_, i64>(0))
                .map(|n| n > 0)?;
            if !has {
                if !backed_up {
                    backup_before(conn, "v14");
                    backed_up = true;
                }
                conn.execute_batch(&format!("ALTER TABLE relay_device ADD COLUMN {col} {ty};"))?;
            }
        }
    }
    if current == 15 && had_turn {
        // v15 → v16: 응답 대기 요청(`prompt` 표, 0.12.0) — 새 표만 위 SCHEMA 가 만들었다. 기존 표·데이터는 바꾸지 않는다
        // (옛 판이 이 DB 를 열어도 모르는 표를 지나칠 뿐이다). 사본만 한 벌 남긴다(이미 있으면 그대로) — v14 이하에서 오면 위의 `.bak-v14` 가 그 사본이다
        backup_before(conn, "v15");
    }
    if current == 16 && had_turn {
        // v16 → v17: 음성 대화 받아쓰기(`voice_note`·`voice_turn` 표, 0.13.0) — 새 표만 위 SCHEMA 가 만들었다. 기존 표·데이터는 바꾸지 않는다
        // (옛 판이 이 DB 를 열어도 모르는 표를 지나치고, 옛 판의 세션 지우기도 외래 키로 음성 행을 함께 지운다). 사본만 한 벌(이미 있으면 그대로) —
        // v15 이하에서 오면 위의 사본이 그 사본이다
        backup_before(conn, "v16");
    }
    unique_relay_cid(conn)?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS relay_device_approved_by ON relay_device (approved_by) WHERE approved_by IS NOT NULL;")?;
    // 0.10.1: 훅 기록에 폴더 규칙 표식 열(turn_hint.folder) — 열 하나 추가뿐, 기존 행은 NULL 이라 지난 요청은 다시 계산하지 않는다.
    // 스키마 버전은 그대로(옛 버전이 열어도 이 열을 모르고 지나간다). 새 DB 는 위 SCHEMA 가 열째 만든다.
    let has_folder: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('turn_hint') WHERE name = 'folder'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_folder {
        conn.execute_batch("ALTER TABLE turn_hint ADD COLUMN folder TEXT;")?;
    }
    // 0.12.0: 모델 요약(digest.rs, 선택 기능) 저장 칸 — 열 하나 추가뿐, 기존 행은 NULL(규칙 요약만). 스키마 버전은 그대로
    // (옛 버전이 열어도 이 열을 모르고 지나간다 · 지우려면 DROP COLUMN). TURN_COLUMNS 에는 넣지 않는다 — v1→v2 복사가 `SELECT *` 다.
    let has_digest: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('turn') WHERE name = 'digest'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_digest {
        conn.execute_batch("ALTER TABLE turn ADD COLUMN digest TEXT;")?;
    }
    // 0.12.0: 세션이 실제로 돈 공급자(응답 요약이 "그 세션을 만든 회사의 기본 API" 인지 가린다 — digest::candidates).
    // Codex = 기록의 session_meta.model_provider(openai·ollama·azure …) · Claude = 기록의 API 표시(anthropic·bedrock·vertex·other — ingest::claude_api_of).
    // 열 하나 추가뿐, 기존 행은 NULL(= 모름 → 요약하지 않음 · PARSER_VERSION 20 이 최근 기록을 다시 읽어 채운다). 스키마 버전은 그대로 · 지우려면 DROP COLUMN
    let has_provider: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('session') WHERE name = 'provider'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_provider {
        conn.execute_batch("ALTER TABLE session ADD COLUMN provider TEXT;")?;
    }
    // 0.12.0: 보낸 설문 답이 전달됐음을 본 때 — 보낸 말 줄(conoti_reply)을 지워도 답 카드가 "전달됨"으로 남게(prompt::sent_for).
    // 열 하나 추가뿐, 기존 행은 NULL(= 전달 기록을 본 적 없음). 스키마 버전은 그대로(옛 판은 이 열을 모르고 지나간다 · 지우려면 DROP COLUMN)
    let has_delivered: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('prompt') WHERE name = 'delivered_at'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_delivered {
        conn.execute_batch("ALTER TABLE prompt ADD COLUMN delivered_at TEXT;")?;
    }
    // 0.14.0: 허용 확인을 "항상 허용"(Claude Code 의 제안 목록을 그대로 적용)으로 답한 감사 기록(prompt_always::audit — 규칙 글·경로 없음).
    // 열 하나 추가뿐, 기존 행은 NULL(= 한 번 허용·거부 등). 스키마 버전은 그대로(옛 판은 이 열을 모르고 지나간다 · 지우려면 DROP COLUMN)
    let has_always: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('prompt') WHERE name = 'always'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_always {
        conn.execute_batch("ALTER TABLE prompt ADD COLUMN always TEXT;")?;
    }
    // 0.14.0: 허용 확인을 [허용하고 모드 바꾸기](세션 제어 — session_ctl.rs)로 답한 감사 기록(모드 이름뿐). 열 하나 추가뿐, 기존 행은 NULL.
    // 스키마 버전은 그대로(옛 판은 이 열을 모르고 지나간다 · 지우려면 DROP COLUMN)
    let has_ctl_mode: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('prompt') WHERE name = 'ctl_mode'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_ctl_mode {
        conn.execute_batch("ALTER TABLE prompt ADD COLUMN ctl_mode TEXT;")?;
    }
    // 0.14.x: 하위 에이전트 묶음 v0(subagent.rs — 완료 알림 잇기·끝남 알림 한 번) — 하위 줄의 열쇠(agentId)·띄운 호출 ID·상태·토큰·결과 한 줄, 요청의 후속 정리 횟수.
    // 열 추가뿐(기존 행은 NULL·0 — PARSER_VERSION 24 가 백필 기간을 다시 읽어 채운다). 스키마 버전은 그대로(옛 판은 모르고 지나간다).
    // 지우려면 인덱스를 먼저 지운 뒤 DROP COLUMN. TURN_COLUMNS 에는 넣지 않는다 — v1→v2 복사가 `SELECT *` 다
    for (table, col, ddl) in [
        ("turn_subagent", "agent_key", "ALTER TABLE turn_subagent ADD COLUMN agent_key TEXT;"),
        ("turn_subagent", "tool_use_id", "ALTER TABLE turn_subagent ADD COLUMN tool_use_id TEXT;"),
        ("turn_subagent", "status", "ALTER TABLE turn_subagent ADD COLUMN status TEXT;"),
        ("turn_subagent", "tokens", "ALTER TABLE turn_subagent ADD COLUMN tokens INTEGER;"),
        ("turn_subagent", "result", "ALTER TABLE turn_subagent ADD COLUMN result TEXT;"),
        ("turn", "followups", "ALTER TABLE turn ADD COLUMN followups INTEGER NOT NULL DEFAULT 0;"),
    ] {
        let has: bool = conn
            .query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, col], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)?;
        if !has {
            conn.execute_batch(ddl)?;
        }
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS turn_subagent_key ON turn_subagent (agent_key) WHERE agent_key IS NOT NULL;")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS turn_subagent_tool ON turn_subagent (tool_use_id) WHERE tool_use_id IS NOT NULL;")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS conoti_reply_sched ON conoti_reply (sched) WHERE sched IS NOT NULL;")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS schedule_due ON schedule (state, next_due_at);")?;
    conn.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS schedule_rid ON schedule (created_by, rid) WHERE rid IS NOT NULL;")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS schedule_session ON schedule (session_id, state);")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS schedule_run_open ON schedule_run (state);")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS session_clear_state ON session (clear_state) WHERE clear_state IS NOT NULL;")?;
    // 0.12.0: 반드시 답해야 할 물음이 세션에 전달된 답으로 닫혔나(must::closure_of) — 결과에 단 답 줄을 요청 번호로 찾는다(기존 열의 인덱스만)
    conn.execute_batch("CREATE INDEX IF NOT EXISTS conoti_reply_turn ON conoti_reply (turn_id) WHERE turn_id IS NOT NULL;")?;
    must_close_keys(conn)?;
    // 0.12.0: 판이 바뀐 '!' 판정의 저장한 목록 줄을 지운다(판정 대상에서 빠진 옛 행까지 — 닫힘은 그대로 · 열만 쓰고 스키마 그대로)
    crate::must::forget_old_lines(conn)?;
    // 0.12.0: 판정할 본문 물음(끝난 · 묻는 · 보이는 요청)만 훑는다 — 기존 열의 부분 인덱스. 판정에 쓰는 열을 모두 담아(덮는 인덱스)
    // 요청 행(긴 응답 본문)을 읽지 않는다(세션 3,000 · 요청 9만 측정에서 42ms → 18ms)
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS turn_must_ask ON turn (prompt_at, session_id, seq, prompt_uuid, ended_at, last_activity_at)
           WHERE needs_input = 1 AND status = 'done' AND hidden = 0;",
    )?;
    if current < SCHEMA_VERSION || get_meta(conn, "schema_version").is_none() {
        set_meta(conn, "schema_version", &SCHEMA_VERSION.to_string())?;
    }
    // 오래된 훅 이벤트는 90일까지만
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(90)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    conn.execute("DELETE FROM hook_event WHERE at < ?1", params![cutoff])?;
    // 기기 접속 기록도 90일까지만(경로만 — IP 없음)
    conn.execute("DELETE FROM relay_access WHERE at < ?1", params![cutoff])?;
    crate::tags::seed_defaults(conn);
    if get_meta(conn, "installed_at").is_none() {
        set_meta(conn, "installed_at", &crate::time::now_iso())?;
    }
    // 0.12.0: 반드시 답해야 할 사항을 처음 센 때 — 이보다 먼저 시작한 요청의 물음은 '!' 로 세지 않는다(옛 기록이 한꺼번에 뜨지 않게)
    if get_meta(conn, crate::must::SINCE_KEY).is_none() {
        set_meta(conn, crate::must::SINCE_KEY, &crate::time::now_iso())?;
    }
    Ok(())
}

/// 0.12.0: 반드시 답해야 할 사항의 닫힘 기록 열쇠를 요청 ID 로(`must_close.turn_uuid`). 처음 판은 요청 번호(rowid)만 남겨, 세션을 지운 뒤
/// 다른 세션의 새 요청이 같은 번호를 받으면 그 물음이 저절로 닫혔고 지운 세션의 사유도 남았다.
/// - 열이 없으면 더한다(열 하나 · 스키마 버전 그대로 · 옛 판은 이 열을 모르고 지나간다). 기록이 있으면 먼저 사본(`.bak-must27`)
/// - 요청 ID 가 빈 줄(처음 판이 썼거나, 옛 판으로 돌아갔다 다시 온 경우)은 **같은 세션**의 그 번호 요청이 있으면 채우고, 없으면(지운 세션 · 다른 세션이
///   다시 받은 번호) 지운다 — 매번 돌아도 같다
/// - 세션이 없는 줄(지운 세션의 훅 요청 거절 기록)도 지운다
/// - 터미널 확인 창의 도구 단계 열(`must_close.step`)도 없으면 더한다(열 하나 · 기존 줄은 NULL = 그 요청 전체를 닫은 것)
///
/// 되돌리기(이 열들을 모르는 판의 모양으로): **인덱스를 먼저 지운다** — 인덱스가 걸린 열은 `DROP COLUMN` 이 거절된다(시험 `must_close_rollback_order`).
/// `DROP INDEX IF EXISTS must_close_uuid; ALTER TABLE must_close DROP COLUMN turn_uuid; ALTER TABLE must_close DROP COLUMN step;`
/// (표째 지우려면 `DROP TABLE must_close` — 인덱스도 함께 지워진다)
fn must_close_keys(conn: &Connection) -> rusqlite::Result<()> {
    let has: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('must_close') WHERE name = 'turn_uuid'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has {
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM must_close", [], |r| r.get(0))?;
        if rows > 0 {
            backup_before(conn, "must27");
        }
        conn.execute_batch("ALTER TABLE must_close ADD COLUMN turn_uuid TEXT;")?;
    }
    let has_step: bool = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('must_close') WHERE name = 'step'", [], |r| r.get::<_, i64>(0))
        .map(|n| n > 0)?;
    if !has_step {
        conn.execute_batch("ALTER TABLE must_close ADD COLUMN step INTEGER;")?;
    }
    conn.execute_batch(
        "UPDATE must_close SET turn_uuid = (SELECT t.prompt_uuid FROM turn t WHERE t.id = must_close.turn_id AND t.session_id = must_close.session_id)
          WHERE turn_uuid IS NULL AND turn_id IS NOT NULL;
         DELETE FROM must_close WHERE turn_uuid IS NULL AND turn_id IS NOT NULL;
         DELETE FROM must_close WHERE NOT EXISTS (SELECT 1 FROM session s WHERE s.id = must_close.session_id);
         DELETE FROM must_turn WHERE NOT EXISTS (SELECT 1 FROM turn t WHERE t.id = must_turn.turn_id AND t.prompt_uuid = must_turn.turn_uuid);
         CREATE INDEX IF NOT EXISTS must_close_uuid ON must_close (session_id, turn_uuid) WHERE turn_uuid IS NOT NULL;",
    )
}

/// 지운 값이 WAL 파일에 남지 않게 — 민감 값을 가리거나 기록을 지운 직후 WAL 을 DB 에 옮기고 비운다(`wal_checkpoint(TRUNCATE)`).
/// **잠금을 기다리지 않는다**: 이 연결의 잠금 대기(`busy_timeout`, 평소 8초)를 그동안만 0 으로 — TRUNCATE 는 다른 연결이 쓰거나 옛 판을 읽는 동안
/// 대기 처리기를 부르므로, 화면 명령이 쥔 공용 연결 잠금 안에서 최대 8초 멈췄다.
/// **다른 연결이 쓰거나 옛 판을 읽는 중이면 체크포인트가 끝까지 가지 못한다** — 그 연결이 아직 볼 수 있는 판 뒤의 프레임은 옮기지 못하고 WAL 도
/// 자르지 못하므로, 가리기 전 값이 담긴 프레임이 WAL 파일에 남는다(뒤의 평범한 쓰기는 자동 체크포인트 범위 안에서는 그 프레임을 덮지 않는다).
/// 그때는 이 DB 를 "다시 비울 것"으로 표시해 두고 [`retry_forget_wal`] 이 수집기의 다음 주기·앱 종료 때 다시 한다(역시 기다리지 않는다).
/// 끝까지 비웠으면 true. 메모리 DB 는 아무것도 하지 않는다(true)
pub fn forget_wal(conn: &Connection) -> bool {
    let Some(path) = conn.path().filter(|p| !p.is_empty()).map(std::path::PathBuf::from) else { return true };
    let prev: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap_or(0);
    let _ = conn.execute_batch("PRAGMA busy_timeout = 0");
    // 돌려주는 값 = (busy, WAL 프레임 수, 옮긴 프레임 수) — busy 가 0 이어야 끝까지 옮기고 잘랐다
    let done = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0)).map(|busy| busy == 0).unwrap_or(false);
    let _ = conn.execute_batch(&format!("PRAGMA busy_timeout = {prev}"));
    if let Ok(mut pending) = WAL_PENDING.lock() {
        if done {
            pending.remove(&path);
        } else {
            pending.insert(path);
        }
    }
    done
}

/// 끝까지 비우지 못한 DB(파일 경로) — [`retry_forget_wal`] 이 다시 비운다
static WAL_PENDING: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// 앞서 [`forget_wal`] 이 끝까지 비우지 못한 DB 면 다시 비운다(잠금을 기다리지 않는다 — 이번에도 다른 연결이 읽는 중이면 표시를 남겨 두고 다음에).
/// 공용 연결 잠금 밖의 연결로 부른다 — 수집 스레드의 매 주기 끝 · 앱 종료. 할 일이 없으면 경로 비교만 한다. 다시 했으면 Some(끝까지 비웠나)
pub fn retry_forget_wal(conn: &Connection) -> Option<bool> {
    let path = std::path::PathBuf::from(conn.path().filter(|p| !p.is_empty())?);
    if !WAL_PENDING.lock().is_ok_and(|p| p.contains(&path)) {
        return None;
    }
    Some(forget_wal(conn))
}

/// 마이그레이션 전 DB 사본(`inbox.db.bak-<이름>`, 본인만 읽기). 파일 DB 일 때만, 이미 있으면 건드리지 않는다. 실패해도 마이그레이션은 계속한다.
/// 계정 클라이언트 하나 = 기기 행 하나: `relay_device_cid` 를 **부분 UNIQUE** 인덱스(cid 가 비어 있지 않은 행)로 둔다.
/// 0.12.0 개발 판이 만든 DB 에 같은 cid 의 행이 여럿이면 먼저 **지우지 않고** 합친다(권한은 낮은 쪽 · 보류는 유지):
/// - 남길 행 = 가장 최근에 만든 행(클라이언트가 지금 쓰는 짝). 세 권한 열·기기 관리 권한·종류 확정·허가증 상한·p2p 는 무리 중 **최소**,
///   하나라도 보류면 보류(남길 행이 보류가 아니었으면 가장 이른 보류의 사유·시각), 허가증 시각은 가장 오래된 것(하나라도 없으면 없음 — 7일 판정이 먼저 걸리게),
///   출처는 하나라도 계정 기기면 계정 기기, 검증된 계정이 서로 다르면 비운다(계정 기기는 아무것도 못 한다).
/// - 나머지 행 = cid 를 비우고 보기만·기기 관리 권한 0(connect 허가증이 cid 대조로 실패해 접속할 수 없다 — 사람이 PC 에서 지운다).
///   그 행이 들인 기기(방법 C)도 보기만으로(연쇄 규칙과 같은 쪽).
/// 합치기 전에 사본을 남긴다(`.bak-dupcid`, 이미 있으면 그대로). 이미 UNIQUE 면 아무것도 하지 않는다(두 번 돌아도 같다).
fn unique_relay_cid(conn: &Connection) -> rusqlite::Result<()> {
    let unique: Option<i64> = conn
        .query_row("SELECT \"unique\" FROM pragma_index_list('relay_device') WHERE name = 'relay_device_cid'", [], |r| r.get(0))
        .optional()?;
    if unique == Some(1) {
        return Ok(());
    }
    let dups: Vec<String> = conn
        .prepare("SELECT cid FROM relay_device WHERE cid IS NOT NULL AND cid <> '' GROUP BY cid HAVING COUNT(*) > 1")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if !dups.is_empty() {
        backup_before(conn, "dupcid"); // VACUUM INTO 는 트랜잭션 밖에서
    }
    conn.execute_batch("SAVEPOINT relay_cid_unique;")?;
    let done = (|| -> rusqlite::Result<()> {
        for cid in &dups {
            merge_cid_rows(conn, cid)?;
        }
        conn.execute_batch(
            "DROP INDEX IF EXISTS relay_device_cid;
             CREATE UNIQUE INDEX relay_device_cid ON relay_device (cid) WHERE cid IS NOT NULL AND cid <> '';",
        )
    })();
    match done {
        Ok(()) => conn.execute_batch("RELEASE relay_cid_unique;"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO relay_cid_unique; RELEASE relay_cid_unique;");
            Err(e)
        }
    }
}

/// 같은 cid 의 행들을 하나로(규칙은 [`unique_relay_cid`])
fn merge_cid_rows(conn: &Connection, cid: &str) -> rusqlite::Result<()> {
    let keep: String = conn.query_row("SELECT pid FROM relay_device WHERE cid = ?1 ORDER BY created_at DESC, pid DESC LIMIT 1", params![cid], |r| r.get(0))?;
    // 단계 이름 → 순위(없음·모름 = 보기만)
    const CAP_RANK: &str = "CASE last_permit_cap WHEN 'manage' THEN 3 WHEN 'schedule' THEN 2 WHEN 'reply' THEN 1 ELSE 0 END";
    let sql = format!(
        "SELECT MIN(can_reply), MIN(can_schedule), MIN(can_manage), MIN(can_approve),
                CASE WHEN COUNT(DISTINCT kind) > 1 THEN 0 ELSE MIN(kind_confirmed) END,
                MAX(server_hold),
                CASE WHEN COUNT(last_permit_ok_at) < COUNT(*) THEN NULL ELSE MIN(last_permit_ok_at) END,
                MIN({CAP_RANK}), MIN(COALESCE(last_permit_p2p, 0)),
                CASE WHEN SUM(origin <> 'qr') > 0 THEN 'account' ELSE 'qr' END,
                COUNT(DISTINCT COALESCE(permit_acct, ''))
           FROM relay_device WHERE cid = ?1"
    );
    type Agg = (i64, i64, i64, i64, i64, i64, Option<String>, i64, i64, String, i64);
    let a: Agg = conn.query_row(&sql, params![cid], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?))
    })?;
    let first_hold: Option<(Option<String>, Option<String>)> = conn
        .query_row("SELECT hold_reason, hold_at FROM relay_device WHERE cid = ?1 AND server_hold = 1 ORDER BY hold_at, pid LIMIT 1", params![cid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let (reason, at) = first_hold.unwrap_or((None, None));
    let cap = ["view", "reply", "schedule", "manage"][a.7.clamp(0, 3) as usize];
    conn.execute(
        "UPDATE relay_device SET can_reply = ?2, can_schedule = ?3, can_manage = ?4, can_approve = ?5, kind_confirmed = ?6,
                hold_reason = CASE WHEN server_hold = 1 THEN hold_reason ELSE ?8 END,
                hold_at = CASE WHEN server_hold = 1 THEN hold_at ELSE ?9 END,
                server_hold = ?7,
                last_permit_ok_at = ?10, last_permit_cap = ?11, last_permit_p2p = ?12, origin = ?13,
                permit_acct = CASE WHEN ?14 > 1 THEN NULL ELSE permit_acct END
          WHERE pid = ?1",
        params![keep, a.0, a.1, a.2, a.3, a.4, a.5, reason, at, a.6, cap, a.8, a.9, a.10],
    )?;
    let others: Vec<String> = conn
        .prepare("SELECT pid FROM relay_device WHERE cid = ?1 AND pid <> ?2")?
        .query_map(params![cid, keep], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for p in &others {
        conn.execute(
            "UPDATE relay_device SET cid = NULL, can_reply = 0, can_schedule = 0, can_manage = 0, can_approve = 0 WHERE pid = ?1",
            params![p],
        )?;
        crate::relay::grants::lower_children(conn, p);
    }
    Ok(())
}

/// 마이그레이션 직전 사본(`<DB 파일>.bak-<표>` — 처음 한 번만, 이미 온전한 사본이 있으면 그대로). **자동으로 지우지 않는다** —
/// 사용자가 설정 › 정보·데이터 › "업그레이드 때 만든 백업 사본"에서 지운다([`delete_backup_copies`]). 지운 대화도 이 사본에는 남는다(SECURITY.md "지운 값의 흔적")
fn backup_before(conn: &Connection, tag: &str) {
    let Some(path) = conn.path().map(std::path::PathBuf::from) else { return };
    if path.as_os_str().is_empty() {
        return;
    }
    let dst = std::path::PathBuf::from(format!("{}.bak-{tag}", path.display()));
    backup_to(conn, &dst);
}

/// `dst` 에 사본을 만든다 — 온전한 사본이 이미 있으면 두고, 지난번 `VACUUM INTO` 가 끝나지 못해 남은 조각이면 지우고 다시 만든다
/// (`dst.exists()` 만 보면 조각 때문에 영영 다시 못 만든다). 이번에 실패하면 남은 조각을 지운다. 만들었거나 이미 있으면 true
fn backup_to(conn: &Connection, dst: &std::path::Path) -> bool {
    backup_with(conn, dst, |c, d| c.execute("VACUUM INTO ?1", params![d.to_string_lossy()]).is_ok())
}

/// [`backup_to`] 의 몸통 — `vacuum` 은 사본을 쓰는 일(시험은 중간에 실패하는 가짜를 끼운다)
fn backup_with(conn: &Connection, dst: &std::path::Path, vacuum: impl Fn(&Connection, &std::path::Path) -> bool) -> bool {
    if dst.exists() {
        if backup_ok(dst) {
            return true;
        }
        if std::fs::remove_file(dst).is_err() {
            return false;
        }
    }
    if vacuum(conn, dst) {
        crate::paths::make_private_file(dst);
        return true;
    }
    let _ = std::fs::remove_file(dst);
    false
}

/// 온전한 사본인가 — 읽기 전용으로 열어 표가 있고 `quick_check` 가 ok
fn backup_ok(p: &std::path::Path) -> bool {
    let Ok(c) = Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return false };
    let tables = c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'", [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    tables > 0 && c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).is_ok_and(|s| s == "ok")
}

/// 사본 표(`.bak-` 뒤) — `v<숫자>`(스키마 판) · `must27` · `dupcid`. 그 뒤에 SQLite 곁파일(`-wal`·`-shm`·`-journal`)이 붙은 것도 우리 것
fn backup_tag_ok(rest: &str) -> bool {
    let tag = ["-wal", "-shm", "-journal"].iter().find_map(|s| rest.strip_suffix(s)).unwrap_or(rest);
    tag == "must27" || tag == "dupcid" || tag.strip_prefix('v').is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 업그레이드 때 만든 백업 사본 — DB 파일과 같은 폴더의 `<DB 파일 이름>.bak-<표>`(우리 이름 꼴만) · (경로, 바이트)
pub fn backup_copies(db: &std::path::Path) -> Vec<(std::path::PathBuf, u64)> {
    let (Some(dir), Some(name)) = (db.parent(), db.file_name().map(|n| n.to_string_lossy().into_owned())) else { return Vec::new() };
    let prefix = format!("{name}.bak-");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(std::path::PathBuf, u64)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_string_lossy().strip_prefix(&prefix).is_some_and(backup_tag_ok))
        .map(|e| (e.path(), e.metadata().map(|m| m.len()).unwrap_or(0)))
        .collect();
    out.sort();
    out
}

/// 백업 사본을 지운다(사용자가 설정에서 누를 때만 — 자동 삭제 없음) · (지운 파일 수, 바이트)
pub fn delete_backup_copies(db: &std::path::Path) -> (usize, u64) {
    let mut n = 0;
    let mut bytes = 0;
    for (p, b) in backup_copies(db) {
        if std::fs::remove_file(&p).is_ok() {
            n += 1;
            bytes += b;
        }
    }
    (n, bytes)
}

pub fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// 앱 설정 (meta 테이블의 setting.* 키)
pub fn setting_i64(conn: &Connection, key: &str, default: i64) -> i64 {
    get_meta(conn, &format!("setting.{key}"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("aiinbox-bak-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn marker(p: &std::path::Path) -> Option<String> {
        let c = Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        c.query_row("SELECT v FROM mark", [], |r| r.get(0)).ok()
    }

    #[test]
    fn a_half_written_copy_is_replaced_a_good_one_is_kept_and_a_failure_leaves_nothing() {
        let d = tmp("make");
        let db = d.join("inbox.db");
        let c = Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE mark (v TEXT); INSERT INTO mark VALUES ('first');").unwrap();
        let dst = d.join("inbox.db.bak-v99");
        // 지난번 VACUUM INTO 가 끝나지 못해 남은 조각(아무 바이트 · 빈 파일) — 지우고 다시 만든다
        for junk in [&b"SQLite format 3\0half"[..], &b""[..]] {
            std::fs::write(&dst, junk).unwrap();
            assert!(!backup_ok(&dst));
            backup_before(&c, "v99");
            assert!(backup_ok(&dst), "조각을 지우고 다시 만든다");
            assert_eq!(marker(&dst).as_deref(), Some("first"));
            std::fs::remove_file(&dst).unwrap();
        }
        // 온전한 사본은 다시 만들지 않는다(처음 업그레이드 직전 상태를 지킨다)
        backup_before(&c, "v99");
        c.execute("UPDATE mark SET v = 'second'", []).unwrap();
        backup_before(&c, "v99");
        assert_eq!(marker(&dst).as_deref(), Some("first"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // 만들지 못하면 남은 조각이 없다 — 쓰다가 실패한 경우 · 폴더가 없는 경우
        let half = d.join("inbox.db.bak-v97");
        assert!(!backup_with(&c, &half, |_, p| {
            std::fs::write(p, b"SQLite format 3\0partial").unwrap();
            false
        }));
        assert!(!half.exists(), "실패한 사본의 조각을 지운다");
        let nowhere = d.join("no-such-dir").join("inbox.db.bak-v98");
        assert!(!backup_to(&c, &nowhere));
        assert!(!nowhere.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn listing_and_deleting_touch_only_our_backup_names_and_migrate_never_deletes_them() {
        let d = tmp("list");
        let db = d.join("inbox.db");
        {
            let c = Connection::open(&db).unwrap();
            migrate(&c).unwrap();
        }
        let ours = ["inbox.db.bak-v10", "inbox.db.bak-v16", "inbox.db.bak-must27", "inbox.db.bak-dupcid", "inbox.db.bak-v16-wal"];
        for (i, n) in ours.iter().enumerate() {
            std::fs::write(d.join(n), vec![b'x'; 10 * (i + 1)]).unwrap();
        }
        let foreign = ["inbox.db.bak-mine", "inbox.db.backup", "other.db.bak-v10", "inbox.db.bak-v", "inbox.db.bak-v123456", "inbox.db-wal.bak-v10"];
        for n in foreign {
            std::fs::write(d.join(n), b"keep").unwrap();
        }
        std::fs::create_dir_all(d.join("inbox.db.bak-v11")).unwrap();
        let list = backup_copies(&db);
        let names: Vec<String> = list.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let mut want: Vec<String> = ours.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(names, want);
        assert_eq!(list.iter().map(|(_, b)| *b).sum::<u64>(), 150);
        // 앱을 다시 열어 마이그레이션이 돌아도 지우지 않는다(자동 삭제 없음)
        {
            let c = Connection::open(&db).unwrap();
            migrate(&c).unwrap();
        }
        assert_eq!(backup_copies(&db).len(), 5);
        // 사용자가 [지우기]를 누를 때만
        assert_eq!(delete_backup_copies(&db), (5, 150));
        assert!(backup_copies(&db).is_empty());
        for n in foreign {
            assert!(d.join(n).exists(), "{n} 는 우리 이름 꼴이 아니다");
        }
        assert!(d.join("inbox.db.bak-v11").is_dir() && db.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
