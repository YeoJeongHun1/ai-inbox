# 세션 정리·전환 스킬 (`conoti-sessions`, 0.13.0)

끝난 세션이 폰 목록에 쌓이고, 같은 이름의 세션이 여럿(살아 있는 것·끝난 것) 나와 진짜를 찾기 어렵고, 세션을 음성으로 옮기고 싶다는 세 문제를
**Claude Code·Codex 안에서 도는 스킬 하나**로 푼다. 처리는 그 세션의 구독 한 턴이다 — 앱은 모델을 부르지 않는다(앱 AI·잉크·에너지 없음).

| 부분 | 파일 |
|---|---|
| 스킬 원본(경로 없음 — 설치본에만 채운다) | `src-tauri/skills/conoti-sessions/` (`SKILL.md` · `scripts/conoti-session`(sh) · `scripts/conoti-session.cmd`) |
| 스킬 설치·제거 | `src-tauri/src/skill.rs` — 훅 설치·제거(`install.rs`)가 함께 부른다 |
| 명령 `ai-inbox session …` · 앱 쪽 명령 스풀 처리 | `src-tauri/src/session_cli.rs` |
| 살아 있음 판정 | `src-tauri/src/live.rs` |
| 말한 이름 해석(폰 음성 매처와 같은 규칙) | `src-tauri/src/name_match.rs` |
| 폰 이벤트 `{"ev":"focus"}` | `src-tauri/src/relay/client.rs` `send_focus` · 규격 `docs/RELAY.md` §4-5 |
| 폰의 목록·정리·되돌리기(`session_list`·`session_tidy`·`session_undo`, caps `sess1`) | `src-tauri/src/relay/sess_rpc.rs` — 이 문서의 함수를 그대로 부른다 · 규격 `docs/RELAY.md` §4-6 |
| 데스크톱의 "세션 정리"(규칙 분석 · 정리 버튼 · 하루 한 번 자동 확인) | `src-tauri/src/session_tidy.rs` · 화면 `src/components/SessionTidyDialog.tsx` · `src/sessionTidy.ts` — §6-2 |

## 1. 흐름

```
폰(세션 A 화면) 받아쓰기: "세션 전환 알파 영이"  →  reply{sid:A, rid:R}  → (기존 폰 답 겹: 기기 허용·차단·확인) → A 에 전달
A 의 모델: 스킬 설명과 맞음 → <래퍼> focus --to "알파 영이"
  CLI: 호출한 세션 = A(§4) → 이름 해석 → 대표 B → 명령 스풀 {op:focus, from:A, to:B} → 앱 응답을 3초까지 기다림
앱(수집 틱 ≤1.5초): A 에 10분 안에 전달된 폰 답 가운데 마지막 것 → 그 기기 D · rid R
  → D 가 연결돼 있고 focus1 을 알렸으면 D 의 통로에만 {"ev":"focus","sid":B,"rid":R} (1초에 한 번)
  → A 의 이번 요청(그 폰 답으로 시작된 것)을 읽음·알림 완료로 — 확인 답이 "새 결과" 푸시를 울리지 않게
  → 응답 ok | old_phone | not_phone | phone_offline | not_found | busy
폰 D: R 이 자기가 보낸 답이고 앱이 앞에 있을 때만 B 화면으로 (폰 쪽 구현 — 이 레포 밖)
```

## 2. 명령 — `ai-inbox session <동사>`

출력은 JSON 한 줄. 모델에게 갈 칸만 싣는다: **사용자가 붙인 세션 이름**(첫 요청 글로 만든 이름은 싣지 않는다) · 상태 · 상대 시각 · ID 앞 6자(`h`).
요청·응답 글과 경로는 싣지 않는다(같은 도구 안의 같은 이름 충돌을 가를 때만 폴더 끝 이름). 오류도 `{"result":"<코드>"}` 로 돌려주고 0 으로 끝난다(인자 오류만 2).

