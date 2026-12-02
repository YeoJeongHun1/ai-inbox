// 설정 창 처음 이동 — 칸이 다 자란 뒤 그 자리로(src/settleScroll.ts). 순수 판정 + 가짜 칸으로 늦게 자라는 위쪽 칸 흉내
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SETTLE, settleScrollTo, settleStart, settleStep, wantTop } from "../src/settleScroll.ts";

test("가야 할 자리 — 머리가 scroll-margin 아래 · 0~끝으로 자름", () => {
  assert.equal(wantTop(0, 1321, 12, 5000), 1309); // 화면 실측: 창 안 1591−270
  assert.equal(wantTop(300, -50, 12, 5000), 238);
  assert.equal(wantTop(0, 5, 12, 5000), 0);
  assert.equal(wantTop(0, 1321, 12, 900), 900); // 끝 가까운 항목은 끝까지만
  assert.equal(wantTop(0, 100, 12, -10), 0);
});

test("판정 — 어긋나면 그 자리로, 2px 안은 그대로, 사용자가 굴리거나 시간이 다 되면 멈춘다", () => {
  let s = settleStart(0);
  let r = settleStep(s, { kind: "measure", now: 16, cur: 0, want: 1309 });
  assert.equal(r.scrollTo, 1309);
  s = r.state;
  r = settleStep(s, { kind: "measure", now: 30, cur: 1309, want: 1311 });
  assert.equal(r.scrollTo, null);
  // 위쪽 칸이 145px 자람
  r = settleStep(s, { kind: "measure", now: 600, cur: 1309, want: 1454 });
  assert.equal(r.scrollTo, 1454);
  assert.equal(r.state.fixes, 2);
  // 사용자가 굴림 → 그 뒤 어긋나도 손대지 않는다
  const u = settleStep(r.state, { kind: "user", now: 700 }).state;
  assert.equal(u.done, true);
  assert.equal(settleStep(u, { kind: "measure", now: 800, cur: 0, want: 1600 }).scrollTo, null);
  // 시간 다 됨
  assert.equal(settleStep(settleStart(0), { kind: "measure", now: SETTLE.maxMs + 1, cur: 0, want: 999 }).scrollTo, null);
});

/** 가짜 칸 — 위쪽 칸 높이(above)가 바뀌면 대상 위치와 scrollHeight 가 따라 바뀐다 */
function fakeDom() {
  const frames: (() => void)[] = [];
  const ros: ((...a: unknown[]) => void)[] = [];
  const listeners = new Map<string, () => void>();
  const g = globalThis as Record<string, unknown>;
  const saved = { raf: g.requestAnimationFrame, caf: g.cancelAnimationFrame, ro: g.ResizeObserver, gcs: g.getComputedStyle, win: g.window };
  g.requestAnimationFrame = (f: () => void) => frames.push(f);
  g.cancelAnimationFrame = () => {};
  g.ResizeObserver = class {
    private cb: (...a: unknown[]) => void;
    constructor(cb: (...a: unknown[]) => void) {
      this.cb = cb;
      ros.push(cb);
    }
    observe() {}
    disconnect() {
      const i = ros.indexOf(this.cb);
      if (i >= 0) ros.splice(i, 1);
    }
  };
  g.getComputedStyle = () => ({ scrollMarginTop: "12px" });
  g.window = globalThis;
  const PANE_TOP = 270;
  const layout = { above: 1321, below: 2000, client: 840 };
  const pane = {
    scrollTop: 0,
    get scrollHeight() {
      return layout.above + layout.below;
    },
    get clientHeight() {
      return layout.client;
    },
    getBoundingClientRect: () => ({ top: PANE_TOP }),
    addEventListener: (k: string, f: () => void) => listeners.set(k, f),
    removeEventListener: (k: string) => listeners.delete(k),
    firstElementChild: null,
  };
  const el = {
    isConnected: true,
    getBoundingClientRect: () => ({ top: PANE_TOP + layout.above - pane.scrollTop }),
    closest: () => ({}),
  };
  const restore = () => {
    g.requestAnimationFrame = saved.raf;
    g.cancelAnimationFrame = saved.caf;
    g.ResizeObserver = saved.ro;
    g.getComputedStyle = saved.gcs;
    g.window = saved.win;
  };
  const flushFrames = () => {
    while (frames.length) frames.shift()!();
  };
  const grow = (px: number) => {
    layout.above += px;
    for (const cb of [...ros]) cb();
  };
  return { pane, el, layout, listeners, flushFrames, grow, ros, restore };
}

test("늦게 자라는 위쪽 칸 — 두 프레임 뒤 바로 가고, 칸이 자랄 때마다 다시 맞춘다 · 사용자가 굴리면 손 뗀다", () => {
  const d = fakeDom();
  try {
    const stop = settleScrollTo(d.pane as unknown as HTMLElement, d.el as unknown as HTMLElement);
    assert.equal(d.pane.scrollTop, 0, "프레임 전에는 움직이지 않는다");
    d.flushFrames();
    assert.equal(d.pane.scrollTop, 1309, "첫 이동은 바로(대상 머리가 위에서 12px)");
    d.grow(145); // 사용량·작업 항상 허용 칸이 값을 받아 자람
    assert.equal(d.pane.scrollTop, 1454);
    d.grow(270);
    assert.equal(d.pane.scrollTop, 1724);
    // 대상이 보이는 영역 안(머리 = 칸 위 + 12)
    assert.equal(d.el.getBoundingClientRect().top - 270, 12);
    d.listeners.get("wheel")!();
    assert.equal(d.ros.length, 0, "사용자가 굴리면 지켜보기를 그만둔다");
    d.grow(100);
    assert.equal(d.pane.scrollTop, 1724);
    stop();
  } finally {
    d.restore();
  }
});

test("멈춤 함수 — 효과 정리(다른 항목으로 이동·창 닫기)에서 부르면 더 맞추지 않는다", () => {
  const d = fakeDom();
  try {
    const stop = settleScrollTo(d.pane as unknown as HTMLElement, d.el as unknown as HTMLElement);
    d.flushFrames();
    stop();
    assert.equal(d.listeners.size, 0);
    d.grow(200);
    assert.equal(d.pane.scrollTop, 1309);
  } finally {
    d.restore();
  }
});

test("설정 창 — 처음 이동(팔레트)만 기다려 맞추고, 열린 창 안의 설정 검색은 그대로 smooth", () => {
  const src = readFileSync(new URL("../src/components/Settings.tsx", import.meta.url), "utf8");
  assert.match(src, /if \(e\) goTo\(e, true\);/);
  assert.match(src, /jump\.settle \? settleScrollTo\(pane, el\) : null/);
  assert.match(src, /if \(!jump\.settle\) el\.scrollIntoView\(\{ block: "start", behavior: "smooth" \}\)/);
  assert.match(src, /stopSettle\?\.\(\)/);
  // 검색 결과 고르기는 settle 없이
  assert.doesNotMatch(src, /goTo\(h\.entry, true\)/);
});
