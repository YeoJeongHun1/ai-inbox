# IDE 확장 연결 — 규격 · 지원 범위 (0.14.0)

세션 설정(권한 모드 · 모델 · effort)을 **IDE 통합 터미널에서 도는 Claude Code 세션**에도 바로 넣기 위한, IDE 보조 확장과 앱 사이의 통로.
앱 쪽 `src-tauri/src/session_ide.rs` · 넣기 판단 `src-tauri/src/session_live.rs` · 확장 원본 `ide/vscode/` · 보안 SECURITY.md "IDE 확장 연결" · 폰 규격 RELAY §4-13.

## 1. 왜 확장이 필요한가

실행 중인 대화형 Claude Code 세션의 모델·effort 를 밖에서 바꾸는 길은 **그 터미널 입력 칸에 `/model`·`/effort` 를 쳐 넣는 것**뿐이고 모드는 Shift+Tab 순환뿐이다
(RELAY §4-13 실측). 앱이 키를 넣고 화면을 읽을 수 있는 터미널은 tmux 하나였다. IDE 통합 터미널은 밖에서 들어갈 길이 없다 — 그 IDE 안의 확장만
`Terminal.sendText`(입력)와 셸 통합의 명령 출력(화면)을 가진다. 그래서 IDE 안에 **얇은 통로**(확장)를 두고, 언제 무엇을 넣을지는 tmux 와 같은 앱 코드가 정한다.

## 2. 구성

| 부분 | 하는 일 |
|---|---|
| 확장 `ide/vscode/` (`conoti.conoti-ide-bridge`) | IDE 창마다 알림 파일·소켓을 열고 `find`·`screen`·`text`·`key` 네 요청만 받는다. 판단 없음 |
| 앱 `session_ide.rs` | 알림 파일 읽기(권한·PID 확인) · 요청 보내기 · `IdeTerm`(= `session_live::Term`) · IDE 찾기 · vsix 묶기 · 설치 |
| 앱 `session_live.rs` | 넣기 판단 — tmux 와 같은 코드(쉬는 세션만 · 확인 창이면 멈춤 · 쓰던 글 Ctrl+S 보관 · 친 명령이 칸에 그대로일 때만 Enter · 모드 이름표를 읽으며 Shift+Tab) |

찾는 차례: **tmux → IDE 확장 → 없음**(IDE 안에서 tmux 를 쓰면 tmux 로 넣는다).

## 3. 알림 파일

확장은 앱 데이터 폴더(`paths::data_dir()` 와 같은 규칙 — macOS `~/Library/Application Support/com.yeojeonghun.ai-inbox` · Linux `$XDG_DATA_HOME|~/.local/share/…` ·
시험은 `AI_INBOX_DATA_DIR`)가 **있을 때만** `ide-bridge/`(700)를 만들고 창마다 한 장을 쓴다(600 · 임시 파일 → 이름 바꾸기). 앱 데이터 폴더가 없으면 30초마다 다시 본다.

```jsonc
// ide-bridge/<uriScheme>-<확장 호스트 pid>.json
{ "v": 1,
  "ide": "Cursor",            // vscode.env.appName
  "app": "cursor",            // vscode.env.uriScheme — [a-z0-9-] 24자
  "ver": "1.128.0",           // IDE(VS Code 기반) 판
  "ext": "0.1.1",             // 확장 판
  "pid": 12345,               // 확장 호스트 PID — 앱은 산 PID 만 믿는다
  "sock": "<ide-bridge>/cursor-12345.sock",   // 경로가 100바이트를 넘으면 사용자 임시 폴더의 conoti-ide-<…>.sock
  "token": "<64 hex>",        // 창이 켜질 때마다 새로(무작위 32바이트)
  "at": "<ISO>" }
```

- 앱은 폴더·파일이 **본인 것이고 남이 읽을 수 없을 때**(폴더 700 · 파일 600 · 심볼릭 링크 아님 · 8 KiB 이하)만 읽는다.
- 확장은 창을 닫을 때 자기 파일·소켓을 지우고, 켜질 때 꺼진 창(PID 없음)의 파일·소켓을 치운다(이 꼴의 이름만). 30초마다 자기 파일이 지워졌으면 다시 쓴다.

## 4. 요청 · 응답

유닉스 소켓 · 줄 하나 = JSON 하나(요청 64 KiB · 응답 1 MiB까지) · 15초 쉬면 끊음 · 동시 연결 8. 모든 요청에 `"v": 1` 과 `"token"`.

