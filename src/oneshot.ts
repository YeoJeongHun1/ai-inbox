/**
 * 1회성 요청(비대화형 실행 — `codex exec`·`claude -p` 처럼 다른 도구·스크립트가 한 번 묻고 끝내는 실행) 처리 —
 * 설정 › Claude Code·Codex 의 「Claude Code 훅」·「Codex」 카드, 소스마다 따로.
 * 값과 뜻은 앱 쪽 `src-tauri/src/oneshot.rs` 와 같다(설정 키 `oneshot_claude`·`oneshot_codex`, 저장값이 없으면 1).
 * 대화형 세션(터미널·`--bg`·IDE·데스크톱 앱), 이 앱의 새 작업 창·폰에서 시작한 실행, 앱의 대화 비우기로 이어진 세션,
 * 요청이 두 개 이상 붙은 대화, 이미 목록에 있는 세션은 이 설정과 무관하게 늘 세션이다.
 */

export const ONESHOT_CODEX_KEY = "oneshot_codex";
export const ONESHOT_CLAUDE_KEY = "oneshot_claude";

export type OneShotMode = 0 | 1 | 2;

/** 저장값이 없을 때 — 세션은 만들지 않되 끝났다는 알림은 이전처럼 받는다 */
export const ONESHOT_DEFAULT: OneShotMode = 1;

export interface OneShotChoice {
  value: OneShotMode;
  label: string;
  /** 바꾼 뒤 띄우는 한 줄 */
  toast: string;
}

export const ONESHOT_CHOICES: readonly OneShotChoice[] = [
  { value: 0, label: "세션으로 만들기", toast: "1회성 요청도 세션으로 만듭니다 (새로 시작하는 실행부터)" },
  { value: 1, label: "알림만 (세션 안 만듦)", toast: "1회성 요청은 세션 없이 끝나면 알림만 띄웁니다 (새로 시작하는 실행부터)" },
  { value: 2, label: "무시 (세션·알림 없음)", toast: "1회성 요청은 세션도 알림도 만들지 않습니다 (새로 시작하는 실행부터)" },
];

/** 서버가 준 값(모르는 값·없음은 기본) → 화면 값 */
export function oneShotValue(v: number | null | undefined): OneShotMode {
  return v === 0 || v === 1 || v === 2 ? v : ONESHOT_DEFAULT;
}

export function oneShotToast(v: number): string {
  return ONESHOT_CHOICES.find((c) => c.value === v)?.toast ?? "";
}
