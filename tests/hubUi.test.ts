// 작업 도구 화면 SSR 렌더 — 컨텍스트 칩 · 단축키 시트 · 멈춤 단추 · 진단 복사 단추(실제 컴포넌트를 Vite SSR 로 읽는다 · `npm test`)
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
    ...(await vite.ssrLoadModule("/src/components/ContextMeter.tsx")),
    ...(await vite.ssrLoadModule("/src/components/ShortcutSheet.tsx")),
    ...(await vite.ssrLoadModule("/src/components/StopButton.tsx")),
    ...(await vite.ssrLoadModule("/src/components/DiagCopy.tsx")),
    SHORTCUTS: (await vite.ssrLoadModule("/src/shortcuts.ts")).SHORTCUTS,
  };
});
after(async () => {
  await vite?.close();
});

const turn = (context_tokens: number, model = "claude-opus-5-5") => ({
  status: "done",
  model,
  context_tokens,
  last_activity_at: "2026-11-09T05:00:00Z",
  ended_at: null,
  prompt_at: "2026-11-09T04:59:00Z",
});

test("컨텍스트 칩 — 창을 알면 고리 + %, 툴팁에 토큰·창·기준 시각·하위 미포함", () => {
  const html = render(h(M.ContextMeter, { turns: [turn(70_000)], agent: "claude" }));
  assert.match(html, /class="ctx-meter ok"/);
  assert.match(html, /<svg/);
  assert.match(html, />7%</);
  assert.match(html, /70k \/ 1M 토큰/);
  assert.match(html, /하위 에이전트 토큰은 더하지 않습니다/);
});

test("컨텍스트 칩 — 창을 모르면(또는 Codex) 토큰 수만 · 값이 없으면 그리지 않는다", () => {
  const unknown = render(h(M.ContextMeter, { turns: [turn(80_000, "claude-sonnet-4-5")], agent: "claude" }));
  assert.ok(!unknown.includes("<svg"));
  assert.match(unknown, />80k</);
  assert.match(unknown, /창 크기를 몰라/);
  const codex = render(h(M.ContextMeter, { turns: [turn(50_000, "gpt-6-astra")], agent: "codex" }));
  assert.match(codex, />50k</);
  assert.match(codex, /Codex 는 마지막 호출의 입력 토큰/);
  assert.equal(render(h(M.ContextMeter, { turns: [], agent: "claude" })), "");
});

test("단축키 시트 — 표의 모든 줄 · 모달 표시 · 찾기 칸", () => {
  const html = render(h(M.ShortcutSheet, { onClose: () => {} }));
  assert.match(html, /aria-modal="true"/, "다른 단축키가 비켜 서게 모달로 표시");
  assert.equal(html.split('class="keys-row"').length - 1, M.SHORTCUTS.length, "모든 단축키가 나온다");
  assert.match(html, /type="search"/);
  for (const g of ["앱 어디서나", "대화", "입력칸", "요청 문서 패널", "요청 목록(목차)"]) assert.ok(html.includes(`<h3>${g}</h3>`), g);
});

test("멈춤 단추 — 진행 중 요청이 없으면 숨김 · 있으면 확인 전까지 흐림", () => {
  const props = { sessionId: "s", onStopped: () => {}, toast: () => {} };
  assert.equal(render(h(M.StopButton, { ...props, turnId: null })), "");
  const html = render(h(M.StopButton, { ...props, turnId: 3 }));
  assert.match(html, /class="attach-btn stop-btn"/);
  assert.match(html, /disabled=""/, "길을 확인하기 전에는 누를 수 없다");
  assert.match(html, /aria-label="멈추기"/);
  assert.match(html, /멈출 수 있는지 확인하는 중/);
});

test("진단 복사 단추", () => {
  const html = render(h(M.DiagCopy, {}));
  assert.match(html, /진단 복사/);
  assert.match(html, /메일·키·토큰은 가린 채로/);
});
