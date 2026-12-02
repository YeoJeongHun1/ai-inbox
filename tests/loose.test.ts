// 제한 풀기 화면 — 실제 컴포넌트를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 켜기 창(이미지·작업): [모두 제한 없음] · 더 풀기(개인정보 검사 끄기 · 확인 안 된 세션 · 쓰기 범위 · Codex 요청) · 기능의 제한 풀기(하루·열린 요청 상한 ·
//    API 키 과금 · 위임 깊이)가 보이고, 고른 것마다 사실 한 줄(경로가 다름 · API 요금 · 루프)이 붙는다. 확인 문구 전에는 [켜기]가 꺼져 있다
// 2) 설정: 제한 풀기 칸이 지금 값으로 · 지금 푼 것 경고 줄 · 저장 안내(복원 거절) · [모두 제한 없음]
// 3) 띠·상태 한 줄: 푼 것의 이름 · 모두 풀면 "제한 없음" — 옛 응답(칸 없음)은 예전 글 그대로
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
let X: Record<string, any>;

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
  const DS = await vite.ssrLoadModule("/src/components/DelegateSettings.tsx");
  X = {
    L: await vite.ssrLoadModule("/src/loose.ts"),
    I: await vite.ssrLoadModule("/src/imageAuto.ts"),
    D: await vite.ssrLoadModule("/src/delegate.ts"),
    imgDlg: (await vite.ssrLoadModule("/src/components/ImageAutoDialog.tsx")).ImageAutoDialog,
    imgBlock: (await vite.ssrLoadModule("/src/components/Settings.tsx")).AutoAllowBlock,
    dlgDlg: DS.DelegateAutoDialog,
    dlgBlock: DS.DelegateAutoBlock,
  };
});
after(async () => {
  await vite?.close();
});

const noop = () => {};
const IWARN = { strong: null, loose: ["(Rust 경고 줄)"], lines: ["줄"], limits: "제한", phrase: "항상 허용" };
const DWARN = { strong: ["강한 경고"], loose: ["(Rust 경고 줄)"], lines: ["줄"], limits: "제한", phrase: "작업 항상 허용" };
const LIM0 = { daily_off: false, open_off: false, api_key: false, depth: 1 };
const ALL = { daily_off: true, open_off: true, api_key: true, depth: 0 };

test("loose.ts — 기본값 · 이름 · 모두 풀었나 · 고른 값 되살리기 · 프리셋", () => {
  const { L } = X;
  assert.deepEqual(L.limitsOf(undefined), LIM0, "옛 응답(칸 없음)은 기본값");
  assert.deepEqual(L.limitsOf({ daily_off: true }), { ...LIM0, daily_off: true });
  assert.equal(L.depthLabel(0), "무제한");
  assert.equal(L.depthLabel(1), "1단계(다시 맡기지 못함)");
  assert.equal(L.depthLabel(3), "3단계");
  assert.ok(!L.limitsLoose(LIM0, true) && L.limitsLoose({ ...LIM0, depth: 2 }, true) && !L.limitsLoose({ ...LIM0, depth: 2 }, false), "이미지는 깊이를 보지 않는다");
  assert.deepEqual(L.looseNames({ screen_off: true, write_in: true, limits: { ...LIM0, api_key: true, depth: 0 } }, true), ["개인정보 검사 꺼짐", "쓰기 범위 포함", "API 키 과금 허용", "위임 깊이 무제한"]);
  assert.deepEqual(L.looseNames({ write_in: true, codex_in: true, limits: { ...LIM0, depth: 0 } }, false), [], "이미지에는 작업만의 칸이 없다");
  const img = { until_ms: null, cap: null, rate_off: true, screen_off: true, unverified_in: true, limits: ALL };
  assert.ok(L.allLoose(img, false));
  assert.ok(!L.allLoose({ ...img, rate_off: false }, false));
  assert.ok(!L.allLoose(img, true), "작업은 파일·쓰기·Codex 요청·깊이까지");
  assert.ok(L.allLoose({ ...img, files: true, write_in: true, codex_in: true }, true));
  assert.equal(L.looseTail(img, false), " · 제한 없음");
  assert.equal(L.looseTail({ until_ms: 1, cap: 5, rate_off: false }, false), "", "고른 것이 없으면 꼬리 없음");
  assert.equal(L.pickToDialog(null), undefined);
  assert.deepEqual(L.pickToDialog({ all: false, session_id: "s1", span: "8h", cap: null, rate_off: true, screen_off: false, unverified_in: true, files: false, write_in: true, codex_in: false }), {
    all: false, sessionId: "s1", span: "8h", cap: "none", rateOff: true, screenOff: false, unverifiedIn: true, files: false, writeIn: true, codexIn: false,
  });
  assert.deepEqual(L.presetPick(true), { all: true, sessionId: "", span: "forever", cap: "none", rateOff: true, screenOff: true, unverifiedIn: true, files: true, writeIn: true, codexIn: true });
  assert.equal(L.presetPick(false).writeIn, false);
});

