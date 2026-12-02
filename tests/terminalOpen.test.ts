// 터미널에서 작업 폴더 열기 — 고를 수 있는 앱(Rust 와 같은 id) · 화면이 경로를 넘기지 않음 · 실패 안내가 남음 · 연결 · 설정 두 칸 렌더
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { parseTerminalApp, TERMINAL_APPS, TERMINAL_STORAGE_KEY, termFailStore } from "../src/terminalOpen.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");

test("고를 수 있는 앱 — Rust TerminalApp::parse 의 id 와 같고, 모르는 값은 기본 터미널", () => {
  const rust = read("src-tauri/src/terminal.rs");
  const parse = rust.slice(rust.indexOf("pub fn parse(id: &str)"), rust.indexOf("/// `open -a` 에 넘기는 앱 이름"));
  const rustIds = [...parse.matchAll(/"([a-z]+)" => Some/g)].map((m) => m[1]);
  assert.deepEqual(TERMINAL_APPS.map((a) => a.id), rustIds);
  assert.equal(parseTerminalApp(null), "terminal");
  assert.equal(parseTerminalApp("/Applications/Calculator.app"), "terminal");
  assert.equal(parseTerminalApp("iterm"), "iterm");
  assert.equal(TERMINAL_STORAGE_KEY, "conoti.terminalApp");
});

test("화면은 세션 id 와 앱 id 만 넘긴다(경로를 넘기지 않음 — 폴더는 Rust 가 DB 에서 찾는다)", () => {
  const t = read("src/components/TerminalOpen.tsx");
  const calls = [...t.matchAll(/invoke<[^>]*>\("open_in_terminal", (\{[^}]*\})\)/g)].map((m) => m[1]);
  assert.deepEqual(calls, ["{ sessionId, app: readApp() }"]);
  const rust = read("src-tauri/src/terminal.rs");
  assert.match(rust, /pub async fn open_in_terminal\(state: State<'_, crate::AppState>, session_id: String, app: String\)/);
  assert.match(rust, /session_dir\(&conn, &session_id\)/);
  assert.match(read("src-tauri/src/lib.rs"), /terminal::open_in_terminal,/);
});

test("실패 안내는 닫을 때까지 남는다 — 알림 칸(role=alert) · [닫기]·[다시 시도] · 저절로 걷는 타이머 없음", () => {
  const t = read("src/components/TerminalOpen.tsx");
  const hook = t.slice(t.indexOf("export function useTerminalOpen"), t.indexOf("/** 설정 › 일반 › 터미널 앱"));
  assert.match(hook, /className="term-fail" role="alert"/);
  assert.match(hook, /onClick=\{\(\) => setErr\(null\)\}>\s*\{TERMINAL_TEXT\.close\}/);
  assert.match(hook, /\{TERMINAL_TEXT\.retry\}/);
  assert.ok(!/setTimeout|toast\(/.test(hook), "잠깐 떴다 사라지는 알림이 아니다");
  const css = read("src/terminal.css");
  assert.ok(!/#[0-9a-f]{3,6}\b/i.test(css), "색은 토큰만(다크에서도 읽히게)");
});

test("실패 안내는 세션별로 남는다 — 다른 세션에 다녀와도(화면을 새로 그려도) 그 세션엔 그대로 · [닫기]로만 걷힘", () => {
  const st = termFailStore(3);
  let n = 0;
  const un = st.subscribe(() => n++);
  st.set("s1", "터미널 앱이 없습니다");
  assert.equal(st.get("s1"), "터미널 앱이 없습니다");
  assert.equal(st.get("s2"), null, "다른 세션엔 안 보인다");
  // 세션을 바꿨다 돌아옴 = 대화 화면이 새로 그려져 저장소를 다시 읽는다
  assert.equal(st.get("s1"), "터미널 앱이 없습니다", "돌아오면 그대로");
  assert.equal(n, 1);
  st.set("s1", "터미널 앱이 없습니다");
  assert.equal(n, 1, "같은 값이면 알리지 않는다");
  st.set("s1", null);
  assert.equal(st.get("s1"), null, "[닫기]");
  st.set("s1", null);
  assert.equal(n, 2, "없는 것을 걷으면 알리지 않는다");
  for (const id of ["a", "b", "c", "d"]) st.set(id, `실패 ${id}`);
  assert.equal(st.get("a"), null, "상한을 넘으면 가장 오래된 것부터");
  assert.equal(st.get("d"), "실패 d");
  un();
  st.set("e", "x");
  assert.equal(n, 6, "구독을 끊으면 더 알리지 않는다");
});

test("연결 — 훅은 화면 상태가 아니라 세션별 저장소를 읽고 쓴다", () => {
  const t = read("src/components/TerminalOpen.tsx");
  const hook = t.slice(t.indexOf("export function useTerminalOpen"), t.indexOf("/** 설정 › 일반 › 터미널 앱"));
  assert.match(hook, /useSyncExternalStore\(\s*termFails\.subscribe,\s*\(\) => termFails\.get\(sessionId\),/);
  assert.match(hook, /termFails\.set\(sessionId, m\)/);
  assert.doesNotMatch(hook, /useState/, "세션을 바꾸면 사라지는 화면 상태에 두지 않는다");
});

test("대화 머리 › 더보기에 항목, 머리 아래에 안내 띠 — 훅은 조기 반환 앞", () => {
  const c = read("src/components/ChatView.tsx");
  const hookAt = c.indexOf("const term = useTerminalOpen(sessionId);");
  assert.ok(hookAt > 0);
  assert.ok(hookAt < c.indexOf("if (!page || page.session.id !== sessionId)"), "훅은 조기 반환보다 앞");
  const more = c.slice(c.indexOf("const moreItems: MenuEntry[] = ["));
  assert.ok(more.indexOf("term.item,") > 0 && more.indexOf("term.item,") < more.indexOf("];"));
  assert.match(c, /\{term\.notice\}\s*<MustBand/);
});

// ── 설정 두 칸(화면 테마 · 터미널 앱) — 실제 컴포넌트를 Vite SSR 로 서버 렌더 ─────────────
const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
let ThemeSection: (p: unknown) => unknown;
let TerminalAppSection: (p: unknown) => unknown;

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
  ThemeSection = (await vite.ssrLoadModule("/src/components/ThemeSection.tsx")).ThemeSection;
  TerminalAppSection = (await vite.ssrLoadModule("/src/components/TerminalOpen.tsx")).TerminalAppSection;
});
after(async () => {
  await vite?.close();
});

test("설정 › 화면 테마 — 세 칸 라디오, 서버 렌더 기본값은 시스템 따라가기", () => {
  const html = render(createElement(ThemeSection as never));
  assert.match(html, /role="radiogroup" aria-label="화면 테마"/);
  const radios = [...html.matchAll(/role="radio" aria-checked="(true|false)"[^>]*>([^<]+)</g)].map((m) => [m[2], m[1]]);
  assert.deepEqual(radios, [
    ["시스템 따라가기", "true"],
    ["라이트", "false"],
    ["다크", "false"],
  ]);
});

test("설정 › 터미널 앱 — 네 칸 라디오, 기본은 터미널", () => {
  const html = render(createElement(TerminalAppSection as never));
  const radios = [...html.matchAll(/role="radio" aria-checked="(true|false)"[^>]*>([^<]+)</g)].map((m) => [m[2], m[1]]);
  assert.deepEqual(radios, [
    ["터미널(기본)", "true"],
    ["iTerm", "false"],
    ["Warp", "false"],
    ["Ghostty", "false"],
  ]);
});
