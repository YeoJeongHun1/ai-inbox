// 응답 대기 요청 시험 — `npm test`.
// 1) 공용 시험값(src-tauri/tests/fixtures/prompt_vectors.json): 민감 낱말 · 답 글 짓기 · 민감 칸 가림은 Rust(src-tauri/src/prompt.rs)와 같은 답,
//    결정 영역 → 답 카드(promptOf)는 화면 전용 — 실제 꼴의 지어낸 응답 40개(번호 선택·자유 질문 여러 개·섞임·끝맺음 인사·코드 끝 …)
// 2) 검토 필요 여부 · 필수 · 검토 화면의 가림 · 시간 표기
// 3) 카드 컴포넌트를 Vite SSR 로 그려 — 긴 명령 전부(숨은 부분 없음) · 위험 경고 · 민감 칸 가림 · 단추(허용·거부·터미널) · 위험(C) 카드엔 "항상 허용" 없음
// 4) "항상 허용" — Claude Code 의 제안 목록 그대로(규칙 원문 · 저장 위치 · 원문 JSON) · 저장·모드·넓은 규칙은 한 번 더 확인 · 결과 한 줄 · 설정 화면·명령 등록
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import {
  composeAnswer,
  answerDraftReducer,
  answerDraftVisible,
  createAnswerDraft,
  emptyAnswer,
  isSensitive,
  leftLabel,
  maskSecrets,
  missingRequired,
  needsReview,
  reviewText,
  SECRET_MASKED,
  waitLabel,
  type PAnswer,
  type PQuestion,
} from "../src/prompt.ts";
import { decisionOf, promptOf } from "../src/turncard.ts";

const vectors = JSON.parse(readFileSync(new URL("../src-tauri/tests/fixtures/prompt_vectors.json", import.meta.url), "utf8")) as {
  sensitive: { text: string; want: boolean }[];
  compose: { name: string; questions: PQuestion[]; answers: PAnswer[]; want: string }[];
  mask: { name: string; text: string; want: string }[];
  extract: { name: string; response: string; want: unknown }[];
};

test("공용 시험값 — 크기(실제 꼴의 응답 40개 이상 · 민감 낱말 20개 이상)", () => {
  assert.ok(vectors.extract.length >= 40);
  assert.ok(vectors.sensitive.length >= 20);
  assert.ok(vectors.extract.some((c) => c.want === null), "카드 없는 사례(끝맺음 인사·코드 끝)");
  for (const mode of ["choice", "survey", "fallback"]) {
    assert.ok(vectors.extract.some((c) => (c.want as { mode?: string } | null)?.mode === mode), mode);
  }
});

for (const c of vectors.sensitive) {
  test(`민감 낱말 — ${c.text}`, () => assert.equal(isSensitive(c.text), c.want));
}
for (const c of vectors.compose) {
  test(`답 글 짓기 — ${c.name}`, () => assert.equal(composeAnswer(c.questions, c.answers), c.want));
}
for (const c of vectors.mask) {
  test(`민감 칸 가림 — ${c.name}`, () => {
    const got = maskSecrets(c.text);
    assert.equal(got, c.want);
    assert.equal(maskSecrets(got), got, "두 번 가려도 같다");
  });
}
for (const c of vectors.extract) {
  test(`결정 영역 → 답 카드 — ${c.name}`, () => assert.deepEqual(promptOf(decisionOf(c.response)), c.want));
}

