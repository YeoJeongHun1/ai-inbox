// 입력칸 옆 컨텍스트 사용률 — 창 크기 판정 · 마지막 값 고르기 · 재시작 뒤에도(받은 요청 기록만으로) 같은 값
import { test } from "node:test";
import assert from "node:assert/strict";
import { basisLabel, contextView, K200, M1, normModel, windowLabel, windowOf, type CtxTurn } from "../src/contextMeter.ts";

const turn = (context_tokens: number, model: string | null = "claude-opus-5-5", at = "2026-11-09T05:00:00Z"): CtxTurn => ({
  status: "done",
  model,
  context_tokens,
  last_activity_at: at,
  ended_at: null,
  prompt_at: "2026-11-09T04:59:00Z",
});

test("모델 이름 정규화 — 공급자 접두사·날짜 꼬리·[1m]", () => {
  assert.deepEqual(normModel("us.anthropic.claude-opus-4-6-v1:0"), { id: "claude-opus-4-6-v1:0", oneM: false });
  assert.deepEqual(normModel("Claude-Sonnet-4-5[1m]"), { id: "claude-sonnet-4-5", oneM: true });
  assert.deepEqual(normModel(null), { id: "", oneM: false });
});

test("창 크기 — 이름표 · 모르는 모델 · Codex · 본 값이 200k 를 넘으면 1M", () => {
  assert.equal(windowOf("claude-opus-5-5", "claude"), M1);
  assert.equal(windowOf("claude-sonnet-5-5", "claude"), M1);
  assert.equal(windowOf("claude-haiku-5-5", "claude"), M1);
  assert.equal(windowOf("claude-fable-5-1", "claude"), M1);
  assert.equal(windowOf("claude-opus-4-6", "claude"), M1);
  assert.equal(windowOf("claude-haiku-4-5-20251001", "claude"), K200);
  assert.equal(windowOf("claude-opus-4-5-20251101", "claude"), K200);
  assert.equal(windowOf("claude-opus-4-20250514", "claude"), K200);
  assert.equal(windowOf("claude-sonnet-4-5-20250929", "claude"), null, "1M 을 고를 수 있는 모델은 이름만으로 모른다");
  assert.equal(windowOf("claude-sonnet-4-5-20250929", "claude", 350_000), M1, "200k 를 넘은 값을 봤으면 1M");
  assert.equal(windowOf("claude-sonnet-4-5[1m]", "claude"), M1);
  assert.equal(windowOf("<synthetic>", "claude"), null);
  assert.equal(windowOf("some-new-model", "claude"), null);
  assert.equal(windowOf("gpt-6-astra", "codex", 900_000), null, "Codex 는 늘 토큰 수만");
});

test("마지막으로 값이 있는 요청을 쓰고, 그 요청의 시각을 기준으로 보인다", () => {
  const turns = [turn(50_000, "claude-opus-5-5", "2026-11-09T01:00:00Z"), turn(370_000, "claude-opus-5-5", "2026-11-09T02:00:00Z"), turn(0)];
  const v = contextView(turns, "claude")!;
  assert.equal(v.tokens, 370_000, "값이 0 인 맨 뒤 요청(아직 호출 전)은 건너뛴다");
  assert.equal(v.window, M1);
  assert.equal(v.pct, 37);
  assert.equal(v.at, "2026-11-09T02:00:00Z");
  assert.equal(v.level, "ok");
});

test("재시작 뒤에도 같은 값 — DB 에서 다시 받은 요청 목록만으로 정해진다(화면 상태에 의존하지 않음)", () => {
  const fromDb = () => [turn(120_000, "claude-haiku-4-5", "2026-11-08T23:00:00Z")];
  assert.deepEqual(contextView(fromDb(), "claude"), contextView(fromDb(), "claude"));
  const v = contextView(fromDb(), "claude")!;
  assert.equal(v.pct, 60);
  assert.equal(v.at, "2026-11-08T23:00:00Z");
});

test("창을 모르면 퍼센트 없이 토큰 수만 · 값이 하나도 없으면 칩을 그리지 않는다", () => {
  const v = contextView([turn(80_000, "claude-sonnet-4-5")], "claude")!;
  assert.equal(v.window, null);
  assert.equal(v.pct, null);
  assert.equal(contextView([turn(0), turn(0)], "claude"), null);
  assert.equal(contextView([], "claude"), null);
});

test("색 문턱 — 70% warn · 90% high · 100% 를 넘지 않는다", () => {
  assert.equal(contextView([turn(150_000, "claude-haiku-4-5")], "claude")!.level, "warn");
  assert.equal(contextView([turn(185_000, "claude-haiku-4-5")], "claude")!.level, "high");
  assert.equal(contextView([turn(1_200_000)], "claude")!.pct, 100);
});

test("다른 모델의 큰 값은 1M 증거로 쓰지 않는다", () => {
  const v = contextView([turn(400_000, "claude-opus-5-5"), turn(90_000, "claude-sonnet-4-5")], "claude")!;
  assert.equal(v.window, null);
});

test("이름표 — 창 크기와 시각", () => {
  assert.equal(windowLabel(K200), "200k");
  assert.equal(windowLabel(M1), "1M");
  const now = new Date("2026-11-09T12:00:00");
  assert.match(basisLabel(new Date("2026-11-09T09:05:00").toISOString(), now), /^09:05$/);
  assert.match(basisLabel(new Date("2020-03-02T14:05:00").toISOString(), now), /^3\/2 14:05$/);
  assert.equal(basisLabel("not a date", now), "");
});