test("이미지 켜기 창 — [모두 제한 없음] · 더 풀기 · 제한 풀기 칸과 고른 것의 사실 한 줄", () => {
  const base = { preset: { warning: IWARN, sessions: [] }, onClose: noop, onEnabled: noop, toast: noop };
  const plain = render(h(X.imgDlg, base));
  for (const s of ["모두 제한 없음", "개인정보 검사 끄기", "확인 안 된 세션 포함", "하루 실행 상한(30회) 없음", "열린 요청 상한(세션당 3 · 전체 10) 없음", "API 키 과금 허용 — Codex 가"]) {
    assert.ok(plain.includes(s), s);
  }
  assert.ok(!plain.includes("쓰기 범위 포함") && !plain.includes("위임 깊이"), "이미지에는 작업만의 칸이 없다");
  assert.ok(!plain.includes("loose-fact") && !plain.includes("auto-warn-loose"), "고르기 전엔 사실 줄·경고 줄 없음");
  assert.match(plain, /<button class="btn danger" disabled=""[^>]*>항상 허용 켜기<\/button>/);
  // 개인정보 검사 끄기 — 외부 서비스로 나갈 수 있다 · 폰↔PC 암호화와 다른 경로(한 줄)
  const screen = render(h(X.imgDlg, { ...base, initial: { screenOff: true } }));
  assert.ok(screen.includes("이미지를 처리하는 외부 서비스(ChatGPT)로 나갈 수 있습니다") && screen.includes("폰↔PC 사이의 암호화와는 다른 경로"));
  assert.ok(screen.includes("auto-warn-loose"), "Rust 경고 줄도 붙는다");
  // API 키 과금 허용 — 요금 사실
  const key = render(h(X.imgDlg, { ...base, initial: { limits: { ...LIM0, api_key: true } } }));
  assert.ok(key.includes("API 요금이 청구될 수 있고") && key.includes("키 값을 읽거나 기록하지 않습니다"));
  // 지난번 고른 값으로 미리 채움 — 모든 세션 · 무기한 · 무제한 · 체크된 칸
  const last = render(h(X.imgDlg, { ...base, initial: { all: true, span: "forever", cap: "none", rateOff: true, screenOff: true, unverifiedIn: true, limits: { ...ALL, depth: 1 } } }));
  assert.match(last, /checked=""\/>무기한\(\[끄기\]를 누를 때까지\)/);
  assert.match(last, /<option value="none" selected="">무제한<\/option>/);
  assert.equal((last.match(/type="checkbox" checked=""/g) ?? []).length, 6, "과속 방지 · 개인정보 · 미확인 · 하루 · 열린 요청 · API 키");
  assert.match(last, /<button class="btn danger" disabled=""[^>]*>항상 허용 켜기<\/button>/, "모두 풀어도 확인 문구 전에는 켜지지 않는다");
});

