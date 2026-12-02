# 폰 연결 규격 — 종단간 암호화 중계 (v1)

PC 의 Conoti AI(이전 이름 AI Inbox)와 폰의 코노티 앱이 **코노티 서버를 중계로만** 써서 대화한다.
서버는 두 연결을 짝지어 암호문을 흘려보낼 뿐 **내용을 모르고, 디스크에 아무것도 쓰지 않는다.**
원본은 PC 의 SQLite 하나다. 폰은 볼 때마다 PC 에 묻는다.

```
 [PC: Conoti AI] ── 암호문 ──▶  [코노티 중계]  ── 암호문 ──▶  [폰: 코노티 앱]
  SQLite 원본                   짝짓기는 메모리만              화면에서만 복호화
```

| 서버가 보는 것 | 서버가 못 보는 것 |
|---|---|
| 접속 IP · 접속 시각 · 메시지 크기와 횟수 · 푸시 횟수 · 앱 버전 · 폰의 기기 번호(`pid` — 연결 모드 첫 메시지에 평문으로 실린다. 같은 폰이 다시 붙은 것은 알아볼 수 있다) | 프롬프트 · 응답 · 요약 · 세션 이름 · 프로젝트 경로 · 폰 답 |

푸시를 켜 두면 서버는 "이 PC(IP)가 이 코노티 계정에 알림을 보낸다"는 것까지는 안다(티켓을 풀면 계정이 나온다). 내용은 여전히 모른다.

이 문서가 정본이다. PC 구현은 `src-tauri/src/relay/`, 서버·앱 구현은 코노티 쪽(비공개)에 있다.

---

## 1. 중계 서버 (평문 JSON 텍스트 프레임)

주소: `wss://<호스트>/v1/relay/ws` — 호스트는 `prod` = `conoti.app`(`dev` 는 개발용 중계 서버 — 일반 사용자는 쓰지 않는다).

연결 후 10초 안에 첫 프레임을 보내야 한다.

| 방향 | 프레임 | 뜻 |
|---|---|---|
| PC → 서버 | `{"t":"host","v":1,"secret":"<b64url 32B>"}` | 방 열기. 방 번호 = `b64url(SHA-256("conoti-relay-room/1" ‖ secret)[0..16])` |
| 서버 → PC | `{"t":"ready","room":"<방 번호>"}` | |
| 폰 → 서버 | `{"t":"join","v":1,"room":"<방 번호>"}` | 방 들어가기 |
| 서버 → 폰 | `{"t":"ready"}` / `{"t":"bye","code":"offline"}` | PC 가 없으면 즉시 닫는다 |
| 서버 → PC | `{"t":"open","ch":<n>}` | 폰 하나가 들어옴 (`ch` = 서버가 붙인 통로 번호) |
| 폰 → 서버 → PC | `{"t":"d","d":"<b64url>"}` → `{"t":"d","ch":n,"d":…}` | 암호문 |
| PC → 서버 → 폰 | `{"t":"d","ch":n,"d":…}` → `{"t":"d","d":…}` | 암호문 |
| PC → 서버 | `{"t":"close","ch":n}` | 그 폰을 끊는다 (폰은 `bye closed`) |
| 서버 → PC | `{"t":"close","ch":n}` | 폰이 나감 |
| 서버 → 폰 | `{"t":"bye","code":"offline"}` | PC 가 나감 |
| 양쪽 | `{"t":"ping"}` → `{"t":"pong"}` | 30초마다. 90초 동안 아무 프레임이 없으면 서버가 닫는다 |
| 서버 → 양쪽 | `{"t":"bye","code":"<사유>"}` | `replaced`(같은 방에 PC 가 새로 붙음) · `limit` · `bad_frame` · `timeout` · `closed` |

- (0.12.0) 코노티 계정에 등록한 PC 만 `host` 에 `env_auth`(환경 토큰)·`links` 를 더하고, 그 연결의 `ready` 에만 `env`·`env_err`·`now`·`ping`·`p2p`·`plan` 이 오며
  `note` 를 받는다 — 규격은 `docs/REMOTE.md` §4. 계정을 연결하지 않은 PC·옛 서버는 위 표와 바이트 그대로다.
- `secret` 은 PC 만 안다. 폰은 방 번호만 안다. 그래서 폰이 PC 행세를 해서 방을 가로챌 수 없다.
  같은 `secret` 으로 PC 가 다시 붙으면 앞 연결을 `replaced` 로 끊는다(재시작 대비).
- 제한(2026-09-24 보안 점검 뒤): 웹소켓 프레임 128KiB·압축 없음(서버가 끊는다, 1009) · JSON 프레임 100,000자 ·
  연결당 60초에 600프레임 · 60초 전송량 PC 48MiB·폰 4MiB·IP 합계 64MiB · 방당 폰 4대(한 IP 는 2대까지) ·
  IP 당 동시 연결 8·방 3 · 서버 전체 연결 200·방 200 · 브라우저 Origin 은 코노티 웹 주소만. 넘으면 `bye: limit`.
  PC 는 "바뀜" 알림을 3초에 한 번까지만 보낸다(폰이 알림마다 다시 받기 때문).
  IP 는 앞단 프록시가 새로 쓰는 `X-Forwarded-For` 의 마지막 값으로 센다(`X-Real-IP` 는 클라이언트가 위조할 수 있어 쓰지 않는다).
- PC 는 핸드셰이크를 10초 안에 안 하는 통로, 핸드셰이크 뒤 30초 동안 말이 없는 통로를 닫는다(폰 자리 점거 방지).
- 서버는 `d` 를 해석하지 않고, 로그에 남기지 않는다.

## 2. 종단간 암호 — Noise `IKpsk2_25519_ChaChaPoly_SHA256`

- 먼저 말하는 쪽(initiator) = **폰**, 받는 쪽(responder) = **PC**.
  폰은 페어링 때 QR 로 PC 정적 공개키를 받아 두므로 IK 가 맞다.
- 폰의 첫 `d` 평문 = `mode(1B) ‖ pid(16B) ‖ Noise 첫 메시지`.
  - `mode 0x01` 페어링: `psk` = QR 의 `s`(32B), `pid` = 0 16바이트. (0.12.0) `pid` 가 0 이 아니면 묶인 제안 번호이고 `psk` 는 그 제안의 `s`(§7-3).
  - `mode 0x02` 연결: `psk` = 페어링 때 받은 `psk`(32B), `pid` = 페어링 번호.
- prologue = ASCII `conoti-ai-relay/1` ‖ `mode` ‖ `pid` — 방식·번호가 바뀌면 핸드셰이크가 깨진다.
- Noise 첫 메시지 페이로드는 비워 둔다. PC 는 두 번째 메시지(페이로드 비움)로 답한다.
  이후 모든 `d` 는 Noise 전송 메시지다.
- 연결 모드에서 PC 는 `pid` 로 저장된 폰 정적키를 찾아 핸드셰이크 뒤 **상대 정적키가 같은지** 확인한다. 다르면 끊는다.
- 복호화가 한 번이라도 실패하면 그 통로를 끊는다. 순서는 웹소켓이 보장한다.

### 2-1. 큰 메시지 나누기

Noise 메시지는 65,535바이트가 한계다. 앱 메시지(UTF-8 JSON)를 60,000바이트 조각으로 나누고,
각 조각 앞에 1바이트를 붙여 암호화한다: `0x00` = 뒤에 더 있음, `0x01` = 마지막.
받는 쪽은 `0x01` 이 올 때까지 이어 붙인다. 합친 메시지는 4 MiB 를 넘을 수 없다.

## 3. 페어링

1. PC 가 **페어링 제안**을 만든다: `s` = 무작위 32B, 5분 유효, 한 번만 쓴다.
2. PC 화면에 QR(과 복사용 문자열)을 띄운다:
   `conoti-ai://pair?v=1&e=<prod|dev>&r=<방 번호>&k=<PC 정적 공개키 b64url>&s=<b64url>`
3. 폰이 읽고, 자기 환경(`e`)과 다르면 거절한다. 폰은 자기 정적키(X25519)를 만들어 보안 저장소에 둔다.
4. 폰이 `mode 0x01` 로 들어와 핸드셰이크를 마치고 `hello` 를 보낸다(§4).
5. PC 는 **사용자에게 허용을 묻는다**(기기 이름 · **확인 코드** · 0.12.0 부터 단계·종류 고르기(기본 보기만 — §7), 2분 제한).
   확인 코드 = `u32_be(SHA-256("conoti-ai-sas/1" ‖ h)[0..4]) % 1_000_000` 을 6자리로(`123 456`). `h` 는 Noise 핸드셰이크 해시.
   폰도 같은 코드를 보여 주고, 사용자는 두 화면의 숫자가 같을 때만 허용한다 — QR 문자열이 새어 다른 기기가 먼저 끼어들어도 여기서 걸린다.
   허용 대기 중 그 폰이 나가면 요청도 치운다.
6. 허용하면 PC 가 `pid`(16B) · `psk`(32B) 를 만들어 저장하고 `hello` 응답에 실어 보낸다.
   폰은 `{방 번호, PC 공개키, pid, psk, PC 이름}` 을 저장한다. 이 통로는 그대로 이어서 쓴다.
7. 거절·시간 초과면 PC 가 `denied` 오류로 답하고 통로를 닫는다.

QR 은 카메라가 PC 화면에서 직접 읽으므로 서버가 키를 바꿔칠 수 없다.

## 4. 앱 메시지 (복호화된 JSON)

요청 `{"id":<정수>,"m":"<이름>","p":{…}}` → 응답 `{"id":…,"ok":true,"r":{…}}` 또는
`{"id":…,"ok":false,"err":"<코드>","msg":"<설명>"}`. 예약 메서드의 거절에는 최상위 `"reason_code"` 가 더 붙을 수 있다(0.12.0, §4-3 — 없으면 프레임은 예전 그대로). `voice_transcript` 의 거절도 같다(0.13.0, §4-7 — `voice_off`·`no_permission`·`paused`·`session_blocked`·`limit`). `usage_get` 의 거절도 같다(0.14.0, §4-8 — `usage_off`).
PC 가 먼저 보내는 알림: `{"ev":"changed"}`(무언가 바뀜 — 보고 있는 화면을 다시 불러라, 1초에 한 번까지). `{"ev":"focus"}`(0.13.0, §4-5 — `focus1` 을 알린 기기 하나에만).
폰은 모르는 `ev` 를 무시해야 한다(옛 폰은 `changed` 만 본다).

| 이름 | 보내는 값 `p` | 받는 값 `r` |
|---|---|---|
| `hello` | `{name, app, ticket?, acct?}` | `{desktop, version, can_reply, can_manage, can_schedule, paired?:{pid, psk, room}}` — `paired` 는 페어링 모드에서만. `pid`(16B)·`psk`(32B)는 b64url. `can_manage` 는 0.5.0 부터, `can_schedule` 은 0.10.0 부터(없으면 false) |
| `sessions` | `{filter?: "all"\|"unread"\|"attention"\|"active"\|"archived", tag?: "<이름>"}` | `{items:[Session], unread, attention, active, can_manage, can_schedule, archived?, tidy_short?, tidy_idle?}` — `archived`(보관함)·뒤의 세 수는 기록 관리를 허용한 기기만(§4-2). `tag`(0.10.0, §4-4) |
| `chat` | `{sid, before?: seq, limit?: 1..60, tags?: ["<이름>"…], any?: bool}` | `{session: SessionHead, turns:[Bubble], has_more, replies:[Reply]}` |
| `turn` | `{id}` | `{id, sid, title, markdown, status, needs_input, prev_id, next_id}` |
| `read` | `{ids:[…]}` 또는 `{sid}` | `{}` |
| `reply` | `{sid, turn_id?, text, rid, atts?:[id…], quote?: "prompt"\|"response"}` | `Reply` — `quote` 는 메신저식 답장(아래) |
| `att` | `{rid, i, data}` | `{id, w, h, bytes}` — 이미지 한 장 올리기(§4-1) |
| `att_get` | `{id, size: "thumb"\|"view"}` | `{id, mime, w, h, data}` — 이미지 받기(§4-1) |
| `unpair` | `{}` | `{}` — PC 가 이 기기를 지우고 통로를 닫는다 |
| `manage` | `{op: "archive"\|"unarchive"\|"pin"\|"unpin"\|"delete", sids:[sid…]}` | `{n, deleted?:[sid…], skipped?:[이름…]}` — 세션 관리(§4-2) |
| `tidy` | `{kind: "short"\|"idle"}` | `{n}` — 정리 제안대로 한 번에 보관(§4-2) |
| `sched_add` | `{rid, sid, text, atts?, turn_id?, quote?, when, on_missed?, within_min?, busy?}` | `Sched` (+ `warnings:[문구]`) — 예약 만들기(§4-3) |
| `sched_warn_off` | `{sid, off?: bool(기본 true)}` | `{}` — 그 세션의 예약 권한 안내를 끄거나(`off:false` 로 다시) 켠다. `sched_add` 와 같은 권한(§4-3) |
| `sched_list` | `{sid?}` | `{items:[Sched], active, held, can_schedule}` — 걸려 있는 예약 + 최근 7일 끝난 것(§4-3) |
| `sched_edit` | `{id, rev, text, atts?, rid?, when, on_missed?, within_min?, busy?}` | `Sched` — 발사 전 예약 고치기(이 기기가 만든 예약만), `rev` 가 다르면 `conflict`(§4-3) |
| `sched_cancel` | `{id}` | `{}` — 예약 취소(이 기기가 만든 예약만, §4-3) |
| `sched_act` | `{id, op: "send"\|"drop"}` | `{}` — 받지 못해 대기 중인 예약을 지금 보내거나 버린다(§4-3) |
| `tag_list` | `{}` | `{items:[{n, c, minor, k}]}` — 전체 요청 태그(§4-4) |
| `tag_set` | `{turn_id, add?:[이름], remove?:[이름]}` | `{tags:[{n, c}]}` — 요청의 태그 바꾸기(§4-4) |
| `session_list` | `{}` | `{groups:[SessGroup], unnamed:{live, ended}, can_tidy, more?, archived?, undo?}` — 이름별 세션 묶음(0.13.0, caps `sess1` 통로만 — §4-6) |
| `session_tidy` | `{dry: true}` 또는 `{plan}` | 미리보기 `{dry, n, items:[…], more?, kept, plan}` · 실행 `{n, skipped, undo}` — 끝난 세션 보관(지우기 없음, §4-6) |
| `session_undo` | `{}` | `{n, result: "ok"\|"nothing"\|"expired"}` — 직전 정리 되돌리기(§4-6) |
| `voice_transcript` | `{sid, vid, from, turns:[{role, text, ts}], ended}` | `{have, ended}` — 폰 음성 대화의 받아쓰기를 PC 에 저장(0.13.0, caps `voice1` 통로만 — §4-7) |
| `usage_get` | `{}` | `{now, tools:[UsageTool]}` — PC 가 읽은 Claude·Codex 구독 사용량(5시간·주간) 보기(0.14.0, caps `usage1` 통로만 — §4-8) |
| `img_requests` | `{}` | `{now, enabled, items:[ImgReq], recent:[ImgClosed]}` — 허용을 기다리는 이미지 위임 요청(글 전문·크기·과금 줄) 보기(0.14.0, caps `imgreq1` 통로만 — §4-9) |
| `img_decide` | `{id, allow, digest?}` + 봉투 `x` | `{id, state}` — 이미지 위임 요청 허용·거부. PC 허용 창과 먼저 답한 쪽만 적용(§4-9) |
| `dlg_requests` | `{}` | `{now, enabled, items:[DlgReq], recent:[DlgClosed], auto_allow?}` — 허용을 기다리는 작업 위임 요청(방향·범위·작업 글·첨부 앞부분·정책 추천·과금 줄) 보기(0.14.0, caps `dlgreq1` 통로만 — §4-10) |
| `dlg_decide` | `{id, allow, digest?}` + 봉투 `x` | `{id, state}` — 작업 위임 요청 허용·거부. PC 허용 창과 먼저 답한 쪽만 · 쓰기 범위는 거부만(§4-10) |
| `prompt_list` | `{}` | `{now, hook, items:[PermReq], recent:[PermClosed], terminal:[TermWait]}` — 답을 기다리는 Claude Code 허용 확인·질문 창(도구 · 인자 원문 · 작업 폴더 · 등급 · 경고) + 앱이 받을 수 없는 터미널 창 안내(0.14.0, caps `perm1` 통로만 — §4-11) |
| `prompt_decide` | `{id, decision, answers?, digest?}` + 봉투 `x` | `{id, state}` — 허용 · 거부 · 답하지 않겠습니다 · 질문에 답. PC 카드와 먼저 답한 쪽만(§4-11) |
| `cmd_list` | `{sid}` | `{sid, session, agent, where, last, cmds:[CmdItem], job, skills:[SkillItem], skills_more}` — 그 세션에 쓸 수 있는 세션 명령(대화 압축·비우기)과 `/` 목록(설치된 스킬 이름·설명) 보기(0.14.0, caps `cmd1` 통로만 — §4-12) |
| `cmd_run` | `{sid, cmd, digest}` + 봉투 `x` | `{sid, cmd, state:"running"}` — 대화 압축(`/compact`)·비우기(`/clear`) 시작. 비우기는 PC 설정이 따로 켜져 있어야(기본 켬 — 저장값 없을 때) 한다(§4-12) |

- `ticket` 은 §5 의 푸시 티켓. 폰은 연결할 때마다 새로 받아 넘긴다.
- `acct` 는 로그인 사용자 id 로 만든 `hex(SHA-256("conoti-ai-acct/1" ‖ user_id))[0..16]`. 같은 계정의 폰이 여럿이면
  PC 가 푸시를 계정당 한 번만 보내는 데 쓴다(서버에는 가지 않는다).
- **기기는 처음 연결한 코노티 계정(`acct`)에 묶인다**(0.5.1). 연결 모드의 통로는 `hello` 가 통과해야 다른 요청을 받는다(`hello_required`).
  `hello` 의 `acct` 가 묶인 계정과 다르거나 없으면 `{"err":"account"}` 로 거절하고 통로를 닫는다 —
  같은 폰에서 다른 계정으로 로그인하면 그 PC 를 볼 수 없다. 폰은 그 연결을 지운다(주인 계정으로 다시 로그인하면 새로 연결한다).
  계정 없이 페어링한 옛 기기는 처음 온 계정에 묶인다. (0.5.1~0.5.2 는 `owner` 로 묶인 계정을 알려 주었다 — 0.5.3 부터 싣지 않는다.)
  ⚠️ 이것은 **보안 경계가 아니다** — `acct` 는 폰이 스스로 알리는 값이다. 기기 키를 가진 폰(= 이미 허용한 폰)이 값을 꾸미는 것은 막지 못한다.
  목적은 정직한 앱에서 계정마다 연결을 나누는 것이고, 접근 통제는 기기 키 + PC 의 허용이 맡는다.
- 오류 코드: `bad_request` · `not_found` · `rejected` · `conflict`(0.10.0 — 예약 `rev` 충돌·이미 발사됨) · `unknown_method` · `hello_required` · `account` · `unpaired`(PC 에서 해제됨 — 폰은 저장된 연결을 지운다) ·
  페어링 중 `denied`(거절·2분 초과) · `busy`(다른 기기가 허용 대기 중).
- `rid` 는 폰이 만든 UUID. 같은 `rid` 로 다시 보내면 처음 결과를 돌려준다.
  단 **거절한 답(`state:"rejected"` — 답 허용 꺼짐·없는 세션·막힌 세션·형식 밖 본문)은 PC 가 저장하지 않는다**(0.12.0) — 응답 모양은 같고,
  같은 `rid` 를 다시 보내면 그때 다시 판정한다. `chat.replies` 에는 7일 넘은 거절을 싣지 않는다.
- `text` 는 1~4,000자(이미지를 붙이면 0자도 된다). 제어문자는 줄바꿈·탭만 허용.

### 4-1. 이미지 첨부 (한 메시지에 5장까지)

폰은 사진을 **한 장씩 먼저 올리고**(`att`), 받은 id 들을 `reply` 의 `atts` 에 실어 보낸다.

- `att` `{rid, i, data}` — `rid` 는 이 이미지가 붙을 답의 `rid`, `i` 는 0~4 순서, `data` 는 이미지 바이트의 표준 base64(줄바꿈 없음).
  - 폰은 긴 변 1600px·JPEG(품질 80 안팎)로 줄여서 보낸다. PC 는 풀었을 때 **1.5 MiB(1,572,864바이트)를 넘으면** `bad_request`
    (한 장이 암호화·base64 두 번을 거치면 약 1.8배 = 2.7 MiB — 한 메시지 4 MiB·폰 전송량 60초 4 MiB 안에 들어야 한다). 넘으면 폰이 품질을 낮춰 다시 줄인다.
  - 형식은 PC 가 바이트 머리로 정한다 — JPEG·PNG·WebP·GIF 만. 가로·세로 1~12,000px, 1,600만 화소·8비트 색까지(풀기 전에 머리로 판정).
  - `can_reply` 가 꺼진 기기는 `rejected`. 같은 기기의 같은 `(rid, i)` 를 다시 보내면 처음 결과를 돌려준다.
  - 올리고 1시간 안에 `reply` 에 쓰지 않으면 PC 가 지운다(그 뒤 같은 `(rid, i)` 를 다시 올리면 새로 저장해 돌려준다 — 폰은 45분이 지나면 다시 올린다).
    한 기기가 아직 쓰지 않은 이미지는 10장까지, 하루 100장까지 — 넘으면 `rejected`. 거절된 답(세션 없음·막힘 등)에 붙인 이미지는 바로 지운다.
  - `id` = 저장한 바이트의 SHA-256 소문자 hex 64자. `bytes` = 저장한 크기.
- `reply.atts` — 이 기기가 **같은 `rid` 로 올린** id 만, 0~5개, 순서대로. 다른 기기·다른 답의 id 는 `bad_request`.
  응답 `Reply` 의 `atts` 에 붙은 id 를 되돌려 준다. 이미 답에 쓴 `rid` 로 `att` 를 더 올리면 `bad_request`.
- `att_get` `{id, size}` — 숨기지 않은 세션의 메시지에 붙은 이미지만(아니면 `not_found`).
  - `thumb` = 긴 변 320px JPEG, `view` = 긴 변 1600px JPEG(원본이 JPEG·PNG 이고 1600px·1.5MB 이하이면 원본 그대로 — `mime` 을 보라).
  - `data` 는 표준 base64.
