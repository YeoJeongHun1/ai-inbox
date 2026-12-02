// 구독 사용량 표시(0.13.0) 시험 — `npm test`.
// 1) 규칙(src/usage.ts): 남은 비율·수준 · 초기화까지 남은 시간(짧은·긴 꼴) · 관측 시각 · 칸(정보 없음·초기화됨·값) · 설정 상태 줄
// 2) 컴포넌트(Vite SSR): 값이 있는 도구만 · 막대 폭 = 남은 비율 · 툴팁에 기준 시각
// 3) 이름이 Rust 와 같다(명령 · 설정 키 · 색인 ↔ 화면 data-set-id) — 값은 가짜
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { agoText, cellOf, leftOf, levelOf, shownKeys, shownTools, statusLine, untilLong, untilShort, windowLabel, windowShort } from "../src/usage.ts";
import type { UsageTool, UsageView, UsageWin } from "../src/api.ts";

const NOW = Date.parse("2026-10-10T03:00:00.000Z");
const iso = (ms: number) => new Date(ms).toISOString();
const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

const win = (used: number, resetIn: number | null, agoMs: number, o: Partial<UsageWin> = {}): UsageWin => ({
  used,
  resets_at: resetIn === null ? null : iso(NOW + resetIn),
  at: iso(NOW - agoMs),
  reset: resetIn !== null && resetIn <= 0,
  minutes: 300,
  ...o,
});
const tool = (t: UsageTool["tool"], five: UsageWin | null, weekly: UsageWin | null, src: UsageTool["src"] = t === "codex" ? "rollout" : "statusline"): UsageTool => ({
  tool: t,
  src: five || weekly ? src : null,
  plan: t === "codex" && (five || weekly) ? "plus" : null,
  five_hour: five,
  weekly,
});

test("남은 비율·수준 — 반올림 · 0~100 · 30% 이하 주의 · 10% 이하 부족", () => {
  assert.equal(leftOf(win(23, HOUR, 0)), 77);
  assert.equal(leftOf(win(99.6, HOUR, 0)), 0);
  assert.equal(leftOf(win(0, HOUR, 0)), 100);
  assert.deepEqual([100, 31, 30, 11, 10, 0].map(levelOf), ["ok", "ok", "warn", "warn", "low", "low"]);
});

test("초기화까지 남은 시간 · 관측 시각", () => {
  const at = (ms: number) => iso(NOW + ms);
  assert.equal(untilShort(at(2 * HOUR + 10 * MIN + 30_000), NOW), "2:10");
  assert.equal(untilShort(at(5 * MIN), NOW), "0:05");
  assert.equal(untilShort(at(30_000), NOW), "곧");
  assert.equal(untilShort(at(3 * DAY + 4 * HOUR), NOW), "3일");
  assert.equal(untilShort(null, NOW), "");
  assert.equal(untilLong(at(2 * HOUR + 10 * MIN), NOW), "2시간 10분");
  assert.equal(untilLong(at(2 * HOUR), NOW), "2시간");
  assert.equal(untilLong(at(12 * MIN + 5_000), NOW), "12분");
  assert.equal(untilLong(at(3 * DAY + 4 * HOUR), NOW), "3일 4시간");
  assert.equal(untilLong(at(2 * DAY), NOW), "2일");
  assert.equal(agoText(iso(NOW - 20_000), NOW), "방금");
  assert.equal(agoText(iso(NOW - 12 * MIN), NOW), "12분 전");
  assert.equal(agoText(iso(NOW - 3 * HOUR), NOW), "3시간 전");
  assert.equal(agoText(iso(NOW - 2 * DAY), NOW), "2일 전");
  assert.equal(agoText(iso(NOW + 5 * MIN), NOW), "방금", "PC 시계가 조금 어긋나도");
});

