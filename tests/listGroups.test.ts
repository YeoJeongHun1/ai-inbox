// 세션 목록 묶음(고정 · 오늘 · 어제 · 지난 7일 · 이전)
import { test } from "node:test";
import assert from "node:assert/strict";
import { groupOf, groupSessions } from "../src/listGroups.ts";

const now = new Date(2026, 9, 1, 15, 0, 0); // 2026-10-01 15:00 (지역 시각)
const at = (y: number, m: number, d: number, h = 12) => new Date(y, m, d, h).toISOString();

test("날짜 경계 — 자정 기준, 고정이 먼저", () => {
  assert.equal(groupOf({ pinned: false, last_at: at(2026, 9, 1, 0) }, now), "today");
  assert.equal(groupOf({ pinned: false, last_at: at(2026, 8, 30, 23) }, now), "yesterday");
  assert.equal(groupOf({ pinned: false, last_at: at(2026, 8, 25, 1) }, now), "week");
  assert.equal(groupOf({ pinned: false, last_at: at(2026, 8, 24, 23) }, now), "older");
  assert.equal(groupOf({ pinned: true, last_at: at(2025, 0, 1) }, now), "pinned");
  assert.equal(groupOf({ pinned: false, last_at: null }, now), "older");
  assert.equal(groupOf({ pinned: false, last_at: "not a date" }, now), "older");
});

test("묶음 순서는 고정 → 오늘 → … 이고, 묶음 안 순서는 들어온 그대로", () => {
  const list = [
    { id: "a", pinned: true, last_at: at(2026, 8, 1) },
    { id: "b", pinned: false, last_at: at(2026, 9, 1, 14) },
    { id: "c", pinned: false, last_at: at(2026, 8, 20) },
    { id: "d", pinned: false, last_at: at(2026, 9, 1, 9) },
    { id: "e", pinned: false, last_at: at(2026, 8, 30) },
  ];
  const g = groupSessions(list, now);
  assert.deepEqual(
    g.map((x) => [x.key, x.items.map((i) => i.id).join("")]),
    [
      ["pinned", "a"],
      ["today", "bd"],
      ["yesterday", "e"],
      ["older", "c"],
    ],
  );
  assert.deepEqual(groupSessions([], now), []);
});

// 서머타임이 끝나는 날은 25시간, 시작하는 날은 23시간이다 — 24시간을 빼서 경계를 잡으면 "어제"가 "지난 7일"로 샜다
test("날짜 경계는 달력 일 단위 — 서머타임 전환일에도", () => {
  const was = process.env.TZ;
  process.env.TZ = "America/New_York";
  try {
    const iso = (y: number, m: number, d: number, h: number, min = 0) => new Date(y, m, d, h, min).toISOString();
    // 시간대가 정말 바뀌었는지(바뀌지 않으면 이 시험은 아무것도 재지 않는다)
    assert.equal(new Date(2026, 10, 2, 9).getTimezoneOffset(), 300);
    // 2026-11-01(일) 02:00 에 서머타임 끝 → 11-02 의 "어제"는 25시간짜리
    const nov2 = new Date(2026, 10, 2, 9, 0);
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 10, 1, 0, 30) }, nov2), "yesterday");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 10, 1, 23, 30) }, nov2), "yesterday");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 9, 31, 23, 30) }, nov2), "week");
    // 6일 전 자정 무렵이 전환일에 걸쳐도 "지난 7일"
    const nov7 = new Date(2026, 10, 7, 9, 0);
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 10, 1, 0, 30) }, nov7), "week");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 9, 31, 23, 30) }, nov7), "older");
    // 2026-03-08(일) 서머타임 시작(23시간)
    const mar9 = new Date(2026, 2, 9, 9, 0);
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 2, 8, 0, 30) }, mar9), "yesterday");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 2, 7, 23, 30) }, mar9), "week");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 2, 3, 0, 30) }, mar9), "week");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 2, 2, 23, 30) }, mar9), "older");
    assert.equal(groupOf({ pinned: false, last_at: iso(2026, 2, 9, 0, 0) }, mar9), "today");
  } finally {
    if (was === undefined) delete process.env.TZ;
    else process.env.TZ = was;
  }
});
