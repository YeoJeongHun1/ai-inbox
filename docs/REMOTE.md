# 코노티 계정 연결 · 접속 허가증 규격 (0.12.0)

폰 연결(`docs/RELAY.md`)에 **코노티 계정**을 더한다 — 계정에 로그인한 폰·브라우저·다른 PC 가 환경(이 PC) 목록을 보고 연결한다.
서버는 "이 계정의 이 클라이언트 키가 이 환경에 지금 접속을 청한다"는 **필요조건**(허가증)만 서명하고, 기기를 들일지·무엇을 시킬지는
**PC 가 자기 허용 목록으로 최종 판정**한다(RELAY.md §7). 서버가 알려 주는 상한·직접 연결 여부·정지·해제·요금제 알림은 **낮추기·멈춤·안내에만** 쓴다.

기준값은 `docs/remote-vectors.json`(§9) — 서버·폰·웹 구현이 바이트 단위로 대조한다. PC 구현은 `src-tauri/src/relay/permit.rs`(허가증)·
`account.rs`(등록·자격증명·서버 신호)·`clock.rs`(잠자기 포함 시계·흔들기)·`mirror.rs`(권한 미러 §6-1)·`remote_text.rs`(사용자 문구). 계정을 연결하지 않은 PC 는 0.11 과 같다(중계 v1 바이트 그대로).

### 서버와 맞출 상수(바이트 단위로 같아야 한다 — 서버·웹 구현은 이 표부터 대조)

| 무엇 | 값 | PC 정본 | 비고 |
|---|---|---|---|
| 허가증 앞머리 · 서명 문맥 | `cp1` · `"conoti-remote-permit/1" ‖ 0x00 ‖ payload` | `permit::TAG`·`SIGN_CONTEXT` | |
| **payload 상한** | **768바이트**(b64url 을 푼 바이트) | `permit::MAX_PAYLOAD` | **상한의 정의는 이것 하나** |
| 허가증 전체 글자 상한 | **1,115자** = `cp1`(3) + `.` + b64url(768B)(1,024) + `.` + b64url(64B)(86) | `permit::MAX_PERMIT`(도출 — 따로 정하지 않는다) | 공개 전 초안의 1,024자 상한은 payload 를 699바이트에서 막았다 |
| payload 직렬화(서버) | **UTF-8 원문 · 공백 없음 · `\u` 이스케이프 금지** — 파이썬이면 `json.dumps(p, ensure_ascii=False, separators=(",", ":")).encode()` | — | 기본값(`ensure_ascii=True`)이면 이모지 40자 이름이 160 → 480바이트로 불어나 상한을 넘는다(벡터 `link_emoji_nm_escaped_over_768`). PC 는 받은 바이트 그대로 검증한다 |
| 서명 | Ed25519 64바이트 | `permit::SIG_LEN` | |
| 수명 · 시계 여유 | `0 < exp − iat ≤ 60` · 오프셋 있음 30초 / 없음 120초 | `MAX_LIFETIME`·`SKEW_*` | |
| `kid` | 1~16자 `[A-Za-z0-9._-]` | | `test` 로 시작하는 `kid`·벡터의 시험 공개키는 운영·개발 고정 자리에 넣으면 PC 빌드가 실패한다(§2-5) |
| `nm` | 코드포인트 40개 이하 | | 표준화(RELAY.md §7-2)는 PC 가 다시 한다 |
| `jti` 기억 | 4,096개 · `exp` + 여유까지 | `permit::JTI_MAX` | |
| 환경 토큰 | 10분(PC 는 받은 뒤 8분까지 다시 쓴다 — 잠자기 포함 시계) | `account::TOKEN_REUSE` | §3-4 |
| 폰 길 일회 코드 | `[A-Za-z0-9-]` 4~64자 | `approve::env_enroll` | |
| rpc 오류 `already_linked` | 이미 계정에 연결된 PC 에 `env_enroll` | `approve::env_enroll` | 0.12.0 신규(새 앱만 받는다) |
| 계정 연결 화면 주소 | `/app/desktop-link?cc=…&st=…&rp=…&pf=…` — **`nm` 없음** | `account::link_url` | 웹은 PC 이름 없이 그린다(이름은 `enroll.name` 으로 서버에 간다) |

### 변경 이력

| 판 | 바뀐 것 | `remote-vectors.json` |
|---|---|---|
| 0.12.0 | 처음 공개 — 접속 허가증(§2) · 환경 등록(§3) · 중계 env host·서버 신호(§4) · 요금제 알림(§5) · 상태 조회(§6) · PC → 서버 권한 미러(`POST /remote/envs/{id}/grants`, §6-1). 몰림 흩기 — 서버 원인 첫 중계 다시 붙기 1~10초 고르게(이 PC 쪽 원인은 1초 ±20%, §4) · `env_err=auth` 첫 다시 묶기 0~5초 고르게 · `env_reactivated` 다시 붙기 0~5초 고르게 · 자동 다시 붙기로 묶인 직후 첫 권한 미러 3초 + 0~10초(§6-1) · 그 밖의 다시 붙기·다시 묶기(30초·2분·10분) ±20%. 사람이 건 다시 붙기·바꾸기에는 지연 없음. 공개 전 초안과 다른 점: 허가증 상한을 payload 768바이트 하나로(전체 글자 상한 1,024 → 1,115자 도출) · payload 직렬화 규칙 명시 · 이미 연결된 PC 의 재등록 거절(`already_linked`) · 연결 주소에서 `nm` 제거 · `jti` 잊기는 벽시계·잠자기 포함 시계 둘 다 · xid 기억 키에 요청 본문 digest · 환경 토큰 재사용을 잠자기 포함 시계로 · 자격증명 잠금 파일 | 처음. 공개 전 초안과 다른 점 — (1) 상한 사례: `payload_over_768`(800자 pad — 사실상 1,024자 검사였다)을 정확한 경계 `payload_768_ok`(통과·1,115자)·`payload_769`(거절)로 바꾸고 `too_long` 을 1,116자(상한 + 1)로, 이모지 이름 사례 둘(`link_emoji_nm_utf8_ok` 495B 통과 · `link_emoji_nm_escaped_over_768` 815B 거절)을 더함 · `limits.permit_chars` 1,024 → 1,115 와 도출식·직렬화 규칙 (2) 시험 키 이름: `kid` `k2026a`/`k2026b` → `test-1`/`test-2`, 키 이름 `current`/`next`/`attacker` → `test_1`/`test_2`/`test_attacker`, 시드 라벨 `permit-key-*` → `permit-test-key-*`(운영 키처럼 보이지 않게) — `kid` 가 payload 안에 있어 **모든 서명 사례의 payload·서명·permit 이 바뀐다**(판정·기대값은 그대로) |