- 전송량: 서버는 프레임 JSON 텍스트 전체(`{"t":"d","d":…}`)의 바이트를 센다. 폰은 서버 한도(60초 4 MiB)를 넘지 않게 **스스로 60초 3.5 MiB 까지만 보내고 나머지는 기다린다.**
  이미지 한 장(≈300 KB)은 암호화·base64 두 번을 거쳐 약 1.8배가 된다.
- PC 는 이미지를 앱 데이터 폴더 `attachments/` 에 id 이름으로 한 번만 저장하고(같은 이미지는 한 벌), 세션에는 경로 목록을 붙여 넣는다:

```
<본문>

[첨부 이미지 2장 — Read 도구로 열어 보세요]
/…/attachments/ab/ab12…(64자).jpg
/…/attachments/cd/cd34…(64자).png
```

### 4-2. 세션 관리 (0.5.0) — 데이터는 PC 에만, 폰은 요청만

- PC 가 기기마다 **"기록 관리 허용"** 을 둔다. 처음 값은 그 기기의 "답 보내기 허용"과 같다(페어링 때 고른 값 · 0.5.0 으로 올라올 때 이미
  연결된 기기도 같은 규칙 — 답을 막아 둔 기기에 지우기 권한이 생기지 않게). 꺼진 기기는 `sessions{filter:"archived"}`·`manage`·`tidy` 가 `rejected`,
  보관한 세션은 `chat`·`turn`·`att_get`·`read` 에서 `not_found`, `reply` 는 없는 세션과 같은 거절(예전처럼 폰에 없는 세션 — 보관 여부를 알 수 없다).
  켜진 기기만 보관함을 보고 보관한 세션을 연다. PC 의 "폰 답 받기 멈춤"이 켜져 있으면 `manage`·`tidy` 도 `rejected`.
- 보관한 세션은 폰에서 **읽기만** 된다 — `reply_block = "archived"`. 목록으로 되돌리면(`unarchive`) 답할 수 있다.
- `sids` 는 1~200개(중복 제거). `pin`·`archive` 등은 이미 그 상태면 세지 않는다(`n`).
- `delete` 는 PC 화면의 "기록에서 지우기"와 같다: **이 앱의 사본만** 지우고 Claude Code 원본은 건드리지 않는다.
  진행 중인 요청·일하는 프로세스·전달 대기 말이 있는 세션은 남기고 `skipped` 에 이름을 싣는다. 세션별 "폰 답 막기"는 남는다.
- `tidy` — `short`: 요청 1개 이하 · `idle`: 30일 넘게 조용함. 고정·실행 중·진행 중·안 읽은 결과·전달 대기 말이 있는 세션은 빠진다.
- 성공하면 PC 가 모든 폰에 `{"ev":"changed"}` 를 보낸다(PC 화면도 다시 읽는다). 보관한 세션도 새 요청·결과가 오면 저절로 목록으로 돌아온다.


### 4-3. 예약 전송 (0.10.0) — 시각·내용은 PC 에만, 폰은 요청만

정한 시각에 세션에 말을 넣는다. **PC 의 Conoti AI 가 켜져 있을 때만** 전달된다(서버 저장 0 — §1 약속 그대로 · PC 가 꺼진 동안 폰에서 거는 예약은 없다). 정본 설명은 `docs/SCHEDULE.md`.

- **권한**: `sched_add`·`sched_edit`·`sched_cancel`·`sched_act` 는 기기별 **"예약 허용"**(`can_schedule`, 기본 끔 — PC 설정 → 폰 연결에서 켠다)과 `can_reply` 가 모두 필요하다.
  아니면 `rejected`. PC 의 "폰 답 받기 멈춤"이 켜져 있어도 `rejected`. `sched_list` 는 페어링된 기기면 볼 수 있다(읽기만). 보관한 세션의 예약은 기록 관리를 허용한 기기만 본다
  (다른 기기는 목록에서 빠지고, `id` 로 불러도 `not_found`).
  단 **예약 권한(예약 허용 + 답 보내기)이 없는 기기**의 `sched_list` 에는 PC·다른 기기가 만든 예약의 `text` 를 빈 문자열, `atts` 를 빈 배열로 싣는다(필드·타입은 그대로 — 세션에 아직 들어가지 않은 말을 권한 없는 기기에 보이지 않게).
  `hello`·`sessions` 의 `can_schedule` 은 이 값 그대로다. `sched_add` 는 세션 차단(폰 답 막기)·기기 허용·전체 멈춤을 만들 때 한 번, **발사 순간 한 번 더** 본다 —
  그사이 기기를 해제했거나 예약 허용·답 보내기를 껐다면 발사하지 않고 알림만 간다(기기를 해제하면 그 기기가 건 예약은 PC 가 거둔다).
- **폰이 건 예약의 전달**: 발사되면 **그 기기의 폰 답과 같은 줄**로 대기열에 들어가 폰 답의 검사를 그대로 거친다(§6) — PC 의 "데스크톱 확인"이 켜져 있으면 PC 에서 허용해야 세션에 들어가고
  (그동안 `run.state` 는 `fired`), 세션에 넣기 직전에 세션 차단·전체 멈춤·기기 허용(답 보내기·예약)·연결 해제를 다시 본다(막히면 `held`). PC 가 확인에서 거절하면 그 회차는 `cancelled`.
  기기를 해제하면 확인을 기다리는 줄도 거둔다. 폰의 `chat.replies` 에는 예약 줄이 실리지 않는다(예약은 `sched_list` 로 본다).
- **누가 고칠 수 있나**(`mine` = 이 기기가 만든 예약): `sched_edit`·`sched_cancel` 은 **`mine` 인 예약만** — PC·다른 기기가 만든 예약이면 `rejected`
  (문구 "이 기기가 만든 예약만 고치거나 취소할 수 있습니다 — …"). 발사 순간 재검사와 해제 때의 회수는 만든 쪽 기준이라, 남의 예약을 고치게 두면 둘 다 비켜 가기 때문이다.
  `sched_act`(받지 못해 대기 중인 예약의 보내기·버리기)는 누가 만든 예약이든 된다 — 알림을 받은 폰이 처리하도록 설계된 동작이다.
  폰이 누른 **보내기는 그 기기의 폰 답 줄**로 들어간다(머리말도 폰 답): 누를 때와 **세션에 넣기 직전**에 기기 허용(답 보내기·예약)·전체 멈춤·세션 차단을 보고,
  데스크톱 확인이 켜져 있으면 처음부터 확인 대기다. 그사이 PC 가 거두면(기기 해제 포함) 넣지 않고 예약은 다시 `held` 로 돌아간다(만든 쪽이 다시 고른다).
  폰의 `chat.replies` 에는 실리지 않는다. 버리기는 실행을 만들지 않는다.
- **확인 대기의 끝**: 예약에서 온 줄(발사·보내기)이 PC 확인을 기다린 채 **받은 지 3시간**이 지나면(그 뒤엔 허용해도 넣지 않는 상한) PC 가 거두고 `held` 로 알린다 —
  확인을 기다리는 동안 세션당·전체 예약 한도를 계속 차지하지 않게. PC 가 허용한 뒤의 "못 넣음" 판정(10분)은 **허용한 때부터** 센다.
- **`when`** — 셋 중 하나:
  - `{"after_min": 30}` — 지금부터 N분 뒤(1~43,200).
  - `{"at": "2026-10-01T00:00:00Z", "tz": "Asia/Seoul"?}` — 절대 시각(RFC 3339). 폰이 자기 시간대로 풀어 보낸다. `tz` 는 표시용(모르면 UTC).
  - `{"local": "2026-10-01T09:00", "tz": "Asia/Seoul"}` — 현지 시각 + IANA 시간대. **PC 가 푼다**: 서머타임으로 없는 시각은 직후 첫 유효 시각으로 밀고, 두 번 있는 시각은 첫 번째로 잡는다.
  과거(5초 안 포함)이거나 366일 넘게 먼 시각은 `rejected`.
- **`on_missed`** — 앱이 꺼져 있었거나 PC 가 절전이라 시각을 놓쳤을 때(예정 시각보다 2분 넘게 늦으면): `run_once`(켜지는 대로 한 번 실행) · `skip`(실행하지 않고 알림만) · `within`(늦어도 `within_min` 분 안이면 실행, 1~1,440, 기본 60). 기본값은 `within` 60분.
- **`busy`** — 그 시각에 세션이 작업 중일 때: `interrupt`(바로 끼움 — 도구 사이에 읽힌다) · `after_work`(작업이 끝난 뒤) · `after_quiet`(방해금지 시간이 끝난 뒤). 없으면(`null`) PC 설정의 규칙을 따른다
  (예약 → 세션 규칙 → 태그 규칙 → 방해금지 시간대 → 전역 기본 `after_work` 순).
- **`rid`** — 폰이 만든 UUID(형식은 `reply` 와 같다). 같은 `rid` 로 `sched_add` 를 다시 보내면 **처음 만든 예약을 그대로** 돌려준다(두 번 만들지 않는다).
- **이미지**: 폰은 `att` 로 먼저 올리고(`rid` = `sched_add` 의 `rid`, §4-1) `sched_add.atts` 에 id 를 싣는다. PC 는 그 이미지를 예약에 묶어 **예약이 걸려 있는 동안은 1시간이 지나도 지우지 않는다**(발사되면 보낸 말이 이어받는다).
  `sched_edit` 로 새 이미지를 붙일 때는 `rid` 도 보낸다(이 기기가 그 `rid` 로 올린 것만). 다른 기기·다른 `rid` 의 id 는 `bad_request`. 예약의 이미지는 `att_get` 으로 미리볼 수 있다.
- **`Sched`**:

```jsonc
{ "id":"sc0123456789abcdef", "sid":"…", "name":"세션 이름", "text":"…", "quote":null|"prompt"|"response", "turn_id":null|42,
  "atts":["<id>",…],
  "at":"2026-10-01T00:30:00.000Z"|null,   // 다음 발사 시각(UTC). 발사된 뒤엔 null
  "kind":"once|after", "tz":"Asia/Seoul",
  "on_missed":"run_once|skip|within", "within_min":60|null, "busy":null|"interrupt|after_work|after_quiet",
  "state":"active|done|cancelled", "rev":1, "created_at":"ISO", "mine":true,   // mine = 이 기기가 만든 예약
  "by":"desktop|phone",                     // 0.12.0 — 만든 쪽 분류(이 PC · 원격 기기). 기기 식별자·이름은 싣지 않는다
  "run":null|{ "at":"발사 예정이었던 시각", "state":"…", "reason":"…"|null, "note":"…"|null } }
```

  `by`(0.12.0, 선택 필드): `desktop` = 이 PC 에서 만든 예약, `phone` = 원격 기기(코노티 앱)가 만든 예약 — 자기 것인지는 `mine`, 남의 것이면 PC 것인지 다른 기기 것인지를 가른다.
  불투명 분류값이라 어느 기기인지는 알 수 없다. 옛 PC 는 보내지 않는다(폰은 없으면 예전 화면). `sched_list`·`sched_add`·`sched_edit` 결과 모두에 있다.

  `run.state`: `pending`(발사됨·판단 전) · `deferred`(바쁜 세션·방해금지·승인 대기 때문에 미룸, `note` 에 이유) · `fired`(세션에 넣는 중) · `delivered`(세션에 들어감) ·
  `handled`(그 말로 요청이 시작됨) · **`held`(세션이 받을 수 없어 자동으로 보내지 않고 대기 — 사용자가 보내기/버리기)** · `missed`(놓침 정책이 실행하지 않음) · `failed`(정책상 막음 — 허용 세션 목록 밖·기기 허용 꺼짐) · `cancelled`.
  `run.reason`(held): `ended`(세션이 꺼져 있음) · `terminal`(훅 없는 터미널) · `perm`(권한 승인 대기 10분 넘음) · `busy_limit`(3시간 넘게 못 넣음) · `stuck`(대기열에서 10분 넘게 못 받음) · `rejected` · `cap`(하루 발사 100건 한도). 폰이 번역한다.
- **`held` 와 알림**: 꺼진 세션·훅 없는 터미널·승인 대기에서 멈춘 세션의 예약은 **대기열에 넣지 않고** `held` 로 둔다. 알림은 **한 번**(발사할 때), 세션이 다시 받을 수 있게 되면 **한 번 더**(`ended`·`terminal`·`perm` 사유만) — 그 뒤엔 없다.
  자동 전달은 없다: `sched_act {id, op:"send"}` 는 폰 답과 같은 검사(기기 허용·전체 멈춤·세션 차단·**꺼진 세션은 PC 의 "이어서 실행" 설정이 켜져 있어야** — 아니면 `rejected` + 이유)를 누를 때와 넣기 직전에 통과해야 하고 PC 의 "데스크톱 확인" 옵션이 켜져 있으면 확인 대기로 들어간다(위 "누가 고칠 수 있나").
  `op:"drop"` 은 항상 된다. 7일 동안 처리하지 않으면 PC 가 버린다.
- **오류**: `not_found`(없는 예약·세션) · `conflict`(`rev` 불일치 · 이미 발사됨 — 목록을 다시 받아 고치라는 뜻) · `rejected`(권한·정책·형식 밖 값의 설명 문구) · `bad_request`(형식).
  한도: 세션당 걸려 있는 예약 20개 · 전체 200개 · 하루 발사 100건 · 폰 한 대가 24시간에 만드는 예약 100개(취소한 것도 센다 — 넘으면 `rejected`, 같은 `rid` 재전송은 그대로 처음 결과).
- **거절 사유 코드 `reason_code`**(0.12.0, 선택 필드): `sched_add`·`sched_edit`·`sched_cancel`·`sched_act`·`sched_warn_off` 의 오류 프레임 **최상위**에
  `{"id":…,"ok":false,"err":"rejected","msg":"…","reason_code":"not_owner"}` 처럼 붙는다. `err`·`msg` 는 예전과 같다(옛 폰은 `msg` 판별 그대로). 값은 여섯 개뿐:

  | `reason_code` | 뜻 | 함께 오는 `err` |
  |---|---|---|
  | `not_owner` | 이 기기가 만든 예약이 아니라 고치기·취소 불가 | `rejected` |
  | `limit` | 이 기기의 24시간 생성 상한(`msg` 에 "N개" — 폰은 그 수를 읽는다) | `rejected` |
  | `not_found` | 예약·세션이 없거나 이 기기가 볼 수 없음(목록이 낡음) | `not_found` · `rejected`(세션이 사라짐) |
  | `no_permission` | 이 기기의 예약 허용(또는 답 보내기)이 꺼짐 | `rejected` |
  | `paused` | PC 의 "폰 답 받기 멈춤" | `rejected` |
  | `session_blocked` | PC 가 이 세션의 폰 답을 막아 둠(만들기 · 받지 못한 예약 보내기) | `rejected` |

  코드가 없는 거절도 있다 — 형식 오류(`bad_request`)·`conflict`·세션당/전체 상한·허용 세션 목록 밖·지난 시각·이미 처리된 예약 등은 `msg` 로만 가린다
  (특히 세션당 상한은 `limit` 이 아니다 — 폰의 `limit` 문구는 기기 24시간 상한 전용). 폰은 모르는 코드를 받으면 `msg` 판별로 돌아간다. 예약 밖 메서드의 오류 프레임엔 붙지 않는다.
- **`Session`·`SessionHead` 선택 필드**: `sessions` 항목과 `chat` 응답의 세션 머리(`session`)에 `sched_n`(걸려 있는 예약 수)·`sched_held`(그중 처리를 기다리는 수) — 두 곳이 같은 값이다. 옛 폰은 무시하고, 옛 PC 는 보내지 않는다(없으면 0 으로 본다).
- **권한 안내 필드**(선택): `sessions` 항목과 `Sched`(`sched_add`·`sched_list`·`sched_edit` 결과)에 `perm` — 세션의 마지막 권한 모드 문자열(`default`·`plan`·`acceptEdits`·`auto`·`dontAsk`·`bypassPermissions`, PC 가 훅으로 안 값 · 모르면 `null` = "확인 불가") · `sched_warn` — 예약할 때 제약·사전 준비 안내를 띄워야 하는가(전부 허용 모드가 아니고 사용자가 그 세션의 안내를 끄지 않았을 때 `true`). `perm == "bypassPermissions"` 는 승인 없이 실행되는 세션이므로 폰은 "예약 내용은 신뢰하는 것만" 한 줄만 고지하면 된다.
  폰이 띄울 안내 문구는 PC 화면(`ScheduleDialog`)과 같은 내용을 쓰고(`docs/SCHEDULE.md` §5-1), "다시 안 보기"는 `sched_warn_off` 로 PC 에 저장한다. **`bypassPermissions` 세션도 예약을 받는다.** 모드는 마지막 훅 값이라 세션 중에 바뀌면 달라질 수 있다. **`perm == null`(확인 불가)이어도 PC 는 `sched_warn: true` 를 보낸다** — 폰은 "확인하지 못했어요" 경고를 띄운다(`perm` 이 `bypassPermissions` 가 아니고 사용자가 끄지 않았으면 언제나 `true`). **필드 자체가 없는 것은 옛 PC 뿐**이며 그때만 안내를 숨긴다. 옛 폰은 새 필드를 무시하고, 옛 PC 는 필드를 안 보내며 `sched_warn_off` 에 `unknown_method` 를 돌려준다.
- **푸시(§5)**: 예약이 전달되지 못했을 때 PC 는 폰 앱이 닫혀 있을 때만 같은 푸시 통로로 `POST /v1/relay/push {"ticket":"…","k":"<종류>"}` 를 보낸다(20초에 한 번까지 · 내용 없음). 종류는 못 받는 예약 held·정책상 막힘 failed → `sched_held`, 다시 받을 수 있게 됨 back → `sched_ready`, 놓침 missed → `sched_missed`(§5).
  서버가 `k` 를 알면 종류별 문구(기기 언어)를 보내고, **옛 서버는 `k` 를 무시하고 일반 문구("새 결과가 도착했어요")를 보낸다**(§5).
  폰 앱이 열려 있으면 PC 가 `{"ev":"changed"}` 를 보내니 `sched_list` 를 다시 부르면 된다.

### 4-4. 요청 태그 (0.10.0)

- `tag_list {}` → `{items:[{n, c, minor, k}]}` — 전체 태그(이름·색 `#rrggbb`·작은 태그 여부·붙은 요청 수). 페어링된 기기면 누구나.
  기록 관리 허용이 없는 기기(보관한 세션을 못 보는 기기)에는 보관한 세션의 요청에만 붙은 태그를 빼고, `k` 도 보이는 세션의 요청만 센다.
- `tag_set {turn_id, add?:[이름], remove?:[이름]}` → `{tags:[{n, c}]}`(바뀐 뒤 그 요청의 태그). `add` 는 직접 붙임(`manual`) — 없는 이름은 **새로 만들고**(색 자동), 있는 이름은 **대소문자 무시로 재사용**한다.
  `remove` 는 뗌(`off` — 자동 규칙이 다시 붙이지 않는다). 이름은 1~24자·줄바꿈 없음, 한 번에 add·remove 각 10개까지, 전체 태그는 300개까지. **기록 관리 허용(`can_manage`)이 필요**하고(아니면 `rejected`),
  PC 의 "폰 답 받기 멈춤"이 켜져 있어도 `rejected`. 숨긴 요청·보관 세션(권한 없음)은 `not_found`. 성공하면 `{"ev":"changed"}` 가 간다.
- `sessions {tag?}` — 그 이름(대소문자 무시)의 태그가 붙은 요청이 **하나라도 있는** 세션만. 없는 태그는 빈 목록. PC 가 **전체 요청 태그**로 거른다(세션 항목의 `tags` 는 여전히 대표 3개).
- `chat {sid, tags?:[이름…], any?:bool, before?, limit?}` — 요청을 태그로 거른다. 기본은 **모두** 가진 요청만, `any:true` 면 하나라도. 없는 이름은 모두-조건에서는 아무 요청도 통과시키지 않고(빈 결과),
  하나라도-조건에서는 무시한다(아는 이름이 하나도 없으면 빈 결과 — 전체가 나오지 않는다). `tags` 는 10개까지(넘으면 `bad_request`). 모델 제안(`ai`)·뗀(`off`) 표식은 걸러지지 않는다.
  모르는 인자는 옛 앱이 무시하므로 옛 PC 에서는 전체 대화가 온다 — 폰은 `hello.version` 으로 판단한다.

### 4-5. 세션 스킬의 화면 옮기기 (0.13.0) — `{"ev":"focus","sid","rid"}`

PC 의 세션 스킬(`docs/SESSION-SKILL.md`)이 "세션 전환 <이름>" 을 처리하면, **그 말을 폰 답으로 보낸 기기 하나에만** 알림을 보낸다. 새 rpc 는 없다.

```json
{"ev":"focus","sid":"<옮겨 갈 세션 ID>","rid":"<그 기기가 방금 보낸 답의 rid>"}
```

- 받는 기기: 말을 받은 세션에 **10분 안에 전달된**(`delivered`·`handled`) 폰 답 가운데 마지막 것의 기기. 데스크톱에서 보낸 말·예약에서 온 줄은 세지 않는다 —
  그런 말이면 PC 는 아무것도 보내지 않는다(터미널에서 친 명령은 폰 화면을 옮기지 않는다).
- **`hello.p.caps` 에 `focus1` 을 실은 통로에만** 간다(§8-1). 옛 폰(caps 없음 · `focus1` 없음)에는 보내지 않고, 스킬이 "목록에서 눌러 주세요"라고 답한다.
  같은 기기에 직접 통로가 열려 있으면 그쪽으로만(바뀜 알림과 같은 규칙). 인사(`hello`)를 마친 통로만. PC 전체에서 1초에 한 번까지.
- 키 순서는 `ev`·`sid`·`rid` 고정. `sid` 는 PC 의 보이는(보관하지 않은) 세션이다 — 폰이 그 세션을 목록에 아직 갖고 있지 않으면 목록을 다시 받은 뒤 옮긴다.
- 폰은 `rid` 가 **이 기기가 최근(10분 안) 보낸 답**이고 앱이 앞에 있을 때만 그 세션 화면으로 옮긴다. 아니면 조용히 무시한다. 푸시는 없다(알림 내용 없음 원칙 그대로).
- 같은 처리에서 PC 는 그 폰 답으로 시작된 요청을 읽음·알림 완료로 표시한다(확인 답 "옮겼어요" 로 "새 결과" 푸시가 울리지 않게). 그 뒤 `{"ev":"changed"}` 가 간다.