| 동사 | 결과 |
|---|---|
| `list [--all-agents]` | `{"me":{name,agent}?, "groups":[{name, agent, live:[{h, st, ago, sure?}], ended, pick, ago?, me?}], "unnamed":{live, ended}, "other_agents"?:{codex:n}, "more"?}` — 기본은 **호출한 세션과 같은 도구의 이름만**, 다른 도구는 묶음 개수만. 40묶음까지 |
| `resolve "<말>"` | 진단 — 이름 해석만 |
| `focus --to "<말>" [--pick <h>] [--from <id>]` | `{result, name, agent}` · `result`: `ok` · `confirm`(퍼지 하나 — 되묻기) · `ambiguous`(`cands` 또는 같은 이름 둘 이상 실행 중이면 `live_cands:[{h, since, dir?}]`) · `not_found`(`similar`) · `old_phone` · `not_phone` · `phone_offline` · `app_off` · `busy` · `no_caller` · `from_mismatch` · `pick_not_found` |
| `tidy [--dry-run]` | `{"archived":n, "kept":{unread, pinned, active, pending, sched, history, must}, "batch"}` — **보관만**(지우기 없음) · 폰 답으로 시작됐는데 그 폰에 기록 관리가 없으면 `{"result":"not_allowed"}`(아래) |
| `undo` | `{"restored":n, "batch"}` 또는 `{"result":"nothing"|"expired"|"not_allowed"}` |

**폰 답으로 시작된 정리·되돌리기**: `tidy`(실행 — `--dry-run` 은 쓰지 않으므로 제외)·`undo` 는 **폰 답 기원**이 있으면 **그 기기 전부**가 실효 "기록 관리 허용"이고
PC 의 "폰 답 받기 멈춤"이 아닐 때만 한다(폰 rpc `session_tidy`·`session_undo` 와 같은 조건 — `session_cli::phone_manage_check`). 폰 답 기원 = 폰 답(전달 중·전달됨·처리됨,
예약에서 온 줄 포함, 3일 안) 가운데 ① 그 답으로 시작된 요청(`result_turn`)이 아직 끝나지 않은 것(시간과 무관 — 긴 작업 뒤 "끝나면 정리해") ② 아직 요청과 이어지지 않은 답 가운데
10분 안에 들어왔거나 끝나지 않은 요청이 시작되기 1분 전 이후에 들어온 것 ③ 아직 이어지지 않은 10분 안의 다른 세션 답인데 호출 세션이 그 뒤에 생긴 것(꺼진 세션을 이어서 실행해
새 세션 ID 가 생긴 경우). 끝난 요청과 이어진 답은 보지 않는다 — 폰 작업이 끝난 뒤 터미널에서 직접 부른 정리는 막지 않는다.
호출 세션은 **조상 프로세스의 등록부(PID·시작 시각 대조)로 확인한 Claude 세션만** 믿는다(`verified_caller` — `CODEX_THREAD_ID`·`CLAUDE_PID`·`CLAUDE_CODE_SESSION_ID` 는
명령 앞에 붙여 바꿀 수 있어 여기서는 보지 않는다). 확인하지 못하면(Codex · Windows · 터미널) **모든 세션**의 폰 답 기원을 본다. 막으면 `{"result":"not_allowed","why":…}` —
`phone_work`(이 세션에 권한 없는 폰의 작업) · `paused`(멈춤 중 폰 작업) · `unverified_caller`(호출 세션을 확인 못 했고 어느 세션엔가 권한 없는 폰의 작업)이고 아무것도 바꾸지 않는다.
폰 답 기원이 없으면 예전 그대로다. 한계: 세션의 AI 는 그 세션의 권한으로 셸을 쓰므로 이것은 스킬 명령 경로의 확인이고, 최종 경계는 그 세션의 권한 설정이다.

`AI_INBOX_INTERNAL=1`(앱의 모델 호출)·내부 작업 폴더에서 부르면 `{"result":"internal"}` 만 내고 아무것도 하지 않는다. DB 가 없으면 `no_data`(새로 만들지 않는다).
진단용으로 `AI_INBOX_DATA_DIR` 를 주면 그 폴더(데이터 폴더 사본)에서 돈다(`ingest-once` 와 같다 — 공개 빌드에서도 받는다. 앱 본체는 개발 빌드에서만).

## 3. 살아 있음 · 같은 이름 · 정리

- **살아 있음은 다시 잰다**(DB 의 `live_status` 는 믿지 않는다 — `live.rs`). Claude: 등록부 `<설정 폴더>/sessions/<pid>.json` + PID 생존 + 등록부 `procStart` 와
  그 PID 의 실제 시작 시각(UTC, `ps -o lstart` 꼴 · 공백 정규화) 대조 → `live`. 대조를 못 하면(`procStart` 없음 · macOS 밖) `live?` — 정리하지 않는다.
  시작 시각이 다르면 PID 재사용이라 끝난 것. Codex: 잠금 파일을 잡지 않고 본다 → `live`, 판정할 수 없는 플랫폼(Windows)·옛 Codex 는 `unknown` — 정리하지 않는다.