---

## 1. 누가 무엇을 아나

| 값 | 어디에 | 서버가 아는가 |
|---|---|---|
| 환경 신원 = PC 의 Noise 정적키(`relay-identity.json`) | PC | 공개키만 |
| 환경 자격증명 `ec1.…` | PC `account.json`(600) | 해시만 |
| 환경 토큰(10분) | PC 메모리 | 서명자 |
| 허가증 서명키(Ed25519) | 서버 비밀 | 개인키 |
| 허가증 공개키(현재 + 다음) | **PC 바이너리에 고정** | — |
| 계정 표지 `acct` = `hex(SHA-256("conoti-ai-acct/1" ‖ user_id))[0..16]` | PC · 서버 | 예 |

## 2. 접속 허가증

### 2-1. 형식

```
permit = "cp1." ‖ b64url(payload) ‖ "." ‖ b64url(Ed25519(sk[kid], "conoti-remote-permit/1" ‖ 0x00 ‖ payload))
```

- b64url = RFC 4648 §5 **패딩 없음**. `=`·표준 b64 문자(`+` `/`)·남는 비트가 0 이 아닌 비정규 인코딩은 거절.
- **payload 768바이트 이하**(상한의 정의는 이것 하나) · 서명 64바이트 · 허가증 전체는 거기서 도출한 **1,115자 이하**(글자 수를 먼저 보는 것은 큰 입력을 풀기 전에 싸게 거절하려는 것뿐 —
  768바이트 payload 는 늘 통과하고 769바이트는 거절된다. 공개 전 초안의 "전체 1,024자"는 payload 를 699바이트에서 막았다).
- payload = UTF-8 JSON 객체. **받은 바이트 그대로** 서명·검증한다(PC 는 다시 직렬화하지 않는다 — 서버의 키 순서는 자유). 서버는 **공백 없는 UTF-8 원문**으로
  직렬화한다 — **`\u` 이스케이프 금지**(파이썬 `json.dumps` 기본값 `ensure_ascii=True` 면 이모지 40자 이름 허가증이 815바이트가 되어 전부 거절된다 —
  벡터 `link_emoji_nm_escaped_over_768`). 모든 선택 필드를 채우고 이름을 이모지 40자로 해도 원문 직렬화는 495바이트(`link_emoji_nm_utf8_ok`).
  **모르는 필드는 무시**, **중복 키(어느 깊이든)·타입 틀림·필수 누락·값 범위 밖은 거절**. 정수 자리에 실수(`1800000000.0`)도 타입 틀림.

| 필드 | 타입 | 필수 | 뜻 |
|---|---|---|---|
| `v` | 정수 | 예 | 1 |
| `kid` | 문자열 1~16자 `[A-Za-z0-9._-]` | 예 | 서명 키 이름 |
| `jti` | b64url 16B | 예 | 1회용 번호 |
| `iat` · `exp` | 정수(epoch 초) | 예 | `0 < exp − iat ≤ 60` |
| `acct` | 소문자 hex 16자 | 예 | 계정 표지 |
| `env` | ULID(대문자 Crockford 26자) | 예 | 환경 id |
| `epk` | b64url 16B | 예 | `SHA-256(env_pub)[0..16]` |
| `cid` | ULID | 예 | 서버의 클라이언트 id |
| `cpk` | b64url 32B | 예 | 클라이언트 Noise 정적 공개키 |
| `pur` | `link` · `connect` · `claim` | 예 | 용도 |
| `cap` | `view` · `reply` · `schedule` · `manage` | 예 | 서버 상한(**낮추기 전용**) |
| `p2p` | 0 · 1 | 예 | 0 이면 이 기기의 직접 연결 거절(낮추기 전용) |
| `ck` | `phone` · `web` · `desktop` | 아니오 | 종류 **힌트** — PC 허용 창에 글로만, 미리 고르지 않는다 |
| `cc` | 대문자 2자 | 아니오 | 나라(표시만, "서버가 알린 값") |
| `nm` | 문자열, 코드포인트 40개 이하 | 아니오 | 이름(표시만 — PC 가 RELAY.md §7-2 로 표준화) |

### 2-2. PC 검증 순서와 거절 사유

순서대로 보고 처음 걸린 사유로 거절한다. 거절은 rpc 오류 `permit` 이고 `msg` 는 `<사유 코드>: <설명>`(화면 문구는 클라이언트가 코드로 고른다).
**거절해도 기기를 보류(`server_hold`)하지 않는다**(거절·닫기만). 조용히 QR 기기로 낮추지도 않는다(RELAY.md §7-3).

| # | 검사 | 사유 코드 |
|---|---|---|
| 1 | 길이 ≤ 1,115(도출값) · 점 셋 · 앞머리 `cp1` · b64url 정규 · payload ≤ 768 · 서명 64B · JSON 엄격 해석 · 필드 타입·범위 | `format` |
| 2 | `v == 1`(`v` 는 다른 필드보다 먼저) | `version` |
| 3 | `kid` 가 이 서버(운영·개발)의 고정 공개키에 있음 | `kid` |
| 4 | Ed25519 서명(받은 payload 바이트) | `sig` |
| 5 | `0 < exp − iat ≤ 60` | `lifetime` |
| 6 | 시계 창(§2-3) | `expired` |
| 7 | `env` = 이 PC 의 환경 id | `env` |
| 8 | `epk` = SHA-256(이 PC 정적 공개키)[0..16] | `env_key` |
| 9 | `acct` = 이 PC 가 묶인 계정 | `account` |
| 10 | `cpk` = Noise 핸드셰이크의 상대 정적키 | `client_key` |
| 11 | `pur` = 이 자리의 용도(페어링 hello·방법 C = `link`, 계정 기기 접속·`permit_refresh` = `connect`, `claim` = `claim`) | `purpose` |
| 12 | 용도별: `connect` 는 그 기기의 cid 와 같아야 · `claim` 은 기기에 cid 가 없어야(QR 기기만) | `client` |
| 13 | (`link` 밖) 기기에 남은 검증된 계정과 같아야 | `account` |
| 14 | `jti` 를 처음 봄(§2-4) | `replay` |