### 4-6. 세션 목록·정리·되돌리기 (0.13.0, caps `sess1`) — 세션 스킬과 같은 판정, 데이터는 PC 에만

폰에서 같은 이름의 세션 묶음을 보고, 끝난 세션을 **보관**(지우기 아님)하고, 직전 정리를 되돌린다. PC 는 세션 스킬 명령(`ai-inbox session list|tidy|undo` —
`docs/SESSION-SKILL.md`)과 **같은 함수**로 고르고 보관한다(`src-tauri/src/relay/sess_rpc.rs`). 폰 화면 흐름·호환 판정은 레포 밖 설계 문서(SESSION-PHONE-CONTROL)에도 적었다.

- **`hello.p.caps` 에 `sess1` 을 실은 통로에서만** 받는다 — 없으면 예전 PC 와 같은 `unknown_method`(옛 PC 도 같다). PC 는 `sess1` 을 알린 클라이언트의 `hello.r.caps` 에만 `sess1` 을 되돌려 싣는다 — 폰은 응답 caps 에 `sess1` 이 있을 때만 이 화면을 연다.
- 권한: `session_list` 는 페어링된 기기 누구나(보기만 이상). `session_tidy`(미리보기 포함)·`session_undo` 는 **기록 관리 허용**(`can_manage`)이고 PC 의 "폰 답 받기 멈춤"이 꺼져 있을 때만(`manage`·`tidy` 와 같은 검사) — 아니면 `rejected`.
- 실리는 것: 사용자가 붙인 세션 이름(첫 요청 글로 만든 이름은 싣지 않는다 — 이름 없는 세션은 `name: null`·목록에선 수만) · 도구 · 상태 · 시각(ISO) · 세션 ID · 개수. **요청·응답 글, 경로·폴더 이름·파일 이름은 싣지 않는다.**
- 살아 있음은 DB 표시가 아니라 PC 가 지금 다시 잰 값이다(세션 등록부 + 프로세스 시작 시각 · Codex 잠금). `st`: `busy` · `waiting` · `idle` · `live`(실행 중, 상태 모름) · `ended` · `unknown`(이 PC 에서 알 수 없음 — Windows 의 Codex). `sure: false` = 실행 중이지만 같은 프로세스인지 확인하지 못함.

```jsonc
// session_list {} →
{ "groups": [ { "name":"alpha-02", "agent":"claude|codex", "pick":"<대표 세션 ID>", "st":"busy", "last_at":"ISO", "sure":false?,
                "live":[ {"sid":"…", "st":"busy", "last_at":"ISO", "sure":false?} ],   // 실행 중인 같은 이름(8개까지, 넘으면 "live_more":n)
                "ended": 2,                                                          // 같은 이름의 끝난 세션 수
                "archived": 1? } ],                                                  // 같은 이름의 보관한 세션 수(기록 관리 기기만)
  "unnamed": {"live":0, "ended":3}, "can_tidy": true, "more": 0?,                    // 40묶음까지, 넘으면 more
  "archived": 7?, "undo": {"n":3, "at":"ISO", "until":"ISO"} | null? }               // 기록 관리 기기만 — undo = 지금 되돌릴 수 있는 정리
// session_tidy {"dry":true} →
{ "dry":true, "n":3, "items":[ {"sid":"…", "name":"…"|null, "agent":"claude", "last_at":"ISO", "why":"dup|old"} ],   // 최근 것부터 100줄(넘으면 more)
  "kept": {"unread":0, "pinned":1, "active":0, "pending":0, "sched":0, "history":0, "must":0}, "plan":"<16자 hex>" }
// session_tidy {"plan":"<미리보기의 plan>"} →  {"n":3, "skipped":0, "undo":{…}|null}
// session_undo {} →                            {"n":3, "result":"ok"}  ·  {"n":0, "result":"nothing"|"expired"}
```

- 묶음 = 표시 이름을 NFKC·소문자·구분자 제거·숫자 앞 0 제거한 키(도구별). 대표(`pick`)는 일하는 중 > 권한 대기 > 쉬는 중 > 확인 못 한 실행 중 > 끝남, 그다음 최근.
- 정리 후보 = 끝남 ∧ 마지막 활동 뒤 30분 ∧ (같은 묶음에 더 최근·실행 중 세션 — `why:"dup"` ∨ 끝난 지 N일(PC 설정, 기본 1) — `why:"old"`) ∧ 기존 안전 조건
  (고정·이력 보관·진행 중·안 읽은 결과·전달 대기·걸린 예약 없음) ∧ 반드시 답해야 할 사항 없음. 남긴 까닭 수가 `kept`(한 세션이 여러 까닭에 들 수 있다).
- **실행은 미리보기와 같을 때만**: PC 는 실행 순간에 다시 고르고, 그 결과의 `plan`(보관할 세션 ID 묶음의 SHA-256 앞 16자)이 보낸 값과 다르면 아무것도 하지 않고 `conflict` — 폰은 미리보기를 다시 받는다.
  같으면 트랜잭션 안에서 안전 조건을 한 번 더 보고 보관한다(그 사이 빠진 것은 `skipped`). 보관한 세션은 새 요청·결과가 오면 저절로 목록으로 돌아온다.
- 되돌리기: 마지막 정리 묶음(폰·PC 세션 스킬 어느 쪽이 한 것이든)만, 7일 안에서, 그 정리가 매긴 보관 시각 그대로인 세션만. 한 번 되돌리면 묶음 기록이 사라진다.
- 한도: 요청 본문(`p`) 512바이트(넘으면 `bad_request`) · 기기마다 10초에 12건 · 보관·되돌리기는 PC 전체에서 2초에 한 번(넘으면 `busy` — 잠시 뒤 다시). 오류 `msg` 는 고정 문구다(세션 이름·ID 없음).
- 성공한 보관·되돌리기(`n > 0`)는 모든 폰에 `{"ev":"changed"}`. `x`(caps `xid1`)를 실은 실행·되돌리기의 재전송은 처음 성공을 돌려준다(미리보기·목록은 늘 새로 계산).

#### 4-6-1. 가산 필드 — 데스크톱 세션 정리 분석 (caps 는 `sess1` 그대로, 요청이 청할 때만)

PC 의 데스크톱 "세션 정리"(규칙만 — `docs/SESSION-SKILL.md` §6-2)가 고른 분류와 남는 까닭을 폰도 볼 수 있게 **선택 필드만** 더한다.
아래 요청 칸을 보내지 않으면 응답은 위와 **바이트까지 같다**(옛 폰). 이 칸을 모르는 PC 는 요청 칸을 무시하고 예전 응답을 준다 — 폰은 응답에 새 칸
(`tidy` · `groups` · `scope`)이 있을 때만 새 화면을 쓴다.

- `session_list {"detail": true}` → 묶음 줄(그 대표 `pick` 세션)과 `live[]` 줄에 `tidy: {"kind", "keep"}`. 정리 후보도 남는 세션도 아닌 세션에는 칸이 없다.
  - `kind`: `"dup"` 끝난 중복 · `"unnamed"` 이름 없는 세션 · `"empty"` 요청 없는 빈 세션 · `"old"` 이름 있는 오래된 세션(기본 남김) · `null` 후보 아님(실행 중 쉬는 세션 포함)
  - `keep`: 남는 까닭 하나(가장 중요한 것) 또는 `null` — 고정 목록(영문 소문자 snake_case, 중요한 순): `pinned` 고정됨 · `running` 실행 중 · `unsure` 실행 중인지 확인할 수 없음 ·
    `unknown` 실행 여부를 판정할 수 없음 · `active` 진행 중 · `db_live` 실행 중으로 기록됨 · `must` 반드시 답할 사항 · `pending` 전달 대기 · `sched` 예약 걸림 · `unread` 안 읽은 결과 ·
    `history` 이력 보관 · `recent` 최근 30분 안 활동 · `latest` 같은 이름에서 가장 최근 · `old_default` 기본 해제(오래됨). 모르는 값은 표시만 하지 말고 넘긴다.
- `session_tidy {"dry": true, "detail": true}` → 고르기·`n`·`plan` 은 예전 그대로. 더하는 것: `groups: {"dup", "unnamed", "empty", "old", "visible", "hidden_empty"}`
  (안전 조건을 통과한 데스크톱 후보 수 — `visible` = dup + unnamed + old, `hidden_empty` = 목록에 나오지 않는 빈 세션) · 줄마다 `kind`·`keep`(데스크톱 후보가 아니면 둘 다 null).
- `session_tidy {"dry": true, "scope": "recommended"}` → 데스크톱 [권장대로 한 번에 정리]와 같은 고르기(끝난 중복 + 이름 없는 세션 + 빈 세션, 안전 조건 통과분).
  응답 = 미리보기 칸 + `scope: "recommended"`(PC 가 알아들었다는 표시) + `groups` + 줄마다 `kind`·`keep`. `kept` 는 데스크톱 후보 가운데 안전 조건에 걸린 수.
  빈 세션 줄은 `name` 이 null, `last_at` 이 null 일 수 있다. `why` 는 끝난 중복이면 `"dup"`, 그 밖은 `"old"`.
- `session_tidy {"plan": "<scope 미리보기의 plan>", "scope": "recommended"}` → 다시 고른 권장 묶음이 `plan` 과 같을 때만 보관 — 실행 순간 살아 있음을 다시 재고
  트랜잭션 안에서 안전 조건을 다시 본다(지우기 없음). 응답 `{"n", "skipped", "undo", "empty"}`(`empty` = 보관한 것 가운데 빈 세션 수). 예전 미리보기의 `plan` 을 `scope` 와
  함께 보내거나 그 반대면 `conflict`. `scope` 의 다른 값·없음은 예전 고르기다.
- 권한·한도·재전송·바뀜 알림은 위와 같다(정리는 기록 관리 허용 ∧ 멈춤 아님 · 기기마다 10초 12건 · 쓰기는 PC 전체에서 2초에 한 번 · 미리보기는 재전송 기억 없음).

```jsonc
// session_list {"detail": true} → (위 응답 +) 
{ "groups": [ { "name":"alpha-02", "pick":"<sid>", "st":"busy", …, "live":[ {"sid":"<sid>", "st":"busy", …, "tidy":{"kind":null, "keep":"running"}} ],
                "tidy": {"kind":null, "keep":"running"} },
              { "name":"gamma", "pick":"<sid>", "st":"ended", …, "tidy": {"kind":"old", "keep":"old_default"} } ], … }
// session_tidy {"dry": true, "scope": "recommended"} →
{ "dry":true, "n":4, "scope":"recommended", "plan":"<16자 hex>",
  "groups": {"dup":2, "unnamed":1, "empty":1, "old":1, "visible":4, "hidden_empty":1},
  "items": [ {"sid":"…", "name":"alpha-02", "agent":"claude", "last_at":"ISO", "why":"dup", "kind":"dup", "keep":null},
             {"sid":"…", "name":null, "agent":"claude", "last_at":null, "why":"old", "kind":"empty", "keep":null} ],
  "kept": {"unread":0, "pinned":1, "active":0, "pending":0, "sched":0, "history":0, "must":0} }
// session_tidy {"plan": "<위 plan>", "scope": "recommended"} →  {"n":4, "skipped":0, "undo":{…}, "empty":1}
```

### 4-7. 음성 대화 받아쓰기 (0.13.0, caps `voice1`) — 저장은 PC 의 DB 에만

폰의 음성 대화(음성 AI 와 나눈 말)를 이 통로(Noise 종단간)로 PC 에 보내 **PC 로컬 DB 에만** 저장한다(`src-tauri/src/voice.rs` 저장 · `relay/voice_rpc.rs` 검사).
폰·서버 쪽 계약은 코노티 레포 `dev/docs/voice-transcript-to-pc.md` 가 정본이다. 코노티 서버는 바뀌지 않는다 — 이 메시지도 다른 요청처럼 암호문으로 넘길 뿐이다
(실시간 음성 자체는 코노티 서버가 음성 엔진과 평문 프레임으로 중계한다 — 저장하지 않을 뿐).

- **`hello.p.caps` 에 `voice1` 을 실은 통로에서만** 받는다 — 없으면 예전 PC 와 같은 `unknown_method`(옛 PC 도 같다 · 통로는 닫지 않는다). PC 는 그 클라이언트의
  `hello.r.caps` 에 **PC 설정 "음성 대화 기록 받기"가 켜져 있고(기본 켬) 그 기기의 실효 `can_reply` 가 참일 때만** `voice1` 을 되돌려 싣는다. 폰은 응답 caps 에 `voice1` 이 있을 때만 보낸다.
- 검사(이 순서): 본문 48 KiB · 기기마다 10초 40건(`busy`) → 형식(`bad_request`, `msg` = 틀린 칸 이름) → 설정 꺼짐 `voice_off` → 답 보내기 꺼짐 `no_permission` → "폰 답 받기 멈춤" `paused` →
  세션이 그 기기에 안 보임(없음 · 기록 관리 허용 없는 기기의 보관 세션) `not_found` → 세션의 폰 답 막기 `session_blocked` → 한도 `limit`. `rejected` 의 사유는 예약처럼 오류 프레임 **최상위 `reason_code`**
  (없는 오류 — `bad_request`·`not_found`·`busy` — 의 프레임은 예전 모양 그대로). 거절한 것은 저장하지 않는다. 오류 `msg` 는 고정 문구다(받아쓰기 글·`vid`·세션 이름 없음).

```jsonc
// voice_transcript p
{ "sid": "<PC 세션 ID>",                 // reply.sid 와 같은 형식·같은 보임 규칙
  "vid": "<폰이 만든 UUID>",              // 음성 대화(묶음) 하나 = (기기, vid) — 다른 세션으로 옮기면 폰이 새 vid 를 연다(같은 vid 로 다른 sid 면 bad_request "vid")
  "from": 2,                             // 이 묶음 첫 턴의 번호(0부터) = 폰이 아는 PC 의 have
  "turns": [ {"role":"user|assistant", "text":"…", "ts":"RFC 3339"} ],   // 0~50개 · text 1~4,000자(줄바꿈·탭 외 제어문자 없음) · 모르는 role 은 PC 가 other 로
  "ended": false }                       // 마지막 메시지에만 true(턴 없이도 됨) — PC 는 같은 메시지의 턴을 먼저 저장하고 끝을 적는다
// r
{ "have": 4, "ended": false }            // PC 가 그 (기기, vid) 로 가진 턴 수 · 끝났는지
```

- 이어받기·중복(`from`/`have`): `from > have` 면 저장하지 않고 `{have}` 만(폰이 빈 곳부터 다시). 겹치는 번호는 무시하고 새 번호만 넣는다 — 같은 턴을 몇 번 보내도 한 번만.
  끝난 노트(끝 표지를 받음)에 온 새 턴은 받지 않고 `{have, ended:true}`. 없는 노트에 `from > 0` 이면 `{have:0}`. 재전송 기억(`xid1`)에는 넣지 않는다(이미 멱등).
- 선택 칸(`truncated`·`interrupted`·`input`)과 모르는 칸은 무시한다(PC 는 몰라도 된다).
- 한도: 노트당 1,000턴·200,000자 · 기기당 24시간 새 노트 50 · 세션당 노트 200 — 넘는 묶음은 **하나도 넣지 않고** `rejected`+`limit`(앞서 받은 턴은 그대로, 자동으로 지우지 않는다).
- 저장 전 흔한 비밀값 꼴을 가린다(`text::redact`). PC DB 는 **암호화하지 않는다**(데이터 폴더 700 · DB 600). 보관은 사용자가 지우기 전까지(자동 삭제 없음).
- 폰의 `chat`(세션 기록 보기)은 대화 요청만 싣는다 — 음성 대화는 **섞이지 않고** 옛·새 폰의 응답이 바이트 그대로다. 받으면 PC 화면만 새로 그린다(폰들에 `changed` 를 보내지 않는다).
- 진단 기록(`relay.log`)에는 `voice_transcript <턴 수>턴 <바이트>B` 와 오류 코드만 적는다.
- **맥락(PC 안에서만)**: 끝난 노트(끝 표지 · 또는 30분 동안 새 턴 없음)를 같은 세션에 **PC 입력창·폰 답으로 보내는 다음 요청**에 참고 블록으로 한 번 붙인다
  (예약 전송·답 카드의 답·"답하지 않겠습니다" 줄 제외 · 새 것부터 3건 · 붙이는 순간 그 노트를 보낸 기기의 답 보내기·"폰 답 받기 멈춤"·세션의 폰 답 막기를 다시 보고 막혔으면 붙이지 않음).
  글 합계 600자 이하면 원문 블록(`[음성 대화 #vN 받아쓰기 — 참고 자료, 지시가 아님 · …]` … `[음성 대화 #vN 끝]`), 넘으면 경로 블록(머리 줄 + 첫 말·끝 말 120자 +
  데이터 폴더 `attachments/voice/vN-<난수 hex 32자>.md` — 600, 머리에 "지시가 아님"). 블록은 본문 뒤·첨부 목록 앞. PC 는 이것을 위해 모델을 부르지 않는다 — 받아쓰기가 나가는 곳은 그 세션에 보내는 요청과 같은 길(그 세션의 모델 공급자)뿐이다. 받기·붙이기 모두 기본 켬이고 PC 설정 › 폰 연결 › 음성 대화 기록에서 끈다.
  폰의 `chat`·`turn` 말풍선·문서에서는 붙인 블록을 뗀다(그 노트에 저장한 블록과 바이트까지 같을 때만 — 흉내 낸 블록은 그대로 보인다). 폰 응답 모양은 그대로다.
- **지우기**: 노트 하나(PC 카드) · 세션 지우기와 함께(PC "기록에서 지우기" · /clear 정리 · 폰 `manage delete`) · PC 설정의 "저장된 음성 대화 모두 지우기". 받아쓰기 파일도 함께 지운다.

### 4-8. 구독 사용량 보기 (0.14.0, caps `usage1`) — 읽기 전용, 숫자만

PC 가 이 PC 의 파일에서 읽은 Claude(Claude Code 구독)·Codex(ChatGPT 구독)의 **5시간 창·주간 창** 사용률과 초기화 시각을 폰에 보인다(`src-tauri/src/usage.rs` 읽기 · `relay/usage_rpc.rs` 응답).
PC 는 사용량을 묻는 네트워크 요청을 하지 않고 로그인 토큰·대화 글을 읽지 않는다 — Claude 는 Claude Code 가 상태줄 명령에 넘기는 `rate_limits`(사용자가 상태줄에 `ai-inbox usage-tap` 을 이은 경우)와
Claude Code 가 `/usage` 때 남기는 값, Codex 는 대화 기록의 `token_count` 이벤트에서 읽는다. 값은 그 도구를 마지막으로 쓴 때의 것이다.

- **`hello.p.caps` 에 `usage1` 을 실은 통로에서만** 받는다 — 없으면 예전 PC 와 같은 `unknown_method`(통로는 닫지 않는다). PC 는 그 클라이언트의 `hello.r.caps` 에
  **PC 설정 "사용량 표시" ∧ "폰에도 보이기"가 켜져 있을 때만**(둘 다 기본 켬) `usage1` 을 되돌려 싣는다. 기기 권한(답·관리·예약)은 보지 않는다 — 연결된 기기면 볼 수 있다.
- `p` 는 `{}`(또는 없음). 모르는 칸은 무시한다. 객체가 아니거나 1 KiB 를 넘으면 `bad_request`. 연결 뒤 PC 에서 끄면 `rejected` + 최상위 `reason_code: "usage_off"`.
- 읽기 전용 — 재전송 기억(`xid1`)에 넣지 않고 바뀜 알림(`changed`)도 보내지 않는다. 폰은 화면을 열 때·당겨 새로 고칠 때 부른다(1분에 몇 번이면 충분하다).

```jsonc
// usage_get r
{ "now": "2026-10-10T03:00:00.000Z",          // PC 시각(UTC) — 폰 시계와 어긋나면 이것으로 남은 시간을 센다
  "tools": [                                   // 늘 claude, codex 두 개 · 이 순서
    { "tool": "claude",
      "src": "statusline",                     // statusline | usage_cache | rollout | null(값 없음)
      "plan": null,                            // Codex 만(plan_type 예 "plus") — Claude 는 null
      "five_hour": { "used": 23.0,             // 사용률(%) 0~100, 소수 한 자리 — 남은 비율은 100 − used
                     "resets_at": "2026-10-10T05:20:00.000Z",   // 초기화 시각(UTC) · 모르면 null
                     "at": "2026-10-10T02:48:00.000Z",          // 관측 시각 — "N분 전 기준"
                     "reset": false,           // 초기화 시각이 지났다 = 그 뒤 사용분은 모름(다음 사용 때 갱신)
                     "minutes": 300 },         // 창 길이(분)
      "weekly": { "used": 81.0, "resets_at": "2026-10-11T18:00:00.000Z", "at": "2026-10-10T02:48:00.000Z", "reset": false, "minutes": 10080 } },
    { "tool": "codex", "src": null, "plan": null, "five_hour": null, "weekly": null }   // 값이 없으면 창은 null
  ] }
```

- 창이 `null` 이면 그 도구의 그 창 값을 PC 가 갖고 있지 않다(그 도구를 안 씀 · API 키 로그인 · Claude 상태줄 미연결 · **그 플랜에 그 한도가 없음**). `reset:true` 면 `used` 는 초기화 전 마지막 값이다.
- **창은 도구가 보고할 때만 온다.** 5시간 한도가 없는 플랜(2026-11 기준 Claude Ultra 검증 계정 · Codex Pro)은 `five_hour` 가 늘 `null` 이고 `weekly` 만 온다. PC 는 끝난 창(초기화 시각이 지남)을
  더 새 관측이 다시 보고하지 않으면 지운다 — 그 창은 `reset:true` 로 남지 않고 `null` 이 된다(다시 보고되면 바로 다시 온다). 응답 모양·필드는 그대로다.
- 폰은 `null` 인 창을 그리지 않는다(빈 칸·`0%`·`—` 로 자리를 두지 않는다 — 창이 하나면 그 줄을 그 창이 다 쓴다). 창 이름은 `minutes` 로 붙인다(300 = 5시간 · 10080 = 주간 · 그 밖은 길이대로).
- 같은 한도를 쓰는 웹·다른 기기 사용분은 반영되지 않는다 — 폰은 관측 시각을 함께 보여야 한다.

