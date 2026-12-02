// 조용히 넘기는 실패의 디버그 기록(src/quiet.ts) — `.catch(() => {})` 를 대신한다
// 1) 실패를 삼키고 undefined 로 끝난다(화면 동작 그대로)
// 2) 개발 도구 콘솔(debug)에 한 줄 · 같은 곳의 같은 오류는 한 번만 · 오류가 바뀌면 다시
// 3) 남기는 줄은 길면 자른다
import { test } from "node:test";
import assert from "node:assert/strict";
import { quiet, quietLine } from "../src/quiet.ts";

function capture<T>(fn: () => T): { out: string[]; ret: T } {
  const out: string[] = [];
  const orig = console.debug;
  console.debug = (...a: unknown[]) => void out.push(a.map(String).join(" "));
  try {
    return { out, ret: fn() };
  } finally {
    console.debug = orig;
  }
}

test("실패를 삼키고 undefined 로 끝난다 — .catch(() => {}) 와 같다", async () => {
  const { ret } = capture(() => Promise.reject(new Error("x")).catch(quiet("시험-삼킴")));
  assert.equal(await ret, undefined);
});

test("같은 곳의 같은 오류는 한 번만 · 오류가 바뀌면 다시 · 곳이 다르면 따로", () => {
  const { out } = capture(() => {
    const q = quiet("시험-폴링");
    q("relay off");
    q("relay off");
    q("relay off");
    q(new Error("timeout"));
    quiet("시험-다른 곳")("relay off");
  });
  assert.deepEqual(out, ["[무시한 실패] 시험-폴링: relay off", "[무시한 실패] 시험-폴링: Error: timeout", "[무시한 실패] 시험-다른 곳: relay off"]);
});

test("남기는 줄은 300자에서 자른다", () => {
  const s = quietLine("가".repeat(400));
  assert.equal(s.length, 301);
  assert.ok(s.endsWith("…"));
  assert.equal(quietLine(new TypeError("bad")), "TypeError: bad");
});
