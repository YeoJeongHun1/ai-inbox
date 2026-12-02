/**
 * 설정 화면의 범주·항목 정의 — **렌더와 검색이 같이 쓰는 한 곳.**
 *
 * - `SETTINGS_BLOCKS` 의 순서·범주대로 설정 화면이 블록을 그린다(`Settings.tsx` 의 `BLOCK_VIEW` 가
 *   `Record<BlockId, …>` 라서 블록을 여기 추가하면 그리는 쪽이 빠졌을 때 타입 검사가 막는다).
 * - 블록과 그 안의 `subs` 가 검색 항목이 된다. 항목 `id` 는 화면 요소의 `data-set-id` 와 같다
 *   (조건부로만 보이는 요소면 블록으로 이동한다).
 * - `keywords` 는 화면에 안 보이는 동의어(영어·다른 말)다. 제목·설명은 화면 문구와 맞춘다.
 * - 화면의 `data-set-id` 와 이 색인은 시험(`tests/settingsTabs.test.ts`)이 서로 대조한다 — 화면에만 있고 색인에 없는 항목이 생기면 실패.
 * - 이 데스크톱 앱은 다국어 문구표가 없다(화면은 한국어 한 벌) — 범주·항목 이름은 여기 한 곳에 두고, 영어는 `keywords` 동의어로만 둔다.
 */

export type SettingsCat =
  | "general"
  | "agents"
  | "permit"
  | "delegate"
  | "skills"
  | "phone"
  | "phoneperm"
  | "login"
  | "history"
  | "schedule"
  | "ai"
  | "about";

export interface SettingsCatDef {
  id: SettingsCat;
  label: string;
  desc: string;
  /** 왼쪽 목록의 묶음 머리(같은 묶음은 이어서 둔다) */
  group: string;
}

/**
 * 왼쪽 범주 — 5묶음 12범주. 내부 id 는 되도록 그대로 쓴다(`agents`·`login`·`history`·`ai` 는 이름만 바뀜 ·
 * `permit`·`delegate`·`phoneperm` 은 새로). 없어진 범주(예: 옛 `tags`)를 기억해 두었으면 「일반」으로 연다(`validCat`).
 * 「폰 연결」은 폰 앱·웹이 "설정 → 폰 연결" 로 가리키므로 이름을 바꾸지 않는다.
 */
export const SETTINGS_CATS: SettingsCatDef[] = [
  { id: "general", group: "기본", label: "일반", desc: "알림 · 자동 실행 · 업데이트" },
  { id: "agents", group: "AI 세션", label: "Claude Code·Codex", desc: "Claude Code 훅 설치 · Codex 세션 모으기 · 세션 설정 바로 넣기 · CLI 설정 따르기" },
  { id: "permit", group: "AI 세션", label: "허용 확인", desc: "Claude Code 의 허용 확인·질문을 앱에서 답하기 · 기다리는 시간 · 권한 창의 \"항상 허용\" 선택지" },
  { id: "delegate", group: "AI 세션", label: "위임·사용량", desc: "이미지 위임 · 작업 위임(Claude ↔ Codex) · 구독 사용량" },
  { id: "skills", group: "AI 세션", label: "스킬", desc: "세션의 AI 가 앱 기능을 잘 쓰게 돕는 SKILL.md — 카드마다 [적용하기]·[제거]" },
  { id: "phone", group: "폰·계정", label: "폰 연결", desc: "코노티 앱 연결 · 새 기기 연결 · 연결된 기기와 기기별 권한 · 새 결과 폰 알림 · 음성 대화 기록" },
  { id: "phoneperm", group: "폰·계정", label: "폰 권한", desc: "연결된 모든 폰에 함께 걸리는 스위치 — 폰 답 받기 · 허용 확인·명령 · 위임 · 원격 접속" },
  { id: "login", group: "폰·계정", label: "계정", desc: "코노티 로그인(공지·알림 등 · 선택)과 코노티 계정 — PC 연결(AI 작업 원격) · 둘은 서로 별개" },
  { id: "history", group: "기록", label: "기록·정리", desc: "대화 기록 수집 · /clear 로 끝난 대화 · 세션 정리 · 요청 태그" },
  { id: "schedule", group: "기록", label: "예약 전송", desc: "정한 시각에 세션에 말 보내기 · 방해금지 · 권한 정책" },
  { id: "ai", group: "기록", label: "AI 요약·검색", desc: "예전 작업을 구독 AI 로 물어보기 · 응답 요약 · 동의" },
  { id: "about", group: "정보", label: "정보·데이터", desc: "버전 · 기록 통계 · 데이터 폴더" },
];

/** 기억해 둔 범주 값 → 지금 있는 범주(없어진 값·빈 값은 「일반」) */
export function validCat(v: string | null | undefined): SettingsCat {
  return SETTINGS_CATS.some((c) => c.id === v) ? (v as SettingsCat) : "general";
}

export interface SettingsItem {
  /** 화면 요소의 `data-set-id` */
  id: string;
  title: string;
  desc: string;
  keywords: string[];
  /** 이 빌드에 그 기능이 있을 때만 보이고 검색된다(직접 연결 — Cargo 기능 `p2p`, 기본 빌드엔 없음) */
  requires?: "p2p";
}

export interface SettingsBlockDef extends SettingsItem {
  cat: SettingsCat;
  /** 블록 안의 하위 항목(검색 결과에서 그 자리로 바로 이동) */
  subs?: SettingsItem[];
}