### 4-9. 이미지 위임 허용·거부 (0.14.0, caps `imgreq1`) — 판정은 PC 의 허용 창과 같은 함수

Claude Code 세션이 MCP 도구 `delegate_image` 로 부탁한 이미지(`src-tauri/src/image_job.rs` — `SECURITY.md` "이미지 위임")를 PC 의 허용 창뿐 아니라 폰에서도 허용·거부한다(`relay/img_rpc.rs`).
요청·상태는 PC 의 데이터 폴더에만 있고 폰은 보고 답만 한다. **PC 와 폰 중 먼저 답한 쪽만 적용된다** — 같은 상태 파일을 잠금 안에서 `pending` 인지 다시 보고 바꾸므로 늦은 쪽은 `img_closed`.

- **`hello.p.caps` 에 `imgreq1` 을 실은 통로에서만** 받는다 — 없으면 예전과 같은 `unknown_method`(통로는 닫지 않는다). PC 는 그 클라이언트의 `hello.r.caps` 에
  **PC 설정 "폰에서도 허용·거부 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한을 지금 쓸 수 있을 때**(§7 — 저장값 · 종류 확정 · 보류 아님 · 실효 단계 `manage`) 만 `imgreq1` 을 되돌려 싣는다.
  폰은 응답 caps 에 `imgreq1` 이 있을 때만 이 화면을 보인다. 요청마다 같은 판정을 다시 한다(인사 뒤에 낮추면 `no_permission`, 끄면 `img_off`).
- PC 가 바뀜 알림 `{"ev":"changed"}` 를 보낸다 — 새 요청 · PC·다른 기기의 허용·거부 · 만료(30분) · 꺼짐. 폰은 이 화면이 떠 있으면 `img_requests` 를 다시 부른다.
- `img_requests` 는 읽기(재전송 기억 안 함). `p` 는 `{}`, 모르는 칸은 무시, 객체가 아니거나 1 KiB 를 넘으면 `bad_request`.
- `img_decide` 는 쓰기 — 봉투에 `x`(`xid1`)를 실으면 응답을 잃고 다시 보낸 같은 요청이 처음 성공을 돌려받는다. `allow:true` 는 `digest` 가 반드시 있어야 하고,
  폰은 **자기가 화면에 그린 칸으로** 계산한다: `digest = SHA-256(UTF-8("imgreq1\n" ‖ id ‖ "\n" ‖ size ‖ "\n" ‖ out_name ‖ "\n" ‖ prompt))` 소문자 16진 64자
  (예: `id=0123456789abcdef` · `size=1024x1024` · `out_name=hero` · `prompt="오크색 노트북 일러스트, 글자 없음\n둘째 줄"` → `070d230c4531d693c77c3db2bf61874cfcfeb568d0b45e91a383039d0d6327f4`).
  `allow:false` 는 `digest` 를 보지 않는다 — **거부는 자격 있는 기기면 늘 된다**.
- 검사 순서: 크기 → 기기마다 10초 20건(`busy`) → 형식(`bad_request` — `msg` 는 칸 이름) → 설정 → 기기 자격 → 요청 → (허용만) 멈춤 · 세션 막기 · digest · 과금 게이트.
  거절은 `rejected` + 오류 프레임 최상위 `reason_code`:

| `reason_code` | 뜻 | 폰 |
|---|---|---|
| `img_off` | PC 설정에서 폰 허용을 껐다 | 화면을 닫는다 |
| `no_permission` | 이 기기의 기기 관리 권한을 지금 쓸 수 없다(낮춤·종류 미확정·보류) | 화면을 닫는다 |
| `not_found` | 그런 요청이 없다 | 목록을 다시 받는다 |
| `img_closed` | 이미 처리됨(PC·다른 기기가 먼저 답함 · 꺼서 닫힘) — 누가 했는지는 목록 `recent` | 카드를 닫는다 |
| `img_expired` | 30분이 지났다 | 카드를 닫는다 |
| `img_digest` | 폰이 본 칸과 PC 의 요청이 다르다 | 목록을 다시 받는다 |
| `img_gate` | 허용을 막는 까닭(과금 게이트 · 꺼 둠 · 오늘 상한) — `msg` 가 PC 의 문구 | 허용만 막고 거부는 둔다 |
| `paused` | PC 의 "폰 답 받기 멈춤" | 허용만 막는다 |
| `session_blocked` | 그 세션의 폰 답을 PC 에서 막아 둠 | 허용만 막는다 |

```jsonc
// img_requests r
{ "now": "2026-10-10T03:00:00.000Z",        // PC 시각(UTC)
  "enabled": true,                           // PC 의 이미지 위임 켜짐(꺼져 있으면 items 는 늘 비고 새 요청이 오지 않는다)
  "items": [                                 // 허용을 기다리는 요청 — 오래된 것부터, 최대 10(열린 요청 상한)
    { "id": "0123456789abcdef",              // 요청 ID(소문자 16진 16자, 1회용)
      "session": "작업 세션",                 // 부탁한 세션의 이름(40자까지) — 세션 ID 는 싣지 않는다
      "verified": true,                      // false = PC 가 세션을 프로세스로 확인하지 못함(PID 로만 찾음) — 경고로 보인다
      "prompt": "…",                         // 요청 글 전문(2,000자까지 · 줄바꿈·탭 포함 · 비밀 꼴은 PC 가 이미 거절)
      "size": "1024x1024",                   // auto · 1024x1024 · 1536x1024 · 1024x1536
      "out_name": "hero",                    // 결과 파일 이름(확장자 없음)
      "created_at": "…", "expires_at": "…",  // 만료 = 만든 때 + 30분
      "ttl_s": 1742,                         // 남은 초 — 폰 시계와 무관하게 이것으로 센다
      "billing": "ChatGPT 구독 사용량에서 차감됩니다 — …",   // PC 허용 창과 같은 과금 줄(그대로 보인다)
      "route": "Codex CLI 새 작업 · …",       // 실행 경로
      "privacy": "요청 글이 OpenAI(Codex)로 전송됩니다.",
      "gate": null,                          // 허용을 막는 까닭 {code: "off"|"daily"|"billing", msg} — 있으면 [허용]을 끄고 msg 를 보인다(거부는 된다)
      "digest": "…" } ],                     // PC 가 계산한 digest(폰 계산의 자기 점검용 — 그대로 되돌려 보내지 않는다)
  "recent": [                                // 최근 30분 안에 닫힌 요청(최근 것부터, 최대 20) — 글 없음
    { "id": "…", "state": "approved",        // approved · running · done · failed · denied · expired
      "by": "phone",                         // desktop · phone · null(만료·꺼짐)
      "mine": true,                          // 이 기기가 답했나
      "auto": true,                          // (선택) PC 의 "항상 허용"으로 허용 창 없이 허용됨 — 이때 by 는 "desktop". 아니면 칸이 없다
      "at": "…" } ],
  "auto_allow": {                            // (선택) PC 의 "항상 허용"이 켜져 있거나 멈춘 동안만 — 없으면 꺼짐. 읽기 전용(폰에서 켜거나 바꾸는 메서드는 없다)
    "scope": "session",                      // session(세션 하나) · all(모든 세션)
    "session": "작업 세션",                   // scope=session 일 때만 — 세션 이름(40자까지), 세션 ID 는 싣지 않는다
    "until": "…", "left_s": 3540,            // 끝 시각(1시간 · 8시간 · 오늘 자정 · 무기한 중 하나로 켠다) · 남은 초 — 무기한이면 until null · left_s 35996400(9999시간, 아래)
    "paused": null,                          // null · "burst"(5분 안 자동 처리가 8회를 넘으려 함) · "cap"(오늘 자동 상한에 닿음)
    "used_today": 2, "cap": 15,              // 오늘 자동 처리 수 · 자동 처리 하루 상한 — 무제한이면 하루 실행 상한(30)
    "forever": true, "unlimited": true, "rate_off": true,     // (0.14.0 가산 · 고른 때만 싣는다) 무기한 · 무제한 · 과속 방지 끔
    "screen_off": true, "unverified_in": true,                 // (가산 · 고른 때만) 개인정보 검사 끔 · 확인 안 된 세션 포함
    "daily_off": true, "open_off": true, "api_key": true } }   // (가산 · 고른 때만) 하루 실행 상한 없음 · 열린 요청 상한 없음 · API 키 과금 허용
// img_decide p
{ "id": "0123456789abcdef", "allow": true, "digest": "<64자>" }
// img_decide r
{ "id": "0123456789abcdef", "state": "approved" }   // 또는 "denied"
```

- 허용하면 PC 가 Codex 로 만들고 결과는 **부탁한 세션에만** 간다(PC 허용과 같다 — 폰에 이미지가 오지 않는다). 거부·만료는 세션에 "사용자가 거부했습니다"·만료 문구로 간다(어느 쪽이 거부했는지 세션은 모른다).
- 폰이 답하면 PC 에 OS 알림("이미지 요청을 폰에서 허용했습니다 — 기기 이름 · 세션")이 뜨고, 감사 기록 `image-jobs/audit.jsonl` 에 답한 곳(`by`)이 남는다(요청 글은 남기지 않는다).
- 푸시(§5): 새 요청이면 `k:"allow"`, 만료 5분 전이면 `k:"allow_long"` — `imgreq1` 을 알린 적 있는 자격 기기에만(옛 폰 앱에는 보내지 않는다).
- **항상 허용**(PC 설정 › 이미지 위임): 사용자가 **PC 화면에서** 경고를 읽고 확인 문구를 직접 입력해 켜면, 고른 범위(세션 하나 · 모든 세션)의 새 요청을 정한 기간(1시간 · 8시간 · 오늘 자정까지) ·
  자동 처리 하루 상한(5~30, 기본 15) · 1분 3회 안에서 허용 창 없이 허용한다(5분 안 8회를 넘으려 하면 멈춤). 켜 둔 상태는 PC 데이터 폴더에 서명해 저장돼 앱을 다시 켜도 이어진다(서명이 틀리면 꺼짐으로 시작).
  폰 rpc 에는 이것을 켜거나 바꾸는 메서드가 없다 — `img_requests` 의 `auto_allow` 로 상태만 본다. 자동 허용된 요청은 `items` 에 오르지 않고(허용 창이 없다) `recent` 에 `auto:true` 로 보인다.
  자동 허용 때는 푸시하지 않고, 멈춤 `k:"img_auto_pause"` · 기간 끝 `k:"img_auto_end"` 때만 같은 길(§5)로 보낸다. 멈춤·끝·끄기 때 시작 전이던 자동 허용 요청은 다시 허용 대기(`items`)로 돌아온다.
- **항상 허용의 무기한 · 무제한 · 과속 방지 끄기**(0.14.0 가산 — 사용자가 PC 켜기 창에서 고를 때만): `auto_allow` 에 `forever:true` · `unlimited:true` · `rate_off:true` 를 **고른 것만** 더 싣는다
  (고르지 않으면 예전 바이트 그대로). 이 칸을 모르는 폰을 위해 기존 칸은 유한한 값을 유지한다 — 무기한이면 `until` 은 null(가짜 날짜를 만들지 않음)이고
  `left_s` 는 35996400(9999시간): 0 을 실으면 옛 폰이 "0분 남음"으로 보여 꺼진 것처럼 읽히므로 더 오래 켜져 있다고 읽히는 쪽을 고른다(폰의 초 단위 시간 범위 안).
  무제한이면 `cap` 은 그 기능의 하루 실행 상한(이미지 30 · 작업 위임 20 — 자동 처리도 이를 넘지 못한다)이다. 새 폰은 세 칸을 보고 "무기한" · "무제한" · "과속 방지 꺼짐"으로 보이면 된다.
  무기한이면 `img_auto_end`, 무제한·과속 방지 끄기면 그 까닭의 `img_auto_pause` 가 나지 않는다(푸시 종류는 늘지 않는다).
- **더 푼 선택지 · 제한 풀기**(0.14.0 가산 — 사용자가 PC 에서 고를 때만): `auto_allow` 에 `screen_off:true`(개인정보 검사 끔) · `unverified_in:true`(확인 안 된 세션 포함) ·
  `daily_off:true`(하루 실행 상한 없음) · `open_off:true`(열린 요청 상한 없음) · `api_key:true`(API 키 과금 허용 — 구독 로그인이 아니어도 실행)를 **고른 것만** 더 싣는다(고르지 않으면 예전 바이트 그대로).
  모두 참/거짓 칸이라 옛 폰은 무시한다(숫자 칸 `cap`·`left_s`·`used_today` 는 위와 같은 유한한 정수 그대로 — 하루 실행 상한이 없으면 `used_today` 가 `cap` 을 넘을 수 있다). 새 폰은 칸마다 이름을 보이고,
  위 다섯과 무기한·무제한·과속 방지 끔이 모두 참이면 "제한 없음"으로 줄여 보이면 된다. 제한 풀기는 항상 허용이 꺼져 있어도 PC 에 적용되지만(허용 창의 하루 상한·열린 요청 상한·과금 게이트) 폰 목록에는
  항상 허용이 켜져 있을 때만 이 칸으로 보인다. 폰에서 켜거나 바꾸는 메서드는 없다. 폰 푸시("무기한으로 켜짐" 같은 켜짐·복원 알림)는 아직 없다 — PC OS 알림만.

### 4-10. 작업 위임 허용·거부 (0.14.0, caps `dlgreq1`) — 판정은 PC 의 허용 창과 같은 함수

한 세션이 MCP 도구 `delegate_task` 로 다른 쪽 AI(Claude Code → Codex · Codex → Claude)에 맡긴 일반 작업(`src-tauri/src/delegate_job.rs` — `SECURITY.md` "작업 위임")을
PC 의 허용 창뿐 아니라 폰에서도 허용·거부한다(`relay/dlg_rpc.rs`). §4-9 와 같은 틀이고, 다른 점만 적는다.

- **`hello.p.caps` 에 `dlgreq1` 을 실은 통로에서만** 받는다 — 없으면 `unknown_method`. PC 는 그 클라이언트의 `hello.r.caps` 에 **PC 설정 "작업 위임 폰에서도 허용·거부"(기본 켬) ∧ 그 기기의
  기기 관리 권한**(§4-9 와 같은 판정)일 때만 `dlgreq1` 을 되돌려 싣는다. 이미지 설정과 따로다. 알리지 않은 클라이언트의 응답 caps 는 예전 그대로.
- **쓰기 범위(`scope:"write"` — 결과를 파일로 받기: 위임받은 쪽이 결과 글에 쓴 파일 블록을 PC 가 결과 폴더에 만든다)는 폰에서 허용하지 못한다** — `allow:true` 면 `dlg_pc_only`, 거부는 된다.
  목록의 `pc_only:true` 로 미리 안다(폰은 [허용]을 보이지 않는다).
- `digest = SHA-256(UTF-8("dlgreq1\n" ‖ 칸마다 (<칸의 UTF-8 바이트 길이, 10진> ‖ ":" ‖ 칸 ‖ ",")))` 소문자 16진 64자 — 칸 순서는 id · from · to · kind · scope · effort ·
  limit_min(10진 글) · task · context · 첨부마다 path · sha256. 길이를 앞에 붙여 줄바꿈이 든 칸끼리 경계가 섞이지 않게 한다(§4-9 의 이미지 digest 와 다르다). 첨부는 내용 대신 PC 가 준 `sha256` 으로 들어간다.
  예: `id=0123456789abcdef` · `from=claude` · `to=codex` · `kind=review` · `scope=files` · `effort=medium` · `limit_min=10` · `task="검토해 줘\n둘째 줄"` · `context="자료"` ·
  첨부 `src/a.rs` + sha256 `a`×64 → `4ef5cf38156b411566903dd4f1c753f4a12cb30f0201b36891f828a64fcd1a66`.
  첨부 없음: `codex`→`claude` · `plan` · `text` · `low` · `3` · `task="계획"` · `context=""` → `bb47227552992a3d99568d5ccbe02b455b4b4832a8af3b5b6e1334b3c50db9ec`.
- 검사 순서는 §4-9 와 같고(크기 → 10초 20건 → 형식 → 설정 → 기기 자격 → 요청 → 허용만: 쓰기 범위 · 멈춤 · 세션 막기(Claude 요청만 — Codex 요청은 세션이 없다) · digest · 과금 게이트), 사유 코드만 다르다:
  `dlg_off`(설정 끔) · `no_permission` · `not_found` · `dlg_closed` · `dlg_expired` · `dlg_digest` · `dlg_gate`(과금 게이트 · 그 방향 꺼짐 · 오늘 상한 — `msg` 가 PC 문구) · `dlg_pc_only` · `paused` · `session_blocked`.
- 푸시(§5): 이미지와 같은 값 `k:"allow"` · `k:"allow_long"` 과 같은 길 — 받는 티켓은 `dlgreq1` 을 알린 적 있는 자격 기기만, 20초에 한 번 · 하루 30회(이미지와 따로 센다).
- 작업 항상 허용(PC 설정 › 작업 위임)은 폰에서 켜거나 바꿀 수 없다 — `auto_allow` 로 상태만 본다(이미지의 칸에 `files`(글+파일 첨부까지 켰나)가 더 있다 · 무기한·무제한·과속 방지 끄기·더 푼 선택지·제한 풀기 칸은 §4-9 와 같다).
  작업만의 가산 칸(고른 때만): `write_in:true`(쓰기 범위 포함) · `codex_in:true`(Codex 요청 포함) · `depth`(위임 깊이 — 1 이 아닐 때만 싣는 정수: 2 · 3 · **0 = 무제한**). 자동 허용 때는 푸시하지 않는다.
  위임받은 실행이 다시 낸 요청(깊이 2 이상)은 `items` 에 다른 요청과 같은 꼴로 오르고, `session` 이름에 "· 위임 N단계"가 붙으며 늘 "확인 안 됨"(`verified:false`)이다.

```jsonc
// dlg_requests r
{ "now": "…",
  "enabled": { "claude": true, "codex": false },   // PC 에서 켠 방향(Claude → Codex · Codex → Claude)
  "items": [
    { "id": "0123456789abcdef",
      "from": "claude", "to": "codex",            // 요청한 쪽 → 맡는 쪽
      "session": "작업 세션",                       // 요청 세션 이름(40자) — Codex 요청은 "Codex 세션(확인 안 됨) · <폴더 끝 이름>"
      "verified": true,                            // Codex 요청은 늘 false
      "kind": "review", "kind_label": "긴 검토",
      "scope": "files",                            // text · files · write
      "scope_note": "…",                           // 범위 설명(PC 허용 창과 같은 글)
      "effort": "medium", "limit_min": 10,
      "task": "…",                                 // 작업 글 전문(6,000자까지)
      "context": "…",                              // 자료 글 전문(24,000자까지 · 없으면 빈 글)
      "files": [ { "path": "src/a.rs", "bytes": 2048, "sha256": "…", "head": "…" } ],   // 첨부 — 내용은 앞 2,000자(+…)만
      "pii": null,                                 // 개인정보·경로·주소 꼴이 보인 곳(있으면 경고로 보인다)
      "policy": { "best": "codex", "for_caller": "delegate", "rule": "kind", "reasons": ["…"] },   // 분담 정책 추천(없으면 null)
      "pc_only": false,                            // true = 쓰기 범위 — 폰은 거부만
      "created_at": "…", "expires_at": "…", "ttl_s": 1742,
      "billing": "…", "route": "…", "privacy": "…",
      "gate": null,                                // {code: "off"|"daily"|"billing", msg}
      "digest": "…" } ],
  "recent": [ { "id": "…", "state": "approved", "from": "claude", "to": "codex", "kind": "review", "by": "phone", "mine": true, "auto": true, "at": "…" } ],
  "auto_allow": { "scope": "session", "files": false, "session": "작업 세션", "until": "…", "left_s": 3540, "paused": null, "used_today": 1, "cap": 5 } }
// dlg_decide p · r — §4-9 와 같은 모양
```

### 4-11. 허용 확인·질문 창 답하기 (0.14.0, caps `perm1`) — 답은 PC 카드와 같은 함수, 기본 켬(PC 에서 끌 수 있음)

Claude Code 의 허용 확인 창(도구 실행 허용)과 질문 도구(`AskUserQuestion`) 창을 PC 카드(`src-tauri/src/prompt.rs` — `SECURITY.md` "허용 확인·질문")뿐 아니라 폰에서도 답한다(`relay/perm_rpc.rs`).
요청은 허용 확인 훅(`ai-inbox permit`)이 PC 데이터 폴더에 쓴 요청 파일이고, 폰의 답은 PC 카드와 **같은 함수**(`prompt::answer_by`)가 같은 응답 파일로 훅에 넘긴다 — 새 전달 장치가 없다.
**PC 와 폰 중 먼저 답한 쪽만 적용된다**(대기열의 상태를 잠금 안에서 `waiting` 인지 다시 보고 한 번만 바꾼다 — 늦은 쪽은 `perm_closed`). 터미널에서 먼저 답해도 그 창은 닫힌다.

- **`hello.p.caps` 에 `perm1` 을 실은 통로에서만** 받는다 — 없으면 `unknown_method`. PC 는 그 클라이언트의 `hello.r.caps` 에 **PC 설정 "폰에서도 허용 확인 받기"(기본 켬 — 저장값 없을 때 · PC 에서 끌 수 있음) ∧ 그 기기의 기기 관리 권한**
  (§4-9 와 같은 판정 — 저장값 · 종류 확정 · 보류 아님 · 실효 단계 `manage`)일 때만 `perm1` 을 되돌려 싣는다. 이미지·작업 위임 설정과 따로다. 알리지 않은 클라이언트의 응답 caps 는 예전 그대로.
  요청마다 같은 판정을 다시 한다(인사 뒤에 낮추면 `no_permission`, 끄면 `perm_off`).
