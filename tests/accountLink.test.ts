// 계정 연결 단추 — 이 빌드가 지금 서버에 계정 연결을 못 하면(`can_link` 거짓 — 운영 서버 준비 전) 단추를 막고 안내만 보인다. `npm test`
// 1) 실제 AccountSection.tsx 의 연결 시작 칸·안내 줄을 Vite SSR 로 서버 렌더한다(turncardUi.test.ts 와 같은 방법 — 새 의존성 없음)
// 2) 안내 문장은 Rust(remote_text.rs `LINK_SOON` — 명령이 돌려주는 글)와 글자까지 같고, 상태의 `can_link` 는 Rust·TS 양쪽에 있다
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { ACCOUNT } from "../src/remoteText.ts";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let vite: ViteDevServer;
let LinkStart: (p: unknown) => unknown;
let AccountNotes: (p: unknown) => unknown;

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
  const m = await vite.ssrLoadModule("/src/components/AccountSection.tsx");
  LinkStart = m.LinkStart;
  AccountNotes = m.AccountNotes;
});
after(async () => {
  await vite?.close();
});

const status = (o: Record<string, unknown>) => ({
  linked: false, server: null, env_id: null, phase: "none", text: "상태 줄", linking: false, last_error: null, notice: null,
  clock_offset_s: null, keys_pinned: false, name: "시험 PC", can_link: false, ...o,
});
const noop = () => {};
const start = (o: Record<string, unknown>, busy = false) => render(h(LinkStart, { st: status(o), busy, onStart: noop, onReplace: noop }));
const notes = (o: Record<string, unknown>) => render(h(AccountNotes, { st: status(o), relayOn: true }));
/** 그 글을 담은 단추 태그 하나(여는 태그 ~ 닫는 태그) */
function button(html: string, label: string): string {
  const end = html.indexOf(`${label}</button>`);
  assert.ok(end >= 0, `단추 ${label}`);
  return html.slice(html.lastIndexOf("<button", end), end + label.length + 9);
}
const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#x27;");

test("운영 서버 준비 전(can_link 거짓): [브라우저로 계정 연결]은 막히고 곧 지원 안내만 — 연결 소개·이어받기 길은 없다", () => {
  const html = start({ phase: "none", can_link: false });
  const b = button(html, ACCOUNT.start);
  assert.match(b, /\sdisabled=""/, "단추가 막혀 있다");
  assert.match(b, /aria-describedby="account-link-soon"/, "막힌 까닭을 가리킨다");
  assert.ok(html.includes(`<p id="account-link-soon">${esc(ACCOUNT.soon)}</p>`), "곧 지원 안내");
  assert.ok(!html.includes(esc(ACCOUNT.intro)) && !html.includes(esc(ACCOUNT.ways)), "연결 방법 설명을 보이지 않는다");
  assert.ok(!html.includes(ACCOUNT.reinstall), "이어받기(브라우저 길)도 없다");
});

test("계정 연결이 되는 서버(can_link 참): 지금처럼 소개·단추·이어받기 — 안내는 없다", () => {
  const html = start({ phase: "none", can_link: true });
  assert.doesNotMatch(button(html, ACCOUNT.start), /disabled/);
  assert.ok(html.includes(esc(ACCOUNT.intro)) && html.includes(esc(ACCOUNT.ways)) && html.includes(ACCOUNT.reinstall));
  assert.ok(!html.includes(esc(ACCOUNT.soon)));
  assert.match(button(start({ phase: "none", can_link: true }, true), ACCOUNT.start), /disabled/, "다른 일이 도는 중엔 지금처럼 막힘");
});

test("다시 연결이 답인 단계(손상된 연결 정보 등)도 can_link 거짓이면 [다시 연결]을 막고 같은 안내", () => {
  const html = start({ phase: "broken", text: "연결 정보 손상", can_link: false });
  assert.ok(html.includes("연결 정보 손상"), "상태 줄은 그대로");
  assert.match(button(html, ACCOUNT.restart), /\sdisabled=""/);
  assert.ok(html.includes(esc(ACCOUNT.soon)));
  assert.doesNotMatch(button(start({ phase: "broken", can_link: true }), ACCOUNT.restart), /disabled/);
});

test("다른 서버의 연결 정보가 남은 설치본(other_server): 이 서버에 계정 연결이 없으면 '이 서버로 다시 연결' 대신 쓰지 않는다는 안내 + 곧 지원", () => {
  const off = notes({ phase: "other_server", can_link: false });
  assert.ok(off.includes(esc(ACCOUNT.otherServerKept)) && off.includes(esc(ACCOUNT.soon)));
  assert.ok(!off.includes(esc(ACCOUNT.otherServer)), "끊고 이 서버로 연결하라는 말(막다른 길)을 하지 않는다");
  const on = notes({ phase: "other_server", can_link: true });
  assert.ok(on.includes(esc(ACCOUNT.otherServer)) && !on.includes(esc(ACCOUNT.soon)), "연결이 되는 서버면 지금 문구");
  assert.ok(!notes({ phase: "bound", linked: true, keys_pinned: true, can_link: false }).includes(esc(ACCOUNT.soon)), "이미 연결된 계정엔 안내 없음");
});

test("안내 문장은 Rust 명령이 돌려주는 글(remote_text::LINK_SOON)과 같고, can_link 는 Rust 상태·TS 형식 양쪽에 있다", () => {
  const rust = read("src-tauri/src/relay/remote_text.rs");
  const m = /pub const LINK_SOON: &str = "([^"]+)";/.exec(rust);
  assert.ok(m, "remote_text.rs 의 LINK_SOON");
  assert.equal(ACCOUNT.soon, m[1]);
  assert.match(ACCOUNT.soon, /곧 지원됩니다\./);
  assert.match(ACCOUNT.soon, /QR/);
  const acct = read("src-tauri/src/relay/account.rs");
  assert.match(acct, /pub can_link: bool,/);
  assert.match(acct, /can_link: self\.connect_ok\(&env\),/, "상태의 can_link 는 연결 명령과 같은 판정");
  assert.match(read("src/api.ts"), /\n {2}can_link: boolean;\n/);
});