export const SETTINGS_BLOCKS = [
  // ── 일반 ──
  {
    id: "notify",
    cat: "general",
    title: "알림",
    desc: "요청이 끝나거나 답을 기다리면 알림 (앱을 보고 있을 때는 띄우지 않음)",
    keywords: ["notification", "notify", "알람", "데스크톱 알림", "소리"],
    subs: [
      {
        id: "notify-body",
        title: "알림에 응답 첫 줄 보이기",
        desc: "끄면 제목만 — 잠금 화면에 내용이 안 보임",
        keywords: ["preview", "미리보기", "잠금 화면", "개인정보", "privacy"],
      },
      {
        id: "notify-min",
        title: "이보다 짧게 끝난 요청은 알리지 않기",
        desc: "모두 알림 · 30초 · 1분 · 2분 · 5분",
        keywords: ["threshold", "최소 시간", "짧은 요청"],
      },
    ],
  },
  {
    id: "autostart",
    cat: "general",
    title: "로그인하면 자동으로 실행",
    desc: "PC 에 로그인할 때 Conoti AI 를 띄웁니다",
    keywords: ["autostart", "startup", "login", "자동 시작", "시작 프로그램", "부팅"],
  },
  {
    id: "theme",
    cat: "general",
    title: "화면 테마",
    desc: "시스템 따라가기 · 라이트 · 다크",
    keywords: ["theme", "dark", "light", "dark mode", "다크 모드", "어두운", "밝은", "색", "appearance"],
  },
  {
    id: "terminal-app",
    cat: "general",
    title: "터미널 앱",
    desc: "세션의 작업 폴더를 열 터미널 앱(macOS) — 터미널 · iTerm · Warp · Ghostty",
    keywords: ["terminal", "iterm", "warp", "ghostty", "shell", "터미널에서 열기", "작업 폴더", "콘솔"],
  },
  {
    id: "update",
    cat: "general",
    title: "업데이트",
    desc: "지금 버전 · 새 버전 알림 · 지금 확인 — 설치는 직접 고를 때만",
    keywords: ["update", "upgrade", "release", "새 버전", "최신", "릴리스", "github", "서명"],
    subs: [
      {
        id: "update-check",
        title: "새 버전이 나오면 알림",
        desc: "6시간마다 github.com 의 공개 릴리스 정보만 확인",
        keywords: ["자동 확인", "auto update"],
      },
      { id: "update-now", title: "지금 확인", desc: "새 버전이 있는지 바로 확인", keywords: ["check now", "업데이트 확인"] },
    ],
  },

  // ── Claude Code·Codex ──
  {
    id: "hooks",
    cat: "agents",
    title: "Claude Code 훅",
    desc: "작업 완료·권한 대기·세션 종료를 즉시 받고, 실행 중인 세션에 입력창·폰에서 말을 넣습니다",
    keywords: ["hook", "hooks", "claude code", "settings.json", "연결", "설치", "다시 설치", "재설치", "reinstall"],
    subs: [
      {
        id: "hooks-status",
        title: "훅 상태",
        desc: "상태 · 이벤트 · 명령어 · 설정 파일 · 이미지 읽기 · 마지막 수신",
        keywords: ["status", "이벤트", "event", "이미지 읽기 허용", "첨부 이미지", "permission", "마지막 수신"],
      },
      {
        id: "hooks-install",
        title: "훅 설치 · 다시 설치 · 제거",
        desc: "다른 훅·권한은 건드리지 않고 설치 전에 백업을 남깁니다",
        keywords: ["install", "uninstall", "remove", "제거", "삭제", "백업", "backup"],
      },
      {
        id: "hooks-oneshot",
        title: "1회성 요청(claude -p) 처리",
        desc: "세션으로 만들기 · 알림만(기본 — 세션 안 만듦) · 무시 — 대화형·--bg 세션·앱에서 시작한 실행은 늘 세션",
        keywords: ["one-shot", "oneshot", "non-interactive", "print", "claude -p", "sdk-cli", "1회성", "일회성", "비대화형", "세션 안 만들기", "알람", "알림만", "무시", "자동화", "스크립트"],
      },
      {
        id: "hooks-skill-note",
        title: "세션 스킬 · Codex 허용 규칙",
        desc: "훅을 설치하면 세션 스킬(~/.claude/skills · ~/.codex/skills)과 Codex 허용 규칙(~/.codex/rules)도 함께 — 제거하면 함께 지움",
        keywords: ["skill", "스킬", "conoti-sessions", "codex", "rules", "규칙", "허용", "세션 정리", "세션 전환"],
      },
      {
        id: "hooks-permit-note",
        title: "허용 확인 훅(PermissionRequest)",
        desc: "훅을 설치하면 Claude Code 의 확인 창을 앱의 카드로 받는 훅도 함께 — 자동으로 허용하는 일은 없음 · 제거하면 함께 빠짐",
        keywords: ["permissionrequest", "permission", "허용 확인", "확인 창", "카드", "훅"],
      },
    ],
  },
  {
    id: "codex",
    cat: "agents",
    title: "Codex",
    desc: "OpenAI Codex 세션도 모아 보기 — 훅 설치가 필요 없습니다",
    keywords: ["openai", "codex cli", "codex exec", "gpt", "수집", "모아 보기"],
    subs: [
      {
        id: "codex-oneshot",
        title: "1회성 요청(codex exec) 처리",
        desc: "세션으로 만들기 · 알림만(기본 — 세션 안 만듦) · 무시 — 대화형 세션·앱에서 시작한 실행은 늘 세션",
        keywords: ["one-shot", "oneshot", "non-interactive", "exec", "1회성", "일회성", "비대화형", "세션 안 만들기", "알람", "알림만", "무시", "자동화", "스크립트"],
      },
    ],
  },
  {
    id: "prompts-ctl-live",
    cat: "agents",
    title: "세션 설정을 실행 중인 터미널 세션에 바로 넣기",
    desc: "기본 켬 · 끌 수 있음 — tmux 안 또는 IDE 확장을 넣은 VS Code 계열 IDE 터미널에서 도는 Claude Code 세션의 입력 칸에 /model · /effort · Shift+Tab 을 넣어 바로 바꿈(쉬는 중일 때). 그 밖의 터미널은 다음 이어 실행 때",
    keywords: ["tmux", "live", "바로", "즉시", "model", "모델", "effort", "mode", "모드", "terminal", "터미널", "세션 설정"],
    subs: [
      {
        id: "prompts-ide-ext",
        title: "IDE 확장(Cursor · VS Code · Windsurf · VSCodium)",
        desc: "VS Code 계열 IDE 통합 터미널에서 도는 Claude Code 세션에도 세션 설정을 바로 넣게 하는 보조 확장 — 누를 때만 그 IDE 의 명령줄 도구로 설치 · 이 PC 안에서만(본인 전용 소켓 · 토큰)",
        keywords: ["ide", "vscode", "vs code", "cursor", "windsurf", "vscodium", "codium", "확장", "extension", "터미널", "terminal", "바로", "세션 설정"],
      },
    ],
  },
  {
    id: "cli",
    cat: "agents",
    title: "CLI 설정 따르기",
    desc: "기본 켬 — 앱이 Claude Code·Codex 를 대신 실행·이어 실행할 때 권한 모드·모델·샌드박스를 CLI 설정 그대로 · 항목별로 덮어쓰기",
    keywords: ["cli", "permission mode", "defaultMode", "권한 모드", "model", "모델", "sandbox", "샌드박스", "config.toml", "settings.json", "resume", "이어 실행", "상속"],
    subs: [
      {
        id: "cli-follow",
        title: "CLI 설정 따르기 켜기·끄기",
        desc: "켜면 앱이 실행·이어 실행할 때 CLI 설정 그대로(전부 허용·auto·전권 샌드박스면 폰 말로 이어 실행할 때도 그 모드) · 끄면 이전 방식대로 앱이 고정",
        keywords: ["follow", "inherit", "상속", "켜기", "끄기", "bypass", "전부 허용"],
      },
      {
        id: "cli-seen",
        title: "지금 CLI 설정",
        desc: "사용자 설정 파일의 Claude Code 권한 모드·모델 / Codex 모델·샌드박스",
        keywords: ["current", "읽은 값", "지금 값", "settings.json", "config.toml"],
      },
      {
        id: "cli-claude-mode",
        title: "Claude Code 권한 모드 덮어쓰기",
        desc: "CLI 설정 대신 쓸 권한 모드 — 전부 허용은 고를 수 없음",
        keywords: ["permission mode", "defaultMode", "권한 모드", "plan", "acceptEdits", "override", "덮어쓰기"],
      },
      { id: "cli-claude-model", title: "Claude Code 모델 덮어쓰기", desc: "CLI 설정 대신 쓸 모델", keywords: ["model", "모델", "sonnet", "opus", "haiku", "override", "덮어쓰기"] },
      {
        id: "cli-codex-sandbox",
        title: "Codex 샌드박스 덮어쓰기",
        desc: "CLI 설정 대신 쓸 샌드박스 — 전권은 고를 수 없음",
        keywords: ["sandbox", "샌드박스", "workspace-write", "read-only", "override", "덮어쓰기"],
      },
      { id: "cli-codex-model", title: "Codex 모델 덮어쓰기", desc: "CLI 설정 대신 쓸 모델", keywords: ["model", "모델", "gpt", "override", "덮어쓰기"] },
    ],
  },
  {
    id: "prompts-permit-auto",
    cat: "agents",
    title: "허용 확인 훅 자동으로 맞추기",
    desc: "기본 켬 · 끌 수 있음 — 훅을 설치해 둔 경우에만, 앱이 켜질 때(업데이트 뒤 포함) 빠졌거나 옛 꼴인 허용 확인 훅 한 줄을 settings.json 에서 지금 앱으로 다시 맞춤",
    keywords: ["hook", "permit", "훅", "자동", "업데이트"],
  },

  // ── 허용 확인 ──
  {
    id: "prompts",
    cat: "permit",
    title: "허용 확인·질문을 앱에서 답하기",
    desc: "허용 확인 창을 앱에서 볼 수 있게 됩니다 — 앱이 꺼져 있거나 답이 없으면 기존 확인 창이 그대로 뜹니다",
    keywords: ["permission", "permissionrequest", "allow", "approve", "yes", "no", "허용", "거부", "승인", "확인 창", "질문", "askuserquestion", "선택지", "설문"],
    subs: [
      {
        id: "prompts-status",
        title: "허용 확인 상태",
        desc: "켜짐 · 다시 설치하면 켜집니다 · 훅 미설치",
        keywords: ["status", "상태"],
      },
      {
        id: "prompts-agent-first",
        title: "하위 에이전트의 확인 창",
        desc: "앱·폰에서 먼저 받기(기본 — 답할 때까지 기다림) · 터미널 창을 먼저 띄우기(짧게 기다림)",
        keywords: ["subagent", "agent", "background", "하위 에이전트", "백그라운드", "터미널", "대기"],
      },
      {
        id: "prompts-wait",
        title: "터미널 먼저일 때 하위 에이전트의 요청을 기다리는 시간",
        desc: "기다리지 않음 · 10초 · 30초 · 1분 · 2분 — 백그라운드 하위 에이전트는 그동안 터미널 확인 창이 뜨지 않습니다",
        keywords: ["timeout", "대기", "auto", "기다림", "시간"],
      },
      {
        id: "prompts-wait-manual",
        title: "앱이 답을 기다리는 시간",
        desc: "1시간 · 3시간 · 6시간 · 12시간 — 본 대화의 요청은 권한 모드와 상관없이 터미널 확인 창이 함께 떠 있습니다",
        keywords: ["timeout", "대기", "manual", "default"],
      },
      {
        id: "prompts-away",
        title: "자리 비움",
        desc: "터미널 먼저여도 하위 에이전트의 요청을 최대 30분 기다림",
        keywords: ["away", "afk", "외출", "자리"],
      },
    ],
  },
  {
    id: "prompts-always",
    cat: "permit",
    title: "권한 창의 \"항상 허용\" 선택지 보이기",
    desc: "기본 켬 · 끌 수 있음 — Claude Code 가 제안한 '앞으로 묻지 않기' 규칙·저장 위치·모드 바꾸기를 그대로(앱은 규칙을 짓지 않음 · 저장·모드·넓은 규칙·위험(C) 요청은 경고와 함께 한 번 더 확인)",
    keywords: ["always", "allow", "항상", "허용", "묻지 않기", "don't ask", "규칙", "rule", "permission", "settings.local"],
  },

  // ── 위임·사용량 ──
  {
    id: "image",
    cat: "delegate",
    title: "이미지 위임 (Claude → Codex)",
    desc: "Claude Code 세션이 이미지가 필요할 때 이 앱을 거쳐 Codex 에 생성을 맡깁니다 — 요청마다 이 PC 에서 허용해야 만듭니다",
    keywords: ["image", "이미지", "그림", "생성", "mcp", "delegate", "codex", "conoti-ai", "conoti-delegate-image", "구독"],
    subs: [
      {
        id: "image-status",
        title: "이미지 위임 상태",
        desc: "MCP 도구 등록 · 스킬 · 켜짐/꺼짐",
        keywords: ["status", "상태", "등록", "skill", "스킬"],
      },
      {
        id: "image-toggle",
        title: "이미지 위임 켜기·끄기",
        desc: "끄면 MCP 도구 등록과 스킬을 빼고, 열린 허용 창을 거절로 닫습니다",
        keywords: ["on", "off", "켜기", "끄기"],
      },
      {
        id: "image-auto",
        title: "항상 허용",
        desc: "경고를 읽고 확인 문구를 입력해 켜면, 고른 세션(또는 모든 세션)의 요청을 정한 기간·상한 안에서 허용 창 없이 처리합니다 — 최근 자동 처리·결과 폴더",
        keywords: ["always", "allow", "auto", "자동", "항상", "허용", "사전", "허가", "무인", "무기한", "무제한", "과속", "제한 없음", "제한 풀기", "개인정보 검사", "하루 상한", "API 키", "재시작", "유지"],
      },
      {
        id: "image-limits",
        title: "이미지 › 제한 풀기",
        desc: "하루 상한 · 열린 요청 상한 · API 키 과금 허용 — 푼 것마다 경고 줄이 늘 보임 · 모두 제한 없음",
        keywords: ["limit", "limits", "제한 풀기", "하루 상한", "열린 요청", "API 키", "과금", "loose", "무제한"],
      },
    ],
  },
  {
    id: "delegate",
    cat: "delegate",
    title: "작업 위임 (Claude ↔ Codex)",
    desc: "한 세션이 다른 쪽 AI 에 검토·분석·초안·요약·계획·글 작업을 맡깁니다 — 요청마다 허용 · 분담 정책 추천 · 기본 꺼짐",
    keywords: ["delegate", "task", "위임", "분담", "맡기기", "codex", "claude", "mcp", "conoti-ai", "conoti-delegate-task", "추천", "사용량", "구독"],
    subs: [
      { id: "delegate-status", title: "작업 위임 상태", desc: "Claude Code·Codex 의 MCP 등록 · 스킬", keywords: ["status", "상태", "등록", "skill", "스킬"] },
      { id: "delegate-claude", title: "Claude → Codex 켜기·끄기", desc: "Claude Code 세션이 Codex 에 맡김", keywords: ["on", "off", "켜기", "끄기", "claude"] },
      { id: "delegate-codex", title: "Codex → Claude 켜기·끄기", desc: "Codex 세션이 Claude 에 맡김 — codex mcp add 로 등록", keywords: ["on", "off", "켜기", "끄기", "codex"] },
      { id: "delegate-codex-cfg", title: "Codex 설정 파일 사본", desc: "codex mcp add·remove 가 MCP 절을 다시 써 주석·서식이 바뀔 수 있어 켜기·끄기 전에 사본을 남김 — 최근 5개", keywords: ["codex", "config.toml", "backup", "사본", "백업", "설정 파일", "주석"] },
      { id: "delegate-codex-notify", title: "Codex 위임 결과를 대화에 알려 주기", desc: "대화 기록으로 요청한 Codex 대화를 확인했을 때만 고정 문구로 — 기본 켬", keywords: ["codex", "result", "notify", "결과", "알림", "대화"] },
      { id: "delegate-rules", title: "분담 규칙표", desc: "종류별로 맡기기 좋은 쪽과 근거", keywords: ["rule", "규칙", "분담", "적합"] },
      { id: "delegate-recommend", title: "지금 추천", desc: "종류와 남은 사용량으로 본 추천 — 값이 없으면 추천하지 않음", keywords: ["recommend", "추천", "남은", "사용량"] },
      { id: "delegate-autopick", title: "분담 자동 선택", desc: "정책이 '직접 하라'면 맡기지 않고 돌려줌 — 허용을 대신하지 않음", keywords: ["auto", "자동", "선택", "pick"] },
      {
        id: "delegate-auto",
        title: "작업 항상 허용",
        desc: "더 강한 경고·확인 문구로 켜면 고른 범위의 작업 위임을 허용 창 없이 — 쓰기·Codex 요청·미확인은 고르면 포함 · 제한 풀기(하루·열린 요청 상한 · API 키 과금 · 위임 깊이) · 모두 제한 없음",
        keywords: ["always", "allow", "auto", "자동", "항상", "허용", "무기한", "무제한", "과속", "제한 없음", "제한 풀기", "깊이", "depth", "API 키", "개인정보 검사", "재시작", "유지"],
      },
      {
        id: "delegate-limits",
        title: "작업 › 제한 풀기",
        desc: "하루·열린 요청 상한 · API 키 과금 허용 · 위임 깊이 — 푼 것마다 경고 줄이 늘 보임 · 모두 제한 없음",
        keywords: ["limit", "limits", "제한 풀기", "하루 상한", "열린 요청", "API 키", "과금", "깊이", "depth", "loose", "무제한"],
      },
    ],
  },
  {
    id: "usage",
    cat: "delegate",
    title: "구독 사용량",
    desc: "Claude Code·Codex 가 받아 둔 사용률과 초기화 시각을 이 PC 의 파일에서만 읽어 사이드바 아래에 보입니다",
    keywords: ["usage", "limit", "rate limit", "사용량", "한도", "남은", "5h", "7d", "5시간", "weekly", "주간", "구독", "plan", "플랜", "statusline", "상태줄"],
    subs: [
      { id: "usage-show", title: "사이드바에 사용량 보이기", desc: "끄면 사용량 파일을 읽지 않습니다", keywords: ["on", "off", "켜기", "끄기", "표시"] },
      { id: "usage-phone", title: "폰(코노티)에도 보이기", desc: "종단간 암호화 연결로 숫자만 보냅니다", keywords: ["phone", "폰", "코노티", "공유"] },
      { id: "usage-status", title: "사용량 값 상태", desc: "Claude · Codex 의 마지막 값이 언제 것인지", keywords: ["status", "상태", "기준", "신선도"] },
      {
        id: "usage-claude",
        title: "Claude Code 상태줄에 잇기",
        desc: "상태줄 스크립트에 넣을 한 줄 — 앱은 숫자만 기록합니다",
        keywords: ["statusline", "status line", "usage-tap", "상태줄", "연결"],
      },
    ],
  },

  // ── 스킬 ──
  {
    id: "skills",
    cat: "skills",
    title: "스킬 묶음 (SKILL.md)",
    desc: "세션의 AI 가 답 카드·폰 알림·예약 전송·이력 찾기·음성 받아쓰기를 잘 쓰게 돕는 SKILL.md — 카드마다 [적용하기]·[제거]",
    keywords: ["skill", "skills", "스킬", "SKILL.md", "claude code", "codex", "적용", "설치", "제거", "결정", "답 카드", "인수인계", "handoff", "checkpoint", "이어받기", "음성", "받아쓰기", "폰"],
    subs: [
      {
        id: "skills-list",
        title: "스킬 목록 · 적용하기 · 제거",
        desc: "설명 · 쓰는 기능 · SKILL.md 내용 · Claude Code·Codex 설치 상태",
        keywords: ["install", "uninstall", "apply", "remove", "status", "상태", "미리보기", "preview"],
      },
      {
        id: "skills-backup",
        title: "표식 · 백업 · 다른 스킬 불간섭",
        desc: "앱이 넣은 폴더에만 표식 — 고친 SKILL.md 는 다시 적용·제거 전에 데이터 폴더 skill-backups 에 백업",
        keywords: ["backup", "백업", "marker", "표식", "conoti-ai-skill", "foreign", "덮어쓰기"],
      },
    ],
  },

  // ── 폰 연결 ──
  {
    id: "phone",
    cat: "phone",
    title: "폰 연결 (코노티 앱)",
    desc: "코노티 앱에서 이 PC 의 세션·요청·문서를 보고 답을 보냅니다 · 종단간 암호화 · 서버",
    keywords: ["phone", "mobile", "conoti", "코노티", "모바일", "원격", "relay", "중계", "암호화", "e2e", "서버", "켜기"],
    subs: [
      {
        id: "phone-pair",
        title: "새 기기 연결 (QR · 코드)",
        desc: "5분 동안 한 번만 쓸 수 있는 QR · 12자 코드(계정에 연결한 PC) · 코드 붙여넣기",
        keywords: ["qr", "pair", "pairing", "페어링", "다른 폰", "코드", "12자", "코드 입력", "새 기기", "브라우저 연결"],
      },
      {
        id: "phone-pair-remote",
        title: "원격 승인 대기",
        desc: "기기 관리 권한 기기가 들이는 중인 새 기기(보기만) · 거두기",
        keywords: ["원격 승인", "방법 c", "들이기", "대기", "offer", "승인 대기"],
      },
      {
        id: "phone-devices",
        title: "연결된 기기 · 기기별 권한",
        desc: "연결 경로(직접·같은 네트워크·서버 경유) · 단계 · 종류 고르기 · 기기 관리 권한 · 보류 풀기 · 연결 해제",
        keywords: ["device", "기기", "권한", "permission", "연결 해제", "unlink", "disconnect", "단계", "종류", "보류", "관리 권한", "level", "경로", "서버 경유", "텍스트만", "path"],
      },
      {
        id: "phone-options",
        title: "새 결과 폰 알림",
        desc: "새 결과가 나오면 폰에 내용 없는 알림 — 폰 앱이 열려 있으면 보내지 않음",
        keywords: ["push", "푸시", "알림", "notification", "새 결과"],
      },
      {
        id: "phone-voice",
        title: "음성 대화 기록",
        desc: "폰 음성 대화의 받아쓰기를 이 PC 에만 저장 · 끝난 대화를 다음 요청에 참고로 붙이기 · 저장된 음성 대화 모두 지우기",
        keywords: ["voice", "음성", "받아쓰기", "전사", "transcript", "음성 AI", "제미나이", "gemini", "맥락", "참고", "지우기", "삭제", "보관"],
      },
      {
        id: "phone-channel",
        title: "실행 중인 세션에 폰 답 넣기",
        desc: "Claude Code 의 채널 기능 · 등록 명령과 시작 명령 복사",
        keywords: ["channel", "채널", "mcp", "명령어", "command"],
      },
      { id: "phone-replies", title: "최근 폰 답", desc: "폰에서 보낸 답의 전달 상태", keywords: ["reply", "답장", "전달 상태", "기록"] },
    ],
  },

  // ── 폰 권한 — 모든 폰에 함께 걸리는 스위치 ──
  {
    id: "phoneperm-reply",
    cat: "phoneperm",
    title: "폰 답 받기",
    desc: "폰 답 받기 모두 멈춤 · 폰 답을 데스크톱에서 확인한 뒤 전달 · 꺼진 세션은 백그라운드로 이어서 실행",
    keywords: ["phone", "reply", "폰 답", "답장", "전달", "멈춤", "pause", "confirm", "background", "resume", "bg"],
    subs: [
      { id: "phone-paused", title: "폰 답 받기 모두 멈춤", desc: "비상 정지 — 폰에서 보낸 답·허용을 받지 않음(거부는 됨)", keywords: ["pause", "stop", "멈춤", "정지", "비상"] },
      { id: "phone-confirm", title: "폰 답을 데스크톱에서 확인한 뒤 전달", desc: "폰 답을 세션에 넣기 전에 이 PC 에서 확인", keywords: ["confirm", "확인", "검토", "전달"] },
      {
        id: "phone-bg-resume",
        title: "꺼진 세션은 백그라운드로 이어서 실행",
        desc: "폰 말로 꺼진 세션을 이어서 실행 — Claude Code 는 claude --bg --resume · Codex 는 codex exec resume(전권이면 낮춤)",
        keywords: ["background", "resume", "bg", "백그라운드", "이어서 실행", "꺼진 세션"],
      },
    ],
  },
  {
    id: "phoneperm-prompts",
    cat: "phoneperm",
    title: "허용 확인·명령",
    desc: "폰에서 허용 확인 받기 · 폰별 \"항상 허용\" 범위 · 대화 압축·비우기 · 세션 설정 바꾸기 · PC 확인 두 가지",
    keywords: ["phone", "permission", "allow", "폰", "허용 확인", "명령", "compact", "clear", "mode", "모드", "세션 설정"],
    subs: [
      {
        id: "prompts-phone",
        title: "폰에서도 허용 확인 받기",
        desc: "기본 켬 · 끌 수 있음 — 기기 관리 권한이 있는 폰에서만 허용·거부·질문 답(인자 원문 전체를 보고 · 읽을 수 없는 요청은 거부만)",
        keywords: ["phone", "mobile", "폰", "모바일", "원격", "승인", "permission"],
      },
      {
        id: "prompts-always-phone",
        title: "폰별 \"항상 허용\" 범위",
        desc: "끔 · 이 세션 동안만 · 설정에 저장·모드 바꾸기까지 · 모두(기본 — 넓은 규칙·auto·bypass·dontAsk·저장되는 모드·cliArg·위험(C) 까지, 항목마다 경고 · 폰에서 원문 전체 + 3초 뒤 확인)",
        keywords: ["always", "항상", "폰", "phone", "범위", "scope", "모두", "all", "bypass", "등급 C"],
      },
      {
        id: "prompts-cmd-phone",
        title: "폰에서 대화 압축(/compact) 받기",
        desc: "기본 켬 — 기기 관리 권한이 있는 폰의 세션 메뉴에서 대화 압축 · 꺼진 세션·쉬는 백그라운드 세션만(터미널 세션은 터미널에서 직접)",
        keywords: ["compact", "압축", "slash", "슬래시", "명령", "phone", "폰", "context", "맥락"],
      },
      {
        id: "prompts-cmd-clear",
        title: "폰에서 대화 비우기(/clear)도 받기",
        desc: "기본 켬 · 끌 수 있음 — 대화 맥락이 사라지는 명령이라 폰에서 3초 뒤 확인을 한 번 더 받습니다. 옛 대화는 /clear 로 끝난 대화 규칙을 따름",
        keywords: ["clear", "비우기", "초기화", "slash", "슬래시", "명령", "phone", "폰"],
      },
      {
        id: "prompts-ctl-phone",
        title: "폰에서 세션 설정(모드·모델·effort) 바꾸기 받기",
        desc: "기본 켬 — 기기 관리 권한이 있는 폰에서 세션의 권한 모드·모델·effort 덮어쓰기(이 앱이 다음에 이어 실행할 때부터)와 허용 확인의 [허용하고 모드 바꾸기]",
        keywords: ["mode", "모드", "model", "모델", "effort", "권한", "permission", "bypass", "plan", "phone", "폰", "세션 설정"],
      },
      {
        id: "prompts-ctl-phone-confirm",
        title: "폰이 전부 허용으로 바꾼 세션으로 가는 폰 말은 PC 확인",
        desc: "기본 켬 · 끌 수 있음 — 폰이 세션 설정이나 [허용하고 모드 바꾸기]로 전부 허용(bypassPermissions · 전권 샌드박스)을 고른 세션에는 QR 기기의 말도 이 PC 에서 확인한 뒤 넣음",
        keywords: ["bypass", "전부 허용", "전권", "확인", "confirm", "phone", "폰", "세션 설정"],
      },
      {
        id: "phone-qr-confirm",
        title: "QR 기기도 전권 세션으로 가는 말은 PC 에서 확인",
        desc: "QR 기기의 말도 전권 세션·권한 모드를 모르는 세션으로 가면 PC 확인을 거침(계정 기기는 늘)",
        keywords: ["qr", "bypass", "전권", "전부 허용", "확인", "confirm", "phone", "폰"],
      },
    ],
  },
  {
    id: "phoneperm-delegate",
    cat: "phoneperm",
    title: "위임 허용·거부(폰)",
    desc: "이미지 위임 · 작업 위임 요청을 기기 관리 권한이 있는 폰에서도 허용·거부",
    keywords: ["phone", "delegate", "image", "폰", "위임", "이미지", "작업", "허용", "거부"],
    subs: [
      {
        id: "image-phone",
        title: "이미지 위임 › 폰에서도 허용·거부",
        desc: "기기 관리 권한이 있는 기기만 — 요청 글 전문·크기·과금 줄을 보고 허용·거부",
        keywords: ["phone", "폰", "코노티", "이미지", "image", "허용"],
      },
      { id: "delegate-phone", title: "작업 위임 › 폰에서도 허용·거부", desc: "기기 관리 권한이 있는 기기만 · 쓰기 범위는 거부만", keywords: ["phone", "폰", "코노티", "허용"] },
    ],
  },
  {
    id: "phone-remote",
    cat: "phoneperm",
    title: "원격 접속",
    desc: "계정 기기 접속 · 원격으로 새 기기 들이기 · 직접 연결 · 원격 활동 알림",
    keywords: ["remote", "account", "계정 기기", "원격", "끄기", "알림", "link", "들이기"],
    subs: [
      { id: "phone-remote-account", title: "계정 기기 접속 허용", desc: "끄면 계정 기기만 모두 끊김 · QR 연결 기기는 그대로", keywords: ["account", "계정", "계정 기기", "끊기"] },
      {
        id: "phone-remote-link",
        title: "원격으로 새 기기 들이기 허용",
        desc: "기기 관리 권한을 준 기기가 다른 기기의 QR 을 찍어 이 PC 에 들임(들어온 기기는 보기만)",
        keywords: ["link", "원격 승인", "들이기", "방법 c", "새 기기"],
      },
      {
        id: "phone-p2p",
        title: "직접 연결 허용",
        desc: "같은 계정 기기와 서버를 거치지 않고 연결(기본 꺼짐) — 직접 연결일 때만 사진이 오감",
        keywords: ["p2p", "직접 연결", "direct", "webrtc", "사진"],
        requires: "p2p",
      },
      { id: "phone-remote-notify", title: "원격 활동 알림", desc: "기본(계정 기기가 답 이상이면) · 늘 알림 · 알리지 않음", keywords: ["notify", "알림", "원격 활동"] },
    ],
  },

  // ── 계정 — 코노티 로그인(공지·알림)과 PC 연결(AI 작업 원격)은 별개 ──
  {
    id: "login",
    cat: "login",
    title: "코노티 로그인",
    desc: "구글 계정으로 로그인(선택) · 로그인 상태 · 로그인 정보 저장 위치 · 로그아웃",
    keywords: ["login", "sign in", "로그인", "구글", "google", "계정", "account", "로그아웃", "logout", "키체인", "keychain", "공지", "알림", "요금제"],
    subs: [
      { id: "login-status", title: "로그인 상태", desc: "로그인됨 · 이름 — 로그인하지 않아도 PC 연결은 그대로", keywords: ["status", "상태", "로그인됨", "이름"] },
      { id: "login-start", title: "구글 계정으로 로그인", desc: "브라우저에서 로그인 — 가입한 방식(구글)으로만 같은 계정", keywords: ["sign in", "브라우저", "구글", "새 계정"] },
      { id: "login-store", title: "로그인 정보 저장 위치", desc: "macOS 키체인 · Windows 자격 증명 관리자 · 안 되면 데이터 폴더 파일", keywords: ["keychain", "키체인", "자격 증명", "credential", "토큰", "보안"] },
      { id: "login-logout", title: "로그아웃", desc: "이 컴퓨터의 로그인 정보를 지우고 서버에 알림 — PC 연결은 그대로", keywords: ["logout", "sign out", "로그아웃"] },
      { id: "login-embed", title: "코노티 열기", desc: "공지방·공지·예약·알림 등 코노티 웹 앱을 로그인한 채로 별도 창에서 — 로그인했을 때만", keywords: ["코노티", "conoti", "웹", "web", "공지방", "창", "열기"] },
    ],
  },
  {
    id: "account",
    cat: "login",
    title: "코노티 계정 (PC 연결)",
    desc: "이 컴퓨터를 코노티 계정에 연결(AI 작업 원격) · 연결 상태 · 연결 끊기 · 이어받기 · 컴퓨터 한도 · 보안 알림",
    keywords: ["account", "login", "로그인", "계정 연결", "환경", "컴퓨터", "등록", "pro", "한도", "유예", "정지", "구독", "브라우저"],
    subs: [
      {
        id: "account-link",
        title: "계정 연결 · 다시 연결",
        desc: "구글 계정은 브라우저로 · 그 밖의 계정은 코노티 앱에서 보낸 요청을 허용",
        keywords: ["연결하기", "sign in", "구글", "google", "브라우저"],
      },
      {
        id: "account-status",
        title: "연결 상태 · 이 컴퓨터",
        desc: "연결됨 · 정지됨(요금제 한도) · 유예 중 · 이 컴퓨터 이름",
        keywords: ["상태", "status", "이름", "name", "정지", "유예", "남길 컴퓨터"],
      },
      { id: "account-unlink", title: "계정 연결 끊기", desc: "끊어도 QR 로 연결한 기기는 그대로", keywords: ["unlink", "logout", "로그아웃", "해제", "끊기"] },
      {
        id: "account-replace",
        title: "이 컴퓨터로 바꾸기 (이어받기)",
        desc: "다시 설치한 뒤 예전 자리 이어받기 · 하루 1번 · 30일 안 5번",
        keywords: ["reinstall", "replace", "재설치", "옮기기", "새 컴퓨터"],
      },
      {
        id: "account-limit",
        title: "컴퓨터 한도",
        desc: "무료 1대 · Pro 5대 — 넘으면 Pro 또는 이 컴퓨터로 바꾸기",
        keywords: ["limit", "한도", "1대", "5대", "pro", "요금제"],
      },
      {
        id: "account-alerts",
        title: "보안 알림",
        desc: "계정에서 빠짐 · 정지 · 열쇠 재사용 · 복제본 의심 · 원격 기기 관리 기록",
        keywords: ["security", "보안", "알림", "기록", "로그", "복제"],
      },
    ],
  },

  // ── 기록·정리 ──
  {
    id: "collect",
    cat: "history",
    title: "수집",
    desc: "처음 볼 때 가져올 기간 · 처음부터 다시 수집 (읽음·별표는 유지)",
    keywords: ["backfill", "rescan", "import", "가져오기", "재수집", "대화 기록"],
    subs: [
      { id: "collect-backfill", title: "처음 볼 때 가져올 기간", desc: "최근 1·3·7·14·30일", keywords: ["기간", "period", "days"] },
      { id: "collect-rescan", title: "처음부터 다시 수집", desc: "기간을 바꾸면 다시 수집 때 적용됩니다", keywords: ["다시 읽기", "reindex", "새로 고침"] },
    ],
  },
  {
    id: "clear",
    cat: "history",
    title: "/clear 로 끝난 대화",
    desc: "새로 /clear 된 대화는 삭제 예약 · 이력으로 보관 · 매번 묻기",
    keywords: ["clear", "삭제 예정", "삭제 예약", "이력 보관", "끝난 대화", "자동 삭제", "purge", "cleanupPeriodDays", "유예", "resume"],
    subs: [
      {
        id: "clear-tidy",
        title: "끝난 대화 정리…",
        desc: "/clear 로 끝난 대화만 골라 삭제 예약·이력 보관을 정합니다(세션 목록 정리는 '세션 정리')",
        keywords: ["정리", "tidy", "cleanup", "일괄"],
      },
    ],
  },
  {
    id: "session-tidy",
    cat: "history",
    title: "세션 정리",
    desc: "세션 목록의 끝난 중복·이름 없는·오래된 세션을 규칙으로 골라 보관(지우지 않음 — /clear 대화의 삭제 예약과 별개) · 하루 한 번 확인 · 자동 보관(선택)",
    keywords: ["세션 정리", "정리", "tidy", "cleanup", "보관", "archive", "자동 정리", "이름 없는 세션", "중복", "오래된 세션", "빈 세션"],
    subs: [
      {
        id: "session-tidy-auto",
        title: "세션 자동 정리",
        desc: "끄기 · 제안만(하루 한 번 개수만 표시) · 권장 항목 자동 보관",
        keywords: ["자동", "auto", "하루 한 번", "배지", "제안"],
      },
      {
        id: "session-tidy-days",
        title: "정리 기준 일수",
        desc: "이름 없는 세션 · 이름 있는 오래된 세션 · 오래 쉬는 실행 중 세션",
        keywords: ["기준", "일수", "days", "기간", "오래된"],
      },
    ],
  },
  {
    id: "tags",
    cat: "history",
    title: "요청 태그",
    desc: "요청마다 주제 태그를 달아 나눠 봅니다 · 자동 태깅 규칙 · 모델 제안(선택)",
    keywords: ["tag", "tags", "label", "라벨", "분류", "태그 관리", "자동 규칙", "자동 태깅", "#태그", "프로젝트"],
  },

  // ── 예약 전송 ──
  {
    id: "sched",
    cat: "schedule",
    title: "예약 전송",
    desc: "쓴 말을 정한 시각(또는 N분 뒤)에 세션에 보냅니다 · 켜기/멈춤 · 세션이 작업 중일 때 기본",
    keywords: ["schedule", "scheduled", "timer", "예약", "나중에 보내기", "시계", "멈춤", "pause", "작업 중", "busy"],
    subs: [
      {
        id: "sched-dnd",
        title: "방해금지 시간 (시간대 규칙)",
        desc: "이 시간 안에 시각이 된 예약은 방해금지 시간이 끝난 뒤로 미룹니다 · 요일",
        keywords: ["dnd", "do not disturb", "quiet hours", "야간", "조용한 시간", "시간대", "요일"],
      },
      {
        id: "sched-rules",
        title: "세션·태그 규칙",
        desc: "세션마다 바로 · 작업 뒤 · 방해금지 뒤",
        keywords: ["rule", "세션 규칙", "태그 규칙", "우선순위"],
      },
      {
        id: "sched-perm",
        title: "예약 처리 정책 (권한)",
        desc: "모든 세션에 예약 · 허용 세션 목록에만 예약",
        keywords: ["permission", "권한", "allowlist", "허용 목록", "허용 세션", "승인 대기"],
      },
    ],
  },

  // ── AI 요약·검색 ──
  {
    id: "history",
    cat: "ai",
    title: "대화 이력 검색 (구독 AI 사용)",
    desc: "이력 찾기(⌘⇧H)에서 예전 작업을 물어보면 발췌만 골라 구독 CLI(claude -p · codex exec)로 답합니다",
    keywords: ["history", "search", "ai", "llm", "이력 찾기", "단축키", "shortcut", "구독", "subscription", "api 키"],
    subs: [
      {
        id: "history-service",
        title: "감지된 서비스 · 사용할 서비스",
        desc: "자동(로그인된 것 · Claude 먼저) · Claude Code · Codex",
        keywords: ["provider", "감지", "다시 감지", "로그인", "cli"],
      },
      {
        id: "history-model",
        title: "Claude 모델 · Codex 모델",
        desc: "이력 검색 답에 쓸 모델 이름",
        keywords: ["model", "haiku", "sonnet", "opus", "gpt"],
      },
      {
        id: "history-consent",
        title: "발췌 전송 동의 · 모델로 답하기 켜기",
        desc: "대화 발췌가 선택한 구독 서비스의 서버로 전송",
        keywords: ["consent", "동의", "철회", "개인정보", "privacy"],
      },
      {
        id: "history-cap",
        title: "하루 호출 한도 (이력 검색·태그 제안)",
        desc: "기본 하루 100회 · 1~5,000회로 바꾸거나 제한 없음 · 오늘 사용 횟수",
        keywords: ["한도", "limit", "cap", "횟수", "하루", "daily", "제한 없음", "unlimited", "무제한", "사용량", "태그 제안"],
      },
    ],
  },
  {
    id: "digest",
    cat: "ai",
    title: "응답 요약 (구독 AI 사용)",
    desc: "끝난 응답을 그 세션의 구독 CLI 의 가장 가볍고 빠른 모델로 요약해 카드 맨 위에 결과·원인·과정·답할 것을 보입니다 — 기본 꺼짐",
    keywords: ["summary", "digest", "요약", "haiku", "luna", "가벼운 모델", "카드", "결과 요약", "동의", "consent"],
    subs: [
      {
        id: "digest-consent",
        title: "응답 요약에 모델 쓰기(동의)",
        desc: "응답 글(앞 9,000자 + 뒤 3,000자)이 그 세션을 만든 회사의 구독 서비스로만 갑니다(기본 API 로 돈 세션만) · 응답당 한 번",
        keywords: ["켜기", "끄기", "privacy", "개인정보", "모델", "공급자", "provider", "ollama", "bedrock", "사용 불가"],
      },
      {
        id: "digest-cap",
        title: "하루 호출 한도 (응답 요약)",
        desc: "기본 하루 150회(이력 검색과 따로) · 1~5,000회로 바꾸거나 제한 없음 · 오늘 사용 횟수",
        keywords: ["한도", "limit", "cap", "횟수", "하루", "daily", "제한 없음", "unlimited", "무제한", "사용량"],
      },
      {
        id: "digest-clear",
        title: "저장된 모델 요약 지우기",
        desc: "모델이 만든 요약만 지웁니다 — 응답 원문과 이 PC 의 규칙 요약은 그대로",
        keywords: ["지우기", "삭제", "clear", "delete", "저장된 요약", "모델 요약"],
      },
    ],
  },

  // ── 정보·데이터 ──
  {
    id: "about-version",
    cat: "about",
    title: "버전",
    desc: "버전 · 빌드 시각 · DB 스키마 — 신고용으로 복사",
    keywords: ["version", "build", "schema", "about", "진단", "신고", "버그", "report", "정보"],
  },
  {
    id: "about-data",
    cat: "about",
    title: "기록 · 데이터 폴더",
    desc: "세션·요청 수와 DB 크기 · 데이터 폴더 열기 · 대화 기록 폴더 · 업그레이드 백업 사본 · 저장된 음성 대화 지우기",
    keywords: ["data", "folder", "db", "용량", "저장 위치", "경로", "path", "finder", "탐색기", "projects"],
    subs: [
      {
        id: "about-backups",
        title: "업그레이드 때 만든 백업 사본",
        desc: "기록 DB 형식을 바꾸기 직전의 사본 — 수·크기를 보고 지웁니다(자동 삭제 없음)",
        keywords: ["backup", "백업", "사본", "bak", "업그레이드", "migration", "지운 대화", "용량", "삭제"],
      },
      {
        id: "about-voice",
        title: "저장된 음성 대화 모두 지우기",
        desc: "폰에서 받은 음성 대화 받아쓰기를 이 PC 에서 모두 지웁니다(받아쓰기 파일 포함)",
        keywords: ["voice", "음성", "받아쓰기", "삭제", "지우기", "delete", "clear", "데이터 삭제"],
      },
    ],
  },
] as const satisfies readonly SettingsBlockDef[];

