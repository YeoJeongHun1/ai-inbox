// 메인 창 보이기 시점 — 지금 설정(tauri.conf visible:true)은 창이 처음부터 보인다. macOS 에서는 첫 그림 전 흰 웹뷰 바탕 대신
// 창 바탕(종이색)이 보이게 웹뷰를 투명하게 만들어 두고, 이 알림(`main_ready`)에 되돌린다(창 보이기·초점은 건드리지 않음).
// 숨겨 만드는 설정(visible:false)으로 되돌리면 화면이 첫 그림을 마칠 때 Rust `main_ready` 로 보인다.
// 첫 커밋 뒤 두 번의 프레임을 기다려 앱 틀이 실제로 칠해진 다음에 알린다(한 프레임만 기다리면 칠하기 전일 수 있다).
// 화면이 끝내 알리지 못해도 Rust 쪽 안전장치(3초)가 창을 보이므로 여기서는 실패를 삼킨다.

type Frame = (cb: () => void) => unknown;

/** 두 프레임 뒤 한 번 `notify` — 같은 화면에서 여러 번 불려도(StrictMode 이중 효과) 한 번만 */
export function onFirstPaint(notify: () => void, frame: Frame): () => void {
  let done = false;
  let cancelled = false;
  frame(() =>
    frame(() => {
      if (done || cancelled) return;
      done = true;
      notify();
    }),
  );
  return () => {
    cancelled = true;
  };
}

/** 숨긴 창에서는 WebKit 이 requestAnimationFrame 을 멈출 수 있다 — 프레임과 짧은 타이머 중 먼저 오는 쪽으로 한 번 */
export function hiddenSafeFrame(raf: Frame, timer: (cb: () => void, ms: number) => unknown, ms = 50): Frame {
  return (cb) => {
    let fired = false;
    const go = () => {
      if (fired) return;
      fired = true;
      cb();
    };
    raf(go);
    timer(go, ms);
  };
}

let sent = false;

/** 앱이 처음 그려졌다고 한 번만 알린다(프로세스당) — 실패는 무시(안전장치가 창을 보인다) */
export function announceMainReady(invoke: (cmd: string) => Promise<unknown>): void {
  if (sent) return;
  sent = true;
  invoke("main_ready").catch(() => {
    /* 의도: 창은 Rust 안전장치가 3초 뒤 보인다 */
  });
}
