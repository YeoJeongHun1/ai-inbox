// 이미지 위임 허용 창(ImageRequestDialog) — 실제 컴포넌트를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 대기 요청이 없으면 아무것도 그리지 않는다
// 2) 요청 글 전문 · 크기 · 실행 · 과금 · 전송 고지를 보이고, 과금 게이트에 걸리면 [허용]이 꺼지고 까닭을 보인다
// 3) 세션에 전하지 못한 결과는 대기 요청이 없을 때만 [다시 보내기]·[닫기]로
// 4) 설정 검색 색인에 블록·항목이 있다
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
let Dialog: (p: unknown) => unknown;
let TEXT: Record<string, unknown>;
let BLOCKS: { id: string; cat: string; subs: { id: string }[] }[];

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
  const m = await vite.ssrLoadModule("/src/components/ImageRequestDialog.tsx");
  Dialog = m.ImageRequestDialog;
  TEXT = m.IMAGE_TEXT;
  BLOCKS = (await vite.ssrLoadModule("/src/settingsIndex.ts")).SETTINGS_BLOCKS;
});
after(async () => {
  await vite?.close();
});

const job = (o: Record<string, unknown>) => ({
  id: "0123456789abcdef", session_id: "sess-x", session_name: "디자인 세션", verified: true, prompt: "오크색 노트북 일러스트\n글자 없음",
  size: "1024x1024", out_name: "hero", state: "pending", created_ms: Date.now(), files: [], error: null, notify: "", gate: null,
  billing: "ChatGPT 구독 사용량에서 차감됩니다", route: "Codex CLI 새 작업", privacy: "요청 글이 OpenAI(Codex)로 전송됩니다.", ...o,
});
const noop = () => {};
const draw = (jobs: unknown[]) => render(h(Dialog, { jobs, toast: noop, onChanged: noop }));

test("대기 요청이 없으면 그리지 않는다", () => {
  assert.equal(draw([]), "");
  assert.equal(draw([job({ state: "done", notify: "delivered" })]), "");
});

test("요청 글 전문·크기·실행·과금·전송 고지를 보이고 [허용]은 켜져 있다", () => {
  const html = draw([job({})]);
  assert.ok(html.includes("오크색 노트북 일러스트\n글자 없음"), "요청 글 전문(줄바꿈 그대로)");
  for (const s of ["1024x1024", "hero", "Codex CLI 새 작업", "ChatGPT 구독 사용량에서 차감됩니다", "OpenAI(Codex)로 전송", "디자인 세션"]) {
    assert.ok(html.includes(s), s);
  }
  assert.match(html, /<button class="btn primary"(?![^>]*disabled)[^>]*>허용 — 만들기<\/button>/);
  assert.ok(html.includes('role="dialog"') && html.includes('aria-modal="true"'));
});

test("과금 게이트에 걸리면 [허용]이 꺼지고 까닭을 보인다 · 확인 못 한 세션은 표시", () => {
  const html = draw([job({ gate: "Codex 가 API 키로 로그인돼 있어", verified: false })]);
  assert.match(html, /<button class="btn primary" disabled=""[^>]*>허용 — 만들기<\/button>/);
  assert.ok(html.includes("Codex 가 API 키로 로그인돼 있어"));
  assert.ok(html.includes(String(TEXT.unverified)));
});

test("대기 요청이 여럿이면 첫 것을 보이고 남은 수를 알린다", () => {
  const html = draw([job({ id: "1".repeat(16), prompt: "첫째" }), job({ id: "2".repeat(16), prompt: "둘째" })]);
  assert.ok(html.includes("첫째") && !html.includes("둘째"));
  assert.ok(html.includes("대기 중인 요청 1건 더"));
});

test("전하지 못한 결과는 대기 요청이 없을 때만 다시 보내기·닫기로", () => {
  const held = job({ state: "done", notify: "held", files: ["/data/attachments/images/x/hero.png"] });
  const html = draw([held]);
  assert.ok(html.includes("다시 보내기") && html.includes("/data/attachments/images/x/hero.png") && !html.includes("허용 — 만들기"));
  assert.ok(draw([held, job({ prompt: "새 요청" })]).includes("새 요청"), "대기 요청이 먼저");
});

test("설정 검색 색인에 이미지 위임 블록이 있다(위임·사용량 · 폰 허용은 폰 권한)", () => {
  const b = BLOCKS.find((x) => x.id === "image");
  assert.ok(b && b.cat === "delegate");
  assert.deepEqual(b!.subs.map((s) => s.id), ["image-status", "image-toggle", "image-auto", "image-limits"]);
  const perm = BLOCKS.find((x) => x.id === "phoneperm-delegate");
  assert.ok(perm && perm.cat === "phoneperm" && perm.subs.some((s) => s.id === "image-phone"), "이미지 위임 › 폰에서도 허용·거부도 검색된다");
});

test("허용 창 대기 요청은 응답 필요 띠 항목이 된다(대기만 · 열쇠 img:)", async () => {
  const m = await vite.ssrLoadModule("/src/imageDelegate.ts");
  const band = m.imageBand([job({ id: "a".repeat(16) }), job({ id: "b".repeat(16), state: "done" }), job({ id: "c".repeat(16), state: "expired" })]);
  assert.equal(band.length, 1);
  assert.equal(band[0].key, `img:${"a".repeat(16)}`);
  assert.equal(band[0].session_name, "디자인 세션");
  assert.ok(m.isImageKey(band[0].key) && !m.isImageKey("p:1") && !m.isImageKey("t:2"));
  const att = await vite.ssrLoadModule("/src/attention.ts");
  assert.equal(att.ALERT.line({ session_name: "디자인 세션", key: band[0].key }, 1), "이미지 생성 요청 — 디자인 세션 (허용해야 만듭니다)");
  assert.equal(att.ALERT.line({ session_name: "웹 작업" }, 1), "반드시 답해야 할 요청 — 웹 작업", "다른 항목은 그대로");
  // 가린 창이 열린 뒤 새로 들어온 이미지 요청만 띠에
  const seen = att.nextSeen(false, true, [], new Set());
  assert.deepEqual(att.alertItems(true, band, seen).map((i: { key: string }) => i.key), [band[0].key]);
});
