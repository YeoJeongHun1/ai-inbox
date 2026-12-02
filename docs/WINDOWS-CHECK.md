# Windows 점검표

공개 전에 Windows 실기(Windows 10/11 x64)에서 초안 릴리스의 설치 파일로 확인하는 순서. 결과(해시·스크린샷)는 레포 밖에만 둔다 —
실제 대화가 찍힌 화면·로그는 커밋하지 않는다.

## 준비

- 초안의 `Conoti-AI_<판>_x64-setup.exe` 를 받아 `SHA256SUMS.txt` 와 대조한다. 같은 판 번호로 다시 빌드한 것이 있으면 판 표기 대신 **exe 해시**로 교체 여부를 본다.
- 데이터 폴더(`%LOCALAPPDATA%\com.yeojeonghun.ai-inbox`)의 `inbox.db`(+`-wal`·`-shm`)를 레포 밖에 백업한다.
- 화면 확인이 필요하면 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<포트>` 로 띄워 CDP 로 붙고, 끝나면 포트 없이 다시 띄운다.
- 보내기·이어가기·폴더 태그는 **새로 만든 스크래치 저장소에서 새로 띄운 시험 세션**으로만 한다. 기존 세션에는 보내지 않는다.
- 설치기 인자(`/S`·`/P`·`/UPDATE`·`/R`)는 **PowerShell·cmd 에서** 준다(`Start-Process -Wait -ArgumentList '/S'`). Git Bash 는 `/S` 같은 인자를 경로로 바꿔 넘겨(`MSYS_NO_PATHCONV=1` 없이) 설치기가 마법사·확인 창으로 뜬다.
- 평소 쓰는 PC 에서 A(새 설치) 뒤 B(옛 판에서 올라오기)를 이어 하면 A 에서 걸린 훅(허용 확인 훅처럼 옛 판이 모르는 줄)이 B 의 시작 상태에 남는다 — B 전에 `uninstall-hooks` 로 비우거나 그 줄을 결과에 적는다. 0.12.x 점검 때는 깨끗한 Windows 러너(`windows-latest`)에서 B 를 되풀이하는 자동 시나리오로도 같은 표를 봤다(이 저장소의 워크플로는 0.13.0 부터 돌지 않는다).

## 기본

| 항목 | 기대 |
|---|---|
| 덮어 설치(`/S`) | 종료 코드 0. 돌던 대기 훅(`ai-inbox.exe wake`)이 있어도 설치기가 끝내고 진행 |
| 하단 판 표시·정보 창 | 판 · 빌드 시각(UTC 를 사용자 시간대로) · DB 스키마 · 데이터 폴더 |
| `"<설치 폴더>\ai-inbox.exe" hook-status` | `missing_events`·`wake_missing` 비어 있음, `stale_command` 없음, `read_missing` false |
| 설정 화면 | 범주 이동·검색(Ctrl+F)·Esc |
| 폰 연결 서버 | 설정 → 폰 연결의 서버 칸이 운영 하나(`코노티 (conoti.app)`)뿐이고 고르는 칸이 없다 |
| 꺼진 세션에 입력창으로 보내기 | 답이 오고 보낸 말이 화면에 남는다 |
| Codex(npm 설치) | 설정의 Codex 실행 파일이 `codex.exe` |
| 콘솔 창 깜빡임 | 감지·이어서 실행 때 새 콘솔 창 없음 |
| 이어가기 복사 실패 | 실패 안내와 명령 직접 표시 |

## 개명 이행 — 0.10.1(AI Inbox) 에서 올라오기

0.10.1 공개판을 설치하고 자동 시작 켜기 · 훅 설치 · 폰 연결 · 시작 메뉴/바탕화면 바로가기가 있는 상태에서, 새 판 `setup.exe` 를
업데이터와 같은 인자(`/P /UPDATE /R`)로 돌리거나 앱 안 업데이트로 올린다.

| 항목 | 기대 |
|---|---|
| 설치 폴더 | `%LOCALAPPDATA%\Conoti AI\ai-inbox.exe` 만 남고 `%LOCALAPPDATA%\AI Inbox\` 는 없어짐 |
| 시작 메뉴·바탕화면 | "Conoti AI" 바로가기만(옛 것이 있던 곳에만), 알림에 "Conoti AI" 이름 |
| 프로그램 목록 | "Conoti AI" 하나(게시자 ELD), "AI Inbox" 없음 |
| 자동 시작 | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 의 값 "Conoti AI" 가 새 경로, "AI Inbox" 없음. 작업 관리자에서 꺼 두었던 경우(`StartupApproved\Run` 의 "AI Inbox" 첫 바이트 `03` — 끈 시각이 없는 `03 00 …` 포함)는 앱을 연 뒤에도 새 값이 생기지 않고 옛 값만 지워짐(0.12.1 — 0.12.0 은 첫 실행에 새 값이 켜졌다). 켜 두었던 경우(`02` 또는 값 없음)는 새 값이 켜진 채 |
| 훅 | 설치가 끝난 직후(앱을 열기 전에도 — 설치기의 `repoint-hooks`) `hook-status` 의 명령이 새 경로, `stale_command` 없음, `wake_missing` 비어 있음. 옛 경로 줄 0 · 줄 수는 그대로(훅을 더하지 않음) |
| 데이터 | 세션·읽음·별표·폰 연결이 그대로(데이터 폴더 공유) |
| 채널 등록(했다면) | 설정 → 폰 연결에 다시 등록할 명령이 보인다 |
| 새로 설치·제거 | 새 PC 설치 정상. 제거 때 "앱 데이터 삭제"를 체크하지 않으면(조용한 제거 `/S` 포함) 데이터 폴더가 남는다. 사용자가 연 제거(설정 → 앱 · `uninstall.exe` · `uninstall.exe /S`)는 settings.json 의 이 앱 훅 줄(11줄)과 읽기 허용 규칙을 빼고 다른 도구의 훅은 남긴다(0.12.1). 업데이트(`/P /UPDATE /R` · 앱 안 업데이트)·같은 판 다시 설치(`/S` · `/P`)·0.10.1 에서 올리기 뒤에는 훅이 그대로 남는다. 설치 파일을 다시 열어 고른 "제거"는 다시 설치와 구분되지 않아 훅을 남긴다(앱 설정에서 먼저 빼면 깨끗) |
