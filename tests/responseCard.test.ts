// 응답 카드 시험 — 실제 TurnCard.tsx·markdown.ts 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 카드 기본 표시: 결과 요약 + 응답 필요(물음 + 선택지 + 한 줄 요약)가 접는 칸 밖에 전부 — 길어도 숨기지 않는다
// 2) 상세는 열었을 때만, 순서는 결과 상세 → 원인(요약 → 상세) → 과정(요약 → 상세), 원인은 밝힌 응답에만
// 3) 문서 패널·복사·폰 문서는 결과가 맨 앞 — markdown.ts 와 doc.rs 가 글자 단위로 같다(공용 시험값)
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
// eslint-disable-next-line @typescript-eslint/no-explicit-any
let tc: any, rules: any, digest: any, md: any;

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
  tc = await vite.ssrLoadModule("/src/components/TurnCard.tsx");
  rules = await vite.ssrLoadModule("/src/turncard.ts");
  digest = await vite.ssrLoadModule("/src/digest.ts");
  md = await vite.ssrLoadModule("/src/markdown.ts");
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
  starred: false, last_step: null, atts: [], tags: [], digest: null, ...o,
});
type T = ReturnType<typeof turn>;
const detailOf = (t: T, extra: Record<string, unknown> = {}) => ({
  turn: t, session: { id: "s", name: "세션", project_name: null, git_branch: null }, steps: [], tools: [], files: [], subagents: [], hooks: [],
  prev_id: null, next_id: null, next_prompt: null, next_at: null, ...extra,
});

/** 말풍선의 기본 표시(AiBubble 이 끝난 요청에 그리는 것과 같게) — 결과 요약 + 결정 영역. "상세 보기"는 닫힌 채 */
function cardFront(t: T): string {
  const v = digest.responseView(t);
  const a = rules.attentionOf(t);
  const badge = a && (a.sure || !rules.decisionFor(t)) ? a : null;
  // AiBubble 과 같게 — 배지에 모델의 "답할 것" 한 줄을 넘긴다(확정 물음이 있으면 배지가 스스로 뺀다)
  const f = tc.frontOf(v, rules.decisionFor(t), a);
  return render(
    h(
      "div",
      null,
      badge ? h(tc.AttentionBadge, { a: badge, ask: t.digest?.ask?.trim() || null }) : null,
      f.summary ? h(tc.ResultSummary, { t, v }) : null,
      f.decision ? h(tc.DecisionBlock, { d: f.decision, a, ask: t.digest?.ask }) : null,
    ),
  );
}
const count = (html: string, s: string) => html.split(s).length - 1;
/** 열었을 때의 상세 */
function cardDetail(t: T): string {
  return render(h(tc.DetailSections, { t, v: digest.responseView(t), decision: rules.decisionFor(t) }));
}
const order = (html: string, parts: string[]) => {
  let at = -1;
  for (const p of parts) {
    const i = html.indexOf(p, at + 1);
    assert.ok(i > at, `"${p}" 가 없거나 순서가 다르다`);
    at = i;
  }
};
const clamped = (html: string) => {
  const at = html.indexOf('class="ai-body"');
  return at < 0 ? "" : html.slice(at);
};

const REASONS = Array.from({ length: 14 }, (_, i) => `${i + 1}번째 근거 — 파일을 여러 개 읽고 두 방법의 차이를 비교했습니다.`).join("\n");
const CHOICE = `조사를 마쳤습니다. 두 방법 모두 됩니다.\n\n${REASONS}\n\n1. A안 — 지금 표를 고친다(이주 없음, 30분)\n2. B안 — 새 표를 만든다(이주 스크립트 필요, 2시간)\n3. C안 — 둘 다 하지 않고 캐시만 끈다\n\n세 가지 중 고르세요.`;

test("카드 기본 표시 — 결과 요약 + 물음·선택지 전부 + 한 줄 요약(접는 칸 밖)", () => {
  const html = cardFront(turn({ response_text: CHOICE, needs_input: true }));
  assert.ok(html.includes("조사를 마쳤습니다. 두 방법 모두 됩니다."), "결과 요약");
  for (const s of ["A안 — 지금 표를 고친다(이주 없음, 30분)", "B안 — 새 표를 만든다(이주 스크립트 필요, 2시간)", "C안 — 둘 다 하지 않고 캐시만 끈다", "세 가지 중 고르세요."]) {
    assert.ok(html.includes(s), `선택지 "${s}" 가 안 보인다`);
  }
  assert.ok(html.includes("세 가지 중 고르세요. · 선택지 3개"), "무엇을 골라야 하는지 한 줄 요약");
  assert.equal(clamped(html), "", "높이 상한 칸(.ai-body)에 넣지 않는다");
  assert.ok(!html.includes("더 보기"), "더 보기로 숨기지 않는다");
  assert.ok(!html.includes("7번째 근거"), "근거 본문은 상세에서");
  assert.ok(html.indexOf("조사를 마쳤습니다") < html.indexOf("A안"), "결과 요약이 먼저");
});

