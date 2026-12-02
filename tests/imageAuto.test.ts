// 이미지 위임 "항상 허용" 화면 — 실제 컴포넌트를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 켜기 창: Rust 가 준 경고 전문(5가지 + 모든 세션의 더 강한 경고)과 확인 문구를 보이고, 문구를 치기 전에는 [항상 허용 켜기]가 꺼져 있다
// 2) [켜기] 조건(canEnable): 문구 정확히 · 세션 하나면 고른 세션 · 경고를 받았음 · 진행 중 아님
// 3) 메인 창 띠: 켜짐·멈춤일 때만, [끄기]가 늘 있다
// 4) 설정 영역: 꺼짐이면 [켜기…](이미지 위임이 꺼져 있으면 못 누름), 켜짐이면 [끄기] · 최근 자동 처리 · 결과 폴더 열기
// 5) 허용 창은 항상 허용이 켜져 있는데 허용 창으로 온 까닭을 보인다 · 설정 검색 색인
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
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let M: any;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let D: any;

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
  M = await vite.ssrLoadModule("/src/imageAuto.ts");
  D = {
    dialog: (await vite.ssrLoadModule("/src/components/ImageAutoDialog.tsx")).ImageAutoDialog,
    bar: (await vite.ssrLoadModule("/src/components/ImageAutoBar.tsx")).ImageAutoBarView,
    block: (await vite.ssrLoadModule("/src/components/Settings.tsx")).AutoAllowBlock,
    req: (await vite.ssrLoadModule("/src/components/ImageRequestDialog.tsx")).ImageRequestDialog,
    blocks: (await vite.ssrLoadModule("/src/settingsIndex.ts")).SETTINGS_BLOCKS,
  };
});
after(async () => {
  await vite?.close();
});

const noop = () => {};
const WARN = {
  strong: null,
  loose: [] as string[],
  lines: [
    "켜 두는 동안 고른 세션이 만드는 이미지 요청은 모두 허용 창 없이 바로 Codex 로 실행됩니다 — ChatGPT 구독 사용량을 씁니다.",
    "요청 한 건마다 구독 사용량이 줄어듭니다. 구독 한도를 넘으면 OpenAI 계정 설정에 따라 추가 요금이 청구될 수 있으며, 이 앱은 청구 여부를 알 수 없습니다.",
    "세션이 웹 페이지·파일에서 읽은 지시에 속아 엉뚱한 이미지를 계속 만들 수 있습니다. 실행 전에 요청 글을 사람이 보지 않습니다.",
    "비밀 값·개인정보가 요청 글에 섞여도 걸러지지 않을 수 있습니다 — 앱은 흔한 형식만 검사하고, 요청 글은 OpenAI 로 전송됩니다.",
    "만든 이미지는 이 PC 의 앱 데이터 폴더(attachments/images)에 쌓이고 저절로 지워지지 않습니다.",
  ],
  limits: "유효 기간이 지나면 저절로 꺼지고 알립니다. 자동 처리는 오늘 15회 · 1분에 3회까지이고, 5분 안에 8회를 넘으려 하면 멈춥니다.",
  phrase: "항상 허용",
};
const SESS = [
  { id: "sess-a-000000001", name: "디자인 세션", live: true, last_at: null },
  { id: "sess-b-000000002", name: "", live: false, last_at: null },
];
const status = (o: Record<string, unknown>) => ({
  on: true, paused: null, pause_text: null, all: false, session_id: "sess-a-000000001", session_name: "디자인 세션",
  since_ms: 0, until_ms: 3_600_000, span: "1h", cap: 15, used_today: 2, daily_cap: 30, per_min: 3, burst_n: 8, burst_min: 5,
  spans: ["1h", "8h", "today"], caps: [5, 10, 15, 20, 30], cap_default: 15, recent: [], ...o,
});

