// 모델 호출 하루 한도 설정 시험 — `npm test`.
// 1) 입력 검증 · "제한 없음" 확인 창(취소하면 저장하지 않음) · 기본값으로 되돌리기 · 표시("오늘 37/100회" / "오늘 37회")
// 2) 실제 DailyCap.tsx 를 Vite SSR 로 서버 렌더해 첫 화면을 본다(새 의존성 없음 — turncardUi.test.ts 와 같은 방법)
// 3) Rust(llm.rs)와 같은 규칙인지 — 최댓값 · "제한 없음" 저장값 · 설정 검색 칸 이름
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { applyCap, CAP_UNLIMITED, capSavedMessage, capUsage, checkCapInput, unlimitedConfirm } from "../src/dailyCap.ts";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let vite: ViteDevServer;
let DailyCap: (p: unknown) => unknown;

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
  DailyCap = (await vite.ssrLoadModule("/src/components/DailyCap.tsx")).DailyCap;
});
after(async () => {
  await vite?.close();
});

const MAX = 5000;

test("표시 — 한도가 있으면 '오늘 37/100회', 제한 없음이면 '오늘 37회'", () => {
  assert.equal(capUsage(37, 100), "오늘 37/100회");
  assert.equal(capUsage(0, 150), "오늘 0/150회");
  assert.equal(capUsage(37, null), "오늘 37회");
});

test("입력 검증 — 1~5,000 정수만, 앞자리 0 은 정리", () => {
  assert.deepEqual(checkCapInput("300", MAX), { value: "300" });
  assert.deepEqual(checkCapInput(" 1 ", MAX), { value: "1" });
  assert.deepEqual(checkCapInput("5000", MAX), { value: "5000" });
  assert.deepEqual(checkCapInput("007", MAX), { value: "7" });
  for (const bad of ["", " ", "0", "-1", "5001", "1e3", "3.5", "+5", "abc", "unlimited", "99999999999", "１０"]) {
    const r = checkCapInput(bad, MAX);
    assert.ok("error" in r, `${JSON.stringify(bad)} 를 받아들였다`);
    assert.match(r.error, /1~5,000회/);
  }
});

test("저장 — 숫자는 검증 뒤 저장, 틀리면 확인 창도 저장도 없음", async () => {
  const saved: string[] = [];
  const asked: string[] = [];
  const o = { max: MAX, name: "응답 요약", confirm: (m: string) => (asked.push(m), true), save: async (v: string) => void saved.push(v) };
  assert.deepEqual(await applyCap({ kind: "number", text: "250" }, o), { saved: "250" });
  assert.deepEqual(await applyCap({ kind: "number", text: "0" }, o), { error: "하루 호출 한도는 1~5,000회 사이의 정수로 넣으세요" });
  assert.deepEqual(await applyCap({ kind: "number", text: "-3" }, o), { error: "하루 호출 한도는 1~5,000회 사이의 정수로 넣으세요" });
  assert.deepEqual(saved, ["250"]);
  assert.deepEqual(asked, [], "숫자에는 확인 창을 띄우지 않는다");
});

test("제한 없음 — 확인 창(합니다체 한 줄)을 거쳐야 저장, 취소하면 저장하지 않음", async () => {
  const saved: string[] = [];
  const asked: string[] = [];
  let answer = false;
  const o = { max: MAX, name: "이력 검색·태그 제안", confirm: (m: string) => (asked.push(m), answer), save: async (v: string) => void saved.push(v) };
  assert.deepEqual(await applyCap({ kind: "unlimited" }, o), { cancelled: true });
  assert.deepEqual(saved, [], "취소하면 저장하지 않는다");
  answer = true;
  assert.deepEqual(await applyCap({ kind: "unlimited" }, o), { saved: CAP_UNLIMITED });
  assert.deepEqual(saved, ["unlimited"]);
  assert.equal(asked.length, 2);
  assert.equal(asked[0], unlimitedConfirm("이력 검색·태그 제안"));
  assert.match(asked[0], /구독 사용량이 쓰입니다\. 계속하시겠습니까\?$/);
  assert.ok(!asked[0].includes("\n"), "한 줄 안내");
});