통과하면 PC 는 `cap`·`p2p`·검증 시각을 기기 행에 남기고(`last_permit_*`), 실효 권한 = min(PC 단계, `cap`, 종류 미확정이면 `reply`).
허가증이 권한을 올리는 일은 없다.

### 2-3. 시계

- 중계가 env host 에 주는 `ready.now`(서버 시각, epoch 초)로 오프셋 = `now − PC 시각` 을 구한다(마지막 값 — `now` 가 없는 `ready` 는 앞 값을 지우지 않는다).
- 오프셋을 알면 `now = PC 시각 + 오프셋`, 여유 **30초**. 모르면 `now = PC 시각`, 여유 **120초**. 창: `iat − 여유 ≤ now ≤ exp + 여유`.
- 오프셋이 한 시간을 넘으면 PC 화면에 "이 PC 시계가 틀렸어요"(허가증은 계속 받는다).
- 악의적 서버는 오프셋을 속일 수 있지만, 그 서버는 허가증을 새로 찍을 수도 있으므로 잃는 것이 없다.

### 2-4. 재전송(`jti`)

PC 메모리에 `exp + 여유` 까지 기억(최대 4,096개, 가득 차면 거절 — `replay`). 잊는 때는 **벽시계와 잠자기 포함 단조 시계가 둘 다 지났을 때만**이다
(벽시계로만 재면 PC 시계가 앞으로 튀고 다음 `ready.now` 가 오프셋을 다시 맞출 때 같은 허가증이 다시 통과한다. 벽시계가 뒤로 가도
일찍 잊지 않는다 · `clock.rs`). 단조 시계의 기한은 창의 마지막 순간(초 단위 내림 비교라 PC 벽시계로 `exp + 여유 − 오프셋 + 1`초 직전)까지 받은 시각의
소수부를 버리지 않고 재고, 오프셋 재보정(정수 초)의 어긋남에 대비해 2초를 더한다(`permit::JTI_FORGET_MARGIN_MS` — 기한이 창 끝과 같으면
점프·재보정 뒤 약 1초 다시 통과한다). **PC 를 다시 켜면 비워진다** — 그 사이 같은 허가증은 같은 클라이언트 키·같은 환경에 묶여 다른 곳에 쓸 수 없다.
서버도 `join v2` 에서 따로 막는다.

### 2-5. 고정 공개키와 회전

- PC 는 서버(운영·개발)마다 **현재·다음** 두 키(`kid`, Ed25519 공개키)를 바이너리에 고정한다. 서버에서 받지 않는다. 키가 없는 판은
  모든 허가증을 `kid` 로 거절한다(계정 기기만 멈추고 QR 기기는 그대로).
- 회전: 다음 공개키가 든 PC 판 배포·보급 → 서버를 다음 키로 전환 → 옛 키를 뺀 PC 판.
- 개발 서버만 데이터 폴더의 `remote-permit-keys.json`(`{"dev":[{"kid","key"}]}`)으로 키를 더할 수 있다(운영 키는 바이너리에만).
- 개발 서버 키(`dev-1`, 공개값 — 비밀키는 개발 서버에만)는 바이너리 상수에 두지 않고 **내부 시험 빌드에서만** 빌드 환경 변수로 넣는다:
  `scripts/build-app.sh --dev-permit`(값은 그 스크립트의 `DEV_PERMIT_KEYS` 한 곳, 시험 `dev_permit_key_comes_only_from_the_build_environment` 가 형식·가드를 본다). 운영 키 자리는 비워 둔다.
  그 내부 시험 빌드는 **업데이터 서명을 하지 않는다**(서명 키를 읽지 않고 업데이트 묶음·`.sig` 를 만들지 않는다 — 어떤 `latest.json` 에도 실을 수 없어
  같은 판 번호로 사용자 설치본을 덮지 못한다). 공개 빌드(`build-app.sh` 옵션 없음·`--universal` · `build-win-xwin.sh`)는 셸에 남은 `AI_INBOX_PERMIT_KEYS_DEV`·`_PROD` 를 비운다(시험 `src-tauri/tests/release_scripts.rs`).
- **운영 자리 가드**: 운영 고정 자리(`PROD_PINNED`·`AI_INBOX_PERMIT_KEYS_PROD`)에 개발 서버 키(`permit::DEV_SERVER_KEYS` — 빌드 스크립트 값과 대조)나
  `dev` 이름 kid(`dev`·`dev-1`·`Dev_2` — 뒤가 글자가 아닐 때, 대소문자 무시)가 들어가도 **컴파일이 멈춘다**(const 단언 `prod_slots_clean`·`prod_env_clean` — 릴리스 빌드에서도).
- **시험 키 가드**: 벡터의 시험 키(시드가 공개된 `test-1`·`test-2`·공격자 키 — `permit::VECTOR_TEST_KEYS`)나 `test` 로 시작하는 `kid`(대소문자 무시)를 고정 자리(바이너리 상수·
  빌드 환경 변수 `AI_INBOX_PERMIT_KEYS_PROD`/`_DEV` — 항목마다 앞 공백을 건너뛰고 본다)에 넣으면 **빌드가 실패한다**(const 단언 `slots_clean`·`env_clean`).
  시험(`pinned_slots_never_hold_vector_test_keys` · `build_env_keys_with_a_test_kid_fail_the_build_guard`)이 같은 것을 한 번 더 본다.

