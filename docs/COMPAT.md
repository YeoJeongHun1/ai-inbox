# 운영 코노티 호환 (Conoti AI — 0.10.0 기준, 당시 이름 AI Inbox)

코노티 앱은 스토어 심사를 거쳐야 바뀌고, Conoti AI(데스크톱 앱)는 바로 배포할 수 있다.
그래서 **Conoti AI 가 스토어에 나간 코노티를 맞춘다.** 이 문서는 그 기준(최소 지원 버전)·폰이 실제로 보내고 읽는 것(계약)·
0.8.0 → 0.10.0 에서 바뀐 것의 판정·그것을 지키는 시험을 적는다. 규격 정본은 [RELAY.md](RELAY.md).

## 1. 호환 정책 — 최소 지원 버전

**Conoti AI 는 스토어에 배포된 코노티의 AI 작업(종단간 중계) 최소 지원 버전을 유지한다.**

| 항목 | 값 |
|---|---|
| 최소 지원 폰 | **코노티 1.5.0** — AI 작업이 처음 들어간 버전. 1.4.x 이하에는 이 기능이 없다 |
| 지원하는 폰 | 1.5.0 · 1.6.0 · **1.7.x** — 모두 아래 §2 계약으로 동작. 1.7.x 는 `hello.p.caps` 로 알린 통로에서만 새 메서드를 더 쓴다(§6 · RELAY.md §8-1) |
| 예약·태그를 쓰는 폰 | 새 메서드는 `hello.version` 이 0.10.0 이상일 때만 부른다 |
| 중계 규격 | `join v:1` · Noise IKpsk2 — 암호 규약·`relay-vectors.json` 은 0.8.0 그대로 |

규칙:

1. **기존 rpc 응답의 필드는 이름·타입·의미를 바꾸지 않는다.** 필드는 추가만 하고, 추가한 필드는 폰이 몰라도 되는 것이어야 한다(§3).
2. 새 메서드·새 인자·새 오류 코드는 **새 폰이 스스로 꺼낼 때만** 나온다. 옛 폰은 아예 부르지 않는다.
3. 폰의 응답 형태가 바뀌어야만 풀리는 일은 폰 쪽 배포가 필요한 일로 분류해 알린다(§5) — PC 에서 옛 폰을 깨뜨려 해결하지 않는다.
4. 이 규칙은 시험이 지킨다(§4). 응답을 바꾸는 변경은 시험이 깨지고, 그때 §3 표와 `ADDED` 목록을 사람이 고친다.
5. 최소 지원 버전을 올리려면(옛 폰 정리) 그 폰이 스토어에서 내려가고 사용자 대부분이 새 버전이 된 뒤에만 한다.

## 2. 폰이 실제로 보내고 읽는 것 (계약)

기준은 코노티 **1.6.0** 의 AI 작업 클라이언트다. 1.5.0 은 여기서 `quote`·`agent`·PC 별칭·`reply` 재시도만 뺀 부분집합이다.

### 2-1. 폰이 보내는 rpc

| rpc | 폰이 보내는 값 `p` | 폰이 읽는 응답 `r` |
|---|---|---|
| `hello` | `{name, app, ticket?, acct}` (페어링 전엔 ticket 없음) | `desktop`(문자열) · `can_reply` · `can_manage` — `version` 등은 읽지 않는다 |
| `sessions` | `{filter}` — `all`·`unread`·`attention`·`active`·`archived` | `items[]` · `unread` · `attention` · `active` · `can_manage` · `archived?` · `tidy_short?` · `tidy_idle?` |
| `chat` | `{sid, before?, limit}` | `session` · `turns[]` · `has_more` · `replies[]` |
| `turn` | `{id}` | `id sid title markdown status needs_input prev_id next_id` |
| `read` | `{ids}` 또는 `{sid}` | (값을 읽지 않는다) |
| `reply` | `{sid, turn_id?, text, rid, atts?, quote?}` (`quote` 는 1.6.0 부터) | `rid text state note at atts quote` |
| `att` · `att_get` | `{rid, i, data}` · `{id, size: thumb\|view}` | `id w h bytes` · `id mime w h data` |
| `manage` · `tidy` | `{op, sids}` · `{kind}` | `n deleted? skipped?` · `n` |
| `unpair` | `{}` | (읽지 않는다) |

폰이 읽는 세부 필드 — 세션 행: `id name named project dir branch live pinned model turns unread attention active last_status last_needs_input preview preview_ai last_at archived agent`.
대화 머리: `id name named project dir branch live model cost_usd turns unread can_reply reply_block channel pinned archived agent`.
요청 말풍선: `id seq origin peer via_phone mid_turn prompt_at prompt slash status needs_input pending_bg summary response step ended_at duration_ms tool_calls files agents out_tokens model unread starred atts quote`.

푸시: 폰은 `hello` 에 푸시 티켓을 실어 보내고, 알림은 서버가 보낸다(`data.type = "ai_relay"`). PC 가 보내는 `{"ev":"changed"}` 를 받으면 목록을 다시 읽는다.
폰은 응답 오류를 `err`(코드)·`msg` 로만 다루고, 코드 중 `unpaired`·`account`(연결을 지움) · `rejected`·`not_found`·`bad_request`(문구·재시도 판단) 만 구별한다. 모르는 코드는 일반 실패다.

### 2-2. 폰이 응답을 읽는 규칙

폰은 응답을 **거의 전부 관대하게** 읽는다: 문자열·숫자·불리언 자리에 다른 타입이 오면 기본값(없음 · 0 · 거짓 — 불리언은 `true` 일 때만 참)으로, 시각은 읽지 못하면 없음으로 둔다.
따라서 **모르는 필드는 무시되고, null·새 enum 문자열(`origin`·`status`·`state`)은 예외 없이 기본 처리**된다(`origin` 은 `peer`·`channel` 만 구별, 그 밖은 "나" · 모르는 답 `state` 는 원문을 그대로 표시).
예외를 낼 수 있는 곳은 아래 **형식이 고정된 자리**뿐이다 — 이 자리의 타입은 유지해야 한다.

