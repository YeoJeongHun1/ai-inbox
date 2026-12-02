// 값 비교(src/same.ts) — 폴링·재조회 결과가 그대로면 상태를 바꾸지 않는다
// 1) sameJson 은 JSON.stringify 비교와 같은 판정(무작위 값 · 한 칸 바꾸기)
// 2) keepIfSame — 같으면 앞의 객체 · 다르면 새 값 · null 상태에도
// 3) 폴링 흉내: 같은 값을 거듭 받아도 상태는 한 번만 바뀐다(= 한 번만 다시 그린다)
// 4) keepSameItems / keepSameTurns — 그대로인 항목은 앞의 객체 · 전부 그대로면 앞의 배열 · 옛 keepSame(전문 JSON 비교)과 같은 결과
import { test } from "node:test";
import assert from "node:assert/strict";
import { keepIfSame, keepSameItems, keepSameTurns, sameJson, sameTurn } from "../src/same.ts";

/** 결정적 난수(시험이 매번 같은 값을 쓴다) */
function rng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

function randomJson(r: () => number, depth = 0): unknown {
  const k = Math.floor(r() * (depth > 3 ? 4 : 6));
  switch (k) {
    case 0:
      return null;
    case 1:
      return r() < 0.5;
    case 2:
      return Math.floor(r() * 1000) - 500;
    case 3:
      return "글".repeat(Math.floor(r() * 3)) + String(Math.floor(r() * 50));
    case 4: {
      const n = Math.floor(r() * 4);
      return Array.from({ length: n }, () => randomJson(r, depth + 1));
    }
    default: {
      const o: Record<string, unknown> = {};
      const n = Math.floor(r() * 5);
      for (let i = 0; i < n; i++) o[`k${Math.floor(r() * 8)}`] = randomJson(r, depth + 1);
      return o;
    }
  }
}

/** 값 안의 잎 하나를 바꾼다(바꿀 곳이 없으면 그대로) */
function mutate(v: unknown, r: () => number): unknown {
  if (Array.isArray(v)) {
    if (!v.length || r() < 0.2) return [...v, 1];
    const i = Math.floor(r() * v.length);
    const c = [...v];
    c[i] = mutate(c[i], r);
    return c;
  }
  if (v && typeof v === "object") {
    const keys = Object.keys(v);
    if (!keys.length || r() < 0.2) return { ...(v as object), extra: 1 };
    const k = keys[Math.floor(r() * keys.length)];
    return { ...(v as object), [k]: mutate((v as Record<string, unknown>)[k], r) };
  }
  if (typeof v === "number") return v + 1;
  if (typeof v === "string") return v + "x";
  if (typeof v === "boolean") return !v;
  return 0;
}

test("sameJson = JSON.stringify 비교 (같은 값 · 한 칸 바꾼 값 2,000쌍)", () => {
  const r = rng(7);
  for (let i = 0; i < 1000; i++) {
    const a = randomJson(r);
    const copy = JSON.parse(JSON.stringify(a));
    assert.equal(sameJson(a, copy), true, `같은 값 #${i}`);
    const b = mutate(copy, r);
    assert.equal(sameJson(a, b), JSON.stringify(a) === JSON.stringify(b), `바꾼 값 #${i}`);
  }
});

test("sameJson — 경계", () => {
  assert.equal(sameJson({ a: 1, b: undefined }, { a: 1 }), true, "undefined 키는 없는 키");
  assert.equal(sameJson({ a: 1 }, { a: 1, b: undefined }), true);
  assert.equal(sameJson({ a: undefined }, { b: undefined }), true);
  assert.equal(sameJson([], {}), false, "배열과 객체");
  assert.equal(sameJson(null, {}), false);
  assert.equal(sameJson(0, "0"), false);
  assert.equal(sameJson({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }), true);
  assert.equal(sameJson({ a: [1, { b: 2 }] }, { a: [1, { b: 3 }] }), false);
  assert.equal(sameJson({ a: null }, { a: undefined }), false, "null 과 없는 칸은 다르다(JSON 과 같다)");
});

