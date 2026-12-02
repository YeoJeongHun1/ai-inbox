/**
 * 칸이 다 자란 뒤 그 자리로 스크롤 — 설정 창을 처음 열며 안쪽 항목으로 갈 때.
 *
 * 문제: 설정 창을 열자마자 `scrollIntoView(smooth)` 한 번으로 가면, 위쪽 칸(작업 항상 허용·구독 사용량 등)이
 * 불러온 값으로 뒤늦게 자라며 대상이 보이는 영역 아래로 밀렸다(화면 실측 — 이미 열린 창 안의 설정 검색은 칸이 다 그려져 있어 맞았다).
 * 방법: 두 프레임 뒤 바로(instant) 한 번 가고, 그 뒤 칸 높이가 바뀔 때마다(ResizeObserver) 대상 위치를 다시 재서
 * 어긋났으면 다시 맞춘다. 사용자가 스스로 굴리거나(휠·터치·누름·키) `SETTLE.maxMs` 가 지나면 멈춘다.
 * 판정은 순수 함수(`wantTop`·`settleStep`), DOM 은 `settleScrollTo` 만.
 */

export interface SettleOpts {
  /** 이만큼 지나면 더 맞추지 않는다(ms) — 느린 CLI 확인(버전·로그인 상태)이 끝나 칸이 자라는 데까지 */
  maxMs: number;
  /** 이 안의 차이는 그대로 둔다(px) */
  tol: number;
}

export const SETTLE: SettleOpts = { maxMs: 4000, tol: 2 };

export interface SettleState {
  t0: number;
  /** 맞춘 횟수(진단용) */
  fixes: number;
  done: boolean;
}

export type SettleEvent =
  /** cur = 지금 scrollTop · want = 가야 할 scrollTop(`wantTop`) */
  | { kind: "measure"; now: number; cur: number; want: number }
  /** 사용자가 스스로 굴림 — 그 뒤로는 손대지 않는다 */
  | { kind: "user"; now: number };

export function settleStart(now: number): SettleState {
  return { t0: now, fixes: 0, done: false };
}

/**
 * 가야 할 scrollTop — 대상 머리가 칸 위에서 `margin`(scroll-margin-top) 아래에 오게. 0 ~ 끝까지로 자른다
 * (대상이 끝 가까이 있어 더 못 내려가면 끝이 곧 정답 — 계속 맞추려 들지 않게).
 * @param cur 지금 scrollTop · @param rel 대상 머리의 칸 안 화면 위치(대상 top − 칸 top) · @param max scrollHeight − clientHeight
 */
export function wantTop(cur: number, rel: number, margin: number, max: number): number {
  return Math.round(Math.min(Math.max(cur + rel - margin, 0), Math.max(max, 0)));
}

/** 한 번 재고 — 다음 상태와 갈 곳(null 이면 그대로) */
export function settleStep(s: SettleState, ev: SettleEvent, opts: SettleOpts = SETTLE): { state: SettleState; scrollTo: number | null } {
  if (s.done) return { state: s, scrollTo: null };
  if (ev.kind === "user" || ev.now - s.t0 > opts.maxMs) return { state: { ...s, done: true }, scrollTo: null };
  if (Math.abs(ev.want - ev.cur) <= opts.tol) return { state: s, scrollTo: null };
  return { state: { ...s, fixes: s.fixes + 1 }, scrollTo: ev.want };
}

/** 칸(`pane`) 안의 `el` 로 — 멈추는 함수를 돌려준다(효과 정리에서 부른다) */
export function settleScrollTo(pane: HTMLElement, el: HTMLElement, opts: SettleOpts = SETTLE): () => void {
  let state = settleStart(performance.now());
  const margin = parseFloat(getComputedStyle(el).scrollMarginTop) || 0;
  const USER = ["wheel", "touchstart", "pointerdown", "keydown"] as const;
  let raf = 0;
  const feed = (ev: SettleEvent) => {
    const r = settleStep(state, ev, opts);
    state = r.state;
    // 바로 간다(smooth 는 움직이는 동안 위가 자라면 어긋난 자리에 멈춘다)
    if (r.scrollTo !== null) pane.scrollTop = r.scrollTo;
    if (state.done) stop();
  };
  const measure = () => {
    if (state.done || !el.isConnected) return;
    const rel = el.getBoundingClientRect().top - pane.getBoundingClientRect().top;
    feed({ kind: "measure", now: performance.now(), cur: pane.scrollTop, want: wantTop(pane.scrollTop, rel, margin, pane.scrollHeight - pane.clientHeight) });
  };
  const onUser = () => feed({ kind: "user", now: performance.now() });
  const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => measure());
  // 칸 안의 내용(대상이 든 범주 칸)과 칸 자신(창 크기)
  const content = el.closest<HTMLElement>("[role=tabpanel]") ?? (pane.firstElementChild as HTMLElement | null);
  if (content) ro?.observe(content);
  ro?.observe(pane);
  for (const k of USER) pane.addEventListener(k, onUser, { passive: true, capture: true });
  const timer = window.setTimeout(() => feed({ kind: "user", now: performance.now() }), opts.maxMs + 50);
  // 레이아웃이 한 번 자리 잡은 뒤(두 프레임) 첫 이동
  raf = requestAnimationFrame(() => {
    raf = requestAnimationFrame(() => {
      raf = 0;
      measure();
    });
  });
  function stop() {
    state = { ...state, done: true };
    if (raf) cancelAnimationFrame(raf);
    ro?.disconnect();
    window.clearTimeout(timer);
    for (const k of USER) pane.removeEventListener(k, onUser, { capture: true });
  }
  return stop;
}