- 앱의 수집기도 같은 대조를 쓴다(macOS — 등록부 줄마다 시스템 호출 한 번). 그리고 시작할 때 DB 에 남은 Claude "실행 중" 표시를 메모리에 올려 첫 등록부 대조가
  지금 없는 세션을 지운다 — 앱이 꺼져 있던 동안 끝난 세션이 "실행 중"으로 남지 않게(`ingest::live_from_db`).
- **묶음 키** = 표시 이름(`live_name → title → agent_name`)을 NFKC → 소문자 → 기호를 공백으로 → 공백·`-`·`_`·`.` 제거 → 숫자 앞 0 제거. 도구별로 따로 묶고,
  이름 없는 세션은 묶지 않는다. **대표**는 일하는 중 > 권한 대기 > 쉬는 중 > `live?` > 끝남 순, 그다음 최근 활동.
- **정리 대상**(모두): 다시 잰 결과가 끝남 ∧ 마지막 활동 뒤 30분 ∧ (같은 묶음에 더 최근이거나 실행 중인 세션 ∨ 끝난 지 N일 — 설정 `setting.session_tidy_days`, 기본 1)
  ∧ 기존 안전 조건(`archive::safe_to_tidy_ids` — 고정·이력 보관·DB 상 실행 중·진행 중·안 읽은 결과·전달 대기·걸린 예약 없음) ∧ 반드시 답해야 할 사항 없음.
  안전 조건은 `BEGIN IMMEDIATE` 안에서 다시 보고 `archive::archive_at` 으로 보관한다(한 정리의 보관 시각은 같다). 보관한 세션에 새 요청·끝난 결과가 오면 수집기가 목록으로 되돌린다(기존 규칙).
- **되돌리기**: 마지막 정리 묶음(meta `session_cli.last_tidy`)만, 7일 안에서, **그 정리가 매긴 보관 시각 그대로인 세션만** 되돌린다(그 뒤 사람이 따로 보관한 것은 그대로). 한 번 되돌리면 묶음 기록이 사라진다.
  아무것도 정리하지 못한 정리는 앞 묶음을 지우지 않는다.

## 4. 호출한 세션 · 말을 보낸 폰

- **호출한 세션**(CLI 가 스스로 찾는다 — 모델이 넘기는 값에 기대지 않는다): 1) Codex 가 셸 명령에 넘기는 `CODEX_THREAD_ID` 2) Claude Code 가 넘기는 `CLAUDE_PID` 의 등록부
   (시작 시각 대조 — 등록부의 세션 ID 가 `/clear` 뒤의 새 ID 다), 등록부가 없으면 살아 있는 그 PID 와 `CLAUDE_CODE_SESSION_ID` 3) 조상 프로세스 12단계의 등록부.
   `--from` 을 주면 찾은 값과 같아야 한다(다르면 `from_mismatch`). 아무것도 못 찾으면 `--from` 이 있을 때만 그 값을 쓴다(터미널에서 직접 — 아래 폰 조건 때문에 화면은 옮기지 않는 것이 보통이다).
- **보낸 폰**은 앱이 정한다: `conoti_reply` 에서 그 세션·`device ≠ desktop`·`state ∈ (delivered, handled)`·`delivered_at` 10분 안·예약에서 온 줄 아님 가운데 마지막 것.
  없으면 `not_phone` — 터미널에서 친 명령은 폰 화면을 옮기지 않는다.

## 5. 명령 스풀(CLI → 앱)

폰 통로는 앱 프로세스만 쥐고 있어 CLI 는 한 방향 우편함으로 건넨다: `<데이터 폴더>/spool/cmd/<nonce>.json`(폴더 700 · 파일 600 · 4 KiB 한도 · 임시 파일 → rename),
응답 `spool/ack/<nonce>.json`. 앱은 수집 틱마다 읽고 바로 지운다. 30초 넘은 명령·모르는 `op`·큰 파일은 처리하지 않고 지운다(응답도 없음). `op`: `focus` · `changed`(정리·되돌리기 뒤 목록·폰 새로 고침).
앱이 꺼져 있으면(3초마다 쓰는 앱 표시 `prompts/app.json` 이 낡음) 스풀을 쓰지 않고 `app_off`. 응답이 3초 안에 오지 않으면 자기 명령을 거두고 `app_off`.

## 6. 스킬 설치·제거

