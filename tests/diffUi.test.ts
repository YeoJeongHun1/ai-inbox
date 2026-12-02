// 요청별 변경 보기 화면 — 실제 TurnDiff.tsx · TurnCard.tsx 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`)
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
let DiffView: (p: unknown) => unknown;
let ProcessBlock: (p: unknown) => unknown;
let TurnCard: (p: unknown) => unknown;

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
  DiffView = (await vite.ssrLoadModule("/src/components/TurnDiff.tsx")).DiffView;
  ({ ProcessBlock, TurnCard } = await vite.ssrLoadModule("/src/components/TurnCard.tsx"));
});
after(async () => {
  await vite?.close();
});

const op = (tool: string, path: string, o: Record<string, unknown> = {}) => ({ tool, path, old: null, new: null, patch: null, replace_all: false, at: null, ...o });
const edits = (ops: unknown[], o: Record<string, unknown> = {}) => ({ agent: "claude", ops, missing: null, clipped: false, cwd: "/w/proj", ...o });
const big = Array.from({ length: 800 }, (_, i) => `줄 ${i} — 내용`).join("\n");

test("통합 보기 — 파일 경로(작업 폴더 기준)·+/−·기록 기준 안내·줄 번호", () => {
  const html = render(h(DiffView, { edits: edits([op("Edit", "/w/proj/src/a.rs", { old: "let x = 1;", new: "let x = 2;" }), op("Write", "/w/proj/README.md", { new: "# 제목\n" })]), mode: "unified" }));
  assert.match(html, /기록 기준/);
  assert.match(html, /class="df-path">src\/a\.rs</, "Edit 카드에도 경로");
  assert.match(html, /class="df-path">README\.md</, "Write 카드에도 경로");
  assert.match(html, /title="\/w\/proj\/src\/a\.rs"/, "전체 경로는 title");
  assert.match(html, /파일 2개 · \+2 −1/);
  assert.match(html, /class="df-row del"/);
  assert.match(html, /class="df-row add"/);
  assert.match(html, /Write #1 — 쓴 내용 전체/);
});

test("나란히 보기 — 새 파일은 왼쪽이 빈다", () => {
  const html = render(h(DiffView, { edits: edits([op("Write", "/w/proj/n.txt", { new: "a\nb\n" })]), mode: "split" }));
  assert.match(html, /class="df-split"/);
  assert.match(html, /class="df-half empty"/);
  assert.doesNotMatch(html, /class="df-row /);
});

test("기록을 못 읽었거나 편집이 없으면 안내", () => {
  assert.match(render(h(DiffView, { edits: edits([], { missing: "대화 기록 파일에서 이 요청을 찾지 못했습니다" }), mode: "unified" })), /찾지 못했습니다/);
  assert.match(render(h(DiffView, { edits: edits([]), mode: "unified" })), /편집 도구가 없습니다/);
  assert.match(render(h(DiffView, { edits: edits([op("Edit", "/a", { old: "a", new: "b" })], { clipped: true }), mode: "unified" })), /일부를 잘랐습니다/);
});

test("Codex apply_patch — 파일마다 나누고 옮김 표시", () => {
  const patch = "*** Begin Patch\n*** Update File: /w/proj/a.py\n@@\n-x\n+y\n*** Update File: /w/proj/m.py\n*** Move to: /w/proj/m2.py\n@@\n-p\n+q\n*** End Patch";
  const html = render(h(DiffView, { edits: edits([op("apply_patch", "/w/proj/a.py", { patch })], { agent: "codex" }), mode: "unified" }));
  assert.match(html, /class="df-path">a\.py</);
  assert.match(html, /class="df-path">m\.py</);
  assert.match(html, /→ m2\.py/);
});

test("큰 diff — 800줄 한 파일은 펼친 채 앞 300줄 + [나머지 500줄] · 2초 안 · 여럿이면 큰 파일은 접힘", (t) => {
  const t0 = performance.now();
  const html = render(h(DiffView, { edits: edits([op("Write", "/w/proj/big.md", { new: big })]), mode: "unified" }));
  const ms1 = performance.now() - t0;
  assert.equal((html.match(/class="df-row add"/g) ?? []).length, 300);
  assert.match(html, /나머지 500줄 보기/);
  const t1 = performance.now();
  const split = render(h(DiffView, { edits: edits([op("Write", "/w/proj/big.md", { new: big })]), mode: "split" }));
  const ms2 = performance.now() - t1;
  assert.equal((split.match(/class="df-split"/g) ?? []).length, 300);
  // 모두 펼친 800줄(헝크 미리보기 없이)도 재 본다
  const t2 = performance.now();
  const full = render(h(DiffView, { edits: edits(Array.from({ length: 3 }, (_, i) => op("Write", `/w/proj/p${i}.md`, { new: big.split("\n").slice(0, 270).join("\n") }))), mode: "unified" }));
  const ms3 = performance.now() - t2;
  assert.equal((full.match(/class="df-row add"/g) ?? []).length, 810);
  t.diagnostic(`SSR(개발판 React): 800줄 통합 ${ms1.toFixed(0)}ms · 나란히 ${ms2.toFixed(0)}ms · 810줄 전부 ${ms3.toFixed(0)}ms`);
  assert.ok(Math.max(ms1, ms2, ms3) < 2000);
  const two = render(h(DiffView, { edits: edits([op("Write", "/w/proj/big.md", { new: big }), op("Edit", "/w/proj/s.rs", { old: "a", new: "b" })]), mode: "unified" }));
  assert.match(two, /800줄 — 펼치기/);
  assert.match(two, /aria-expanded="false"/);
});

const turn = (o: Record<string, unknown>) => ({
  id: 7, seq: 1, origin: "human", prompt_source: null, peer_name: null, prompt_at: "2026-11-09T00:00:00Z", prompt_text: "x", slash_command: null,
  understanding: null, summary: null, response_text: "끝", status: "done", needs_input: false, ended_at: null, last_activity_at: null,
  duration_ms: null, active_ms: null, ttfr_ms: null, model: null, effort: null, api_calls: 1, input_tokens: 0, output_tokens: 0, thinking_tokens: 0,
  cache_create_5m: 0, cache_create_1h: 0, cache_read: 0, web_search: 0, web_fetch: 0, context_tokens: 0, tool_calls: 2, files_changed: 1,
  subagent_count: 0, task_notifications: 0, error_count: 0, pending_bg: 0, cwd: "/w/proj", git_branch: null, plan_json: null, read_at: null,
  starred: false, last_step: null, atts: [], tags: [], ...o,
});

test("결과 칸 과정의 '바뀐 파일' 머리에 [변경 보기] — 바뀐 파일이 없으면 없다", () => {
  const detail = (files: unknown[]) => ({ turn: turn({}), steps: [], tools: [["Edit", 1]], files, subagents: [] });
  const html = render(h(ProcessBlock, { t: turn({}), detail: detail([["/w/proj/a.rs", 1]]), startOpen: true }));
  assert.match(html, /바뀐 파일 1/);
  assert.match(html, /class="df-open"/);
  const none = render(h(ProcessBlock, { t: turn({ files_changed: 0 }), detail: detail([]), startOpen: true }));
  assert.doesNotMatch(none, /df-open/);
});

test("문서 카드 결과 칸 머리에도 [변경 보기] — 접힌 도구 기록을 펼치지 않아도 보인다 · 바뀐 파일이 없으면 없다", () => {
  const session = { id: "s", name: "세션", project_name: "proj", git_branch: "main" };
  const card = (files: unknown[]) =>
    render(h(TurnCard, { detail: { turn: turn({ files_changed: files.length }), session, steps: [], tools: [["Edit", 1]], files, subagents: [] }, onOpenImages: () => {} }));
  const html = card([["/w/proj/a.rs", 1]]);
  const head = html.match(/<section class="tc-sec"><div class="tc-label">([\s\S]*?)<\/div>/);
  assert.ok(head, "결과 칸 머리");
  assert.match(head[1], /class="df-open"/);
  // 도구 기록은 접혀 있다(그 안의 단추는 아직 안 그려짐) — 머리의 단추 하나뿐
  assert.equal(html.match(/class="df-open"/g)?.length, 1);
  assert.doesNotMatch(card([]), /df-open/);
});

test("좁은 창 — 나란히를 골랐지만 칸이 좁아 통합으로 그릴 때 안내 한 줄(넓으면·파일이 없으면 없음)", () => {
  const ops = [op("Write", "/w/proj/n.txt", { new: "a\nb\n" })];
  const narrow = render(h(DiffView, { edits: edits(ops), mode: "unified", narrow: true }));
  assert.match(narrow, /창이 좁아 통합으로 보입니다 — 나란히는 diff 칸이 칸당 300px 이상일 때/);
  assert.doesNotMatch(narrow, /df-split/, "좁으면 두 칸으로 그리지 않는다");
  assert.doesNotMatch(render(h(DiffView, { edits: edits(ops), mode: "split" })), /창이 좁아/);
  assert.doesNotMatch(render(h(DiffView, { edits: edits([]), mode: "unified", narrow: true })), /창이 좁아/);
});
