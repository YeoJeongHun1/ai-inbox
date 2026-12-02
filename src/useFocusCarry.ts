/**
 * 세션 전환 뒤 입력칸 초점 되돌리기 — 판정은 `focusCarry.ts`(순수). 여기서는 창에 걸고 실행만.
 *  - `useCarryWatch()`: App 에서 한 번 — pointerdown(잡기 단계)마다 그 순간 입력칸이 초점을 갖고 있었는지 적는다(누르면 곧 초점을 잃으니).
 *  - `noteSwitch(from, to)`: 세션을 고를 때(줄 누르기·⌘1~9·⌘[ ⌘]) 표식을 건다.
 *  - `useCarryFocus(sid, ref)`: 입력칸이 새 세션으로 그려질 때 표식이 맞으면 초점을 주고 커서를 초안 끝에 둔다.
 * 초안은 입력칸이 세션별로 보관한 것(Composer 의 drafts)을 그대로 쓴다 — 여기서는 커서 자리만 정한다.
 */
import { useEffect, type RefObject } from "react";
import { armCarry, composerHadFocus, focusKind, shouldRestore, type Carry, type PointerMark } from "./focusCarry";
import { modalOpen } from "./keys";
import { COMPOSER_SELECTOR } from "./useQuickKeys";

let pointer: PointerMark | null = null;
let carry: Carry | null = null;

const activeKind = () => focusKind(document.activeElement, COMPOSER_SELECTOR);

export function useCarryWatch(): void {
  useEffect(() => {
    const onDown = () => {
      pointer = { at: performance.now(), composer: activeKind() === "composer" };
    };
    document.addEventListener("pointerdown", onDown, true);
    return () => document.removeEventListener("pointerdown", onDown, true);
  }, []);
}

/** 세션을 고르기 직전에 부른다 — 같은 세션이면 걸린 표식을 그대로 둔다 */
export function noteSwitch(from: string | null, to: string): void {
  if (from === to) return;
  const now = performance.now();
  carry = armCarry(from, to, composerHadFocus(activeKind(), pointer, now), now);
}

export function useCarryFocus(sid: string, ref: RefObject<HTMLTextAreaElement | null>): void {
  useEffect(() => {
    if (!shouldRestore(carry, sid, performance.now(), activeKind(), modalOpen(document))) return;
    carry = null;
    const el = ref.current;
    if (!el) return;
    el.focus();
    const end = el.value.length;
    el.setSelectionRange(end, end);
  }, [sid, ref]);
}
