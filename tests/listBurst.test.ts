// 목록 다시 받기 묶기 — 첫 신호 즉시 · 창 안 신호는 합쳐 창 끝에 한 번 · 마지막 신호 뒤 한 번 보장(src/listBurst.ts) + App 에 붙은 자리
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { listBurst, type Timers } from "../src/listBurst.ts";

/** 가짜 시계 — advance 로 시간을 밀면 그 사이 만기된 타이머를 순서대로 부른다 */
function clock() {
  let now = 0;
  let seq = 0;
  const due = new Map<number, { at: number; fn: () => void }>();
  const timers: Timers = {
    set: (fn, ms) => {
      due.set(++seq, { at: now + ms, fn });
      return seq;
    },
    clear: (id) => void due.delete(id),
  };
  const advance = (ms: number) => {
    const end = now + ms;
    for (;;) {
      const next = [...due.entries()].filter(([, d]) => d.at <= end).sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0];
      if (!next) break;
      due.delete(next[0]);
      now = next[1].at;
      next[1].fn();
    }
    now = end;
  };
  return { timers, advance, now: () => now, pending: () => due.size };
}

function rig(gap = 250) {
  const c = clock();
  const calls: number[] = [];
  const b = listBurst(() => calls.push(c.now()), gap, c.timers);
  return { ...c, calls, b };
}

test("첫 신호는 기다리지 않고 바로 부른다", () => {
  const r = rig();
  r.b.fire();
  assert.deepEqual(r.calls, [0]);
});

test("창 안의 연속 신호는 합쳐 창 끝에 한 번 — 앞 1 + 뒤 1", () => {
  const r = rig();
  r.b.fire(); // 0ms 즉시
  r.advance(30);
  r.b.fire();
  r.advance(30);
  r.b.fire();
  r.advance(100);
  r.b.fire(); // 160ms
  assert.deepEqual(r.calls, [0], "창 안에서는 더 부르지 않는다");
  r.advance(500);
  assert.deepEqual(r.calls, [0, 250], "창 끝(250ms)에 한 번만");
});

test("마지막 신호 뒤에는 늘 한 번 부른다 — 창 끝 바로 앞 신호도 빠지지 않는다", () => {
  const r = rig();
  r.b.fire();
  r.advance(249);
  r.b.fire();
  r.advance(1);
  assert.deepEqual(r.calls, [0, 250]);
  // 뒤 호출 뒤에 새 창이 열려 있다 — 그 안의 신호도 그 창 끝에서 받는다
  r.advance(100);
  r.b.fire();
  r.advance(1000);
  assert.deepEqual(r.calls, [0, 250, 500]);
});

test("창 안에 신호가 더 없으면 뒤 호출을 하지 않는다 — 신호 하나에 호출 하나", () => {
  const r = rig();
  r.b.fire();
  r.advance(1000);
  assert.deepEqual(r.calls, [0]);
  assert.equal(r.pending(), 0, "창이 닫히면 남은 타이머가 없다");
});

test("조용해진 뒤의 신호는 다시 바로 부른다", () => {
  const r = rig();
  r.b.fire();
  r.advance(1000);
  r.b.fire();
  assert.deepEqual(r.calls, [0, 1000]);
});

test("간격보다 촘촘한 신호가 이어져도 창을 다시 미루지 않는다 — 창마다 한 번씩 따라온다", () => {
  const r = rig();
  for (let i = 0; i < 20; i++) {
    r.b.fire(); // 100ms 마다 2초 동안
    r.advance(100);
  }
  r.advance(1000);
  // 0 즉시, 그 뒤 250ms 창 끝마다 · 마지막 신호(1900ms) 뒤 한 번
  assert.deepEqual(r.calls, [0, 250, 500, 750, 1000, 1250, 1500, 1750, 2000]);
});

test("cancel 은 남은 창과 뒤 호출을 버린다", () => {
  const r = rig();
  r.b.fire();
  r.b.fire();
  r.b.cancel();
  r.advance(1000);
  assert.deepEqual(r.calls, [0]);
  assert.equal(r.pending(), 0);
  r.b.fire();
  assert.deepEqual(r.calls, [0, 1000], "취소 뒤 첫 신호는 다시 즉시");
});

test("App — inbox-changed 는 목록을 묶기로 받고, 늦게 끝난 옛 목록이 새 목록을 덮지 않는다", () => {
  const src = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");
  const at = src.indexOf('listen<ChangedPayload>("inbox-changed"');
  assert.ok(at > 0);
  const body = src.slice(at, src.indexOf("});", at));
  assert.match(body, /changedList\.fire\(\)/);
  assert.doesNotMatch(body, /setTimeout\(loadList/, "고정 250ms 미루기로 돌아가지 않는다");
  assert.match(src, /listBurst\(\(\) => void loadListRef\.current\(\), 250/);
  assert.match(src, /const seq = \+\+listSeq\.current;[\s\S]{0,200}if \(seq !== listSeq\.current\) return;/);
});