- 훅 설치(`install-hooks` · 설정 화면 "설치·다시 설치")가 **그 PC 에 있는 도구에만**(설정 폴더가 있을 때) 함께 만든다. 두 도구가 같은 `SKILL.md` 원본을 쓴다.
  - Claude Code: `<CLAUDE_CONFIG_DIR 또는 ~/.claude>/skills/conoti-sessions/` — frontmatter `allowed-tools: Bash(<래퍼 절대경로> *)` 로 그 래퍼만 허용
  - Codex: `<CODEX_HOME 또는 ~/.codex>/skills/conoti-sessions/` + `rules/conoti-ai.rules`(첫 줄 표식 + `prefix_rule(pattern=["<래퍼>"], decision="allow")` 한 줄)
  - 폴더에 표식 `.conoti-ai-skill`(판 번호). 래퍼는 700, 나머지 600. 앱은 켜질 때마다 `<데이터 폴더>/cli-path`(600)에 지금 실행 파일을 적는다 — 래퍼가 먼저 이것을 보므로 앱 폴더가 바뀌어도 스킬을 고칠 필요가 없다.
    이미 설치한 도구의 사본만 판·내용이 바뀌었을 때 다시 쓴다(새로 만들지 않는다 · 같으면 수정 시각도 그대로).
- **사용자 파일을 덮지 않는다**: 표식이 없는 같은 이름 폴더·표식 줄이 없는 같은 이름 규칙 파일은 그대로 두고 `foreign` 으로 알린다. Codex 스킬 폴더가 남의 것이면 허용 규칙도 만들지 않는다(남의 래퍼를 허용하게 되지 않게).
- **제거**(`uninstall-hooks` · Windows 제거기의 `uninstall-own-hooks`)는 표식이 있는 우리 파일만 지운다(사용자가 그 폴더에 둔 다른 파일·폴더는 남는다). `uninstall-own-hooks` 는 다른 위치의 살아 있는 사본의 훅이 남아 있으면 스킬을 남긴다.
- 상태는 `hook-status` 의 `skill` 칸(`installed` · `absent` · `no_tool` · `foreign` · `error`).
- 설정 화면의 훅 설치 단추 옆에 이 설치(두 스킬 폴더 · Codex 허용 규칙 파일)를 알린다. 스킬만 따로 끄는 설정은 없다 — 훅 [제거]가 함께 지운다.
- Windows: Claude Code(Git Bash)는 sh 래퍼, Codex(PowerShell)는 `.cmd` 래퍼를 가리킨다.

## 6-1. 폰에서 같은 일 — `session_list` · `session_tidy` · `session_undo` (RELAY §4-6)

폰이 세션 목록을 보고 정리(보관)·되돌리기를 하는 요청. 스킬과 **같은 함수**를 부른다 — `load_rows`·`build`(묶음·대표)·`World::now`(다시 잰 살아 있음)·
`tidy_candidates`(정리 후보 + 까닭 `dup`/`old`)·`tidy_preview`(안전 조건·남긴 까닭)·`tidy_apply`(보관)·`undo_apply`·`undo_status`. 다른 점은 모양뿐이다:

| | 스킬(모델에게) | 폰 |
|---|---|---|
| 도구 | 기본은 부른 세션과 같은 도구만 | 모든 도구(폰은 이미 `sessions` 로 모든 이름을 본다) |
| 세션 표시 | ID 앞 6자(`h`) · 상대 시각 글(“5분”) | 세션 ID · 시각 ISO(폰이 언어대로 그린다) |
| 정리 | `tidy` 한 번 | 미리보기(`dry` → `plan`) 뒤 실행 — 실행 순간 다시 고른 결과가 미리보기와 다르면 `conflict`(본 것만 보관) |
| 권한 | 같은 사용자의 프로세스 | 목록 = 페어링된 기기, 정리·되돌리기 = 기록 관리 허용 ∧ 폰 답 받기 멈춤 아님 |
| 새로 고침 | 명령 스풀 `changed` | 그 자리에서 PC 화면·모든 폰에 바뀜 알림 |

되돌리기 묶음(meta `session_cli.last_tidy`)은 하나를 함께 쓴다 — 폰이 되돌리면 스킬이 한 정리도, 스킬이 되돌리면 폰이 한 정리도 되돌아간다.

**가산 필드**(RELAY §4-6-1 — caps 는 `sess1` 그대로): 폰이 요청에 `detail: true` 를 실으면 §6-2 의 데스크톱 분석 값을 더해 준다 — `session_list` 의 묶음·실행 중 줄에
`tidy: {kind, keep}`, 미리보기에 `groups`(분류별 수 · `visible` · `hidden_empty`)와 줄마다 `kind`·`keep`. `session_tidy` 에 `scope: "recommended"` 를 실으면 데스크톱
[권장대로 한 번에 정리]와 같은 고르기(끝난 중복 + 이름 없음 + 빈 세션)로 미리보기·실행한다(실행은 `session_tidy::apply` — 같은 안전 조건 재검사, 응답에 `empty`).
청하지 않은 요청의 응답은 예전과 바이트까지 같다(시험 `old_requests_keep_the_exact_shape_and_bytes`). 위 표의 "정리 `tidy` 한 번"(스킬)과 폰의 기본 고르기는 그대로다.