test("keepIfSame — 같으면 앞의 객체 · 다르면 새 값 · null 상태", () => {
  const prev = { devices: 1, online: 0 };
  assert.equal(keepIfSame({ devices: 1, online: 0 })(prev), prev);
  const next = { devices: 1, online: 1 };
  assert.equal(keepIfSame(next)(prev), next);
  assert.equal(keepIfSame(next)(null), next);
  assert.equal(keepIfSame<null>(null)(null), null);
});

/** React 상태 흉내 — 같은 객체면 다시 그리지 않는다(Object.is) */
function fakeState<T>(init: T) {
  let state = init;
  let renders = 0;
  return {
    set(u: T | ((p: T) => T)) {
      const n = typeof u === "function" ? (u as (p: T) => T)(state) : u;
      if (!Object.is(n, state)) {
        state = n;
        renders++;
      }
    },
    get: () => state,
    renders: () => renders,
  };
}

test("폴링 흉내 — 같은 값을 12번(1분) 받아도 한 번만 바뀐다 · 값이 바뀌면 그때 한 번 더", () => {
  const phone = fakeState<{ devices: number; online: number } | null>(null);
  for (let i = 0; i < 12; i++) phone.set(keepIfSame({ devices: 1, online: 0 }));
  assert.equal(phone.renders(), 1);
  phone.set(keepIfSame({ devices: 1, online: 1 }));
  assert.equal(phone.renders(), 2);
  // 비교 없이 새 객체를 넣던 옛 방식은 매번 바뀐다
  const old = fakeState<{ devices: number; online: number } | null>(null);
  for (let i = 0; i < 12; i++) old.set({ devices: 1, online: 0 });
  assert.equal(old.renders(), 12);
});

test("폴링 흉내 — 목록(훅 요청·이미지 작업 등)도 같으면 그대로", () => {
  const list = fakeState<{ id: string; state: string }[]>([]);
  const fetch = () => [
    { id: "a", state: "pending" },
    { id: "b", state: "done" },
  ];
  for (let i = 0; i < 6; i++) list.set(keepIfSame(fetch()));
  assert.equal(list.renders(), 1);
});

test("keepSameItems — 그대로인 항목은 앞의 객체 · 전부 그대로면 앞의 배열", () => {
  const prev = [
    { id: "s1", name: "가", unread: 0 },
    { id: "s2", name: "나", unread: 1 },
    { id: "s3", name: "다", unread: 0 },
  ];
  const same = keepSameItems(prev, JSON.parse(JSON.stringify(prev)), (s: { id: string }) => s.id);
  assert.equal(same, prev, "전부 그대로");

  const next = JSON.parse(JSON.stringify(prev));
  next[1].unread = 0;
  const out = keepSameItems(prev, next, (s: { id: string }) => s.id);
  assert.notEqual(out, prev);
  assert.equal(out[0], prev[0]);
  assert.equal(out[1], next[1], "바뀐 항목은 새 객체");
  assert.equal(out[2], prev[2]);

  const moved = JSON.parse(JSON.stringify([prev[2], prev[0], prev[1]]));
  const out2 = keepSameItems(prev, moved, (s: { id: string }) => s.id);
  assert.notEqual(out2, prev, "순서가 바뀌면 새 배열");
  assert.deepEqual(
    out2.map((x) => prev.indexOf(x)),
    [2, 0, 1],
    "항목은 앞의 객체",
  );

  const fewer = keepSameItems(prev, JSON.parse(JSON.stringify(prev.slice(0, 2))), (s: { id: string }) => s.id);
  assert.notEqual(fewer, prev);
  assert.equal(fewer[0], prev[0]);

  const fresh = [{ id: "x", name: "라", unread: 0 }];
  assert.equal(keepSameItems([], fresh, (s: { id: string }) => s.id), fresh, "앞이 비었으면 새 배열 그대로");
});