| 자리 | 허용 형식 |
|---|---|
| `sessions.items`·`chat.turns`·`chat.replies`·`manage.deleted`·`manage.skipped` | 리스트 또는 없음 |
| `chat.session` | 객체 또는 없음 |
| `hello.desktop` | 문자열 또는 없음 |
| 응답 봉투 `id` | 정수 |

## 3. 0.8.0 → 0.10.0 변경 판정

판정: **(가)** 무해 — 선택 필드·폰이 안 부르는 것 · **(나)** 위험 가능 — 폰 화면과 어긋날 수 있음 · **(다)** 확실한 비호환.
0.8.0 = 공개 기준(커밋 5ad691f). 0.9.x 는 내부 버전이라 함께 묶어 본다.

| 변경 | 옛 폰(1.5.0·1.6.0)에 미치는 영향 | 판정 |
|---|---|---|
| `hello`·`sessions` 응답에 `can_schedule` | 안 읽는 필드 | 가 |
| `sessions.items[]` 에 `ended`·`tags`·`sched_n`·`sched_held`·`perm`·`sched_warn` (`ended`·`perm` 은 null 일 수 있음) | 안 읽는 필드 — 폰은 필드별로 관대하게만 읽는다(§2-2) | 가 |
| `chat.session` 에 `sched_n`·`sched_held`·`tags`, 요청에 `tags` | 안 읽는 필드 | 가 |
| 새 메서드 `sched_*`(6)·`tag_list`·`tag_set` · 새 인자 `sessions.tag`·`chat.tags/any` · 새 오류 `conflict` | 옛 폰은 부르지 않는다(`hello.version` 이 0.10.0 이상인 새 폰만 부른다) | 가 |
| `hello.version` 값이 `0.10.0` | 옛 폰은 읽지 않는다 | 가 |
| 요청 `origin` 에 새 값 `sched`(예약 전송으로 들어간 말) | 폰은 `peer`·`channel` 외를 "나"로 그린다(시험으로 고정) | 가 |
| 예약이 넣은 대기열 줄(`sched` 표식 — PC 예약은 `device='desktop'`, 폰 예약은 그 기기) | 폰의 `replies` 는 예약 줄을 싣지 않는다 — 폰에 안 보인다 | 가 |
| 예약 권한 보강(보안 점검): 폰은 **자기가 만든 예약만** `sched_edit`·`sched_cancel`(그 밖은 `rejected`) · 예약 권한 없는 기기의 `sched_list` 는 남이 만든 예약의 `text`·`atts` 를 비움 · 기록 관리 없는 기기의 `tag_list` 는 보관 세션에만 있는 태그를 뺌 · 폰 한 대 24시간 예약 생성 100개 · 폰의 `sched_act send` 는 그 기기의 폰 답 줄(넣기 직전 재검사·확인·해제 회수, 머리말도 폰 답) · 예약 줄의 PC 확인 대기는 3시간에 거두고 held · 회차 키는 폰 rid 가 못 쓰는 형식 | 옛 폰은 `sched_*`·`tag_list` 를 부르지 않는다. 필드·타입은 그대로(값만 줄임), 새 오류 코드·상태값 없음 | 가 |
| 푸시 본문에 예약 알림용 선택 필드 `k` | 운영 서버는 본문을 `dict` 로 받아 `k` 를 읽지 않는다(200·일반 문구). 새 서버가 모르는 값으로 400 이면 PC 가 `k` 없이 한 번 더 보낸다. 폰이 받는 알림 데이터는 그대로다 | 가 (아래 주의) |
| 결과 푸시(예약 아님) | 본문 `{"ticket"}` 그대로 — `k` 없음 | 가 |
| 답 대기열 규칙(폰 말 10분 시계 · 받은 뒤 3시간 상한 · 승인 대기 정지) | **바뀌지 않았다** — 예약 전송 줄만 발사 시각 기준 3시간·승인 대기 10분을 따로 갖는다 | 가 |
| `manage delete`·`tidy` 가 걸려 있는 예약이 있는 세션을 남김(`skipped` 이름 목록) | 응답 모양 그대로. 폰은 "작업 중이거나 보낼 말이 남아 남겼어요"로 안내 — 예약이 남은 경우도 같은 문구 | 가 (문구만 다소 부정확) |
| **이력 보관 세션(/clear 뒤 보관)이 폰 목록엔 들어 있는데 배지 합(`unread`·`attention`·`active`)에서 빠짐** | 폰은 배지와 항목을 나란히 그린다 → 배지(3)가 항목 합(5)보다 작아짐 | **나 → 고침** |
| /clear 로 끝난 세션이 기본 설정에서 37일 뒤 이 앱의 사본과 함께 폰 목록에서도 사라짐 | 응답 모양은 그대로 — 목록에서 사라질 뿐(별표·고정·이어 쓴 세션은 지우지 않음) | 가 (동작 변경 — CHANGELOG 에 적음) |
| DB v10 → v14 마이그레이션(새 표·열, 단계마다 `.bak-v…` 사본) | 폰과 무관 — 0.8.0 에서 올라온 DB 로도 같은 응답을 내는지 시험한다 | 가 |
| (0.12.0) `turn.markdown` 문서 구성이 턴 카드 6칸(질문·이해·결과·응답 필요·과정·비용)으로 바뀜 — 훅 이벤트 절·14행 정보 표 제거 | 폰은 마크다운을 해석하지 않고 그대로 그린다. 필드 이름·문자열 타입·첫 줄 `# 제목` 은 그대로(시험이 본다) | 가 |
| (0.12.0) `turn.markdown` 을 결과 먼저로 — 결과(요약) · 응답 필요 · 결과 상세 · 원인(밝혔을 때만) · 과정(요약 → 상세) · 질문 · 이해 · 비용 · 이어진 요청 | 위와 같다(첫 줄 `# 제목` 그대로 — 0.8.0 기준선은 바꾸지 않았다). 새 구성은 공용 시험값 `tests/fixtures/turn_doc_vectors.json` 으로 doc.rs·markdown.ts 가 글자 단위로 같은지 본다. 목록 `preview` 는 같은 자리·같은 문자열 타입에 결과 요약(모델 → Claude Code 요약 → 규칙)을 싣는다 — 기준선 사례(요약 있음)는 값이 같다 | 가 |
| (0.12.0) `turn.markdown` — 모델 요약 글은 서식 글자를 escape 한 일반 글(그림·링크·HTML 없음), 600KB 를 넘으면 끝에서 바이트로 자르지 않고 절마다 앞쪽 우선(결과·응답 필요·질문 앞부분은 남기고 결과 상세 → 원인 → 과정 순으로 줄 단위, 끊긴 코드 울타리는 닫음) | 필드 이름·문자열 타입·첫 줄 `# 제목` 그대로. 상한 안의 문서는 `doc::build` 와 바이트까지 같다(시험). 0.8.0 기준선은 바꾸지 않았다 | 가 |
| (0.12.0) `Sched` 에 `by`(`desktop`\|`phone` — 기기 식별자 없음) | 옛 폰은 `sched_*` 를 부르지 않거나(1.5.0) 모르는 키를 무시한다. 기존 `Sched` 키 20개는 이름·값 그대로(시험의 `SCHED_KEYS` 가 키 목록을 고정) | 가 |
| (0.12.0) 예약 메서드 거절 프레임 최상위에 `reason_code`(여섯 값, RELAY §4-3) | `err`·`msg` 는 예전 그대로 — 옛 폰은 `msg` 판별을 계속 쓴다. 예약 밖 메서드·사유 없는 거절의 프레임은 바이트까지 그대로(시험). 0.8.0 기준선 대본은 예약을 부르지 않아 `ADDED` 는 바뀌지 않는다 | 가 |
| (0.12.0) 거절한 폰 답(답 허용 꺼짐·없는 세션·막힌 세션)을 **저장하지 않는다** — `reply` 응답은 예전과 같은 `Reply`(`state:"rejected"`·`note`·`atts:[]`·`quote:null`), 같은 `rid` 재전송은 다시 판정 · `chat.replies` 에 7일 넘은 거절을 싣지 않음 · 기기별 거절 줄 100개 상한·없는 세션의 거절 줄 정리 | 응답 모양·필드·상태값 그대로(기준선 `reply_no_session` 이 그대로 통과). 거절 말풍선은 보낸 그 화면에서만 보이고 다시 불러오면 사라질 수 있다 | 가 (값만 줄임) |
| Noise·프레임·`join`·`relay-vectors.json`·핸드셰이크·페어링 | 바뀌지 않았다(`git diff` 로 확인) | 가 |

