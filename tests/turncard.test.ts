// 턴 카드 규칙 시험 — `npm test` (Node 22.18+ 의 타입 지우기로 그대로 돈다, 의존성 없음)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  attentionOf,
  CHAT_CAP,
  costParts,
  emptyResultText,
  firstParagraph,
  processItems,
  processSummary,
  resultView,
  understandingOf,
} from "../src/turncard.ts";

const vectors = JSON.parse(readFileSync(new URL("../src-tauri/tests/fixtures/turn_card_vectors.json", import.meta.url), "utf8"));

test("이해 칸 거르기 — 공용 시험값(doc.rs 와 같은 답)", () => {
  for (const v of vectors.understanding) {
    assert.equal(understandingOf(v.u, v.r), v.out, JSON.stringify(v));
  }
});

test("결과 첫 단락 — 코드 블록 안 빈 줄·제목만 있는 단락", () => {
  assert.deepEqual(firstParagraph("첫 단락\n이어짐\n\n둘째"), { head: "첫 단락\n이어짐", more: true });
  assert.deepEqual(firstParagraph("## 결과\n\n본문\n\n끝"), { head: "## 결과\n\n본문", more: true });
  assert.deepEqual(firstParagraph("```\na\n\nb\n```\n\n뒤"), { head: "```\na\n\nb\n```", more: true });
  assert.deepEqual(firstParagraph("한 단락뿐"), { head: "한 단락뿐", more: false });
  assert.deepEqual(firstParagraph(null), { head: "", more: false });
});

const base = { response_text: null, needs_input: false, last_step: null } as const;

test("응답 필요 — 확정과 추정을 가른다", () => {
  assert.equal(attentionOf({ ...base, status: "done" }), null);
  const ask = attentionOf({ ...base, status: "waiting", last_step: ["tool", "AskUserQuestion", "어느 쪽으로 할까요?"] });
  assert.deepEqual(ask, { sure: true, label: "질문에 답 필요", items: ["어느 쪽으로 할까요?"] });
  assert.equal(attentionOf({ ...base, status: "waiting", last_step: ["text", null, "x"] })?.label, "승인·답변 대기");
  const steps = [{ seq: 1, at: null, kind: "tool" as const, name: "Bash", text: "rm -rf build" }];
  assert.equal(attentionOf({ ...base, status: "waiting" }, steps)?.label, "권한 승인 대기");
  const guess = attentionOf({ ...base, status: "done", needs_input: true, response_text: "고쳤습니다.\n- 배포할까요?" });
  assert.deepEqual(guess, { sure: false, label: "답이 필요해 보임", items: ["배포할까요?"] });
  // 작업 중에 다른 쪽이 보낸 말(ask 단계)은 응답 필요가 아니다
  assert.equal(attentionOf({ ...base, status: "done", last_step: ["ask", null, "x"] }), null);
});

test("과정 요약·묶음", () => {
  assert.equal(processSummary({ toolCalls: 0, files: 0, subagents: 0, errors: 0 }), "도구 없이 답함");
  assert.equal(
    processSummary({ toolCalls: 12, tools: [["Read", 4], ["Bash", 5], ["Edit", 2], ["Grep", 1]], files: 3, subagents: 1, errors: 1 }),
    "도구 12회(Bash 5, Read 4, Edit 2) · 파일 3 · 서브에이전트 1 · 오류 1",
  );
  assert.equal(processSummary({ toolCalls: 3, files: 0, subagents: 0, errors: 0 }), "도구 3회");
  const items = processItems(
    [
      { seq: 1, at: "a", kind: "text", name: null, text: "확인해 보겠습니다." },
      { seq: 2, at: "b", kind: "tool", name: "Read", text: "a.ts" },
      { seq: 3, at: "c", kind: "tool", name: "Read", text: "b.ts" },
      { seq: 4, at: "d", kind: "tool", name: "Bash", text: "ls" },
      { seq: 5, at: "e", kind: "error", name: null, text: "실패" },
      { seq: 6, at: "f", kind: "text", name: null, text: "끝났습니다." },
    ],
    "끝났습니다.",
    "확인해 보겠습니다.",
  );
  assert.deepEqual(
    items.map((i) => (i.kind === "tools" ? `${i.name}×${i.count}` : i.kind)),
    ["Read×2", "Bash×1", "error"],
  );
});

test("비용 한 줄 — 캐시는 따로, 달러 없음", () => {
  const f = { model: (m: string | null) => m ?? "—", tokens: (n: number) => String(n), duration: (ms: number) => `${ms / 1000}초` };
  const t = { model: "m", effort: "high", input_tokens: 10, output_tokens: 20, cache_read: 300, cache_create_5m: 4, cache_create_1h: 1, active_ms: 5000, tool_calls: 2 };
  assert.deepEqual(costParts(t, f), ["m · effort high", "입력 10 / 출력 20", "캐시 읽기 300 · 쓰기 5", "작업 5초", "도구 2회"]);
  assert.deepEqual(costParts({ ...t, model: null, effort: null, input_tokens: 0, output_tokens: 0, cache_read: 0, cache_create_5m: 0, cache_create_1h: 0, active_ms: null, tool_calls: 0 }, f), []);
  assert.ok(!costParts(t, f).join("").includes("$"));
});