test("기본값으로 되돌리기 — 빈 값을 저장(Rust 가 키를 지운다), 알림 문구", async () => {
  const saved: string[] = [];
  const o = { max: MAX, name: "응답 요약", confirm: () => assert.fail("확인 창 없음"), save: async (v: string) => void saved.push(v) };
  assert.deepEqual(await applyCap({ kind: "default" }, o), { saved: "" });
  assert.deepEqual(saved, [""]);
  assert.equal(capSavedMessage("", 150), "하루 호출 한도를 기본값(150회)으로 되돌렸습니다");
  assert.equal(capSavedMessage("unlimited", 100), "하루 호출 한도를 없앴습니다 — 호출한 만큼 구독 사용량이 쓰입니다");
  assert.equal(capSavedMessage("2500", 100), "하루 호출 한도를 2,500회로 바꿨습니다");
});

const props = (o: Record<string, unknown>) => ({
  id: "history-cap",
  name: "이력 검색·태그 제안",
  calls: 37,
  cap: 100,
  def: 100,
  max: MAX,
  note: "요청 태그 제안과 함께 셉니다",
  save: async () => {},
  onDone: () => {},
  onError: () => {},
  ...o,
});

test("화면 — 한도가 있을 때: 숫자 칸에 지금 값, 제한 없음 꺼짐, 오늘 37/100회, 기본값이면 되돌리기 꺼짐", () => {
  const html = render(h(DailyCap, props({})));
  assert.match(html, /data-set-id="history-cap"/);
  assert.match(html, /오늘 37\/100회 사용 — 요청 태그 제안과 함께 셉니다/);
  assert.match(html, /<input[^>]*type="number"[^>]*value="100"/);
  assert.doesNotMatch(html, /type="checkbox"[^>]*checked/);
  assert.match(html, /<button[^>]*disabled=""[^>]*>기본값\(100회\)으로/);
  // 기본이 아닌 값이면 되돌리기를 누를 수 있다
  const custom = render(h(DailyCap, props({ cap: 300 })));
  assert.match(custom, /오늘 37\/300회/);
  assert.match(custom, /<button class="btn">기본값\(100회\)으로/);
});

test("화면 — 제한 없음일 때: 체크됨, 숫자 칸 꺼짐, '오늘 37회'(분모 없음)", () => {
  const html = render(h(DailyCap, props({ id: "digest-cap", name: "응답 요약", cap: null, def: 150 })));
  assert.match(html, /data-set-id="digest-cap"/);
  assert.match(html, /type="checkbox"[^>]*checked=""/);
  assert.match(html, /<input[^>]*type="number"[^>]*disabled=""/);
  assert.match(html, /오늘 37회 사용 · 제한 없음/);
  assert.doesNotMatch(html, /37\//);
  assert.match(html, /<button class="btn">기본값\(150회\)으로/);
});

test("Rust 와 같은 규칙 — 최댓값 · 제한 없음 저장값 · 기본값 · 설정 칸 이름", () => {
  const llm = read("src-tauri/src/llm.rs");
  const digest = read("src-tauri/src/digest.rs");
  assert.match(llm, /pub const CAP_MAX: i64 = 5_000;/);
  assert.match(llm, new RegExp(`pub const CAP_UNLIMITED: &str = "${CAP_UNLIMITED}";`));
  assert.match(llm, /pub const DAILY_CAP: i64 = 100;/);
  assert.match(digest, /pub const DAILY_CAP: i64 = 150;/);
  // 설정 검색 색인 ↔ 화면의 칸 이름
  const index = read("src/settingsIndex.ts");
  const screen = read("src/components/ClearSettings.tsx");
  for (const id of ["history-cap", "digest-cap"]) {
    assert.ok(index.includes(`id: "${id}"`), `색인에 ${id}`);
    assert.ok(screen.includes(`id="${id}"`), `화면에 ${id}`);
  }
  // 두 한도는 따로 저장된다(서로 다른 명령)
  assert.match(screen, /api\.historySet\("daily_cap", v\)/);
  assert.match(screen, /api\.digestSetCap\(v\)/);
});