**(다) 확실한 비호환은 없다.**

주의(가 이지만 알아 둘 것):

- 예약이 못 전달됐을 때 옛 **서버**(운영)는 예약 알림도 "새 결과가 도착했어요"로 보낸다 — 열어 보면 새 결과가 없다. 오류·크래시는 없고 문구만 부정확하다. 세분화된 문구는 서버가 `k` 를 알아야 하므로(서버 배포, 심사 불필요) 아래 §5 의 폰·서버 쪽 일이다.
- `hello.version` 은 폰이 새 기능을 켜는 유일한 신호다. 기능 목록(capabilities)은 없다 — 옛 폰은 새 기능을 몰라서 응답을 내려 줄 것도 없다(필드 추가뿐이라 다운그레이드 모드가 필요 없었다).

### 고친 것

`sessions` 응답의 배지 수(`unread`·`attention`·`active`)를 **폰용 개수**(`api::counts_on`, 이력 보관 세션 포함)로 낸다. PC 화면·트레이 배지는 그대로(`counts_of`, 보관 세션 제외).
0.9.0 이 이력 보관 세션을 PC 개수에서 빼면서 폰 목록과 어긋났다 — 0.8.0 과 같은 값으로 되돌렸다.

### 0.12.0 기기 권한·승인·전송 계층(RELAY.md §7·§8) 판정

| 변경 | 옛 폰(1.5.0·1.6.0)에 미치는 영향 | 판정 |
|---|---|---|
| **새로 연결하는 기기의 기본 단계 = 보기만**(QR 기기 포함 — 허용 창에서 사람이 종류를 고르고 단계를 올린다) | 옛 폰도 새로 연결하면 처음엔 답을 못 보낸다 — PC 허용 창이나 설정에서 "답 보내기"로 올리면 `hello`·`sessions`·`chat` 의 `can_reply` 로 바로 답 화면이 열린다. 이미 연결된 기기는 바뀌지 않는다 | **동작 변경(명시)** — CHANGELOG·허용 창에 적는다 |
| `hello`·페어링 응답에 `level`·`kind_confirmed`·`caps` | **`hello.p.caps` 를 보낸 클라이언트에게만** 싣는다 — 옛 폰은 caps 를 보내지 않으므로 응답이 0.10.1 과 바이트 그대로(`hello` 는 `net_tests::golden_v1_bytes_old_phone_session` 이 글자 단위로, 페어링 응답은 `client::tests::pairing_uses_window_level_and_kind` 가 필드·순서로 고정) | 가(옛 폰에겐 변화 없음) |
| `can_reply`·`can_manage`·`can_schedule` 이 **실효 권한** | QR 기기(옛 폰의 모든 기기)는 저장한 값 그대로 — 값이 같다. 계정 기기만 상한·보류로 낮아진다(옛 폰은 계정 기기가 될 수 없다) | 가 |
| 새 메서드 `devices`·`device_set`·`offer_bind`·`claim`·`env_enroll`·`permit_refresh`·`p2p_offer`·`p2p_cand`·`p2p_close`·`ping`(직접 통로만), 새 오류 `permit`·`p2p_off`·`relay_attachment_blocked`(+ `need`) | 옛 폰은 부르지 않고(허가증·caps 도 보내지 않는다) 받지 않는다. `p2p_*`·`ping` 은 caps `p2p1` 을 서로 알 때만 처리하고, 옛 폰이 보내면 예전처럼 `unknown_method` | 가 |
| 요청 봉투의 `x`(재전송 표지) | caps `xid1` 를 보낸 통로만 읽는다 — 옛 폰이 보내도 예전처럼 매번 처리 | 가 |
| 중계 처리 구조(0.5초 읽기 폴링 → 사건 채널) | 프레임 모양·순서 그대로(`{"t":"d","ch","d"}` 키 순서까지), 바뀜 알림이 더 빨리 갈 뿐 | 가 |
| 직접 연결(WebRTC) | 기본 빌드에 없고 설정도 기본 꺼짐 — 옛 폰에겐 해당 없음 | 가 |
| 예약 `run.reason` 에 `server_revoked`·`permit_stale` | 계정 기기의 예약에만 생긴다(옛 폰은 계정 기기가 아니다) | 가 |
| 기기 이름 표준화(보이지 않는 글자 제거 · 빈 이름 = "이름 없는 기기") | PC 쪽 표시만 — 폰에 보내지 않는다 | 가 |
| DB v15(기기 표에 열 추가 · 접속 기록 표, `.bak-v14` 사본) | 기존 기기의 세 권한 값은 그대로(시험이 v14 픽스처에서 확인) | 가 |
| 코노티 계정 연결(REMOTE.md) — host 의 `env_auth`·`links`, `ready` 새 필드, `note` | 계정에 등록한 PC 의 **서버 쪽 프레임**만 바뀐다. 폰이 받는 `ready`·`d` 는 그대로이고, 계정이 없으면 host 도 0.10.1 바이트 그대로(`account_tests::enroll_permit_connect_unlink_end_to_end` 끝부분 · 골든 시험) | 가 |
| caps 값 `permit1`·`claim1`·`admin1`·`offer2`, `permit` 오류 `msg` 앞머리 `<사유 코드>: ` | caps 를 보낸 클라이언트·허가증을 보낸 클라이언트에게만 | 가 |
| 중계 송신 대기열이 문턱(PC 설정값)을 넘는 동안 새 요청에 `busy`(인사·끊기는 늘 받음) | 옛 폰도 `att_get` 에서 받던 코드 — 다른 메서드에서는 모르는 코드라 일반 실패로 `msg`("잠시 뒤 다시")를 보인다. 느린 업링크에서 큰 응답이 쌓일 때만 생기고, 필드·응답 모양은 그대로 | 가(실패 문구만) |
| `x` 기억에 `permit_refresh` 포함 · env 묶음은 `ready.env` 를 PC 로컬 환경 id 와 대조 · 계정 경로(`open.via="env"`) 통로 텍스트 전용 · 같은 계정 클라이언트의 두 번째 행 거절 | 모두 caps·허가증·계정 경로를 쓰는 새 클라이언트와 서버 쪽 판정에만 닿는다 — 옛 폰은 QR 경로(via 없음)로만 붙고 `x`·허가증을 보내지 않는다 | 가 |