// ── 결과 칸 자르기 — 단락이 하나뿐이어도 칸을 넘치면 끝까지 볼 길이 있어야 한다 ──
const LONG_INPUTS: Record<string, string> = {
  "긴 한 단락": Array.from({ length: 120 }, (_, i) => `문장 ${i + 1} 은 빈 줄 없이 이어집니다.`).join(" "),
  "코드 블록 하나": "```ts\n" + Array.from({ length: 80 }, (_, i) => `const v${i} = ${i};`).join("\n") + "\n```",
  "빈 줄 없는 목록": Array.from({ length: 60 }, (_, i) => `- 항목 ${i + 1}`).join("\n"),
  "제목 + 코드": "## 결과\n\n```\n" + Array.from({ length: 80 }, (_, i) => `line ${i}`).join("\n") + "\n```",
};

test("결과 칸 — 네 가지 긴 입력은 단락이 하나라 단락 수만으로는 '더 보기'가 안 나온다(전제)", () => {
  for (const [name, body] of Object.entries(LONG_INPUTS)) {
    assert.equal(firstParagraph(body).more, false, name);
  }
});

test("결과 칸 — 문서 패널은 자르지 않고 전부 보인다", () => {
  for (const [name, body] of Object.entries(LONG_INPUTS)) {
    for (const overflow of [false, true]) {
      const v = resultView(body, { doc: true, open: false, overflow });
      assert.equal(v.text, body, name);
      assert.equal(v.clamp, false, name);
      assert.equal(v.toggle, false, name);
    }
  }
  // 대화 말풍선의 길이 상한도 문서엔 없다
  const huge = "가".repeat(CHAT_CAP + 500);
  assert.equal(resultView(huge, { doc: true, open: false, overflow: true }).text, huge);
});

test("결과 칸 — 말풍선은 칸을 실제로 넘치면 '더 보기'가 나오고, 펼치면 전체", () => {
  for (const [name, body] of Object.entries(LONG_INPUTS)) {
    const shut = resultView(body, { open: false, overflow: true });
    assert.equal(shut.clamp, true, name);
    assert.equal(shut.toggle, true, `${name}: 넘치는데 '더 보기'가 없다`);
    const open = resultView(body, { open: true, overflow: true });
    assert.equal(open.text, body, name);
    assert.equal(open.clamp, false, name);
    assert.equal(open.toggle, true, `${name}: 펼친 뒤 '접기'가 없다`);
  }
  // 넘치지 않는 한 단락 — 버튼 없음. 단락이 더 있으면(넘치지 않아도) 버튼
  assert.deepEqual(resultView("짧은 답", { open: false, overflow: false }), { text: "짧은 답", clamp: true, toggle: false });
  assert.equal(resultView("첫 단락\n\n둘째", { open: false, overflow: false }).toggle, true);
  assert.equal(resultView("첫 단락\n\n둘째", { open: false, overflow: false }).text, "첫 단락");
  // 말풍선은 펼쳐도 상한까지만(전체는 문서로)
  const huge = "가".repeat(CHAT_CAP + 500);
  assert.ok(resultView(huge, { open: true, overflow: true }).text.endsWith("…(전체는 문서로 보기)"));
});

test("결과 칸 — 글이 없을 때: 문서 패널은 복사·저장·폰 문서와 같은 갈래, 말풍선의 진행 중은 비운다", () => {
  const t = { status: "done", prompt_source: null, api_calls: 3, origin: null, phone: false };
  // 문서 패널: 작업 중 → 앞 요청에 이어짐 → 응답 없음 (markdown.ts · doc.rs 와 같은 순서)
  assert.equal(emptyResultText({ ...t, status: "running" }, true), "아직 작업 중");
  assert.equal(emptyResultText({ ...t, status: "background" }, true), "(응답 없음)");
  assert.equal(emptyResultText({ ...t, status: "waiting" }, true), "(응답 없음)");
  assert.equal(emptyResultText({ ...t, status: "waiting", prompt_source: "mid-turn" }, true), "따로 답한 글 없이 앞 요청 안에서 이어졌습니다.");
  // 말풍선: 진행 중이면 상태 줄이 말하니 비운다
  for (const status of ["running", "background", "waiting"]) assert.equal(emptyResultText({ ...t, status }, false), null, status);
  // 끝난 요청은 둘 다 같은 안내
  for (const doc of [true, false]) {
    assert.equal(emptyResultText(t, doc), "응답 텍스트 없이 끝났습니다.");
    assert.equal(emptyResultText({ ...t, prompt_source: "mid-turn" }, doc), "따로 답한 글 없이 앞 요청 안에서 이어졌습니다.");
    assert.equal(emptyResultText({ ...t, api_calls: 0, origin: "inbox" }, doc), "답을 받지 못했습니다 — 세션이 응답 없이 끝났습니다. 다시 보내 보세요.");
    assert.equal(emptyResultText({ ...t, api_calls: 0, phone: true }, doc), "답을 받지 못했습니다 — 세션이 응답 없이 끝났습니다. 다시 보내 보세요.");
    assert.equal(emptyResultText({ ...t, api_calls: 0, origin: "inbox", status: "interrupted" }, doc), "응답 텍스트 없이 끝났습니다.");
  }
});
