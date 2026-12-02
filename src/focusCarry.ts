/**
 * 세션을 바꾼 뒤 입력칸 초점 되돌리기 — 순수 판정(DOM·React 없음). 붙이는 쪽은 `useFocusCarry.ts`.
 *
 * 규칙:
 *  1. 전환 직전에 입력칸(Composer 글 칸)이 초점을 갖고 있었을 때만 새 세션의 입력칸으로 초점을 옮긴다.
 *     - 키(⌘1~9 · ⌘[ ⌘])로 바꾸면 그 순간 초점이 입력칸에 그대로 있다.
 *     - 세션 줄을 누르면 누르는 순간 입력칸이 초점을 잃는다 — 그래서 직전 pointerdown 때의 초점을 본다(`CARRY_CLICK_MS` 안).
 *  2. 다른 입력칸(검색창 등)에 있었으면 옮기지 않는다 — 가로채지 않는다.
 *  3. 새 입력칸이 그려질 때 이미 다른 입력칸·모달 창(설정 등)에 초점이 가 있으면 옮기지 않는다.
 *  4. 같은 세션을 다시 누른 것은 전환이 아니다. 표식은 한 번 쓰면 걷고, `CARRY_TTL_MS` 가 지나면 버린다(늦게 그려진 입력칸이 엉뚱하게 초점을 뺏지 않게).
 */

/** pointerdown → 세션 고르기(click) 사이로 볼 시간(ms) — 누르고 떼는 데 걸리는 시간 */
export const CARRY_CLICK_MS = 1500;
/** 전환 → 새 입력칸이 그려질 때까지 기다리는 시간(ms) — 대화를 불러오는 동안 이전 화면을 잠깐 붙잡아 둘 수 있다 */
export const CARRY_TTL_MS = 4000;

/** 지금 초점이 있는 곳의 종류 */
export type FocusKind = "composer" | "typing" | "other" | "none";

/** 마지막 pointerdown 때 입력칸이 초점을 갖고 있었나 */
export interface PointerMark {
  at: number;
  composer: boolean;
}

/** 초점을 옮겨 줄 세션 표식 */
export interface Carry {
  sid: string;
  at: number;
}

type ElLike = { tagName?: string; isContentEditable?: boolean; matches?: (sel: string) => boolean } | null | undefined;

/** 요소 → 초점 종류. 문서 본체(body·html)나 없음은 'none' */
export function focusKind(el: ElLike, composerSelector: string): FocusKind {
  if (!el) return "none";
  const tag = (el.tagName ?? "").toUpperCase();
  if (tag === "BODY" || tag === "HTML") return "none";
  if (el.matches?.(composerSelector)) return "composer";
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable === true) return "typing";
  return "other";
}

/** 전환 직전에 입력칸이 초점을 갖고 있었나(규칙 1·2) */
export function composerHadFocus(active: FocusKind, pd: PointerMark | null, now: number): boolean {
  if (active === "composer") return true;
  if (active === "typing") return false;
  if (!pd || !pd.composer) return false;
  const dt = now - pd.at;
  return dt >= 0 && dt <= CARRY_CLICK_MS;
}

/** 전환 때 걸 표식 — 같은 세션이거나 입력칸에 있지 않았으면 없음(규칙 1·4) */
export function armCarry(from: string | null, to: string, hadFocus: boolean, now: number): Carry | null {
  if (!hadFocus || from === to) return null;
  return { sid: to, at: now };
}

/** 새 입력칸이 그려질 때 초점을 옮길까(규칙 3·4) */
export function shouldRestore(c: Carry | null, sid: string, now: number, active: FocusKind, modal: boolean): boolean {
  if (!c || c.sid !== sid) return false;
  const dt = now - c.at;
  if (dt < 0 || dt > CARRY_TTL_MS) return false;
  if (modal) return false;
  return active === "none" || active === "other";
}
