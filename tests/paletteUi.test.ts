// 명령 팔레트 화면 — 실제 CommandPalette.tsx · ShortcutSheet.tsx 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`)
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
let CommandPalette: (p: unknown) => unknown;
let ShortcutSheet: (p: unknown) => unknown;
let items: unknown[];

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
  CommandPalette = (await vite.ssrLoadModule("/src/components/CommandPalette.tsx")).CommandPalette;
  ShortcutSheet = (await vite.ssrLoadModule("/src/components/ShortcutSheet.tsx")).ShortcutSheet;
  const pi = await vite.ssrLoadModule("/src/paletteItems.ts");
  const si = await vite.ssrLoadModule("/src/settingsIndex.ts");
  const sessions = [
    { id: "a", name: "설정 화면 개편", project_name: "ai-inbox", git_branch: "main", last_preview: "탭을 나눴습니다", last_ask: null },
    { id: "b", name: "결제 오류", project_name: null, git_branch: null, last_preview: "설정 파일의 키를 가렸습니다", last_ask: null },
  ];
  items = [...pi.commandItems({ pinned: false }), ...pi.sessionItems(sessions), ...pi.settingItems(si.SETTINGS_ENTRIES, si.catLabel, { p2p: false })];
});
after(async () => {
  await vite?.close();
});

const noop = () => {};
const palette = (q: string) => render(h(CommandPalette, { items, onRun: noop, onClose: noop, initialQuery: q }));

test("질의가 있으면 결과 개수 · 묶음 머리 · 일치 글자 강조 · 첫 줄 선택 · 맨 끝 본문 찾기", () => {
  const html = palette("설ㅈ");
  assert.match(html, /role="dialog"[^>]*aria-modal="true"/);
  assert.match(html, /결과 \d+개/);
  assert.match(html, /<mark>설정<\/mark>/, "초성이 섞인 질의도 강조");
  assert.match(html, /role="listbox"/);
  assert.equal((html.match(/aria-selected="true"/g) ?? []).length, 1, "선택 줄은 하나");
  assert.match(html, /id="pal-0"[^>]*aria-selected="true"/);
  for (const g of ["세션", "설정", "본문"]) assert.match(html, new RegExp(`class="pal-group-h"[^>]*>${g}`));
  assert.ok(html.lastIndexOf("본문까지 찾기") > html.lastIndexOf("pal-group-h"), "본문 찾기 줄이 맨 끝 묶음");
});

test("본문 미리보기에서만 맞으면 조각을 보인다", () => {
  const html = palette("가렸습니다");
  assert.match(html, /class="pal-snippet"/);
  assert.match(html, /<mark>가렸습니다<\/mark>/);
});

test("빈 질의 — 명령과 최근 세션, 설정·본문 줄은 없다 · 단축키 배지", () => {
  const html = palette("");
  assert.match(html, />명령</);
  assert.match(html, /설정 화면 개편/);
  assert.doesNotMatch(html, /본문까지 찾기/);
  assert.match(html, /class="pal-keys"/);
});

test("맞는 것이 없으면 안내 · 개수 0", () => {
  const html = palette("없는낱말xyz");
  assert.match(html, /결과 0개/);
  assert.match(html, /맞는 항목이 없습니다/);
});

test("? 도움말 시트에 ⌘K 가 나온다", () => {
  const html = render(h(ShortcutSheet, { onClose: noop }));
  assert.match(html, /명령 팔레트/);
  assert.match(html, /<kbd>(⌘K|Ctrl\+K)<\/kbd>/);
});
