// 결과 칸 컴포넌트 시험 — 실제 TurnCard.tsx 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 선택지가 접히는 칸(.ai-body — 높이 상한)에 들어가지 않고 결정 영역(.tc-decision)에 전부 있다
// 2) 긴 응답에서도 끝쪽 결정 영역이 접힌 상태(첫 렌더)에 보인다
// 3) 결정이 아닌 응답은 지금처럼 첫 단락만 접힌 칸에
// 4) 맨 위 오크 바는 전부 창 손잡이(data-tauri-drag-region="deep"), 바 안에 떠 그려지는 메뉴·창은 "false"
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let ResultBlock: (p: unknown) => unknown;
let decisionFor: (t: unknown) => unknown;
let attentionOf: (t: unknown) => unknown;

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
  // react·react-dom 은 Vite 가 바깥 모듈로 두어 이 파일의 import 와 같은 인스턴스를 쓴다
  const tc = await vite.ssrLoadModule("/src/components/TurnCard.tsx");
  const rules = await vite.ssrLoadModule("/src/turncard.ts");
  ResultBlock = tc.ResultBlock;
  decisionFor = rules.decisionFor;
  attentionOf = rules.attentionOf;
});
after(async () => {
  await vite?.close();
});

const turn = (o: Record<string, unknown>) => ({
  id: 1, seq: 1, origin: "human", prompt_source: null, peer_name: null, prompt_at: "2026-10-02T00:00:00Z", prompt_text: "x", slash_command: null,
  understanding: null, summary: null, response_text: null, status: "done", needs_input: false, ended_at: null, last_activity_at: null,
  duration_ms: null, active_ms: null, ttfr_ms: null, model: null, effort: null, api_calls: 1, input_tokens: 0, output_tokens: 0, thinking_tokens: 0,
  cache_create_5m: 0, cache_create_1h: 0, cache_read: 0, web_search: 0, web_fetch: 0, context_tokens: 0, tool_calls: 0, files_changed: 0,
  subagent_count: 0, task_notifications: 0, error_count: 0, pending_bg: 0, cwd: null, git_branch: null, plan_json: null, read_at: null,
  starred: false, last_step: null, atts: [], tags: [], ...o,
});

/** 말풍선처럼 그린다(AiBubble 이 넘기는 것과 같게) */
function bubble(t: ReturnType<typeof turn>): string {
  return render(h(ResultBlock, { t, decision: decisionFor(t), attention: attentionOf(t) }));
}
/** 접히는 칸(.ai-body …)의 HTML 만 */
function clampedPart(html: string): string {
  const at = html.indexOf('class="ai-body');
  if (at < 0) return "";
  const end = html.indexOf('class="tc-decision', at);
  return html.slice(at, end < 0 ? undefined : end);
}
function decisionPart(html: string): string {
  const at = html.indexOf('class="tc-decision');
  return at < 0 ? "" : html.slice(at);
}

const LONG = Array.from({ length: 10 }, (_, i) => `${i + 1}번째 단락 — 조사 내용을 길게 적었습니다. 파일을 여럿 읽고 원인을 좁혔습니다.`).join("\n\n");

test("사용자 사례 — 번호 선택지 + '두 가지 중 고르세요.' 는 접히지 않고 결정 영역에 전부", () => {
  const html = bubble(turn({ response_text: `${LONG}\n\n1. A안 — 지금 표를 고친다\n2. B안 — 새 표를 만든다\n\n두 가지 중 고르세요.` }));
  const dec = decisionPart(html);
  assert.ok(dec, "결정 영역이 그려지지 않았다");
  for (const s of ["A안 — 지금 표를 고친다", "B안 — 새 표를 만든다", "두 가지 중 고르세요."]) {
    assert.ok(dec.includes(s), `결정 영역에 "${s}" 없음`);
    assert.ok(!clampedPart(html).includes(s), `"${s}" 가 접히는 칸에 들어갔다`);
  }
  assert.ok(dec.includes("선택이 필요해요"), "이름표");
  assert.ok(html.includes("앞 내용 더 보기"), "앞 본문은 여전히 접고 더 보기");
  assert.ok(clampedPart(html).includes("1번째 단락"), "앞 본문 첫 단락은 접히는 칸에");
  assert.ok(!clampedPart(html).includes("2번째 단락"), "앞 본문 둘째 단락부터는 접힘");
});

