// 멈춤 단추 화면 규칙 — 멈출 요청 고르기 · 앱에서 멈춘 요청을 "중단됨"으로(완료와 다르게) · 바뀌지 않은 요청은 같은 객체
import { test } from "node:test";
import assert from "node:assert/strict";
import type { Status } from "../src/api";
import { applyStops, stopTarget, stoppedAt } from "../src/turnStop.ts";

const t = (id: number, status: Status) => ({ id, status, response_text: `답 ${id}` });

test("멈출 요청 = 맨 뒤의 진행 중(일함·백그라운드·허용 대기) 요청", () => {
  assert.equal(stopTarget([t(1, "done"), t(2, "running")]), 2);
  assert.equal(stopTarget([t(1, "running"), t(2, "done")]), 1, "뒤가 끝났으면 앞의 진행 중");
  assert.equal(stopTarget([t(1, "waiting")]), 1);
  assert.equal(stopTarget([t(1, "background")]), 1);
  assert.equal(stopTarget([t(1, "done"), t(2, "interrupted"), t(3, "stopped")]), null, "진행 중이 없으면 단추를 숨긴다");
  assert.equal(stopTarget([]), null);
});

test("표식이 있는 요청은 '완료'로 닫혀도 중단됨으로 — 시각을 붙인다", () => {
  const list = [t(1, "done"), t(2, "done"), t(3, "running")];
  const out = applyStops(list, [{ turn_id: 2, at: "2026-11-09T01:00:00Z" }]);
  assert.equal(out[1].status, "interrupted");
  assert.equal(stoppedAt(out[1]), "2026-11-09T01:00:00Z");
  assert.equal(out[0], list[0], "표식 없는 요청은 같은 객체(memo 카드가 다시 그려지지 않게)");
  assert.equal(out[2], list[2]);
  assert.equal(list[1].status, "done", "원래 목록은 바꾸지 않는다");
});

test("수집이 아직 닫지 않은 진행 중 요청도 표식이 있으면 중단됨(멈춤을 확인한 뒤에만 표식이 남는다)", () => {
  const out = applyStops([t(5, "running")], [{ turn_id: 5, at: "x" }]);
  assert.equal(out[0].status, "interrupted");
});

test("이미 중단(Esc 로 기록에 남음)이면 그대로 · 표식이 없으면 목록 그대로", () => {
  const list = [t(1, "interrupted")];
  assert.equal(applyStops(list, [{ turn_id: 1, at: "x" }]), list);
  assert.equal(applyStops(list, []), list);
  assert.equal(stoppedAt(list[0]), undefined);
});
