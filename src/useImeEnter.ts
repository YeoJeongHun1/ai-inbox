import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { guardEnter } from "./imeEnter";
import { useImeGuard } from "./useImeGuard";

/**
 * 한 줄 입력칸에 붙이는 조합 확정 Enter 거르기 — 명령 팔레트와 같은 판정(`useImeGuard`).
 * 돌려준 묶음을 입력칸에 펼친다(`{...keys}`): compositionstart/end · input · blur 추적과 거른 `onKeyDown`.
 * 처리기의 Enter 동작은 그대로이고, 한글 조합을 확정하는 Enter 하나만 처리기에 닿지 않는다.
 * 입력칸에 따로 onInput·onBlur·onComposition* 가 있으면 이 묶음이 덮으니 그런 칸에는 쓰지 않는다.
 */
export function useImeEnter<T extends Element>(onKeyDown: (e: ReactKeyboardEvent<T>) => void) {
  const ime = useImeGuard();
  return { ...ime.bind, onKeyDown: guardEnter<ReactKeyboardEvent<T>>(ime.swallowEnter, onKeyDown) };
}