test("작업 켜기 창 — 쓰기 범위 · Codex 요청 · 위임 깊이(무제한이면 루프 경고)", () => {
  const base = { preset: { warning: DWARN, sessions: [] }, onClose: noop, onEnabled: noop, toast: noop };
  const plain = render(h(X.dlgDlg, base));
  for (const s of ["모두 제한 없음", "쓰기 범위 포함", "Codex 요청 포함", "하루 실행 상한(20회) 없음", "열린 요청 상한(세션당 2 · 전체 6) 없음", "API 키 과금 허용 — Codex·Claude Code 가", "위임 깊이"]) {
    assert.ok(plain.includes(s), s);
  }
  for (const o of ["1단계(다시 맡기지 못함)", "2단계", "3단계", "무제한"]) assert.ok(plain.includes(`>${o}</option>`), o);
  assert.match(plain, /<option value="1" selected="">1단계/, "기본 깊이 1");
  assert.ok(!plain.includes("루프를 막는 장치가 없습니다") && !plain.includes("auto-warn-loose"));
  const loop = render(h(X.dlgDlg, { ...base, initial: { limits: { ...LIM0, depth: 0 } } }));
  assert.ok(loop.includes("두 AI 가 서로 끝없이 위임하는 루프를 막는 장치가 없습니다") && loop.includes("auto-warn-loose"));
  assert.match(loop, /<option value="0" selected="">무제한<\/option>/);
  const screen = render(h(X.dlgDlg, { ...base, initial: { screenOff: true } }));
  assert.ok(screen.includes("작업 위임을 처리하는 외부 서비스(ChatGPT·Claude)로 나갈 수 있습니다") && screen.includes("폰↔PC"));
  const all = render(h(X.dlgDlg, { ...base, initial: { all: true, files: true, span: "forever", cap: "none", rateOff: true, screenOff: true, unverifiedIn: true, writeIn: true, codexIn: true, limits: ALL } }));
  assert.equal((all.match(/type="checkbox" checked=""/g) ?? []).length, 8, "과속 · 개인정보 · 미확인 · 쓰기 · Codex · 하루 · 열린 요청 · API 키");
  assert.match(all, /<button class="btn danger" disabled=""[^>]*>작업 항상 허용 켜기<\/button>/);
});

const istatus = (o: Record<string, unknown>) => ({
  on: false, paused: null, pause_text: null, all: false, session_id: "", session_name: "", since_ms: 0, until_ms: 0, span: "", cap: 15, rate_off: false,
  used_today: 0, daily_cap: 30, per_min: 3, burst_n: 8, burst_min: 5, spans: ["1h", "8h", "today", "forever"], caps: [5, 10, 15, 20, 30], cap_default: 15, recent: [],
  limits: LIM0, loose: [], last: null, persist: { ok: true, kind: "", note: null }, open_per_session: 3, open_total: 10, ...o,
});

