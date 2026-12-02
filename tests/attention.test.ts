// 앱 안 창(설정·폰 연결 등)이 메인 화면을 가린 동안의 알림 시험(`npm test`).
// 1) 가림 판정·"이미 본" 항목·띠에 올릴 항목(attention.ts)
// 2) 답이 필요한 창(계정 등록 확인·허용 창)과 띠는 맨 위 층(.modal-back.urgent · .must-alert)에 — 실제 컴포넌트를 Vite SSR 로 그린다
// 3) 쌓임 순서(App.css): 앱 안 창 < 확인 시트 < 답이 필요한 창 < 띠 < 토스트
// 4) 화면 ↔ Rust 가 같은 이름(ui_covered)을 쓰고, 턴·허용 확인 OS 알림이 가림을 본다
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { ALERT, alertItems, closesForMust, coveredBy, nextSeen } from "../src/attention.ts";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;

let vite: ViteDevServer;
let NoticeModal: (p: unknown) => unknown;
let PairDialog: (p: unknown) => unknown;
let MustAlertView: (p: unknown) => unknown;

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
  NoticeModal = (await vite.ssrLoadModule("/src/components/RemoteNotice.tsx")).NoticeModal;
  PairDialog = (await vite.ssrLoadModule("/src/components/PairDialog.tsx")).PairDialog;
  MustAlertView = (await vite.ssrLoadModule("/src/components/MustAlert.tsx")).MustAlertView;
});
after(async () => {
  await vite?.close();
});

const item = (key: string, since: string, session_name = "세션") => ({ key, since, session_name, session_id: `s-${key}` });

test("가림 판정 — 열린 창만, 정해진 순서로", () => {
  assert.deepEqual(coveredBy({}), []);
  assert.deepEqual(coveredBy({ phone: true, settings: true, archive: false }), ["settings", "phone"]);
  assert.deepEqual(coveredBy({ notice: true }), ["notice"], "계정 등록 확인 창도 카드를 가린다");
});

test("[보기]가 닫는 창 — 쓰던 글이 있는 새 작업 창·답이 필요한 창은 닫지 않는다", () => {
  for (const n of ["settings", "phone", "sched", "archive", "tagMgr", "tidy", "clear", "whatsNew"] as const) assert.ok(closesForMust(n), n);
  for (const n of ["newTask", "pair", "notice"] as const) assert.ok(!closesForMust(n), n);
});

test("이미 본 항목 — 창을 열 때 있던 것은 띄우지 않고, 연 뒤에 온 것만", () => {
  const before = [item("p:1", "2026-10-10T00:00:00Z")];
  // 창을 연다 — 그때 있던 항목은 본 것
  const seen = nextSeen(false, true, before, new Set());
  assert.deepEqual([...seen], ["p:1"]);
  assert.deepEqual(alertItems(true, before, seen), [], "창을 열자마자 띠가 뜨지 않는다");
  // 창이 떠 있는 동안 새 요청(폰 등록 확인 뒤 허용 확인 등)
  const now = [...before, item("p:2", "2026-10-10T00:01:00Z", "웹 작업"), item("t:3", "2026-10-10T00:00:30Z", "앱 작업")];
  assert.deepEqual(
    alertItems(true, now, seen).map((i) => i.key),
    ["t:3", "p:2"],
    "새로 온 것만, 오래 기다린 것 먼저",
  );
  // 다른 창으로 바뀌어도(설정 → 태그 관리) 그대로
  assert.deepEqual([...nextSeen(true, true, now, seen)], ["p:1"]);
  // 창을 닫으면 비우고 띠도 없다(카드·목록이 보인다)
  assert.deepEqual([...nextSeen(true, false, now, seen)], []);
  assert.deepEqual(alertItems(false, now, new Set()), []);
});

test("띠 문구 — 세션 이름과 수만(요청·명령 내용은 싣지 않는다)", () => {
  assert.equal(ALERT.line({ session_name: "웹 작업" }, 1), "반드시 답해야 할 요청 — 웹 작업");
  assert.equal(ALERT.line({ session_name: "웹 작업" }, 3), "반드시 답해야 할 요청 3건 — 웹 작업 외");
  assert.equal(ALERT.line({ session_name: "" }, 1), "반드시 답해야 할 요청 — 세션");
});

test("띠 — 알림 역할, 수·세션 이름·[보기]·[나중에]", () => {
  const html = render(h(MustAlertView, { items: [item("p:2", "x", "웹 작업"), item("p:3", "y")], onOpen: () => {}, onLater: () => {} }));
  assert.match(html, /^<div class="must-alert" role="alert">/);
  assert.ok(html.includes("반드시 답해야 할 요청 2건 — 웹 작업 외"), html);
  assert.ok(html.includes(">보기</button>") && html.includes(">나중에</button>"), html);
  assert.equal(render(h(MustAlertView, { items: [], onOpen: () => {}, onLater: () => {} })), "", "항목이 없으면 그리지 않는다");
});