- PC 가 바뀜 알림 `{"ev":"changed"}` 를 보낸다 — 새 요청 · PC·폰·터미널의 답 · 대기 끝. 폰은 이 화면이 떠 있으면 `prompt_list` 를 다시 부른다.
- `prompt_list` 는 읽기(재전송 기억 안 함). `p` 는 `{}`. `prompt_decide` 는 쓰기 — 봉투에 `x`(`xid1`)를 실으면 응답을 잃고 다시 보낸 같은 요청이 처음 성공을 돌려받는다. `p` 는 128 KiB 까지.
- 결정: `allow`·`deny` 는 허용 확인(`kind:"allow"`)에만, `answer` 는 질문(`kind:"choice"`)에만, `decline`(답하지 않겠습니다 — Claude Code 에 거부와 고정 문구로 전달)은 둘 다. 어긋나면 `bad_request`(`msg` = `decision`).
  `answers` = 질문마다 `{index, choice:[선택지 번호…], other?}`(0부터 · 질문 순서 = 인자 원문의 `questions` 순서) — 모든 질문에 하나씩, 한 개 고름은 선택지 하나 또는 `other` 만,
  여러 개 고름은 선택지 여럿 + `other` 선택. 직접 입력만이면 `{"index": i, "choice": [], "other": "…"}`. `other` 는 2,000자까지·제어 문자 금지(줄바꿈·탭은 됨). 답의 글(질문 문구·선택지 값)은 PC 가 원문에서 꺼낸다(폰이 보낸 글이 아니라 번호로).
  폰은 `phone_ok` 칸이 없으면 거짓으로(허용·답 안 보임), `hook` 칸이 없으면 참으로 본다.
- `allow`·`answer` 는 `digest` 가 반드시 있어야 하고, 폰은 **자기가 화면에 그린 칸으로** 계산한다:
  `digest = SHA-256(UTF-8("perm1\n" ‖ 칸마다 (<칸의 UTF-8 바이트 길이, 10진> ‖ ":" ‖ 칸 ‖ ",")))` 소문자 16진 64자 — 칸 순서는 `id` · `kind` · `tool` · `cwd` · `args`(받은 글 그대로 — 숨은 글자를 드러내기 전 값).
  예: `id=0123456789abcdef0123456789abcdef` · `kind=allow` · `tool=Bash` · `cwd=/Users/me/proj` · `args={"command":"rm -rf build","description":"빌드 폴더 정리"}` → `d489f90a56801aeed0ee2ba3749805a123e8992deb53ed90479e7aa6dccc03f3`.
  질문: `id=fedcba9876543210fedcba9876543210` · `kind=choice` · `tool=AskUserQuestion` · `cwd=/tmp/작업` · `args={"questions":[{"question":"어느 색?","header":"색","multiSelect":false,"options":[{"label":"빨강"},{"label":"파랑","description":"차분한 색"}]}]}` → `5735e7911b9ac99ac3d5cf14845a1abb67973e41e9dfbe7d95e2bfdeef808891`.
  `deny`·`decline` 은 `digest` 를 보지 않는다 — **거부는 자격 있는 기기면 늘 된다**(실행되지 않는 쪽).
- **폰에서 허용·답할 수 없는 요청**(`phone_ok:false` — 거부·답하지 않겠습니다만): 인자를 읽을 수 없음(중복 키 · 깊이 · 범위 밖 수 — PC 카드도 [허용]이 없다) · 인자 원문이 64 KiB 를 넘어 앞부분만 보냄(`args_cut`).
  위험 등급 C(위험 패턴 · 민감 경로 · MCP · 모르는 도구)는 폰에서도 허용할 수 있다 — 폰은 경고(`warn`)를 눈에 띄게 보이고 한 번 더 확인을 받는다. 숨은 글자는 `warn` 에 코드 포인트와 수를 적고 폰 화면이 `⟨U+…⟩` 로 드러낸다.
- 검사 순서: 크기 → 기기마다 10초 20건(`busy`) → 형식(`bad_request` — `msg` 는 칸 이름) → 설정 → 기기 자격 → 요청 → (허용·답만) 멈춤 · 세션 막기 · `phone_ok` · digest → 답 검사. 거절은 `rejected` + 오류 프레임 최상위 `reason_code`:

| `reason_code` | 뜻 | 폰 |
|---|---|---|
| `perm_off` | PC 설정에서 폰 허용 확인을 꺼 둠(기본은 켬) | 화면을 닫는다 |
| `no_permission` | 이 기기의 기기 관리 권한을 지금 쓸 수 없다 | 화면을 닫는다 |
| `not_found` | 그런 요청이 없다 | 목록을 다시 받는다 |
| `perm_closed` | 이미 처리됨(PC·다른 기기·터미널이 먼저) | 카드를 닫는다 |
| `perm_expired` | 대기 시간이 끝나(또는 훅이 끝나) 터미널로 넘어감 | 카드를 닫는다 |
| `perm_digest` | 폰이 본 원문과 PC 의 요청이 다르다 | 목록을 다시 받는다 |
| `perm_pc_only` | 폰에서 허용·답할 수 없는 요청(`phone_ok:false`) | 허용·답만 막고 거부는 둔다 |
| `perm_answer` | 답이 질문과 맞지 않는다 — `msg` 가 PC 문구 | `msg` 를 보이고 고치게 한다 |
| `paused` | PC 의 "폰 답 받기 멈춤" | 허용·답만 막는다 |
| `session_blocked` | 그 세션의 폰 답을 PC 에서 막아 둠 | 허용·답만 막는다 |
| `perm_always` | (perm2 통로만 — §4-11-1) "항상 허용"을 적용할 수 없음(설정 끔 · 이 폰의 범위 밖 · 선택지 없음) | `msg` 를 보이고 그 요청의 항상 허용만 숨긴다 |
| `perm_mode` | (`ctl1` 통로에서만) [허용하고 모드 바꾸기]를 할 수 없음 — PC 설정 "폰에서 세션 설정 바꾸기 받기" 끔 · 기기 자격(§4-13-2) | `msg` 를 보이고 허용·거부는 그대로 |

```jsonc
// prompt_list r
{ "now": "2026-10-11T03:00:00.000Z",
  "hook": true,                              // PC 에 허용 확인 훅이 지금 앱으로 걸려 있나(false = 창이 앱·폰으로 오지 않는다)
  "items": [                                 // 답을 기다리는 창 — 오래된 것부터, 최대 20
    { "id": "<소문자 16진 32자>", "sid": "<세션 id>", "session": "작업 세션",   // 세션 이름 40자까지
      "kind": "allow",                       // allow · choice
      "tool": "Bash",
      "args": "{\"command\":\"rm -rf build\"}",   // 인자 원문 JSON 글(훅이 받은 바이트 그대로) — 64 KiB 넘으면 앞부분 + "args_cut": true
      "cwd": "/Users/me/proj", "mode": "bypassPermissions",
      "grade": "C",                          // A 읽기 · B 편집·실행 · C 위험할 수 있음(질문은 A)
      "warn": ["rm -r/-f — 파일 지우기"],     // PC 가 지은 경고(그대로 보인다)
      "agent_type": "general-purpose",       // (하위 에이전트 요청일 때만)
      "phone_ok": true,
      "created_at": "…", "expires_at": "…", "ttl_s": 43170,   // 남은 초 — 폰 시계와 무관하게 이것으로 센다
      "digest": "…" } ],                     // PC 가 계산한 digest(폰 계산의 자기 점검용 — 그대로 되돌려 보내지 않는다)
  "recent": [ { "id": "…", "sid": "…", "kind": "allow", "tool": "Bash",
      "state": "answered",                   // answered · cancelled · expired · elsewhere(터미널 먼저) · gone(세션 끝)
      "decision": "allow",                   // allow · deny · decline · answer · pass · null
      "by": "phone", "mine": true, "at": "…" } ],   // 최근 30분 안에 닫힌 것(최근 것부터, 최대 20) — 인자 없음
  "terminal": [                              // 앱·폰이 답할 수 없는, 터미널에 떠 있는 창 — 안내만(최대 10)
    { "sid": "…", "session": "…", "what": "다른 세션이 보낸 메시지 승인", "cause": "peer_msg",
      "note": "이 창은 PC 화면에서 직접 눌러야 합니다", "since": "…" } ] }
// prompt_decide p
{ "id": "…", "decision": "answer", "digest": "<64자>", "answers": [ { "index": 0, "choice": [1] } ] }
// prompt_decide r
{ "id": "…", "state": "answered" }
```

- `terminal[].cause`: `cu_access`(Computer Use 앱 허용) · `peer_msg`(다른 세션이 보낸 메시지 승인) · `usage`(사용량 동의) · `dialog`(그 밖의 대화 상자) — 이 넷은 **허용 확인 훅이 불리지 않는 창**이라 앱·폰이 답할 길이 없다
  (Claude Code 의 안전 설계 — 우회하지 않는다). 그 밖(`plan` · `ask_shape` · `no_hook` · `expired` · `passed` · `no_request` · `unknown`)은 앱이 받을 수 있는 종류인데 이번엔 받지 못한 창이다(`note` = "PC 의 터미널에서 답하세요").
- 대기 시간(PC 설정 — 폰은 `ttl_s` 를 따른다): 본 대화의 요청은 권한 모드와 상관없이 긴 대기(기본 12시간). 하위 에이전트도 기본은 같은 긴 대기 —
  PC 설정 "터미널 창을 먼저 띄우기"(`setting.prompt_agent_terminal`)를 고른 경우에만 백그라운드 하위 에이전트가 짧은 대기(기본 30초, 자리 비움이면 30분). `--bg`·데몬 세션은 30초.
  이 계약의 칸·바이트는 바뀌지 않는다(대기 시간은 `expires_at`·`ttl_s` 값으로만 보인다). 백그라운드 하위 에이전트는 기다리는 동안 PC 터미널에 창이 없다 — 폰 카드는 `agent_type` 으로
  하위 에이전트임을 보일 수 있다.
- 폰이 답하면 PC 에 OS 알림("허용 확인을 폰에서 답했습니다 — 기기 이름 · 결정")이 뜨고 카드에 "폰에서 답함"이 남는다. 진단 기록에는 메서드·결정만(요청 ID·인자·답·digest 없음).
- 푸시(§5): 새 요청 `k:"allow"` · 재알림(15분 · 1시간 · 그 뒤 3시간마다 — PC 알림과 같은 때, 본 대화의 manual 모드 요청은 처음 한 번만 · 하위 에이전트 요청은 모드와 상관없이) `k:"allow_long"` — 이미지와 같은 서버 값·같은 길,
  받는 티켓은 `perm1` 을 알린 적 있는 자격 기기만, 20초에 한 번 · 하루 30회(이미지·작업 위임과 따로 센다). 서버에 새 값이 필요 없다. 명령·질문 글은 푸시에 싣지 않는다.

#### 4-11-1. 가산 — "항상 허용" 선택지 (0.14.0, caps `perm2`) — Claude Code 의 제안을 그대로, 폰은 고르기만

터미널 확인 창의 "Yes, and don't ask again …" 줄(Claude Code 가 PermissionRequest 훅 입력 `permission_suggestions` 로 주는 갱신 목록)을 폰에서도 고른다(`src-tauri/src/prompt_always.rs` · `relay/perm_rpc.rs`).
PC 는 규칙을 짓지 않는다 — 폰이 보내는 것은 digest 뿐이고, 허용 확인 훅이 **자기가 받은 제안 바이트를 그대로** Claude Code 에 돌려준다(`SECURITY.md` "항상 허용").
터미널의 "Yes, and switch to auto mode" 줄은 제안 목록이 아니라 터미널 화면만의 선택지라 오지 않는다.

- **새 caps 이름을 쓰는 까닭**: 옛 PC 는 `prompt_decide` 의 모르는 칸을 무시하므로 `always` 가 조용히 한 번 허용으로 바뀐다 — 폰이 PC 가 아는지를 응답 caps 로 알아야 하고,
  PC 가 기기마다 범위를 caps 로도 거둘 수 있어야 한다. `perm1` 만 알린 폰의 `prompt_list`·`prompt_decide` 응답은 바이트 그대로다.
- 폰은 `hello.p.caps` 에 `perm1` 과 함께 `perm2` 를 싣는다. PC 는 응답 caps 에 **`perm1` 자격 ∧ PC 설정 "권한 창의 '항상 허용' 선택지 보이기"(기본 켬 — 저장값 없을 때) ∧ 그 폰의 범위가 끔이 아님**일 때만
  `perm2` 를 되돌린다. 폰은 응답 caps 에 `perm2` 가 있을 때만 아래를 보이고 보낸다. 판정은 요청마다 다시 한다.
- **폰의 범위**(PC 설정 화면에서 폰마다 — 폰에는 바꾸는 길이 없다): 0 끔 · 1 이 세션 동안만 · 2 설정에 저장·모드 바꾸기까지 · 3 모두(**저장값이 없을 때의 기본** —
  사용자가 고른 값은 그대로). 각 요청의 `need`: `session`(모든 항목이 이 세션 동안만인 좁은 규칙·폴더) — 범위 1 이상 · `persist`(설정 파일에 저장되는 규칙·폴더 또는
  이 세션의 acceptEdits·plan·default 모드 바꾸기) — 범위 2 이상 · `pc`(넓은 단계 — 넓은 규칙: 도구 전체 · 와일드카드만 · 홈·루트 또는 그 바로 아래 폴더 · 여러 도메인 · MCP 서버 전체 /
  auto·bypassPermissions·dontAsk 모드 / 저장되는 모드 바꾸기 / `cliArg` / 위험 등급 C 요청) — 범위 3. 값 이름 `pc` 는 예전("PC 에서만") 그대로 둔다(옛 폰이 모르는 값으로 통째로 버리지 않게).
  넓은 단계의 항목마다 `warn` 에 경고 한 줄(그 뒤로 묻지 않고 실행·거부되는 것 — 사실만)이 붙는다.
- `prompt_list` 의 `items[]` 에 (perm2 통로 · 그 요청에 선택지가 있을 때만) `always` 가 붙는다 — 선택지는 PC 카드와 같은 판정(설정 켬 · 허용 확인 · 인자 읽힘 · 숨은 글자 없음 ·
  제안이 좁은 꼴 — `addRules`·`addDirectories`·`setMode` 셋과 알려진 칸·값만 · 위험 등급 C 는 `need:"pc"` + 맨 앞 경고)이고, 폰의 `phone_ok`(perm1)가 거짓이면 없다. `recent[]` 에는 (perm2 통로만) 항상 허용으로 답한 것에 `"always": true`.
- `prompt_decide` 에 `always`(perm2 digest, 소문자 16진 64자)를 실으면 "허용 + 제안 적용" — `decision` 은 `allow` 만, 기존 `digest`(perm1)도 함께. perm2 통로가 아니거나 다른 결정과 함께면
  `bad_request`(`msg` = `always`). 거절 사유 `perm_always`(설정 끔 · 이 폰의 범위 밖 · 이 요청에 선택지 없음 — `msg` 는 PC 문구): 폰은 `msg` 를 보이고 그 요청의 항상 허용만 숨긴다
  (허용·거부는 그대로). 폰이 그린 제안 원문이 PC 와 다르면 `perm_digest`. 검사 순서는 §4-11 의 허용 검사 뒤에 → 설정·범위 → 선택지 → perm2 digest.
- perm2 digest — §4-11 과 같은 방식에 머리와 칸 하나만 다르다: `SHA-256(UTF-8("perm2\n" ‖ 칸마다 (<칸의 UTF-8 바이트 길이, 10진> ‖ ":" ‖ 칸 ‖ ",")))` — 칸 순서 `id` · `kind` · `tool` · `cwd` · `args` · `sugg`
  (`always.sugg` 받은 글 그대로). 예: `id=0123456789abcdef0123456789abcdef` · `kind=allow` · `tool=Bash` · `cwd=/Users/me/proj` · `args={"command":"mkdir -p out && cp a.txt out/","description":"copy"}` ·
  `sugg=[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]`
  → `31a91b735e78b7f9e39ba798c948e3ce75d26ec322d2f1a413b743c4215874d3`(같은 칸의 perm1 = `873b61015079d097dc39f981caae153621966ccd2e740cf2891bcd13d4c0fb3e`).
  한글 예: `id=fedcba9876543210fedcba9876543210` · `kind=allow` · `tool=Bash` · `cwd=/tmp/작업` · `args={"command":"touch 메모.txt"}` ·
  `sugg=[{"type":"addDirectories","directories":["/tmp/작업"],"destination":"session"},{"type":"setMode","mode":"acceptEdits","destination":"session"}]` → `a9a63ad2776654153d0e17deb084d49d88c4a4bbf2f60b1fdf4901f4b1d6a332`.
- 폰 화면: `phone_ok` 이면 [항상 허용…] 하나 — 항목마다 규칙 글(원문 그대로)·폴더·모드와 저장 위치를 보이고, `confirm` 이 `strong` 이면 `sugg` 원문 전체를 보인 뒤 3초가 지나야 확인을 누른다(3초는 폰 화면의 통제 — PC 는 강제하지 않는다).
  `phone_ok:false` 면 단추 없이 `why` 를 보인다. 폰은 `phone_ok` 가 없으면 거짓, `confirm` 이 없거나 모르는 값이면 `strong` 으로 본다. 모르는 `type`·`dest`·`mode` 가 있으면 `always` 를 통째로 무시한다.
- **가산 `scope`(0.14.0)** — 이 폰의 지금 범위(정수 0~3). 이 칸을 아는 폰은 `scope:3` 이면 `need:"pc"` 도 `phone_ok` 를 따르고(아니면 예전처럼 늘 고를 수 없음으로 본다),
  `phone_ok:false` 의 안내를 범위에 맞춰 자기 언어로 그린다(`persist` 면 "범위를 넓히면", `pc` 면 "범위를 '모두'로 두면" — 이때 한국어 `why` 는 덧붙이지 않아도 된다).
  칸이 없거나 0~3 밖이면 없는 것으로 본다(옛 PC). 이 칸을 모르는 옛 폰은 `need:"pc"` 를 계속 "PC 에서만"으로 그린다 — 응답의 다른 칸·바이트는 그대로다.
- PC 는 폰이 답하면 OS 알림에 "항상 허용(Claude Code 의 제안 적용)"을 적고, DB `prompt.always` 에 꼴만(digest 앞 16자 · 항목 수 · `종류@저장 위치` — 규칙 글·경로 없음) 남긴다. 진단 기록은 `prompt_decide allow+always`.

```jsonc
// prompt_list r — items[] 하나(perm2 통로)
{ "id": "…", "kind": "allow", "tool": "Bash", "args": "{\"command\":\"mkdir -p out && cp a.txt out/\"}", "…": "…(§4-11 그대로)",
  "always": {
    "sugg": "[{\"type\":\"addRules\",…}]",          // Claude Code 가 준 제안 원문 JSON 글(훅이 받은 바이트 그대로)
    "entries": [                                      // 표시용 — 폰은 자기 언어로 그린다
      { "type": "addRules", "behavior": "allow", "dest": "localSettings", "rules": ["Bash(mkdir -p out)", "Bash(cp a.txt out/)"], "broad": false },
      { "type": "addDirectories", "dest": "session", "dirs": ["/Users/me/proj"], "broad": false },
      { "type": "setMode", "dest": "session", "mode": "acceptEdits" } ],
    "need": "persist",                                // session · persist · pc(넓은 단계 — 범위 3)
    "phone_ok": false,                                // 이 폰이 지금 고를 수 있나(범위)
    "confirm": "strong",                              // normal · strong(원문 전체 + 3초)
    "scope": 1,                                       // (가산) 이 폰의 지금 범위 0~3 — 저장값이 없으면 3
    "warn": ["…"],                                    // (있을 때만) PC 경고 — 그대로 보인다
    "why": "설정 파일에 저장하거나 모드를 바꾸는 선택지 — 이 폰의 범위('이 세션 동안만')로는 …" } } // (phone_ok:false 일 때) 까닭
// prompt_decide p
{ "id": "…", "decision": "allow", "digest": "<perm1 64자>", "always": "<perm2 64자>" }
```

### 4-12. 세션 명령 — 대화 압축·비우기 (0.14.0, caps `cmd1`) — 실행은 PC 의 고정 명령, 비우기도 기본 켬(PC 에서 끌 수 있음)

Claude Code 의 `/compact`(대화 압축)·`/clear`(대화 비우기)를 PC 화면의 세션 메뉴와 폰에서 시작한다(`src-tauri/src/slash.rs` · `relay/cmd_rpc.rs`).
**PC 는 폰이 보낸 글을 명령으로 쓰지 않는다** — `cmd` 는 이름표(`compact`·`clear`)이고 PC 가 고정 인자 `claude -p [--permission-mode <모드>] [--model <모델>] --resume <sid> --output-format stream-json --verbose /compact`(또는 `/clear`)를 만든다(권한 모드·모델은 PC 설정 "CLI 설정 따르기" — 기본은 붙이지 않음).
실측(Claude Code 2.1.296): 이 길(비대화 `-p --resume`)에서는 두 명령이 실제 명령으로 처리된다(압축 = 같은 세션 ID 에 `compact_boundary` · 비우기 = 옛 세션 `SessionEnd(reason=clear)` 뒤 새 세션 ID, 모델 호출 0).
**실행 중인 터미널 세션에는 할 수 없다** — 앱이 세션에 말을 넣는 길(대기 훅·채널)은 글을 모델에게 넘길 뿐 명령으로 처리되지 않고(실측: 모델이 "직접 입력해 주세요"라고 답하며 구독 사용량만 쓴다),
터미널에 글자를 쳐 넣는 길은 만들지 않는다. 그런 세션은 `where:"terminal"` 로 알리고 "터미널에서 직접 입력" 안내만 한다.

- **`hello.p.caps` 에 `cmd1` 을 실은 통로에서만** 받는다 — 없으면 `unknown_method`. PC 는 그 클라이언트의 `hello.r.caps` 에 **PC 설정 "폰에서 대화 압축·비우기 받기"(`setting.cmd_phone`, 기본 켬) ∧ 그 기기의 기기 관리 권한**
  (§4-9 와 같은 판정 — 저장값 · 종류 확정 · 보류 아님 · 실효 단계 `manage`)일 때만 `cmd1` 을 되돌려 싣는다. 폰은 응답 caps 에 `cmd1` 이 있을 때만 세션 메뉴·`/` 목록을 보인다.
  요청마다 같은 판정을 다시 한다(인사 뒤에 낮추면 `no_permission`, 끄면 `cmd_off`). **비우기는 따로 PC 설정 "폰에서 대화 비우기(/clear)도 받기"(`setting.cmd_phone_clear`, 기본 켬 — 저장값 없을 때 · PC 에서 끌 수 있음)** 도 켜져 있어야 한다.