test("켜기 창: 경고 다섯 가지 전문·확인 문구를 보이고 문구 전에는 [항상 허용 켜기]가 꺼져 있다", () => {
  const html = render(h(D.dialog, { preset: { warning: WARN, sessions: SESS }, onClose: noop, onEnabled: noop, toast: noop }));
  for (const l of WARN.lines) assert.ok(html.includes(l), l);
  assert.ok(html.includes(WARN.limits));
  assert.ok(html.includes("「항상 허용」를 그대로 입력하세요") && html.includes("붙여넣기는 받지 않습니다"));
  assert.match(html, /<button class="btn danger" disabled=""[^>]*>항상 허용 켜기<\/button>/);
  assert.ok(html.includes('role="alertdialog"') && html.includes('aria-modal="true"'));
  for (const s of ["이 세션만", "모든 세션", "1시간", "8시간", "오늘 하루(자정까지)", "15회", "디자인 세션 · 열림", "세션 sess-b"]) assert.ok(html.includes(s), s);
  assert.ok(!html.includes(">영구<") && !html.includes("24시간"), "영구·임의 기간 없음");
});

test("모든 세션: 더 강한 경고와 더 긴 확인 문구", () => {
  const warn = { ...WARN, strong: "모든 세션: 지금 열린 세션과 앞으로 여는 세션 — … — 의 이미지 요청이 모두 확인 없이 실행됩니다.", phrase: "모든 세션 항상 허용" };
  const html = render(h(D.dialog, { initial: { all: true }, preset: { warning: warn, sessions: SESS }, onClose: noop, onEnabled: noop, toast: noop }));
  assert.ok(html.includes("앞으로 여는 세션"));
  assert.ok(html.includes("「모든 세션 항상 허용」"));
  assert.ok(!html.includes("auto-session"), "모든 세션이면 세션 고르기 없음");
});

test("[켜기] 조건 — 문구 정확히 · 세션 고름 · 경고 받음 · 진행 중 아님", () => {
  const base = { all: false, sessionId: "sess-a-000000001", typed: "항상 허용", phrase: "항상 허용", warned: true, busy: false };
  assert.equal(M.canEnable(base), true);
  assert.equal(M.canEnable({ ...base, typed: "  항상 허용 " }), true, "앞뒤 공백만 무시");
  for (const typed of ["", "항상허용", "항상 허용함", "allow", "모든 세션 항상 허용"]) assert.equal(M.canEnable({ ...base, typed }), false, typed);
  assert.equal(M.canEnable({ ...base, sessionId: "" }), false, "세션 하나면 세션을 골라야");
  assert.equal(M.canEnable({ ...base, all: true, sessionId: "", phrase: "모든 세션 항상 허용", typed: "모든 세션 항상 허용" }), true);
  assert.equal(M.canEnable({ ...base, all: true, sessionId: "", phrase: "모든 세션 항상 허용", typed: "항상 허용" }), false);
  assert.equal(M.canEnable({ ...base, warned: false }), false, "경고를 그리기 전에는 못 켠다");
  assert.equal(M.canEnable({ ...base, busy: true }), false);
  assert.equal(M.phraseMatches("", ""), false, "빈 문구로는 켜지지 않는다");
});

test("띠 한 줄 · 남은 시간", () => {
  assert.equal(M.leftText(30_000), "1분 미만");
  assert.equal(M.leftText(42 * 60_000), "42분");
  assert.equal(M.leftText(7 * 3_600_000 + 5 * 60_000), "7시간 5분");
  assert.equal(M.leftText(8 * 3_600_000), "8시간");
  assert.equal(M.barLine(status({}), 0), "이미지 항상 허용 켜짐 — 디자인 세션 세션 · 1시간 남음 · 오늘 자동 2/15");
  assert.equal(M.barLine(status({ all: true }), 3_000_000), "이미지 항상 허용 켜짐 — 모든 세션 · 10분 남음 · 오늘 자동 2/15");
  assert.equal(M.barLine(status({ paused: "burst" }), 0), "이미지 항상 허용 멈춤 — 5분 안 자동 처리가 8회를 넘으려 함 · 새 요청은 허용 창으로");
  assert.equal(M.barLine(status({ paused: "cap" }), 0), "이미지 항상 허용 멈춤 — 오늘 자동 상한 15회에 닿음 · 새 요청은 허용 창으로");
  assert.equal(M.barLine(status({ on: false }), 0), "");
});

