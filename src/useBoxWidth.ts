// 요소의 안쪽 폭(px) — diff 칸이 나란히 보기(칸당 SPLIT_MIN_COL)를 담는지 재는 데 쓴다(git 창·요청별 변경 보기 공용).
// 스크롤바 유무로 흔들리지 않게 offsetWidth(스크롤바 포함)에서 좌우 안쪽 여백만 뺀다 — 통합↔나란히를 바꿔 그려 세로 스크롤바가
// 생겼다 사라져도 값이 그대로다. 요소가 나중에 그려져도(불러온 뒤에야 보이는 칸) 잡히게 콜백 ref 로 붙인다.
import { useCallback, useRef, useState } from "react";

/** offsetWidth − 좌우 padding (padding 을 못 읽으면 0 으로) */
export function boxWidth(offsetWidth: number, padLeft: string, padRight: string): number {
  const pad = (v: string) => {
    const n = parseFloat(v);
    return Number.isFinite(n) ? n : 0;
  };
  return Math.max(0, offsetWidth - pad(padLeft) - pad(padRight));
}

/** [붙일 ref, 잰 폭(아직 못 쟀으면 null)] — 크기가 바뀔 때마다 다시 잰다 */
export function useBoxWidth<T extends HTMLElement>(): [(el: T | null) => void, number | null] {
  const [width, setWidth] = useState<number | null>(null);
  const ro = useRef<ResizeObserver | null>(null);
  const ref = useCallback((el: T | null) => {
    ro.current?.disconnect();
    ro.current = null;
    if (!el || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      const cs = getComputedStyle(el);
      setWidth(boxWidth(el.offsetWidth, cs.paddingLeft, cs.paddingRight));
    };
    ro.current = new ResizeObserver(measure);
    ro.current.observe(el);
    measure();
  }, []);
  return [ref, width];
}
