// 대화 칸이 보일 세션 — 고른 세션을 처음 열 때는 첫 페이지를 받는 동안 앞 세션 화면을 붙들어 빈 화면이 깜빡이지 않게 한다.
// 기억한 페이지가 있으면 바로 바꾼다. 받는 데 capMs 보다 오래 걸리면 그냥 바꾼다(빈 화면 → 받으면 채움 — 예전 동작).
import { useEffect, useRef, useState } from "react";
import { api } from "./api";
import { chatCache, switchNow, type ShownState } from "./chatCache";

export const HOLD_CAP_MS = 300;

export function useShownSession(selected: string | null, capMs = HOLD_CAP_MS): ShownState {
  const [shown, setShown] = useState<string | null>(selected);
  const latest = useRef(selected);
  latest.current = selected;
  // 바로 바꿀 경우는 그리는 도중에 맞춘다(한 프레임도 앞 화면을 남기지 않게 — React 의 같은 컴포넌트 상태 조정)
  let now = shown;
  if (shown !== selected && switchNow(shown, selected, selected != null && chatCache.get(selected) != null)) {
    now = selected;
    setShown(selected);
  }
  useEffect(() => {
    if (selected == null || now === selected) return;
    let done = false;
    const go = () => {
      if (done) return;
      done = true;
      // 그 사이 다른 세션을 골랐으면 그 세션의 효과가 맡는다
      if (latest.current === selected) setShown(selected);
    };
    chatCache.fetch(selected, (id) => api.getChat(id)).then(go, go);
    const t = window.setTimeout(go, capMs);
    return () => {
      done = true;
      window.clearTimeout(t);
    };
  }, [selected, now, capMs]);
  return { shown: now, holding: selected != null && now !== selected };
}