test("메인 창 띠는 켜짐·멈춤일 때만 — [끄기]가 늘 있다", () => {
  assert.equal(render(h(D.bar, { status: null, now: 0, onOff: noop, onOpen: noop })), "");
  assert.equal(render(h(D.bar, { status: status({ on: false }), now: 0, onOff: noop, onOpen: noop })), "");
  const on = render(h(D.bar, { status: status({}), now: 0, onOff: noop, onOpen: noop }));
  assert.ok(on.includes('class="auto-bar"') && on.includes("이미지 항상 허용 켜짐"));
  assert.match(on, /<button class="btn danger">끄기<\/button>/);
  assert.ok(on.includes("자동 처리 보기"));
  const paused = render(h(D.bar, { status: status({ paused: "burst" }), now: 0, onOff: noop, onOpen: noop }));
  assert.ok(paused.includes('class="auto-bar paused"') && paused.includes(">끄기<"));
});

test("설정 영역 — 꺼짐/켜짐/멈춤의 단추와 최근 자동 처리", () => {
  const off = render(h(D.block, { toast: noop, featureOn: true, preset: status({ on: false }) }));
  assert.ok(off.includes('data-set-id="image-auto"') && off.includes("꺼짐"));
  assert.match(off, /<button class="btn">항상 허용 켜기…<\/button>/);
  assert.ok(off.includes("항상 허용으로 처리한 요청이 없습니다"));
  const noFeature = render(h(D.block, { toast: noop, featureOn: false, preset: status({ on: false }) }));
  assert.match(noFeature, /<button class="btn" disabled=""[^>]*>항상 허용 켜기…<\/button>/);
  const recent = [
    { id: "a".repeat(16), session_name: "디자인 세션", state: "done", decided_ms: 0, finished_ms: 1, prompt: "오크색 노트북", files: ["/x/hero.png"], error: null },
    { id: "b".repeat(16), session_name: "디자인 세션", state: "failed", decided_ms: 0, finished_ms: 1, prompt: "실패한 그림", files: [], error: "시간 초과" },
  ];
  const on = render(h(D.block, { toast: noop, featureOn: true, preset: status({ recent }) }));
  assert.ok(on.includes("켜짐 — 디자인 세션 세션 · 1시간"));
  assert.match(on, /<button class="btn danger">끄기<\/button>/);
  assert.ok(!on.includes("항상 허용 켜기…"));
  assert.ok(on.includes("오크색 노트북") && on.includes("완료") && on.includes("실패한 그림 — 시간 초과"));
  assert.match(on, /<button class="btn small">결과 폴더 열기<\/button>/);
  assert.match(on, /<button class="btn small" disabled="">결과 폴더 열기<\/button>/, "파일이 없으면 못 누름");
  const paused = render(h(D.block, { toast: noop, featureOn: true, preset: status({ paused: "cap", pause_text: "오늘 자동 처리 상한(15회)에 닿았습니다" }) }));
  assert.ok(paused.includes("멈춤 — 오늘 자동 처리 상한(15회)") && paused.includes("다시 켜기…") && paused.includes(">끄기<"));
});

test("허용 창은 항상 허용이 켜져 있는데 허용 창으로 온 까닭을 보인다 · 설정 색인", () => {
  const job = {
    id: "0123456789abcdef", session_id: "sess-x", session_name: "다른 세션", verified: true, prompt: "그림", size: "auto", out_name: "image",
    state: "pending", created_ms: Date.now(), files: [], error: null, notify: "", gate: null, billing: "b", route: "r", privacy: "p",
    auto_note: "항상 허용 대상(디자인 세션)이 아닌 세션이라 직접 확인합니다",
  };
  const html = render(h(D.req, { jobs: [job], toast: noop, onChanged: noop }));
  assert.ok(html.includes("항상 허용: 항상 허용 대상(디자인 세션)이 아닌 세션이라 직접 확인합니다"));
  const plain = render(h(D.req, { jobs: [{ ...job, auto_note: undefined }], toast: noop, onChanged: noop }));
  assert.ok(!plain.includes("auto-note"));
  const b = D.blocks.find((x: { id: string }) => x.id === "image");
  assert.ok(b.subs.some((s: { id: string }) => s.id === "image-auto"));
});