`compat_tests.rs` 의 `ADDED` 목록은 0.12.0 에서 **늘지 않았다** — 위 새 필드는 모두 caps 를 보낸 새 클라이언트에게만 나가므로 옛 폰 재현(0.8.0 기준선 대조)에는 나타나지 않는다. caps 없이도 새 필드를 싣게 바꾸면 이 시험과 골든 바이트 시험이 함께 깨진다.

### 0.13.0 세션 스킬(`docs/SESSION-SKILL.md`) 판정

| 변경 | 옛 폰(1.5.0·1.6.0)에 미치는 영향 | 판정 |
|---|---|---|
| PC → 폰 알림 `{"ev":"focus","sid","rid"}`(RELAY §4-5) | `hello.p.caps` 에 `focus1` 을 실은 통로에만 간다 — 옛 폰은 caps 를 보내지 않아 받지 않는다(받더라도 폰은 `ev` 가 `changed` 일 때만 반응하고 모르는 `ev` 는 무시한다). 시험 `relay::client::focus_tests` 가 옛 폰·다른 기기에 0 프레임임을 본다 | 가 |
| caps 이름 `focus1` | 클라이언트만 알린다 — PC 의 `hello.r.caps` 에는 싣지 않으므로 caps 를 보낸 새 클라이언트의 응답도 바이트 그대로(옛 폰 `hello` 바이트는 위 시험이 함께 고정) | 가 |
| 세션 정리(보관) | 원래 있던 보관 동작이다 — `sessions` 결과가 정리한 만큼 줄 뿐 필드·모양은 그대로. 새 활동이 오면 목록으로 돌아온다 | 가 |
| 화면 옮기기 뒤 그 요청을 읽음·알림 완료로 | 그 폰 답으로 시작된 요청 하나의 `read_at`·알림 여부만 — 응답 필드 그대로 | 가 |
| 새 메서드 `session_list`·`session_tidy`·`session_undo`(RELAY §4-6), 새 caps 이름 `sess1` | **`hello.p.caps` 에 `sess1` 을 실은 통로에서만** 받는다 — 옛 폰·`sess1` 을 알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method` 프레임(`relay::client::sess_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 `sess1` 을 **알린 클라이언트의 `hello.r.caps` 에만** 되돌려 싣는다 — 옛 폰 `hello` 바이트·caps 를 보냈지만 `sess1` 이 없는 클라이언트의 caps 는 그대로(같은 시험 · 기존 골든 바이트 시험) | 가 |
| 옛 PC(0.13.0 이전)에 새 폰이 `session_*` 를 보냄 | 옛 PC 는 `sess1` 을 되돌려 알리지 않으므로 폰은 부르지 않는다. 불러도 옛 PC 는 `unknown_method` — 폰은 이 화면을 숨긴다 | 가 |
| 재전송 기억(`x`)에 `session_tidy`(실행)·`session_undo` | caps `xid1`·`sess1` 을 모두 알린 새 클라이언트에게만 닿는다 | 가 |
| 가산 필드(RELAY §4-6-1): 요청 `detail: true` → `session_list` 의 `tidy`, 미리보기의 `groups`·`kind`·`keep` · 요청 `scope: "recommended"` → 권장 고르기와 응답 `scope`·`empty` | 새 caps 없이 **요청이 청할 때만** 싣는다 — 청하지 않은 요청(옛 폰)의 응답은 칸·바이트 그대로(`relay::sess_rpc::tests::old_requests_keep_the_exact_shape_and_bytes` + 기존 칸 고정 시험). 이 칸을 모르는 PC 는 요청 칸을 무시하고 예전 응답을 준다 — 새 폰은 응답에 `tidy`·`groups`·`scope` 가 있을 때만 새 화면을 쓴다 | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다(옛 폰의 요청·응답에 새 필드 없음 — 새 메서드는 `sess1` 통로에서만 열린다).