test("답 카드의 질문 문구·선택지는 원문 발췌만 — 결정 영역 글에 그대로 들어 있다(예시 괄호는 떼어 입력칸 예시로)", () => {
  for (const c of vectors.extract) {
    const d = decisionOf(c.response);
    const f = promptOf(d);
    if (!d || !f) continue;
    const flat = d.text.replace(/\*\*|__|`/g, "");
    for (const q of f.questions) {
      const core = q.text.replace(/…$/, "");
      assert.ok(flat.includes(core), `${c.name}: 원문에 없는 질문 문구 "${q.text}"`);
      assert.ok(!/(^|\s)x(\s|$)/.test(q.text) || c.response.includes(" x "), `${c.name}: 코드가 자리표(x)로 바뀌었다 "${q.text}"`);
      for (const o of q.options) assert.ok(flat.includes(o.replace(/…$/, "")), `${c.name}: 원문에 없는 선택지 "${o}"`);
    }
  }
});

const q = (o: Partial<PQuestion>): PQuestion => ({ text: "질문?", kind: "text", options: [], required: true, secret: false, ...o });

test("검토 — 설문·여러 질문·여러 개 고름은 늘, 하나만 고르는 질문 하나는 바로 보낸다", () => {
  assert.equal(needsReview([q({ kind: "single", options: ["A", "B"] })]), false);
  assert.equal(needsReview([q({ kind: "multi", options: ["A", "B"] })]), true);
  assert.equal(needsReview([q({})]), true, "글 칸 하나도 설문");
  assert.equal(needsReview([q({ kind: "single" }), q({ kind: "single" })]), true);
});

test("필수 — 비었으면 번호, '답 안 함'이면 통과 · 공백만은 빈 답", () => {
  const qs = [q({}), q({ required: false }), q({ kind: "single", options: ["A"] })];
  assert.deepEqual(missingRequired(qs, [emptyAnswer(), emptyAnswer(), emptyAnswer()]), [1, 3]);
  assert.deepEqual(missingRequired(qs, [{ ...emptyAnswer(), text: " \n　" }, emptyAnswer(), { ...emptyAnswer(), skip: true }]), [1]);
  assert.deepEqual(missingRequired(qs, [{ ...emptyAnswer(), text: "답" }, emptyAnswer(), { ...emptyAnswer(), other: "C" }]), []);
});

test("검토 화면 — 보낼 글 그대로, 민감 칸 값만 가린다", () => {
  const qs = [q({ text: "접속 비밀번호는?", secret: true }), q({ text: "이름은?" })];
  const ans = [{ ...emptyAnswer(), text: "abc-4800" }, { ...emptyAnswer(), text: "알림판" }];
  const shown = reviewText(qs, ans);
  assert.ok(!shown.includes("abc-4800") && shown.includes(SECRET_MASKED) && shown.includes("알림판"));
  assert.ok(composeAnswer(qs, ans).includes("abc-4800"), "보내는 글에는 값이 있다");
});

test("시간 표기 — 대기 경과 · 남은 시간", () => {
  assert.equal(waitLabel(40_000), "대기 40초");
  assert.equal(waitLabel(3 * 60_000), "대기 3분");
  assert.equal(waitLabel(65 * 60_000), "대기 1시간 5분");
  assert.equal(waitLabel(120 * 60_000), "대기 2시간");
  assert.equal(leftLabel(27_000), "27초 남음");
  assert.equal(leftLabel(12 * 3600_000 - 60_000), "11시간 59분 남음");
  assert.equal(leftLabel(0), "시간 지남");
});

// ── 카드 그리기(SSR) ─────────────────────────────────────────────────────

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let PromptCard: (p: unknown) => unknown;
let AnswerForm: (p: unknown) => unknown;
let PromptQueue: (p: unknown) => unknown;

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
  const m = await vite.ssrLoadModule("/src/components/PromptCards.tsx");
  PromptCard = m.PromptCard;
  AnswerForm = m.AnswerForm;
  PromptQueue = m.PromptQueue;
});
after(async () => {
  await vite?.close();
});

const NOW = Date.parse("2026-10-03T12:00:00Z");
const item = (o: Record<string, unknown>) => ({
  id: "a".repeat(32),
  session_id: "s1",
  session_name: "결제 리팩터링",
  kind: "allow",
  state: "waiting",
  decision: null,
  tool_name: "Bash",
  grade: "B",
  reasons: [],
  mode: "default",
  blocks_terminal: false,
  created_at: new Date(NOW - 20 * 60_000).toISOString(),
  expires_at: new Date(NOW + 11 * 3600_000).toISOString(),
  digest: "d".repeat(64),
  sections: [],
  hidden_chars: false,
  questions: [],
  missing: false,
  unreadable: false,
  cwd: "/w/shop",
  agent_type: null,
  agent_id: null,
  terminal_maybe: false,
  terminal_untracked: false,
  ...o,
});
const unescape = (s: string) => s.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

test("허용 확인 카드 — 긴 명령도 자르지 않고 전부, 위험 경고·드러낸 숨은 글자, 단추 셋, '항상 허용' 없음", () => {
  const long = Array.from({ length: 4000 }, (_, i) => `echo ${i};`).join(" ") + " rm -rf ./build-END";
  const html = render(
    h(PromptCard, {
      p: item({
        grade: "C",
        reasons: ["rm -r/-f — 파일 지우기"],
        hidden_chars: true,
        sections: [
          { key: "command", label: "명령", text: long + "⟨U+202E⟩", model_note: false },
          { key: "description", label: "설명(모델이 쓴 것)", text: "빌드 폴더만 지웁니다", model_note: true },
        ],
      }),
      now: NOW,
      onChanged: () => {},
    }),
  );
  const text = unescape(html);
  assert.ok(text.includes(long + "⟨U+202E⟩"), "명령 전체가 그대로");
  assert.ok(text.includes("rm -rf ./build-END"), "끝까지");
  assert.ok(text.includes("위험할 수 있는 작업입니다") && text.includes("rm -r/-f"), "C 경고");
  assert.ok(text.includes("보이지 않는 글자"), "숨은 글자 경고");
  for (const b of [">허용<", ">거부<", "터미널에서 답하기"]) assert.ok(text.includes(b), b);
  assert.ok(!/항상 허용|always allow|updatedPermissions/i.test(text), "항상 허용 같은 단추·칸이 없다");
  assert.ok(text.includes("대기 20분") && text.includes("남음"), "대기 경과·남은 시간");
  assert.ok(text.includes("실행되는 것은 위 칸"), "모델 설명은 보조로 표시");
});

test("질문 도구 카드 — 질문마다 선택지·설명·기타, 여러 개 표시, auto 모드 고지", () => {
  const html = unescape(
    render(
      h(PromptCard, {
        p: item({
          kind: "choice",
          tool_name: "AskUserQuestion",
          mode: "auto",
          blocks_terminal: true,
          questions: [
            { question: "배포는 언제?", header: "시점", options: [{ label: "오늘", description: null }, { label: "내일", description: "검토 뒤" }], multi: false, secret: false },
            { question: "알릴 곳은?", header: "알림", options: [{ label: "메일", description: null }, { label: "채팅", description: null }], multi: true, secret: false },
          ],
        }),
        now: NOW,
        onChanged: () => {},
      }),
    ),
  );
  for (const s of ["배포는 언제?", "검토 뒤", "알릴 곳은?", "여러 개 고를 수 있음", "기타 — 직접 입력", "추가 확인 없이 실행될 수 있습니다", "터미널 질문 창이 뜨지 않습니다", "검토"]) {
    assert.ok(html.includes(s), s);
  }
  assert.ok(html.includes('type="radio"') && html.includes('type="checkbox"'));
});

test("본문 설문 카드 — 민감 낱말 칸은 기본 가림(●) · 자동 완성 끔 · 세션 기록에 남는다는 고지 · 필수 표시", () => {
  const form = promptOf(decisionOf("배포를 마저 준비하려면 몇 가지가 필요합니다.\n\n1. 서버 접속 비밀번호는 무엇인가요? (예: abc-4800)\n2. 어떤 이름으로 할까요?"));
  assert.equal(form?.mode, "survey");
  const html = unescape(render(h(AnswerForm, { t: { id: 7 }, sessionId: "s1", form, onSent: () => {} })));
  const secret = html.match(/<textarea[^>]*data-secret="1"[^>]*>/)?.[0] ?? "";
  assert.ok(secret.includes('class="pf-input secret"'), "민감 칸은 가림");
  assert.ok(/autocomplete="off"/i.test(secret) && /spellcheck="false"/i.test(secret), "자동 완성·맞춤법 끔");
  assert.ok(secret.includes("민감 항목"), "화면 읽기 프로그램엔 값 대신 민감 항목");
  assert.ok(html.includes("예: abc-4800"), "예시는 입력칸 안내로");
  assert.ok(html.includes("세션 기록(대화 기록 파일)에도 남습니다"), "고지");
  assert.equal((html.match(/\*필수/g) ?? []).length, 2);
  assert.equal((html.match(/data-secret="1"/g) ?? []).length, 1, "민감 낱말 없는 칸은 가리지 않는다");
  assert.ok(html.includes(">검토<"), "설문은 검토를 거친다");
});

test("본문 선택 카드 — 하나 고르기는 검토 없이 보내기 · 기타 직접 입력", () => {
  const form = promptOf(decisionOf("1. A안 — 고친다\n2. B안 — 둔다\n\n어느 쪽으로 할까요?"));
  assert.equal(form?.mode, "choice");
  const html = unescape(render(h(AnswerForm, { t: { id: 8 }, sessionId: "s1", form, onSent: () => {} })));
  assert.ok(html.includes("A안 — 고친다") && html.includes("기타 — 직접 입력"));
  assert.ok(html.includes(">보내기<") && !html.includes(">검토<"));
});

test("거절된 민감 답 — 답 카드와 실패 사유·재시도·취소를 함께 보여 준다", () => {
  const form = promptOf(decisionOf("계좌 번호를 알려주시겠어요?"));
  assert.ok(form);
  const html = unescape(render(h(AnswerForm, {
    t: { id: 9 }, sessionId: "s1", form, onSent: () => {},
    sent: { turn_id: 9, rid: "reply-failed", at: "", state: "rejected", note: "민감 칸 답을 전달할 수 없습니다" },
  })));
  assert.ok(html.includes("보내지 못함") && html.includes("민감 칸 답을 전달할 수 없습니다"));
  assert.ok(html.includes("명령줄 인자로 답을 넘기는 세션에서는 민감 칸이 든 답을 보낼 수 없습니다"));
  assert.ok(html.includes("이 사유로 보내지 못했다면"), "일시 오류를 세션 제한으로 단정하지 않는다");
  assert.ok(html.includes("세션을 다시 열거나 값을 빼고 보내세요"));
  assert.ok(html.includes("<textarea") && html.includes(">다시 시도<") && html.includes(">취소<"));
  assert.ok(!/입력창.*(?:보내|쓰)|입력창에서/.test(html), "일반 입력창으로 우회하지 않는다");
});

test("전달 대기·상태 불명은 성공이 아님 — 값·민감 표시를 유지, 거절 후 수정해서 재전송", () => {
  const qs = [q({ text: "계좌 번호는?", secret: true }), q({ text: "이유는?" })];
  let draft = createAnswerDraft(qs);
  draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "110-234-567890" } });
  draft = answerDraftReducer(draft, { type: "answer", index: 1, answer: { ...emptyAnswer(), text: "환급" } });
  const original = draft.answers;
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "r1", state: "delivering" } });
  assert.equal(draft.stage, "pending");
  assert.equal(draft.answers, original, "대기열 접수 때 값을 지우지 않는다");
  for (const state of ["confirm", null]) {
    draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "r1", state } });
    assert.equal(draft.answers, original, "성공이 확인되지 않은 상태는 값을 남긴다");
    assert.equal(draft.stage, "pending");
  }
  draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "r1", state: "rejected", note: "민감 답 경로 거절" } });
  assert.equal(draft.stage, "edit");
  assert.equal(draft.answers, original, "거절에도 원래 입력값이 남는다");
  assert.deepEqual(draft.secrets, [true, false]);
  assert.match(draft.err ?? "", /민감 답 경로 거절/);
  draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), skip: true } });
  const retryBody = composeAnswer(qs, draft.answers);
  assert.ok(!retryBody.includes("110-234-567890") && retryBody.includes("환급"), "값을 빼고 같은 답 카드에서 보내기 가능");
  assert.ok(retryBody.includes("[민감]"), "재시도도 민감 표시를 지킨다");
});

test("호출 실패도 입력을 유지 — 옛 거절 조회가 재시도 중·새 접수 상태를 덮지 않는다", () => {
  let draft = createAnswerDraft([q({ secret: true })]);
  draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "token-123456" } });
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  draft = answerDraftReducer(draft, { type: "failed", note: "호출 실패" });
  assert.equal(draft.stage, "edit");
  assert.equal(draft.answers[0].text, "token-123456");
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  const old = { type: "observed" as const, delivery: { rid: "old", state: "rejected", note: "옛 거절" } };
  assert.equal(answerDraftReducer(draft, old), draft, "접수 호출 중의 옛 조회 무시");
  draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "new", state: "delivering" } });
  assert.equal(answerDraftReducer(draft, old), draft, "새 답 접수 뒤 옛 거절 무시");
  assert.equal(draft.answers[0].text, "token-123456");
  assert.equal(draft.err, null);
  const earlyRejection = { type: "observed" as const, delivery: { rid: "newer", state: "rejected", note: "접수 직후 거절" } };
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  assert.equal(answerDraftReducer(draft, earlyRejection), draft);
  draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "newer", state: "delivering" } });
  draft = answerDraftReducer(draft, earlyRejection);
  assert.equal(draft.stage, "edit", "접수 결과보다 먼저 조회된 거절도 새 rid에서 재확인한다");
  assert.equal(draft.answers[0].text, "token-123456");
  const src = readFileSync(new URL("../src/components/PromptCards.tsx", import.meta.url), "utf8");
  assert.ok(src.includes("[sent?.rid, sent?.state, sent?.note, draft.rid]"), "전송 호출 중 무시한 조회는 rid 접수 때 재관찰한다");
});

for (const state of ["delivered", "handled"]) {
  test(`${state} 확인 후에만 메모리 입력값 전부 지움`, () => {
    let draft = createAnswerDraft([q({ secret: true }), q({ kind: "single", options: ["A"] })]);
    draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "token-123456" } });
    draft = answerDraftReducer(draft, { type: "answer", index: 1, answer: { ...emptyAnswer(), choice: ["A"], other: "직접 답" } });
    draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "r", state: "delivering" } });
    draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "r", state } });
    assert.deepEqual(draft.answers, [emptyAnswer(), emptyAnswer()]);
    assert.equal(draft.stage, "done");
    assert.ok(!JSON.stringify(draft).includes("token-123456"));
  });
}

test("보낸 줄이 지워진 답 카드 — 전달 기록 없음(gone)은 편집 상태로 돌아가 고치기·다시 보내기, 굳지 않음", () => {
  const qs = [q({ text: "계좌 번호는?", secret: true })];
  let draft = createAnswerDraft(qs);
  draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "110-234-567890" } });
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "r1", state: "delivering" } });
  draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "r1", state: "rejected", note: "거절" } });
  // 거절된 줄의 [지우기] → 서버 조회가 "전달 기록 없음"
  draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "r1", state: "gone" } });
  assert.equal(draft.stage, "edit", "전달 기록이 없는 답 카드는 다시 고치고 보낼 수 있다");
  assert.equal(draft.answers[0].text, "110-234-567890", "고칠 수 있게 메모리 값은 그 카드에 남는다");
  assert.match(draft.err ?? "", /전달 기록이 없습니다/);
  assert.equal(answerDraftVisible(draft, false), true, "이 카드에서 보낸 답은 계속 보인다");
  // 앱을 다시 열어 처음 그릴 때도 굳지 않는다(값은 다시 입력)
  const fresh = createAnswerDraft(qs, { rid: "r1", state: "gone" });
  assert.equal(fresh.stage, "edit");
  assert.equal(answerDraftVisible(fresh, false), false, "지난 요청의 지운 답 카드는 마지막 요청이 아니면 숨는다");
  // 전달된 답의 기록을 지워도 서버는 "전달됨"을 준다 → 완료
  const done = createAnswerDraft(qs, { rid: "r2", state: "delivered" });
  assert.equal(done.stage, "done");
});

test("지운 답 줄 — 카드 그림이 \"전달 확인 중\"이 아니라 입력 칸과 보내기를 보인다", () => {
  const form = promptOf(decisionOf("계좌 번호를 알려주시겠어요?"));
  assert.ok(form);
  const html = unescape(render(h(AnswerForm, {
    t: { id: 11 }, sessionId: "s1", form, onSent: () => {}, active: true,
    sent: { turn_id: 11, rid: "reply-gone", at: "", state: "gone", note: null },
  })));
  assert.ok(!html.includes("전달 확인 중"), "지운 답 줄이 카드를 굳혔다");
  assert.ok(html.includes("<textarea") && html.includes("전달 기록이 없습니다"));
  const delivered = unescape(render(h(AnswerForm, {
    t: { id: 12 }, sessionId: "s1", form, onSent: () => {}, active: true,
    sent: { turn_id: 12, rid: "reply-done", at: "", state: "delivered", note: null },
  })));
  assert.ok(delivered.includes("세션에 전달됨"));
  const chat = readFileSync(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  assert.ok(chat.includes('sent.state !== "gone"'), "지난 요청의 지운 답 카드는 마지막 요청에만 편집 폼을 보인다");
});

test("취소는 입력값을 명시적으로 지움 — 같은 카드로 새 답을 쓸 수 있음", () => {
  let draft = createAnswerDraft([q({ secret: true })]);
  draft = answerDraftReducer(draft, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "token-123456" } });
  draft = answerDraftReducer(draft, { type: "failed", note: "거절" });
  draft = answerDraftReducer(draft, { type: "cancel" });
  assert.deepEqual(draft.answers, [emptyAnswer()]);
  assert.deepEqual(draft.secrets, [true], "다음 입력의 민감 표시도 유지");
  assert.equal(draft.stage, "edit");
  assert.equal(draft.err, null);
  assert.equal(draft.deliveryFailed, false);
});

for (const state of ["delivering", "delivered", "handled", null]) {
  test(`${state ?? "상태 불명"} 카드 — 전달 중 중복 보내기·취소 입력 없이 상태 표시`, () => {
    const form = promptOf(decisionOf("계좌 번호를 알려주시겠어요?"));
    const html = unescape(render(h(AnswerForm, {
      t: { id: 9 }, sessionId: "s1", form, onSent: () => {},
      sent: { turn_id: 9, rid: "r", at: "", state, note: null },
    })));
    assert.ok(!html.includes("<textarea") && !html.includes("<button"));
    assert.ok(html.includes(state === "delivered" ? "세션에 전달됨" : state === "handled" ? "세션이 받아 처리함" : state === null ? "전달 확인 중" : "전달 대기"));
  });
}

test("대화 카드 — 접수 뒤에도 AnswerForm을 같은 자리에 남겨 실패 때 메모리 값 복원", () => {
  const src = readFileSync(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  // 보낸 기록을 지운 답(gone)은 "보낸 기록 있음"으로 치지 않는다 — 지난 요청이면 숨고 마지막 요청이면 편집 상태
  assert.ok(src.includes('active={isLast || (sent !== null && sent.state !== "gone")}'), "답을 시작하지 않은 지난 카드는 숨긴다");
  assert.match(src, /form \? <AnswerForm[^\n]*sent=\{sent\}/, "접수 때 AnswerSent로 바꾸지 않고 같은 폼의 상태를 갱신한다");
  assert.match(src, /const form = useMemo\(\(\) => \(t\.status === "done"/, "page가 먼저 새 요청을 받아도 기존 폼을 unmount하지 않는다");
});

test("새 page가 promptSent보다 먼저 와도 전송한 draft를 유지 — 보이지 않았던 옛 답 폼은 숨김", () => {
  const form = promptOf(decisionOf("계좌 번호를 알려주시겠어요?"));
  const inactive = unescape(render(h(AnswerForm, { t: { id: 9 }, sessionId: "s1", form, active: false, sent: null, onSent: () => {} })));
  assert.equal(inactive, "", "처음 보는 오래된 질문은 답 폼이 열리지 않는다");
  const pending = unescape(render(h(AnswerForm, {
    t: { id: 9 }, sessionId: "s1", form, active: false, onSent: () => {},
    sent: { turn_id: 9, rid: "r", at: "", state: "delivering", note: null },
  })));
  assert.ok(pending.includes("전달 대기"));
  const qs = [q({ secret: true })];
  const unseen = createAnswerDraft(qs);
  assert.equal(answerDraftVisible(unseen, false), false, "오래된 미제출 질문은 비활성");
  let draft = answerDraftReducer(unseen, { type: "answer", index: 0, answer: { ...emptyAnswer(), text: "token-123456" } });
  assert.equal(answerDraftVisible(draft, true), true);
  draft = answerDraftReducer(draft, { type: "stage", stage: "sending" });
  // getChat가 먼저 새 마지막 요청을 돌려줘 active=false. promptSent는 아직 기존 null.
  assert.equal(answerDraftVisible(draft, false), true, "조회 전 전송 호출 중에도 같은 폼 유지");
  draft = answerDraftReducer(draft, { type: "accepted", delivery: { rid: "new", state: "delivering" } });
  assert.equal(answerDraftVisible(draft, false), true, "접수 직후에도 보낸 목록 조회를 기다리지 않는다");
  assert.equal(draft.answers[0].text, "token-123456");
  draft = answerDraftReducer(draft, { type: "observed", delivery: { rid: "new", state: "rejected" } });
  assert.equal(answerDraftVisible(draft, false), true, "실패한 draft는 마지막 요청이 바뀌어도 수정 가능");
  assert.equal(draft.answers[0].text, "token-123456");
  assert.equal(answerDraftVisible(createAnswerDraft(qs), false), false, "다른 요청에 draft를 옮기거나 옛 폼을 열지 않는다");
  draft = answerDraftReducer(draft, { type: "cancel" });
  assert.equal(answerDraftVisible(draft, false), false, "직접 취소하면 비활성 폼을 숨김");
  assert.deepEqual(draft.answers, [emptyAnswer()]);
  const src = readFileSync(new URL("../src/components/PromptCards.tsx", import.meta.url), "utf8");
  assert.ok(src.includes("if (!answerDraftVisible(draft, active)) return null"), "렌더도 같은 판단 함수를 쓴다");
  const chat = readFileSync(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  assert.match(chat, /<AnswerForm key=\{t\.id\}/, "요청 ID로 메모리 경계 유지");
});

test("대기열 목록 — 오래 기다린 요청은 눈에 띄게, '대기 N분'", () => {
  const html = unescape(
    render(
      h(PromptQueue, {
        items: [item({ created_at: new Date(Date.now() - 20 * 60_000).toISOString() }), item({ id: "b".repeat(32), kind: "choice", tool_name: "AskUserQuestion", questions: [{}, {}], created_at: new Date(Date.now() - 60_000).toISOString() }), item({ id: "c".repeat(32), state: "answered" })],
        onOpen: () => {},
      }),
    ),
  );
  assert.ok(html.includes("응답 대기 <strong>2</strong>"), "끝난 것은 세지 않는다");
  assert.ok(html.includes("대기 20분") && html.includes("pq-row long"));
  assert.ok(html.includes("질문 2개") && html.includes("허용 · Bash"));
});

test("설정 안내문 — 훅 설치 칸에 그대로", () => {
  const src = readFileSync(new URL("../src/components/Settings.tsx", import.meta.url), "utf8");
  assert.ok(src.includes('"허용 확인 창을 앱에서 볼 수 있게 됩니다. 앱이 꺼져 있거나 답이 없으면 기존 확인 창이 그대로 뜹니다"'));
  assert.ok(src.includes('data-set-id="hooks-permit-note"'));
});

test("처리된 카드 한 줄 — 허용·거부·답·터미널·만료를 가른다", async () => {
  const { doneLabel } = await import("../src/prompt.ts");
  assert.match(doneLabel("answered", "allow", "allow"), /^허용함/);
  const { byNote } = await import("../src/prompt.ts");
  assert.equal(byNote("phone"), " · 폰에서 답함");
  assert.equal(byNote("desktop") + byNote(null) + byNote(undefined), "", "PC 화면·옛 앱은 꼬리 없음");
  assert.match(doneLabel("answered", "deny", "allow"), /^거부함/);
  assert.match(doneLabel("answered", "allow", "choice"), /^답을 보냈습니다/);
  assert.match(doneLabel("cancelled", "pass", "allow"), /터미널/);
  assert.match(doneLabel("elsewhere", null, "choice"), /터미널에서 먼저/);
  assert.match(doneLabel("expired", null, "allow"), /터미널에서만/);
  // 앱이 답했는데 훅이 그 답을 내지 못하고 끝났다(만료와 거의 동시 · 받을 수 없는 답 · 세션 끝)
  assert.equal(doneLabel("expired", "allow", "allow"), "답이 전달되지 않았습니다 — 터미널에서 답하세요");
  assert.equal(doneLabel("expired", "deny", "allow"), "답이 전달되지 않았습니다 — 터미널에서 답하세요");
  assert.match(doneLabel("gone", "allow", "choice"), /전달되지 않았습니다/);
  assert.match(doneLabel("expired", "pass", "allow"), /터미널에서만/);
});

// ── 독립 리뷰 지적 ─────────────────────────────────────────────────

test("인자를 읽을 수 없는 요청 — [허용] 없이 [거부]·[터미널에서 답하기]만, 안내", () => {
  const html = unescape(render(h(PromptCard, { p: item({ unreadable: true, grade: "C", reasons: ["인자를 읽을 수 없어 앱에서 허용할 수 없습니다"] }), now: NOW, onChanged: () => {} })));
  assert.ok(html.includes("인자를 읽을 수 없어 앱에서 허용할 수 없습니다"));
  assert.ok(!html.includes(">허용<"), "허용 단추가 없다");
  assert.ok(html.includes(">거부<") && html.includes("터미널에서 답하기"));
  // 질문 도구도 답 보내기 없이 터미널만
  const ask = unescape(render(h(PromptCard, { p: item({ kind: "choice", unreadable: true, questions: [] }), now: NOW, onChanged: () => {} })));
  assert.ok(!ask.includes(">보내기<") && !ask.includes(">검토<") && !ask.includes(">거부<") && ask.includes("터미널에서 답하기"));
});

test("작업 폴더 · 하위 에이전트를 원문 그대로 · 터미널에서 이미 답했을 수 있음 안내", () => {
  const longCwd = "/Users/me/work/" + "deep-folder/".repeat(30) + "END";
  const html = unescape(
    render(h(PromptCard, { p: item({ cwd: longCwd, agent_type: "general-purpose", agent_id: "a1b2c3", blocks_terminal: true, terminal_maybe: true, sections: [{ key: "command", label: "명령", text: "ls", model_note: false }] }), now: NOW, onChanged: () => {} })),
  );
  assert.ok(html.includes("작업 폴더") && html.includes(longCwd), "긴 경로도 자르지 않고 전부");
  assert.ok(html.includes("하위 에이전트") && html.includes("general-purpose") && html.includes("a1b2c3"));
  // 하위 에이전트의 요청은 본 대화의 등록부 상태로 짐작하지 않고 하위 에이전트 안내를 보인다
  assert.ok(html.includes('data-pc-terminal="agent"') && !html.includes("터미널에서 이미 처리됐을 수 있습니다"));
  assert.ok(html.includes(">허용<"), "짐작일 뿐이라 단추는 그대로");
  const maybe = unescape(render(h(PromptCard, { p: item({ terminal_maybe: true, sections: [{ key: "command", label: "명령", text: "ls", model_note: false }] }), now: NOW, onChanged: () => {} })));
  assert.ok(maybe.includes("터미널에서 이미 처리됐을 수 있습니다"), "본 대화의 요청은 등록부 짐작 안내");
  const plain = unescape(render(h(PromptCard, { p: item({ sections: [{ key: "command", label: "명령", text: "ls", model_note: false }] }), now: NOW, onChanged: () => {} })));
  assert.ok(!plain.includes("하위 에이전트") && !plain.includes("이미 처리됐을 수") && !plain.includes("알아채지 못할 수"));
});

test("하위 에이전트(백그라운드·모름) 카드 — 터미널에 창이 아직 없을 수 있음 · [터미널에서 답하기]를 눈에 띄게(단추는 하나)", () => {
  const secs = [{ key: "command", label: "명령", text: "ls", model_note: false }];
  const html = unescape(render(h(PromptCard, { p: item({ agent_type: "general-purpose", agent_id: "a1b2c3", blocks_terminal: true, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(!html.includes("터미널에도 같은 확인 창이 떠 있습니다"), "하위 에이전트 카드가 터미널 창이 떠 있다고 단정했다");
  assert.ok(html.includes("하위 에이전트 요청 — 터미널에는 아직 창이 안 떠 있을 수 있습니다") && html.includes("누르면 터미널 창이 뜹니다") && html.includes('data-pc-terminal="agent"'));
  assert.ok(html.includes(">허용<") && html.includes("pc-term-hot"), "단추는 그대로 · 터미널 단추 강조");
  assert.equal(html.split("터미널에서 답하기</button>").length - 1, 1, "터미널 단추는 하나");
  assert.ok(!html.includes("모드)은 앱의 답을 기다리는 동안"), "본 대화용 안내 줄을 겹쳐 보이지 않는다");
  // 경과 시간은 머리줄에(대기 N분 · 남은 시간)
  const old = unescape(render(h(PromptCard, { p: item({ agent_id: "a1b2c3", blocks_terminal: true, created_at: new Date(NOW - 7 * 60_000).toISOString(), sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(old.includes("7분"), "경과 시간");
  // 질문 도구도 같은 안내
  const ask = unescape(render(h(PromptCard, { p: item({ kind: "choice", agent_id: "a1b2c3", blocks_terminal: true, questions: [{ question: "어느 쪽?", header: null, options: [{ label: "A", description: null }], multi: false, secret: false }] }), now: NOW, onChanged: () => {} })));
  assert.ok(ask.includes("터미널에는 아직 창이 안 떠 있을 수 있습니다") && !ask.includes("앱의 답을 기다리는 동안 터미널 질문 창이 뜨지 않습니다"));
  const main = unescape(render(h(PromptCard, { p: item({ terminal_untracked: true, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(main.includes("터미널에도 같은 확인 창이 떠 있습니다") && !main.includes("pc-term-hot"), "본 대화의 manual 요청은 그대로");
});

test("동기 하위 에이전트 카드 — 터미널에도 같은 창 · 먼저 답하면 저절로 닫힘(호출을 못 찾았을 때만 단서 없음 안내)", () => {
  const secs = [{ key: "command", label: "명령", text: "ls", model_note: false }];
  const html = unescape(render(h(PromptCard, { p: item({ agent_type: "general-purpose", agent_id: "a1b2c3", blocks_terminal: false, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(html.includes('data-pc-terminal="agent-alongside"') && html.includes("터미널에도 같은 확인 창이 떠 있습니다") && html.includes("저절로 닫힙니다"));
  assert.ok(!html.includes("아직 창이 안 떠") && !html.includes("pc-term-hot") && !html.includes("알아채지 못할 수"));
  const un = unescape(render(h(PromptCard, { p: item({ agent_id: "a1b2c3", blocks_terminal: false, terminal_untracked: true, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(un.includes("알아채지 못할 수 있습니다"));
});

test("manual 모드에서 이 요청의 호출을 기록에서 고르지 못함 — 터미널 답을 알아채지 못할 수 있다는 안내 · 단추는 그대로", () => {
  const secs = [{ key: "command", label: "명령", text: "ls", model_note: false }];
  const html = unescape(render(h(PromptCard, { p: item({ terminal_untracked: true, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(html.includes("터미널에서 먼저 답해도 앱이 알아채지 못할 수 있습니다") && html.includes('data-pc-terminal="untracked"'));
  assert.ok(html.includes(">허용<") && html.includes("터미널에서 답하기"), "단추는 그대로");
  // 등록부 짐작이 함께 있으면 그 안내 하나만
  const both = unescape(render(h(PromptCard, { p: item({ terminal_untracked: true, terminal_maybe: true, sections: secs }), now: NOW, onChanged: () => {} })));
  assert.ok(both.includes("세션이 지금 확인을 기다리는 상태가 아닙니다") && !both.includes("알아채지 못할 수"));
});

test("긴 명령 — B 등급에도 '끝까지 읽고 정하세요' · 줄·글자 수 · 스크롤 안내", () => {
  const long = Array.from({ length: 60 }, (_, i) => `echo step-${i}`).join("\n") + "\nrm -rf ./important-END";
  const html = unescape(render(h(PromptCard, { p: item({ grade: "B", sections: [{ key: "command", label: "명령", text: long, model_note: false }] }), now: NOW, onChanged: () => {} })));
  assert.ok(html.includes("끝까지 읽고 정하세요"), "B 등급에도 경고");
  assert.ok(html.includes("61줄 · "), "줄 수");
  assert.ok(html.includes("스크롤"), "스크롤 안내");
  assert.ok(html.includes("rm -rf ./important-END"), "자르지 않는다");
  const short = unescape(render(h(PromptCard, { p: item({ grade: "B", sections: [{ key: "command", label: "명령", text: "ls -la", model_note: false }] }), now: NOW, onChanged: () => {} })));
  assert.ok(!short.includes("끝까지 읽고 정하세요") && !short.includes("줄 · "), "짧으면 경고 없음");
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  assert.ok(/\.pc-pre::-webkit-scrollbar\s*\{/.test(css) && /\.pc-pre::-webkit-scrollbar-thumb/.test(css), "늘 보이는 스크롤바");
});

test("질문 도구 답은 번호로 · 직접 입력 상한", async () => {
  const { askPayload, askReady, sizeLabel, hiddenBelow, MAX_ANSWER } = await import("../src/prompt.ts");
  assert.deepEqual(askPayload([{ choice: [2, 0], other: "  " }, { choice: [], other: " 직접 " }]), [
    { index: 0, choice: [0, 2], other: null },
    { index: 1, choice: [], other: " 직접 " },
  ]);
  assert.ok(askReady([{ choice: [1], other: null }]));
  assert.ok(!askReady([{ choice: [], other: null }]), "답 없음");
  assert.ok(!askReady([{ choice: [], other: "가".repeat(MAX_ANSWER + 1) }]), "직접 입력 상한");
  assert.ok(askReady([{ choice: [], other: "가".repeat(MAX_ANSWER) }]));
  assert.equal(sizeLabel("a\nb\nc"), "3줄 · 5자");
  assert.equal(hiddenBelow(1000, 0, 260, 20), 37);
  assert.equal(hiddenBelow(1000, 740, 260, 20), 0);
  // 숨은 글자를 드러낸 질문·선택지도 화면은 그대로 보이고, 답은 번호로 간다
  const html = unescape(
    render(
      h(PromptCard, {
        p: item({ kind: "choice", hidden_chars: true, questions: [{ question: "어느 쪽⟨U+200B⟩?", header: null, options: [{ label: "A⟨U+202E⟩안", description: null }, { label: "B안", description: null }], multi: false, secret: false }] }),
        now: NOW,
        onChanged: () => {},
      }),
    ),
  );
  assert.ok(html.includes("어느 쪽⟨U+200B⟩?") && html.includes("A⟨U+202E⟩안") && html.includes("보이지 않는 글자"));
});


// ── "항상 허용"(Claude Code 의 제안 그대로 — Rust prompt_always) ──────────────────

const SUGG = '[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"mkdir -p out"},{"toolName":"Bash","ruleContent":"cp a.txt out/"}],"behavior":"allow","destination":"localSettings"}]';
const offer = (o: Record<string, unknown> = {}) => ({
  digest: "e".repeat(64),
  raw: SUGG,
  lines: [
    {
      type: "addRules",
      dest: "localSettings",
      dest_label: "이 프로젝트의 내 로컬 설정에 저장(.claude/settings.local.json)",
      persist: true,
      behavior: "allow",
      items: ["Bash(mkdir -p out)", "Bash(cp a.txt out/)"],
      broad: false,
      text: "앞으로 이 규칙에 맞는 호출은 묻지 않고 허용 — 이 프로젝트의 내 로컬 설정에 저장(.claude/settings.local.json)",
    },
  ],
  need: "persist",
  persist: true,
  mode: null,
  warn: [],
  confirm: true,
  pc_why: [],
  ...o,
});

test("항상 허용 — 제안 목록 그대로(규칙 원문 · 저장 위치 · 원문 JSON) · 단추 글 · 한 번 더 확인", async () => {
  const html = unescape(
    render(h(PromptCard, { p: item({ sections: [{ key: "command", label: "명령", text: "mkdir -p out && cp a.txt out/", model_note: false }], always: offer() }), now: NOW, onChanged: () => {} })) as string,
  );
  for (const b of [">허용<", ">거부<", "터미널에서 답하기"]) assert.ok(html.includes(b), b);
  assert.ok(html.includes("Claude Code 가 제안한 그대로"));
  assert.ok(html.includes("<code>Bash(mkdir -p out)</code>") && html.includes("<code>Bash(cp a.txt out/)</code>"), "규칙 글 원문");
  assert.ok(html.includes(".claude/settings.local.json"), "저장 위치");
  assert.ok(html.includes(SUGG), "원문 JSON");
  assert.ok(html.includes("허용 + 앞으로 묻지 않기(설정에 저장)"), "단추 글");
  assert.ok(!html.includes("적용하고 허용"), "확인 단계는 누른 뒤에만");
  const { alwaysLabel } = await import("../src/prompt.ts");
  const line = (type: string, persist: boolean, behavior: string | null = "allow") => ({ type, persist, behavior });
  assert.equal(alwaysLabel({ lines: [line("addRules", false)], mode: null }), "허용 + 이 세션 동안 묻지 않기");
  assert.equal(alwaysLabel({ lines: [line("addDirectories", false, null), line("setMode", false, null)], mode: "acceptEdits" }), "허용 + 폴더 접근 더하기 · acceptEdits 모드로 바꾸기");
  assert.equal(alwaysLabel({ lines: [line("addRules", true, "deny")], mode: null }), "허용 + 규칙 저장");
});

test("항상 허용 — 넓은 규칙·넓은 단계 표시(폰은 범위 모두에서만) · 경고 · 확인 단계 문구", async () => {
  const wide = offer({
    need: "pc",
    lines: [{ type: "addRules", dest: "session", dest_label: "이 세션 동안만", persist: false, behavior: "allow", items: ["Bash"], broad: true, text: "앞으로 이 규칙에 맞는 호출은 묻지 않고 허용 — 이 세션 동안만" }],
    persist: false,
    warn: ["넓은 규칙 — Bash 도구 전체(내용과 상관없이): 이 규칙에 맞는 호출은 이 뒤로 묻지 않고 실행됩니다"],
    pc_why: ["넓은 규칙"],
  });
  const html = unescape(render(h(PromptCard, { p: item({ always: wide }), now: NOW, onChanged: () => {} })) as string);
  assert.ok(html.includes("넓은 규칙") && html.includes("Bash 도구 전체") && html.includes("이 뒤로 묻지 않고 실행됩니다"), "경고");
  assert.ok(html.includes("넓은 선택지(넓은 규칙)") && html.includes("(기본)인 폰만 고를 수 있습니다"), "폰은 범위 모두에서만");
  assert.ok(!html.includes("폰에서는 고를 수 없습니다") && !html.includes("PC 에서만"), "PC 에서만이라고 하지 않는다");
  assert.ok(html.includes('class="pc-always wide"'));
  const m = await vite.ssrLoadModule("/src/components/PromptCards.tsx");
  const AlwaysOffer = m.AlwaysOffer as (p: unknown) => unknown;
  // 확인 단계는 상태(useState)라 SSR 로는 첫 그림만 — 단추·문구가 소스에 있는지만 본다
  const src = readFileSync(new URL("../src/components/PromptCards.tsx", import.meta.url), "utf8");
  assert.ok(src.includes("적용하고 허용") && src.includes("설정 파일에 저장되어 다음 세션에도 적용됩니다") && src.includes("a.confirm ? setConfirming(true)"));
  assert.ok(render(h(AlwaysOffer, { a: offer({ confirm: false, need: "session" }), busy: false, onApply: () => {} })).includes("허용 + "));
});

test("항상 허용 — 처리된 카드 한 줄 · 위험(C) 카드엔 경고와 함께 · 읽을 수 없는 카드엔 없음", async () => {
  const { doneLabel } = await import("../src/prompt.ts");
  assert.match(doneLabel("answered", "allow", "allow", true), /^항상 허용함 — Claude Code 의 제안을 그대로 적용/);
  assert.match(doneLabel("answered", "allow", "allow", false), /^허용함/);
  assert.equal(doneLabel("expired", "allow", "allow", true), "답이 전달되지 않았습니다 — 터미널에서 답하세요");
  const done = unescape(render(h(PromptCard, { p: item({ state: "answered", decision: "allow", always_applied: true }), now: NOW, onChanged: () => {} })) as string);
  assert.ok(done.includes("항상 허용함"));
  // 위험(C) — Rust 가 넓은 단계 + 맨 앞 경고로 싣는다: 카드에 선택지 · 경고 · 넓은 단계 표시
  const riskyWarn = "위험 등급 C 요청(rm -r/-f) — 허용 규칙에 맞는 호출은 이 뒤로 묻지 않고 실행됩니다";
  const risky = unescape(
    render(h(PromptCard, { p: item({ grade: "C", always: offer({ need: "pc", warn: [riskyWarn], pc_why: ["위험 등급 C 요청"] }) }), now: NOW, onChanged: () => {} })) as string,
  );
  assert.ok(risky.includes(riskyWarn) && risky.includes("허용 + ") && risky.includes('class="pc-always wide"'), "위험(C) 카드에도 선택지와 경고");
  // Rust 가 읽을 수 없음엔 always 를 싣지 않는다 — 실렸더라도 읽을 수 없는 카드는 [허용] 류를 그리지 않는다
  const unreadable = unescape(render(h(PromptCard, { p: item({ unreadable: true, grade: "C", always: offer() }), now: NOW, onChanged: () => {} })) as string);
  assert.ok(!unreadable.includes("항상 허용") && !unreadable.includes("허용 + "));
});

test("항상 허용 — 설정 항목·폰별 범위·명령 등록·폰 사유 코드가 Rust 와 같은 이름", () => {
  const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
  const settings = read("src/components/Settings.tsx");
  const index = read("src/settingsIndex.ts");
  for (const id of ["prompts-always", "prompts-always-phone"]) assert.ok(settings.includes(`data-set-id="${id}"`) && index.includes(`id: "${id}"`), id);
  assert.ok(settings.includes('setNum("prompt_always"'));
  const always = read("src-tauri/src/prompt_always.rs");
  assert.ok(always.includes('pub const SETTING: &str = "prompt_always"'));
  // 폰별 범위 — 0~3 네 칸, 기본은 가장 넓은 3(모두). 설정 화면의 "(기본)" 표시가 Rust 기본값과 같은 칸에 있다
  assert.ok(always.includes("pub const PHONE_ALL: i64 = 3;") && always.includes("pub const PHONE_DEFAULT: i64 = PHONE_ALL;") && always.includes("pub const PHONE_SCOPES: [i64; 4] = [0, 1, 2, PHONE_ALL];"));
  const opts = [...settings.matchAll(/<option value=\{(\d)\}>([^<]*)<\/option>/g)].filter((m) => /끔|이 세션|저장|모두/.test(m[2]));
  assert.deepEqual(opts.map((m) => m[1]), ["0", "1", "2", "3"]);
  assert.deepEqual(opts.filter((m) => m[2].includes("(기본)")).map((m) => m[1]), ["3"]);
  const lib = read("src-tauri/src/lib.rs");
  const api = read("src/api.ts");
  for (const cmd of ["prompt_always_phones", "prompt_always_phone_set"]) {
    assert.ok(api.includes(`"${cmd}"`) && lib.includes(`prompt_always::${cmd}`), cmd);
  }
  const rpc = read("src-tauri/src/relay/perm_rpc.rs");
  assert.ok(rpc.includes('"perm_always"') && read("src-tauri/src/relay/p2p/mod.rs").includes('("perm2", Caps::PERM2)'));
  // 앱은 규칙을 짓지 않는다 — 화면이 보내는 것은 digest 뿐(규칙 글·updatedPermissions 를 만드는 곳이 없다)
  assert.ok(!/updatedPermissions/.test(read("src/components/PromptCards.tsx")) && !/updatedPermissions/.test(api.replace(/\/\*\*[^]*?\*\//g, "")));
});