## 3. 환경 등록(PC 쪽)

### 3-1. 두 길

- **브라우저**(RFC 8252): PC 가 `127.0.0.1` 임시 포트(최대 5분)·PKCE(`code_verifier` = b64url 32B, `cc` = b64url(SHA-256(verifier)))·
  `state`(b64url 16B)를 만들고 시스템 브라우저로
  `https://<호스트>/app/desktop-link?cc=<cc>&st=<state>&rp=<포트>&pf=<macos|windows|linux|other>` 를 연다. **PC 이름은 주소에 싣지 않는다**(
  쿼리는 브라우저 기록·웹 서버 접근 기록에 남고, 누구나 만들 수 있는 값이라 확인 화면의 근거도 못 된다. 이름은 등록 요청 본문 `enroll.name` 으로만 간다).
  웹이 로그인·2단계 뒤 `http://127.0.0.1:<포트>/cb?code=<일회 코드>&st=<state>` 로 돌려보낸다. PC 는 `state` 가 맞는 첫 `GET /cb` 만 받고
  (상수 시간 비교) 나머지는 거절 응답만 한다. 앱 웹뷰 로그인은 쓰지 않는다.
- **폰**: 기기 관리 권한 기기가 rpc `env_enroll{code}`(RELAY.md §7-5)로 코드를 넘기면 PC 확인 창("이 PC 를 계정에 등록할까요?") —
  허용하면 그 코드로 아래를 한다(PKCE `verifier` 없음).
- **이미 계정에 연결된 PC 는 두 길 모두 거절한다**: rpc `env_enroll` 은 확인 창 없이 오류 `already_linked`, 브라우저 길은 브라우저를 열지 않고,
  등록 함수도 잠금 안에서 디스크까지 다시 보고 거절한다(어느 서버(운영·개발)의 계정이든). 예전엔 확인 창 하나로 조용히 다른 계정으로 바뀌고 옛 환경은
  서버에서 해제되지 않았다. **계정을 바꾸는 길은 PC 화면의 [연결 끊기](§3-5) 뒤에 다시 연결하는 것 하나뿐**이다. 문구는 `remote_text::ALREADY_LINKED`.
- **계정 연결 API 가 없는 서버에는 두 길 모두 시작하지 않는다**: 판정은 `account::account_connect_available(server)` 한 곳 — 운영 서버는
  스위치 `account::PROD_ACCOUNT_API`(운영 서버가 웹 경로 `/app/desktop-link`·`POST /v1/remote/envs/challenge` 를 갖추기 전이라 꺼짐 — 켤 때 운영 허가증
  공개키도 함께 넣는다), 개발 서버는 기능 `dev-server` 빌드에서만 참. 거짓이면 브라우저 길은 브라우저·루프백을 열지 않고, 등록 함수(폰 길의 확인 창
  허용 포함)도 서버를 부르기 전에 안내 `remote_text::LINK_SOON` 을 돌려준다(지난 오류로 남기지 않음). 화면은 상태의 `can_link` 를 보고 연결 단추를
  막는다. 이미 연결된 계정의 토큰·끊기는 이 판정과 무관하다(다른 서버의 계정은 `production_api` 가 막는다).

### 3-2. 소유 증명(PoP)과 등록

1. `POST /v1/remote/envs/challenge {code}` → `{challenge_id, challenge(b64url 32B), srv_eph_pub(b64url 32B), acct}`
2. `PoP = HMAC-SHA256(키 = X25519(env_sk, srv_eph_pub), "conoti-env-pop/1" ‖ challenge(32B) ‖ env_pub(32B) ‖ acct(hex 16자 ASCII))`
   — `env_sk`/`env_pub` = PC 의 Noise 정적키. X25519 결과가 0(저차 점)이면 증명을 만들지 않는다.
3. `POST /v1/remote/envs/enroll {code, verifier?, challenge_id, env_pub, pop, name, platform, app}` → `{env_id, acct, cred, cred_expires_at}`.
   응답의 `acct` 가 1 의 `acct` 와 다르면 저장하지 않는다.
4. `account.json` 저장(§3-3) → meta(`remote.env_id`·`remote.acct`) → 허가증 검증기 설치 → 중계에 다시 붙어 host 에 `env_auth`.

등록 실패는 조용히 넘기지 않는다 — 서버 오류 코드(`ENV_LIMIT` 와 `details{limit, active, upgrade_to, replaceable}` · `ENROLL_PAUSED` ·
`ENV_TAKEN` · `POP_INVALID` · `CODE_INVALID` …)를 PC 화면 문구로 보이고 파일을 만들지 않는다.

### 3-3. `account.json`

데이터 폴더, 본인만 읽기(600), **키체인 아님**(RELAY.md 의 `relay-identity.json` 과 같은 이유).

```json
{"v": 1, "server": "prod", "env_id": "<ULID>", "acct": "<hex16>", "cred": "ec1.<b64url>", "cred_expires_at": "…", "linked_at": "…"}
```

- **원자적 저장**: 처음부터 600 인 임시 파일 `account.json.tmp<…>` 에 쓰고 fsync → rename → 폴더 fsync.
- **읽기·복구**: 본 파일이 있으면 남은 임시 파일은 지운다(옛 회전 값일 수 있다). 본 파일이 없는데 끝까지 쓴(형식이 맞는) 임시 파일이 있으면
  그것을 본 파일로 삼고, 반쯤 쓴 것은 버린다. 본 파일이 손상(형식·중복 키·틀린 자격증명)이면 쓰지 않고 "다시 연결"을 보인다.
  **읽지 못함(파일 없음이 아닌 읽기 오류 — 권한·일시 I/O)은 손상이 아니다**: 메모리의 값·meta·검증기를 그대로 두고(계정 기기를 끊지 않는다)
  이번 토큰 받기만 그만둔다(`FILE_READ` — 디스크의 지금 값을 모르니 옛 값으로 회전하지 않는다). 켤 때 읽지 못했으면 단계 `unreadable` 로 두고
  틱이 30초마다 다시 읽으며, 그동안 새 등록(브라우저 길·폰 경유)은 받지 않는다(덮어쓰면 연결된 계정의 열쇠를 잃는다). 읽지 못한 임시 파일도 지우지 않는다.