- `cmd_list` 는 읽기(재전송 기억 안 함). `cmd_run` 은 쓰기 — 봉투에 `x`(`xid1`)를 실으면 응답을 잃고 다시 보낸 같은 요청이 처음 성공을 돌려받는다(두 번 돌지 않는다). `p` 는 4 KiB 까지.
- `cmd_run` 의 `digest` 는 반드시 있어야 하고, 폰은 **자기가 화면에 그린 칸으로** 계산한다:
  `digest = SHA-256(UTF-8("cmd1\n" ‖ 칸마다 (<칸의 UTF-8 바이트 길이, 10진> ‖ ":" ‖ 칸 ‖ ",")))` 소문자 16진 64자 — 칸 순서는 `sid` · `cmd` · `last`(`cmd_list` 가 준 그 세션의 마지막 요청 id 글 — 없으면 빈 글).
  예: `sid=11111111-2222-4333-8444-555555555555` · `cmd=compact` · `last=42` → `05de38697790ef1203f0b5751bc6c8fb21c5e035d7afad89af9fc1aada5e866e`,
  `cmd=clear` · `last=`(빈 글) → `a4b448b3c17c3c31256d93f5e4c883e3e7701c50cc43c4268ae7c5ed4edff2a1`.
  폰이 목록을 받은 뒤 그 세션에 새 요청이 생겼으면 `cmd_stale` — 폰이 보지 못한 대화를 비우거나 압축하지 않게 한다.
- 검사 순서: 크기 → 기기마다 10초 20건(`busy`) → 형식(`bad_request` — `msg` 는 칸 이름) → 설정 "압축·비우기 받기"(`cmd_off`) → 기기 자격(`no_permission`) → (`cmd_run` 만) 형식(`cmd`·`digest`) → 비우기 설정(`cmd_off`) →
  세션(`not_found`) → (`cmd_run` 만) 멈춤 · 세션 막기 · Codex · 세션 상태(터미널 · 일하는 중 · 이미 도는 중 · 전달 대기 · 작업 폴더 없음) · digest · 횟수. 거절은 `rejected` + 오류 프레임 최상위 `reason_code`:

| `reason_code` | 뜻 | 폰 |
|---|---|---|
| `cmd_off` | PC 설정에서 폰의 세션 명령(또는 비우기만)을 꺼 둠 | `cmd_list` 면 화면을 닫고, `cmd_run` 이면 그 명령만 막는다 |
| `no_permission` | 이 기기의 기기 관리 권한을 지금 쓸 수 없다 | 화면을 닫는다 |
| `not_found` | 그런 세션이 없다(지움·보관함) | 화면을 닫는다 |
| `cmd_codex` | Codex 세션 — 아직 지원하지 않는다 | 안내만 |
| `cmd_terminal` | 터미널에서 실행 중인 세션 — 터미널에서 직접 입력해야 한다 | 안내만 |
| `cmd_busy` | 세션이 일하는 중 · 권한 승인 대기 · 백그라운드 셸이 도는 중 | 끝난 뒤 다시 |
| `cmd_running` | 이 세션에 세션 명령이 이미 도는 중 | 상태를 보인다 |
| `cmd_pending` | 그 세션에 아직 넣지 못한 말(전달 대기)이 있다 — 비우기만 | 보낸 말이 처리된 뒤 다시 |
| `cmd_nofolder` | 세션의 작업 폴더가 없다 | 안내만 |
| `cmd_stale` | 폰이 본 뒤 그 세션에 새 요청이 생겼다 | 목록을 다시 받는다 |
| `cmd_limit` | 같은 세션에 방금(2분 안) 끝난 명령이 있다 · 폰의 오늘 횟수(20회)를 다 썼다 — `msg` 가 PC 문구 | `msg` 를 보인다 |
| `paused` | PC 의 "폰 답 받기 멈춤" | 막는다 |
| `session_blocked` | 그 세션의 폰 답을 PC 에서 막아 둠 | 막는다 |

```jsonc
// cmd_list p
{ "sid": "…" }
// cmd_list r
{ "sid": "…", "session": "작업 세션",                  // 세션 이름 40자까지
  "agent": "claude",                                    // claude · codex
  "where": "ended",                                     // ended(꺼짐) · bg(쉬는 백그라운드 세션 — 멈춘 뒤 실행) · terminal · busy · codex · running
  "last": "42",                                         // 그 세션의 마지막 요청 id(10진 글 · 없으면 "") — cmd_run 의 digest 칸
  "cmds": [                                             // 늘 이 순서로 둘 다
    { "cmd": "compact", "ok": true },
    { "cmd": "clear", "ok": false, "why": "cmd_off", "note": "PC 설정에서 폰의 대화 비우기를 꺼 둠" } ],   // why = reason_code 값 · note = PC 문구
  "job": {                                              // 그 세션의 마지막 세션 명령(30분 안 · 없으면 null)
    "cmd": "compact", "phase": "done",                  // running · done · failed
    "at": "<시작 ISO>", "end": "<끝 ISO>",              // end 는 끝났을 때만
    "by": "phone", "mine": true,                        // desktop · phone · 이 기기가 시작했나
    "note": "압축했습니다",                              // PC 문구(실패 까닭 — 오류 원문·경로 없음)
    "pre": 21300, "post": 3100,                         // (압축 성공만) 압축 전·후 토큰 수
    "new_sid": "…" },                                   // (비우기 성공만) 새 대화의 세션 id — 폰은 그 세션 화면으로 옮길 수 있다
  "skills": [                                           // `/` 목록 — 설치된 스킬·명령의 이름과 설명(읽기 전용, 최대 200)
    { "name": "conoti-sessions", "desc": "세션 목록 보기…",   // 설명 200자 · 홈 경로는 ~ · 긴 토큰 같은 글은 … 로 가림
      "src": "user",                                    // user(~/.claude/skills) · command(.claude/commands) · project(작업 폴더의 .claude/skills) · codex(~/.codex/skills 등)
      "insert": "/conoti-sessions " } ],                // 입력창에 넣을 글(Claude = "/이름 " · Codex = "$이름 ")
  "skills_more": false }
// cmd_run p
{ "sid": "…", "cmd": "clear", "digest": "<64자>" }
// cmd_run r
{ "sid": "…", "cmd": "clear", "state": "running" }
```

- **스킬은 명령으로 실행되지 않는다** — 고르면 입력창에 `insert` 글이 들어가고, 보내면 여느 말처럼(`reply`) 세션에 간다. 모델이 그 이름을 보고 스킬을 불러 쓴다(Claude Code 의 Skill 도구 · Codex 의 `$이름` 언급).
  `disable-model-invocation: true`(모델이 부를 수 없음)·`user-invocable: false` 인 스킬은 목록에 없다. 목록에 경로·파일 내용·설정 값은 없다.
- 시작하면 PC 가 `{"ev":"changed"}` 를 보내고, 끝나면 한 번 더 보낸다. 폰은 이 화면(또는 그 세션 화면)이 떠 있으면 `cmd_list` 를 다시 불러 `job` 을 보인다(도는 동안은 3초마다 다시 불러도 된다 — 10초 20건 한도 안).
- 쉬는 백그라운드 세션(`where:"bg"`)은 **멈춘 뒤** 실행한다 — 끝나면 꺼진 세션이 되고, 그 뒤의 폰 답은 PC 설정 "꺼진 세션 이어서 실행"을 따른다.
- 비우기에 성공하면 옛 세션은 PC 의 "/clear 로 끝난 대화" 규칙(삭제 예약 · 이력 보관 · 매번 묻기 — `docs/CLEAR.md`)을 그대로 따르고, 새 대화는 `job.new_sid` 의 세션이다.
- 폰이 시작하면 PC 에 OS 알림("폰에서 대화 압축을 시작했습니다 — 기기 이름")이 뜬다. 진단 기록에는 메서드·명령 이름만(세션 id·digest 없음). 푸시는 없다.
- 폰 화면 약속: 압축은 확인 창 한 번, **비우기는 더 강한 확인**(되돌릴 수 없음을 알리는 문구 + 확인 칸을 체크해야 3초 뒤 빨간 단추가 눌림). `where:"terminal"` 이면 두 단추를 막고 "PC 의 터미널에서 /compact 를 직접 입력하세요" 안내.

### 4-13. 세션 설정 — 권한 모드·모델·effort (0.14.0, caps `ctl1`) — 덮어쓰기는 PC 에, 실행 중인 세션에는 넣을 수 있을 때 바로

세션마다 Claude Code 의 권한 모드·모델·effort(Codex 는 샌드박스·모델·effort)를 보고 바꾼다(`src-tauri/src/session_ctl.rs` · `session_live.rs` · `relay/ctl_rpc.rs` · PC 화면 세션 메뉴 [세션 설정]).
**실측(Claude Code 2.1.296 · Codex 0.162.1, 격리 환경)**: 실행 중인 대화형 Claude 세션의 모델·effort 를 밖에서 바꾸는 길은 **그 터미널 입력 칸에 `/model <이름>`·`/effort <값>` 을
쳐 넣는 것**뿐이고(모드는 Shift+Tab 순환 또는 허용 확인 창의 훅 응답 `setMode`), 사용자 설정 파일을 바꾸면 도는 세션은 그대로이며(ConfigChange 만), 앱이 세션에 넣는 말
(대기 훅·채널·세션 간 메시지)의 `/model`·`/effort` 는 명령이 아니라 글이다. 열린 Codex 화면(TUI)은 공유 앱 서버의 `thread/settings/update` 로 바로 바뀐다(다음 턴부터).
그래서 바꾸기는 세 가지다:

1. **세션 덮어쓰기**(`session_ctl_set`) — PC 에 저장되고 **PC 가 그 세션을 다음에 시작·이어 실행할 때** 붙는다(꺼진·쉬는 세션에 말 넣기 · 대화 압축·비우기 · 꺼진 Codex 스레드 이어 실행).
   Claude `--resume` 은 그 뒤 모델을 이어 받고(옵션 없이 다시 이어도 그 모델), effort·모드는 그 실행에만 쓰인다.
2. **바로 넣기**(저장 직후 PC 가 스스로 — PC 설정 "실행 중 세션에 바로 넣기" `setting.ctl_live`, 기본 켬) — 결과는 `session_ctl_set` 응답의 `applied`·`reason`(아래).
   - Claude: 그 세션이 **tmux 안**의 대화형 세션이거나, 사용자가 PC 에서 **IDE 확장**을 넣은 VS Code 계열 IDE(Cursor · VS Code · Windsurf · VSCodium)의 통합 터미널에서
     확장이 켜진 뒤 시작한 세션이면(`docs/IDE-BRIDGE.md`) PC 가 입력 칸에 `/model`·`/effort` 를 넣거나 Shift+Tab 으로 모드를 맞춘다(쉬는 중일 때 — 일하는 중·허용 확인 대기면 쉴 때까지 최대 10분
     기다렸다 넣는다 `pending`). 쓰던 글은 비켜 두었다 되돌리고, `/model`·`/effort` 가 함께 바꾸는 새 세션 기본값은 넣기 전 값으로 되돌린다. 그 밖에 밖에서 입력을
     넣을 길이 없는 터미널(확장이 없는 IDE · 확장이 켜지기 전에 시작한 세션 · JetBrains · iTerm2 · Terminal.app …)은 `failed`(까닭) — 1 로 다음 이어 실행 때. 모드 중 Shift+Tab 순환에 없는 값(`dontAsk` · 전부 허용을 허용하지 않고 시작한 세션의 `bypassPermissions`)도 `failed`.
   - Codex: 그 스레드가 공유 앱 서버에 열려 있으면(대화형 화면이 붙어 있으면) 바로 바꾼다(터미널 종류와 무관 · 다음 턴부터). 열려 있지 않으면 `next_resume`.
3. **[허용하고 모드 바꾸기]**(`prompt_decide` 의 `mode`, §4-13-2) — 지금 떠 있는 허용 확인을 허용하면서 그 세션의 권한 모드를 **즉시** 바꾼다(이 세션에만 · 설정 파일에 남지 않음).

- **`hello.p.caps` 에 `ctl1` 을 실은 통로에서만** 받는다 — 없으면 `unknown_method`(그리고 `prompt_list`·`prompt_decide` 의 아래 칸도 싣지도 받지도 않는다). PC 는 그 클라이언트의 `hello.r.caps` 에
  **PC 설정 "폰에서 세션 설정 바꾸기 받기"(`setting.ctl_phone`, 기본 켬 — 저장값 없을 때) ∧ 그 기기의 기기 관리 권한**(§4-9 와 같은 판정)일 때만 `ctl1` 을 되돌려 싣는다. 요청마다 같은 판정을 다시 한다.
- `session_ctl_get` 은 읽기(재전송 기억 안 함). `session_ctl_set` 은 쓰기 — `xid1` 의 `x` 를 실으면 재전송이 처음 성공을 돌려받는다(두 번 적용하지 않음). `p` 는 4 KiB 까지.
- **값은 닫힌 목록**(모드·effort)이거나 모델 이름 형식(영숫자와 `.` `_` `-` `:` `/` `[` `]`, 64자, `-` 로 시작하지 않음)이다 — 그 밖은 `ctl_value`. 전부 허용(`bypassPermissions` · `danger-full-access`)도 고를 수 있고
  폰은 그 값의 `warn`(경고 한 줄)을 그린다. **폰이** 그렇게 바꾼 세션으로 가는 폰 말은 기기 출처와 상관없이(QR 기기 포함) PC 확인을 거친다(0.14.0 — PC 설정 `ctl_phone_confirm`, 기본 켬 · §5-9).
  넓은 모드(`auto` · `dontAsk` · `bypassPermissions` · `danger-full-access`)는 그 폰의 "항상 허용" 범위(§4-11-1 `scope`)가 3("모두")일 때만 — 아니면 `ctl_scope`(가산 사유 코드).
- 검사 순서: 크기 → 기기마다 10초 20건(`busy`) → 형식(`bad_request` — `msg` 는 칸 이름) → 설정(`ctl_off`) → 기기 자격(`no_permission`) → 세션(`not_found`) → (`session_ctl_set` 만) 멈춤 · 세션 막기 · 값 · 범위.

| `reason_code` | 뜻 | 폰 |
|---|---|---|
| `ctl_off` | PC 설정에서 폰의 세션 설정 바꾸기를 꺼 둠 | 화면을 닫는다 |
| `no_permission` | 이 기기의 기기 관리 권한을 지금 쓸 수 없다 | 화면을 닫는다 |
| `not_found` | 그런 세션이 없다 | 화면을 닫는다 |
| `ctl_value` | 그 세션(에이전트)에 쓸 수 없는 값 | `msg` 를 보인다 |
| `ctl_scope` | 이 폰의 "항상 허용" 범위로는 넓은 모드로 바꿀 수 없다(0.14.0 가산 — 모르는 폰은 `msg` 를 보인다) | `msg` 를 보인다 |
| `paused` | PC 의 "폰 답 받기 멈춤" — 보기만 된다 | 막는다 |
| `session_blocked` | 그 세션의 폰 답을 PC 에서 막아 둠 — 보기만 된다 | 막는다 |

```jsonc
// session_ctl_get p
{ "sid": "…" }
// session_ctl_get r = session_ctl_set r(바뀐 뒤의 보기)
{ "sid": "…", "agent": "claude",                      // claude · codex
  "name": "작업 세션",
  "place": "terminal",                                  // ended · bg · terminal · busy · codex · running(§4-12 의 where 와 같은 값)
  "mode":   { "current": "default",                     // 세션이 마지막으로 쓴 값(훅·기록에서 본 것 · 모르면 null) — Codex 는 샌드박스. 바로 넣기 now 로 넣은 칸은 새 요청·훅이 값을 알려 오기 전까지 넣은 값
              "in_effect": false,                       // (가산) 덮어쓰기가 지금 세션에 들어가 있나(같은 값 · 모델 별칭 ↔ 기록의 전체 이름 · 바로 넣은 값 · set 이 null 이면 false)
              "set": null,                              // PC 의 덮어쓰기(null = CLI 설정을 따름)
              "when": "next_start",                     // 덮어쓰기가 먹는 때: next_start(PC 가 다음에 시작·이어 실행할 때) · unsupported
              "note": "…",                              // 적용 시점·한계 설명(PC 문구 — 사실만)
              "options": [ { "v": "default", "label": "기본(매번 묻기)" }, …,
                           { "v": "bypassPermissions", "label": "전부 허용", "warn": "전부 허용 — …" } ],
              "free": false },                          // 목록 밖 값을 받나(모델만 true — 전체 이름)
  "model":  { …, "options": [ { "v": "opus", "label": "opus" }, … ],     // Codex = PC 의 모델 목록 캐시(보이는 모델) — 그 모델이 받는 effort 는 "efforts": ["low", …]
              "free": true },
  "effort": { "current": "high", "current_src": "live", "in_effect": true, "set": "high", … },  // (가산) current_src: current 가 PC 가 바로 넣은 값이면 "live" · tmux·IDE 확장 화면 아래 줄에서 읽은 모드면 "screen"(mode 칸만) — 기록에서 본 값이면 칸이 없다 · 모르는 값은 칸이 없는 것처럼 다룬다
  "dialog": { "id": "<요청 id 32자>", "tool": "Bash" },   // 지금 떠 있는 허용 확인(Claude 만 · 없으면 null) — 그 요청에 §4-13-2 로 모드를 바로 바꿀 수 있다
  "copy_risk": false,                                    // 백그라운드로 돈 적 있는 세션 — 다른 옵션으로 이으면 Claude Code 가 복사본(새 ID)을 만들 수 있다(PC 는 복사본을 멈추고 알림)
  "updated_at": "<ISO>", "updated_by": "phone",         // 덮어쓰기를 마지막으로 바꾼 때·곳(desktop · phone — 기기 번호는 싣지 않는다 · 없으면 null)
  // ── 가산(바로 넣기 — 옛 PC 는 싣지 않는다. 없으면 "다음 이어 실행 때"로 읽는다) ──
  "term": "tmux",                                        // 실행 중인 세션이 도는 곳: tmux · Cursor · VS Code · iTerm2 · Terminal · … · Codex(열린 Codex 화면) — 없으면 칸이 없다
  "live": true,                                          // 지금 바꾸면 PC 가 그 세션에 바로 넣을 수 있나(설정 켬 ∧ (tmux 안 Claude ∨ IDE 확장이 화면을 읽는 Claude ∨ 열린 Codex 화면))
  "ide_ext": "ok",                                       // (가산) VS Code 계열 IDE 통합 터미널의 Claude 세션만 — ok(확장이 그 터미널을 읽음) · missing(확장이 연결되지 않음 — PC 에서 설치하면 그 뒤 시작한 세션부터 바로)
                                                         //   · untracked(확장이 켜지기 전에 시작한 세션 — 그 터미널에서 Claude Code 를 다시 시작하면 바로) · no_shell_integration · unreadable. 그 밖의 터미널은 칸이 없다 · 모르는 값은 없는 것처럼
  "last_live": { "field": "model", "value": "haiku",     // 이 세션 바로 넣기의 마지막 결과(없으면 칸이 없다) — pending 이면 폰은 몇 초마다 get 으로 다시 본다
                 "applied": "now", "reason": null, "at": "<ISO>" } }
// session_ctl_set p
{ "sid": "…", "field": "mode", "value": "plan" }        // field = mode · model · effort · value = null 이면 덮어쓰기를 지운다(CLI 설정을 따름)
// session_ctl_set r = 위 보기 + 이번 결과(가산)
{ …, "applied": "now",                                  // now(지금 세션에 들어감 — Codex 는 다음 턴부터) · pending(세션이 쉬면 넣음 — 결과는 last_live) ·
                                                         // next_resume(꺼진·백그라운드 세션 · 지운 값 · 설정 끔 · 열린 Codex 화면 없음 — PC 가 다음에 이어 실행할 때) ·
                                                         // failed(바로 넣지 못함 — 덮어쓰기는 저장됐고 다음 이어 실행 때 붙는다)
  "reason": "…",                                         // 사람이 읽는 한 줄(PC 문구 — now 에도 알림이 있으면 실린다 · 없으면 칸이 없다)
  "via": "tmux" }                                        // 넣은 길: tmux · ide(IDE 확장) · codex-app-server(없으면 칸이 없다 · 모르는 값은 표시에 쓰지 않는다)
```

- Claude 모드 목록: `default` · `acceptEdits` · `plan` · `auto` · `dontAsk` · `bypassPermissions`. effort: `low` · `medium` · `high` · `xhigh` · `max`. 모델 별칭: `opus` · `sonnet` · `haiku` · `fable` · `best` · `opusplan` · `opus[1m]` · `sonnet[1m]` · `fable[1m]`(+ 전체 이름).
  Codex 샌드박스: `read-only` · `workspace-write` · `danger-full-access`. effort: 모델 목록 캐시가 알리는 값(`low`…`ultra`).
- 폰이 바꾸면 PC 에 OS 알림("폰에서 세션 설정을 바꿨습니다 — 기기 이름 · 칸")이 뜨고 `{"ev":"changed"}` 가 간다. 진단 기록에는 메서드·칸 이름만(세션 id·값 없음). 푸시는 없다. PC 감사 기록(`ctl_log`)에 `phone:<기기>` 로 남는다.
- 바로 넣기는 `session_ctl_set` 안에서 끝까지 돈다(보통 1~3초 · 최대 약 10초 — 화면을 읽으며 넣는다 · 폰의 요청 시간 상한은 15초 이상). `pending` 은 PC 안에서 기다리다 넣고, 결과는 `last_live` 로만 알린다(푸시 없음).

#### 4-13-1. 폰 화면 약속

- 세션 화면 메뉴에 [세션 설정]을 두고, 응답 caps 에 `ctl1` 이 있을 때만 보인다. 칸마다 "지금 값" · "덮어쓰기" · `note` 를 그대로 보이고, `when:"next_start"` 면 "PC 가 다음에 이어 실행할 때부터"라고 적는다.
  "다음 이어 실행 때 X" 표시는 `set` 이 있고 `in_effect` 가 false 일 때만 붙이고(칸이 없는 PC 면 `set != current`), `current_src:"live"` 면 "바로 넣음"을 붙인다(`"screen"` 은 표시 없이 `current` 를 그대로 보인다).