test("무기한·무제한·과속 방지 끄기 — 고를 때만, 눈에 띄는 경고와 띠 표시(NaN 없음)", () => {
  const base = { preset: { warning: WARN, sessions: SESS }, onClose: noop, onEnabled: noop, toast: noop };
  const plain = render(h(D.dialog, base));
  for (const s of ["무기한([끄기]를 누를 때까지)", ">무제한<", "과속 방지 끄기"]) assert.ok(plain.includes(s), s);
  assert.match(plain, /<option value="15" selected="">15회<\/option>/, "기본 상한 15 그대로");
  assert.match(plain, /<input type="checkbox"\/>과속 방지 끄기/, "과속 방지는 기본 켬(끄기 상자 비어 있음)");
  assert.ok(!plain.includes("auto-rate-warn") && !plain.includes("auto-loose-note") && !plain.includes("auto-warn-loose"));
  const loose = [
    "무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다(고른 범위 안 — 개인정보·경로 꼴 검사, 세션 확인, 하루 실행 상한 30회는 그대로입니다).",
    "과속 방지 끄기: 짧은 시간에 요청이 몰려도 멈추지 않습니다. 루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다.",
  ];
  // 조합마다 그 경고만
  const rateOnly = render(h(D.dialog, { ...base, initial: { rateOff: true } }));
  assert.ok(rateOnly.includes("auto-rate-warn") && rateOnly.includes("루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다") && !rateOnly.includes("auto-loose-note"));
  const foreverOnly = render(h(D.dialog, { ...base, initial: { span: "forever" } }));
  assert.ok(foreverOnly.includes("auto-loose-note") && foreverOnly.includes("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다") && !foreverOnly.includes("auto-rate-warn"));
  assert.match(foreverOnly, /checked=""\/>무기한\(\[끄기\]를 누를 때까지\)/);
  const capOnly = render(h(D.dialog, { ...base, initial: { cap: "none" } }));
  assert.ok(capOnly.includes("auto-loose-note"));
  assert.match(capOnly, /<option value="none" selected="">무제한<\/option>/);
  const all = render(h(D.dialog, { ...base, preset: { warning: { ...WARN, loose }, sessions: SESS }, initial: { span: "forever", cap: "none", rateOff: true } }));
  for (const l of loose) assert.ok(all.includes(l), l);
  assert.ok(all.includes("auto-warn-loose"));
  assert.match(all, /<button class="btn danger" disabled=""[^>]*>항상 허용 켜기<\/button>/, "문구를 치기 전엔 켜지지 않는다");
  assert.equal(M.isLoose({ span: "1h", cap: 15, rateOff: false }), false);
  for (const o of [{ span: "forever", cap: 15, rateOff: false }, { span: "1h", cap: "none", rateOff: false }, { span: "1h", cap: 15, rateOff: true }]) assert.equal(M.isLoose(o), true);
  // 띠 · 설정 상태 한 줄
  const wide = status({ span: "forever", until_ms: null, cap: null, rate_off: true });
  assert.equal(M.barLine(wide, 0), "이미지 항상 허용 켜짐 — 디자인 세션 세션 · 무기한 · 오늘 자동 2/무제한 · 과속 방지 꺼짐");
  assert.equal(M.statusLine(wide, 0), "켜짐 — 디자인 세션 세션 · 무기한([끄기]를 누를 때까지) · 오늘 자동 2/무제한 · 과속 방지 꺼짐");
  assert.equal(M.barLine(status({ cap: null }), 0), "이미지 항상 허용 켜짐 — 디자인 세션 세션 · 1시간 남음 · 오늘 자동 2/무제한");
  assert.equal(M.barLine(status({ rate_off: true }), 0), "이미지 항상 허용 켜짐 — 디자인 세션 세션 · 1시간 남음 · 오늘 자동 2/15 · 과속 방지 꺼짐");
  assert.equal(M.statusLine(status({}), 0), "켜짐 — 디자인 세션 세션 · 1시간 · 1시간 남음 · 오늘 자동 2/15", "기본은 예전 글 그대로");
  const bar = render(h(D.bar, { status: wide, now: Date.now(), onOff: noop, onOpen: noop }));
  assert.ok(bar.includes("과속 방지 꺼짐") && bar.includes("무기한") && !bar.includes("NaN") && !bar.includes("null"));
  // 설정 영역: 무기한·무제한 경고가 늘 보이고, 다시 켜기 창은 무제한을 이어받는다
  const block = render(h(D.block, { toast: noop, featureOn: true, preset: wide }));
  assert.ok(block.includes("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다") && block.includes("과속 방지 꺼짐"));
  const tagged = D.blocks.find((x: { id: string }) => x.id === "image").subs.find((x: { id: string }) => x.id === "image-auto");
  assert.ok(["무기한", "무제한", "과속"].every((k) => tagged.keywords.includes(k)));
});