## 6-2. 데스크톱의 세션 정리 — 분석 · 정리 버튼 · 자동 정리 (`session_tidy.rs`)

세션 목록 머리의 빗자루 단추가 여는 "세션 정리" 대화상자다. 분석은 앱 안의 규칙(Rust)만 쓴다 — 모델을 부르지 않는다(앱 AI·잉크·에너지 없음).
살아 있음은 §3 처럼 그 자리에서 다시 재고, 묶음 키·대표도 §3 과 같다(`session_cli::build`).

| 분류 | 조건 | 기본 |
|---|---|---|
| 끝난 중복 `dup` | 끝남 ∧ 마지막 활동 뒤 30분 ∧ 요청 있음 ∧ 같은 묶음의 요청 있는 다른 세션이 실행 중이거나 더 최근 | 정리(미리 체크) |
| 이름 없는 세션 `unnamed` | 끝남 ∧ 30분 ∧ 사용자가 붙인 이름 없음 ∧ 요청 1건 이상 ∧ 마지막 활동 뒤 N일(기본 7) | 정리(미리 체크) |
| 이름 있는 오래된 세션 `old` | 끝남 ∧ 30분 ∧ 이름 있음 ∧ 요청 1건 이상 ∧ 마지막 활동 뒤 N일(기본 14) — 같은 묶음에 더 최근 것이 없어도 | 남기기(체크하면 정리) |
| 오래 쉬는 실행 중 세션 `idle` | 실행 중(`live`·`live?`) ∧ 쉬는 중(일하는 중·허락 대기 아님) ∧ 요청 있음 ∧ 마지막 활동 뒤 N일(기본 3) | 보이기만 — 정리 선택지 없음 |
| 기록 없는 빈 세션 `empty` | 끝남 ∧ 30분 ∧ 요청 0건(이름 유무와 무관) | 정리(미리 체크) — 대화상자 맨 아래 접힌 한 줄 "목록에 나오지 않는 빈 세션 N개 · 함께 정리" |

- **빈 세션은 세션 목록·폰 목록에 나오지 않는다**(목록은 보이는 요청이 있는 세션만 보인다 — 훅만 온 세션 · 요청 없이 끝난 세션이 쌓인 것). 그래서
  **배지와 대화상자 요약의 "정리 권장" 수는 목록에 보이는 세션(`dup`·`unnamed`)만 센다**(`Analysis::badge`). 빈 세션은 따로 세고, [권장대로 한 번에 정리]·자동 보관에는 함께 든다.
  같은 이름 묶음 판정도 목록에 보이는(요청 있는) 세션끼리만 한다 — 폰·스킬의 묶음(`load_rows`)과 같다.
- 일수 경계는 "N일 이상 지남"이다(정확히 N일이면 든다). `unknown` 은 어느 분류에도 넣지 않고, `live?` 는 `idle` 안내에만 든다.
- **마지막 활동** = 보이는 요청의 마지막 시각 · 세션 기록 시각 · 훅 시각 가운데 가장 늦은 것. 기록이 전혀 없으면 마지막 활동 없음으로 보이고 30분 유예도 없다.
- 정리할 수 있는 분류는 기존 안전 조건(`SAFE_TO_TIDY` — 고정·이력 보관·DB 상 실행 중·진행 중·안 읽은 결과·전달 대기·걸린 예약 — 와 반드시 답해야 할 사항)을
  통과한 것만 싣고, 걸린 세션은 까닭별 수로만 보인다. 요청 없는 세션에도 같은 조건을 건다(`archive::safe_to_tidy_ids_any`·`kept_reasons_any`).
- **적용**: [권장대로 한 번에 정리](권장 항목 전부 — 체크와 무관) · [선택한 것만 정리](체크한 것). 그 순간 살아 있음을 다시 재고 분류를 다시 고른 결과에 든 것만
  `BEGIN IMMEDIATE` 안에서 안전 조건을 다시 본 뒤 `archive::archive_at` 으로 보관한다(지우기 없음 · `session_cli::tidy_apply_in`). 결과는 보관 수와 건너뛴 까닭
  (분석 뒤 상태가 바뀜 · 안전 조건 — 보관 수에 든 빈 세션 수도 따로). 한 번 = 한 묶음 — §3 의 되돌리기(7일)를 그대로 쓴다. 폰·스킬과 같은 묶음 기록이라 **가장 마지막 정리 하나만** 되돌린다.