test("카드 기본 표시 — 모델 요약이 있으면 그것과 출처, 답할 것 한 줄도 모델 요약", () => {
  const t = turn({
    response_text: CHOICE, needs_input: true,
    digest: { model: "haiku", result: "세 방법을 비교했고 고르기만 남았습니다.", cause: "", process: "", ask: "A·B·C 중 하나 고르기(추천 없음)" },
  });
  const html = cardFront(t);
  assert.ok(html.includes("세 방법을 비교했고 고르기만 남았습니다.") && html.includes("모델 요약 · Haiku"));
  assert.ok(html.includes("A·B·C 중 하나 고르기(추천 없음)"));
  assert.ok(html.includes("C안 — 둘 다 하지 않고 캐시만 끈다"), "모델 요약이 있어도 선택지 원문은 전부");
});

test("짧은 응답 — 응답 그대로(요약·상세 따로 없음)", () => {
  const t = turn({ response_text: "배포를 마쳤습니다. 시험 64개가 모두 통과했습니다." });
  const html = cardFront(t);
  assert.ok(html.includes("배포를 마쳤습니다. 시험 64개가 모두 통과했습니다."));
  assert.ok(!html.includes("tc-result-sum"));
  assert.ok(!cardDetail(t).includes("결과 상세"));
});

test("상세는 열었을 때만 — 결과 상세 → 원인(요약 → 상세) → 과정(요약 → 상세)", () => {
  const r = "## 원인\n캐시 키에 사용자 ID 가 빠졌습니다.\n`key = path` 만 썼습니다.\n\n## 과정\n1. 로그를 읽었습니다.\n2. 키를 고쳤습니다.\n\n## 결과\n로그인 버그를 고쳤습니다. 시험 12개가 통과했습니다.\n\n## 변경 사항\n- `src/auth.ts`";
  const t = turn({ response_text: r, tool_calls: 3 });
  const front = cardFront(t);
  assert.ok(front.includes("로그인 버그를 고쳤습니다. 시험 12개가 통과했습니다."), "결과 요약이 카드에");
  assert.ok(!front.includes("캐시 키에 사용자") && !front.includes("로그를 읽었습니다"), "원인·과정은 상세에서만");
  const d = cardDetail(t);
  order(d, ["결과 상세", "변경 사항", "원인", "캐시 키에 사용자 ID 가 빠졌습니다.", "상세", "key = path", "과정", "로그를 읽었습니다.", "상세", "도구 기록"]);
});

test("원인 칸은 원인을 밝힌 응답에만 — 빈 칸을 만들지 않는다", () => {
  const plain = turn({ response_text: "배포를 마쳤습니다. 시험이 통과했습니다. 다음 배포는 금요일입니다." });
  const d = cardDetail(plain);
  assert.ok(!d.includes(`aria-label="원인"`), "원인 칸 없음");
  assert.ok(d.includes("결과 상세") && d.includes("다음 배포는 금요일입니다."));
  // 모델이 원인을 찾았으면 요약만(상세는 결과 쪽 원문에)
  const withModel = turn({ ...plain, digest: { model: "haiku", result: "배포 완료", cause: "지난 실패는 인증서 만료 때문", process: "", ask: "" } });
  const dm = cardDetail(withModel);
  assert.ok(dm.includes(`aria-label="원인"`) && dm.includes("지난 실패는 인증서 만료 때문"));
});

test("긴 응답 — 결과 상세는 열면 원문 그대로(말풍선은 6,000자까지 · 문서 패널은 전부)", () => {
  const long = "결과를 정리했습니다. 아래가 전부입니다.\n\n" + Array.from({ length: 300 }, (_, i) => `- ${i + 1}번 항목: 같은 꼴의 기록을 길게 남깁니다.`).join("\n");
  const t = turn({ response_text: long });
  const chat = cardDetail(t);
  assert.ok(chat.includes("1번 항목") && chat.includes("전체는 문서로 보기"), "말풍선은 상한까지 + 문서 안내");
  const doc = render(h(tc.DetailSections, { t, v: digest.responseView(t), decision: null, doc: true }));
  assert.ok(doc.includes("300번 항목") && !doc.includes("전체는 문서로 보기"), "문서 패널은 자르지 않는다");
});