export type BlockId = (typeof SETTINGS_BLOCKS)[number]["id"];

/** 검색 대상 — 블록과 하위 항목을 펼친 것 */
export interface SettingsEntry extends SettingsItem {
  cat: SettingsCat;
  /** 이 항목이 속한 블록(하위 항목 요소가 화면에 없을 때 대신 이동할 곳) */
  block: BlockId;
}

export const SETTINGS_ENTRIES: SettingsEntry[] = SETTINGS_BLOCKS.flatMap((b): SettingsEntry[] => {
  const subs: readonly SettingsItem[] = "subs" in b ? b.subs : [];
  return [
    { id: b.id, cat: b.cat, block: b.id, title: b.title, desc: b.desc, keywords: [...b.keywords] },
    ...subs.map((s) => ({ ...s, keywords: [...s.keywords], cat: b.cat, block: b.id })),
  ];
});

export function catLabel(c: SettingsCat): string {
  return SETTINGS_CATS.find((x) => x.id === c)?.label ?? c;
}

/** 항목 id 가 있는 범주 — 다른 창에서 설정의 그 항목으로 바로 열 때(예: [폰] 창의 "폰 권한 설정…") */
export function entryCat(id: string): SettingsCat | undefined {
  return SETTINGS_ENTRIES.find((e) => e.id === id)?.cat;
}
