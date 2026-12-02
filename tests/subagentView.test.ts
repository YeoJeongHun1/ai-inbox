// 하위 에이전트 화면 규칙 — 상태 글자표 · 상태 모름 · 줄 글 · 묶음 머리 · 입력칸 위 알약 · 승인 카드 요청자 줄
import { test } from "node:test";
import assert from "node:assert/strict";
import type { SubRow } from "../src/api";
import { requesterLine, shortTokens, subHeader, subPill, subRowText, subState, SUB_STALE_MS } from "../src/subagentView.ts";

const row = (o: Partial<SubRow> = {}): SubRow => ({
  agent_type: "research",
  description: "깃허브 조사",
  background: true,
  started_at: "2026-11-09T01:00:00Z",
  ended_at: null,
  duration_ms: null,
  ...o,
});
const NOW = Date.parse("2026-11-09T05:00:00Z");
const dur = (ms: number) => `${Math.round(ms / 1000)}초`;

test("하위 줄 상태 — 수집 상태 그대로 · 옛 줄은 끝 시각으로 · 오래된 진행 중은 상태 모름 · 승인 대기", () => {
  assert.equal(subState(row({ status: "running" }), null, NOW), "running");
  assert.equal(subState(row({ status: "completed" }), null, NOW), "completed");
  assert.equal(subState(row({ status: "stopped" }), null, NOW), "stopped");
  assert.equal(subState(row({ status: "failed" }), null, NOW), "failed");
  assert.equal(subState(row({ status: "unknown" }), null, NOW), "unknown");
  assert.equal(subState(row({ status: "이상한값" }), null, NOW), "unknown");
  // 옛 줄(상태 칸 없음)
  assert.equal(subState(row({ ended_at: "2026-11-09T01:05:00Z" }), null, NOW), "completed");
  assert.equal(subState(row(), "2026-11-09T04:00:00Z", NOW), "running", "부모가 끝난 지 얼마 안 됐으면 진행 중");
  assert.equal(subState(row(), new Date(NOW - SUB_STALE_MS - 1).toISOString(), NOW), "unknown", "하루 넘게 소식 없으면 상태 모름(진행 중 고착 없음)");
  assert.equal(subState(row({ status: "running" }), new Date(NOW - SUB_STALE_MS - 1).toISOString(), NOW), "unknown");
  assert.equal(subState(row({ status: "running", agent_key: "a1" }), null, NOW, new Set(["a1"])), "waiting");
  assert.equal(subState(row({ status: "completed", agent_key: "a1" }), null, NOW, new Set(["a2"])), "completed");
});

test("하위 줄 글 · 묶음 머리 · 토큰 짧게", () => {
  assert.equal(subRowText(row({ status: "completed", duration_ms: 3000, tokens: 22800 }), "completed", dur), "research · 깃허브 조사 · 3초 · 23k 토큰 · 백그라운드");
  assert.equal(subRowText(row({ background: false }), "running", dur), "research · 깃허브 조사 · 진행 중");
  assert.equal(subRowText(row({ description: "줄\n바꿈" }), "unknown", dur), "research · 줄 바꿈 · 백그라운드", "모름이면 진행 중이라 쓰지 않는다");
  assert.equal(subHeader(["running", "waiting", "completed", "completed", "stopped"]), "하위 에이전트 5 · 실행 1 · 대기 1 · 끝 2 · 중단 1");
  assert.equal(subHeader([]), "하위 에이전트 0");
  assert.deepEqual([shortTokens(980), shortTokens(1200), shortTokens(22800), shortTokens(1_250_000)], ["980", "1.2k", "23k", "1.3M"]);
});

test("입력칸 위 알약 — 실행·대기 · 오늘 띄운 수 · 0이면 숨김 · 소식 끊긴 실행 중은 세지 않음", () => {
  const today = new Date(NOW).toISOString();
  const t = (o: { subs_live?: number; subagent_count?: number; ended_at?: string | null; prompt_at?: string }) => ({
    prompt_at: today,
    ended_at: null,
    subagent_count: 0,
    ...o,
  });
  assert.equal(subPill([t({ subs_live: 2, subagent_count: 2 })], 1, NOW), "하위 2개 실행 중 · 1개 승인 대기");
  assert.equal(subPill([t({ subs_live: 1, subagent_count: 1 })], 0, NOW), "하위 1개 실행 중");
  assert.equal(subPill([t({ subagent_count: 1 })], 1, NOW), "하위 1개 승인 대기");
  assert.equal(subPill([t({ subagent_count: 3 }), t({ subagent_count: 1 })], 0, NOW), "하위 에이전트 4개", "끝났으면 오늘 띄운 수");
  assert.equal(subPill([t({ subagent_count: 3, prompt_at: "2026-11-01T01:00:00Z" })], 0, NOW), null, "오늘 것이 아니면 숨김");
  assert.equal(subPill([t({})], 0, NOW), null);
  assert.equal(subPill([t({ subs_live: 1, subagent_count: 1, ended_at: new Date(NOW - SUB_STALE_MS - 1).toISOString(), prompt_at: "2026-11-01T00:00:00Z" })], 0, NOW), null);
});

test("승인 카드 요청자 줄 — 설명 · 깊이 · 백그라운드 · 띄운 요청", () => {
  assert.equal(
    requesterLine({ desc: "hello.py 요약 후 저장", depth: 1, shape: "background", turn_seq: 3, turn_at: "x" }),
    "「hello.py 요약 후 저장」 · 깊이 1 · 백그라운드 · #3 요청에서 띄움",
  );
  assert.equal(requesterLine({ desc: null, depth: 2, shape: "foreground", turn_seq: null, turn_at: null }), "깊이 2(하위가 띄움) · 포그라운드");
  assert.equal(requesterLine({ desc: null, depth: null, shape: null, turn_seq: null, turn_at: null }), null);
  assert.equal(requesterLine(undefined), null);
});