### 0.13.0 음성 대화 받아쓰기(RELAY §4-7) 판정

| 변경 | 옛 폰(1.5.0·1.6.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `voice_transcript`, 새 caps 이름 `voice1` | **`hello.p.caps` 에 `voice1` 을 실은 통로에서만** 받는다 — 옛 폰·`voice1` 을 알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method` 프레임(통로 유지 · `relay::client::voice_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 켜짐 ∧ 그 기기 답 보내기) 되돌려 싣는다 — 옛 폰 `hello` 바이트·`voice1` 이 없는 클라이언트의 caps 는 그대로(같은 시험 · 기존 골든 바이트 시험) | 가 |
| 새 폰이 옛 PC(0.13.0 미만 — 0.12.x·0.10.1)에 `voice_transcript` | 옛 PC 는 `voice1` 을 되돌려 알리지 않으므로 폰은 보내지 않는다. 보내도 `call_on` 마지막 갈래가 `unknown_method` 를 돌려주고 통로를 닫지 않는다(호환 시험 `compat_driver.rs` 의 `no_such_method`) — 폰은 그 대화 동안 그 PC 로 더 보내지 않는다 | 가 |
| 거절 프레임 최상위 `reason_code`(`voice_off`·`no_permission`·`paused`·`session_blocked`·`limit`) | `voice1` 통로에서 이 메서드를 부른 새 클라이언트에게만 | 가 |
| 받은 받아쓰기의 저장 | 새 표(`voice_note`·`voice_turn`)에만 — `turn` 표에 섞지 않아 폰의 `chat`·`sessions`·`turn`·배지 수가 바이트 그대로(같은 시험이 저장 전후 `chat` 응답을 대조) | 가 |
| 다음 요청에 붙인 참고 블록을 말풍선·문서에서 뗌 | 붙인 뒤에 생긴 요청의 `prompt` 글만 짧아진다(블록이 없던 예전 요청·필드·모양은 그대로) — 새 필드(노트 번호)는 PC 화면에만 싣고 폰 말풍선에는 싣지 않는다(`voice::tests::desktop_and_phone_views_…`) | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다.

### 0.14.0 구독 사용량 보기(RELAY §4-8) 판정

| 변경 | 옛 폰(1.5.0·1.6.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `usage_get`, 새 caps 이름 `usage1` | **`hello.p.caps` 에 `usage1` 을 실은 통로에서만** 받는다 — 옛 폰·`usage1` 을 알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method` 프레임(통로 유지 · `relay::client::usage_get_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 "사용량 표시" ∧ "폰에도 보이기") 되돌려 싣는다 — 옛 폰 `hello` 바이트·`usage1` 이 없는 클라이언트의 caps 는 그대로(같은 시험) | 가 |
| 새 폰이 옛 PC(이 기능 전)에 `usage_get` | 옛 PC 는 `usage1` 을 되돌려 알리지 않으므로 폰은 부르지 않는다. 불러도 `unknown_method`(통로 유지) | 가 |
| 거절 프레임 최상위 `reason_code`(`usage_off`) | `usage1` 통로에서 이 메서드를 부른 새 클라이언트에게만 | 가 |
| 끝난 창을 더 새 관측이 다시 보고하지 않으면 `null`(5시간 한도가 없는 플랜 — 예전엔 `reset:true` 로 남았다) | 응답 모양·필드·`usage1` 통로 규칙은 그대로 — 창이 `null` 인 응답은 처음부터 규격에 있었다(§4-8). 폰은 `null` 창을 이미 "값 없음"으로 받는다(`usage::tests::claude_reading_drops_an_ended_…` · `relay::client::usage_get_tests`) | 가 |
| 읽기 전용 · 바뀜 알림 없음 | 저장·`changed` 없음 — 다른 응답에 미치는 영향 없음 | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다.

### 0.14.0 이미지 위임 허용·거부(RELAY §4-9) 판정

| 변경 | 옛 폰(1.5.0·1.6.0·1.7.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `img_requests`·`img_decide`, 새 caps 이름 `imgreq1` | **`hello.p.caps` 에 `imgreq1` 을 실은 통로에서만** 받는다 — 옛 폰·`imgreq1` 을 알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method` 프레임(통로 유지 · `relay::client::img_phone_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 ∧ 기기 관리 권한) 되돌려 싣는다 — 옛 폰 `hello` 바이트·`imgreq1` 이 없는 클라이언트의 caps 는 그대로(같은 시험) | 가 |
| 새 폰이 옛 PC(이 기능 전)에 `img_requests` | 옛 PC 는 `imgreq1` 을 되돌려 알리지 않으므로 폰은 부르지 않는다. 불러도 `unknown_method`(통로 유지) | 가 |
| 거절 프레임 최상위 `reason_code`(`img_off`·`no_permission`·`not_found`·`img_closed`·`img_expired`·`img_digest`·`img_gate`·`paused`·`session_blocked`) | `imgreq1` 통로에서 이 메서드를 부른 새 클라이언트에게만 | 가 |
| 바뀜 알림 `{"ev":"changed"}` 가 이미지 요청 대기 목록이 바뀔 때도 나감 | 기존 알림과 같은 프레임 · 같은 간격(3초) — 옛 폰은 지금 화면을 다시 받을 뿐 | 가 |
| 푸시 `k:"allow"`·`"allow_long"` + `pc` | `imgreq1` 을 알린 적 있는 기기 관리 권한 기기의 티켓에만 보낸다 — 옛 폰 앱(이 값을 모름)에는 가지 않는다. 서버는 이미 이 두 값을 받는다(응답 대기 알림 통) | 가 |
| 이미지 상태 파일(`image-jobs/<id>.json`)의 `decided_by`·`decided_dev` | 값이 있을 때만 쓴다(없으면 예전 바이트) · MCP 도구 응답(`tool_result`)에는 싣지 않는다 | 가 |
| 이미지 "항상 허용" — `img_requests` 의 선택 칸 `auto_allow`, `recent[]` 의 선택 칸 `auto` | 항상 허용이 켜져 있거나 멈췄을 때만 `auto_allow` 를, 항상 허용으로 허용된 요청에만 `auto:true` 를 싣는다(그때 `by` 는 기존 값 `desktop` — `by` 의 값은 늘리지 않는다). 항상 허용을 쓰지 않으면 응답 바이트가 예전과 같다(`image_auto_tests` 가 대조). 폰이 이것을 바꾸는 메서드는 없다 | 가 |
| 항상 허용 `auto_allow` 의 가산 칸 `forever` · `unlimited` · `rate_off`(이미지·작업 위임) | 사용자가 무기한·무제한·과속 방지 끄기를 고른 때만 싣는다(고르지 않으면 예전 바이트 — `image_auto_tests`·`delegate_auto_tests` 가 대조). 옛 폰을 위해 기존 칸은 유한한 값: 무기한이면 `until` null · `left_s` 9999시간, 무제한이면 `cap` = 하루 실행 상한 | 가 |
| 푸시 `k:"img_auto_pause"`·`"img_auto_end"` | `imgreq1` 을 알린 적 있는 기기 관리 권한 기기의 티켓에만(위 `allow` 와 같은 받는 기기·간격·하루 상한). 서버가 이 값을 받기 전에는 400 — PC 는 다시 보내지 않고 다른 알림에 영향 없음 | 가 |
| 이미지 상태 파일의 `auto_note`, `decided_by:"auto"` | 값이 있을 때만 쓴다 · MCP 도구 응답에는 싣지 않는다 · 폰 `items` 에도 싣지 않는다 | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다.