- 파일이 정본이다 — 앱이 켤 때 meta·검증기를 파일에 맞춘다. 파일의 `server` 와 지금 중계 서버(운영·개발)가 다르면 쓰지 않는다.

### 3-4. 환경 토큰과 자격증명 회전

- `POST /v1/remote/env-token {cred}` → `{token(10분), cred, cred_expires_at}`. 받을 때마다 자격증명이 바뀐다.
- PC 는 **새 `cred` 를 원자적으로 저장한 뒤에만** 그 응답의 토큰을 쓴다. 저장 전에 꺼지면 다음에 옛 값을 다시 보내고,
  서버는 (회전 뒤 10분 안 · 새 값을 아직 안 썼으면) **같은 새 값**을 돌려준다(멱등). 토큰 받기·등록·지우기는 한 번에 하나 — 프로세스 안은 잠금 하나,
  **프로세스 사이(다른 빌드·두 번째 인스턴스)는 데이터 폴더의 잠금 파일 `account.lock`(600, flock·LockFileEx)** 으로 줄 세우고, 잠금 안에서
  `account.json` 을 **다시 읽어** 디스크의 지금 값에서 회전한다(메모리의 옛 값을 보내면 서버가 재사용으로 보고 계열 전체를 폐기한다).
  다른 쪽이 잠금을 30초 넘게 쥐면 이번 토큰 받기는 `LOCKED` 로 그만둔다(서버에 묻지 않는다). 잠금 파일을 열지 못하거나 잠금이 실패하면
  `LOCK_FAIL`(권한·디스크 — 다른 인스턴스 탓이 아니다), 파일 시스템이 잠금을 지원하지 않으면(네트워크 드라이브 등) 경고를 남기고 잠금 없이 진행한다.
- 토큰은 8분까지 다시 쓴다(host `env_auth`·남기기·끊기·상태 조회). 8분은 **잠자기를 포함한 시계**로 잰다(`clock.rs` — macOS `Instant` 는 잠자기 동안
  멈춰, 노트북을 덮었다 열면 서버에서 이미 만료된 토큰을 보냈다). 받은 뒤 잠잤으면(잠자기 포함 시계가 깨어 있는 시계보다 20초 넘게 더 감) 8분 안이라도
  쓰기 전에 새로 받고, 연결 스레드는 틱마다 잠자기를 감지해 받아 둔 토큰을 버린다. 벽시계가 뒤로 가도 단조 시계로 8분이면 새로 받는다.
- 오류: `401 CRED_REUSED`(옛 값 재사용 = 복제본 의심 — 서버가 계열을 폐기) · `401 CRED_INVALID` → 이 PC 의 계정 연결을 지우고 다시 연결 안내 ·
  `410 ENV_REMOVED` → 계정 기기 전부 보류 + 계정 연결 지움 · `401 ACCOUNT_INACTIVE` → 멈춤 표시(파일은 남김).

### 3-5. 끊기

`POST /v1/remote/envs/{env_id}/unlink`(환경 토큰) — 서버에 환경 해제를 알리는 것은 best-effort, 실패해도 PC 는 파일·meta·검증기를 지우고 중계에 v1 으로
다시 붙는다(화면은 "서버에 알리지 못했어요 — 컴퓨터 목록에서 지워 주세요"). 다른 서버(운영·개발)에 연결된 계정이면 그 서버에서 토큰을 받아 그 서버에 알린다.
계정 기기 행은 남지만 이 PC 에서 아무것도 못 한다(실효 권한 없음, 열린 통로는 닫힘). QR 기기는 그대로. 다른 계정으로 바꾸는 유일한 길이다(§3-1).

## 4. 중계 — env host(RELAY.md §1 의 확장)

- 계정에 등록한 PC 만 host 에 두 필드를 더한다(키 순서 그대로):
  `{"t":"host","v":1,"secret":"…","app":"…","env_auth":"<환경 토큰>","links":<0|1>}` — `links` = 원격으로 새 기기 들이기 설정.
  토큰은 **중계에 붙기 전에** 받는다(첫 프레임 10초 제한). 받지 못하면 v1 host(바이트 그대로)로 붙고 QR 기기는 그대로 동작한다.
- **다시 붙기 기다림**(계정과 무관 — 모든 PC): **서버 원인**(서버의 `bye` · 닫기 프레임 · 닫기 절차 없는 끊김 · HTTP 오류 응답 · 연결 거부)으로 끊긴 뒤
  첫 번째는 **1~10초 고르게**(서버가 재시작해 모든 PC 가 한꺼번에 끊겨도 다시 붙기와 그때 받는 환경 토큰이 몰리지 않게). **이 PC 쪽 원인**(잠자기에서
  깨어난 직후 — 깨어 있는 시간 90초 안 · 소켓 리셋·망 끊김 · 보내기 실패 · 주소 찾기 실패)은 1초 ±20%(노트북을 연 직후 늦지 않게)이고, 어느 쪽인지
  모르면(무응답·시간 초과·형식 오류) 서버 원인으로 본다(`client::first_redial_spread`). 연달아 실패하면 원인과 무관하게 2·4·8·16·30초 ±20%.
  자동 다시 묶기(§4 `auth`·`env_reactivated`·10분 규칙)로 끊은 것은 1초 ±20%. **사람이 건 다시 붙기**(폰 연결 켜기·서버 바꾸기·계정 연결·끊기)는 기다리지 않는다.