test("설정 — 제한 풀기 칸(지금 값) · 지금 푼 것 · 저장 안내 · [모두 제한 없음]", () => {
  const off = render(h(X.imgBlock, { toast: noop, featureOn: true, preset: istatus({}) }));
  assert.ok(off.includes("모두 제한 없음") && off.includes('data-set-id="image-limits"') && off.includes("하루 실행 상한(30회) 없음"));
  assert.ok(!off.includes("loose-now") && !off.includes("persist-note"), "푼 것·안내가 없으면 그리지 않는다");
  const lines = ["하루 실행 상한 없음: 하루 30회를 넘어도 실행합니다 — 실행한 만큼 구독 사용량(또는 API 요금)이 나갑니다."];
  const loose = render(h(X.imgBlock, { toast: noop, featureOn: true, preset: istatus({ limits: { ...LIM0, daily_off: true }, loose: lines }) }));
  assert.ok(loose.includes("loose-now") && loose.includes(lines[0]) && loose.includes("지금 푼 것"));
  assert.match(loose, /<input type="checkbox" checked=""\/>하루 실행 상한\(30회\) 없음/);
  const note = render(h(X.imgBlock, { toast: noop, featureOn: true, preset: istatus({ persist: { ok: true, kind: "keychain", note: "저장된 항상 허용 설정이 바뀐 흔적이 있어 꺼 두었습니다 — 필요하면 다시 켜세요" } }) }));
  assert.ok(note.includes("persist-note") && note.includes("바뀐 흔적이 있어 꺼 두었습니다") && note.includes(">닫기<"));
  // 켜짐 + 모두 풀림 — 상태 한 줄 끝에 "제한 없음"
  const wide = istatus({ on: true, all: true, session_name: "모든 세션", span: "forever", until_ms: null, cap: null, rate_off: true, screen_off: true, unverified_in: true, limits: { ...ALL, depth: 1 } });
  const on = render(h(X.imgBlock, { toast: noop, featureOn: true, preset: wide }));
  assert.ok(on.includes("켜짐 — 모든 세션 · 무기한([끄기]를 누를 때까지) · 오늘 자동 0/무제한 · 과속 방지 꺼짐 · 제한 없음"));
  // 작업: 깊이 칸이 지금 값으로
  const dst = { ...istatus({ daily_cap: 20, open_per_session: 2, open_total: 6, caps: [3, 5, 10], cap_default: 5, spans: ["1h", "8h", "forever"] }), files: false, depths: [1, 2, 3, 0], limits: { ...LIM0, depth: 3 } };
  const d = render(h(X.dlgBlock, { toast: noop, featureOn: true, preset: dst }));
  assert.ok(d.includes('data-set-id="delegate-limits"') && d.includes("모두 제한 없음"));
  assert.match(d, /<option value="3" selected="">3단계<\/option>/);
});

test("띠·상태 한 줄 — 푼 것의 이름 · 옛 응답은 예전 글", () => {
  const { I, D } = X;
  const s = { on: true, paused: null, all: false, session_name: "디자인", until_ms: 3_600_000, span: "1h", cap: 15, rate_off: false, used_today: 2, burst_n: 8, burst_min: 5, pause_text: null };
  assert.equal(I.barLine(s, 0), "이미지 항상 허용 켜짐 — 디자인 세션 · 1시간 남음 · 오늘 자동 2/15", "칸이 없는 옛 응답");
  assert.equal(I.barLine({ ...s, screen_off: true, limits: { ...LIM0, api_key: true } }, 0), "이미지 항상 허용 켜짐 — 디자인 세션 · 1시간 남음 · 오늘 자동 2/15 · 개인정보 검사 꺼짐 · API 키 과금 허용");
  const ds = { on: true, paused: null, all: true, files: true, session_name: "", until_ms: null, span: "forever", cap: null, rate_off: true, used_today: 1, burst_n: 5, burst_min: 10, pause_text: null };
  assert.equal(D.dautoBarLine({ ...ds, write_in: true, limits: { ...LIM0, depth: 2 } }, 0), "작업 항상 허용 켜짐 — 모든 세션 · 글·파일 · 무기한 · 오늘 자동 1/무제한 · 과속 방지 꺼짐 · 쓰기 범위 포함 · 위임 깊이 2단계");
  const full = { ...ds, screen_off: true, unverified_in: true, write_in: true, codex_in: true, limits: ALL };
  assert.equal(D.dautoStatusLine(full, 0), "켜짐 — 모든 세션 · 글·파일 · 무기한([끄기]를 누를 때까지) · 오늘 자동 1/무제한 · 과속 방지 꺼짐 · 제한 없음");
  assert.ok(!D.dautoBarLine(full, 0).includes("NaN") && !D.dautoBarLine(full, 0).includes("undefined"));
  // isLoose: 더 푼 것·제한 풀기만 골라도 경고 줄을 보인다
  assert.ok(I.isLoose({ span: "1h", cap: 15, rateOff: false, screenOff: true }));
  assert.ok(I.isLoose({ span: "1h", cap: 15, rateOff: false, limits: { ...LIM0, open_off: true } }));
  assert.ok(!I.isLoose({ span: "1h", cap: 15, rateOff: false, limits: { ...LIM0, depth: 0 } }), "이미지에서 깊이는 보지 않는다");
  assert.ok(I.isLoose({ span: "1h", cap: 15, rateOff: false, limits: { ...LIM0, depth: 0 } }, true));
});