- **배지**: 단추에 목록에 보이는 정리 권장(`dup`·`unnamed`) 수 — 빈 세션은 넣지 않는다. 대화상자를 열거나 적용·되돌리기를 하면 다시 센다. 자동 정리를 끄면 배지도 없다.
- **자동 정리**(설정 › 기록·/clear › 세션 정리, `setting.session_tidy_auto`): 0 끄기 · **1 제안만(기본)** — 앱이 켜져 있을 때 하루 한 번(마지막 확인 시각 meta
  `session_tidy.last_run`) 분석해 배지 수만 남기고 아무것도 보관하지 않는다 · 2 권장 항목 자동 보관 — 하루 한 번 `dup`·`unnamed`·`empty` 만 위의 적용과 같은 재검사로 보관하고,
  알림 한 줄(개수만 · 목록에 보이는 세션 수와 빈 세션 수를 나눠 — 알림을 껐거나 앱을 보고 있으면 OS 알림 없이 화면 안내만)과 [되돌리기]. `old`·`idle` 은 자동으로 보관하지 않는다.
  확인은 수집 스레드가 10분마다 "하루가 지났나"만 보고, 앱을 켠 직후·처음 수집(백필) 중에는 미룬다. 진단 로그에는 개수만 남긴다(세션 이름·경로·글 없음).
- 기준 일수: `setting.session_tidy_unnamed_days`(7) · `setting.session_tidy_old_days`(14) · `setting.session_tidy_idle_days`(3), 1~365.
- **남는 세션과 그 까닭**(`Analysis::held` — 대화상자의 접힌 "정리할 수 없는 세션", 요약 아래 "남는 이유 보기"): 목록에 보이는 세션 가운데
  ① 규칙엔 들었지만 안전 조건에 걸린 것 ② 목록에 보이는 세션이 둘 이상인 같은 이름 묶음에서 정리 대상이 아닌 것(대표 포함) ③ 끝났다면 규칙에 들었을 텐데
  실행 중인지 확인할 수 없어 보류한 것(`live?`·`unknown`). 같은 이름끼리 대표(가장 최근이거나 실행 중)부터 모으고, 묶음이 아닌 것은 뒤에. 체크할 수 없다.
  까닭 코드(중요한 것부터, 줄마다 둘까지): `pinned` 고정됨 · `running` 실행 중 · `unsure` 실행 중인지 확인할 수 없음 · `unknown` 실행 여부를 판정할 수 없음 ·
  `active` 진행 중 · `db_live` 실행 중으로 기록됨(앱 기록) · `must` 반드시 답할 사항 · `pending` 전달 대기 · `sched` 예약 걸림 · `unread` 안 읽은 결과 있음 ·
  `history` 이력 보관 · `recent` 최근 30분 안 활동 · `latest` 가장 최근 세션(남김). 정리 후보 줄에도 `old_default`(기본 해제 — 이름 있는 오래된 세션)·`running`(실행 중 쉬는 세션)이 붙는다.
  까닭별 수(`kept`)는 같은 안전 조건 표시(`archive::tidy_flags_any`)로 센다 — `kept_reasons_any` 와 같은 값.
- 이 대화상자는 **/clear 로 끝난 대화의 정리(삭제 예약·이력 보관 — `docs/CLEAR.md`)와 다른 기능**이다. 세션 정리는 보관만 하고, /clear 대화의 처리는 바꾸지 않는다.
- 화면에 싣는 것: 세션 ID · 사용자가 붙인 이름(없으면 "이름 없음") · 목록과 같은 알아보기용 이름(이름 없는 세션은 첫 요청 첫 줄 28자 · 폴더 이름) · 폴더 끝 이름 ·
  도구 · 마지막 활동 · 요청 수 · 분류와 까닭. 요청·응답 본문과 전체 경로는 싣지 않는다.
- 폰(`session_list`·`session_tidy`·`session_undo`)과 스킬 `tidy` 의 고르기·안전 조건 범위·출력 칸은 그대로다 — 이 규칙은 데스크톱 분석·적용·자동 정리에만 쓴다.

## 7. 보안 — 기존 원칙과의 정합

