// 하위 에이전트 화면 SSR 렌더(+ 입력칸 칩) — 요청 카드 하위 줄(실행·대기·중단·상태 모름·50개 넘음) · 입력칸 위 알약 · 승인 카드 요청자 줄
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let M: Record<string, any> = {};

before(async () => {
  vite = await createServer({
    root: ROOT,
    configFile: false,
    logLevel: "silent",
    appType: "custom",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    esbuild: { jsx: "automatic" },
  });
  M = {
    ...(await vite.ssrLoadModule("/src/components/SubagentRows.tsx")),
    ...(await vite.ssrLoadModule("/src/components/SubagentPill.tsx")),
    ...(await vite.ssrLoadModule("/src/components/AgentRequester.tsx")),
    ...(await vite.ssrLoadModule("/src/components/CtlChips.tsx")),
  };
});
after(async () => {
  await vite?.close();
});

const NOW = Date.parse("2026-11-09T05:00:00Z");
const dur = (ms: number) => `${Math.round(ms / 1000)}초`;
const sub = (o: Record<string, unknown> = {}) => ({
  agent_type: "research",
  description: "조사",
  background: true,
  started_at: "2026-11-09T04:00:00Z",
  ended_at: null,
  duration_ms: null,
  ...o,
});

test("요청 카드 하위 줄 — 상태 글자표·머리·결과 한 줄·대기 표시", () => {
  const html = render(
    h(M.SubagentRows, {
      subs: [
        sub({ status: "running", agent_key: "a1" }),
        sub({ status: "running", agent_key: "a2", description: "저장" }),
        sub({ status: "completed", duration_ms: 3000, tokens: 22800, result: "README 를 요약했습니다" }),
        sub({ status: "stopped" }),
      ],
      turnEndedAt: null,
      waitingKeys: new Set(["a2"]),
      dur,
      now: NOW,
    }),
  );
  assert.match(html, /하위 에이전트 4 · 실행 1 · 대기 1 · 끝 1 · 중단 1/);
  assert.match(html, /class="sub-glyph g-waiting"[^>]*>대기</);
  assert.match(html, /class="sub-glyph g-stopped"[^>]*>중단</);
  assert.match(html, /23k 토큰/);
  assert.match(html, /README 를 요약했습니다/);
  assert.equal(render(h(M.SubagentRows, { subs: [], turnEndedAt: null, dur, now: NOW })), "", "하위가 없으면 그리지 않는다");
  assert.match(render(h(M.SubagentRows, { subs: [sub({ status: "completed" })], turnEndedAt: null, dur, followups: 2, now: NOW })), /후속 정리 2회/);
  assert.doesNotMatch(html, /후속 정리/, "없으면 보이지 않는다");
});

test("요청 카드 하위 줄 — 하루 넘게 소식 없는 옛 줄은 상태 모름 · 50개 넘으면 접기", () => {
  const html = render(h(M.SubagentRows, { subs: [sub()], turnEndedAt: "2026-11-07T00:00:00Z", dur, now: NOW }));
  assert.match(html, /g-unknown[^>]*>모름</);
  assert.doesNotMatch(html, /진행 중/);
  const many = Array.from({ length: 53 }, (_, i) => sub({ status: "completed", description: `일 ${i}` }));
  const big = render(h(M.SubagentRows, { subs: many, turnEndedAt: null, dur, now: NOW }));
  assert.equal((big.match(/<li /g) ?? []).length, 50);
  assert.match(big, /3개 더/);
});

test("입력칸 위 알약 — 실행·승인 대기 · 끝나면 오늘 수 · 0이면 숨김", () => {
  const today = new Date(NOW).toISOString();
  const turns = [{ prompt_at: today, ended_at: null, subagent_count: 2, subs_live: 2 }];
  const prompts = [{ state: "waiting", agent_id: "a1" }, { state: "waiting", agent_id: null }, { state: "answered", agent_id: "a3" }];
  const html = render(h(M.SubagentPill, { turns, prompts, now: NOW }));
  assert.match(html, /role="status"/);
  assert.match(html, /하위 2개 실행 중 · 1개 승인 대기/);
  assert.match(html, /sub-pill waiting/);
  const done = render(h(M.SubagentPill, { turns: [{ prompt_at: today, ended_at: today, subagent_count: 2, subs_live: 0 }], prompts: [], now: NOW }));
  assert.match(done, /하위 에이전트 2개/);
  assert.doesNotMatch(done, /sub-dot/, "끝났으면 점 없음");
  assert.equal(render(h(M.SubagentPill, { turns: [], prompts: [], now: NOW })), "");
});

test("승인 카드 요청자 줄 — 있을 때만", () => {
  const html = render(h(M.AgentRequester, { agent: { desc: "hello.py 요약 후 저장", depth: 1, shape: "background", turn_seq: 3, turn_at: null } }));
  assert.match(html, /<dt>요청한 하위<\/dt>/);
  assert.match(html, /「hello.py 요약 후 저장」 · 깊이 1 · 백그라운드 · #3 요청에서 띄움/);
  assert.equal(render(h(M.AgentRequester, { agent: null })), "");
});

test("입력칸 칩(가5) — 바로 넣을 길이 없으면 '다음 실행부터' · 지금 적용을 내지 않는다 · 보기가 없으면 숨김", () => {
  const fv = (current: string, o: Record<string, unknown> = {}) => ({ current, set: null, when: "next_start", note: "", options: [], free: false, ...o });
  const view = (o: Record<string, unknown>) => ({
    sid: "s", agent: "claude", name: "n", place: "terminal", dialog: null, copy_risk: false, updated_at: null, updated_by: null,
    mode: fv("default"), model: fv("opus", { set: "sonnet", in_effect: false }), effort: fv("high"), ...o,
  });
  const off = render(h(M.CtlChips, { view: view({ live: false }), onOpen: () => {} }));
  assert.match(off, /다음 실행부터/);
  assert.doesNotMatch(off, /지금 적용/);
  assert.match(off, /opus → sonnet/);
  assert.match(off, /class="ctl-chip waiting"/);
  const on = render(h(M.CtlChips, { view: view({ live: true, model: fv("opus") }), onOpen: () => {} }));
  assert.match(on, /지금 적용/);
  assert.equal(render(h(M.CtlChips, { view: null, onOpen: () => {} })), "");
});
