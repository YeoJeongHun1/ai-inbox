# Conoti AI

**Claude Code·Codex 에 맡긴 요청을 메신저처럼 모아 보는 데스크톱 앱** — macOS · Windows

> 이전 이름 **AI Inbox**. 0.12.0 부터 Conoti AI 로 바뀌었습니다 — 데이터·설정·훅은 그대로 이어집니다(아래 [이전 이름에서 넘어오기](#이전-이름ai-inbox에서-넘어오기)).

여러 세션을 동시에 돌리면 먼저 끝난 작업의 결과 보고가 다른 작업에 묻혀 못 보고 지나가곤 합니다.
Conoti AI 는 세션을 대화방처럼, 요청 하나를 말풍선 한 쌍(내 요청 → AI 결과)으로 보여 주고,
**아직 안 본 결과에만 파란 표시**를 붙여 놓칠 수 없게 합니다.

[English](#english)

## 무엇을 하나

- **세션 = 대화방, 요청 = 말풍선** — 텔레그램처럼 왼쪽에 세션 목록, 오른쪽에 요청과 결과가 이어집니다.
- **안 읽음 추적** — 결과 말풍선이 화면에 1초쯤 보이면 읽음. 안 본 결과는 목록 배지·메뉴 막대(macOS)·Dock 배지에 숫자로 남습니다.
- **확인 필요** — 결과가 질문으로 끝났거나(❓) 권한 승인을 기다리는 요청을 따로 모읍니다.
- **진행 중 표시** — 지금 도는 요청은 경과 시간과 "지금: Bash — 테스트 실행" 같은 마지막 동작을 실시간으로 보여 줍니다.
  백그라운드 에이전트를 기다리는 동안은 "백그라운드 작업 대기" 로 따로 표시합니다.
- **결과가 먼저** — 결과 카드는 맨 위에 "그래서 결과가 무엇인지" 한두 문장과, 답하거나 골라야 할 물음·선택지를 접지 않고 보여 줍니다.
  결과 상세 · 원인 · 과정(요약 → 상세)은 "상세 보기"에서. 응답이 소제목(결과·원인·과정·요약 …)으로 나뉘어 있으면 그대로 나눠 담고, 원문은 언제든 볼 수 있습니다.
  요약은 기본으로 이 PC 안의 규칙으로 만들고, 원하면 그 세션의 구독 CLI 의 가장 가벼운 모델(Haiku 등)로 한 번 더 요약합니다(선택 · 기본 꺼짐 ·
  그 회사의 기본 API 로 돈 세션만 — 로컬 모델·Bedrock·Vertex·다른 주소로 쓴 세션은 규칙 요약만).
- **요청 하나 = 마크다운 문서 한 장** — 말풍선을 누르면 결과(요약) · 답이 필요한 질문 · 결과 상세 · 원인 · 과정(계획 · 바뀐 파일 ·
  서브에이전트 · 작업 과정) · 요청 · 정보(모델·토큰·걸린 시간)가 결과 먼저 정리된 문서가 열립니다.
  복사하거나 `.md` 파일로 저장할 수 있습니다.
- **Codex 도 같이** — OpenAI Codex(CLI·데스크톱 앱) 세션도 같은 목록에 `Codex` 표시와 함께 모입니다. 훅 설치가 필요 없고,
  열려 있는 Codex 세션에도 입력창·폰에서 이어서 시킬 수 있습니다(열린 세션에 바로 넣기는 터미널 TUI 에서 확인 — 데스크톱 앱 대화는 확인 전). 아래 "Codex" 절.
- **입력창 · 새 작업** — 채팅 아래 입력창에서 그 세션에 이어서 시킬 수 있고(Enter 보내기 · Shift+Enter 줄바꿈),
  **새 작업**(⌘N)으로 폴더와 에이전트(Claude Code · Codex)를 골라 백그라운드로 띄울 수 있습니다. 세션이 일하는 중이면 보낸 말은 기다렸다가
  끝나면 들어갑니다. 아래 "세션에 말 넣기" 절.
- **이미지 첨부** — 입력창·새 작업에 이미지를 5장까지 붙입니다(붙여넣기 ⌘V · 끌어다 놓기 · 버튼). 세션에는 이미지 파일 경로를 넘겨
  Claude 가 직접 열어 봅니다. 폰(코노티)에서 찍거나 고른 사진도 같은 방법으로 들어갑니다.
- **기록(⌘⇧F)** — 모든 세션의 지난 요청·요약·응답을 검색하고, 보낸 메시지(PC·폰)와 이미지를 모아 보고 지웁니다.
- **세션 정리** — 세션을 보관(목록·폰에서 빼고 검색에는 남김, 보관한 뒤 새 요청·결과가 오면 저절로 복귀)하거나 이 앱의 기록에서 지웁니다.
  기록 창의 세션 탭에서 "요청 1개 이하"·"오래 조용함"으로 걸러 한꺼번에 정리합니다. 지워도 Claude Code 원본 기록(`~/.claude`)은 그대로입니다.
  연결한 폰(코노티)에서도 길게 눌러 같은 관리를 합니다(PC 설정의 기기별 "기록 관리 허용", 데이터는 PC 에만).
- **앱에서 답하기** — 응답 끝의 선택지·질문(❓)은 카드에서 바로 고르거나 질문마다 칸에 써서 보냅니다(보내기 전 검토, 계좌·비밀번호 같은 칸은 "민감"으로 가림).
  훅을 설치하면 Claude Code 의 **허용 확인 창**(도구 실행 허용)과 **질문 창**(AskUserQuestion)도 앱 카드로 받아 [허용]·[거부]·[터미널에서 답하기]로 답합니다.
  앱이 꺼져 있거나 답이 없으면 기존 확인 창이 그대로 뜨고, 앱이 스스로 허용하는 일은 없습니다. 아래 "앱에서 답하기" 절.
- **세션 명령** — 세션 메뉴 · 입력창의 `/` 목록 · 폰에서 Claude Code 세션의 **대화 압축(`/compact`) · 대화 비우기(`/clear`)** 를 시작합니다(PC 는 확인 창,
  폰은 기기 관리 권한 기기만 · 설정 → 훅·Codex → 허용 확인·질문에서 끔). 꺼진 세션과 쉬는 백그라운드 세션만 되고, 터미널에서 실행 중인 세션은 안내만 합니다.
  `/` 목록은 설치된 스킬·명령의 이름·설명도 보여 주고, 고르면 입력창에 글로 들어갑니다.
- **이미지 위임 · 작업 위임** — Claude Code 세션이 MCP 도구로 이미지 생성을 Codex 에(이미지 위임 — 훅을 설치하면 함께 켜짐), 일반 작업을 다른 쪽 AI 에
  (작업 위임 Claude ↔ Codex — 기본 꺼짐) 맡깁니다. **요청마다 이 PC 의 허용 창(또는 기기 관리 권한 폰)에서 허용해야** 실행되고, 미리 정한 범위 안에서
  허용 창 없이 보내는 "항상 허용"은 기본 꺼짐입니다. 켤 때 기간(1시간 · 8시간 · 이미지는 오늘 하루 · 무기한)과 자동 처리 상한(무제한 포함)을 고르고,
  과속 방지 · 개인정보 검사를 끄거나 확인 안 된 세션(작업은 쓰기 범위 · Codex 요청도)을 포함할 수 있습니다. 기능마다 하루 실행 상한 · 열린 요청 상한 · 구독 로그인 게이트(API 키 과금 허용)
  · 작업 위임 깊이(1 · 2 · 3 · 무제한)도 풀 수 있고, [모두 제한 없음]은 이를 한 번에 고릅니다(기본값은 그대로 — 고를 때만 풀림). 고른 것마다 경고를 읽고 확인 문구를 쳐야 켜지며,
  켜 둔 상태는 데이터 폴더에 서명해 저장되어 앱을 다시 켜도 이어집니다(메뉴 막대에 "켜짐 · 무기한 · 제한 없음" 처럼 보입니다). Codex → Claude 를 켜고 끌 때는 Codex 설정 파일의 사본을 먼저 남깁니다(아래 "개인정보와 보안").
  설정 → 훅·Codex. 일을 넘기는 길마다의 차이는 아래 "AI끼리 일 넘기기" 절.
- **구독 사용량** — Claude Code·Codex 가 이미 받아 둔 5시간·주간 사용률(도구가 알려 준 한도만 — 5시간 한도가 없는 플랜은 주간만)을 이 PC 의 파일에서 읽어 보여 줍니다(사용량을 묻는 네트워크 요청 없음 · 폰에는 숫자만).
- **스킬** — 설정 → 스킬 탭의 카드에서 세션의 AI 가 이 앱의 기능(결정 요청을 답 카드로 · 폰·예약 지시 처리 · 인수인계 · 이어받기 메모 · 음성 대화 받아쓰기 활용)을 잘 쓰게 돕는 `SKILL.md` 를
  하나씩 [적용하기]·[제거]합니다(표식이 있는 우리 폴더만 쓰고 지움 · 고친 파일은 백업 · 어떤 권한도 넓히지 않음).
- **알림** — 요청이 끝나거나 답을 기다리면 OS 알림 (앱을 보고 있을 때는 띄우지 않음, 짧은 요청 거르기·본문 숨기기 가능).
- **내장 SQLite** — 모든 기록이 앱 데이터 폴더의 `inbox.db` 한 파일에 쌓입니다. 서버가 필요 없습니다.
- **폰 연결 (선택, 코노티)** — [코노티](https://conoti.app) 앱의 홈 → **AI 작업** 에서 이 PC 의 세션·요청·문서를
  거의 그대로 보고, 답을 보내 **밖에서도 작업을 이어갑니다.** 내용은 PC 와 폰에서만 풀리는 **종단간 암호문**으로 오가고,
  코노티 서버는 암호문을 넘겨 줄 뿐 읽거나 저장하지 않습니다. 아래 "폰 연결" 절.

## 설치

[Releases](https://github.com/YeoJeongHun1/conoti-ai/releases) 에서 받습니다(설치 파일·업데이트 전용 저장소).

| OS | 파일 |
|---|---|
| macOS (Apple Silicon · Intel) | `Conoti-AI_<버전>_universal.dmg` |
| Windows 10/11 (x64) | `Conoti-AI_<버전>_x64-setup.exe` |

> **Apple·Microsoft 개발자 서명이 없는 앱입니다**(macOS 는 ad-hoc 서명).
> - macOS: 앱을 `응용 프로그램` 폴더로 옮긴 뒤 한 번 열고, 막히면 **시스템 설정 → 개인정보 보호 및 보안 → "그래도 열기"** 를 누르세요.
> - Windows: SmartScreen 에서 **추가 정보 → 실행** 을 누르세요.
>
> 받은 파일은 릴리스의 `SHA256SUMS.txt` 와 비교하세요(macOS `shasum -a 256 -c SHA256SUMS.txt --ignore-missing` · Windows `Get-FileHash`).
> 업데이트 묶음(`.app.tar.gz`·`-setup.exe`)에는 업데이터 서명(`.sig`, minisign)이 함께 있고, 앱은 내장 공개키로 서명이 맞는 업데이트만 설치합니다
> (직접 확인하는 명령과 공개키는 릴리스 본문에). GitHub 빌드 출처 증명(`gh attestation`)은 제공하지 않습니다.
> 설치 파일은 ELD 의 이용 조건을 따릅니다(아래 [이용 조건·라이선스](#이용-조건라이선스)). 오픈소스 구성 요소의 라이선스·고지는 릴리스에 첨부한 `THIRD-PARTY-NOTICES.md` 에 있습니다.

처음 켜면 최근 7일(설정에서 변경)의 Claude Code·Codex 대화 기록을 읽어 채웁니다. 이때 이미 끝나 있던 요청은 읽은 것으로 들어갑니다.

### 훅 설치 (선택, 권장)

설정(⌘, / Ctrl+,) → **Claude Code 훅 → 훅 설치**.

훅 없이도 대화 기록 파일을 읽어 동작하지만, 훅을 설치하면 작업 완료 · 권한 대기 · 세션 종료를 즉시 받아 상태가 더 빠르고 정확해집니다.

- `~/.claude/settings.json` 의 `hooks` 에 `SessionStart · UserPromptSubmit · Notification · Stop · SubagentStop · SessionEnd`
  6개 항목을 **추가만** 합니다. 제거할 때도 명령어가 정확히 `"<경로>/ai-inbox" hook` 인 항목만 뺍니다 — 다른 훅과 설정은 건드리지 않습니다.
- 함께 `PermissionRequest` 에 `"<경로>/ai-inbox" permit` 항목 하나를 겁니다 — **허용 확인 창을 앱에서 볼 수 있게 됩니다. 앱이 꺼져 있거나 답이 없으면
  기존 확인 창이 그대로 뜹니다.** 이 항목은 설치(다시 설치) 버튼을 누를 때 더해지고, 제거할 때 함께 빠집니다. 훅을 설치해 두었는데 이 항목이 빠졌거나
  옛 꼴이면 앱이 켜질 때(업데이트 뒤 포함) 이 한 줄만 지금 앱으로 맞춥니다 — **"허용 확인 훅 자동으로 맞추기"는 기본 켬 · 설정 → 훅·Codex → 허용 확인·질문에서 끌 수 있음**.
  자동으로 맞췄으면 앱 위쪽 띠가 한 번 알립니다([확인] · [앞으로 맞추지 않기]). 이미 맞으면 쓰지 않고, 훅을 설치하지 않았으면 묻지도 더하지도 않습니다.
- 처음 바꾸기 전 상태를 `settings.json.ai-inbox-backup` 에 **한 번** 남기고 이후엔 덮어쓰지 않습니다. 파일 권한도 그대로 유지합니다.
- 앱을 디스크 이미지(DMG)에서 바로 연 상태에서는 설치하지 않습니다 — 나중에 경로가 사라져 훅이 깨지기 때문입니다.
- 훅은 `"<앱 실행 파일>" hook` 을 부릅니다. 이 명령은 훅 입력에서 필요한 칸(이벤트 이름·세션 ID·경로·알림 문구)만 골라
  앱 데이터 폴더에 작은 파일로 떨어뜨리고 끝납니다(수 ms). **프롬프트 본문은 저장하지 않고**, 아무것도 출력하지 않으며, 어떤 오류에도 0 으로 끝납니다.
- 이미 열려 있는 Claude Code 세션은 설정을 다시 읽을 때부터 훅을 부릅니다.
- Windows 에서는 Claude Code 가 훅을 Git Bash 로 실행한다는 전제입니다. **Windows 훅 동작은 아직 실기 검증 전입니다** — 훅 없이도 기록은 모입니다.
- Windows 제약(0.10.1 기준, CI 시험은 통과했지만 실기 검증 전인 것 포함):
  - 예약 전송·권한 모드 안내는 훅에 의존하므로 훅과 같은 조건입니다.
  - Codex 는 열림 여부를 알 수 없어 항상 대기열에 넣습니다. npm 래퍼 `codex.cmd` 는 지원하지 않습니다(`codex.exe` 필요).
  - `claude` 는 흔한 설치 위치를 먼저 보고, 없으면 `PATH` 에서 찾습니다. npm 으로 설치했으면 래퍼(`claude.cmd`) 뒤의 `claude.exe` 를 찾아 직접 부릅니다.
    npm 설치 스크립트를 건너뛰어(`--ignore-scripts`·`--omit=optional`) `claude.exe` 가 없으면 여러 줄 말을 넘기는 기능(세션에 말 넣기·새 작업·이력 검색·태그 제안)은 쓸 수 없다는 안내가 뜹니다.
  - 폴더 기반 자동 태그 제안은 Windows 경로(`C:\…`)도 받지만 실기 검증 전입니다. 로그인 시 자동 실행은 Windows 실기 검증 전입니다.

## 앱에서 답하기 (선택지 · 질문 · 허용 확인)

**응답 끝의 선택지·질문** — 끝난 응답이 "어느 쪽으로 할까요? 1. … 2. …" 나 "1. 어떤 폴더에서 진행할까요? 2. 어떤 이름으로 할까요?" 처럼 끝나면, 결과 카드의 응답 필요 칸
아래에 답 카드가 붙습니다. 선택지는 단추로(하나 · 여러 개 · 기타 직접 입력), 묻는 항목이 여럿이면 항목마다 입력칸이 생기고, 필수 칸은 `*필수` 로
보입니다(답하지 않으려면 "답 안 함"). 칸으로 나누기 애매하면 원문을 보며 한 칸에 씁니다. 설문·여러 질문은 보내기 전에 보낼 글을 한 번 보여 주고,
보낸 답은 그 결과에 단 **답장 한 개**로 세션에 들어갑니다(입력창으로 보낸 말과 같은 길). 질문 문구는 응답 원문을 그대로 옮기고 고쳐 쓰지 않습니다.
계좌·비밀번호·주민번호 같은 낱말이 든 칸은 기본으로 **민감**이 켜져 글자가 가려지고, 세션에 전달이 끝나면 이 앱의 DB 에서도 값을 지웁니다
(화면·목록·알림·보낸 메시지 기록에는 가린 채로). 전달에 실패하면 답 카드에서 값을 고치거나 다시 보낼 수 있습니다. 입력한 값은 그 카드가 열린 동안 메모리에만 남고,
전달 성공을 확인하거나 직접 취소하면 지웁니다. 카드를 닫거나 앱을 다시 열면 값을 다시 입력해야 합니다. 보낸 말 줄을 지워도 전달된 답은 "전달됨"으로 남고,
전달을 본 적 없는 답은 "전달 기록이 없습니다"와 함께 다시 고치고 보낼 수 있습니다. **세션 기록(Claude Code 대화 기록 파일)과 모델에는 그대로 남습니다.**
모델이 그 값을 응답에 다시 적으면, 그 답을 받아 처리한 요청의 응답·요약·과정·도구 기록에서 값 전체가 일치하는 자리를 `●●●●` 로 가린 뒤 저장합니다
(띄어 쓰지 않은 조사가 붙어도 — "…567890으로"). 앱은 값을 저장하지 않고 가릴 질문 번호만 남겨, 앱을 다시 켜거나 기록을 다시 읽어도 대화 기록의 보낸 답에서
값을 다시 읽어 가립니다. 6글자 이상이고 숫자·기호가 있거나 여러 낱말인 자유 입력 값만 가리며, 영문자만·한글만인 한 낱말 값, 대소문자·띄어쓰기를 바꿔 다시
적은 값, 관련 없는 다른 요청은 가리지 않습니다.

**허용 확인 · 질문 창** — 훅을 설치하면 Claude Code 가 도구 실행 허용을 묻거나 질문 창(AskUserQuestion)을 띄울 때 그 세션 대화 아래와
세션 목록 맨 위("응답 대기 N · 대기 N분")에 카드가 나옵니다.

- 허용 확인 카드는 도구 이름과 **인자 원문 전체**(긴 명령도 자르지 않고 칸 안에서 끝까지 스크롤 — 스크롤바가 늘 보이고 "아래에 N줄 더 있음"으로 알림 ·
  보이지 않는 글자는 `⟨U+…⟩` 로 드러냄), 도구가 도는 **작업 폴더**, 하위 에이전트의 요청이면 그 종류와 위험 등급
  (읽기 · 편집·실행 · **위험할 수 있음** — `rm -r`·`sudo`·강제 푸시·`| sh`·설정·훅 파일 쓰기 등)을 보이고, [허용] · [거부] · [터미널에서 답하기]로 답합니다.
  **[항상 허용…]**(기본 보임 · 설정 → 훅·Codex → 허용 확인·질문 → "권한 창의 '항상 허용' 선택지 보이기"에서 끔)은 터미널 확인 창의 "Yes, and don't ask again …" 줄과 같습니다 —
  Claude Code 가 제안한 규칙·폴더·모드를 원문 그대로 보이고, 고르면 그 제안을 그대로 Claude Code 에 돌려줍니다(앱은 규칙을 짓지 않습니다).
  고른 규칙은 그 세션 또는 설정 파일(`.claude/settings.local.json` 등 — 카드에 저장 위치가 보입니다)에 남아 **같은 규칙에 맞는 다음 호출은 묻지 않고 실행됩니다**
  (지우기는 Claude Code 의 `/permissions` 나 그 설정 파일). 설정 파일 저장 · 모드 바꾸기 · 넓은 규칙은 한 번 더 누르게 하고, "위험할 수 있음" 등급 · 질문 창 ·
  인자를 읽을 수 없는 요청에는 나오지 않습니다. 인자를 읽을 수 없는 요청에는 [허용]도 없습니다([거부] · [터미널에서 답하기]만).
- 질문 창 카드는 질문마다 선택지(설명 포함)·여러 개 고르기·기타 직접 입력을 보이고, 고른 답을 Claude Code 에 그대로 넘깁니다(터미널 창 없이 진행).
- 앱이 꺼져 있거나, 답하지 않고 기다리는 시간이 지나거나, 터미널에서 먼저 답하거나, 세션이 끝나면 **아무것도 하지 않고** 기존 확인 창이 그대로 뜹니다.
  앱이 스스로 허용하는 경우는 없습니다. 앱에서 누른 답이 Claude Code 에 닿지 못했으면 카드에 "답이 전달되지 않았습니다 — 터미널에서 답하세요"가 보입니다.
- 사람이 보는 대화형 터미널(`claude`)에서만 동작합니다. `claude -p`·SDK 처럼 확인 창이 없는 실행에서는 기다리지 않고 곧바로 기존 동작대로 넘깁니다.
- 기다리는 시간(설정 → 훅·Codex → 허용 확인·질문): 본 대화의 요청은 권한 모드(manual · auto · acceptEdits · bypass)와 상관없이 확인 창이 터미널에 함께 떠 있어
  1~12시간(기본 12시간) 기다립니다 — 터미널에서 먼저 답하면 앱이 알아채고 카드를 닫습니다.
  `--bg`·데몬 세션의 요청은 최대 30초입니다(Claude Code 가 훅에 넘기는 "사람이 보는 세션인지" 표시 · 그 표시가 없는 옛 판은 세션 등록부로 확인).
  이 표시는 `--bg` 세션에 붙어 보고 있을 때와 팀원 에이전트에도 붙어, 그런 요청도 30초 뒤 카드가 닫히고 터미널 확인 창이 뜹니다.
  하위 에이전트의 요청도 기본("앱·폰에서 먼저 받기")은 같은 시간을 기다립니다. 백그라운드로 도는 하위 에이전트는 앱의 답을 기다리는 동안 터미널에 확인 창이
  뜨지 않고 멈춰 있으므로, 카드가 그렇게 알리고 [터미널에서 답하기]를 누르면 곧바로 터미널 창이 뜹니다(15분 · 1시간 · 그 뒤 3시간마다 다시 알림).
  "터미널 창을 먼저 띄우기"를 고르면 백그라운드 하위 에이전트의 요청은 0~2분(기본 30초 · **자리 비움**을 켜면 최대 30분)만 기다립니다.
  터미널 창이 함께 뜨는 하위 에이전트는 어느 쪽이든 길게 기다리고, 터미널에서 먼저 답하면 카드가 닫힙니다.
  대기 시간을 줄이면 이미 기다리는 요청도 10초 안에 따릅니다(늘린 시간은 새 요청부터). 본 대화의 manual 모드 요청은 처음 한 번만 알립니다 — 터미널에서 먼저 답하면
  대화 기록에서 같은 호출의 결과를 찾아 카드를 닫지만(Claude Code 가 상대 경로를 절대 경로로 · 문자열 수를 값으로 바꿔 넘겨도 같은 호출로 봅니다),
  같은 인자의 호출이 겹치거나 기록에 읽을 수 없는 줄이 있으면 판정하지 않고, 그 호출을 찾지 못한 요청에는 "터미널에서 먼저 답해도 앱이 알아채지 못할 수
  있습니다"가 보입니다.
  그 밖의 모드는 15분 · 1시간 · 그 뒤 3시간마다 알림으로 다시 알립니다(요청당 6번까지 · 명령·질문 내용은 알림에 싣지 않음).
- 폰에서 답하기(**기본 켬 · 설정에서 끌 수 있음**): 설정 → 훅·Codex → 허용 확인·질문 → "폰에서도 허용 확인 받기"가 켜져 있으면 기기 관리 권한이 있는 폰(Conoti 앱)에서만
  같은 원문을 보고 허용 · 거부 · 질문에 답할 수 있습니다(답 보내기만 허락한 기기는 안 됨 · 위험할 수 있는 요청은 폰에서 한 번 더 확인). PC 와 폰 중 먼저 답한 쪽만 적용되고, 인자를 읽을 수 없거나 원문이 64 KiB 를 넘는 요청은 폰에서 거부만 됩니다.
  폰이 답하면 이 PC 에 알림이 뜹니다. 끄면 이 PC 안에서만 동작합니다. 폰의 "항상 허용"은 폰마다 범위(끔 · 이 세션 동안만 · 설정에 저장·모드 바꾸기까지 · 모두(기본))를
  PC 설정에서 정합니다. "모두"면 넓은 규칙 · auto·bypass·dontAsk 모드 · 저장되는 모드 바꾸기 · 명령줄 인자처럼 적용되는 항목 · 위험할 수 있는 요청(C)의 제안까지
  폰에서도 고르고, 그런 항목마다 무엇이 이 뒤로 묻지 않고 실행되는지 경고 한 줄과 원문 전체(3초 뒤 확인)를 보입니다.
- Computer Use 앱 허용 · 다른 세션이 보낸 메시지 승인 · 사용량 동의 같은 창은 허용 확인 훅으로 오지 않아 앱·폰에서 답할 수 없습니다 — 알림과 목록이
  "이 창은 PC 화면에서 직접 눌러야 합니다"로 안내합니다.

**반드시 답해야 할 사항('!')** — 세션이 사람의 결정을 기다리는 것에는 `!` 표식과 "반드시 답해야 합니다"가 붙고,
**답이 세션에 전달되거나 직접 [답하지 않겠습니다]를 고를 때까지** 남습니다.

- 무엇에 붙나: 허용 확인 · 질문 창 · 앱이 받지 못한 터미널 확인 창, 그리고 응답 끝의 **분명한 결정 요청** — 선택지·번호가 붙은 물음("어느 쪽으로 할까요?" ·
  "A안과 B안 중 골라 주세요"), 고르거나 정하거나 승인해 달라는 부탁, 지금 일을 할지 묻는 말("진행할까요?" · "배포해도 될까요?" · "Should I proceed?"), 설문.
  "확인해 보시겠어요?" · "다른 작업이 있나요?" · "문서도 고칠까요?" · "Should I also update the docs?" 같은 가벼운 물음에는 붙이지 않고, 지금처럼 목록의
  "답이 필요해요" 표시만 보입니다(읽으면 사라집니다).

- 어디에 보이나: 대화창 머리 바로 아래 띠("반드시 답해야 할 N건" — 오래된 것부터, [답하기]), 입력창 바로 위 고정 칸(항목마다 카드 한 장 — 순번 · 대기 시간,
  그 안에서 바로 고르고 써서 보냄), 그 결과 카드 맨 위, 세션 목록 맨 위 요약(모든 세션 · 보관한 세션 포함 · [첫 항목])과 목록 맨 위 묶음 "! 반드시 답할 것",
  메뉴 막대 숫자 `!N` · 툴팁 · 창 제목("Conoti AI — 반드시 답해야 할 N") · 트레이 메뉴 "반드시 답해야 할 첫 항목 열기". 띠와 고정 칸은 대화 스크롤 밖이라, 작업이 밀려 새 요청·응답이 쌓여도 묻히지 않습니다
  (앞 요청의 물음은 "이전 요청 #N 의 답 필요"로 남습니다). 띠는 두 줄까지 보이고 여러 건이면 [접기]로 머리줄만 남길 수 있으며, 낮은 창에서는 띠와 고정 칸이
  줄어들어 안에서 스크롤합니다(대화 칸은 늘 보입니다).
- 열 때: 띠의 [답하기] · 목록 요약 · 트레이 메뉴로 열면 그 카드 자체로 이동합니다. [허용]·[보내기] 같은 단추로는 초점이 가지 않고, 연 직후 0.8초 동안은 키보드로 누른
  주 단추를 무시합니다(Enter 한 번에 도구가 허용되지 않게).
- 사라지는 경우: **그 결과에 답장으로 보낸 답**(카드에서 보낸 답 · 입력창이나 폰에서 그 결과에 단 답장)이 세션에 전달됨 · [답하지 않겠습니다] · 세션이 끝남
  (SessionEnd · /clear) · 요청이 끝남(시간 초과 · 터미널에서 먼저 답함) · 터미널에서 다음 요청을 보냄(물음이 끝난 뒤). 저절로 닫히면 그 까닭이 카드에 남고, 한 번 닫히면
  다시 열리지 않습니다. **읽음 · 모두 읽음 · 카드 접기 · 보관 · 목록 정리로는 사라지지 않고**, 이 PC 의 정리는 이런 세션을 건드리지 않습니다(폰의 정리 제안은 예전 그대로).
  답장 대상 없이 입력창·폰에서 보낸 새 요청, 예약 전송, 대기열에서 차례로 들어간 다음 작업은 앞 물음을 닫지 않습니다. 세션을 기록에서 지우면 그 세션의 '!' 기록·사유도 지웁니다.
- [답하지 않겠습니다]: 한 번 더 확인하고, 사유 한 줄을 남길 수 있습니다(선택 · 200자 · 이 앱 기록에만). 사유는 가린 뒤 200자로 자릅니다 — 키·토큰·비밀번호 꼴,
  8자리 이상 숫자열(보이지 않는 공백 · 전각 숫자 · 줄표 · `_` · `/` · `,` 로 나눠도 · 날짜와 버전 번호는 빼고), 그리고 "비밀번호"·"PIN" 같은 낱말이 있으면 그 옆의
  값처럼 보이는 낱말을 가립니다(낱말만 있는 "토큰 만료" 같은 사유는 그대로).
  허용 확인 · 질문 창은 Claude Code 에 거부로 알리고, 응답 끝의 물음은 그 결과에 단 답장으로 "(사용자가 이 질문에는 답하지 않기로 했습니다 — 이 질문에 대해서만,
  답을 가정해 진행하지 마세요. 다른 작업을 멈추라는 뜻은 아닙니다)" 한 줄을 보냅니다. 질문이 아닌데 잡혔거나 터미널에서 이미 답했으면 **알리지 않고 닫기**를 고르세요
  (세션에 아무것도 보내지 않음). 꺼진 세션은 알리면 그 한 줄을 넣으려고 세션을 이어서 실행하므로 처음엔 "알리지 않고 닫기"가 골라져 있고, 알리기를 고르면 그렇다고 경고합니다.
  앱이 받지 못한 터미널 확인 창은 앱에서 알릴 길이 없어 표시만 닫습니다(터미널 창은 그대로 · 같은 요청에서는 다시 뜨지 않음). 기다림이 이미 끝난 요청은 알릴 수 없다고 카드에 보입니다.
- 이 기능을 처음 켠 뒤에 시작한 요청만 셉니다(그 전 기록에는 `!` 가 붙지 않습니다). 끄는 설정은 없습니다. 폰으로는 아직 보내지 않습니다.

## 폰 연결 (코노티) — 선택

1. Conoti AI 설정 → **폰 연결** → **폰 연결하기 (QR)**.
2. 코노티 앱 → 홈 → **AI 작업** → **PC 연결하기** 로 QR 을 찍습니다(찍을 수 없으면 코드 복사 → 앱의 "코드 붙여넣기").
3. PC 에 뜨는 **새 기기 연결 요청** 에서 허용합니다. 이 폰에서 세션에 답을 보낼 수 있게 할지도 여기서 정합니다.

그 뒤로 폰에서 세션 목록 · 요청/결과 말풍선 · 요청 문서를 보고, 읽음 표시가 PC 와 맞춰지며, 답을 보내면 세션이 이어서 일합니다.
새 결과가 나오면 폰에 **내용 없는 알림**("새 결과가 도착했어요")이 갑니다. PC 가 꺼져 있으면 폰은 "PC 꺼져 있음" 을 보여 줍니다
(원본은 PC 의 `inbox.db` 하나뿐입니다).

**코노티 계정으로 연결**(같은 계정의 폰·브라우저가 컴퓨터 목록에서 이 PC 를 고르는 방식)은 코노티 서비스 쪽이 아직 받지 않아 0.12.x·0.13.0 에서는
쓸 수 없습니다 — 설정 → 폰 연결 → 코노티 계정 — PC 연결의 연결 단추는 막혀 있고 "곧 지원됩니다" 안내만 보입니다. 서비스 쪽이 열리면 별도 업데이트로 엽니다.
위의 QR 연결은 그대로 됩니다.

**어떻게 서버가 못 읽나** — PC 와 폰이 Noise(`IKpsk2_25519_ChaChaPoly_SHA256`)로 통로를 맺고, 코노티 서버는 방 번호로
두 웹소켓을 짝지어 암호문만 넘깁니다(DB 에 쓰지 않음). 키 교환은 폰 카메라가 PC 화면의 QR 을 직접 읽어서 하므로
서버가 가운데서 키를 바꿀 수 없습니다. 규격: [`docs/RELAY.md`](docs/RELAY.md).

| 서버가 보는 것 | 서버가 못 보는 것 |
|---|---|
| 접속 IP · 접속 시각 · 메시지 크기와 횟수 · 푸시 횟수 | 프롬프트 · 응답 · 요약 · 세션 이름 · 프로젝트 경로 · 폰 답 |
| **코노티 계정에 연결한 PC 만**(계정 연결이 열리는 판부터 — 0.13.0 까지는 해당 없음) — 계정으로 들어온 기기마다 이 PC 에서 정한 단계(보기만 · 답 보내기 · 예약까지 · 기록 관리까지) · 기기 종류 · 기기 관리 권한 여부 · 보류 여부 · 접속 경로 종류(서버 경유 · 직접 연결 · 같은 네트워크 · 연결 안 됨) · 기기를 가리키는 임의 번호(계정 클라이언트 id). 코노티 앱·웹이 "이 PC 에서 이 기기가 할 수 있는 것"을 보여 주는 데 쓰고, 권한은 여전히 이 PC 가 정합니다 | 기기 이름 · 대화 · 첨부(QR 로 연결한 기기는 아예 알리지 않습니다) |

폰 답도 데스크톱 입력창과 같은 방법으로 세션에 들어갑니다(아래 "세션에 말 넣기"). 다만 꺼진 세션·백그라운드 세션을
폰 답으로 이어서 실행하는 것은 설정의 "꺼진 세션은 백그라운드로 이어서 실행" 을 켰을 때만입니다.

**폰 답은 곧 원격 명령입니다.** 권한 확인을 끈 세션이라면 답 하나가 코드 실행으로 이어질 수 있어 겹으로 막습니다:
PC 에서 허용한 기기의 암호 통로로 온 답만(서버는 답을 만들 수 없음) · 기기별 "답 보내기 허용" · 세션별 "폰 답 막기" ·
"폰 답 받기 모두 멈춤" 스위치 · "데스크톱에서 확인한 뒤 전달" 옵션 · 길이·제어문자 검사 · 모든 답의 전달 기록(설정 → 최근 폰 답).

## 코노티 로그인 — 선택

**0.13.0 에는 로그인과 코노티 창이 들어 있지만 아직 쓸 수 없습니다.** 코노티 서비스 쪽에서 데스크톱 로그인이 아직 열리지 않아,
**구글 계정으로 로그인**을 누르면 "코노티 서비스의 데스크톱 로그인이 아직 열리지 않았습니다" 안내만 보이고 **코노티 열기**도 꺼져 있습니다.
서비스 쪽이 열리면 업데이트 안내로 알려 드립니다. 아래는 열린 뒤의 동작입니다.

설정 → **코노티 로그인** → **구글 계정으로 로그인**. 기본 브라우저가 열리면 구글로 로그인하고 "이 컴퓨터에서 Conoti AI 를 열었나요?"에
확인을 누릅니다. 로그인하면 아래 **코노티 창**에서 코노티(공지방 · 공지 · 예약 · 알림 등)를 씁니다.
**로그인하지 않아도** AI 작업 모으기 · 폰 연결 · 원격은 지금과 똑같이 동작합니다. 로그인과 PC 연결(설정 → 폰 연결 → 코노티 계정 — PC 연결,
AI 작업 원격)은 따로 켜고 끕니다.

- **가입한 방식(구글)으로만 같은 계정으로 들어갑니다.** 폰에서 애플 · 카카오 · 페이스북으로 가입했다면 별개 계정이 만들어질 수 있고(구독 · 방이
  이어지지 않음), 그럴 상황이면 브라우저에서 한 번 더 묻습니다.
- 로그인은 시스템 브라우저 + 이 컴퓨터 안의 일회용 수신 주소(`127.0.0.1` 임시 포트) + PKCE 로 합니다(RFC 8252). 앱 안 화면에서 비밀번호를 받지 않습니다.
- 로그인 정보(갱신 토큰)는 **macOS 키체인 · Windows 자격 증명 관리자**에 저장합니다. 쓸 수 없으면 데이터 폴더 `login-prod.json`(본인만 읽기 `600`)에
  저장하고, 어디에 저장했는지 설정에 보입니다. 접근 토큰은 메모리에만 두고(1시간 이하) 끝나기 전에 저절로 갱신합니다.
  서명 없는 앱이라 macOS 에서는 업데이트 뒤 처음 읽을 때 키체인 허용 창이 뜰 수 있습니다 — 거절하면 다시 로그인하면 됩니다.
- 다른 곳에서 로그아웃되거나(예: 폰에서 모든 기기 로그아웃) 서버가 보안 이유로 이 로그인을 끊으면, 이 컴퓨터의 로그인 정보도 지우고 알려 드립니다.
  인터넷이 끊겨 갱신하지 못할 때는 로그인을 유지한 채 잠시 뒤 다시 시도합니다.
- **로그아웃**은 서버에 알리고(안 되면 알리지 못했다고 보여 줌) 이 컴퓨터의 로그인 정보를 늘 지웁니다.
- 코노티 서비스에서 데스크톱 로그인이 아직 열리지 않았으면 로그인을 시작할 때 서버에 그 기능이 있는지 먼저 묻고, 없으면 브라우저를 열지 않고
  "코노티 서비스의 데스크톱 로그인이 아직 열리지 않았습니다" 안내로 끝납니다. 나머지 기능은 그대로입니다.
- **코노티 창**: 로그인한 뒤 설정 → 코노티 로그인 → **코노티 열기**(또는 왼쪽 아래 확성기 단추) — 코노티 웹 앱을 이 컴퓨터의 별도 창에서 로그인한 채로
  엽니다(폰 앱의 기능은 이 창의 웹이 제공합니다). 창은 그 창 전용의 짧은 로그인(24시간)을 받아 열리고 이 컴퓨터의 로그인 정보는 창에 넘기지 않습니다.
  창은 이 앱의 다른 기능에 접근하지 못하고, 코노티 웹 밖의 링크는 기본 브라우저로 엽니다. 창의 웹 데이터는 디스크에 남지 않습니다.
  창 안에서 로그아웃하면 창만 끝나고(이 컴퓨터의 로그인은 그대로), 이 컴퓨터에서 로그아웃하면 창도 닫힙니다.
  **지금은 macOS 에서만 열립니다** — Windows 에서는 단추가 꺼지고 "Windows 에서는 곧 지원됩니다"가 보입니다(이유와 켜는 조건은 `SECURITY.md` "코노티 창").

## 세션에 말 넣기 (입력창 · 새 작업 · 폰 답)

**실행 중인 세션에도 그대로 넣습니다 — 세션을 다시 시작할 필요가 없습니다.** 훅을 설치하면 세션마다 작은 대기 훅
(`ai-inbox wake`, Claude Code 의 [`asyncRewake`](https://code.claude.com/docs/en/hooks) 훅)이 하나씩 붙어 있다가,
세션이 쉬는 때에 보낸 말을 넘겨 Claude 를 깨웁니다.

| 세션 상태 | 전달 |
|---|---|
| 실행 중 · 쉬는 중 (터미널·백그라운드 모두) | 바로 들어간다 |
| 실행 중 · 일하는 중 · 권한 승인 대기 | 기다렸다가 하던 일이 끝나면 들어간다 |
| 꺼져 있음 | `claude --bg --resume` 으로 이어서 실행(요청이 끝나면 자동으로 멈춤 — 대화는 남는다) |
| Conoti AI 채널과 함께 실행 중 | Claude Code **채널**(연구 미리보기)로 바로 |

- 대기 훅은 SessionStart · Stop(요청이 끝날 때마다) · ConfigChange 에 걸립니다. 훅을 설치(업데이트)하면 앱이
  `settings.json` 의 **수정 시각만** 한 번 더 갱신해, 이미 열려 있던 세션들도 몇 초 안에 대기 훅을 띄웁니다.
  대기 훅이 사라진 세션에 보낼 때도 같은 방법으로 다시 잇습니다(내용은 바꾸지 않음, 20초에 한 번까지).
- 대기 훅은 대화형 세션과 `claude --bg` 세션에서만 돕니다. `claude -p`·SDK 실행에서는 바로 끝납니다(그쪽은 비동기 훅이 끝나길 기다리기 때문).
  터미널의 대화형 세션과 `claude --bg` 세션에서 확인했고, Claude 데스크톱 앱의 코드 세션에서 도는지는 아직 확인하지 않았습니다.
  세션이 끝나면 함께 끝나고, 네트워크를 쓰지 않으며, 한 세션에 하나만 돕니다(프로세스당 메모리 약 9MB).
- Claude 에게는 "사용자가 Conoti AI 에서 보낸 다음 지시 — 훅 오류가 아님" 안내와 함께 들어가고, 터미널에는 훅 알림 한 줄로 보입니다.
- **새 작업**은 고른 폴더에서 `claude --bg` 로 세션을 띄웁니다. 권한은 사용자의 Claude Code 기본 설정 그대로이고,
  승인이 필요하면 세션이 멈춥니다 — 채팅 위 "터미널에서 열기"(`claude attach <id>`)로 열어 승인하세요.
- **CLI 설정 따르기(기본 켬 · 설정 → 훅·Codex → CLI 설정 따르기에서 끌 수 있음)**: 새 작업·꺼진 세션 이어서 실행·대화 압축/비우기에 앱이 권한 모드·모델·샌드박스
  옵션을 붙이지 않고, CLI 가 원래 읽는 설정(`~/.claude/settings.json` 의 `permissions.defaultMode`·`model`, 프로젝트 `.claude/settings*.json`, `~/.codex/config.toml`)을 그대로 씁니다.
  `claude --resume` 은 세션이 쓰던 권한 모드를 되살리지 않으므로, **CLI 설정이 전부 허용(bypassPermissions)이면 폰에서 보낸 말로 이어 실행할 때도 전부 허용으로 돕니다**
  (그런 세션으로 가는 계정 기기의 말은 PC 확인을 거칩니다). 항목별 덮어쓰기(권한 모드 · 모델 · Codex 샌드박스 · Codex 모델)로 고정할 수 있고, 따르기를 끄면 이전처럼
  이어 실행의 권한 모드를 세션 마지막 모드로(전부 허용·모름은 default) 고정합니다. 앱은 전권 옵션을 직접 붙이지 않습니다.
  Claude Code 가 아직 신뢰하지 않은 폴더에서는 시작하지 않습니다(터미널에서 한 번 열어 신뢰를 허용해야 합니다).
- 보낸 말은 대화 기록에 `Conoti AI 앱에서 보낸 사용자 메시지` 머리말을 달고 들어가며, 화면에서는 머리말을 떼고 "나 · Conoti AI" 로 보입니다
  (0.11 이하가 넣은 `AI Inbox 앱에서 보낸 사용자 메시지` 머리말도 계속 알아봅니다).
- `claude` 는 셸을 거치지 않고 인자로 실행합니다(본문이 셸에 해석되지 않음). 앱이 Claude Code 안에서 실행됐더라도 그 세션의 환경변수는 넘기지 않습니다.
- 일하는 세션을 기다리는 말은 받은 뒤 3시간이 지나면 넣지 않습니다. 폰에서 보낸 말은 여기에 더해, 세션이 받을 수 있는데도 못 넣은 시간이 10분을 넘으면 넣지 않습니다(세션이 일하는 동안 기다린 시간은 세지 않음).

### Codex

`~/.codex/sessions/**/rollout-*.jsonl`(없으면 `$CODEX_HOME`)을 읽어 Codex 턴 하나를 요청 하나로 모읍니다. 설정 → **Codex** 에서 끌 수 있습니다.
하위 에이전트 스레드는 따로 세션으로 만들지 않고, Claude Code 대화를 Codex 로 가져온 사본은 건너뜁니다(이미 Claude 쪽에서 모았으므로).

| 세션 상태 | 전달 |
|---|---|
| 열려 있음 · 쉬는 중 | `codex queue` — Codex 대기열에 넣으면 열린 화면이 바로 가져가 처리(터미널 TUI 로 실측 · Codex 데스크톱 앱 대화는 확인 전) |
| 열려 있음 · 일하는 중 | 기다렸다가 하던 일이 끝나면 대기열에 |
| 꺼져 있음 | `codex exec resume` 으로 이어서 실행 — 승인은 묻지 않고(never), 샌드박스는 Codex 설정에 있으면 그 값(CLI 설정 따르기 · 기본 켬), 없거나 따르기를 끄면 그 세션이 쓰던 값(단 전권이던 세션은 `workspace-write` 로 낮춤) |

- 열려 있는지는 Codex 가 스레드를 열 때 거는 쓰기 잠금(`~/.codex/thread-writer-locks/<id>.lock`)으로 봅니다 — 잠금을 **잡지 않고** 상태만 묻습니다
  (macOS `F_GETLK`). Windows 에서는 알 수 없어 항상 대기열에 넣습니다(닫혀 있으면 다음에 열 때 처리). Windows 의 npm 래퍼(`codex.cmd`)로는
  여러 줄 말을 넘길 수 없어 네이티브 `codex.exe` 가 있어야 보낼 수 있습니다(모아 보기는 됩니다).
- **새 작업**을 Codex 로 고르면 `codex exec` 로 띄웁니다. Codex 설정에 `sandbox_mode` 가 없으면 그 폴더 안에서만 쓰기(`workspace-write`)로,
  승인은 묻지 않습니다 — 막히는 일은 실패로 끝나니 "이어가기"(`codex resume <id>`)로 터미널에서 이어 가세요.
- Codex 는 Git 저장소나 신뢰한 폴더가 아니면 exec 를 거절합니다 — 사용자가 고른 폴더·이미 그 폴더에서 돌던 세션이므로 `--skip-git-repo-check` 를 줍니다.

채널(선택): `claude mcp add --scope user ai-inbox -- "<앱 실행 파일>" channel` 후 `claude --dangerously-load-development-channels server:ai-inbox` 로 시작하면
일하는 중에도 채널로 바로 들어갑니다. 두 명령은 설정 화면에서 복사할 수 있습니다.

## AI끼리 일 넘기기 — 어떤 길

일을 다른 세션·다른 AI 로 넘기는 길은 **사람이 보내는 길**과 **AI 가 맡기는 길**로 나뉩니다. 사람이 보내는 말은 받는 세션의 맥락·도구·권한 그대로 처리되고,
AI 가 맡기는 일은 사람이 요청마다 허용한 뒤 맥락 없는 새 격리 실행으로 처리됩니다.

| 길 | 누가 → 어디로 | 승인 | 받는 쪽이 할 수 있는 것 | 결과 받는 법 | 한계 |
|---|---|---|---|---|---|
| **입력창 · 새 작업** | PC 앞의 사람 → 고른 세션(Claude Code · Codex) · 새 작업은 새 백그라운드 세션 | 보내는 것이 곧 사람의 입력(따로 허용 없음) | 그 세션의 맥락·도구·권한 그대로(새 작업은 CLI 설정) | 그 세션의 다음 요청으로 목록에 | 쉬면 바로 · 일하는 중이면 끝난 뒤 · 꺼졌으면 이어서 실행. 실행 중인 세션에 넣기는 터미널(TUI)·`claude --bg` 세션에서만 확인 |
| **폰 답(코노티)** | 짝지은 폰의 사람 → 고른 세션 | 기기 단계(답 보내기 허용) · 세션별 막기 · 전체 멈춤 · 선택한 경우 PC 확인 | 입력창과 같음(꺼진 세션 이어서 실행은 그 설정을 켰을 때만) | 폰·PC 에서 그 세션의 다음 요청 | 종단간 암호 통로로만 · 받을 수 있는데도 10분 넘게 못 넣은 말은 버림 |
| **예약 전송** | 사람이 정한 시각에 앱 → 고른 세션 | 만들 때 사람(폰은 "예약까지" 기기) · 보내는 순간 다시 검사 | 그 세션의 권한 그대로(승인 대기에서 멈추면 알림) | 그 세션의 다음 요청 | 앱이 켜져 있을 때만 · 꺼진·쉬는 백그라운드 세션은 이어서 실행하지 않음(못 넣으면 알림) · 하루 100건 · 세션당 20개 |
| **허용 확인 · 질문 카드** | 사람 → 확인 창을 띄운 Claude Code 세션 | 사람이 누른 답만(PC · 기기 관리 권한 폰) — 앱이 스스로 허용하지 않음 | 허용 · 거부 · 질문 답만 넘김 | 세션이 그대로 이어서 진행 | Claude Code + 훅 설치만 · 앱이 꺼져 있거나 답이 없으면 원래 확인 창 |
| **인수인계 스킬**(`conoti-handoff`) | AI 가 문안을 쓰고 → 사람이 입력창·예약으로 다른 세션에 | 사람이 보내는 것 자체 | 받는 세션의 맥락·도구·권한 그대로 | 받는 세션의 요청으로 | AI 가 다른 세션에 직접 넣지 않음 — 보내기는 사람 손 한 번 |
| **이미지 위임**(`delegate_image`) | Claude Code 세션 → Codex | 요청마다 PC 허용 창 또는 기기 관리 권한 폰(30분 안) · "항상 허용"은 기본 꺼짐 | 새 격리 실행(읽기 전용 · 셸 끔 · 사용자 설정 무시 · 빈 작업 폴더)에서 이미지 생성만 · ChatGPT 구독 로그인일 때만(제한 풀기 "API 키 과금 허용"을 고르면 API 키 로그인도) | 이미지 파일 경로 — 도구 응답, 늦으면 그 세션에 고정 문구로 통지 | 하루 30회(풀 수 있음) · 한 번에 하나 · 5분 제한 |
| **작업 위임**(`delegate_task`) | Claude Code ↔ Codex(방향마다 켬 · 기본 꺼짐) | 요청마다 PC 허용 창 또는 기기 관리 권한 폰(쓰기 범위는 PC 에서만) · "항상 허용"은 기본 꺼짐 | 새 격리 실행에서 **글로만 답함** — 도구·셸·웹·이 PC 의 파일 없음 · 첨부는 앱이 읽어 실음(8개 · 192 KiB) · 구독 로그인일 때만 | `result.md` 경로 — Claude 요청자는 도구 응답 또는 그 세션에 고정 문구(세션을 확인한 경우), Codex 요청자는 도구 응답 · `task_status`(`wait_sec` 로 최대 50초 기다림) · 파일, 그리고 요청한 대화를 대화 기록으로 확인하면 쉬는 동안 그 대화에 고정 문구(요청 ID·상태·결과 파일 위치 — 원 요청 글 없음 · Codex 터미널 대화만 · 설정에서 끔) | 한 번에 끝나는 일(이어 묻기 없음) · 맥락은 요청 글과 첨부뿐 · 위임받은 쪽은 다시 맡기지 못함(기본 — 위임 깊이 2 · 3 · 무제한을 고르면 다시 맡김) · 세션당 열린 요청 2 · 전체 6 · 하루 20회(풀 수 있음) |

- **안 되는 것**: AI 가 다른 세션(맥락이 있는 기존 대화)에 직접 말을 넣는 길은 없습니다 — 그런 일은 인수인계 문안을 사람이 보냅니다.
  위임받은 실행의 결과 파일은 다른 모델이 쓴 참고 자료이고, 세션에는 앱이 지은 고정 문구만 들어갑니다.
- **말 예시**(스킬을 적용한 세션): "Codex 에 검토 맡겨" · "이미지 만들어" · "세션 목록" · "인수인계 써 줘".

## 개인정보와 보안

Conoti AI 는 **원격 측정이 없고, 대화 내용을 밖으로 보내지 않습니다.** 네트워크를 쓰는 것은 셋뿐입니다.
**새 버전 확인**은 6시간마다 github.com 의 공개 릴리스 정보(`latest.json`)만 읽습니다(아무것도 보내지 않음 · 설정에서 끔).
업데이트는 사용자가 누를 때만 받고, 앱에 고정된 공개키로 서명을 확인한 뒤에만 설치합니다.
다른 하나는 사용자가 켠 **폰 연결**입니다. 그때만 `conoti.app` 과 TLS 로 통신하고(운영 빌드는 운영 서버에만 연결합니다),
다른 주소로는 보내지 않습니다(주소 고정·리다이렉트 금지). 서버로 가는 것은 방 번호 · 종단간 암호문 · 내용 없는 푸시 요청뿐입니다.
셋째는 사용자가 한 **코노티 로그인**입니다. 로그인을 누르면 같은 `conoti.app` 에 그 기능이 열려 있는지 먼저 한 번 묻고(열려 있지 않으면 거기서 끝납니다),
로그인했을 때만 로그인 코드 교환 · 세션 갱신(약 1시간마다) · 로그아웃 · 계정 표시 정보(이메일 · 닉네임) 조회를 보냅니다(같은 규칙 — TLS · 리다이렉트 금지).
로그인을 누르지 않으면 이 길은 서버를 부르지 않습니다.
로그인한 뒤 사용자가 **코노티 창**을 열면 그 창 전용 세션을 한 번 받고(같은 규칙), 그 뒤로는 창 안의 코노티 웹 앱이 `conoti.app` 과 직접
통신합니다(브라우저에서 코노티 웹을 쓰는 것과 같음).

| 무엇을 | 어디서 | 어떻게 |
|---|---|---|
| 읽음 | `~/.claude/projects/**/*.jsonl` (대화 기록) | 요청·응답·도구 이름과 한 줄 요약·토큰 수 |
| 읽음 | `~/.claude/sessions/*.json` (살아 있는 세션) | 세션 이름·작업 중/대기 상태·프로세스 생존 |
| 읽음 | `~/.codex/sessions/**/rollout-*.jsonl` · `~/.codex/session_index.jsonl` | Codex 요청·응답·도구 이름과 한 줄 요약·토큰 수 · 스레드 이름 |
| 봄 | `~/.codex/thread-writer-locks/*.lock` | 잠겼는지만(열려 있는 세션인가). 잠금을 잡지 않는다 |
| 씀 | `~/.claude/settings.json` | **훅 설치/제거 버튼을 눌렀을 때**, 설치해 둔 훅 가운데 **사라진 앱 파일**(앱 이름·설치 폴더가 바뀜)을 가리키는 줄을 지금 경로로 다시 걸 때(다른 위치의 살아 있는 앱을 가리키는 줄이 있으면 아무것도 안 바꿈 · Windows 는 설치기도 끝에 같은 일을 한 번), 그리고 **Windows 에서 사용자가 앱을 제거할 때** 이 앱의 줄을 뺄 때만(업데이트·다시 설치 때는 안 함 · 다른 위치의 살아 있는 앱을 가리키는 줄과 다른 도구의 훅은 그대로). 원래 파일 권한 유지. 훅이 설치돼 있으면 실행 중인 세션을 다시 잇기 위해 **수정 시각만** 갱신. 훅과 함께 첨부 이미지 폴더 **읽기** 허용 규칙 하나(`permissions.allow` 의 `Read(//…/attachments/**)`) — 0.3.0 으로 올라오면 이 규칙만 한 번 더한다 |
| 실행 | `claude --bg` · `claude stop` · `claude agents --json` | **입력창에서 보내거나 새 작업을 시작했을 때만**(폰 답은 설정에서 허락했을 때만). 셸 없이 인자로 |
| 실행 | `codex queue` · `codex exec [resume]` · `codex --version` | 같은 조건. 셸 없이 인자로, 권한을 넓히는 옵션 없이. `~/.codex` 에는 앱이 직접 쓰지 않는다(codex 가 자기 대기열·기록에 쓴다) |
| 보냄(선택) | `conoti.app` | 폰 연결을 켰을 때만: 종단간 암호문(서버는 못 읽음)과 "새 결과" 푸시 요청. 첫 프레임에 앱 버전(옛 버전 차단용) |
| 보냄(선택) | `conoti.app` | 코노티 로그인을 누를 때와 로그인한 동안만: 기능이 열려 있는지 확인 · 로그인 코드 교환(PKCE) · 세션 갱신 · 로그아웃 · 계정 표시 정보 조회. 모든 요청에 같은 User-Agent(`ConotiAI-Desktop/<버전>`) |
| 보냄(선택) | `conoti.app` | 코노티 창을 열 때만: 그 창 전용 세션 받기(`web-handoff`). 창 안의 코노티 웹 앱은 웹과 같이 `conoti.app` 과 직접 통신하고, 창의 웹 데이터(쿠키 · 저장소 · 캐시)는 디스크에 남지 않는다(비공개 웹뷰) |
| 읽음(선택) | `github.com` | 새 버전 확인(6시간마다, 설정에서 끔) · 사용자가 "업데이트"를 누르면 서명된 설치 파일 |
| 저장 | 앱 데이터 폴더 `inbox.db` · 폰 연결 비밀키 `relay-identity.json` · 보낸 이미지 `attachments/` | macOS `~/Library/Application Support/com.yeojeonghun.ai-inbox/` · Windows `%LOCALAPPDATA%\com.yeojeonghun.ai-inbox\` |
| 저장(선택) | macOS 키체인 · Windows 자격 증명 관리자 — 안 되면 데이터 폴더 `login-prod.json`(`600`) | 코노티 로그인의 갱신 토큰 하나(서비스 이름 `conoti-ai-login`). 접근 토큰 · 이메일은 저장하지 않음(이메일은 가린 꼴로 화면에만). 로그인 때 받은 표시 이름만 데이터 폴더 `login-prod.profile.json`(`600`, 토큰 없음)에 — 다시 켰을 때 보이려고. 로그아웃하면 모두 지운다 |
| 잠깐 둠 | 앱 데이터 폴더 `prompts/` | 허용 확인·질문 훅이 기다리는 동안만 그 요청(도구 인자 원문)·앱의 답 파일(본인만 읽기 `600`). 훅이 끝나면 지운다. DB 에는 상태·도구 이름·등급만(인자 원문·답 값 없음) |
| 저장 | `inbox.db` 의 `must_close` 표 | [답하지 않겠습니다]로 닫은 기록 — 언제 · 어떻게(세션에 알림 / 알리지 않음) · 사유 한 줄(가린 값) · 터미널 확인 창이면 그때 기다리던 도구 단계 번호. 답 값·질문 원문 없음 · 세션을 지우면 함께 지움 |
| 저장 | `inbox.db` 의 `must_turn` 표 | 반드시 답해야 할 물음의 판정(결정 요청인가 · 묻는 줄 · 닫힌 까닭) — 다시 계산할 수 있는 값 · 요청을 지우면 함께 지움 |

- 데이터 폴더는 본인만 열 수 있게(macOS/Linux `700`, DB `600`) 만듭니다. Windows 는 사용자 프로필 권한을 따릅니다.
- 보낸 이미지는 앱 데이터 폴더 `attachments/` 에만 둡니다(본인만 읽기). 같은 이미지는 한 벌만, 아주 큰 이미지는 긴 변 4096px 로 줄여 저장합니다.
  보내지 않고 뗀 이미지는 7일(폰은 1시간) 뒤 지우고, 보낸 이미지는 **기록**에서 직접 지울 때까지 남습니다.
- 도구 **출력**(파일 내용·명령 결과)은 저장하지 않습니다. 도구마다 한 줄 요약(명령 설명·파일 경로·검색어)만 남깁니다.
- 흔한 형식의 비밀값(API 키 · `Bearer`/`Basic` 인증 · JWT · `password=`/`"password":` · 접속 URL 안의 비밀번호(`postgres://…` 등) · 개인키 블록 · 웹훅 URL 등)은
  저장 전에 `[가림]` 으로 바꿉니다. **완벽한 탐지는 아닙니다** — 문서를 `.md` 로 내보내 공유하기 전에 한 번 읽어 보세요.
  잠금 화면 알림에 내용이 뜨는 게 싫으면 설정에서 "알림에 응답 첫 줄 보이기" 를 끄세요.
- "이어가기" 로 복사되는 명령은 경로를 작은따옴표로 감싸 대화 기록 속 경로에 특수문자가 있어도 명령이 끼어들지 않습니다.
- 화면(WebView)은 엄격한 CSP 아래에서 돌고, 앱 밖 주소로 이동할 수 없습니다. 대화 기록 속 링크는 누를 때만 기본 브라우저로 열립니다(http · https).
  마크다운의 원격 이미지는 불러오지 않습니다.
- 앱이 파일을 쓰는 곳은 다음뿐입니다: 앱 데이터 폴더(DB·훅 이벤트·채널 전달 대기열·허용 확인 대기 파일), 훅 설치/제거 때(Windows 는 앱 제거 때도)의 `settings.json`(과 그 백업·임시 파일),
  저장 대화상자에서 **직접 고른 `.md` 파일**, "로그인하면 자동 실행" 을 켰을 때의 로그인 항목(macOS LaunchAgent · Windows 시작 프로그램 레지스트리 — 켜 둔 옛 이름 항목은 새 이름으로 옮기고, 작업 관리자·로그인 항목에서 꺼 둔 옛 항목은 지우기만 합니다),
  macOS 에서 0.11 이하로부터 업데이트한 첫 실행의 앱 폴더 이름(`AI Inbox.app` → `Conoti AI.app`, 한 번),
  훅 설치 · 이미지·작업 위임 켜기 · 스킬 카드 [적용하기] 때의 스킬 폴더(`~/.claude/skills/<이름>/` · `~/.codex/skills/<이름>/` — 표식이 있는 우리 것만)와 Codex 규칙 파일 하나.
  MCP 등록(`conoti-ai`)은 앱이 설정 파일을 직접 쓰지 않고 `claude mcp add` · `codex mcp add` 로 각 CLI 가 씁니다. "항상 허용"으로 고른 규칙은 Claude Code 가 씁니다.
  Codex CLI 는 등록·해제 때 `~/.codex/config.toml` 의 MCP 절을 통째로 다시 써 주석·서식이 바뀔 수 있어, 앱은 `codex mcp add`·`remove` 를 부르기 직전마다
  그 파일의 사본을 앱 데이터 폴더 `config-backups/`(본인만 읽기 · 최근 5개)에 남기고(못 남기면 등록을 바꾸지 않습니다), 끈 뒤 등록 밖이 사본과 달라졌으면 알려만 줍니다 — 앱은 그 파일을 되돌리지 않습니다.
- 0.14.0 에서 기본으로 켜지거나 넓어진 설정(허용 확인 훅 자동 맞추기 · 폰에서 허용 확인 · "항상 허용" 선택지 · 이미지·작업 "항상 허용"의 재시작 유지 · CLI 설정 따르기 · 폰의 대화 압축·비우기 등)과
  고를 때만 풀리는 항상 허용·제한 풀기 선택지(무기한 · 무제한 · 과속 방지 · 개인정보 검사 · 확인 안 된 세션 · 쓰기 범위 · Codex 요청 · 하루·열린 요청 상한 · API 키 과금 · 위임 깊이)는
  [SECURITY.md](SECURITY.md) 의 "기본으로 켜지거나 넓어진 것" 표에 모았습니다. 켜 둔 항상 허용은 데이터 폴더의 `auto-allow.json`(본인만 읽기 · 옵션 값만)에 서명해 두고,
  서명 키는 OS 보안 저장소(macOS 키체인 · Windows 자격 증명 관리자)에 둡니다 — 서명이 틀린 파일은 복원하지 않습니다.

취약점 제보는 [SECURITY.md](SECURITY.md) 를 보세요.

## 지우기

1. 설정 → 훅·Codex → Claude Code 훅 → **제거** — macOS 는 앱을 지우기 전에 꼭 하세요(앱을 먼저 지우면 Claude Code 가 없는 파일을 부르며 훅 오류를 냅니다).
   Windows 는 0.12.1 부터 설정 → 앱(또는 제어판)에서 제거하면 제거기가 이 앱의 훅 줄과 읽기 허용 규칙을 함께 뺍니다(다른 도구의 훅은 그대로 ·
   업데이트·다시 설치 때는 빼지 않음). 설치 파일을 다시 열어 고른 "제거"는 다시 설치와 구분되지 않아 훅을 남기니 그때는 이 단계를 먼저 하세요.
2. 코노티에 로그인했다면 설정 → 코노티 로그인 → **로그아웃** (키체인 · 자격 증명 관리자의 로그인 정보는 앱을 지워도 남습니다)
3. 앱 삭제
4. 데이터 폴더 삭제 (위 표의 경로)

명령줄로도 훅을 뺄 수 있습니다: `"<앱 실행 파일>" uninstall-hooks`
(macOS 실행 파일: `Conoti AI.app/Contents/MacOS/ai-inbox` — 실행 파일 이름 `ai-inbox` 는 개명 뒤에도 그대로입니다)

## 이전 이름(AI Inbox)에서 넘어오기

0.11 이하(이름 AI Inbox)에서 앱 안 업데이트로 올라오면 저절로 넘어옵니다. 옛 설치본은 옛 저장소 주소로 업데이트를 묻고,
그 저장소의 마지막 릴리스가 새 저장소의 설치 파일을 가리킵니다(같은 서명 키 — [docs/RELEASE-BRIDGE.md](docs/RELEASE-BRIDGE.md)).

| 무엇 | 바뀌는 것 | 그대로인 것 |
|---|---|---|
| 이름 | 메뉴 막대·창·트레이·알림·설치 파일 이름 | — |
| macOS 앱 폴더 | 업데이트 뒤 첫 실행에서 `AI Inbox.app` → `Conoti AI.app`(한 번, 응용 프로그램 폴더에 있을 때만). 권한이 없으면 그대로 두고 알려 줍니다 — 동작에는 영향 없음 | 앱 데이터(`~/Library/Application Support/com.yeojeonghun.ai-inbox/`) |
| Windows 설치 폴더 | `%LOCALAPPDATA%\AI Inbox\` → `%LOCALAPPDATA%\Conoti AI\`. 설치기가 옛 설치·바로가기·프로그램 목록 항목을 정리하고 새 바로가기를 만듭니다 | 앱 데이터(`%LOCALAPPDATA%\com.yeojeonghun.ai-inbox\`) |
| 로그인 자동 실행 | 켜 두었으면 새 이름 항목으로 옮깁니다. Windows 작업 관리자·macOS 로그인 항목에서 꺼 두었으면 옛 항목만 지우고 켜지 않습니다(0.12.1) | 켜짐·꺼짐 |
| 훅 | 사라진 앱 파일(Windows 는 정리되지 못한 옛 `AI Inbox` 설치 포함)을 가리키는 훅을 새 경로로 다시 겁니다 — Windows 는 설치가 끝날 때, 그리고 앱을 열 때마다. 훅을 더하지는 않고, 따로 둔 다른 위치의 앱을 가리키면 그대로 두고 알려 줍니다 | 명령 형식 `"<경로>/ai-inbox" hook`·백업 `settings.json.ai-inbox-backup` |
| 채널 등록(선택) | 경로가 바뀌면 설정 → 폰 연결에 다시 등록할 명령이 보입니다(파일은 앱이 고치지 않음) | 채널 이름 `ai-inbox` |
| 폰 연결·세션 기록 | — | 페어링·계정·읽음·별표 전부 |

**되돌리기** — macOS: 앱을 끄고 `Conoti AI.app` 을 지운 뒤 0.10.1 DMG 로 설치합니다. 자동 실행을 켜 두었다면 먼저 끄거나
`~/Library/LaunchAgents/Conoti AI.plist` 를 지우고, 0.10.1 에서 훅을 다시 설치하세요(폴더 이름만 되돌리려면 앱을 끈 뒤 Finder 에서 이름을 바꾸면 되고,
다시 자동으로 바뀌지 않습니다). Windows: "Conoti AI" 를 제거할 때 **"앱 데이터 삭제"를 체크하지 마세요**(두 이름이 같은 데이터 폴더를 씁니다) →
0.10.1 `setup.exe` 설치 → 앱에서 훅 다시 설치. 데이터베이스는 0.12.0 에서 v16 으로 바뀌며 바뀌기 전 사본(`inbox.db.bak-v14`)이 데이터 폴더에 남습니다.

## 개발

필요: Node 20+, Rust stable, (Windows) WebView2 · MSVC 빌드 도구

```bash
npm ci
npm run tauri dev            # 개발 실행
npm run tauri build          # 설치 파일 빌드
cd src-tauri && cargo test   # 수집 엔진·훅 설치·텍스트 처리 테스트 (먼저 npm run build 로 dist 생성)
```

| 경로 | 역할 |
|---|---|
| `src-tauri/src/ingest.rs` | 대화 기록을 증분으로 읽어 "요청 1건" 을 조립하는 수집 엔진 |
| `src-tauri/src/ingest_codex.rs` · `codex.rs` | Codex 기록 해석 · Codex 세션이 열려 있나(잠금) · 대기열·이어서 실행·새 작업 |
| `src-tauri/src/hook.rs` · `install.rs` | 훅 수신기 · `settings.json` 설치/제거 |
| `src-tauri/src/prompt.rs` · `prompt_hook.rs` | 응답 대기 요청 — 허용 확인·질문 훅(`ai-inbox permit`) · 대기열 · 본문 선택지·설문 답 · 민감 칸 가림 |
| `src-tauri/src/must.rs` · `src/must.ts` · `src/components/MustAnswer.tsx` | 반드시 답해야 할 사항('!') — 열림·닫힘 판정 · [답하지 않겠습니다] · 상단 띠 · 입력창 위 고정 칸 · 목록 요약 |
| `src-tauri/src/db.rs` · `api.rs` | SQLite 스키마 · 화면이 부르는 명령 |
| `src/` | React 화면 (`markdown.ts` 가 요청 문서를 만든다) |

진단용 명령: `ai-inbox ingest-once` 는 창 없이 수집만 끝까지 돌리고 요약을 출력합니다
(`AI_INBOX_DATA_DIR=<임시 폴더>` 를 주면 실제 데이터 폴더를 건드리지 않습니다 — 이 변수는 진단 명령(`ingest-once`·`ai-inbox session`)이 공개 빌드에서도 읽고, 앱 본체는 개발 빌드에서만 읽습니다).

오프라인 스위치: `AI_INBOX_OFFLINE=1`(또는 `true`)로 실행하면 앱이 바깥 연결(업데이트 확인·폰 연결·코노티 계정·모델 호출·위임 실행·AI 세션 띄우기)을 시작하지 않습니다 — 끄는 쪽으로만 작동하고, 켜져 있으면 설정 화면에 띠가 보입니다. 막는 곳과 막지 않는 곳은 [docs/OFFLINE.md](docs/OFFLINE.md).

GitHub Actions: 0.13.0 부터 세 워크플로(`ci.yml` 시험 · `release.yml` 릴리스 · `test-build.yml` 실기 확인용 Windows 빌드) 모두 수동 실행만 남기고 잡이 돌지 않습니다(`if: false` — 푸시·PR·태그가 러너를 띄우지 않는다). 시험은 맥에서 로컬로 돌리고(위 명령 · `cargo test --features p2p` · `--features dev-server`), 공개 릴리스는 맥에서 `scripts/build-app.sh --universal` · `build-win-xwin.sh`(Windows 교차 빌드) · `sign-win.sh` · `make-latest.py` · `release-notes.py` 로 만들어 릴리스 전용 저장소 `conoti-ai` 에 초안으로 올립니다(순서는 `release.yml` 머리말). 실기 확인용 Windows 설치 파일도 `build-win-xwin.sh` 로 만듭니다(업데이터 서명 없음).

## English

**Conoti AI** (formerly *AI Inbox*) is a desktop app (macOS · Windows) that turns your Claude Code and OpenAI Codex sessions into a messenger-style inbox:
each session is a chat, each request is a pair of bubbles (your prompt → the AI's result), and results you haven't
seen yet are marked until you look at them. Click a result to open it as a clean Markdown document
(request, questions for you, work summary, plan, changed files, sub-agents, response, timeline, model/token stats)
that you can copy or save as `.md`.

- Reads Claude Code transcripts (`~/.claude/projects/**/*.jsonl`) and the live-session registry, and Codex rollouts (`~/.codex/sessions/**/rollout-*.jsonl`);
  stores everything in a local SQLite file. Codex needs no hooks: open sessions are detected by probing Codex's thread-writer lock without taking it,
  messages go to open sessions through `codex queue` (verified with the terminal TUI, which picks them up right away; not yet verified for conversations
  open in the Codex desktop app) and ended sessions are resumed with `codex exec resume`.
- **No telemetry; conversation content never leaves the machine** except end-to-end encrypted over the opt-in phone link.
  An update check reads the public release manifest on github.com every 6 hours (sends nothing, can be turned off); updates are
  installed only when you click, after verifying the signature against a public key pinned in the app. The other network use is the opt-in **phone link**
  (Conoti app → Home → AI tasks): the phone browses this PC's sessions, requests and documents and can reply to continue a
  session. Everything travels **end-to-end encrypted** (Noise `IKpsk2_25519_ChaChaPoly_SHA256`, keys exchanged by scanning a QR
  code on this PC's screen); the Conoti server only pairs two WebSockets and forwards ciphertext — it stores nothing and cannot
  read or forge messages. Push notifications carry no content. Spec: [`docs/RELAY.md`](docs/RELAY.md). Keys live in a user-only file (600) in the app data folder.
  Replies are treated as remote commands and gated in layers (desktop-approved device, per-device and per-session switches,
  global pause, optional desktop confirmation, length/control-char checks, delivery log).
- **Conoti sign-in (optional, 0.13.0) — included but not usable yet:** desktop sign-in is not open on the Conoti service side yet, so the
  button only shows a notice and the Conoti window stays off; an update will announce it once it opens. Linking this PC to your account for
  remote AI tasks also stays off in this release (pair your phone with the QR code as before). Once open: Settings → Conoti sign-in opens your default browser for Google sign-in (RFC 8252 loopback on
  `127.0.0.1` + PKCE; the app never sees your password). It is the basis for Conoti notices and notifications in later releases and is
  separate from linking this PC to your account for remote AI tasks — everything else works without signing in. The refresh token is kept in
  the macOS Keychain / Windows Credential Manager (falling back to a user-only `600` file in the data folder, shown in Settings); the access token
  stays in memory and is renewed automatically. Sign-in only uses the same Google account you signed up with — a phone account created with
  Apple, Kakao or Facebook would become a separate account. Signing out tells the server and always deletes the local copy.
- **Images:** attach up to 5 images per message (paste, drag & drop, or button) from the desktop or the phone. They are stored once
  (content-addressed) in the app data folder and handed to the session as file paths that Claude opens with its Read tool; installing hooks
  also adds a single read-only allow rule for that folder. **Archive (⌘⇧F)** searches every past request/summary/response and lists sent
  messages and images for viewing or deletion.
- **Composer & new task:** type below any chat to continue that session — **including sessions already running in a terminal,
  no restart needed** — or start a new background task in a folder (⌘N). The installed hooks attach one small waiter per session
  (`ai-inbox wake`, a Claude Code `asyncRewake` hook on SessionStart/Stop/ConfigChange) that hands your message over when the session
  is idle; busy sessions get it when their current work ends; ended sessions are resumed with `claude --bg --resume`. Waiters never run
  for `claude -p`/SDK runs; they are verified for terminal sessions and `claude --bg` sessions, not yet for Code sessions in the Claude desktop app.
  `claude` is invoked with arguments only — never through a shell.
- Optional hooks (Settings → Install hooks) are *added* to `~/.claude/settings.json` (a one-time backup is kept; other hooks are untouched,
  only entries whose command is exactly `"<path>/ai-inbox" hook` are ever removed). Windows hook support is not yet verified on real hardware.
  The hook receiver keeps only event metadata — never prompt text — and always exits 0 silently.
- Answer from the app: numbered choices and questions at the end of a reply become a card (pick, multi-pick, "other", or one box per question;
  review before sending; fields like account numbers/passwords are marked sensitive and masked in this app). With hooks installed, Claude Code's
  permission dialogs and AskUserQuestion dialogs also appear as cards (`PermissionRequest` → `ai-inbox permit`): the full tool arguments
  (never truncated, hidden characters revealed) with a risk grade, and Allow / Deny / Answer in terminal. If the app is closed, nobody answers
  in time, or the terminal answers first, the hook prints nothing and the normal dialog appears — the app never allows anything on its own.
  An optional **Always allow…** choice (shown by default, can be hidden in Settings) mirrors the terminal's "Yes, and don't ask again" line: it shows
  Claude Code's own suggestion verbatim and, when you pick it, hands that exact suggestion back — the app never writes rules itself; Claude Code
  stores them in the session or a settings file, so matching calls stop asking (remove them with `/permissions`). Phones with device-admin
  permission can answer these dialogs too (on by default, can be turned off; broad rules and auto/bypass modes stay PC-only).
- Common secret formats are masked before storage (best effort — review exports before sharing).
- Not notarized: on macOS use System Settings → Privacy & Security → "Open Anyway"; on Windows SmartScreen → More info → Run anyway.
  Verify downloads with `SHA256SUMS.txt`; update bundles carry minisign updater signatures (`.sig`) checked by the app with its built-in
  public key (manual steps in the release notes). No GitHub build attestation is published.
  Third-party licenses are attached to each release as `THIRD-PARTY-NOTICES.md`.
- **Terms of use (0.12.0 and later).** The binaries are provided by ELD under its
  [terms of use](https://github.com/YeoJeongHun1/conoti-ai/blob/main/TERMS.md) — free for personal and business use, as is;
  reverse engineering, modified builds and redistribution without permission are not allowed (sharing the release link and
  unmodified distribution within your organization are). Versions through 0.10.1 (formerly AI Inbox) remain under the MIT License.
  Open-source components keep their own licenses (`THIRD-PARTY-NOTICES.md`); MPL-2.0 components are used unmodified and their
  source is available at the origin listed for each entry.
- **Renamed in 0.12.0.** Installs, update feed and release notes live at [YeoJeongHun1/conoti-ai](https://github.com/YeoJeongHun1/conoti-ai/releases).
  Existing AI Inbox installs update in place: data, hooks and phone pairing carry over (the data folder, the `ai-inbox` executable name and the
  `ai-inbox` channel name are unchanged); on macOS the app folder is renamed to `Conoti AI.app` once on first launch (left as is if not permitted).

**Handing work between AIs — which path.** Messages a person sends are handled by the receiving session with its own context, tools and permissions;
work an AI hands off runs only after a person approves that request, as a fresh isolated run with no conversation context.

| Path | From → to | Approval | What the receiver can do | How the result comes back | Limits |
|---|---|---|---|---|---|
| **Composer · new task** | You at the PC → a chosen session (Claude Code · Codex); a new task starts a new background session | Typing it is the approval | That session's context, tools and permissions (new task: your CLI settings) | As that session's next request | Idle: right away · busy: after the current work · ended: resumed. Delivery to running sessions is verified for terminal (TUI) and `claude --bg` sessions only |
| **Phone reply (Conoti)** | You on a paired phone → a chosen session | Device level (may reply) · per-session block · global pause · optional PC confirmation | Same as the composer (ended sessions are resumed only if that setting is on) | As the session's next request, on phone and PC | End-to-end encrypted link only · dropped if it could not be delivered for over 10 minutes while the session could take it |
| **Scheduled send** | The app, at a time you set → a chosen session | You, when creating it (phones need the scheduling level) · checked again when it fires | The session's own permissions (you are notified if it stops for approval) | As the session's next request | Only while the app runs · never resumes ended or idle background sessions (notifies instead) · 100 a day · 20 per session |
| **Permission & question cards** | You → the Claude Code session showing a dialog | Only the answer you click (PC, or a phone with device-admin permission) — the app never allows on its own | Passes Allow / Deny / your answer only | The session simply continues | Claude Code with hooks installed · if the app is closed or nobody answers, the normal dialog appears |
| **Handoff skill** (`conoti-handoff`) | An AI drafts the text → you send it to another session from the composer or a schedule | Your sending it | The receiving session's own context, tools and permissions | As that session's request | The AI cannot put text into another session itself — one manual step |
| **Image delegation** (`delegate_image`) | Claude Code session → Codex | Per request in the PC approval window or a device-admin phone (within 30 min) · "always allow" is off by default | A fresh isolated run (read-only, shell off, user config ignored, empty folder) that only generates images · ChatGPT subscription sign-in only | Image file paths — in the tool response, or a fixed notice to that session if it takes longer | 30 a day · one at a time · 5-minute limit |
| **Task delegation** (`delegate_task`) | Claude Code ↔ Codex (each direction off by default) | Per request in the PC approval window or a device-admin phone (write scope: PC only) · "always allow" is off by default | A fresh isolated run that **answers in text only** — no tools, shell, web or files on this PC · attachments are read by the app (8 files · 192 KiB) · subscription sign-in only | A `result.md` path — Claude requesters get the tool response or a fixed notice in a verified session; Codex requesters get the tool response, `task_status` (with `wait_sec` it waits up to 50 s) or the file, and — when the app confirms the requesting conversation from the Codex transcript — a fixed notice in that conversation while it is idle (request ID, state, result file location; no request text; Codex terminal conversations only; can be turned off) | One-shot (no follow-up questions) · context is only the request text and attachments · the delegate cannot delegate again · 2 open per session · 6 in total · 20 runs a day |

There is no path for an AI to put text directly into another existing conversation; a person sends the handoff text. Delegated results are reference
material written by another model, and only fixed notices composed by the app are put into sessions.
Turning Codex → Claude on or off runs `codex mcp add` / `codex mcp remove`, which rewrite the MCP section of `~/.codex/config.toml` (comments and
formatting can change). Right before each call the app keeps a private copy of that file in its data folder (`config-backups/`, owner-only, newest 5;
if the copy cannot be written the registration is left unchanged) and, after turning it off, only tells you when lines outside its own entry differ — it never restores the file.

## 이용 조건·라이선스

© 2026 ELD. **0.12.0 부터** Conoti AI 설치 파일은 ELD 의 [이용 조건(TERMS.md)](https://github.com/YeoJeongHun1/conoti-ai/blob/main/TERMS.md)을 따릅니다 —
개인·업무 용도 모두 무료로 설치·실행할 수 있고, 보증 없이 있는 그대로 제공됩니다. 역공학·수정판 배포·허락 없는 재배포는 허용되지 않습니다
(공식 릴리스 링크 공유와, 조직 안에서 구성원이 쓰도록 변경 없이 배포하는 것은 허용). 요약은 [LICENSE](LICENSE) 이고, 둘이 다르면 TERMS.md 가 우선합니다.
이전 이름 AI Inbox 의 **0.10.1 까지의 판은 MIT 라이선스 그대로**입니다(v0.10.1 태그의 `LICENSE`).

**오픈소스 고지** — Conoti AI 에는 오픈소스 구성요소가 들어 있으며, 각 구성요소는 자기 라이선스를 따릅니다.
이름·버전·라이선스·저작권 고지와 라이선스 본문은 릴리스에 첨부한 `THIRD-PARTY-NOTICES.md` 에 있습니다.
MPL-2.0 구성요소는 수정 없이 사용하며, 그 소스 코드는 같은 파일의 각 항목에 적힌 원본 주소에서 받을 수 있습니다.

Claude 와 Claude Code 는 Anthropic 의, OpenAI 와 Codex 는 OpenAI 의 상표이며, 이 앱은 두 회사와 관계가 없습니다.