### 0.14.0 세션 명령 — 대화 압축·비우기(RELAY §4-12) 판정

| 변경 | 옛 폰(1.5.0·1.6.0·1.7.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `cmd_list`·`cmd_run`, 새 caps 이름 `cmd1` | **`hello.p.caps` 에 `cmd1` 을 실은 통로에서만** 받는다 — 옛 폰·`cmd1` 을 알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method` 프레임(통로 유지 · `relay::client::cmd_phone_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 ∧ 기기 관리 권한) 되돌려 싣는다 — 옛 폰 `hello` 바이트·`cmd1` 이 없는 클라이언트의 caps 는 그대로(같은 시험) | 가 |
| 새 폰이 옛 PC(이 기능 전)에 `cmd_list` | 옛 PC 는 `cmd1` 을 되돌려 알리지 않으므로 폰은 부르지 않는다. 불러도 `unknown_method`(통로 유지) | 가 |
| 거절 프레임 최상위 `reason_code`(`cmd_off`·`no_permission`·`not_found`·`cmd_codex`·`cmd_terminal`·`cmd_busy`·`cmd_running`·`cmd_pending`·`cmd_nofolder`·`cmd_stale`·`cmd_limit`·`paused`·`session_blocked`) | `cmd1` 통로에서 이 메서드를 부른 새 클라이언트에게만 | 가 |
| 바뀜 알림 `{"ev":"changed"}` 가 세션 명령 시작·끝에도 나감 | 기존 알림과 같은 프레임 · 같은 간격 — 옛 폰은 지금 화면을 다시 받을 뿐 | 가 |
| 비우기로 생긴 새 세션 · 옛 세션의 `ended` | 터미널에서 /clear 한 것과 같은 세션 모양(기존 선택 필드 `ended` 그대로) | 가 |
| 폰 caps 수 | 새 폰이 아는 이름을 모두 실으면 16개다(`p2p1`·`perm2` 포함) — PC 는 16개를 **넘으면** 목록을 통째로 무시하므로(이 판과 옛 PC 모두) 지금이 상한이다. 다음 caps 는 폰이 PC 의 `hello.version` 을 보고 골라 싣거나 묶음 이름으로 더해야 한다 | 주의 |

### 0.14.0 세션 설정 — 권한 모드·모델·effort(RELAY §4-13) 판정