test("폰이 보낸 계정 등록 확인 창은 맨 위 층(.modal-back.urgent)에 — 설정 창이 떠 있어도 가려지지 않는다", () => {
  const n = {
    src: "enroll",
    kind: "enroll",
    title: "이 PC 를 코노티 계정에 등록할까요?",
    body: "'폰' 이(가) 보낸 요청입니다.",
    actions: [
      ["enroll_yes", "등록"],
      ["enroll_no", "거절"],
    ],
  };
  const html = render(h(NoticeModal, { n, busy: false, act: () => {} }));
  assert.match(html, /^<div class="modal-back urgent" role="presentation">/, html.slice(0, 120));
  assert.ok(html.includes('role="alertdialog"') && html.includes("등록") && html.includes("거절"));
  // 처음 포커스는 상태를 바꾸지 않는 [거절]에(그대로)
  assert.match(html, /data-autofocus="true"[^>]*>거절</);
});

test("새 기기 허용 창도 맨 위 층에", () => {
  const html = render(h(PairDialog, { req: { mode: "pair", name: "폰", sas: "123456", ctx: null }, onDone: () => {}, toast: () => {} }));
  assert.match(html, /^<div class="modal-back urgent" role="presentation">/, html.slice(0, 120));
});

/** App.css 의 규칙 하나의 z-index(정확히 그 선택자로 시작하는 블록) */
function zOf(css: string, selector: string): number {
  const at = css.indexOf(`\n${selector} {`);
  assert.ok(at >= 0, `${selector} 규칙이 없다`);
  const block = css.slice(at, css.indexOf("}", at));
  const m = block.match(/z-index:\s*(\d+)/);
  assert.ok(m, `${selector} 에 z-index 가 없다`);
  return Number(m[1]);
}

test("쌓임 순서 — 앱 안 창 < 확인 시트·크게 보기 < 답이 필요한 창 < 가림 띠 < 토스트 < 오른쪽 클릭 메뉴", () => {
  const css = read("src/App.css");
  const modal = zOf(css, ".modal-back");
  const sheet = zOf(css, ".rm-sheet-back");
  const lightbox = zOf(css, ".lightbox");
  const urgent = zOf(css, ".modal-back.urgent");
  const alert = zOf(css, ".must-alert");
  const toast = zOf(css, ".toast");
  const menu = zOf(css, ".ctx-menu");
  assert.ok(modal < sheet && sheet < urgent && lightbox < urgent, `${modal} < ${sheet}·${lightbox} < ${urgent}`);
  assert.ok(urgent < alert && alert < toast && toast < menu, `${urgent} < ${alert} < ${toast} < ${menu}`);
});

test("답이 필요한 창은 화면 트리 순서에 기대지 않고 body 에 붙는다(TopLayer)", () => {
  for (const f of ["src/components/RemoteNotice.tsx", "src/components/PairDialog.tsx", "src/components/MustAlert.tsx"]) {
    const src = read(f);
    assert.ok(src.includes("<TopLayer>"), `${f} 가 TopLayer 를 쓰지 않는다`);
  }
  assert.ok(read("src/components/TopLayer.tsx").includes("createPortal(children, document.body)"));
  // 설정 같은 보통 창은 그대로(20) — urgent 를 붙이지 않는다
  assert.ok(!read("src/components/Settings.tsx").includes("urgent"));
  assert.ok(!read("src/components/PhoneDialog.tsx").includes("urgent"));
});

test("화면 ↔ Rust — ui_covered 이름이 같고, 턴·허용 확인 OS 알림이 가림을 본다", () => {
  assert.ok(read("src/api.ts").includes('invoke<void>("ui_covered", { covered })'));
  const app = read("src/App.tsx");
  assert.ok(app.includes("api.uiCovered(covered)"), "App 이 가림을 알린다");
  assert.ok(/onOpenChange=\{setNoticeOpen\}/.test(app), "계정 알림 창도 가림에 든다");
  assert.ok(app.includes("<MustAlert "), "가림 띠를 그린다");
  const lib = read("src-tauri/src/lib.rs");
  assert.ok(/generate_handler!\[\s*ui_covered,/.test(lib), "명령을 등록했다");
  for (const f of ["fn notify(app: &AppHandle", "fn notify_prompt(app: &AppHandle"]) {
    const at = lib.indexOf(f);
    assert.ok(at >= 0, f);
    const body = lib.slice(at, lib.indexOf("\n}\n", at));
    assert.ok(body.includes("app_in_view(app)"), `${f} 가 가림을 보지 않는다`);
    assert.ok(!body.includes("is_focused"), `${f} 가 초점만 본다`);
  }
});
