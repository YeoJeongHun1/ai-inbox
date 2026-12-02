import { useCallback, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type SyntheticEvent } from "react";
import { IME_IDLE, imeStep, type ImeEvent, type ImeState } from "./imeGuard";

/**
 * 입력칸에 붙이는 조합 추적 — 판정은 `imeGuard.ts`(순수).
 * `bind` 를 입력칸에 펼치고(compositionstart/end · input · blur), keydown 맨 앞에서 `swallowEnter(e)` 가 true 면 그 키를 무시한다.
 * `composing` 은 화면용(조합 중 결과 유지) — compositionstart/end 가 오면 그것으로, 오지 않는 엔진(WebKit)에서는
 * '조합 중으로 추정'(마지막 keydown 이 229 · 229 가 아닌 키·blur 에 꺼짐 — 조합 갱신마다 오는 insertReplacementText 로는 안 꺼짐)으로 켠다.
 */
export function useImeGuard() {
  const st = useRef<ImeState>(IME_IDLE);
  const [composing, setComposing] = useState(false);
  const [guess, setGuess] = useState(false);
  const feed = useCallback((ev: ImeEvent) => {
    const seq = st.current.seq;
    const r = imeStep(st.current, ev);
    st.current = r.state;
    setGuess(r.state.guess);
    // compositionend·확정 input 이 표식을 걸면 같은 작업이 끝난 뒤 걷는다(그 사이 온 확정 Enter 만 거른다)
    if (r.state.seq !== seq) {
      const now = r.state.seq;
      window.setTimeout(() => {
        st.current = imeStep(st.current, { type: "tick", seq: now }).state;
      }, 0);
    }
    return r.swallow;
  }, []);
  const bind = useMemo(
    () => ({
      onCompositionStart: () => {
        feed({ type: "start" });
        setComposing(true);
      },
      onCompositionEnd: (e: SyntheticEvent) => {
        feed({ type: "end", t: e.timeStamp });
        setComposing(false);
      },
      // WebKit 은 composition 이벤트 없이 확정 Enter 앞에 input(insertReplacementText)만 보낸다 — keydown 보다 먼저 온다
      onInput: (e: SyntheticEvent) => {
        feed({ type: "input", t: e.timeStamp, inputType: (e.nativeEvent as InputEvent).inputType ?? "" });
      },
      onBlur: () => {
        feed({ type: "blur" });
        setComposing(false);
      },
    }),
    [feed],
  );
  const swallowEnter = useCallback(
    (e: ReactKeyboardEvent) => feed({ type: "key", t: e.timeStamp, key: e.key, isComposing: e.nativeEvent.isComposing, keyCode: e.keyCode }),
    [feed],
  );
  return { composing: composing || guess, bind, swallowEnter };
}
