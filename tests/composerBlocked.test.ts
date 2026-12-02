// 입력칸이 막힌 화면(send_mode=terminal — 훅 미설치·업데이트 필요)에도 컨텍스트 칩·멈춤 단추 칸(extra)이 그려진다.
// 멈춤(bg 는 claude stop · 터미널은 Esc)과 컨텍스트 사용률(기록 읽기)은 훅이 없어도 되는 길이라 말 넣기만 막는다.
// 실제 Composer.tsx 를 Vite SSR 로 서버 렌더한다(turncardUi.test.ts 와 같은 방법 — 새 의존성 없음).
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
let Composer: (p: unknown) => unknown;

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
  Composer = (await vite.ssrLoadModule("/src/components/Composer.tsx")).Composer;
});
after(async () => {
  await vite?.close();
});

const session = (send_mode: string) => ({ id: "s-composer-test", name: "시험", agent: "claude", send_mode, attach_command: null });
const props = (send_mode: string, extra: unknown) => ({
  session: session(send_mode),
  seed: null,
  onSent: () => {},
  toast: () => {},
  quote: null,
  onClearQuote: () => {},
  onJump: () => {},
  extra,
});
const EXTRA = () => h("span", { className: "probe-extra" }, "칩·멈춤");

test("훅이 낡아 말 넣기가 막혀도 컨텍스트 칩·멈춤 단추 칸은 보인다", () => {
  const html = render(h(Composer, props("terminal", EXTRA())));
  assert.match(html, /composer blocked/, "막힌 안내 화면");
  assert.match(html, /훅 업데이트/);
  assert.match(html, /class="composer-tools"><span class="probe-extra">칩·멈춤<\/span>/, "extra 가 같은 도구 칸에 그려진다");
  assert.doesNotMatch(html, /send-btn/, "보내기 단추는 여전히 없다");
});

test("extra 가 없으면 막힌 화면에 빈 도구 칸을 만들지 않는다", () => {
  const html = render(h(Composer, props("terminal", undefined)));
  assert.doesNotMatch(html, /composer-tools/);
});

test("평소 입력칸에서는 그대로 보내기 단추 앞에", () => {
  const html = render(h(Composer, props("live", EXTRA())));
  assert.match(html, /probe-extra[\s\S]*send-btn/);
});