test("칸 — 정보 없음 · 초기화됨(마지막 값과 기준) · 값(남은 비율·초기화·기준·출처)", () => {
  const t = tool("claude", win(23, 2 * HOUR + 10 * MIN, 12 * MIN), null);
  const c = cellOf(t, "five_hour", NOW);
  assert.equal(c.state, "ok");
  assert.equal(c.text, "77%");
  assert.equal(c.until, "2:10");
  assert.equal(c.level, "ok");
  assert.match(c.title, /^Claude 5시간 사용량 — 23% 사용 · 77% 남음 · \d\d:\d\d 초기화\(2시간 10분 뒤\) · 12분 전 기준\(Claude Code 상태줄\)$/);
  const none = cellOf(t, "weekly", NOW);
  assert.deepEqual([none.state, none.text, none.left], ["none", "—", null]);
  assert.equal(none.title, "Claude 주간 사용량 — 정보 없음");
  const r = cellOf(tool("codex", win(41, -10 * MIN, 3 * HOUR), null), "five_hour", NOW);
  assert.deepEqual([r.state, r.text, r.left, r.until], ["reset", "초기화", null, ""]);
  assert.match(r.title, /초기화됨 \d\d:\d\d · 새 값은 다음 사용 때 · 마지막 값 41% 사용\(3시간 전 기준\(Codex 기록\)\)$/);
  const low = cellOf(tool("codex", null, win(95, 5 * DAY, 0, { minutes: 10080 })), "weekly", NOW);
  assert.deepEqual([low.text, low.level, low.until], ["5%", "low", "5일"]);
});

test("설정 상태 줄 — 값 없음 안내는 도구마다 · 값이 있으면 가장 새 창의 기준·출처·플랜", () => {
  assert.match(statusLine(undefined, NOW), /상태줄에 이어 주세요/);
  assert.match(statusLine(tool("claude", null, null), NOW), /상태줄에 이어 주세요/);
  assert.match(statusLine(tool("codex", null, null), NOW), /Codex 기록에 사용량 값이 없습니다/);
  assert.equal(statusLine(tool("codex", win(1, HOUR, 3 * HOUR), win(2, DAY, 5 * MIN)), NOW), "5분 전 기준 · Codex 기록 · 플랜 plus");
  assert.equal(statusLine(tool("claude", win(1, HOUR, 0), null, "usage_cache"), NOW), "방금 기준 · Claude Code /usage");
  // 5시간 한도가 없는 플랜(주간만) — 빠진 까닭을 적는다
  assert.equal(statusLine(tool("claude", null, win(2, DAY, 0, { minutes: 10080 })), NOW), "방금 기준 · Claude Code 상태줄 · 5시간 한도 값 없음(주간만 표시)");
  const view: UsageView = { now: iso(NOW), tools: [tool("claude", null, null), tool("codex", win(1, HOUR, 0), null)] };
  assert.deepEqual(shownTools(view).map((t) => t.tool), ["codex"]);
  assert.deepEqual(shownTools(null), []);
});

// ── 컴포넌트(Vite SSR) ─────────────────────────────────────────────────────

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let U: Record<string, (p: unknown) => unknown>;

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
  U = (await vite.ssrLoadModule("/src/components/UsageMeter.tsx")) as Record<string, (p: unknown) => unknown>;
});
after(async () => {
  await vite?.close();
});

