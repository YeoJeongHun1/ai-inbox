// 화면 오류 경계(ErrorBoundary) 시험 — 실제 ErrorBoundary.tsx 를 Vite SSR 로 읽는다(새 의존성 없음 · `npm test`).
// 서버 렌더는 경계를 쓰지 않으므로(렌더 예외가 그대로 던져진다) 경계의 판정(getDerivedStateFromError · 다시 그릴 때 · 닫기)과
// 오류 자리 모양을 클래스 메서드·정적 렌더로 직접 확인한다.
// 1) 오류가 나면 오류 상태 · 정상일 때는 자식을 그대로 그린다
// 2) 오류 자리는 칸의 틀(사이드바·대화·문서·창)을 지키고 [다시 시도]가 있다 · 창 꼴은 [닫기]도
// 3) 다시 시도는 오류를 푼다 · 열쇠가 바뀌면 다시 그린다(단, 오류를 낸 그 갱신에서는 풀지 않는다)
// 4) 창 꼴에 닫는 함수가 없으면 [닫기]는 오류 자리만 접는다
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
let EB: any;
let shouldReset: (a: unknown, b: unknown, prevErr: boolean, err: boolean) => boolean;
let errorLine: (e: unknown) => string;
let TEXT: Record<string, { title: string; body: string }>;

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
  const m = await vite.ssrLoadModule("/src/components/ErrorBoundary.tsx");
  EB = m.ErrorBoundary;
  shouldReset = m.shouldReset;
  errorLine = m.errorLine;
  TEXT = m.BOUNDARY_TEXT;
});
after(async () => {
  await vite?.close();
});

/** 서버 렌더 밖에서 경계 하나를 만든다 — setState 는 상태에 바로 합친다(마운트 없이 판정만 본다) */
function inst(props: Record<string, unknown>) {
  const b = new EB(props);
  b.props = props;
  b.setState = (s: Record<string, unknown>) => Object.assign(b.state, s);
  return b;
}

test("정상일 때는 자식을 그대로 그린다", () => {
  const html = render(h(EB, { where: "t", kind: "chat" }, h("p", null, "본문")));
  assert.equal(html, "<p>본문</p>");
});

test("렌더 오류 → 오류 상태(오류 값 보존)", () => {
  const err = new Error("boom");
  const st = EB.getDerivedStateFromError(err);
  assert.equal(st.failed, true);
  assert.equal(st.error, err);
});

test("오류 자리 — 칸의 틀을 지키고 [다시 시도]가 있다", () => {
  const cases: [string, string][] = [
    ["pane", 'class="sidebar eb-pane"'],
    ["chat", 'class="chat eb-pane"'],
    ["doc", 'class="doc eb-pane"'],
    ["screen", 'class="eb-screen"'],
    ["modal", 'class="modal-back"'],
  ];
  for (const [kind, frame] of cases) {
    const b = inst({ where: "t", kind });
    Object.assign(b.state, EB.getDerivedStateFromError(new Error("boom")));
    const html = render(b.render());
    assert.ok(html.includes(frame), `${kind}: ${frame}`);
    assert.ok(html.includes("다시 시도"), `${kind}: 다시 시도`);
    assert.ok(html.includes(TEXT[kind].title), `${kind}: 제목`);
    assert.ok(html.includes('role="alert"'), `${kind}: 알림 역할`);
  }
});

test("창 머리가 있는 칸(대화·문서·사이드바·전체)은 창 손잡이를 지킨다", () => {
  for (const kind of ["pane", "chat", "doc", "screen"]) {
    const b = inst({ where: "t", kind });
    Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
    assert.ok(render(b.render()).includes('data-tauri-drag-region="deep"'), kind);
  }
});

test("카드 꼴은 틀 없이 한 칸 · 닫기 없음", () => {
  const b = inst({ where: "turn", kind: "card" });
  Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
  const html = render(b.render());
  assert.ok(html.startsWith('<div class="eb-body eb-card"'));
  assert.ok(!html.includes("닫기"));
  assert.ok(!html.includes("data-tauri-drag-region"));
});

test("창 꼴은 [닫기] — 부모가 준 닫기를 부른다", () => {
  let closed = 0;
  const b = inst({ where: "settings", kind: "modal", onClose: () => closed++ });
  Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
  assert.ok(render(b.render()).includes("닫기"));
  b.close();
  assert.equal(closed, 1);
});

test("창 꼴에 닫기가 없으면 [닫기]는 오류 자리만 접는다 · 다시 시도로 펼친다", () => {
  const b = inst({ where: "image-request", kind: "modal" });
  Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
  assert.ok(render(b.render()).includes("닫기"));
  b.close();
  assert.equal(b.render(), null);
  b.retry();
  assert.equal(b.state.failed, false);
  assert.equal(b.state.hidden, false);
});

test("다시 시도 → 오류를 풀고 자식을 다시 그린다", () => {
  const b = inst({ where: "t", kind: "chat", children: h("p", null, "다시") });
  Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
  b.retry();
  assert.equal(render(b.render()), "<p>다시</p>");
});

test("열쇠가 바뀌면 다시 그린다 — 오류를 낸 그 갱신에서는 풀지 않는다", () => {
  const a = { id: 1 };
  const c = { id: 1 };
  assert.equal(shouldReset(a, c, true, true), true, "오류가 있던 채 열쇠가 바뀜");
  assert.equal(shouldReset(a, a, true, true), false, "열쇠 그대로");
  assert.equal(shouldReset(a, c, false, true), false, "방금 오류가 난 갱신");
  assert.equal(shouldReset(a, c, true, false), false, "오류 없음");
  assert.equal(shouldReset(NaN, NaN, true, true), false, "Object.is 기준");

  // componentDidUpdate 연결
  const b = inst({ where: "turn", kind: "card", resetKey: c });
  Object.assign(b.state, EB.getDerivedStateFromError(new Error("x")));
  b.componentDidUpdate({ where: "turn", kind: "card", resetKey: a }, { ...b.state });
  assert.equal(b.state.failed, false);
});

test("오류 한 줄 — 이름·메시지, 길면 자른다", () => {
  assert.equal(errorLine(new TypeError("bad")), "TypeError: bad");
  assert.equal(errorLine("plain"), "plain");
  const long = errorLine(new Error("x".repeat(500)));
  assert.ok(long.length <= 301 && long.endsWith("…"));
});
