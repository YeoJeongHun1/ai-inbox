/**
 * 터미널에서 작업 폴더 열기 — 순수 부분(문구·고를 수 있는 앱·저장 키). 실행은 Rust `open_in_terminal`(세션 id 로 폴더를 찾고
 * 확인·정규화한 뒤 인자 배열로 연다), 화면은 `components/TerminalOpen.tsx`. 앱 안에 터미널을 넣지 않는다.
 */

export type TerminalAppId = "terminal" | "iterm" | "warp" | "ghostty";

/** 고를 수 있는 터미널 앱(macOS) — Rust `TerminalApp::parse` 와 같은 id(시험이 대조). Windows 는 고르지 않고 새 콘솔을 연다 */
export const TERMINAL_APPS: readonly { id: TerminalAppId; label: string }[] = [
  { id: "terminal", label: "터미널(기본)" },
  { id: "iterm", label: "iTerm" },
  { id: "warp", label: "Warp" },
  { id: "ghostty", label: "Ghostty" },
];

export const TERMINAL_STORAGE_KEY = "conoti.terminalApp";

export function parseTerminalApp(v: string | null | undefined): TerminalAppId {
  return TERMINAL_APPS.some((a) => a.id === v) ? (v as TerminalAppId) : "terminal";
}

export const TERMINAL_TEXT = {
  menu: "터미널에서 작업 폴더 열기",
  menuTitle: "이 세션의 작업 폴더를 터미널 앱으로 엽니다(설정 › 일반 › 터미널 앱에서 앱을 고름)",
  failHead: "터미널을 열지 못했습니다",
  close: "닫기",
  retry: "다시 시도",
} as const;

/**
 * 세션별 실패 안내 — 대화 화면은 세션을 바꾸면 새로 그려진다(세션 키). 안내를 화면 상태에 두면 다른 세션에 다녀오는 순간 사라져
 * "[닫기]를 누를 때까지 남는다"가 깨진다. 그래서 세션 id 별로 이 앱이 떠 있는 동안 메모리에만 둔다(디스크에 쓰지 않는다).
 * [닫기]·다시 시도(시작할 때 지운다)로만 걷힌다. 오래 쌓이지 않게 가장 오래된 것부터 `TERM_FAIL_MAX` 개만 남긴다.
 */
export const TERM_FAIL_MAX = 50;
export interface TermFailStore {
  get: (sessionId: string) => string | null;
  /** `null` 은 걷기 */
  set: (sessionId: string, message: string | null) => void;
  subscribe: (f: () => void) => () => void;
}
export function termFailStore(max = TERM_FAIL_MAX): TermFailStore {
  const fails = new Map<string, string>();
  const subs = new Set<() => void>();
  const emit = () => subs.forEach((f) => f());
  return {
    get: (sid) => fails.get(sid) ?? null,
    set(sid, msg) {
      if (msg == null) {
        if (fails.delete(sid)) emit();
        return;
      }
      if (fails.get(sid) === msg) return;
      fails.delete(sid);
      fails.set(sid, msg);
      while (fails.size > max) fails.delete(fails.keys().next().value as string);
      emit();
    },
    subscribe(f) {
      subs.add(f);
      return () => {
        subs.delete(f);
      };
    },
  };
}
/** 앱 전체에 하나 */
export const termFails = termFailStore();