- `ready`(env host 에만 새 필드): `env`(이 PC 의 환경 id여야 — 아니면 env 묶음을 내린다) · `env_err` · `now`(§2-3) · `p2p`(0 = 직접 연결 끔) ·
  `plan`(§5). `env_err`: `suspended`(정지 — QR 은 계속) · `busy`(인증 몫이 참 — 다음 연결 때 다시) · `auth`(토큰을 버리고 **폰 대수와 무관하게**
  **0~5초 고르게** 흩은 뒤 다시 붙어 새 토큰으로 묶는다 — 서버가 토큰을 한꺼번에 거절해도 PC 들이 같은 순간 다시 붙지 않게. 연달아 실패하면 30초·2분 뒤(±20%),
  3번까지, 그 뒤로는 "폰 0대일 때 10분마다(±20%)" 규칙. 묶이거나 한 시간 조용하면 셈을 비운다) ·
  `taken`(다른 곳의 같은 환경 — 복제본 경고) · `removed`(§3-4 의 410 과 같이).
- **env 묶음 판정**(직접 연결 RELAY.md §8-3 과 같은 판정): PC 는 `ready.env` 를 **자기가 로컬로 가진 환경 id**(`account.json` → meta `remote.env_id`, 묶인 계정
  `remote.acct` 까지)와 대조한다. 같을 때만 묶인 것으로 보고, 아니면 묶음을 내리고 이유를 남긴다 — `env_mismatch`(다른 환경 id — 계정 단계 `auth`) ·
  `no_local_env`(이 PC 엔 환경 id·계정이 없음) · `v1_host`(이번 연결의 host 에 `env_auth` 를 싣지 못했는데 서버가 env 를 알림) · `server_err`(`env_err`) ·
  `standalone`(`env` 없음). 계정 연결이 바뀌면(끊기·해제·다른 환경으로 다시 등록) 다시 붙어 새 `ready` 가 올 때까지 묶음을 내린다.
- `note`(env 묶인 host 에만): `client_revoked{cid}` → 그 cid 의 기기 행 전부 보류(PC 는 계정 클라이언트 하나에 기기 행 하나만 둔다 — RELAY.md §7-3) · `env_removed` → 계정 기기 전부 보류 + 계정 연결 지움 ·
  `env_suspended` → 정지 표시 · `env_reactivated` → **폰 대수와 무관하게 0~5초 고르게** 흩은 뒤 다시 붙어 host 를 다시 보내 인증 몫으로 옮길 뿐 권한은 그대로(서버 신호라 사람의 다시 붙기처럼 곧바로가 아니다 — 서버가 여러 환경을 한꺼번에 다시 켜도 몰리지 않게. 그 사이 다른 까닭으로 새 연결이 시작되면 그것으로 갈음하고, 그 연결은 자동 다시 붙기라 첫 권한 미러도 흩는다 §6-1) · `cap_changed` → 무시(다음 허가증이 낮춘다) ·
  `p2p_off` → 직접 연결 끔. 보류는 PC 앞 사람만 푼다.
- `bye replaced` 를 env host 가 받으면 "다른 곳에서 같은 컴퓨터가 연결했어요(복제본일 수 있어요)".
- 클라이언트(폰·웹)는 계정 기기 통로마다 **12분마다** `permit_refresh{permit(connect)}` 를 보낸다. PC 는 마지막 통과 뒤 **16분**이 지나면 그 기기의
  통로(중계·직접)를 닫고, 갱신이 실패해도 닫는다(RELAY.md §7-5). 매번 서버에서 새 허가증(새 `jti`)을 받아 보낸다 — 같은 허가증을 다시 보내면 `replay` 로
  닫힌다. 응답을 잃어 **같은 요청을 다시 보낼 때는 같은 `x`·같은 허가증**(caps `xid1`, RELAY.md §8-1)을 실으면 PC 가 처음 성공을 돌려준다(다시 기록하지 않음).
  xid 기억 키에는 요청 본문의 digest 가 들어 있어 **같은 `x` 에 다른 허가증을 실으면 새로 검증한다**.
- 계정 경로(`join v2`)로 열린 통로는 기기 출처와 무관하게 텍스트 전용이다(서버가 `open` 에 `"via":"env"` 를 싣는다 — RELAY.md §8-2).

## 5. 요금제 알림(앱 안 팝업 — 푸시 아님)

`ready.plan = {notice_id, kind, grace_until?}` — `kind` 는 `grace`(남길 컴퓨터를 고를 유예 1일) · `grace_ended`(유예 끝 — 정해짐) · `reactivated`(다시 켜짐).
모르는 값·형식이 틀린 알림은 무시한다.

- `grace`: **접속할 때마다** 띄운다 — 단 [나중에] 뒤 10분 안에 중계가 다시 붙은 것은 같은 접속으로 본다. `grace_until` 은 PC 현지 시각으로 보인다.
- `grace_ended`·`reactivated`: `notice_id` 하나에 **한 번**(PC 가 본 id 를 기억 — 다시 켜도 안 띄움).
- 단추: [이 컴퓨터를 남기기] = `POST /v1/remote/envs/{env_id}/keep {}`(환경 토큰, 자기 자신만) — `429 ENV_SWITCH_COOLDOWN`(+`Retry-After`)이면
  "하루에 한 번", `403 ENV_KEEP_CHOOSE`(한도 > 1)이면 "앱이나 웹에서 골라 주세요" + 브라우저로 `https://<호스트>/app/ai/envs` ·
  [다른 컴퓨터 고르기] = 같은 주소 · [나중에].
- 같은 화면 알림 통로로 보안 알림도 띄운다: 계정에서 빠짐 · 정지 · 다시 켜짐 · 자격증명 재사용 감지 · 복제본 의심 · 시계 틀림 · 계정 탈퇴·정지.

## 6. 상태 조회(예약 발사 · 대기 답 직전)

계정 기기가 만든 예약이 발사되기 직전, 계정 기기의 대기 답을 세션에 넣기 직전에 PC 는 (중계에 붙어 있으면)
`GET /v1/remote/envs/{env_id}/clients/{cid}`(환경 토큰, 3초)를 묻는다. `{"status":"revoked"}` 면 그 기기를 보류(예약은 held, 대기 답은 PC 확인).
`active` 는 **아무것도 올리지 않는다**(보류를 풀지 않음) — 60초 동안 다시 묻지 않는다. 묻지 못하면 그대로 두고 7일 허가증 최근성 규칙만 남는다.

### 6-1. 권한 미러(PC → 서버)

