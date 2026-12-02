// 메인 창 보이기 시점 — 두 프레임 뒤 한 번 · 취소되면 알리지 않음 · 프로세스당 한 번 · 실패를 삼킴
import { test } from "node:test";
import assert from "node:assert/strict";
import { announceMainReady, hiddenSafeFrame, onFirstPaint } from "../src/mainReady.ts";

function frames() {
  const q: Array<() => void> = [];
  return { frame: (cb: () => void) => q.push(cb), step: () => q.splice(0).forEach((f) => f()) };
}

test("두 프레임을 기다린 뒤에 알린다(칠하기 전엔 알리지 않음)", () => {
  const f = frames();
  let n = 0;
  onFirstPaint(() => n++, f.frame);
  assert.equal(n, 0);
  f.step();
  assert.equal(n, 0, "한 프레임 뒤에는 아직");
  f.step();
  assert.equal(n, 1, "두 프레임 뒤에 한 번");
  f.step();
  assert.equal(n, 1);
});

test("효과가 정리되면(StrictMode 첫 실행) 그 예약은 알리지 않는다", () => {
  const f = frames();
  let n = 0;
  const stop = onFirstPaint(() => n++, f.frame);
  stop();
  onFirstPaint(() => n++, f.frame);
  f.step();
  f.step();
  assert.equal(n, 1, "살아 있는 두 번째 예약만");
});

test("main_ready 는 프로세스당 한 번 · 실패해도 던지지 않는다", async () => {
  const calls: string[] = [];
  const inv = (cmd: string) => {
    calls.push(cmd);
    return Promise.reject(new Error("no ipc"));
  };
  announceMainReady(inv);
  announceMainReady(inv);
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(calls, ["main_ready"]);
});

test("숨긴 창에서 프레임이 멈춰도 타이머로 진행 · 둘 다 와도 한 번", () => {
  const timers: Array<() => void> = [];
  const rafs: Array<() => void> = [];
  const frame = hiddenSafeFrame((cb) => rafs.push(cb), (cb) => timers.push(cb));
  let n = 0;
  onFirstPaint(() => n++, frame);
  timers.splice(0).forEach((f) => f()); // 프레임 없이 타이머만
  timers.splice(0).forEach((f) => f());
  assert.equal(n, 1, "rAF 가 한 번도 안 와도 알린다");
  rafs.splice(0).forEach((f) => f());
  rafs.splice(0).forEach((f) => f());
  assert.equal(n, 1, "늦게 온 프레임은 다시 알리지 않는다");
});
