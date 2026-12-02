/**
 * 작업 도구 화면 문구 — 알림 이동 · 컨텍스트 사용률 · 단축키 · 멈춤 · 진단 복사.
 * 영어 화면을 더할 때(문구 추출) 이 모듈의 키를 그대로 옮긴다 — 컴포넌트에 문구를 직접 쓰지 말고 여기서 가져간다.
 * 함수 꼴 문구는 숫자·이름만 받는다(어순이 다른 언어도 한 함수로 옮길 수 있게).
 */

export const CTX_TEXT = {
  /** 칩 이름(접근성) */
  label: "컨텍스트 사용률",
  none: "아직 컨텍스트 값이 없습니다 — 요청이 한 번 끝나면 보입니다",
  unknownWindow: "이 모델의 컨텍스트 창 크기를 몰라 토큰 수만 보입니다",
  codexNote: "Codex 는 마지막 호출의 입력 토큰입니다",
  basis: (time: string) => `${time} 기준 · 마지막 요청의 마지막 호출`,
  noSub: "하위 에이전트 토큰은 더하지 않습니다",
  usedOf: (used: string, total: string, pct: number) => `${pct}% 사용 · ${used} / ${total} 토큰`,
  tokensOnly: (used: string) => `${used} 토큰`,
};

export const KEYS_TEXT = {
  title: "단축키",
  search: "단축키 찾기",
  empty: "맞는 단축키가 없습니다",
  close: "닫기",
  hint: "? 를 누르면 언제든 이 창이 열립니다",
  groups: {
    global: "앱 어디서나",
    chat: "대화",
    composer: "입력칸",
    doc: "요청 문서 패널",
    outline: "요청 목록(목차)",
  },
};

export const STOP_TEXT = {
  button: "멈추기",
  stopping: "멈추는 중…",
  title: (via: string | null) =>
    via === "bg"
      ? "이 세션을 멈춥니다(claude stop) — 하위 에이전트도 함께 멈추고, 대화는 남아 다음 말에 이어서 실행합니다"
      : "이 세션에 Esc 를 보내 지금 하던 일을 멈춥니다 — 하위 에이전트도 함께 멈춥니다",
  checking: "멈출 수 있는지 확인하는 중…",
  failed: (e: string) => `멈추지 못했습니다: ${e}`,
  /** 앱의 멈춤 단추로 멈춘 요청 — 완료와 다르게 */
  stoppedFlag: "중단됨",
  stoppedTitle: (time: string) => `${time}에 앱에서 멈췄습니다 — 끝까지 마친 요청이 아닙니다`,
};

export const DIAG_TEXT = {
  button: "진단 복사",
  copied: "복사됨",
  title: "앱 판·CLI·훅·폰 연결 상태와 연결 기록 끝부분을 복사합니다 — 홈 경로는 ~ 로, 메일·키·토큰은 가린 채로",
  toastOk: "진단 정보를 복사했습니다 — 대화 글·계정·키는 들어 있지 않습니다",
  toastFail: "진단 정보를 모으지 못했습니다",
  heading: "Conoti AI 진단",
  logHeading: "폰 연결 기록(끝부분)",
  noLog: "(기록 없음)",
};

export const NOTICE_TEXT = {
  /** 알림으로 옮겨 왔을 때 잠깐 보이는 한 줄 */
  opened: "알림의 세션을 열었습니다",
};