`POST /v1/remote/envs/{env_id}/grants {items:[…]}`(환경 토큰) → `{n, ignored}`(모르는 필드는 무시). 앱·웹이 "이 PC 에서 이 기기가 할 수 있는 것"을
보이도록 PC 가 알리는 **표시용 사본**이다 — 서버의 권위가 아니고, PC 의 판정(RELAY.md §7)은 바뀌지 않는다. 구현 `mirror.rs`.

- **싣는 기기**: cid 가 있는 **계정 기기**(`origin=account`, 허가증으로 검증된 계정 = 이 PC 가 묶인 계정)만. QR 기기는 싣지 않는다(cid 가 있어도) —
  `origin` 은 늘 `"account"`, `qr`·`qr_claimed` 는 보내지 않는다.
- **항목 = 계약 필드 8개뿐**(이 순서): `cid` · `level`(실효 단계 — 폰 `hello.r.level` 과 같은 값, 지운 기기는 `null`) · `kind`(PC 사람이 확정한 종류, 확정 전엔
  `unknown`) · `kind_confirmed` · `approve`(기기 관리 권한을 지금 쓸 수 있나) · `origin` · `state`(`approved` · 서버 보류면 `hold` · 지운 기기는 `revoked`) ·
  `path`(지금 경로 `relay`·`direct`·`lan`, 붙어 있지 않으면 `offline`). 기기 이름·pid·앱 문자열·접속 시각·계정 표지는 싣지 않는다.
- **전체 스냅숏**: 서버는 스냅숏에 없는 기기의 미러를 비운다. 그래서 PC 에서 지운 계정 기기는 **지운 뒤 처음 나가는 스냅숏에 한 번** `revoked` 로 싣는다
  (마지막으로 서버가 받은 목록 = meta `remote.grants_sent` — 앱을 다시 켜도 남는다). 서버가 받은 뒤 스냅숏에서 빠지고, 서버는 그때 미러를 비운다.
- **보내는 때**: 스냅숏이 바뀌면(기기 승인·단계·종류 확정·보류/해제·지우기·경로·계정 연결) 마지막 바뀜 뒤 3초 조용해지면 한 번(계속 바뀌어도 첫 바뀜 뒤 15초 안).
  바뀜은 2초마다 스냅숏을 견줘 찾고, 기기 지우기·서버 보류·경로 바뀜·계정 연결·묶임은 곧바로 깨운다. 바뀜이 없어도 10분(±20%)마다 다시 보낸다.
  **자동 다시 붙기**(사람이 깨우지 않은 다시 붙기 — 끊긴 뒤 다시 붙기 · 자동 다시 묶기 · `env_reactivated`)로 묶인 직후의 첫 보내기는 묶인 때부터
  3초 + **0~10초 고르게**(서버 재시작 뒤 모든 PC 의 미러가 몰리지 않게). 앱 시작·사람이 건 다시 붙기로 묶였거나, 그 사이 기기 권한이 바뀌면(PC 사람의 승인·단계·종류·지우기) 보통 3초 디바운스로 보낸다.
  실패 뒤 백오프가 더 늦으면 백오프를 따른다.
- **보내지 않는 때**: 폰 연결 꺼짐 · "계정 기기 접속" 끔 · 이 서버(운영·개발)의 계정 연결 없음 · 묶인 계정이 다름 · 계정 단계가 탈퇴·밀려남(`taken`)·해제·재사용·손상·읽기 실패.
- **실패**: `401` → 받아 둔 토큰을 버리고 새로 받아 **한 번만** 다시 · `404`·`410` → 계정 연결 점검(토큰을 새로 받는다 — 환경이 정말 없어졌으면 토큰 받기의
  `410 ENV_REMOVED` 로 §3-4 규칙대로 멈춘다) · 그 밖(망·5xx·429·그 밖 4xx) → 15초부터 두 배씩 5분까지(±20%, `Retry-After` 는 10분까지 따른다).
  미러는 자기 스레드에서만 기다린다(화면·중계는 기다리지 않는다). 미러의 토큰 받기는 **계정 단계를 바꾸지 않는다** — 일시 오류로 화면이 `offline` 이 되거나,
  받은 토큰으로 `auth` 의 즉시 다시 묶기(§4)가 지워지지 않게(확정 신호 — 410·재사용·무효·탈퇴 — 는 같게 처리).
- 진단 기록(`relay.log`)에는 개수·상태 코드만 남긴다(토큰·자격증명·cid 없음).

## 7. 능력(caps — RELAY.md §8-1 에 더함)

PC 는 `hello.p.caps` 를 보낸 클라이언트에게 그 기기가 **지금** 부를 수 있는 것만 알린다(알림은 판정이 아니다 — rpc 가 부를 때마다 다시 본다).
보류된 기기에는 아무것도 알리지 않는다. 아래 "계정 PC" = 이 PC 가 로컬로 환경 id ∧ 묶인 계정을 가짐(§4 의 env 묶음 판정·직접 연결과 같은 한 함수).

| 이름 | 알리는 때 |
|---|---|
| `permit1` | 이 PC 가 계정에 묶여 있고 "계정 기기 접속"이 켜져 있다(허가증 실린 hello · `permit_refresh`) |
| `claim1` | 계정 PC 의 QR 기기(cid 없음 — `claim`) 또는 기기 관리 권한 기기(`env_enroll`) |
| `admin1` | 기기 관리 권한이 살아 있다(`devices` · `device_set`) |
| `offer2` | `admin1` + 계정 PC + 원격으로 새 기기 들이기 켬(`offer_bind`) |

## 8. 서버와 맞출 것(PC 가 가정하는 서버 동작)

PC 구현과 시험(가짜 서버 — `src-tauri/src/relay/account_tests.rs`)이 가정하는 것. 서버가 다르면 이 절과 시험을 함께 고친다.

1. 응답 envelope: 성공 `{"data": …, "meta": …}` · 오류 `{"error": {"code": "<대문자 상수>", "message", "details"?}}`. PC 는 코드를 대소문자 구분 없이 읽는다.
   응답 본문은 64 KiB 까지만 읽는다. 리다이렉트를 따르지 않는다.