| 변경 | 옛 폰(1.5.0·1.6.0·1.7.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `session_ctl_get`·`session_ctl_set`, 새 caps 이름 `ctl1` | **`hello.p.caps` 에 `ctl1` 을 실은 통로에서만** 받는다 — 옛 폰·알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method`(통로 유지 · `relay::client::ctl_phone_tests` 가 `Runner::call` 옛 폰 입구까지 대조). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 ∧ 기기 관리 권한) 되돌려 싣는다 — `ctl1` 이 없는 클라이언트의 caps 는 그대로(같은 시험) | 가 |
| `prompt_list` 의 `items[].modes`·`recent[].mode_set`, `prompt_decide` 의 `mode` | `ctl1` 통로에서만 싣고 받는다 — 알리지 않은 통로의 `prompt_list` 바이트는 그대로(`relay::perm_rpc::tests::ctl1_adds_modes_without_changing_other_bytes`). 옛 PC 는 `prompt_decide` 의 모르는 칸을 무시하므로(한 번 허용으로 바뀜) 폰은 응답 caps 에 `ctl1` 이 있을 때만 `mode` 를 싣는다 | 가 |
| 거절 `reason_code` `ctl_off`·`ctl_value`·`perm_mode`(+ 기존 `no_permission`·`not_found`·`paused`·`session_blocked`) | `ctl1` 통로에서 이 메서드·칸을 쓴 새 클라이언트에게만 | 가 |
| 응답 파일(`prompts/<id>.res.json`)의 가산 칸 `mode` | 앱과 훅은 같은 실행 파일이다. 모드 칸이 없는 응답의 바이트는 예전과 같다(`prompt_hook::tests::mode_field_is_additive_in_the_response_file`) · 칸을 모르는 옛 훅은 그 응답을 버리고(허용 안 됨) 카드는 "전달되지 않았습니다"로 바뀐다 | 가 |
| PC 의 caps 형(u16 → u32)·목록 상한(16 → 32) | 이름·바이트 규격은 그대로. 17~32개 목록도 이 판부터 읽는다(옛 PC 는 여전히 16개 넘으면 무시) | 가 |
| 세션 설정 보기의 가산 칸 `term`·`live`·`last_live`, `session_ctl_set` 응답의 `applied`·`reason`·`via`(바로 넣기) | 새 caps 이름 없음 — 같은 `ctl1` 응답에 칸만 더한다(없는 칸은 싣지 않음 · 기존 칸 값·뜻은 그대로 · `relay::ctl_rpc::tests::set_saves_with_the_phone_mark_and_checks_pause_block_and_values`). 옛 폰은 모르는 칸을 무시하고 예전처럼 "다음 이어 실행부터"로 보인다(실제로는 바로 들어갔을 수 있음 — 사실과 다른 쪽은 "늦게 먹는다"는 안내뿐). 옛 PC 응답에는 칸이 없다 — 새 폰은 `applied` 가 없으면 "다음 이어 실행부터"로 읽는다 | 가 |
| 세션 설정 보기의 가산 칸 `ide_ext`(VS Code 계열 IDE 터미널의 확장 연결 — `ok`·`missing`·`untracked`·`no_shell_integration`·`unreadable`), `via` 의 새 값 `ide`, `live` 의 새 참 조건(IDE 확장이 화면을 읽는 터미널) | 새 caps 이름 없음 — 같은 `ctl1` 응답에 칸·값만 더한다(그 밖의 터미널은 `ide_ext` 칸이 없음 · 기존 칸 이름·타입 그대로). 지금 폰은 `via` 를 표시에 쓰지 않고(값만 읽음) `term`·`live` 로 머리 줄을 그리므로, IDE 확장 세션은 "Cursor 안에서 실행 중 — 바꾸면 바로 적용돼요"로 바르게 보인다. 확장이 없는 IDE 세션의 보조 줄("tmux 안에서 실행하면 바로")은 예전 그대로 — `ide_ext` 를 읽어 "PC 에서 IDE 확장을 설치하면" 으로 바꾸는 것은 폰 판(RELAY §4-13-1) | 가 |
| 폰 caps 수 | Conoti 폰 앱이 지금 싣는 14개(`p2p1` 빌드 15개) + `ctl1` = 15개(`p2p1` 빌드 16개) — 옛 PC 상한(16) 안. 다음 이름은 목록을 줄인 뒤에 더한다 | 주의 |
| 폰별 "항상 허용" 범위가 "모두"가 아닌 폰: `items[].modes` 에서 넓은 모드를 빼고, 넓은 모드 `session_ctl_set` 은 새 사유 `ctl_scope`, `prompt_decide` 의 넓은 `mode` 는 `perm_mode` | `ctl1` 통로에서만 · 범위 기본("모두")이면 바이트 그대로(`relay::perm_rpc::tests::ctl1_adds_modes_without_changing_other_bytes`). `ctl_scope` 를 모르는 폰은 `rejected` + `msg` 로 다룬다(§2-2 — 모르는 코드는 일반 실패) | 가 |
| 폰이 전부 허용으로 바꾼 세션으로 가는 폰 말의 PC 확인(QR 기기 포함 · 설정 `ctl_phone_confirm` 기본 켬) | 응답 모양은 그대로 — 폰 답이 기존 확인 대기(`reply.state` `confirm`)로 가는 것뿐(옛 폰도 그 상태를 읽는다) | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다.

### 0.14.0 작업 위임 허용·거부 · 허용 확인·질문 답 · "항상 허용"(RELAY §4-10 · §4-11 · §4-11-1) 판정

| 변경 | 옛 폰(1.5.0·1.6.0·1.7.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 새 메서드 `dlg_requests`·`dlg_decide`(caps `dlgreq1`) · `prompt_list`·`prompt_decide`(caps `perm1`) | **그 caps 를 `hello.p.caps` 에 실은 통로에서만** 받는다 — 옛 폰·알리지 않은 새 폰이 보내면 예전과 같은 `unknown_method`(통로 유지 · `relay::dlg_phone_tests`·`relay::perm_phone_tests`). PC 는 알린 클라이언트의 `hello.r.caps` 에만(설정 ∧ 기기 관리 권한) 되돌려 싣는다 | 가 |
| 새 폰이 옛 PC(이 기능 전)에 부름 | 옛 PC 는 caps 를 되돌려 알리지 않으므로 폰은 부르지 않는다. 불러도 `unknown_method` | 가 |
| 거절 프레임 최상위 `reason_code`(`dlg_*` · `perm_*` · `no_permission` · `not_found` · `paused` · `session_blocked`) | 그 caps 통로에서 이 메서드를 부른 새 클라이언트에게만 | 가 |
| `perm2` — `prompt_list` 의 `items[].always`·`recent[].always`, `prompt_decide` 의 `always` | `perm1` 위의 가산: `perm2` 를 함께 알린 통로에만 싣고 받는다 — `perm1` 만 알린 폰의 응답 바이트는 그대로(`relay::perm_rpc_tests` `perm1_bytes_stay_the_same_and_perm2_adds_the_always_field`). 옛 PC 는 `perm2` 를 되돌려 알리지 않으므로 폰은 `always` 를 보내지 않는다(옛 PC 가 모르는 칸을 무시해 한 번 허용으로 바뀌는 일을 막는다) | 가 |
| 푸시 `k:"allow"`·`"allow_long"` | 그 caps 를 알린 적 있는 자격 기기의 티켓에만 — 서버가 이미 받는 값 | 가 |

`ADDED` 목록·0.8.0 기준선은 바뀌지 않는다.

### 직접 통로 살아 있음 알림 · 폰의 16비트 색 이미지 · PC 확인 대기 정리 판정

| 변경 | 옛 폰(1.5.0·1.6.0·1.7.0)·옛 데스크톱에 미치는 영향 | 판정 |
|---|---|---|
| 직접 통로에서 조각 여러 개로 오는 요청을 받는 동안 PC→클라 알림 `{"ev":"p2p_alive"}`(0.7초마다, RELAY §8-4) | 직접 통로(`p2p1` 을 서로 안 통로)에만 — 중계 바이트는 그대로(`relay::p2p_e2e::e2e_slow_direct_upload_keeps_phone_alive` 가 중계에 없음을 본다). 직접 연결을 쓰는 폰(1.7.x `P2P=true` 빌드)은 `p2p_` 로 시작하는 알림을 화면에 넘기지 않고 수신으로만 센다 | 가 |
| 폰이 올린 16비트·부동소수 색 이미지를 800만 화소까지 받아 8비트로 내림(예전: 크기와 상관없이 `bad_request` "16비트 색 이미지는 받지 않습니다") | 거절되던 첨부가 받아질 뿐 — `att` 응답 모양 그대로. 800만 화소를 넘으면 같은 `bad_request`(문구만 한도 안내) | 가 |
| PC 확인 대기(`reply.state` `confirm`)의 자동 정리 — 받은 지 60분 · 같은 기기가 같은 세션에 뒤에 보낸 말이 들어감 · 확인할 까닭이 없어짐이면 `rejected` + `note`(까닭 한 줄) | 기존 상태값·필드 그대로(옛 폰도 `rejected`·`note` 를 "거절됨"과 까닭으로 그린다) — 예전에는 PC 에서 아무도 결정하지 않으면 `confirm` 으로 끝없이 남았다. 예약 줄은 예약 쪽 3시간 규칙 그대로 | 가 |

## 4. 시험

`src-tauri/src/relay/compat_driver.rs`(구 폰 시뮬레이터)·`compat_tests.rs` — `cargo test --lib compat`.

- **구 폰 시뮬레이터**: 폰 소스가 보내는 요청(§2-1)을 `Runner::call`(진짜 요청 경로)로 그대로 재현한다 — hello·sessions×5·chat(쪽 넘김)·turn·read·reply(일반·답장·재전송·오류)·이미지 올리기/받기·보관·고정·삭제·정리·`unpair`·알 수 없는 메서드.
  지어낸 세션·요청·기기를 **0.8.0 모양(v10) DB 에 넣은 뒤 0.10.0 이 마이그레이션**해서 쓴다 — 업그레이드한 사용자와 같다.
- **기준선(`tests/fixtures/compat_080_snapshot.json`)**: 같은 입력(`compat_driver.rs` 는 0.8.0 트리에도 글자 그대로 넣었다)을 **0.8.0 으로 실행해 얻은 응답**이다. `compat_v10_schema.sql` 은 그 DB 의 스키마.
- **기존 필드 불변**: 기준선의 모든 필드가 0.10.0 응답에 이름·값 그대로 있어야 한다(응답 시각 `at` 만 종류 비교, 문서 본문 `markdown` 은 종류와 첫 줄(제목)만 비교 — 구성은 `markdown_is_turn_card` 가 본다). 새 필드는 시험의 `ADDED` 목록(위 §3 표의 필드)과 **정확히 같아야** 한다 — 목록 밖의 새 필드가 생기면 실패한다.
- **폰이 읽은 값이 같다**: 폰의 읽기 규칙(§2-2)을 옮긴 파서로 두 응답을 읽어 같은지 비교하고, 형식이 고정된 자리가 유지되는지 본다.
- 그 밖: 예약 출처 요청이 옛 폰 화면에서 무해한지 · 이력 보관 세션이 있어도 배지와 항목이 맞는지 · 세션 200개 응답 시간·크기 · 결과 푸시에 `k` 가 없는지.
- 변이 검사: 응답 필드 이름을 바꾸면 위 두 시험이 실패하는 것을 확인했다.

기준선은 **바꾸지 않는다**(0.8.0 이 낸 값). 다음 최소 지원 버전을 올릴 때 새 기준선을 그 버전 트리에서 만들어 교체한다 — 만드는 법: 그 트리에 `compat_driver.rs` 와 스키마·스냅샷을 쓰는 시험 하나를 넣고 실행한다.

## 5. 폰 쪽 필요 항목 (Conoti AI 가 고칠 수 없는 것)

| 항목 | 이유 | 배포 경로 |
|---|---|---|
| 예약 화면·요청 태그 편집·태그로 거르기(0.10.0 규격) | 옛 폰에는 화면이 없다 — 옛 폰에서 예약·태그 편집은 못 한다(PC 화면에서만) | 폰 앱 업데이트 |
| 예약 알림 세분화 문구(`k`) · 알림 탭 라우팅 | 폰 푸시 처리(앱)와 서버의 `k` 지원이 함께 필요 | 서버 배포 · 폰 앱 업데이트 |
| 폰에서 PC 의 예약 권한 안내(`perm`·`sched_warn`) | 폰 화면 | 폰 앱 업데이트 |
| `mine:false` 예약의 고치기·취소 단추 | PC·다른 기기가 만든 예약은 고치기·취소가 `rejected` 다(보내기·버리기는 된다). 단추를 숨기는 편이 낫다 — 눌러도 오류 문구만 뜨고 무해 | 폰 앱 업데이트 |

새 폰 + 옛 PC(0.8.0)는 폰이 `hello.version` 으로 새 메서드를 부르지 않아 옛 동작 그대로다(폰 쪽 시험 · 이 문서의 계약 대조로 확인: 새 폰이 보내는 `sched_add`·`sched_edit`·`tag_set`·`chat{tags,any}` 인자는 RELAY.md §4-3·§4-4 와 일치).

## 6. 기능별 폰 버전

| 기능 | 폰 버전 |
|---|---|
| AI 작업(이 규격 전체) | 1.5.0 부터(1.4.x 이하에는 없다) |
| 답장(`quote`)·`agent` 표시·PC 여러 대 | 1.6.0 부터 |
| 예약·요청 태그(`sched_*`·`tag_*`) | `hello.version` 이 0.10.0 이상인 PC 에서만 부르는 폰 |
| 세션 목록·정리·되돌리기(`sess1`) · 음성 대화 받아쓰기(`voice1`) · 세션 전환 알림(`focus1`) | caps 를 알리는 폰(1.7.x) — PC 0.13.0 부터 |
| 구독 사용량(`usage1`) · 이미지 위임 허용·거부(`imgreq1`) · 허용 확인·질문 답(`perm1`) · "항상 허용"(`perm2`) · 대화 압축·비우기(`cmd1`) · 세션 설정(`ctl1`) | caps 를 알리는 폰(1.7.1) — PC 0.14.0 부터. PC 는 알린 클라이언트의 `hello.r.caps` 에만, 그 기능의 PC 설정과 그 기기의 권한이 맞을 때 되돌려 싣는다(`relay::ctl_phone_tests::phone_171_caps_*`) |
| 작업 위임 허용·거부(`dlgreq1`) | PC 0.14.0 이 받지만 지금 폰 앱은 알리지 않는다(폰 화면 없음) |