test("SSR — 값이 있는 도구만 두 줄, 막대 폭 = 남은 비율, 툴팁에 기준 시각", () => {
  const tools = [tool("claude", win(23, 2 * HOUR, 12 * MIN), win(81, 3 * DAY, 12 * MIN, { minutes: 10080 })), tool("codex", win(41, -MIN, HOUR), null)];
  const html = render(h(U.UsageRows, { tools, now: NOW }));
  assert.equal((html.match(/class="um-row"/g) ?? []).length, 2);
  assert.match(html, /<span class="um-tool">Claude<\/span>/);
  assert.match(html, /<i class="ok" style="width:77%"><\/i>/);
  assert.match(html, /<i class="warn" style="width:19%"><\/i>/);
  assert.match(html, /<span class="um-v">19%<\/span><span class="um-r"><svg[^>]*>.*?<\/svg>3일<\/span>/);
  assert.match(html, /um-cell reset solo/, "창이 하나면 그 칸이 줄을 다 쓴다");
  assert.doesNotMatch(html, /um-cell none/, "보고되지 않은 창은 칸을 만들지 않는다(빈 칸·— 없음)");
  assert.equal((html.match(/class="um-cell /g) ?? []).length, 3);
  assert.match(html, /title="Claude 5시간 사용량 — 23% 사용 · 77% 남음 · [^"]*12분 전 기준\(Claude Code 상태줄\)"/);
  assert.equal(render(h(U.UsageRows, { tools: [], now: NOW })), "", "값이 없으면 그리지 않는다");
});

test("5시간 한도가 없는 플랜 — 주간만 한 칸(5h 칸·0%·— 없음) · 옛 값(두 창)은 예전처럼 두 칸", () => {
  const weeklyOnly = [tool("claude", null, win(30, 2 * DAY, MIN, { minutes: 10080 })), tool("codex", null, win(5, 6 * DAY, MIN, { minutes: 10080 }))];
  const html = render(h(U.UsageRows, { tools: weeklyOnly, now: NOW }));
  assert.equal((html.match(/class="um-row"/g) ?? []).length, 2);
  assert.equal((html.match(/class="um-cell ok solo"/g) ?? []).length, 2);
  assert.doesNotMatch(html, />5h</);
  assert.doesNotMatch(html, /width:0%|>—</);
  assert.match(html, /<span class="um-k" aria-hidden="true">7d<\/span>/);
  assert.match(html, /title="Claude 주간 사용량 — 30% 사용 · 70% 남음/);
  const both = render(h(U.UsageRows, { tools: [tool("codex", win(10, HOUR, 0), win(20, DAY, 0, { minutes: 10080 }))], now: NOW }));
  assert.equal((both.match(/class="um-cell ok"/g) ?? []).length, 2, "두 창이면 예전 그대로(solo 없음)");
  assert.match(both, />5h<\/span>.*>7d<\/span>/);
  // 다른 길이의 창이 오면 길이대로 이름을 붙인다(틀린 "5시간"·"주간" 금지)
  const day = tool("codex", null, win(40, HOUR, 0, { minutes: 1440 }));
  assert.equal(cellOf(day, "weekly", NOW).title.startsWith("Codex 1일 사용량 — "), true);
  assert.equal(windowShort("weekly", day.weekly), "1d");
  assert.deepEqual([windowLabel("five_hour", win(1, HOUR, 0, { minutes: 120 })), windowLabel("five_hour", null), windowShort("five_hour", win(1, HOUR, 0, { minutes: 90 }))], ["2시간", "5시간", "90m"]);
  assert.deepEqual(shownKeys(tool("claude", null, win(1, DAY, 0))), ["weekly"]);
});

test("이름이 Rust 와 같다 — 명령 · 설정 키 · 사이드바 자리 · 색인 ↔ 화면", () => {
  const lib = read("src-tauri/src/lib.rs");
  const rs = read("src-tauri/src/usage.rs");
  assert.ok(lib.includes("usage::usage_local,"));
  assert.ok(read("src/api.ts").includes('invoke<UsageLocal>("usage_local")'));
  assert.ok(rs.includes('pub const SHOW_SETTING: &str = "usage_show";') && rs.includes('pub const PHONE_SETTING: &str = "usage_phone";'));
  const ui = read("src/components/UsageMeter.tsx");
  assert.ok(ui.includes('set("usage_show"') && ui.includes('set("usage_phone"'));
  assert.ok(read("src/components/Sidebar.tsx").includes("<UsageMeter />"));
  const idx = read("src/settingsIndex.ts");
  for (const id of ["usage-show", "usage-phone", "usage-status", "usage-claude"]) {
    assert.ok(idx.includes(`id: "${id}"`), `색인 ${id}`);
    assert.ok(ui.includes(`data-set-id="${id}"`), `화면 ${id}`);
  }
  assert.ok(read("src/components/Settings.tsx").includes("usage: () => <UsageSettings"));
  // 문구가 사실과 맞는다 — 토큰·대화 글을 읽지 않고 네트워크로 사용량을 묻지 않는다
  assert.match(ui, /로그인 토큰이나 대화 내용은 읽지 않고, 사용량을 묻는 네트워크 요청도 하지 않습니다/);
});