2. 환경 토큰은 `Authorization: Bearer <token>` 으로 싣는다(`keep` · `unlink` · 상태 조회 · 권한 미러).
3. `challenge` 응답: `challenge` 와 `srv_eph_pub` 는 b64url **32바이트**, `acct` 는 소문자 hex 16자.
4. `enroll` 응답: `env_id` ULID · `acct` = challenge 의 `acct` · `cred` = `ec1.` + b64url(최대 128자).
5. `env-token`: 회전 규칙 §3-4(10분 멱등 · 재사용이면 계열 폐기 `CRED_REUSED` · 폐기·모르는 값 `CRED_INVALID` · 지운 환경 `410 ENV_REMOVED`).
   토큰은 인쇄 가능한 ASCII 4 KiB 이하.
6. 허가증 `iat` 는 서버 시각, `exp − iat ≤ 60`. 매번 새 `jti`.
7. `ready.plan.grace_until` 은 ISO 8601(UTC) 문자열, `notice_id` 는 `[A-Za-z0-9._:-]` 64자 이하.
8. 상태 조회 응답 `{"status": "active"|"revoked", "cap"}` · 다른 계정의 cid 는 404.
9. 브라우저 화면 경로 `/app/desktop-link`(등록) · `/app/ai/envs`(환경 목록 — 남길 컴퓨터 고르기). 웹이 다른 경로를 쓰면 PC 상수를 바꾼다.
10. 일회 코드: 폰 길(`env-codes`)의 코드는 `[A-Za-z0-9-]` 4~64자(rpc `env_enroll` 이 이 꼴만 받는다) · 루프백으로 오는 코드는 `[A-Za-z0-9._~-]` 256자 이하.
11. `ready.env` 는 그 연결 host 의 `env_auth` 토큰이 가리키는 환경 id 다(PC 가 자기 환경 id 와 대조 — 다르면 묶지 않는다). `env_auth` 없는 host 에는 새 필드를 보내지 않는다.
12. 계정 경로(`join v2`)로 연 통로의 `open` 프레임에 `"via":"env"` 를 싣는다(PC 는 그 통로를 텍스트 전용으로 낮춘다 — 빠뜨리면 계정 기기만 낮춘다).
13. 이름(환경·기기)은 RELAY.md §7-2 대로 표준화한다 — 입력 바깥 상한 4,000 코드포인트, 40자 자르기는 표준화 뒤.
14. 권한 미러(§6-1): 항목 256개까지 · `kind_confirmed`·`approve` 는 JSON 참/거짓(서버는 0·1 도 받는다) · 값이 허용 밖이거나 cid 가 이 계정의 활성 클라이언트가
    아니면 그 항목만 무시하고 `ignored` 에 센다 · 스냅숏에 없는 기기는 미러를 비운다(`cap` 은 두고) · 토큰의 환경과 경로의 환경이 다르면 404 · 지운 환경은 410
    (계약표에는 401·404 만 — PC 는 410 도 404 처럼 점검한다). 서버는 미러 가운데 `state=revoked` 만 허가증 발급에서 본다(그 기기의 이 환경 허가증 `revoked` 거절).

## 9. `docs/remote-vectors.json`

모든 키·시드는 **시험 전용**(`SHA-256("ai-inbox remote-vectors v1 — 시험 전용 / <이름>")`)이고, 이름도 시험임이 드러나게 `kid` `test-1`·`test-2`(키 이름 `test_1`·`test_2`·
`test_attacker`)다 — 고정 키 자리에 들어가면 빌드가 실패한다(§2-5). PC 시험(`relay/remote_vectors.rs`)이
파일을 글자 그대로 다시 만들어 대조하고, 사례마다 실제 검증기를 돌려 손으로 적은 기대값과 맞춘다. 파이썬 등 다른 구현도 같은 결과여야 한다.

| 절 | 내용 |
|---|---|
| `permit.limits` | `payload_bytes`(768 — 정의) · `permit_chars`(1,115 — 도출)와 도출식 · `payload_serialization`(UTF-8 원문·공백 없음·`\u` 금지) · 수명·시계 여유·`jti` 기억 |
| `permit.keys` | 시험 서명키 `test_1`(현재 자리)·`test_2`(다음 자리, 둘 다 고정 키로 둔다)·`test_attacker`(같은 `kid` `test-1`, 다른 키 — 고정하지 않는다): Ed25519 시드 hex · 공개키 |
| `permit.pc` · `permit.client` | 이 PC(환경 id · 정적 공개키 · `epk` · 계정)와 클라이언트(cid · `cpk`) |
| `permit.cases[]` | `name` · `note` · (서명된 사례) `payload`(또는 `payload_hex`) · `signing_input_hex` · `sig_b64url` · `permit` · `check{purpose, now(PC 시각), offset(없으면 null), device_cid?, device_permit_acct?}` · `expect{ok, cap, p2p, …}` 또는 `expect{ok:false, reject:<코드>}` · `then`(같은 검증기로 한 번 더 — 재전송) |
| `pop` | PoP 입력·중간값(X25519 결과·HMAC 입력)·결과 |
| `pkce` | verifier → S256 challenge |
| `offer_code` | 12자 코드 정규화 → `s`(PBKDF2-HMAC-SHA256, `conoti-ai-offer/1`, 100,000회) |
| `names` | 이름 표준화(RELAY.md §7-2) 입력 → 출력 |
| `relay_frames` | v1 host · env host · env host 의 `ready` 예 · `note` 종류 |

서버 구현 대조 순서: (1) `keys` 시드로 공개키가 같은지 (2) 서명된 사례마다 `signing_input_hex` 를 시드로 서명하면 `sig_b64url` 과 같은지(Ed25519 는 결정적)
(3) 서버 쪽 허가증 1차 검사가 같은 `reject` 를 내는지(서버는 `env`·`acct` 등 대상 고정은 발급 때 보장하므로 형식·서명·시계·`jti` 위주) (4) PoP 를 서버 임시키 쪽에서 계산해 같은지.