| `op` | 요청 칸 | 응답(`ok: true`) | 거절 `error` |
|---|---|---|---|
| `hello` | — | `ide` · `app` · `ver` · `ext` · `ops` | |
| `find` | `pids`: 대상 PID 와 조상(정수 1~64개) | `term`: `{id, name, shell_pid, screen, why?, cols?, rows?}` 또는 `null` | `bad_pids` |
| `screen` | `id` · (선택) `history`: 0~2000 — 화면 위로 밀려 올라간 줄도 그만큼(앱이 결과 문구를 셀 때 300) | `text`(맨 아래 `rows` 줄 — `history` 면 그 위 줄부터 · 줄 끝 공백 뗌 · 꾸밈 글 없음) · `cols` · `rows` | `no_terminal` · `no_screen`(+`why`) · `bad_history` |
| `text` | `id` · `data`(256자 · C0·DEL·C1 제어 글자 없음) | — | `bad_text` · `no_terminal` · `no_screen` · `not_claude` |
| `key` | `id` · `key`(`Enter` `\r` · `BTab` `ESC[Z` · `C-s` `\x13` · `BSpace` `\x7f` · `Escape` `ESC`) | — | `bad_key` · `no_terminal` · `no_screen` · `not_claude` |

공통 거절: `bad_request`(꼴) · `unauthorized`(토큰) · `unknown_op`. `find` 의 `screen:false` 까닭(`why`):
`untracked`(셸 통합은 켜졌지만 확장이 켜진 뒤 시작한 명령이 아님) · `no_shell_integration` · `no_size`(tty 크기를 못 읽음) · `starting`.
**`text`·`key` 는 화면을 읽고 있는 터미널(셸 통합이 알린 명령이 도는 중)에만** — 빈 셸 프롬프트에는 넣지 않는다. 키 바이트는 tmux `send-keys` 와 같다.
그 명령도 **Claude Code 여야 한다**(확장 0.1.1 — `isClaudeCommand`): 셸 통합이 알린 명령 줄(`execution.commandLine.value`)에서 앞의 `이름=값`·`env`·`command`·`exec` 를 건너뛴 첫 낱말의
마지막 경로 마디가 `claude`(`claude.exe`)이거나 `npx`·`bunx`·`pnpx` 다음 낱말이 `@anthropic-ai/claude-code` 일 때만 넣고, 아니면(편집기·ssh·별칭·명령 줄 모름) `not_claude` 로 거절한다 —
앱은 바로 넣기 `failed` 로 보고 덮어쓰기는 다음 이어 실행 때 붙는다. 화면 읽기(`screen`)는 그대로.

## 5. 화면을 다시 만드는 법 (실측)

- `window.onDidStartTerminalShellExecution` 이 오면 그 자리에서 `execution.read()`(안정 API, VS Code 1.93+)로 명령 출력(제어 글 포함)을 받아
  **xterm.js headless**(VS Code 터미널과 같은 엔진 · `@xterm/headless` 6.0.0 + `@xterm/addon-unicode11` 0.9.0 — `ide/vscode/vendor/`, MIT)에 먹인다. 글자 폭은
  `terminal.integrated.unicodeVersion`(기본 11)을 따른다.
- 크기: 통합 터미널 크기를 알리는 안정 API 가 없어(1.93~1.140 대조) **셸 PID 의 tty 에 묻는다**(`ps -o tty=` → 쓰기 전용·`O_NOCTTY` 로 열어 `TIOCGWINSZ` — 읽지도 쓰지도 않음).
  출력 조각마다 크기를 보고 바뀌었으면 그 조각 앞에서 맞춘다(실제 터미널과 같은 차례 — Claude Code 는 크기가 바뀌면 다시 그린다).
- **읽지 못하는 것**: 확장이 켜지기 전에 시작한 명령(창 다시 불러오기 뒤 살아난 터미널 포함) · 셸 통합이 꺼졌거나 붙지 않은 셸 · 셸을 거치지 않고 띄운 프로그램
  · Windows(tty 없음 — 앱 쪽 바로 넣기도 macOS·Linux 만). 이런 세션은 `failed` + 까닭(보기 `ide_ext`) — 덮어쓰기는 다음 이어 실행 때 붙는다.
- 제안 API `onDidWriteTerminalData` 는 쓰지 않는다(마켓 밖 · `--enable-proposed-api` 필요).

실측(격리 프로필 `--user-data-dir`·`--extensions-dir` · 격리 HOME · 가짜 API · 실제 Claude Code 2.1.299):