| 원칙 | 이 기능 |
|---|---|
| 중계 서버는 내용을 모른다 | `ev:focus` 는 `ev:changed` 와 같은 Noise 통로 안의 프레임이다. 새 푸시는 없다(확인 답의 "새 결과" 푸시도 막는다). 세션 이름·경로·내용이 서버로 가는 새 길은 없다 |
| 대화가 다른 회사로 가지 않는다 | `list` 는 기본으로 같은 도구의 이름만, 다른 도구는 개수만. `focus` 는 해석을 로컬에서 하고, 다른 도구의 세션은 **정확히 말했을 때만** 대상이 되며 후보로도 보이지 않는다 |
| 폰이 부를 수 있는 것은 RELAY §4 뿐 | 화면 옮기기는 새 rpc 없이 이벤트만 — 방금 말을 보낸 그 기기의 `focus1` 통로에만 간다. 목록·정리·되돌리기는 RELAY §4-6 의 세 요청(`sess1` 통로만, 기존 권한 검사) — 보관·보관 해제만 하고 지우지 않는다 |
| 쓰기 범위 | 데이터 폴더의 보관 표시(되돌릴 수 있음)·되돌리기 묶음(meta)·명령 스풀, 그리고 설치 때의 스킬 폴더·Codex 규칙 파일 한 개. 지우기·권한 변경은 없다 |
| 같은 사용자의 다른 프로세스 | CLI 를 불러도 할 수 있는 일은 보관과, 방금 그 세션에 말을 보낸 폰의 화면 이동(초당 1회)뿐이다 |
| 폰의 권한 단계 | 폰 답으로 시작된(그 작업이 아직 끝나지 않았거나 방금 들어온) `tidy`·`undo` 는 그 폰의 "기록 관리 허용"·PC 의 멈춤을 본다(`not_allowed`) — 답 보내기만 허용한 폰의 답으로 시작된 작업은 스킬 명령으로 보관·보관 해제를 하지 못한다. 세션의 AI 가 셸로 직접 하는 일의 최종 경계는 그 세션의 권한 설정이다 |
| 로그 | CLI·명령 스풀 처리는 진단 로그를 남기지 않는다 |
| Codex 의 허용 규칙 | `prefix_rule … allow` 는 우리 래퍼 한 경로만 — Codex 는 규칙에 맞는 명령을 샌드박스 밖에서 돌린다(정리·화면 옮기기가 데이터 폴더에 써야 해서). 래퍼는 `ai-inbox session …` 만 넘긴다 |

## 8. 확인한 것 · 확인하지 못한 것 (0.13.0 작업 시점, macOS · Claude Code 2.1.292 · Codex 0.160.1)

| # | 항목 | 결과 |
|---|---|---|
| 1 | Claude Code 가 실행 중인 세션에서 새 스킬을 바로 알아보는가 | **코드 근거만**: 설치된 실행 파일에 스킬 폴더 감시(`skillChangeDetector` · "Watching for changes in skill/command directories" · `skill_directory_reload`)가 있다. 실제 세션에서 확인하지 않았다(실제 설정 폴더에 시험 스킬을 넣지 않았다) |
| 2 | Codex 스킬 폴더·모르는 frontmatter 키·규칙 파일 여러 개·allow 의 샌드박스 밖 실행 | **확인**: `$CODEX_HOME/skills/conoti-sessions/SKILL.md`(`allowed-tools` 키가 있어도)가 새 세션의 모델 입력에 실린다(`codex debug prompt-input`). `codex execpolicy check` 가 우리 규칙 파일로 래퍼 명령 = `allow`, 다른 명령 = 규칙 없음. **코드 근거만**: `rules/` 의 `.rules` 파일을 모두 읽는다("… .rules files in" 로그 문자열), 규칙에 맞는 명령은 샌드박스 밖에서 돈다(내장 안내문). `.agents/skills` 경로 문자열도 있으나 우선순위는 미확인 |
| 3 | `CODEX_THREAD_ID` 가 셸 명령으로 넘어오는가 · app-server 데몬일 때 조상 추적 | **확인**: `codex exec` 한 턴에서 모델이 돌린 셸에 36자 값이 있다. 그 값이 기록 파일의 스레드 ID 와 같은지, 데몬이 여러 스레드를 쥘 때의 조상 추적은 미확인(CLI 는 조상 추적 대신 이 변수를 쓴다) |
| 4 | Codex 샌드박스 안에서 WAL DB 읽기 | **확인**(`codex sandbox -P :workspace`, 다른 프로세스가 DB 를 연 채): `list`·`tidy --dry-run` 은 된다. 실제 보관(`tidy`)·명령 스풀 쓰기는 막힌다(`db_error` · `Operation not permitted`) — 그래서 래퍼 허용 규칙이 필요하다 |
| 5 | SessionEnd 가 대부분의 끝난 세션에 없는 이유 | 미확인 |
| 6 | 강제 종료(kill -9) 때 등록부 파일이 남는가 | 미확인 — 남아도 PID 생존·시작 시각 대조가 거른다 |
| 7 | 앱 재시작 뒤 유령 "실행 중" | 코드로 막음(시험 `ghost_live_from_a_previous_run_is_cleared_on_the_first_registry_pass`). 실제 재현은 하지 않았다 |
| 8 | `allowed-tools` 의 절대경로·공백 | 미확인 — 설치본은 사용자 설정 폴더 아래 래퍼를 가리킨다(앱 경로의 공백은 래퍼가 감춘다). 사용자 폴더 자체에 공백이 있으면 확인 필요 |
| 9 | 기기 받아쓰기가 이름을 어떻게 적는가 | 미확인 — 해석기는 폰 음성 매처와 같은 규칙(숫자말·조사·발음 키). 영어 이름을 한글로 적으면 `confirm` 으로 되묻는다 |
| 10 | `codex agents` 를 생존 신호로 | 0.160.1 의 `codex agents` 는 대화형 화면뿐(기계용 출력 옵션 없음) — 쓰지 않는다. Windows 의 Codex 생존 판정은 여전히 `unknown` |
| 11 | 일하는 중에 끼어든 명령 뒤 원래 작업으로 돌아가는가 | 미확인(실제 세션 측정 필요) — 스킬 본문이 "이 명령만 처리하고 하던 작업을 이어 간다"고 지시한다 |
| - | 호출한 세션 찾기(Claude) | **확인**: Claude Code 의 Bash 명령에 `CLAUDE_PID`·`CLAUDE_CODE_SESSION_ID` 가 있고, 그 PID 의 등록부 `sessionId` 가 같으며 `procStart` 가 `LC_ALL=C TZ=UTC ps -o lstart=` 와 같다(공백 정규화) |

