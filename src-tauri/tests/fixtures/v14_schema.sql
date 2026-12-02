-- AI Inbox 0.10.x(main) 의 DB 스키마 v14 — src-tauri/src/db.rs 의 SCHEMA·TURN_COLUMNS·migrate 뒤 인덱스를 그대로 실행해 뽑은 것(v15 마이그레이션 시험용)
CREATE TABLE turn (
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
);
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT
);
CREATE TABLE source_file (
    path       TEXT PRIMARY KEY,
    session_id TEXT,
    size       INTEGER NOT NULL DEFAULT 0,
    mtime_ms   INTEGER NOT NULL DEFAULT 0,
    offset     INTEGER NOT NULL DEFAULT 0,   -- 다음 시작 위치 = 아직 열린 마지막 요청의 첫 줄
    skipped    INTEGER NOT NULL DEFAULT 0    -- 백필 기간 밖이라 그 뒤로 늘어난 부분만 따라가는 파일
);
CREATE TABLE session (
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
CREATE TABLE purge_log (
    id       INTEGER PRIMARY KEY,
    at       TEXT NOT NULL,
    sessions INTEGER NOT NULL,
    turns    INTEGER NOT NULL,
    reason   TEXT NOT NULL
);
CREATE TABLE tag (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL COLLATE NOCASE UNIQUE,
    color      TEXT NOT NULL DEFAULT '',      -- '#rrggbb' · 빈 값 = 이름으로 정한 자동 색
    minor      INTEGER NOT NULL DEFAULT 0,    -- 1 = 작은 태그(종류 표식) — 사이드바·대표 태그에서 뒤로
    created_at TEXT NOT NULL
);
CREATE TABLE tag_rule (
    id      INTEGER PRIMARY KEY,
    tag_id  INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
    kind    TEXT NOT NULL,
    pattern TEXT NOT NULL,
    source  TEXT NOT NULL DEFAULT 'user',     -- user | default | suggested
    UNIQUE (tag_id, kind, pattern)
);
CREATE TABLE turn_tag (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
    state   TEXT NOT NULL,
    score   REAL NOT NULL DEFAULT 0,
    at      TEXT NOT NULL,
    src     TEXT,                              -- hook = 요청 시점 훅이 정함(0.9.1) · NULL = 0.9.0 의 뒤늦은 규칙 계산(v13 이 지운다)
    PRIMARY KEY (turn_id, tag_id)
);
CREATE TABLE turn_tagged (
    turn_id      INTEGER PRIMARY KEY REFERENCES turn(id) ON DELETE CASCADE,
    rev          INTEGER NOT NULL,
    turn_updated TEXT,
    at           TEXT NOT NULL,
    ai_at        TEXT                          -- 모델에 제안을 물어본 시각(같은 요청을 두 번 묻지 않는다)
);
CREATE TABLE turn_hint (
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
CREATE TABLE turn_touch (
    turn_id INTEGER PRIMARY KEY REFERENCES turn(id) ON DELETE CASCADE,
    paths   TEXT NOT NULL
);
CREATE TABLE turn_tool (
    turn_id   INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    calls     INTEGER NOT NULL,
    PRIMARY KEY (turn_id, tool_name)
);
CREATE TABLE turn_file (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    path    TEXT NOT NULL,
    edits   INTEGER NOT NULL,
    PRIMARY KEY (turn_id, path)
);
CREATE TABLE turn_subagent (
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
CREATE TABLE turn_step (
    turn_id INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
    seq     INTEGER NOT NULL,
    at      TEXT,
    kind    TEXT NOT NULL,   -- text | tool | task | compact | error | interrupt | continue | summary
    name    TEXT,
    text    TEXT,
    PRIMARY KEY (turn_id, seq)
);
CREATE TABLE turn_deleted (
    session_id  TEXT NOT NULL,
    prompt_uuid TEXT NOT NULL,
    deleted_at  TEXT NOT NULL,
    PRIMARY KEY (session_id, prompt_uuid)
);
CREATE TABLE hook_event (
    id         INTEGER PRIMARY KEY,
    session_id TEXT,
    event      TEXT NOT NULL,
    at         TEXT NOT NULL,
    detail     TEXT
);
CREATE TABLE conoti_session (
    session_id TEXT PRIMARY KEY,
    mode       INTEGER NOT NULL DEFAULT 0,
    enabled_at TEXT
);
CREATE TABLE relay_device (
    pid        TEXT PRIMARY KEY,  -- 페어링 번호(16바이트 hex)
    name       TEXT NOT NULL,
    phone_pub  TEXT NOT NULL,     -- 폰 정적 공개키(hex)
    can_reply  INTEGER NOT NULL DEFAULT 1,
    can_manage INTEGER NOT NULL DEFAULT 0,  -- 폰에서 세션 관리(보관함 보기·보관·고정·기록에서 지우기) 허용(v7) — 페어링 때 답 보내기 허용 값을 따른다
    can_schedule INTEGER NOT NULL DEFAULT 0, -- 폰에서 예약 전송을 만들기·고치기·취소·처리(v14) — 기본 끔, PC 설정에서 기기마다 켠다
    created_at TEXT NOT NULL,
    last_seen  TEXT,
    ticket     TEXT,              -- 푸시 티켓(서버가 봉인한 값 — 알림만 보낼 수 있다)
    acct       TEXT               -- 같은 계정 폰끼리 푸시를 한 번만 보내기 위한 표지
);
CREATE TABLE conoti_reply (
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
CREATE TABLE schedule (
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
CREATE TABLE schedule_run (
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
CREATE TABLE schedule_att (
    schedule_id TEXT NOT NULL,
    att_id      TEXT NOT NULL,
    ord         INTEGER NOT NULL,
    PRIMARY KEY (schedule_id, ord)
);
CREATE TABLE quiet_window (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL DEFAULT '',
    days     INTEGER NOT NULL DEFAULT 127,
    start_hm TEXT NOT NULL,
    end_hm   TEXT NOT NULL,
    tz       TEXT NOT NULL,
    enabled  INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE busy_rule (
    id     INTEGER PRIMARY KEY,
    scope  TEXT NOT NULL,
    key    TEXT NOT NULL,
    action TEXT NOT NULL,
    UNIQUE (scope, key)
);
CREATE TABLE sched_allow (
    session_id TEXT PRIMARY KEY,
    added_at   TEXT NOT NULL
);
CREATE TABLE attachment (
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
CREATE TABLE reply_attachment (
    reply_id TEXT NOT NULL,
    att_id   TEXT NOT NULL,
    ord      INTEGER NOT NULL,
    PRIMARY KEY (reply_id, ord)
);
CREATE TABLE att_upload (
    device TEXT NOT NULL,
    rid    TEXT NOT NULL,
    ord    INTEGER NOT NULL,
    att_id TEXT NOT NULL,
    at     TEXT NOT NULL,
    PRIMARY KEY (device, rid, ord)
);
CREATE INDEX turn_tag_tag ON turn_tag (tag_id, turn_id) WHERE state IN ('auto', 'manual');
CREATE INDEX turn_hint_session ON turn_hint (session_id, at_ms);
CREATE INDEX turn_hint_turn ON turn_hint (turn_id) WHERE turn_id IS NOT NULL;
CREATE INDEX turn_session_seq ON turn (session_id, seq);
CREATE INDEX turn_unread ON turn (session_id) WHERE read_at IS NULL;
CREATE INDEX turn_prompt_at ON turn (prompt_at DESC);
CREATE INDEX turn_deleted_uuid ON turn_deleted (prompt_uuid);
CREATE INDEX hook_event_session ON hook_event (session_id, at);
CREATE INDEX conoti_reply_state ON conoti_reply (state);
CREATE INDEX conoti_reply_received ON conoti_reply (received_at);
CREATE INDEX attachment_created ON attachment (created_at);
CREATE INDEX reply_attachment_att ON reply_attachment (att_id);
CREATE INDEX conoti_reply_sched ON conoti_reply (sched) WHERE sched IS NOT NULL;
CREATE INDEX schedule_due ON schedule (state, next_due_at);
CREATE UNIQUE INDEX schedule_rid ON schedule (created_by, rid) WHERE rid IS NOT NULL;
CREATE INDEX schedule_session ON schedule (session_id, state);
CREATE INDEX schedule_run_open ON schedule_run (state);
CREATE INDEX session_clear_state ON session (clear_state) WHERE clear_state IS NOT NULL;
