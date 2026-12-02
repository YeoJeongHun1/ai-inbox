/**
 * 빠른 전환 단축키(⌘1~9 · ⌘[ ⌘] · ⌘L · `?`·⌘/ · ⌘K 팔레트) — App 에서 한 줄로 건다. 판정은 `shortcuts.ts`(순수), 여기서는 창에 걸고 실행만.
 * 목록·지금 세션은 ref 로 읽어 처리기를 한 번만 건다(목록이 바뀔 때마다 다시 걸지 않게).
 */
import { useEffect, useRef } from "react";
import { isTypingTarget, modalOpen } from "./keys";
import { nthTarget, quickAction, stepTarget, visibleOrder } from "./shortcuts";
import type { SessionItem } from "./api";

/** 입력칸(`Composer` 의 글 칸) 표식 */
export const COMPOSER_SELECTOR = 'textarea[data-composer="input"]';

export function useQuickKeys(opts: { sessions: SessionItem[]; selected: string | null; onSelect: (id: string) => void; onHelp: () => void; onPalette?: () => void }) {
  const ref = useRef(opts);
  ref.current = opts;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const a = quickAction(e, isTypingTarget(e.target as HTMLElement | null), modalOpen(document));
      if (!a) return;
      const o = ref.current;
      if (a.kind === "help") {
        e.preventDefault();
        o.onHelp();
        return;
      }
      if (a.kind === "palette") {
        if (!o.onPalette) return;
        e.preventDefault();
        o.onPalette();
        return;
      }
      if (a.kind === "focusInput") {
        const el = document.querySelector<HTMLTextAreaElement>(COMPOSER_SELECTOR);
        if (!el) return;
        e.preventDefault();
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
        return;
      }
      const order = visibleOrder(o.sessions);
      const id = a.kind === "nth" ? nthTarget(order, a.n) : stepTarget(order, o.selected, a.dir);
      if (!id) return;
      e.preventDefault();
      if (id !== o.selected) o.onSelect(id);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