## 9. 시험

`cargo test` — `name_match`(폰 매처 표 50행+) · `live`(PID 재사용·시작 시각·중복 줄·Codex 잠금·등록부 읽기 · macOS 실제 프로세스 시작 시각 = `ps`) · `session_cli`(묶음·대표·목록 칸에 경로·다른 도구 이름 없음·해석·정리 계획·
정리 안전 조건·되돌리기 묶음만·만료·화면 옮기기 대상 기기·10분 창·예약/데스크톱 제외·1초 한도·읽음 표시 범위·명령 스풀·호출한 세션 찾기) · `skill`(두 도구 설치·같은 원본·남의 폴더·규칙 보호·갱신·Windows 래퍼·원본에 개인 흔적 없음) ·
`relay::client::focus_tests`(그 기기의 focus1 통로에만 · 옛 폰·다른 기기 0 · 바이트 꼴 · 연결 끝나면 표 비움) · `ingest`(유령 실행 중) · `tests/session_cli.rs`(실행 파일 왕복: 내부 호출·DB 없음·목록에 경로 없음·정리↔되돌리기·호출 세션 없음·앱 꺼짐) ·
`relay::sess_rpc::tests`(폰 목록 칸·내용/경로 없음·상태 낱말·보관 수는 관리 기기만·미리보기→실행→되돌리기·지우지 않음·`plan` 대조·허용 단계·멈춤·크기/횟수/쓰기 간격·CLI 와 같은 고르기·되돌리기 상태 = 실제 수·7일·상한·Codex 알 수 없음) ·
`relay::sess_rpc::tests` 의 가산 필드(옛 요청 바이트 불변 · `detail` 값 · `scope` 고르기 차이·`plan` 섞기 conflict·실행·되돌리기 · 권한·멈춤·횟수·쓰기 간격) ·
`relay::client::sess_tests`(실제 요청 경로: `sess1` 되돌려 알리기·없으면 `unknown_method`·허용 단계·왕복과 바뀜 알림·재전송·한도) ·
`session_tidy`(남는 까닭 코드 전부 · 같은 이름 묶음·대표·30분 직전/직후 · 둘까지·중요도 순 · 다섯 분류와 N일 직전·정확히·직후 · 요청 0건 vs 1건 · 빈 세션은 배지에서 빠짐·묶음 판정에 안 듦 · 30분 유예 · 실행 중·`live?`·`unknown` · 안전 조건 전부(요청 없는 세션 포함) · 분석 뒤 고정·물음이 생기면 적용이 남김 ·
다시 켜진 세션은 보관 안 함 · 되돌리기 왕복 · 자동 정리 기본 제안만·하루 한 번·자동은 권장만 · 폰·스킬 고르기 불변 · 본문·경로 없음) · `tests/sessionTidy.test.ts`(화면: 묶음·미리 체크·적용할 id·문구·배지).