| 항목 | VS Code 1.123.0 | Cursor 3.24.18 (VS Code 1.128 기반) |
|---|---|---|
| 셸 통합 명령 출력으로 입력 칸·가로줄·모드 이름표(`⏸ manual mode on`) 재구성(108×18 · 61×16) | 됨 | 됨 |
| Shift+Tab(`ESC[Z`) 모드 순환 · `/effort low` + Enter → 기록 "Set effort level to" · 잘못된 글(`x\n`)·키(`C-c`) 거절 | 됨 | (전 과정으로 확인) |
| 앱 `session_live::apply` 전 과정(effort·mode·model·mode·effort 5건 `now`/`ide` · 화면에서 모드 읽기 · 새 세션 기본값 되돌림) — 확장 개발 경로 | 됨 | — |
| 앱이 묶은 vsix(약 270 KB)를 IDE 명령줄(`--install-extension`)로 넣은 뒤 같은 전 과정 | 됨 | 됨 |
| 창을 닫으면 알림 파일·소켓이 지워짐 | 됨 | 됨 |

결과 확인(실측에서 고친 것): Claude Code 는 `/effort`·`/model` 결과 줄을 **기록 파일에 늦게 쓴다**(줄의 시각은 즉시인데 파일에는 4초 넘게 뒤 — Cursor 실측).
좁은 화면에서는 새 결과가 옛 결과를 화면 위로 밀어내거나 지우고 다시 그려 **결과 문구 수도 그대로**일 수 있다. 그래서 앱은 기록 → 화면(입력 칸 바로 위 마지막 `⎿` 결과 줄과
그 위의 `❯ <친 명령>` 메아리가 넣기 전과 달라졌나) → 결과 문구 수(화면 위 지난 줄까지) 차례로 본다 — tmux 도 같은 코드다.

## 6. 설치

- PC 설정 › "허용 확인·질문을 앱에서 답하기" › **IDE 확장**: 이 PC 의 VS Code 계열 IDE(앱 묶음 `/Applications`·`~/Applications` 안의 명령줄 도구 → PATH)를 보이고
  설치된 판(사용자 확장 폴더 `~/.vscode/extensions` · `~/.cursor/extensions` · `~/.windsurf/extensions` · `~/.vscode-oss/extensions` 의 `conoti.conoti-ide-bridge-<판>`, `.obsolete` 제외)·
  연결된 창 수를 보인다. **[확장 설치]를 누를 때만** 앱이 원본(`EXT_FILES` — `include_bytes!`)으로 vsix(압축 없는 zip · 시각 고정 → 같은 원본이면 같은 바이트)를 묶어 사용자 임시 폴더에 쓰고
  `<CLI> --install-extension <vsix> --force` 를 돌린 뒤 지운다. 마켓플레이스에 올리지 않는다.
- 설치 뒤: 열린 창은 확장이 켜지면(필요하면 "Developer: Reload Window") 연결되고, **그 뒤 시작한 Claude Code 세션부터** 바로 넣는다.
- 원격 창(Remote-SSH·WSL·컨테이너)은 확장이 원격 쪽에서 돌고 Claude Code 도 원격이라 이 PC 의 앱과 상관없다(확장은 앱 데이터 폴더가 없어 아무것도 하지 않는다).

## 7. IDE 별 지원 범위

| 터미널 | 바로 넣기 | 화면 읽기 | 까닭 · 비고 |
|---|---|---|---|
| tmux(어느 터미널 안이든) | 됨 | 됨(`capture-pane`) | 기존 길 |
| VS Code · Cursor · Windsurf · VSCodium(+ Insiders) 통합 터미널 | 확장을 넣으면 됨 | 됨(셸 통합 출력 + xterm headless) | 확장이 켜진 뒤 시작한 세션 · 셸 통합 켜짐 · macOS·Linux. 실측은 위 표 — Windsurf·VSCodium 은 같은 확장 API(엔진 `^1.93.0`)라 같은 코드가 돌지만 이 PC 에 없어 미실측 |
| 그 밖의 VS Code 갈래(Trae · Kiro · Positron …) | 확장을 손으로 넣으면 같은 코드 | 같음 | 설치 단추는 없음(명령줄 도구 이름 미확인) · 미실측 |
| JetBrains(IntelliJ · PyCharm · Android Studio …) 터미널 | 아직 | — | 별도 플러그인 필요 — 8절(다음 단계) |
| iTerm2 | 아직 | — | AppleScript 로 가능해 보임 — 9절(미실측) |
| Terminal.app | 아직(계획 없음) | AppleScript `contents` 로 읽기는 됨 | 키를 넣는 길이 `do script`(글+Enter)와 System Events(손쉬운 사용 권한 · 창이 앞에 있어야 함)뿐이라 안전한 넣기 판단(쓰던 글 보관 · Shift+Tab)을 못 한다 — tmux 를 쓰라고 안내 |
| Claude Code IDE 확장의 대화 창(웹뷰 · 터미널 아님) | 아니오 | — | 터미널이 아니다(tty 없음 — "세션의 터미널을 찾지 못했습니다") |
| Windows 의 모든 터미널 | 아직 | — | tty·`ps` 가 없다 — 앱 쪽 바로 넣기가 macOS·Linux 만 |

## 8. JetBrains — 다음 단계(설계만)