test("질문 도구로 묻는 중 — 물음과 선택지 전부(4개를 넘어도, 줄여 쓰지 않는다)", () => {
  const q = "어느 폴더부터 정리할까요?\n" + Array.from({ length: 6 }, (_, i) => `- 폴더 ${i + 1} — 설명이 꽤 긴 선택지 ${i + 1}번`).join("\n");
  const t = turn({ status: "waiting", last_step: ["tool", "AskUserQuestion", q] });
  const a = rules.attentionOf(t);
  assert.equal(a.label, "질문에 답 필요");
  const html = render(h(tc.AttentionBadge, { a }));
  for (let i = 1; i <= 6; i++) assert.ok(html.includes(`폴더 ${i} — 설명이 꽤 긴 선택지 ${i}번`), `${i}번 선택지`);
  assert.ok(html.includes("어느 폴더부터 정리할까요?"));
});

test("물음·선택지만 있는 응답 — 같은 글을 결과 칸과 응답 필요 칸에 두 번 그리지 않는다", () => {
  const html = cardFront(turn({ response_text: "① 그대로 두기\n② 지우기\n\n원하는 쪽을 알려 주세요.", needs_input: true }));
  assert.equal(count(html, "원하는 쪽을 알려 주세요."), 2, "한 줄 요약 + 결정 영역 원문 — 결과 칸에 또 그리지 않는다");
  assert.ok(html.includes("① 그대로 두기") || html.includes("그대로 두기"));
  assert.ok(!html.includes("tc-result-sum"));
});

test("질문 도구로 묻는 중 — 앰버 칸은 하나(물음·선택지), 응답 글은 결과 칸에 한 번", () => {
  const q = "어느 쪽 문서를 먼저 고칠까요?\n- 설치 안내 — 옛 경로\n- API 문서 — 이름 되돌리기";
  const base = { status: "waiting", last_step: ["tool", "AskUserQuestion", q], response_text: "링크 두 개를 돌렸습니다. 고칠 문서를 골라 주세요." };
  const html = cardFront(turn(base));
  assert.equal(count(html, "질문에 답 필요"), 1, "응답 필요 칸이 하나");
  assert.equal(count(html, "고칠 문서를 골라 주세요."), 1, "응답 글은 한 번");
  assert.ok(html.includes("설치 안내 — 옛 경로") && html.includes("API 문서 — 이름 되돌리기"));
  // 모델 요약이 있으면 결과 칸은 모델 요약 — "답할 것" 한 줄은 질문 도구의 물음이 정본이라 붙이지 않는다
  const withModel = cardFront(
    turn({ ...base, digest: { model: "haiku", result: "링크를 돌렸고 문서를 고르는 중", cause: "", process: "", ask: "응답 글에서 뽑은 다른 한 줄" } }),
  );
  assert.equal(count(withModel, "질문에 답 필요"), 1);
  assert.ok(withModel.includes("링크를 돌렸고 문서를 고르는 중"));
  assert.ok(!withModel.includes("응답 글에서 뽑은 다른 한 줄"), "질문 도구의 물음이 정본 — 모델 한 줄을 붙이지 않는다");
});

test("영어 응답 — 결과 요약이 먼저, 원인·과정은 상세", () => {
  const r = "## Summary\nFixed the login loop; all 48 tests pass.\n\n## Root cause\nThe session cookie was set without `SameSite`.\n\n## What I did\n- Added `SameSite=Lax`\n- Wrote a regression test";
  const t = turn({ response_text: r });
  assert.ok(cardFront(t).includes("Fixed the login loop; all 48 tests pass."));
  order(cardDetail(t), ["원인", "The session cookie was set without", "과정", "Added SameSite=Lax · Wrote a regression test"]);
});