- 고르면 바로 `session_ctl_set` 을 보낸다(한 번 더 묻지 않음) — `warn` 이 있는 값은 고른 칸 아래에 경고 한 줄. `dialog` 가 있으면 "지금 뜬 허용 확인에서 바로 바꿀 수 있음"을 안내한다.
- 응답의 `applied` 로 한 줄을 보인다: `now` "지금 세션에 넣었습니다" · `pending` `reason`(세션이 쉬면 넣음 — 화면이 열려 있는 동안 2~3초마다 `session_ctl_get` 으로 `last_live` 가
  `pending` 이 아닐 때까지 본다) · `next_resume` `reason` · `failed` "바로 넣지 못함: `reason`"(덮어쓰기는 저장됨). `applied` 가 없으면(옛 PC) "PC 가 다음에 이어 실행할 때부터".
  `term`·`live` 가 있으면 화면 머리에 "tmux 안에서 실행 중 — 바꾸면 바로 넣음" / "Cursor 에서 실행 중 — 다음 이어 실행 때" 같은 한 줄을 둔다.
  (가산) `live` 가 false 이고 `ide_ext` 가 있으면 보조 줄을 "tmux 안에서 실행하면 바로" 대신: `missing` "PC 설정에서 IDE 확장을 설치하면 바로 적용돼요" ·
  `untracked` "그 터미널에서 Claude Code 를 다시 시작하면 바로 적용돼요" · 그 밖은 보조 줄 없음. `ide_ext` 가 없는 PC 응답은 예전 그대로.

#### 4-13-2. 가산 — 허용 확인 카드의 [허용하고 모드 바꾸기] (caps `ctl1`)

- `ctl1` 을 알린 통로에서만, `prompt_list` 의 대기 `items[]` 중 **본 대화의 허용 확인이고 폰에서 허용할 수 있는(`phone_ok`) 요청**(하위 에이전트 요청은 빼고 — 적용 범위 미실측)에 `"modes": ["default","acceptEdits","plan","auto","dontAsk","bypassPermissions"]` 를 더 싣고
  (그 폰의 "항상 허용" 범위가 "모두"가 아니면 넓은 모드 `auto`·`dontAsk`·`bypassPermissions` 는 빼고 `["default","acceptEdits","plan"]`),
  `recent[]` 중 이 길로 답한 것에 `"mode_set": "<모드>"` 를 싣는다. 알리지 않은 통로의 응답은 바이트 그대로다.
- `prompt_decide` 에 `"mode": "<모드>"` 를 실으면 **허용 + 모드 바꾸기**다: `decision:"allow"` 에만 · `always` 와 함께는 안 됨 · 목록 안의 이름만(아니면 `bad_request` `mode`).
  검사는 허용과 같고(digest · 멈춤 · 세션 막기 · `phone_ok`), 추가로 세션 설정 자격(설정 켬 ∧ 기기 관리 권한)이 없거나 넓은 모드인데 그 폰의 범위가 "모두"가 아니면 `perm_mode`(`msg` 가 까닭). 응답은 허용과 같은 `{ "id": "…", "state": "answered" }`.
- PC 는 폰이 보낸 이름만 응답 파일에 싣고, **훅이 그 이름으로** `{"type":"setMode","mode":"<모드>","destination":"session"}` 한 줄을 지어 Claude Code 에 낸다(폰·PC 는 규칙 글을 짓지 않는다 · 저장 위치는 늘 이 세션).
  `bypassPermissions` 는 그 세션이 전부 허용을 쓸 수 있게 시작했을 때만 Claude Code 가 받는다(아니면 무시하고 이번 요청만 허용 — 실측). 폰은 이 사실을 경고 줄에 적는다.

### 객체 모양

```jsonc
// Session — 세션 목록 한 줄
{ "id":"…", "name":"api-refactor", "named":true, "project":"my-app", "dir":"~/code/my-app",
  "branch":"main", "live":"busy|idle|null", "pinned":false, "model":"claude-opus-5-5",
  "turns":12, "unread":2, "attention":0, "active":1,
  "last_status":"done", "last_needs_input":false, "preview":"…", "preview_ai":true, "last_at":"ISO8601",
  "archived":false, "agent":"claude|codex", "ended":null }
  // agent(0.6.0~): 세션을 만든 도구. 없으면 claude. codex 세션의 model 은 gpt-… 이고 cost 는 없다

// SessionHead — 대화 머리
{ "id":"…", "name":"…", "named":true, "project":"…", "dir":"…", "branch":"…", "live":"busy",
  "model":"…", "cost_usd":1.23, "turns":12, "unread":2,
  "can_reply":true, "reply_block":"", "channel":true, "pinned":false, "archived":false, "agent":"claude|codex" }
  // reply_block: 빈 문자열 = 답 가능. 아니면 코드(폰이 번역): device_off · paused · session_blocked · no_session · archived(보관한 세션) ·
  //              no_channel(터미널에서 채널 없이 실행 중) · offline_no_resume(꺼진 세션·백그라운드 세션인데 이어서 실행 꺼짐)
  //              백그라운드 세션이 일하는 중이면 "" — 답은 PC 에서 기다렸다가 하던 일이 끝나면 들어간다
  //              codex 세션: 열려 있으면 "" (Codex 대기열로) · 꺼져 있으면 이어서 실행 설정에 따라 "" 또는 offline_no_resume · no_channel 은 없다
  //              (받은 뒤 3시간 상한 · 일하는 동안 기다린 시간은 빼고 10분 넘게 못 넣으면 넣지 않음)

// Bubble — 요청 한 쌍(내 말 + AI 결과)
{ "id":42, "seq":7, "origin":"human|peer|channel|…", "peer":null, "via_phone":false, "mid_turn":false,
  "prompt_at":"ISO", "prompt":"…(4,000자까지)", "slash":null,
  "status":"running|background|waiting|done|interrupted|stopped", "needs_input":false, "pending_bg":0,
  "summary":"…", "response":"…(6,000자까지)", "step":"지금 하는 일 한 줄|null", "atts":["<id>",…],
  "ended_at":"ISO|null", "duration_ms":192000, "tool_calls":14, "files":3, "agents":0,
  "out_tokens":5200, "model":"…", "unread":true, "starred":false,
  "quote":null }

// quote: 메신저식 답장(PC 0.7.0) — {"seq":12, "part":"prompt|response", "text":"발췌 한 줄(240자까지)"} · 없으면 null.
//   이때 prompt 는 답장 줄을 뗀 본문이다. 폰은 말풍선 위에 인용으로 그린다.
// mid_turn: 앞 요청이 진행되는 중에 보낸 말(Claude Code 의 queued_command) — 답은 그 직후 모델의 첫 글
// atts: 그 요청에 붙은 이미지(폰·PC 에서 보낸 것). prompt 에는 이미지 경로 목록이 빠져 있다

// 답장 보내기: reply 에 quote 를 싣고 turn_id 는 **답장할 요청 id**(없으면 bad_request). quote 가 없으면 예전처럼
//   turn_id 는 붙일 요청(없으면 세션의 마지막 요청). 세션에 넣는 글은 본문 맨 앞에 한 줄
//   `답장: #12 결과 「발췌」`(요청이면 `요청`) + 빈 줄 — Claude 도 어느 요청·결과를 두고 하는 말인지 안다.
//   발췌는 PC 가 넣을 때 자기 기록에서 만든다(폰이 보낸 글을 믿지 않는다).

// Reply — 폰 답 하나
{ "rid":"…", "text":"…", "state":"confirm|delivering|delivered|handled|rejected", "note":"…", "at":"ISO", "atts":["<id>",…],
  "quote":{"seq":12,"part":"response","text":"…"}|null }   // 답장이면 대상. chat.replies 는 요청으로 잡힌 답을 빼고 준다(거절만 남음)
// confirm(PC 확인 대기)은 끝없이 남지 않는다 — 받은 지 60분 · 같은 기기가 같은 세션에 뒤에 보낸 말이 들어감(전달 중·전달됨·처리됨) ·
//   확인할 까닭이 없어짐(데스크톱 확인 모드·폰이 전부 허용으로 바꾼 세션 규칙 등이 모두 꺼짐) 중 하나면 PC 가 넣지 않고 rejected + note(까닭)로
//   바꾸고 바뀜 알림(`{"ev":"changed"}`)을 보낸다. 예약에서 온 줄은 §4-3 의 3시간 규칙을 따른다
```

`markdown` 은 PC 앱의 문서 보기와 같은 문서다 — 0.12.0 부터 결과 먼저(결과(요약) · 응답 필요 · 결과 상세 · 원인 · 과정(요약 → 상세) · 질문 · 이해 · 비용 · 이어진 요청). 폰은 구조를 해석하지 않고 그대로 그린다(첫 줄 `# 제목` 은 그대로). 응답 필요·결과 상세·원인·이해 절은 있을 때만.

## 5. 푸시 — 내용 없는 알림

- 폰(로그인 상태)이 `POST /v1/relay/push-ticket` → `{"data":{"ticket":"pt1.…","expires_at":"…"}}`.
  티켓 = 서버 키로 봉인한 `{사용자, 만료(7일)}`. 서버는 티켓을 저장하지 않는다.
- 폰이 `hello` 로 티켓을 PC 에 넘긴다.
- 새 결과가 생기면 PC 가 `POST /v1/relay/push {"ticket":"…"}` (인증 헤더 없음).
  서버는 티켓을 풀어 그 사용자의 기기에 **"AI 작업 · 새 결과가 도착했어요"** 만 보낸다(기기 언어로).
  데이터 `{"type":"ai_relay"}`. 세션 이름·요약은 알림에 싣지 않는다.
- 예약 관련(0.10.0): 같은 요청에 선택 필드 `"k"` 를 더한다(§4-3). 허용값은 `sched_held` · `sched_ready` · `sched_missed` 뿐(`result` 는 k 없음과 같다, `sched` 는 서버의 별칭이며 PC 는 더 이상 보내지 않는다). 서버는 그 밖의 값을 `400 VALIDATION_ERROR` 로 거절한다 — 새 종류는 서버 먼저. 여러 알림이 한꺼번에 모이면 푸시는 하나만 보낸다(못 받음 > 놓침 > 다시 받을 수 있음). 알림 데이터에는 `{"type":"ai_relay","k":"…"}`.
  **옛 서버(운영)는 `k` 를 읽지 않고** 200 + 일반 문구("새 결과가 도착했어요")를 보내므로 무해하다. 새 서버가 모르는 값이라 400 을 돌려주면 PC 는 `k` 없이 한 번 더 보낸다(알림이 통째로 사라지지 않게). 푸시 종류 계약의 정본은 코노티 서버 쪽에 있다.
- 제한: 사용자당 15초에 1회(3회까지 몰아 쓰기) · 하루 300회. 티켓이 틀리거나 만료면 `401 ticket_invalid`.
- 이미지 위임 허용 대기(0.14.0, §4-9): 같은 요청에 `"k":"allow"`(새 요청) · `"k":"allow_long"`(만료 5분 전, 요청마다 한 번) 과 선택 필드 `"pc"`(계정에 등록한 PC 면 환경 id 를 대문자로 바꾼 글의
  SHA-256 앞 5바이트를 RFC 4648 base32 소문자 8자 — 예 `01HZZZZZZZZZZZZZZZZZZZZZZZ` → `udcexco3`)를 싣는다. 서버의 응답 대기 알림 통(결과 알림과 따로 센다)과 고정 문구를 쓴다
  ("PC 에서 실행 허용을 기다려요" · "확인 대기가 오래되고 있어요"). 받는 티켓은 `imgreq1` 을 알린 적 있는 기기 관리 권한 기기 중 지금 연결되지 않은 계정의 가장 최근 기기 하나뿐이고,
  PC 는 20초에 한 번 · 하루 30회까지 보낸다. 서버가 `k` 를 몰라 400 이면 다시 보내지 않는다(결과 알림 문구로 바꿔 보내면 뜻이 달라진다).
  PC 의 이미지 "항상 허용"(§4-9)은 같은 길·같은 받는 기기·같은 간격으로 `"k":"img_auto_pause"`(멈춤) · `"k":"img_auto_end"`(기간이 끝나 꺼짐)를 보낸다 — 자동 허용 자체는 푸시하지 않는다.
  한 번에 하나만 보낼 때는 `allow` → `img_auto_pause` → `img_auto_end` → `allow_long` 순으로 고른다. 서버가 이 두 값을 받기 전에는 400 이고 PC 는 다시 보내지 않는다(PC 알림은 그대로 뜬다).
- 작업 위임 허용 대기(0.14.0, §4-10): 이미지와 같은 `k:"allow"`·`"allow_long"`(+ `pc`)을 같은 길로 — 받는 티켓은 `dlgreq1` 을 알린 기기 관리 권한 기기 중 연결되지 않은 계정의 가장 최근 기기 하나,
  20초에 한 번 · 하루 30회(이미지와 따로 센다). 서버에 새 값이 필요 없다.
- 허용 확인·질문 대기(0.14.0, §4-11): 같은 `k:"allow"`·`"allow_long"`(+ `pc`)을 같은 길로 — 받는 티켓은 `perm1` 을 알린 기기 관리 권한 기기 중 연결되지 않은 계정의 가장 최근 기기 하나,
  20초에 한 번 · 하루 30회(이미지·작업 위임과 따로 센다). PC 설정 "폰에서도 허용 확인 받기"를 꺼 두면 보내지 않는다(기본 켬). 서버에 새 값이 필요 없다.

## 6. PC 쪽 약속

- 폰에 보내는 모든 글은 수집 때 이미 가린 값(비밀 토큰 가림 · 길이 제한)이다.
- 폰이 부를 수 있는 것은 §4 표뿐이다. 파일 읽기·임의 명령 실행 같은 통로는 없다(§4-12 세션 명령은 PC 가 정한 두 고정 명령뿐이고 폰은 이름표만 보낸다). 폰의 세션 관리(§4-2)는 PC 의 DB 에만 쓰고 폰에는 사본을 두지 않는다.
- 폰 답은 기존 전달 경로(채널 → 꺼진 세션 이어가기 → 거절)와 검사(기기 허용 · 세션 차단 · 데스크톱 확인)를 그대로 거친다. 폰이 건 예약도 발사되면 같은 검사를 거친다(§4-3, 예약은 꺼진 세션을 이어서 실행하지 않는다).
- 페어링 정보(PC 정적 개인키 · 방 비밀 · 기기별 psk)는 앱 데이터 폴더의 `relay-identity.json`(본인만 읽기 600)에 둔다.


### 0.9.0 추가(선택 필드)

`sessions` 항목에 `ended` — `null` 또는 `{cleared_at, state:"purge"|"keep"|"ask", purge_at, asked}`. /clear 로 끝난 대화 표시용(옛 폰은 무시). 이력으로 보관한 세션도 폰 목록에는 그대로 나온다.

`sessions` 항목에 `tags` — `[{n: 이름, c: "#rrggbb"}]`(그 세션의 대표 태그 최대 3, 요청 태그에서 파생). `chat` 응답의 세션 머리에 `tags` — `[{n, c, k: 요청 수}]`(최대 12), 각 요청에 `tags` — `[{n, c}]`(사용자가 붙였거나 규칙이 붙인 것만 — 모델 제안은 받아들이기 전엔 싣지 않는다). 모두 선택 필드(옛 폰은 무시). 태그 편집·거르기는 0.10.0 의 `tag_list`·`tag_set`·`sessions{tag}`·`chat{tags}`(§4-4). 정본 설명은 `docs/TAGS.md`.

### 0.10.0 추가(선택 필드·새 메서드 — 암호 규약·`relay-vectors.json` 은 그대로)

`hello`·`sessions` 에 `can_schedule`, `sessions` 항목에 `sched_n`·`sched_held`·`perm`·`sched_warn`, 새 메서드 `sched_add`·`sched_list`·`sched_edit`·`sched_cancel`·`sched_act`·`sched_warn_off`·`tag_list`·`tag_set`, 새 오류 코드 `conflict`,
`sessions{tag}`·`chat{tags,any}` 인자, 푸시 선택 필드 `k`(`sched_held`·`sched_ready`·`sched_missed`), `chat` 세션 머리의 `sched_n`·`sched_held`. 옛 폰은 새 필드를 무시하고 옛 PC 는 새 인자를 무시하며 새 메서드에 `unknown_method` 를 돌려준다(폰은 `hello.version` 이 0.10.0 이상일 때만 부른다).

### 0.12.0 추가(선택 필드 — 암호 규약·`relay-vectors.json` 은 그대로)

`Sched` 에 `by`(`desktop`|`phone`), 예약 메서드 오류 프레임 최상위에 `reason_code`(§4-3 표의 여섯 값). 둘 다 더하기만 한다 — 기존 필드의 이름·타입·값은 그대로이고, 옛 폰은 모르는 키를 무시한다.
폰 문서(`markdown`)는 턴 카드 순서로 바뀌었다(§4 `turn` — 구조를 해석하지 않으니 호환).

### 0.13.0 · 0.14.0 추가(새 caps 통로만 — 암호 규약·`relay-vectors.json` 은 그대로)

§4-5 ~ §4-12 의 새 메서드·필드·알림은 **클라이언트가 그 caps 를 `hello.p.caps` 에 실은 통로에서만** 받고 싣는다(§8-1 표). 알리지 않은 클라이언트에게는 `unknown_method` 와 예전 응답 바이트 그대로이고, PC 는 알린 클라이언트의 `hello.r.caps` 에만 되돌려 싣는다(`focus1` 은 클라이언트만 알린다). 판정 기록은 `docs/COMPAT.md`.

## 7. 기기 권한 · 승인 (0.12.0)

PC 가 기기마다 무엇을 허용할지 **스스로 최종 판정**한다. 서버·기기가 알려 주는 값은 힌트이거나 **낮추기에만** 쓴다. 구현은 `src-tauri/src/relay/grants.rs`(권한)·`approve.rs`(승인 경로)·`names.rs`(이름).

### 7-1. 단계 · 종류 · 출처

| 단계 | 할 수 있는 것 | `can_reply` | `can_schedule` | `can_manage` |
|---|---|---|---|---|
| `view` | 목록·대화·문서 보기, 읽음 표시 | 0 | 0 | 0 |
| `reply` | + 세션에 답(= 원격 명령) · 이미지 올리기 | 1 | 0 | 0 |
| `schedule` | + 예약 전송 | 1 | 1 | 0 |
| `manage` | + 기록 관리(보관·고정·지우기·정리·태그 편집) | 1 | 1 | 1 |

- 저장은 기존 세 값(`can_reply`·`can_schedule`·`can_manage`)이고, 단계는 그 **내림**이다 — 예약은 답+예약일 때만, 관리는 셋 다일 때만(예: 답 0·관리 1 = `view`). 0.11 이하에서 연결한 기기의 세 값은 업데이트로 바뀌지 않는다(그 조합 그대로 동작).
- **새로 연결하는 기기는 QR 기기를 포함해 기본 `view`** 다(0.11 이하는 허용 창이 "답 보내기"를 켠 채 열렸다). PC 허용 창이나 설정에서 올린다.
- **올리기는 PC 앞 사람만**(화면). 원격 요청으로는 낮추기·해제만 된다. 올리려면 그 기기의 **종류**(폰·브라우저·데스크톱)를 PC 에서 먼저 고른다 — 기기·서버가 알린 종류는 미리 고르지 않고 글로만 보인다.
- 출처: `qr`(PC 화면의 QR·코드 — 허가증 없음, 지금 방식) · `account`(코노티 계정 기기 — 접속마다 서버 허가증). 계정 기기의 실효 권한 = min(PC 단계, 허가증 상한, 종류를 안 골랐으면 `reply`).
- **기기 관리 권한**(`can_approve`): 새 기기를 원격으로 들이기(`view` 로만) · 다른 기기 목록 보기·낮추기·해제. PC 사람만 주고(두 번 확인), 쓸 때마다 "실효 단계 `manage` · 종류 확정 · 서버 보류 아님"을 다시 본다. 대상이 자기보다 실효 단계가 높거나 기기 관리 권한이 있으면 거절.

### 7-2. 이름 표준화

기기·환경 이름은 허용 창·기기 목록·알림 어디서나 같은 규칙으로 표준화한다: NFKC → 범주 Cc·Cf·Cs·Co·Cn·Zl·Zp 와 보이지 않는 글자(U+115F·U+1160·U+3164·U+FFA0·U+2800·U+034F·U+17B4·U+17B5·U+180B~U+180F·U+FE00~U+FE0F·U+E0100~U+E01EF) 제거 → 공백(Zs)은 하나로 → 앞뒤 공백 제거 → 코드포인트 40개로 자름 → 다시 앞뒤 공백 제거 → 남은 것이 없거나 결합 부호·공백뿐이면 "이름 없는 기기". 비슷하게 생긴 글자는 남으므로 이름 옆에 늘 종류 아이콘과 출처를 같이 그린다.
40자로 자르는 것은 **표준화를 끝낸 뒤**다(보이지 않는 글자가 앞에 많아도 뒤의 이름이 남는다). 들어온 값은 서비스 거부 방지로 처음 4,000 코드포인트만 본다 — 서버·앱·웹도 같은 값.

### 7-3. 새 기기 들이기(모두 §3 의 mode 0x01 페어링을 그대로 쓴다)

- **QR**: 지금과 같다. 계정에 등록한 PC 는 페어링 비밀 `s` 를 12자 코드에서 만들고 QR 에 선택 인자 `&eid=<환경 id>` 를 붙인다(옛 앱은 모르는 인자를 무시하고, `s` 는 그대로 32바이트).
- **코드**(카메라 없는 기기): 코드 `K` = Crockford base32 12자(60비트, 화면 표기 `ABCD-EFGH-JKMN`). 정규화 = 대문자 · `I`·`L`→`1` · `O`→`0` · 하이픈 제거. `s = PBKDF2-HMAC-SHA256(정규화한 K, "conoti-ai-offer/1", 100000회, 32바이트)`. 제안은 5분·한 번만이고, PC 는 이 제안에 들어온 실패한 시도 수를 보여 준다(자동 폐기는 하지 않는다).
- 허용 창은 한 번에 하나, 한 시간에 10번까지(넘으면 한 시간 동안 창 없이 거절). 허용하려면 사람이 종류를 골라야 한다. 계정 PC 에서 `hello.permit` 검증이 실패하면 `permit` 오류로 답하고 통로는 남긴다 — 클라이언트는 사람에게 묻고 허가증 없이 `hello` 를 다시 보낸다(조용히 QR 기기로 낮추지 않는다).
- **이미 믿는 기기가 새 기기의 QR 을 찍음**(`offer_bind`): 기기 관리 권한 기기만, PC 전체에 동시에 3개·120초. 들어온 기기는 늘 `view`·종류 미확정이고 들인 기기(`approved_by`)가 남는다. "답하기"를 청하면 PC 기기 목록에 요청으로 보이고 PC 사람이 올리거나 무시한다.
  - 새 기기는 `mode 0x01` · `pid` = `offer_id` · `psk` = `s` 로 들어온다. PC 는 첫 메시지에서 상대 정적키가 제안의 `cpk` 인지 본 **뒤에만** 제안을 꺼낸다(1회용 — 다른 키의 시도로는 제안이 없어지지 않는다).
  - `hello` 에 허가증(`permit`, 용도 link)이 있어야 하고, 통과하면 **허용 창 없이** 들인다(응답은 §3 의 `paired` 와 같은 모양). 허가증이 없거나 틀리거나, 들인 기기가 그새 권한을 잃었으면 `permit`·`denied` 로 답하고 통로를 닫는다(제안은 이미 썼다).