같은 통로 규격(3·4절)을 JetBrains 플러그인이 구현하면 앱 쪽은 바꿀 것이 없다(`app` 에 `jetbrains-<제품>` 같은 이름). 조사(Android Studio 2025.3 · 플랫폼 253 의 `terminal.jar` · `javap`):

- 터미널 찾기: `org.jetbrains.plugins.terminal.TerminalToolWindowManager.getInstance(project).getTerminalWidgets()` → `com.intellij.terminal.ui.TerminalWidget`.
  PID: `widget.getTtyConnector()` 가 `com.jediterm.terminal.ProcessTtyConnector` 면 `getProcess().pid()`(셸 PID).
- 넣기: `TtyConnector.write(String|byte[])` — 확장의 `sendText(…, false)` 와 같은 바이트.
- 화면: 고전 터미널(JediTerm)은 `JBTerminalWidget` 의 `TerminalTextBuffer`(화면 줄) 를 읽을 수 있다. 2025.x 의 새 터미널(`TerminalEngine.REWORKED`)은
  `TerminalWidget.getText()`(기본 메서드)·`getSession()`(`com.intellij.terminal.session.TerminalSession`)로 바뀌었고 세션이 백엔드에 있어 `getTtyConnector()` 가 비어 있을 수 있다 —
  **두 엔진을 따로 실측해야 한다.**
- 빌드: Gradle IntelliJ Platform 플러그인(2.x)이 IDE SDK(수백 MB~1 GB)를 내려받거나 설치된 IDE(`local(…)`)를 쓴다. JDK 17 은 이 PC 에 있다.
  배포는 플러그인 zip(디스크에서 설치) — 마켓 공개 여부는 따로 정한다.
- 이번 판에서 만들지 않은 까닭: 새 터미널 엔진의 화면 API 가 실험 단계이고, 두 엔진·GUI IDE 실측이 필요해서. 앱 쪽 안내는 "아직(tmux 안에서 실행하면 바로)".

## 9. iTerm2 · Terminal.app (조사 — 미실측, 만들지 않음)

- **iTerm2**: AppleScript 의 세션에 `tty`(→ 세션 등록부 PID 의 tty 와 맞춤) · `contents`(화면 글) · `write text "…" newline NO`(Enter 없이 글자 그대로 — `ASCII character` 로
  제어 글자도)가 있어 tmux 와 같은 판단으로 넣을 수 있어 보인다. 앱이 iTerm2 를 조종하려면 macOS 자동화 권한(처음 한 번 묻는 창)이 필요하다. Python API 는 사용자가 iTerm2 설정에서 켜야 한다.
- **Terminal.app**: 탭의 `tty` · `contents`·`history`(읽기)는 되지만, 넣는 길은 `do script`(글 + 늘 Enter — 쓰던 글 보관·확인 뒤 Enter 를 못 함)와 System Events 키 입력
  (손쉬운 사용 권한 · 그 창이 앞에 있어야 함)뿐이라 안전한 넣기 판단을 지킬 수 없다.

## 10. 바꿀 때

- 확장 파일을 더하면 `session_ide::EXT_FILES` 에도 더한다(`vsix_holds_the_extension_sources_unchanged_and_is_reproducible` 가 `lib/`·`vendor/` 의 빠진 파일을 잡는다).
- 확장 동작을 바꾸면 `ide/vscode/package.json` 의 `version` 을 올린다 — 설정 화면이 설치된 판과 비교해 "새 판으로 다시 설치"를 보인다.
- 통로 규격을 바꾸면 `v` 를 올리고 앱은 옛 판을 거절한다(`parse_file`). 요청·키 목록을 넓히면 SECURITY.md "IDE 확장 연결"을 같이 고친다.
- 시험: 확장 `cd ide/vscode && npm test`(node:test — 가짜 vscode · 실제 소켓 · 실제 xterm) · 앱 `cargo test session_ide` · 실측 `live_e2e_ide_apply_full_path`(#[ignore] — 격리 IDE 를 띄운
  도구가 `CLAUDE_CONFIG_DIR`·`AI_INBOX_DATA_DIR`·`CONOTI_LIVE_SID`·`CONOTI_LIVE_SETTINGS` 로 부른다) · `live_write_vsix`(`CONOTI_VSIX_OUT` 에 vsix).
- `vendor/` 갱신: npm 의 `@xterm/headless`·`@xterm/addon-unicode11` 판을 올려 `lib-headless/xterm-headless.js`·`lib/addon-unicode11.js` 를 그대로 복사하고 이 문서 5절의 판과 `scripts/gen-third-party.py` 의 `VENDORED` 표(릴리스의 오픈소스 고지 — 표에 없는 파일이 있으면 고지 생성이 멈춘다)를 고친다.
