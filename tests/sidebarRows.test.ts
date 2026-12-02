// 사이드바·세션 줄 — 실제 Sidebar.tsx 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 사이드바는 memo(넘겨받은 값이 그대로면 다시 그리지 않는다)
// 2) 줄 모양 — 고른 줄(on) · 안 읽음 · 반드시 답할 것 · 답 필요 · 내 말 · 끝남/이력 · 날짜 묶음 머리
// 3) 이력 찾기를 띄운 동안은 고른 줄 표시가 없다
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { createElement, createRef } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let Sidebar: { $$typeof?: symbol };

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
  Sidebar = (await vite.ssrLoadModule("/src/components/Sidebar.tsx")).Sidebar;
});
after(async () => {
  await vite?.close();
});

const today = new Date();
today.setHours(10, 5, 0, 0);
const yesterday = new Date(today.getTime() - 86_400_000);

function sess(id: string, over: Record<string, unknown> = {}) {
  return {
    id,
    name: `세션 ${id}`,
    named: true,
    project_dir: null,
    project_name: null,
    git_branch: null,
    live_status: null,
    pinned: false,
    cost_usd: null,
    model: null,
    turns: 1,
    unread: 0,
    attention: 0,
    active: 0,
    last_turn_id: 1,
    last_status: "done",
    last_needs_input: false,
    last_origin: null,
    last_preview: `미리보기 ${id}`,
    last_ask: null,
    last_from_ai: true,
    last_at: today.toISOString(),
    agent: "claude",
    ended: null,
    tags: [],
    ...over,
  };
}

function props(over: Record<string, unknown> = {}) {
  const noop = () => {};
  return {
    sessions: [
      sess("a"),
      sess("b", { unread: 2 }),
      sess("c", { must: 1, must_ask: "진행할까요?" }),
      sess("d", { last_from_ai: false, last_preview: "이거 해 줘" }),
      sess("e", { last_ask: "어느 쪽으로 할까요?", last_needs_input: true, last_at: yesterday.toISOString() }),
      sess("f", { ended: { state: "keep", purge_at: null }, last_at: yesterday.toISOString() }),
    ],
    filter: "all",
    onFilter: noop,
    query: "",
    onQuery: noop,
    selectedId: "a",
    onSelect: noop,
    counts: { unread: 2, attention: 0, active: 0, kept: 1, undecided: 0 },
    working: false,
    hookLine: { ok: true, text: "훅 연결됨" },
    onSettings: noop,
    phone: null,
    onPhone: noop,
    onNewTask: noop,
    onArchive: noop,
    onReadAll: noop,
    onHistoryChat: noop,
    historyChatOpen: false,
    sched: { active: 0, held: 0 },
    onSched: noop,
    must: [],
    onOpenMust: noop,
    onDecide: noop,
    onTidy: noop,
    tidyBadge: null,
    tidyTitle: "세션 정리",
    onSessionAction: noop,
    searchRef: createRef(),
    toast: noop,
    day: today.toDateString(),
    ...over,
  };
}

/** 줄(li.session) 하나의 여는 태그 */
function rowTag(html: string, name: string): string {
  const at = html.indexOf(`>세션 ${name}<`);
  assert.ok(at > 0, `줄 ${name}`);
  const start = html.lastIndexOf('<li class="session', at);
  return html.slice(start, html.indexOf(">", start) + 1);
}

test("사이드바는 memo 로 감싸 있다", () => {
  assert.equal(Sidebar.$$typeof, Symbol.for("react.memo"));
});

test("세션 줄 모양 — 고른 줄 · 안 읽음 · 반드시 답할 것 · 답 필요 · 내 말 · 이력", () => {
  const html = render(h(Sidebar, props()));
  assert.equal((html.match(/<li class="session /g) ?? []).length, 6);
  assert.match(rowTag(html, "a"), /class="session on /);
  assert.match(rowTag(html, "a"), /aria-current="true"/);
  assert.match(rowTag(html, "b"), /has-unread/);
  assert.ok(html.includes('title="안 읽은 결과 2"'));
  assert.match(rowTag(html, "c"), /has-must/);
  assert.ok(html.includes("반드시 답해야 함 · </span>진행할까요?"));
  assert.ok(html.includes('<span class="s-me">나: </span>이거 해 줘'));
  assert.ok(html.includes('<span class="s-ask">답 필요 · </span>어느 쪽으로 할까요?'));
  assert.match(rowTag(html, "f"), / kept"/);
  assert.ok(html.includes('<span class="s-ended">이력 · </span>'));
  // 묶음 머리 — 반드시 답할 것 · 오늘 · 어제
  assert.ok((html.match(/class="s-group-head"/g) ?? []).length >= 3);
  // 오늘 줄은 시각, 어제 줄은 "어제"
  assert.ok(html.includes('<time class="s-time">10:05</time>'));
  assert.ok(html.includes('<time class="s-time">어제</time>'));
});

test("이력 찾기를 띄운 동안은 고른 줄 표시가 없다", () => {
  const html = render(h(Sidebar, props({ historyChatOpen: true })));
  assert.doesNotMatch(rowTag(html, "a"), /class="session on /);
  assert.doesNotMatch(rowTag(html, "a"), /aria-current/);
});

test("빈 목록 안내는 그대로", () => {
  assert.ok(render(h(Sidebar, props({ sessions: [] }))).includes("아직 모은 요청이 없습니다."));
  assert.ok(render(h(Sidebar, props({ sessions: [], query: "x" }))).includes("검색 결과가 없습니다."));
});
