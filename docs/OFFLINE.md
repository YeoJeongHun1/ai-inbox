# 오프라인 스위치 (`AI_INBOX_OFFLINE`)

환경변수 `AI_INBOX_OFFLINE` 을 `1` 또는 `true`(대소문자·앞뒤 공백 무시)로 두고 앱을 실행하면, 앱이 **바깥으로 나가는 연결을 시작하지 않는다**.
시험·화면 점검이나 네트워크 없이 쓰는 PC 에서, 설정(업데이트 확인·폰 연결 등)을 하나하나 끄지 않고 한 번에 막으려고 둔다.
그 밖의 값(없음·`0`·`false`·`yes` 등)은 꺼짐이고 동작은 지금 그대로다. 공개 빌드·내부 시험 빌드 모두 읽는다.

```sh
AI_INBOX_OFFLINE=1 "/Applications/Conoti AI.app/Contents/MacOS/ai-inbox"   # macOS — 실행 파일을 직접 띄운다(Dock·Finder 로 열면 환경변수가 넘어가지 않는다)
```

정본 코드는 `src-tauri/src/net_gate.rs` — 진입점마다 `net_gate::allowed()`·`check()` 를 본다.

## 막는 것

| 진입점 | 코드 | 스위치가 켜졌을 때 |
|---|---|---|
| 새 버전 자동 확인(시작 30초 뒤·6시간마다) | `update.rs` `spawn` → `auto_check` | 부르지 않는다(디스크에 깔린 새 판 확인은 로컬이라 그대로) |
| [지금 확인] · [업데이트] | `update.rs` `check` · `install` | 고정 문구 오류 · 확인 시각·지난 오류를 바꾸지 않는다 |
| 폰 연결 중계(웹소켓 443) | `relay/client.rs` 연결 스레드(`relay::wanted`) · `relay/transport.rs` `RelayConn::connect`(이름 풀기 전)·`connect_limited`(소켓 전) | 붙지 않는다 — `relay.enabled` 설정은 그대로 둔다 |
| 새 결과·이미지 요청 푸시 | `relay/client.rs` `push` · `push_img` | 보내지 않는다 |
| 직접 연결(P2P, 기능 `p2p` 빌드) | `relay/p2p/mod.rs` `p2p_on` | caps 에 `p2p1` 없음 · `p2p_offer` 는 `p2p_off`(꺼진 빌드와 같은 답) · PeerConnection·UDP 0 |
| 페어링 QR 만들기 | `api.rs` `relay_new_offer`(`enable_for_offer`) | 폰 연결을 켜지 않고 고정 문구 오류 |
| [폰] 창을 열 때의 자동 QR | `src/offline.ts` `shouldAutoOffer` | 만들지 않는다(스위치 상태를 묻는 중에도 기다린다) |
| PC 계정 연결 API | `relay/account.rs` `HttpApi::call` | 망 오류와 같은 `NET` — 저장된 연결·토큰은 그대로 |
| 브라우저로 계정 연결 | `relay/account.rs` `link_with_browser` | 브라우저·루프백을 열지 않는다 |
| 코노티 계정 로그인 API(복원·갱신·로그인·웹뷰 셸 받기) | `account_login/http.rs` `HttpAuth::send` | 망 오류와 같은 `NET` — 로그인은 서버 확인이 먼저라 브라우저를 열지 않고, 웹뷰 셸은 창을 만들지 않는다 |
| 모델 호출(이력 검색·태그 제안·응답 요약) | `llm.rs` `complete` · `complete_light` · `digest.rs` 요약 스레드 | CLI 를 찾거나 띄우지 않는다 · 하루 호출 수를 세지 않는다 · 요약은 그 회차를 건너뛴다 |
| 이미지·작업 위임 실행 | `image_job.rs` `run_next` · `delegate_job.rs` `run_pick` | 허용된 요청도 띄우지 않고 그대로 기다린다(실패로 바꾸지 않는다) |
| 꺼진·쉬는 세션 이어서 실행 | `deliver.rs` `launch_policy`(`claude --bg --resume` · `codex exec resume`) | 띄우지 않는다 — 쉬는 세션을 멈추지도 않는다 |
| 새 작업 | `deliver.rs` `start_session_with` · `codex.rs` `start_with` | 띄우지 않는다 |
| 대화 압축·비우기 | `slash.rs` `run_job`(`claude -p --resume … /compact`) | 띄우지 않는다 — 쉬는 세션을 멈추지도 않는다 |

