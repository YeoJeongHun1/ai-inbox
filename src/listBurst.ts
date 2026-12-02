/**
 * 목록 다시 받기 묶기 — 첫 신호는 바로, 이어지는 신호는 한 창(gapMs) 안에서 합쳐 창이 끝날 때 한 번(앞·뒤 모두 부름).
 *
 * 수집 스레드의 `inbox-changed` 는 대화를 바로 다시 받게 하는데, 목록을 매번 미뤄(디바운스) 받으면 사이드바 첫 줄이
 * 대화보다 늦게 바뀐다. 그래서 조용하던 끝의 첫 신호는 즉시 부르고, 그 뒤 창 안의 신호들은 창 끝에 한 번만 부른다.
 * 창은 신호마다 다시 미루지 않는다 — 신호가 간격보다 촘촘히 이어져도 gapMs 마다 한 번씩은 목록이 따라온다.
 * 창 끝에 부르면 그 시점부터 새 창을 연다(뒤 호출도 다음 신호와 gapMs 를 띄운다). 마지막 신호 뒤에는 늘 한 번 부른다.
 *
 * 순수 모듈(DOM·React 없음) — 타이머는 주입한다(시험은 가짜 시계, 앱은 window.setTimeout).
 */
export type Timers = {
  set: (fn: () => void, ms: number) => number;
  clear: (id: number) => void;
};

export type ListBurst = {
  /** 신호 하나 — 창 밖이면 즉시 부르고 창을 연다, 창 안이면 창 끝에 부르도록 표시만 한다 */
  fire: () => void;
  /** 남은 창·뒤 호출을 버린다(화면을 떠날 때) */
  cancel: () => void;
};

export function listBurst(run: () => void, gapMs: number, timers: Timers): ListBurst {
  let timer: number | undefined;
  let pending = false;
  const open = () => {
    timer = timers.set(close, gapMs);
  };
  const close = () => {
    timer = undefined;
    if (!pending) return;
    pending = false;
    run();
    open();
  };
  return {
    fire() {
      if (timer === undefined) {
        run();
        open();
      } else {
        pending = true;
      }
    },
    cancel() {
      if (timer !== undefined) timers.clear(timer);
      timer = undefined;
      pending = false;
    },
  };
}
