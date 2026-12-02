// 오프라인 스위치(환경변수 AI_INBOX_OFFLINE) 화면 쪽 시험 — `npm test`.
// 1) [폰] 창의 자동 QR(폰 연결을 켠다)은 스위치가 켜져 있거나 아직 모를 때 만들지 않는다 · 꺼져 있으면 지금 규칙 그대로
// 2) 안내 띠(OfflineBand.tsx)를 Vite SSR 로 서버 렌더해 켜짐일 때만 보이는지 본다(새 의존성 없음 — dailyCap.test.ts 와 같은 방법)
// 3) 연결: 설정·[폰] 창이 띠를 그리고, PhoneSection 이 판단 함수를 쓰고, 명령 이름·환경변수 이름이 Rust 와 같다
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { OFFLINE_BAND, OFFLINE_ENV, shouldAutoOffer } from "../src/offline.ts";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let vite: ViteDevServer;
let OfflineBand: (p: unknown) => unknown;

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
  OfflineBand = (await vite.ssrLoadModule("/src/components/OfflineBand.tsx")).OfflineBand;
});
after(async () => {
  await vite?.close();
});

const fresh = { autoOffer: true, autoDone: false, loaded: true, hasOffer: false, devices: 0 };

test("자동 QR — 오프라인 스위치가 켜져 있거나 아직 모르면 만들지 않는다", () => {
  assert.equal(shouldAutoOffer({ ...fresh, offline: true }), false);
  assert.equal(shouldAutoOffer({ ...fresh, offline: null }), false, "묻는 중에는 기다린다(먼저 켜 버리지 않게)");
});

test("자동 QR — 스위치가 꺼져 있으면 지금 규칙 그대로", () => {
  assert.equal(shouldAutoOffer({ ...fresh, offline: false }), true);
  assert.equal(shouldAutoOffer({ ...fresh, offline: false, autoOffer: false }), false, "설정 화면(자동 아님)");
  assert.equal(shouldAutoOffer({ ...fresh, offline: false, autoDone: true }), false, "이 창에서 한 번만");
  assert.equal(shouldAutoOffer({ ...fresh, offline: false, loaded: false }), false, "상태를 읽기 전");
  assert.equal(shouldAutoOffer({ ...fresh, offline: false, hasOffer: true }), false, "열린 제안이 있으면");
  assert.equal(shouldAutoOffer({ ...fresh, offline: false, devices: 1 }), false, "연결한 폰이 있으면");
});

test("안내 띠 — 켜짐일 때만 '오프라인 모드(환경변수)'와 변수 이름", () => {
  const on = render(h(OfflineBand, { offline: true }));
  assert.ok(on.includes(OFFLINE_BAND) && on.includes("오프라인 모드(환경변수)"), on);
  assert.ok(on.includes(OFFLINE_ENV) && on.includes('role="status"'), on);
  assert.equal(render(h(OfflineBand, { offline: false })), "");
  assert.equal(render(h(OfflineBand, { offline: null })), "", "묻는 중에는 그리지 않는다");
});

test("연결 — 설정·[폰] 창이 띠를 그리고 PhoneSection 의 자동 QR 이 판단 함수를 거친다", () => {
  const settings = read("src/components/Settings.tsx");
  assert.ok(settings.includes("<OfflineBand offline={offline} />"), "설정 머리 아래 띠");
  const phone = settings.slice(settings.indexOf("export function PhoneSection"));
  assert.match(phone, /if \(!shouldAutoOffer\(\{ autoOffer, autoDone, offline,/, "자동 QR 은 판단 함수를 거친다");
  assert.ok(phone.indexOf("shouldAutoOffer(") < phone.indexOf("api\n      .relayNewOffer()"), "판단이 QR 요청보다 먼저");
  assert.ok(read("src/components/PhoneDialog.tsx").includes("<OfflineBand offline={offline} />"), "[폰] 창 띠");
});

test("연결 — 명령 이름·환경변수 이름이 Rust 와 같다", () => {
  assert.ok(read("src/api.ts").includes('invoke<boolean>("net_offline")'));
  const gate = read("src-tauri/src/net_gate.rs");
  assert.ok(gate.includes(`pub const ENV: &str = "${OFFLINE_ENV}";`));
  assert.ok(gate.includes("pub fn net_offline() -> bool"));
  assert.ok(read("src-tauri/src/lib.rs").includes("net_gate::net_offline,"), "명령 등록");
});