## 막지 않는 것 (바깥 연결이 아니다)

- 루프백 리스너(로그인·계정 연결 콜백 대기 — 위 시작이 막혀 열리지 않는다) · 유닉스 소켓(단일 실행·세션 IPC) · 표준입출력 MCP(`ai-inbox mcp`)·채널
- 로컬 CLI 확인(`claude --version`·로그인 상태·`codex login status`) · git · 터미널 열기 · 파일 감시
- 실행 중인 세션에 글 넣기(대기 훅·채널 — 세션 자체의 연결은 그 세션 프로세스의 것)
- 사용자가 누른 바깥 링크를 시스템 브라우저로 열기(앱의 연결이 아니다)
- 화면(웹뷰)은 CSP `connect-src ipc: http://ipc.localhost` 로 원래 바깥에 붙지 않는다

## 보안 성질

- **끄는 쪽으로만 작동한다.** 꺼져 있으면 모든 판정이 지금 그대로고, 켜져 있으면 "시작한다"를 "시작하지 않는다"로만 바꾼다. 어떤 설정·권한·경로도 켜거나 넓히지 않는다.
- **앱이 켤 때 한 번 읽고 고정한다.** 실행 중에 바꾸는 명령·설정·IPC·폰 요청이 없다. 화면은 읽기만 한다(`net_offline`).
- **새 입력 경로가 없다.** 읽는 것은 이 프로세스의 환경변수 하나뿐이고 값은 참/거짓 판정에만 쓴다. 앱을 띄우는 사람(같은 사용자 권한)만 정할 수 있다.
- **막는 일은 Rust 진입점이 한다.** 화면 쪽 판단(안내 띠·자동 QR)이 틀려도 바깥 연결은 열리지 않는다.
- **켜져 있으면 보인다.** 설정 화면 머리와 [폰] 창에 "오프라인 모드(환경변수)" 띠가 뜨고, 진단([진단 복사])에 `오프라인 스위치: 켬`, 시작 로그(표준 오류)에 `[net] 오프라인 스위치: 켬` 한 줄이 남는다(값 원문은 옮기지 않는다) — 업데이트 확인이 모르게 꺼진 채로 남지 않게.
- 망 오류 흉내(`NET`)는 지금 망이 끊겼을 때와 같은 길이라 저장된 로그인·계정 연결·토큰을 지우지 않는다.

## 시험

`cargo test offline`(네 구성 모두) — 진입점마다 스위치를 켠 스레드에서 로컬 가짜 서버(접속 수)·가짜 실행기(호출 수)로 연결을 시도하지 않음을, 끈 상태에서 지금 동작을 본다.
`npm test` 의 `tests/offline.test.ts` — 자동 QR 판단·안내 띠·명령/변수 이름 일치.
시험용 하네스: 위 "막지 않는 것"의 로컬 CLI 확인(설정의 이력 감지 등)은 스위치가 켜져도 실제 `codex`·`claude` 를 부른다 — 개발(debug) 빌드는 `AI_INBOX_CODEX_BIN=<가짜 codex 절대 경로>` 로 `codex` 만 가짜 실행 파일로 바꿀 수 있다(릴리스 빌드는 공개·내부 시험 모두 읽지 않음 · `codex.rs` `locate`). `claude` 에는 같은 변수가 없다.