/** 옛 ChatView keepSame(전문 JSON 비교) — 바꾼 판정과 결과를 맞대 본다 */
function oldKeepSame<T extends { id: number }>(prev: T[], next: T[]): T[] {
  if (!prev.length) return next;
  const old = new Map(prev.map((t) => [t.id, t]));
  let same = prev.length === next.length;
  const out = next.map((t, i) => {
    const o = old.get(t.id);
    if (o && JSON.stringify(o) === JSON.stringify(t)) {
      if (prev[i] !== o) same = false;
      return o;
    }
    same = false;
    return t;
  });
  return same ? prev : out;
}

function turn(id: number, over: Record<string, unknown> = {}) {
  return {
    id,
    seq: id,
    prompt_at: "2026-11-09T01:00:00Z",
    prompt_text: `요청 ${id}`,
    response_text: `응답 ${id} `.repeat(50),
    status: "done",
    needs_input: false,
    ended_at: "2026-11-09T01:01:00Z",
    last_activity_at: "2026-11-09T01:01:00Z",
    read_at: null as string | null,
    starred: false,
    output_tokens: 100,
    atts: [] as string[],
    tags: [] as { id: number; state: string }[],
    digest: null as unknown,
    last_step: ["Edit", "src/a.ts", null] as [string, string | null, string | null],
    ...over,
  };
}

test("sameTurn — 활동 시각을 바꾸지 않는 사용자 상태 변화도 다르다고 본다", () => {
  const a = turn(1);
  const cases: [string, Record<string, unknown>][] = [
    ["읽음", { read_at: "2026-11-09T02:00:00Z" }],
    ["별표", { starred: true }],
    ["태그", { tags: [{ id: 3, state: "manual" }] }],
    ["모델 요약", { digest: { text: "요약" } }],
    ["같은 길이의 다른 응답", { response_text: a.response_text.replace("응답", "결과") }],
    ["진행 상태", { status: "running" }],
    ["마지막 단계", { last_step: ["Bash", "ls", null] }],
    ["첨부", { atts: ["abc"] }],
  ];
  for (const [what, over] of cases) {
    const b = turn(1, over);
    assert.equal(sameTurn(a, b), false, what);
    assert.equal(sameTurn(a, b), JSON.stringify(a) === JSON.stringify(b), `${what} — JSON 비교와 같다`);
  }
  assert.equal(sameTurn(a, turn(1)), true, "내용이 같으면 같다");
});

test("keepSameTurns = 옛 keepSame (무작위 갱신 500회 — 결과 배열·항목의 정체가 같다)", () => {
  const r = rng(11);
  let prevNew = Array.from({ length: 20 }, (_, i) => turn(i + 1));
  let prevOld = prevNew;
  for (let round = 0; round < 500; round++) {
    // 서버가 새로 준 목록(새 객체) — 일부만 바뀐다 · 가끔 새 요청이 붙거나 앞이 빠진다
    let next = JSON.parse(JSON.stringify(prevNew)) as ReturnType<typeof turn>[];
    const pick = Math.floor(r() * 4);
    if (pick === 0) {
      const i = Math.floor(r() * next.length);
      next[i] = { ...next[i], read_at: r() < 0.5 ? null : `2026-11-09T0${Math.floor(r() * 9)}:00:00Z` };
    } else if (pick === 1) {
      const i = next.length - 1;
      next[i] = { ...next[i], response_text: next[i].response_text + "더", last_activity_at: `t${round}` };
    } else if (pick === 2 && r() < 0.5) {
      next = [...next.slice(1), turn(1000 + round)];
    }
    const a = keepSameTurns(prevNew, next);
    const b = oldKeepSame(prevOld, JSON.parse(JSON.stringify(next)));
    assert.equal(a === prevNew, b === prevOld, `#${round} 배열 그대로 여부`);
    assert.deepEqual(
      a.map((t) => prevNew.indexOf(t)),
      b.map((t) => prevOld.indexOf(t)),
      `#${round} 다시 쓴 항목 자리`,
    );
    assert.equal(JSON.stringify(a), JSON.stringify(b), `#${round} 내용`);
    prevNew = a;
    prevOld = b;
  }
});