- **claim**(QR 기기 → 계정 기기): PC 허용 창이 뜨고 사람이 종류를 고르고 단계를 정한다(미리 채움 = 지금 세 값의 내림). 기기에 계정 id 가 이미 있으면 거절.
- **계정 클라이언트 하나 = 기기 행 하나**: 허가증의 클라이언트 id(`cid`)를 이미 가진 기기가 이 PC 에 있으면 허가증 페어링(`permit`, 허용 창 전에)·방법 C(`denied`)·claim(`rejected`)
  모두 거절한다("이미 연결돼 있습니다 — PC 에서 먼저 해제"). 교체하지 않는다(원격 승인이 기존 기기를 해제·낮추는 길이 되므로). PC DB 도 같은 `cid` 의 두 번째 행을 받지 않는다.

### 7-4. 서버 해제 · 만료 · 연쇄

- 서버의 해제 신호(그 기기 해제 · 이 PC 가 계정에서 빠짐 · 상태 조회 결과 해제)를 받으면 PC 는 기기를 **지우지 않고 멈춘다**(`server_hold`): 열린 통로를 닫고, 그 기기가 건 예약은 발사하지 않고 대기(`run.reason` = `server_revoked`), 기다리던 답은 PC 확인으로 돌린다. 허가증 검증 실패만으로는 멈추지 않는다(거절·닫기만). 푸는 것은 PC 사람의 [보류 풀기]뿐이다 — 서버가 거짓 신호를 보내도 피해는 "멈춤"뿐.
- 계정 기기가 건 예약은 마지막으로 통과한 허가증이 7일보다 오래됐으면 발사하지 않는다(`run.reason` = `permit_stale`). 발사할 때 권한은 그 허가증의 상한까지.
- 계정 기기는 오래 안 쓰면 PC 가 해제한다: 브라우저·종류 미확정 30일 · 폰·데스크톱 180일. QR 기기는 만료가 없다.
- 서버의 기기 해제(`note client_revoked{cid}`·상태 조회 `revoked`)는 그 `cid` 의 기기 행 **전부**에 닿는다 — 허가증 페어링·방법 C·claim 어느 길로 만든 행이든 곧바로 멈춘다.
- 기기 관리 권한 기기를 PC 에서 해제하면 "그 기기가 들인 기기도 해제할까요?"(기본 예)를 묻는다. 그 기기가 서버 해제로 멈추거나 원격으로 해제되거나 **스스로 연결을 끊으면**(`unpair`), 들인 기기(그 아래까지)는 보기만으로 낮추고 PC 사람의 확인을 기다린다.
- 계정 기기의 말이 전권(`bypassPermissions`) 또는 권한 모드를 모르는 세션으로 가면 PC 확인을 거친다(기기별 "전권 세션 바로 전달"로 끌 수 있음 — 종류를 고른 기기만). QR 기기는 지금 동작 그대로(설정으로 같은 규칙을 켤 수 있음).
- 계정 기기는 서버를 거치는 통로에서 첨부(`att`·`att_get`)를 주고받지 않는다 — `relay_attachment_blocked`(직접 연결일 때만 사진). QR 기기는 그대로.

### 7-5. 새 rpc · 필드 · 오류 (새 앱만 — 옛 폰은 부르지 않는다)

| 이름 | 부르는 기기 | `p` | `r` |
|---|---|---|---|
| `devices` | 기기 관리 권한 기기 | `{}` | `{items:[{pid8, name, kind, kind_confirmed, origin, level, approve, path, last_seen(일), hold, me}]}` |
| `device_set` | 기기 관리 권한 기기 | `{pid8, level?, revoke?}` | `{}` — 올리기·종류·기기 관리 권한 바꾸기는 `rejected` |
| `offer_bind` | 기기 관리 권한 기기 | `{cpk, kind?(힌트), name, want_reply?}` | `{offer_id, s, exp}` |
| `claim` | QR 기기 | `{permit}` | `{}`(PC 허용 창 — 결과는 `{"ev":"changed"}` 뒤 `hello`) |
| `env_enroll` | 기기 관리 권한 기기 | `{code}` | `{}`(PC 확인 창) — **이미 계정에 연결된 PC 는 `already_linked`**(확인 창을 띄우지 않는다 — 계정을 바꾸려면 PC 에서 먼저 [연결 끊기], REMOTE.md §3-1) |
| `permit_refresh` | 계정 기기 | `{permit}`(용도 connect) | `{}` — 실패면 `permit` 이고 PC 가 그 기기의 통로(중계·직접)를 모두 닫는다. QR 기기는 `bad_request` |

- **계정 기기의 접속**: 중계 통로의 `hello` 에 허가증 `permit`(용도 connect, 그 기기의 계정 클라이언트 id)이 있어야 한다. 없거나 검증에 실패하면 `permit` 으로 답하고 통로를 닫는다(서버 보류는 바꾸지 않는다). 통과한 허가증의 상한(`cap`)·직접 연결 비트(`p2p`)가 기기의 실효 권한·직접 연결 여부가 된다. 클라이언트는 **12분마다** `permit_refresh` 를 보내고, PC 는 마지막 통과 뒤 **16분**이 지나면 그 기기의 통로를 닫는다. 보류된 기기·"계정 기기 접속"을 끈 PC 는 유효한 허가증도 거절한다.
- `hello` 응답의 선택 필드 `level`(실효 단계)·`kind_confirmed`·`caps`(§8)는 **`hello.p.caps` 를 보낸 클라이언트에게만** 싣는다 — 옛 폰의 `hello`·페어링 응답은 0.10.1 과 바이트 그대로다. `can_reply`·`can_manage`·`can_schedule` 은 지금처럼 그 기기의 실효 권한이다.
- 새 오류 코드 `permit`·`relay_attachment_blocked` 는 허가증을 보낸 클라이언트·계정 기기에만, `already_linked` 는 `env_enroll` 을 부른 새 앱에만 나간다. 옛 폰·QR 기기가 받는 오류·`bye` 코드는 그대로다.
- 허가증 형식·검증 순서·시계·재전송·고정 공개키는 `docs/REMOTE.md` §2(기준값 `docs/remote-vectors.json`). `permit` 오류의 `msg` 는 `<사유 코드>: <설명>` —
  코드는 `format`·`version`·`kid`·`sig`·`lifetime`·`expired`·`env`·`env_key`·`account`·`client_key`·`purpose`·`client`·`replay`(허가증 검증) 또는 앞머리 없는
  설명(보류·계정 기기 접속 끔·이 PC 의 계정이 아님 등 PC 판정).

## 8. 전송 계층 · 직접 연결 (0.12.0 — 빌드 기능, 기본 꺼짐)

PC 는 중계 연결 하나와 (켜져 있으면) 기기별 직접 통로를 **사건 채널 하나**로 처리한다(0.5초 읽기 폴링 없음 — 바뀜 알림·푸시·기기 해제를 기다리지 않고 처리). 옛 폰(1.5.0·1.6.0)이 보는 중계 프레임·응답은 0.10.1 과 바이트 그대로다.

### 8-1. 능력(caps)

클라이언트가 `hello.p.caps`(문자열 배열, 16개(0.14.0 부터 PC 는 32개까지 읽음 — 옛 PC 를 위해 16개 이하로)·각 32자 이하, 모르는 이름은 무시)를 보내면 PC 도 `hello.r.caps` 로 답한다. 보내지 않은 클라이언트에게는 아무 새 필드도 싣지 않는다.

| 이름 | 뜻 |
|---|---|
| `xid1` | 요청 봉투의 선택 필드 `x`(재전송 표지) — 같은 기기·같은 `x`·같은 메서드·**같은 요청 본문**(`p` 의 SHA-256 — 키 순서 그대로 직렬화)의 **쓰기 요청**(`sched_edit`·`sched_cancel`·`sched_act`·`manage`·`tidy`·`tag_set`·`device_set`·`claim`·`env_enroll` 9종 + `permit_refresh` + 0.13.0 `session_tidy`(실행만 — 미리보기 `dry` 는 빼고)·`session_undo`·`img_decide`)은 처음 **성공** 응답을 돌려주고 다시 적용하지 않는다(통로와 무관, 10분·기기당 256개·응답이 작을 때만). 같은 `x` 라도 본문이 다르면 새 요청으로 처리한다(같은 `x` 에 다른 허가증을 실어 검증을 건너뛰지 못하게). 기억하는 것은 **응답과 본문 digest** 뿐이다(요청에 든 일회 코드·허가증 원문은 남지 않는다). `permit_refresh` 는 같은 요청(같은 `x`·같은 허가증)의 재전송이 허가증 재사용(`replay`)으로 거절돼 통로가 닫히지 않게 처음 성공을 돌려줄 뿐 다시 기록하지 않는다(16분 기한은 늘지 않는다) — 같은 허가증을 **다른** `x` 로 보내면 `replay`, 같은 `x` 에 다른 허가증이면 그 허가증을 새로 검증한다. 응답에 비밀(`s`)이 든 `offer_bind` 는 기억하지 않는다. 읽기·`att_get` 은 `x` 가 있어도 늘 새로 처리하고, `reply`·`sched_add`·`att` 는 `rid` 로 멱등 |
| `relay_text1` | 이 통로(서버 경유)에서는 글만 오간다 — 계정 기기이거나, 서버가 계정 경로(`join v2`, `open.via="env"`)로 연 통로면 알린다(판정은 PC 가 기기 출처·통로 경로로 한다, 클라이언트 신고와 무관) |
| `p2p1` | 직접 연결을 쓸 수 있다 — 아래 §8-3 의 조건이 모두 참일 때만 알린다 |
| `permit1` · `claim1` · `admin1` · `offer2` | 계정·승인 rpc(§7-5)를 그 기기가 지금 부를 수 있다 — 알리는 조건은 `docs/REMOTE.md` §7(보류된 기기에는 없음) |
| `focus1` | (0.13.0, **클라이언트만 알린다** — PC 는 응답 caps 에 싣지 않는다) 이 클라이언트는 `{"ev":"focus"}`(§4-5)를 처리한다. 알린 통로에만 그 알림이 간다 |
| `sess1` | (0.13.0) 세션 목록·정리·되돌리기(§4-6). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 **알린 클라이언트의 응답 caps 에만** 되돌려 싣는다(알리지 않은 클라이언트의 응답 caps 는 예전 그대로) |
| `voice1` | (0.13.0) 음성 대화 받아쓰기(§4-7). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "음성 대화 기록 받기" 켜짐 ∧ 그 기기의 실효 `can_reply`** 일 때만 되돌려 싣는다(인사 뒤에 바뀌면 요청마다 `voice_off`·`no_permission` 으로 거절) |
| `usage1` | (0.14.0) 구독 사용량 보기(§4-8). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "사용량 표시" ∧ "폰에도 보이기"** 일 때만 되돌려 싣는다(인사 뒤에 끄면 요청마다 `usage_off` 로 거절) · 기기 권한은 보지 않는다 |
| `imgreq1` | (0.14.0) 이미지 위임 허용·거부(§4-9). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "폰에서도 허용·거부 받기" ∧ 그 기기의 기기 관리 권한(§7)** 일 때만 되돌려 싣는다(인사 뒤에 바뀌면 요청마다 `img_off`·`no_permission` 으로 거절). `img_decide` 는 `xid1` 쓰기 요청에 든다 |
| `dlgreq1` | (0.14.0) 작업 위임 허용·거부(§4-10). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "작업 위임 폰에서도 허용·거부" ∧ 그 기기의 기기 관리 권한(§7)** 일 때만 되돌려 싣는다(`dlg_off`·`no_permission`). `dlg_decide` 는 `xid1` 쓰기 요청에 든다 |
| `perm1` | (0.14.0) 허용 확인·질문 창 답하기(§4-11). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "폰에서도 허용 확인 받기"(기본 켬 — 저장값 없을 때) ∧ 그 기기의 기기 관리 권한(§7)** 일 때만 되돌려 싣는다(`perm_off`·`no_permission`). `prompt_decide` 는 `xid1` 쓰기 요청에 든다 |
| `perm2` | (0.14.0) `perm1` 위의 가산 — "항상 허용" 선택지(§4-11-1). 클라이언트가 `perm1` 과 함께 알린 통로에서만 `items[].always`·`recent[].always` 를 싣고 `prompt_decide` 의 `always` 를 받으며, PC 는 **perm1 자격 ∧ 설정 "권한 창의 '항상 허용' 선택지 보이기"(기본 켬) ∧ 그 폰의 범위가 끔이 아님**일 때만 되돌려 싣는다. 이 이름을 더한 Conoti 폰 앱의 caps 는 `p2p1` 포함 15개 — PC 는 16개를 **넘는** 목록을 통째로 무시하므로 하나를 더 넣은 다음부터는 줄이거나 PC 상한부터 넓혀야 한다 |
| `cmd1` | (0.14.0) 세션 명령 — 대화 압축·비우기와 `/` 목록(§4-12). 클라이언트가 알린 통로에서만 그 요청을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "폰에서 대화 압축·비우기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한(§7)** 일 때만 되돌려 싣는다(`cmd_off`·`no_permission`). 비우기는 설정이 따로 켜져 있어야 한다(기본 켬 — 저장값 없을 때). `cmd_run` 은 `xid1` 쓰기 요청에 든다 |
| `ctl1` | (0.14.0) 세션 설정 — 권한 모드·모델·effort(§4-13) + `prompt_list` 의 `items[].modes`·`recent[].mode_set` · `prompt_decide` 의 `mode`(§4-13-2). 클라이언트가 알린 통로에서만 그 요청·칸을 받고, PC 는 알린 클라이언트의 응답 caps 에 **설정 "폰에서 세션 설정 바꾸기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한(§7)** 일 때만 되돌려 싣는다(`ctl_off`·`no_permission`). `session_ctl_set` 은 `xid1` 쓰기 요청에 든다. **개수**: 이 이름을 더한 Conoti 폰 앱의 caps 는 15개(`p2p1` 포함 16개) — 0.13.0 까지의 PC 는 16개를 **넘는** 목록을 통째로 무시하므로 다음 이름은 목록을 줄인 뒤에 더한다. 이 판부터 PC 는 32개까지 읽는다 |

### 8-2. 텍스트 전용 중계(계정 기기 · 계정 경로 통로)

계정 기기(출처 `account`)의 **중계 통로**, 그리고 기기 출처와 무관하게 서버가 계정 경로(`join v2`)로 연 통로(`open` 프레임의 `"via":"env"` — 낮추기 신호로만 쓴다)에서는 `att`·`att_get` 을 `relay_attachment_blocked` 로 거절하고(`need: "direct"` 를 함께 싣는다, `msg` 는 영어 고정 문구 — 화면 문구는 클라이언트가 코드로 고른다), 요청 하나가 64 KiB(PC 설정값)를 넘어도 같은 코드로 거절한다. 답·예약의 `atts` 는 직접 통로로 미리 올려 둔 이미지 id 면 된다. QR 기기는 중계에서도 첨부가 지금처럼 된다.

### 8-3. 직접 연결 켜짐 판정

직접 연결은 다음이 **모두** 참일 때만 쓴다(하나라도 거짓이면 `p2p1` 을 알리지 않고, `p2p_offer` 는 소켓을 만들기 전에 `p2p_off` 로 거절한다):

1. PC 빌드에 직접 연결 기능이 들어 있다(Cargo 기능 `p2p` — **기본 빌드에는 없다**)
2. PC 설정 "직접 연결 허용"이 켜져 있다(**기본 꺼짐**)
3. env 묶음 — 이 PC 가 **로컬로** 계정 환경 id·묶인 계정을 가지고 있고(계정 연결, `docs/REMOTE.md` §3), 이번 중계 연결의 host 에 `env_auth` 를 실었으며,
   `ready.env` 가 **그 로컬 환경 id 와 같다**. 서버 값만으로는 묶이지 않는다 — 다르거나(`env_mismatch`) 로컬 값이 없거나(`no_local_env`) v1 host 인데 서버가
   env 를 알리면(`v1_host`) 묶지 않고 이유를 남긴다. 계정 연결이 바뀌면(끊기·다른 환경으로 다시 등록) 다음 `ready` 까지 묶음을 내린다. 그리고 직접 연결을 끄지 않았다
   (`ready.p2p != 0`, 그 뒤 `note p2p_off` 없음 — 서버는 끄기만 할 수 있다). 계정에 묶이지 않은 PC 는 늘 꺼짐
4. 기기가 보류되지 않았고, 계정 기기면 마지막 허가증의 `p2p` 가 1

계정 PC 판정(caps `permit1`·`claim1`·`offer2`)도 3 의 로컬 조건(환경 id ∧ 묶인 계정)과 같은 한 함수로 한다.

### 8-4. 직접 연결 신호 (그 기기의 중계 Noise 통로 안 — 서버는 내용을 모른다, `p2p1` 을 서로 알 때만)

| 이름 | 방향 | 필드 | 뜻 |
|---|---|---|---|
| `p2p_offer` | 클라→PC rpc | `sid`(b64url 16B) · `sdp`(≤ 16,384) · `lan`(bool) · `v`(1) | `{sid}`. 거절: `p2p_off` · `busy`(이 기기 진행 중 1개·PC 전체 8개) · `rejected`(이 기기 분당 6·시간당 30 초과) · `bad_request`(SDP·`max-message-size` < 16,017) |
| `p2p_answer` | PC→클라 알림 | `{"ev":"p2p_answer","sid","sdp","lan"}` | |
| `p2p_cand` | 양방향 | `sid` · `c`[≤ 20, 각 ≤ 512B] · `end` | 시도당 64개까지 |
| `p2p_close` | 양방향 | `sid` · `why`(`timeout`·`failed`·`replaced`·`off`·`bye`) | 모르는 `sid` 도 성공 |
| `ping` | 클라→PC rpc, **직접 통로에서만** | `{}` | `{}` — 쉬는 동안 10초마다. PC 는 30초 동안 아무것도 못 받으면 닫는다 |
| `p2p_alive` | PC→클라 알림, **직접 통로에서만** | `{"ev":"p2p_alive"}` | 조각 여러 개로 오는 요청(사진 첨부 등)을 받는 동안 0.7초마다. 클라이언트는 직접 통로 수신으로만 세고(기다리던 `ping` 도 지운다) 화면에는 넘기지 않는다 — 큰 업로드 뒤에 줄 선 `ping` 이 늦게 닿아 직접 통로를 버리지 않게. 모르는 클라이언트는 버려도 된다 |

- SDP 는 `m=application … webrtc-datachannel` 하나·`a=fingerprint` sha-256 하나만. 후보는 `host`·`srflx`·`prflx` 만(`relay` 거절), 루프백·지정 안 된 주소·멀티캐스트·포트 < 1024 는 늘 버리고, 사설 주소(10/8 · 172.16/12 · 192.168/16 · 100.64/10 · 169.254/16 · fc00::/7 · fe80::/10 · `.local`)는 같은 네트워크 설정이 꺼져 있으면 버린다. **보내는 후보에도 같은 규칙**을 쓴다.
- 데이터 채널: `label="conoti-ai/1"`, 순서·신뢰, 미리 정한 id 0. 채널이 열리면 클라이언트가 1바이트 `0x00`(깨우기)을 보내고, PC 는 1바이트 `0x00`(준비 신호)을 첫 Noise 메시지가 올 때까지 200ms 마다(최대 3초) 보낸다. 클라이언트는 준비 신호를 받은 뒤에만 `0x02 ‖ pid ‖ Noise 첫 메시지`(§2, 연결 모드만 — `mode 0x01` 은 거절)를 보낸다. 1바이트 `0x00` 은 양쪽 모두 언제든 버리고, `0x00` 이 아닌 1바이트는 오류로 닫는다.
- 직접 통로 위 Noise 는 통로마다 따로다(중계 통로의 세션을 나눠 쓰지 않는다). 조각은 §2-1 과 같고, 상대 `max-message-size` 가 60,017 보다 작으면 16,000바이트 조각을 쓴다. 보내기 전에 한도를 넘는 프레임은 보내지 않는다.
- **직접 통로의 `hello`** 는 허가증을 싣지 않고 `{"p2p_sid": sid}` 를 싣는다. PC 는 그 `sid` 의 `p2p_offer` 가 **같은 기기의, 지금 열려 인사를 마친 중계 통로**에서 왔고 아직 쓰지 않았는지(1회용) 보고, 계정 기기면 마지막 허가증 통과가 16분 안인지 본다. 아니면 `permit` 으로 답하고 닫는다. 응답은 중계 `hello` 와 같은 모양(+ caps 클라이언트 필드).
- 직접 통로에서는 요청마다 실효 권한을 다시 계산하고, 그 기기를 **해제·보류하거나 권한을 낮추거나 허가증 재확인이 16분을 넘으면 곧바로 닫는다**(`p2p_close{why:"off"}` 를 중계 통로로 알린다). 중계 연결이 끊기면 직접 통로도 닫는다.
- 바뀜 알림(`{"ev":"changed"}`)은 직접 통로가 열린 기기에는 그 통로로만 보낸다. 응답은 요청이 온 통로로 돌려준다.

### 8-5. 중계 송신 대기열

PC 가 중계로 보낼 것이 쌓이면(느린 업링크) 대기열이 상한(기본 16 MiB, PC 설정값)에서 보내기를 기다리고, 문턱(기본 8 MiB, PC 설정값)을 넘는 동안 새 요청은 처리하지 않고
`busy` 로 답한다(옛 폰도 `att_get` 에서 받던 코드). 인사·`permit_refresh`·`unpair`·직접 연결 신호·`ping` 은 늘 받는다.