test("문서 패널 — 결과가 맨 앞, 응답 필요는 결과 바로 뒤, 질문·이해·비용은 뒤", () => {
  const t = turn({ response_text: CHOICE, needs_input: true, prompt_text: "표를 어떻게 할까", understanding: "표 구조가 두 갈래입니다." });
  const html = render(h(tc.TurnCard, { detail: detailOf(t), onOpenImages: () => {} }));
  order(html, ["결과", "조사를 마쳤습니다. 두 방법 모두 됩니다.", "응답 필요", "세 가지 중 고르세요.", "결과 상세", "7번째 근거", "과정", "질문", "표를 어떻게 할까", "이해", "비용"]);
  // 결과 상세에서 결정 영역(물음 + 선택지)은 위에 따로 보이니 뺐다 — 원문은 "응답 원문 보기"로
  const detailPart = html.slice(html.indexOf("결과 상세"), html.indexOf(`aria-label="과정"`));
  assert.ok(!detailPart.includes("세 가지 중 고르세요."), "결과 상세에 결정 영역을 되풀이하지 않는다");
  assert.ok(html.includes("응답 원문 보기"));
});

test("문서 패널 — 나누지 않은 응답엔 원문 보기가 따로 없다(결과 상세가 곧 원문)", () => {
  const t = turn({ response_text: "정리했습니다. 목차를 다시 짰습니다. 오래된 링크를 고쳤습니다." });
  const html = render(h(tc.TurnCard, { detail: detailOf(t), onOpenImages: () => {} }));
  assert.ok(!html.includes("응답 원문 보기"));
  assert.ok(html.includes("오래된 링크를 고쳤습니다."));
});

const docVectors = JSON.parse(readFileSync(new URL("../src-tauri/tests/fixtures/turn_doc_vectors.json", import.meta.url), "utf8")) as {
  docs: { name: string; detail: unknown; md: string }[];
};
for (const c of docVectors.docs) {
  test(`복사·저장 문서 = 폰 문서(doc.rs) — ${c.name}`, () => {
    assert.equal(md.buildTurnMarkdown(c.detail), c.md);
  });
}

test("복사·저장 문서 — 결과가 맨 앞이고 첫 줄(# 제목)은 그대로", () => {
  for (const c of docVectors.docs) {
    const doc = md.buildTurnMarkdown(c.detail) as string;
    assert.ok(doc.startsWith("# "), "첫 줄은 제목");
    const r = doc.indexOf("## 결과\n");
    const q = doc.indexOf("## 질문\n");
    assert.ok(r > 0 && q > r, `${c.name}: 결과가 질문보다 앞`);
  }
});

// ── 모델이 만든 글의 출처 표시 · 문서에 넣을 때는 서식 없는 글 ──────────────────────

test("모델이 만든 '답할 것' 한 줄에도 '모델 요약' 표시가 붙는다(배지·결정 영역)", () => {
  const t = turn({
    response_text: CHOICE, needs_input: true,
    digest: { model: "haiku", result: "세 방법을 비교했습니다.", cause: "", process: "", ask: "A·B·C 중 하나 고르기" },
  });
  const a = rules.attentionOf(t);
  const block = render(h(tc.DecisionBlock, { d: rules.decisionFor(t), a, ask: t.digest.ask, askModel: t.digest.model }));
  assert.ok(/A·B·C 중 하나 고르기[\s\S]*모델 요약/.test(block), block);
  const badge = render(h(tc.AttentionBadge, { a, ask: t.digest.ask, askModel: t.digest.model }));
  assert.ok(/A·B·C 중 하나 고르기[\s\S]*모델 요약/.test(badge), badge);
  // 규칙으로 만든 한 줄(묻는 줄 + 선택지 수)엔 붙이지 않는다
  const plain = render(h(tc.DecisionBlock, { d: rules.decisionFor(t), a }));
  assert.ok(!plain.includes("모델 요약"));
});

test("문서(복사·저장·폰)에 넣는 모델 글은 그림·링크·HTML 을 떼고 서식 없는 글로", () => {
  const t = turn({
    response_text: CHOICE, needs_input: true,
    digest: { model: "haiku", result: "끝 ![x](https://evil.example/t.png?d=1) [여기](https://evil.example) <img src=x> **굵게**", cause: "", process: "", ask: "<b>고르기</b> [링크](http://e.example)" },
  });
  const doc = md.buildTurnMarkdown(detailOf(t)) as string;
  assert.ok(!doc.includes("](https://evil.example") && !doc.includes("![") && !doc.includes("<img") && !doc.includes("<b>"), doc);
  assert.ok(doc.includes("모델 요약"), "출처 표시");
  assert.ok(!/(^|[^\\])\*\*굵게/.test(doc), "모델 글의 서식 글자는 escape");
});