test("긴 응답 — 물음 뒤 선택지(맨 끝)까지 첫 렌더에 보인다", () => {
  const html = bubble(turn({ response_text: `${LONG}\n\n어느 쪽으로 할까요?\n\n1. 옛 경로로 돌리기\n2. 새 문서 만들기\n3. 둘 다 두기`, needs_input: true }));
  const dec = decisionPart(html);
  for (const s of ["어느 쪽으로 할까요?", "옛 경로로 돌리기", "새 문서 만들기", "둘 다 두기"]) assert.ok(dec.includes(s), s);
  // 추정 배지(AttentionBadge)는 말풍선이 따로 빼므로 결과 칸만 본다 — 결정 영역에는 "추정" 표시
  assert.ok(dec.includes("추정"));
});

test("결정이 아닌 긴 응답은 지금처럼 첫 단락만 접힌 칸에 — 결정 영역 없음", () => {
  const html = bubble(turn({ response_text: `${LONG}\n\n더 필요한 게 있으면 말씀해 주세요.` }));
  assert.equal(decisionPart(html), "");
  assert.ok(clampedPart(html).includes("1번째 단락"));
  assert.ok(!html.includes("10번째 단락"));
  assert.ok(html.includes(">더 보기<"));
});

test("작업 중인 요청은 결정 영역을 펼치지 않는다", () => {
  const html = bubble(turn({ status: "running", response_text: "1. A\n2. B\n\n둘 중 고르세요." }));
  assert.equal(decisionPart(html), "");
});

test("문서 패널(doc)은 지금처럼 전부 — 결과 칸에 결정 영역을 따로 붙이지 않는다", () => {
  const t = turn({ response_text: "1. A\n2. B\n\n둘 중 고르세요." });
  const html = render(h(ResultBlock, { t, doc: true, decision: decisionFor(t), attention: null }));
  assert.equal(decisionPart(html), "");
  assert.ok(html.includes("둘 중 고르세요."));
});

const src = (f: string) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8");

test("맨 위 오크 바는 전부 창 손잡이 — 값 없는 속성(바 자신만 잡힘)이 남아 있지 않다", () => {
  const bars: [string, RegExp][] = [
    ["src/components/Sidebar.tsx", /<header className="side-head drag-bar" data-tauri-drag-region="deep"/],
    ["src/components/ChatView.tsx", /<header className="chat-head drag-bar" data-tauri-drag-region="deep" title=\{DRAG_HINT\}>/],
    ["src/components/HistoryChat.tsx", /<header className="chat-head drag-bar" data-tauri-drag-region="deep"/],
    ["src/components/DocPanel.tsx", /<header className="doc-head drag-bar" data-tauri-drag-region="deep" title=\{DRAG_HINT\}>/],
    ["src/App.tsx", /<section className="chat empty">\s*<header className="chat-head drag-bar" data-tauri-drag-region="deep"/],
  ];
  for (const [f, re] of bars) assert.match(src(f), re, f);
  // 로딩 중 화면도 바가 있다(세션을 바꾸는 순간 잡을 곳이 사라지지 않게)
  assert.match(src("src/components/ChatView.tsx"), /className="chat loading">\s*<header className="chat-head drag-bar" data-tauri-drag-region="deep"/);
  assert.match(src("src/components/DocPanel.tsx"), /className="doc loading">\s*<header className="doc-head drag-bar" data-tauri-drag-region="deep"/);
  for (const f of ["src/App.tsx", "src/components/Sidebar.tsx", "src/components/ChatView.tsx", "src/components/HistoryChat.tsx", "src/components/DocPanel.tsx"]) {
    assert.doesNotMatch(src(f), /data-tauri-drag-region(?!=)/, `${f}: 값 없는 data-tauri-drag-region`);
  }
});

test("바 안에 떠 그려지는 메뉴·창은 창 끌기에서 뺀다", () => {
  assert.match(src("src/components/Menu.tsx"), /className="ctx-menu pop-menu"\s*role="menu"\s*data-tauri-drag-region="false"/);
  const chat = src("src/components/ChatView.tsx");
  assert.match(chat, /className="ctx-menu" role="menu" data-tauri-drag-region="false"/, "셸 고르기 메뉴");
  assert.match(chat, /className="modal-back" role="dialog" aria-modal="true" data-tauri-drag-region="false" onClick=\{onClose\}>\s*<div className="modal copy-fallback"/, "복사 실패 창");
});

test("창 끌기 권한 — 끌기·두 번 눌러 최대화만(최소 권한 유지)", () => {
  const cap = JSON.parse(src("src-tauri/capabilities/default.json"));
  const perms = cap.permissions.filter((p: unknown) => typeof p === "string" && p.startsWith("core:window:"));
  assert.deepEqual(perms.sort(), ["core:window:allow-internal-toggle-maximize", "core:window:allow-start-dragging"]);
});
