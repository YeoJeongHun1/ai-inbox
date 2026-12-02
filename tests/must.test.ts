// 반드시 답해야 할 사항 시험 — `npm test`.
// 1) 화면 규칙(src/must.ts): 갈래 다섯(+터미널 확인 창) · 띠의 순서·수·"이전 요청 #N" · 여러 세션 요약 · 접기가 지우지 못함 · 읽음과 무관 ·
//    [답하지 않겠습니다] 확인 단계 · 사유 가림 미리보기 · 닫힌 까닭 문구 · Rust 와 같은 고정 문구
// 2) 컴포넌트를 Vite SSR 로 그려 — '!' 는 글자로(색에만 기대지 않음) · "반드시 답해야 합니다" · 새 요청 20개 뒤에도 띠가 그 항목을 보임 ·
//    접은 카드에도 '!' · 확인 단계 화면 · 목록 요약
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import {
  activationBlocked,
  ACTIVATION_GUARD_MS,
  armActivationGuard,
  BAND_ROWS,
  bandOf,
  closedLabel,
  declineDefault,
  maskDigitRuns,
  MUST_FOCUS_SELECTOR,
  mustFocusTarget,
  normalizeReason,
  DECLINE_NOTE,
  declineChoices,
  declineReducer,
  dockReducer,
  dockRows,
  MUST_TEXT,
  oldestFirst,
  reasonPreview,
  reasonShown,
  reasonTooLong,
  REASON_INPUT_MAX,
  REASON_MAX,
  shapeOf,
  sidebarSummary,
  textFormOf,
  turnFlag,
  waitNote,
  whereLabel,
  type DeclineState,
} from "../src/must.ts";
import { doneLabel } from "../src/prompt.ts";
import type { MustClosed, MustItem } from "../src/api.ts";

const NOW = Date.parse("2026-10-05T12:00:00Z");
const ago = (min: number) => new Date(NOW - min * 60_000).toISOString();

const item = (o: Partial<MustItem>): MustItem => ({
  key: "t:1",
  kind: "text",
  session_id: "s1",
  session_name: "결제 리팩터링",
  turn_id: 1,
  seq: 3,
  prompt_id: null,
  since: ago(30),
  summary: "어느 쪽으로 할까요?",
  latest: true,
  sending: false,
  archived: false,
  live: true,
  ...o,
});

const CHOICE = "두 가지 방법이 있습니다.\n\n1. 한도 표를 늘린다\n2. 새 표를 만든다\n\n어느 쪽으로 할까요?";
const SURVEY = "지원서를 쓰려면 몇 가지가 필요합니다.\n\n1. 희망 직무는 무엇인가요?\n2. 입사 가능 시기는 언제인가요?\n3. 강조할 프로젝트가 있나요?";
const FREE = "정리를 마쳤습니다. 이 방향으로 계속 진행할까요?";

// ── 규칙 ────────────────────────────────────────────────────────────────────

test("고정 문구는 Rust must::DECLINE_NOTE 와 같은 글", () => {
  const rs = readFileSync(new URL("../src-tauri/src/must.rs", import.meta.url), "utf8");
  assert.ok(rs.includes(`pub const DECLINE_NOTE: &str = "${DECLINE_NOTE}";`));
  assert.ok(DECLINE_NOTE.includes("답하지 않기로 했습니다") && DECLINE_NOTE.includes("이 질문에 대해서만"));
  // 지금 하는 다른 작업을 멈추게 하거나 "가능한 범위에서 진행"을 권하지 않는다(꺼진 세션을 이어 실행했을 때 새 작업을 벌이지 않게)
  assert.ok(!DECLINE_NOTE.includes("작업을 멈추세요") && !DECLINE_NOTE.includes("가능한 범위에서 진행"));
});

test("갈래 — 허용 확인 · 질문 도구 · 본문 선택지 · 설문 · 자유 질문 · 터미널 확인 창", () => {
  assert.equal(shapeOf({ kind: "allow" }), "allow");
  assert.equal(shapeOf({ kind: "choice" }), "ask_tool");
  assert.equal(shapeOf({ kind: "wait" }), "wait");
  const c = textFormOf(CHOICE, "어느 쪽으로 할까요?");
  assert.equal(shapeOf({ kind: "text" }, c.form, c.free), "pick");
  assert.equal(c.form.questions[0].options.length, 2);
  const s = textFormOf(SURVEY, "강조할 프로젝트가 있나요?");
  assert.equal(shapeOf({ kind: "text" }, s.form, s.free), "survey");
  assert.equal(s.form.questions.length, 3);
  const f = textFormOf(FREE, "이 방향으로 계속 진행할까요?");
  assert.equal(shapeOf({ kind: "text" }, f.form, f.free), "free");
  // 결정 영역을 못 찾은 물음(Rust 판정만 있음) — 묻는 줄 하나에 입력칸 하나
  const g = textFormOf("배포는 지시가 있을 때만 하겠습니다", "배포해도 될까요?");
  assert.equal(shapeOf({ kind: "text" }, g.form, g.free), "free");
  assert.deepEqual(g.form.questions, [{ text: "배포해도 될까요?", kind: "text", options: [], placeholder: null }]);
});

test("[답하지 않겠습니다] 고를 수 있는 것 — 훅 요청은 알림(거부)만 · 본문은 알림/알리지 않음 · 터미널 확인 창은 알리지 않음만", () => {
  assert.deepEqual(declineChoices("allow"), ["notify"]);
  assert.deepEqual(declineChoices("choice"), ["notify"]);
  assert.deepEqual(declineChoices("text"), ["notify", "quiet"]);
  assert.deepEqual(declineChoices("wait"), ["quiet"]);
});

test("확인 단계 — 처음 누르면 확인, 확인에서만 보냄 · 실패하면 확인으로 돌아가 이유 · 보내는 중엔 취소 안 됨", () => {
  let s: DeclineState = { stage: "idle" };
  assert.deepEqual(declineReducer(s, { type: "send" }), s, "확인 단계 없이 보내지 않는다");
  s = declineReducer(s, { type: "open", kind: "text" });
  assert.deepEqual(s, { stage: "confirm", reason: "", how: "notify", err: null });
  s = declineReducer(s, { type: "how", how: "quiet" });
  s = declineReducer(s, { type: "reason", reason: "가".repeat(REASON_MAX + 50) });
  assert.equal(s.stage === "confirm" && [...s.reason].length, REASON_MAX + 50, "입력은 200자에서 자르지 않는다(가린 뒤 자르는 것은 저장할 때)");
  s = declineReducer(s, { type: "send" });
  assert.equal(s.stage, "sending");
  assert.equal(declineReducer(s, { type: "cancel" }).stage, "sending");
  s = declineReducer(s, { type: "failed", err: "세션을 찾을 수 없습니다" });
  assert.equal(s.stage === "confirm" && s.err, "세션을 찾을 수 없습니다");
  assert.equal(s.stage === "confirm" && s.how, "quiet", "고른 것을 잃지 않는다");
  assert.deepEqual(declineReducer(s, { type: "cancel" }), { stage: "idle" });
  assert.equal(declineReducer({ stage: "idle" }, { type: "open", kind: "wait" }).stage === "confirm" && (declineReducer({ stage: "idle" }, { type: "open", kind: "wait" }) as { how: string }).how, "quiet");
  assert.equal((declineReducer({ stage: "idle" }, { type: "open", kind: "allow" }) as { how: string }).how, "notify");
});

test("꺼진 세션의 본문 물음 — [답하지 않겠습니다]의 기본은 '알리지 않고 닫기'(알리면 세션을 이어서 실행한다 — 사람이 고를 때만)", () => {
  assert.equal(declineDefault({ kind: "text", live: false }), "quiet");
  assert.equal(declineDefault({ kind: "text", live: true }), "notify");
  assert.equal(declineDefault({ kind: "allow", live: false }), "notify", "훅 요청은 세션이 앱의 답을 기다리는 중 — 거부로 알림뿐");
  assert.equal(declineDefault({ kind: "wait", live: true }), "quiet");
  const off = declineReducer({ stage: "idle" }, { type: "open", kind: "text", live: false });
  assert.equal(off.stage === "confirm" && off.how, "quiet");
  // 사람이 고르면 알린다
  assert.equal((declineReducer(off, { type: "how", how: "notify" }) as { how: string }).how, "notify");
});

test("이미 말을 보낸 뒤의 본문 물음 — [답하지 않겠습니다]의 기본은 '알리지 않고 닫기'(알리기는 사람이 고를 때만)", () => {
  assert.equal(declineDefault({ kind: "text", live: true, replied: true }), "quiet");
  assert.equal(declineDefault({ kind: "text", live: true, replied: false }), "notify");
  assert.equal(declineDefault({ kind: "text", live: true }), "notify", "모르면(옛 응답) 지금처럼");
  assert.equal(declineDefault({ kind: "allow", live: true, replied: true }), "notify", "훅 요청은 거부로 알림뿐");
  const s = declineReducer({ stage: "idle" }, { type: "open", kind: "text", live: true, replied: true });
  assert.equal(s.stage === "confirm" && s.how, "quiet");
  assert.equal((declineReducer(s, { type: "how", how: "notify" }) as { how: string }).how, "notify", "사람이 고르면 알린다");
  // 화면이 항목의 replied 를 넘긴다
  const ui = readFileSync(new URL("../src/components/MustAnswer.tsx", import.meta.url), "utf8");
  assert.ok(ui.includes("replied: item.replied"));
});

test("낮은 창(560px) — 떠 있는 [모두 읽음]·[↓ N] 은 작고 모서리에 붙고, 떠 있는 동안 대화 끝을 그만큼 더 내린다", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const low = css.slice(css.indexOf("@media (max-height: 700px)"));
  assert.ok(/\.jump-group\s*\{[^}]*bottom:\s*8px/.test(low), "낮은 창의 단추 묶음 위치");
  assert.ok(/\.chat-body\.has-jump \.chat-inner\s*\{[^}]*padding-bottom/.test(low), "낮은 창의 대화 끝 여백");
  assert.ok(/\.chat-body\.has-jump \.chat-inner\s*\{[^}]*padding-bottom/.test(css.slice(0, css.indexOf("@media (max-height: 700px)"))), "보통 창의 대화 끝 여백");
  const chat = readFileSync(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  assert.ok(chat.includes('sessionUnread > 0 ? "has-jump" : ""'), "단추가 떠 있을 때만 여백");
});

test("사유 입력 — 입력칸은 200자에서 자르지 않는다(붙여넣은 값이 경계에서 잘려 가림을 피하지 않게) · 상한을 넘으면 보내지 않는다", () => {
  let s: DeclineState = declineReducer({ stage: "idle" }, { type: "open", kind: "text", live: true });
  // 붙여넣기 — 카드번호가 200자 경계에 걸친다
  const pasted = `${"가".repeat(193)} 카드 4111 1111 1111 1111 ${"나".repeat(300)}`;
  s = declineReducer(s, { type: "reason", reason: pasted });
  assert.equal(s.stage === "confirm" && s.reason, pasted, "입력을 자르지 않았다");
  const shown = reasonShown(pasted)!;
  assert.ok(!shown.includes("41"), shown);
  assert.equal(reasonTooLong(pasted), false);
  const huge = "가".repeat(REASON_INPUT_MAX + 1);
  assert.equal(reasonTooLong(huge), true);
  const big = declineReducer(s, { type: "reason", reason: huge });
  assert.equal(declineReducer(big, { type: "send" }).stage, "confirm", "상한을 넘은 사유는 보내지 않는다");
  // 입력칸에 maxLength 가 없다(브라우저가 붙여넣기를 먼저 자르지 않게)
  const ui = readFileSync(new URL("../src/components/MustAnswer.tsx", import.meta.url), "utf8");
  assert.ok(!/maxLength=\{REASON_MAX\}/.test(ui), "사유 입력칸이 200자에서 자른다");
});

test("사유 미리보기는 입력 길이에 비례 — 10만 자도 50ms 안 · 상한을 넘은 입력은 미리보기를 만들지 않는다", () => {
  // 숫자열이 많고(민감 낱말 앞 판정이 숫자열마다 돈다) 민감 낱말도 있는 긴 붙여넣기
  const line = "2026-10-05 12:34:56 INFO id=12345 took 37ms 비밀번호 1234 카드 4111 1111 1111 1111 PIN: 20000101 ";
  const huge = line.repeat(Math.ceil(100_000 / line.length)).slice(0, 100_000);
  reasonShown(huge.slice(0, 2_000)); // 정규식 준비
  let best = Infinity;
  for (let i = 0; i < 3; i++) {
    const t = performance.now();
    const out = reasonShown(huge)!;
    best = Math.min(best, performance.now() - t);
    assert.ok(!out.includes("4111") && [...out].length === REASON_MAX + 1, out);
  }
  assert.ok(best < 50, `10만 자 미리보기 ${best.toFixed(1)}ms`);
  // 앞 글 창을 줄여도 결과는 같다 — 숫자열 앞 구분자가 길어도 · 낱말이 창 경계에 걸쳐도
  for (const [raw, want] of [
    [`${"가".repeat(5_000)} 비밀번호 :::::::: 20000101`, `${"가".repeat(5_000)} 비밀번호 :::::::: [숫자 가림]`],
    [`${"x".repeat(5_000)}passphrase으로 20000101`, `${"x".repeat(5_000)}passphrase으로 20000101`],
    [`${"x".repeat(5_000)} passphrase으로 20000101`, `${"x".repeat(5_000)} passphrase으로 [숫자 가림]`],
  ] as const) assert.equal(maskDigitRuns(raw), want, raw.slice(-30));
  // 상한을 넘은 입력은 미리보기를 만들지 않는다 — 가림을 돌리지 않으니 100만 자도 바로 null
  const over = huge.repeat(10);
  assert.ok(reasonTooLong(over));
  const t0 = performance.now();
  assert.equal(reasonPreview(over), null);
  assert.ok(performance.now() - t0 < best + 20, `상한을 넘은 입력의 미리보기가 가림을 돌렸다 ${(performance.now() - t0).toFixed(1)}ms`);
  assert.equal(reasonPreview("가".repeat(REASON_INPUT_MAX + 1)), null, "상한 바로 위");
  // 상한 안이면 저장될 글 그대로(경계 포함)
  const edge = `카드 1234-5678-9012-3456 ${"가".repeat(REASON_INPUT_MAX - 30)}`;
  assert.ok(!reasonTooLong(edge));
  assert.equal(reasonPreview(edge), reasonShown(edge));
  assert.ok(!reasonPreview(edge)!.includes("1234"));
  assert.equal(reasonPreview("  "), null, "빈 사유");
});

test("카드를 열 때 초점 — 카드 칸(tabindex=-1)으로만 · 단추·입력칸은 고르지 않는다", () => {
  const button = { name: "허용 단추", matches: () => false, querySelector: () => null };
  const card = {
    name: "카드",
    matches: (sel: string) => sel === MUST_FOCUS_SELECTOR,
    querySelector: (sel: string) => (sel.includes("button") || sel.includes(".btn") ? button : null),
  };
  assert.equal(mustFocusTarget(card)?.name, "카드");
  // 카드 칸 안쪽의 표시를 찾는 경우에도 그 표시만(단추가 아니다)
  const inner = { name: "머리", matches: () => false, querySelector: () => null };
  const wrap = { name: "감싼 칸", matches: () => false, querySelector: (sel: string) => (sel === MUST_FOCUS_SELECTOR ? inner : button) };
  assert.equal(mustFocusTarget(wrap)?.name, "머리");
  // ChatView 가 쓰는 길이 이 함수 하나뿐이다 — 예전 선택자(첫 단추)는 남아 있지 않다
  const chat = readFileSync(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  assert.ok(chat.includes("mustFocusTarget(card)") && !chat.includes(".must-card-body button.btn"));
});

test("카드를 연 직후 실수 방지 — 0.8초 안의 키보드 누름(Enter/Space · detail=0)은 무시, 마우스 누름은 그대로", () => {
  const t0 = 1_000_000;
  assert.equal(activationBlocked(0, t0), false, "열기 전에는 막지 않는다");
  armActivationGuard(t0);
  assert.equal(activationBlocked(0, t0 + 100), true);
  assert.equal(activationBlocked(0, t0 + ACTIVATION_GUARD_MS - 1), true);
  assert.equal(activationBlocked(1, t0 + 100), false, "마우스는 막지 않는다");
  assert.equal(activationBlocked(0, t0 + ACTIVATION_GUARD_MS), false);
  assert.equal(ACTIVATION_GUARD_MS, 800);
  // [허용]·[보내기]·[검토]·주 단추가 이 검사를 거친다
  const cards = readFileSync(new URL("../src/components/PromptCards.tsx", import.meta.url), "utf8");
  assert.ok((cards.match(/activationBlocked\(e\.detail, Date\.now\(\)\)/g) ?? []).length >= 5, "주 단추마다 막기");
});

test("사유 미리보기 — 한 줄로 · 민감 낱말이 있으면 값처럼 보이는 낱말만 가림(Rust clean_reason 과 같은 규칙)", () => {
  assert.equal(reasonShown("  \n "), null);
  assert.equal(reasonShown("다른 세션에서\n정함 "), "다른 세션에서 정함");
  // 낱말만 있는 사유는 그대로(예전 개발 판은 통째로 가렸다)
  for (const s of ["연봉은 말하기 싫음", "비밀번호 바꿔야 해서", "토큰 만료", "주민센터 서류 대기", "pw 정책 확인 중", "OTP 기기 분실", "API 키 교체 일정 때문"]) assert.equal(reasonShown(s), s, s);
  assert.equal(reasonShown("my PIN is 0420"), "my PIN is [가림]");
  assert.equal(reasonShown("비번은 hunter2 였음"), "비번은 [가림] 였음");
  assert.equal(reasonShown("pw=Passw0rd 로 바꿈"), "[가림] 로 바꿈");
  assert.equal([...reasonShown("나".repeat(300))!].length, REASON_MAX + 1);
  // 가린 뒤에 자른다 — 200자 경계에 걸친 카드번호의 앞부분이 남지 않는다
  const edge = reasonShown(`${"가".repeat(192)} 카드 1234-5678-9012-3456`)!;
  assert.ok(!edge.includes("1234"), edge);
});

/** Rust `must_tests::DIGIT_CASES` 와 같은 사례(Rust 시험이 이 파일에 같은 글이 있는지 본다) */
const DIGIT_CASES: [string, string][] = [
  ["송금 110\u200b234\u200b567890", "송금 [숫자 가림]"],
  ["카드 １２３４５６７８９０１２", "카드 [숫자 가림]"],
  ["전화 010–1234–5678", "전화 [숫자 가림]"],
  ["전화 010 - 1234 - 5678 로", "전화 [숫자 가림] 로"],
  ["번호 1234_5678_9012", "번호 [숫자 가림]"],
  ["이체 110/234/567890", "이체 [숫자 가림]"],
  ["금액 1,234,567,890원", "금액 [숫자 가림]원"],
  ["2026-10-05 에 받은 12345678 코드", "2026-10-05 에 받은 [숫자 가림] 코드"],
  ["카드 1234 5678 9012 3456 만료", "카드 [숫자 가림] 만료"],
  ["전화 010.123.4567", "전화 [숫자 가림]"],
  ["번호 123.456.789.012", "번호 [숫자 가림]"],
  ["카드 4111 -- 1111 --", "카드 [숫자 가림] --"],
  ["PIN 12", "PIN [가림]"],
  ["PIN은 37이야 비밀번호 앞 2자리", "PIN은 [가림] 비밀번호 앞 2자리"],
  // 민감 낱말 바로 뒤의 8자리는 날짜 꼴이어도 가림 우선
  ["암호 20000101", "암호 [가림]"],
  ["패스워드 20000101", "패스워드 [가림]"],
  ["비밀번호는 19991231", "비밀번호는 [가림]"],
  ["PIN: 20000101", "PIN: [가림]"],
  ["코드 20000101", "코드 [숫자 가림]"],
  ["인증 코드 2026-10-05", "인증 코드 [숫자 가림]"],
  ["code=20261005", "code=[숫자 가림]"],
  // 날짜 꼴이 낀 긴 숫자열 — 카드·계좌 낱말 뒤 · 같은 구분자로 넷 이상 이어진 11자리 이상(계좌·카드 길이)은 가림 우선
  ["카드 11-22-2019-3344", "카드 [숫자 가림]"],
  ["계좌 110-11-22-2019", "계좌 [가림]"],
  ["송금처 110-11-22-2019", "송금처 [숫자 가림]"],
  ["4111.12.12.2019.5555 결제", "[숫자 가림] 결제"],
  ["만료 12-31-1999-1234", "만료 [숫자 가림]"],
  // 연-월-일로 시작하는 파일 이름 꼴이어도 민감 낱말 뒤면 가림 우선 · 뒤에 붙은 8자리 이상은 가림
  ["카드 2026-10-05-1530", "카드 [숫자 가림]"],
  ["주문 2026-10-05-1234-5678 확인", "주문 2026-10-05-[숫자 가림] 확인"],
  // 연-월-일로 시작해도 뒤 무리가 5자리 이상이면 시각·순번이 아니다(파일 이름 꼴의 뒤 무리는 4자리까지) — 통째로 가림
  ["주문 2026-10-05-12345 확인", "주문 [숫자 가림] 확인"],
  ["백업 2026-10-05-1530-123456 확인", "백업 [숫자 가림] 확인"],
];

test("숫자열 가림 — 날짜·버전·IP 는 그대로, 보이지 않는 공백·전각 숫자·엔대시·' - '·' -- '·'_'·'/'·',' 로 나눈 숫자 · 점으로 나눈 전화번호는 가림", () => {
  for (const s of [
    "2026-10-05 1.2.3 배포 뒤 결정",
    "2026.10.05 회의에서",
    "2026/10/05 기준",
    "v10.15.7 에서 재현",
    "192.168.0.1 서버",
    "3일 뒤 · 10시 30분",
    "20261005 회의에서 정함",
    "2025-2026 계획에 따름",
    "192.168.100.200 서버 점검",
    "비밀번호 10번 틀림",
    "05.10.2026 회의에서",
    "10/05/2026 배포",
    "1.2.2026 기준",
    "barcode 20261005 스캔",
    "암호화 방식 변경 2026-10-05",
    "시간 2026/10/05/12 기준",
    "카드뉴스 2026-10-05 발행",
    "backup-2026-10-05-1530.sql 복원 뒤 결정",
    "log_2026-10-05-001 확인",
    "2026/10/05/1530 기준",
    "2026.10.05.15.30 회의",
  ]) {
    assert.equal(reasonShown(s), s, s);
  }
  for (const [raw, want] of DIGIT_CASES) assert.equal(reasonShown(raw), want, raw);
  assert.equal(normalizeReason("a\u200bb\ufeffc ｄ"), "abc ｄ", "보이지 않는 글자만 뺀다(전각 글자는 숫자만 바꾼다)");
  assert.equal(maskDigitRuns("12345678"), "[숫자 가림]");
  assert.equal(maskDigitRuns("1234567"), "1234567", "7자리는 그대로");
});

test("띠 — 오래된 것부터 순번 · 수 · 마지막 요청이 아니면 '이전 요청 #N 의 답 필요' · 대기 시간", () => {
  const items = [
    item({ key: "t:9", seq: 12, since: ago(5), summary: "배포할까요?" }),
    item({ key: "t:1", seq: 3, since: ago(80), latest: false }),
    item({ key: "p:a", kind: "allow", seq: null, turn_id: null, since: ago(20), summary: "Bash 실행 허용" }),
  ];
  const b = bandOf(items, NOW);
  assert.equal(b.count, 3);
  assert.deepEqual(b.rows.map((r) => [r.order, r.key, r.where]), [
    [1, "t:1", "이전 요청 #3 의 답 필요"],
    [2, "p:a", "지금 요청"],
    [3, "t:9", "#12 요청"],
  ]);
  assert.deepEqual(b.rows.map((r) => r.age), ["대기 1시간 20분", "대기 20분", "대기 5분"]);
  assert.equal(b.rows[1].label, "허용 확인");
  assert.equal(whereLabel({ kind: "wait", seq: 4, latest: true }), "#4 요청");
});

test("새 요청 20개가 쌓여도 — 앞 요청의 물음은 띠 첫 줄에 '이전 요청 #1' 로 남는다(밀린 작업)", () => {
  // Rust 가 대기열에서 들어간 새 요청으로는 닫지 않는다(must_tests). 화면은 받은 항목만 그린다 — 새 요청 수와 상관없이
  const items = [item({ key: "t:1", seq: 1, since: ago(120), latest: false })];
  const b = bandOf(items, NOW);
  assert.equal(b.rows[0].where, "이전 요청 #1 의 답 필요");
  assert.equal(b.count, 1);
});

test("여러 세션 동시 미해결 — 세션별 수 · 가장 오래 기다린 세션 먼저 · 보관 표시", () => {
  const items = [
    item({ key: "t:1", session_id: "s1", since: ago(10) }),
    item({ key: "t:2", session_id: "s2", session_name: "문서 사이트", since: ago(90), archived: true }),
    item({ key: "p:b", kind: "choice", session_id: "s1", since: ago(40), turn_id: null, seq: null }),
    item({ key: "w:7", kind: "wait", session_id: "s3", session_name: "로그 수집기", since: ago(5) }),
  ];
  const s = sidebarSummary(items);
  assert.equal(s.total, 4);
  assert.deepEqual(s.sessions.map((x) => [x.session_id, x.n, x.first.key]), [
    ["s2", 1, "t:2"],
    ["s1", 2, "p:b"],
    ["s3", 1, "w:7"],
  ]);
  assert.ok(s.sessions[0].archived);
  assert.deepEqual(oldestFirst(items).map((i) => i.key), ["t:2", "p:b", "t:1", "w:7"]);
});

test("접기·모두 접기는 항목을 지우지 못한다 — 접힌 카드도 그대로(머리줄의 '!')", () => {
  const items = [item({ key: "t:1" }), item({ key: "t:2", turn_id: 2, since: ago(60) })];
  let ui = dockReducer({ collapsed: [] }, { type: "toggle", key: "t:1" });
  assert.deepEqual(dockRows(items, ui).map((r) => [r.item.key, r.collapsed]), [["t:2", false], ["t:1", true]]);
  ui = dockReducer(ui, { type: "collapseAll", keys: items.map((i) => i.key) });
  assert.equal(dockRows(items, ui).length, 2, "접어도 두 장");
  assert.ok(dockRows(items, ui).every((r) => r.collapsed));
  ui = dockReducer(ui, { type: "expand", key: "t:2" });
  assert.deepEqual(ui.collapsed, ["t:1"]);
  assert.deepEqual(dockReducer(ui, { type: "expandAll" }), { collapsed: [] });
});

test("카드의 '!' 는 읽음·별표와 무관 — 열린 항목·닫힌 까닭만 본다", () => {
  const open = [item({ key: "t:5", turn_id: 5 })];
  const closed: MustClosed[] = [{ turn_id: 6, prompt_id: null, how: "quiet", at: ago(1), reason: "질문이 아님", note: null, delivery: null, next_seq: null, by: "desktop" }];
  // turnFlag 는 요청의 읽음 상태를 받지 않는다 — 같은 입력이면 같은 결과
  assert.equal(turnFlag(5, open, closed).open?.key, "t:5");
  assert.equal(turnFlag(6, open, closed).closed?.how, "quiet");
  assert.deepEqual(turnFlag(7, open, closed), { open: null, closed: null });
});

test("닫힌 까닭 문구 — 답 전달 · 답하지 않기(누가·언제·사유·알림 상태) · 알리지 않고 · /clear · 세션 끝 · 터미널의 다음 요청", () => {
  const base: MustClosed = { turn_id: 1, prompt_id: null, how: "answer", at: "10:32", reason: null, note: null, delivery: null, next_seq: null, by: "desktop" };
  assert.equal(closedLabel(base), "답이 세션에 전달되어 닫혔습니다 · 10:32");
  assert.equal(closedLabel({ ...base, how: "decline", reason: "다른 세션에서 정함", delivery: "delivered" }), "답하지 않기로 했습니다 — 세션에 알렸습니다 · 10:32 · Conoti AI · 사유: 다른 세션에서 정함");
  assert.ok(closedLabel({ ...base, how: "decline", delivery: "rejected" }).includes("세션에 알리지 못했습니다"));
  assert.ok(closedLabel({ ...base, how: "decline", turn_id: null, prompt_id: "x" }).includes("거부로 알렸습니다"));
  assert.equal(closedLabel({ ...base, how: "quiet" }), "알리지 않고 닫았습니다 · 10:32 · Conoti AI");
  assert.equal(closedLabel({ ...base, how: "clear" }), "대화가 /clear 로 끝나 저절로 닫혔습니다 · 10:32");
  assert.equal(closedLabel({ ...base, how: "end" }), "세션이 끝나 저절로 닫혔습니다 · 10:32");
  assert.equal(closedLabel({ ...base, how: "terminal", next_seq: 4 }), "터미널에서 다음 요청 #4을 보내 저절로 닫혔습니다 · 10:32");
});

test("훅 요청을 답하지 않기로 닫은 카드 — 거부로 알림 · 훅 대기가 끝나 전달 못 함(만료 · 세션 끝)", () => {
  assert.equal(doneLabel("answered", "decline", "allow"), "답하지 않기로 했습니다 — Claude Code 에 거부로 알렸습니다");
  assert.equal(doneLabel("answered", "decline", "choice"), "답하지 않기로 했습니다 — Claude Code 에 거부로 알렸습니다");
  assert.equal(doneLabel("expired", "decline", "allow"), "답하지 않기로 했지만 전달되지 않았습니다 — 터미널에서 답하세요");
  assert.equal(doneLabel("gone", "decline", "choice"), "답하지 않기로 했지만 세션이 끝나 전달되지 않았습니다");
  assert.equal(doneLabel("answered", "deny", "allow"), "거부함 — Claude Code 에 넘겼습니다", "기존 거부는 그대로");
});

// ── 컴포넌트(Vite SSR) ─────────────────────────────────────────────────────

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let M: Record<string, (p: unknown) => unknown>;
const unescape = (s: string) => s.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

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
  M = (await vite.ssrLoadModule("/src/components/MustAnswer.tsx")) as Record<string, (p: unknown) => unknown>;
});
after(async () => {
  await vite?.close();
});

const markCount = (html: string) => (html.match(/class="must-mark[^"]*"[^>]*>!</g) ?? []).length;

test("SSR — 카드의 '!' 는 글자 '!' + '반드시 답해야 합니다'(색에만 기대지 않음) · 스크린 리더 이름", () => {
  const html = unescape(render(h(M.MustFlag, { open: item({ seq: 3, latest: false }), closed: null, onJump: () => {} })));
  assert.equal(markCount(html), 1);
  assert.ok(!html.includes('role="status"') && !html.includes("aria-live"), "카드마다 알림 영역을 두지 않는다(띠 하나만)");
  assert.ok(html.includes('aria-label="반드시 답해야 함"'));
  assert.ok(html.includes(MUST_TEXT));
  assert.ok(html.includes("이전 요청 #3 의 답 필요"));
  assert.ok(html.includes("답하기 칸으로"));
  const closedHtml = unescape(render(h(M.MustFlag, { open: null, closed: { turn_id: 3, prompt_id: null, how: "terminal", at: null, reason: null, note: null, delivery: null, next_seq: 5, by: null } })));
  assert.ok(closedHtml.includes("터미널에서 다음 요청 #5을 보내 저절로 닫혔습니다") && markCount(closedHtml) === 0);
});

test("SSR — 상단 띠: 수 · 첫 항목 [답하기] · 오래된 것부터 2줄 + '외 N건' · [접기] · 알림 영역은 띠의 수 하나뿐", () => {
  const items = Array.from({ length: 5 }, (_, i) => item({ key: `t:${i}`, turn_id: i, seq: i + 1, since: ago(50 - i), latest: i === 4, summary: `물음 ${i}` }));
  const html = unescape(render(h(M.MustBand, { items, shapes: {}, onAnswer: () => {} })));
  assert.ok(html.includes("반드시 답해야 할 <strong>5</strong>건"));
  assert.ok(html.includes("오래된 것부터"));
  assert.ok(markCount(html) >= 1);
  assert.equal(BAND_ROWS, 2);
  assert.equal((html.match(/class="must-band-row"/g) ?? []).length, BAND_ROWS, "높이 상한 — 줄은 2개까지");
  assert.ok(html.indexOf("물음 0") < html.indexOf("물음 1"), "오래된 것 먼저");
  assert.ok(html.includes("외 3건"));
  assert.ok(html.includes(">접기<") && html.includes('aria-expanded="true"'), "여러 건이면 접기");
  assert.equal((html.match(/aria-live=/g) ?? []).length, 1, "띠의 수만 읽어 준다");
  assert.ok(!html.includes('role="status"'));
  const one = unescape(render(h(M.MustBand, { items: items.slice(0, 1), shapes: {}, onAnswer: () => {} })));
  assert.ok(!one.includes(">접기<"), "한 건이면 접기 없음");
  assert.ok(html.includes("이전 요청 #1 의 답 필요"));
  assert.equal(render(h(M.MustBand, { items: [], shapes: {}, onAnswer: () => {} })), "", "없으면 띠도 없다");
});

test("SSR — 고정 칸: 항목마다 별도 카드(순번/전체 · 갈래 · 대기 시간) · 본문 선택지 칸 재사용 · [답하지 않겠습니다] · 접어도 '!' 머리줄", () => {
  // 컴포넌트는 실제 시각으로 대기 시간을 센다
  const real = (min: number) => new Date(Date.now() - min * 60_000 - 5_000).toISOString();
  const items = [
    item({ key: "t:1", turn_id: 1, seq: 1, since: real(70), latest: false, response: CHOICE }),
    item({ key: "t:2", turn_id: 2, seq: 2, since: real(10), response: SURVEY, summary: "강조할 프로젝트가 있나요?" }),
  ];
  const html = unescape(render(h(M.MustDock, { sessionId: "s1", items, closed: [], prompts: [], sentByTurn: new Map(), focus: null, onChanged: () => {} })));
  assert.equal((html.match(/class="must-card /g) ?? []).length, 2);
  assert.ok(html.includes("1/2") && html.includes("2/2"));
  assert.ok(html.includes("본문 선택지") && html.includes("설문"));
  assert.ok(html.includes("이전 요청 #1 의 답 필요"));
  assert.ok(html.includes("대기 1시간 10분"));
  assert.ok(html.includes("한도 표를 늘린다") && html.includes("새 표를 만든다"), "선택지 칸");
  assert.ok(html.includes("희망 직무는 무엇인가요?"), "설문 칸");
  assert.equal((html.match(/답하지 않겠습니다<\/button>/g) ?? []).length, 2);
  assert.ok(markCount(html) >= 3, "머리 + 카드마다 '!'");
  assert.ok(html.indexOf("t:1") < html.indexOf("t:2"), "오래된 것 먼저");
  // 초점 자리 — 카드 칸 자체(tabindex=-1). 자동 초점 속성은 어디에도 없다
  assert.equal((html.match(/<section[^>]*data-must-focus=""[^>]*tabindex="-1"/g) ?? []).length, 2);
  assert.ok(!/autofocus/i.test(html));
});

test("SSR — 훅 요청 카드는 고정 칸 안에서 그대로(허용·거부·터미널) + 답하지 않겠습니다", () => {
  const prompt = {
    id: "a".repeat(32), session_id: "s1", session_name: "결제 리팩터링", kind: "allow", state: "waiting", decision: null, tool_name: "Bash", grade: "B",
    reasons: [], mode: "default", blocks_terminal: false, created_at: ago(3), expires_at: null, digest: "d".repeat(64),
    sections: [{ key: "command", label: "명령", text: "cargo publish", model_note: false }], hidden_chars: false, questions: [], missing: false,
    unreadable: false, cwd: "/w/shop", agent_type: null, agent_id: null, terminal_maybe: false, terminal_untracked: false,
  };
  const items = [item({ key: `p:${prompt.id}`, kind: "allow", prompt_id: prompt.id, turn_id: null, seq: null, since: ago(3), summary: "Bash 실행 허용" })];
  const html = unescape(render(h(M.MustDock, { sessionId: "s1", items, closed: [], prompts: [prompt], sentByTurn: new Map(), focus: null, onChanged: () => {} })));
  assert.ok(html.includes("허용 확인") && html.includes("cargo publish"));
  for (const b of [">허용<", ">거부<", "터미널에서 답하기", "답하지 않겠습니다"]) assert.ok(html.includes(b), b);
  assert.ok(!html.includes("항상 허용"));
  // 카드 칸이 [허용]보다 앞의 초점 자리 — [허용]에는 자동 초점이 없다
  assert.ok(html.indexOf("data-must-focus") < html.indexOf(">허용<") && !/autofocus/i.test(html));
});

test("SSR — [답하지 않겠습니다] 확인 단계: 알림 문구 그대로 · 알리지 않고 닫기(오탐) · 사유 한 줄(선택) · 확정/취소", () => {
  const confirm = (kind: MustItem["kind"], how: "notify" | "quiet", reason = "", live = true) =>
    unescape(render(h(M.MustDecline, { item: item({ kind, live }), sessionId: "s1", onDone: () => {}, initial: { stage: "confirm", reason, how, err: null } })));
  const idle = unescape(render(h(M.MustDecline, { item: item({}), sessionId: "s1", onDone: () => {} })));
  assert.ok(idle.includes("답하지 않겠습니다") && !idle.includes("must-confirm"), "처음엔 단추만 — 누르면 확인 단계");
  const text = confirm("text", "notify", "", false);
  assert.ok(text.includes("이 질문에 답하지 않겠습니까?"));
  assert.ok(text.includes(DECLINE_NOTE), "세션에 보낼 한 줄을 그대로 보인다");
  assert.ok(text.includes("알리지 않고 닫기") && text.includes("질문이 아니거나"), "오탐은 알리지 않고 한 번에 닫는다");
  assert.ok(text.includes("세션이 꺼져 있습니다 — 알리면 이 한 줄을 넣으려고 세션을 이어서 실행합니다"), "알리기를 고르면 경고");
  assert.ok(!text.includes("maxLength") && text.includes("사유(선택 · 한 줄)"), "입력칸은 200자에서 자르지 않는다 — 가린 뒤 자르는 것은 저장할 때");
  assert.ok(text.includes("답하지 않기 — 세션에 알림") && text.includes(">취소<"));
  // 입력 상한을 넘은 사유 — 안내하고 확정 단추를 막는다
  const long = confirm("text", "quiet", "가".repeat(REASON_INPUT_MAX + 1));
  assert.ok(long.includes("사유가 너무 깁니다") && /must-confirm-btn"[^>]*disabled/.test(long), "상한을 넘은 사유");
  // 상한을 넘은 사유는 미리보기를 만들지 않는다(가린 글이 그려지지 않는다) · 상한 안이면 가린 글을 미리 보인다
  const card = `카드 1234-5678-9012-3456 ${"가".repeat(REASON_INPUT_MAX)}`;
  const over = confirm("text", "quiet", card);
  assert.ok(over.includes("사유가 너무 깁니다") && !over.includes("기록에 남는 사유") && !over.includes("[숫자 가림]"), "상한을 넘은 사유의 미리보기");
  const under = confirm("text", "quiet", card.slice(0, 200));
  assert.ok(under.includes("기록에 남는 사유: 카드 [숫자 가림]") && !under.includes("사유가 너무 깁니다"), "상한 안의 사유 미리보기");
  // 이 물음 뒤에 이미 말을 보냈다 — 알리기를 고를 때의 안내
  const sent = unescape(render(h(M.MustDecline, { item: item({ kind: "text", live: true, replied: true }), sessionId: "s1", onDone: () => {}, initial: { stage: "confirm", reason: "", how: "quiet", err: null } })));
  assert.ok(sent.includes("이 질문 뒤에 이미 세션에 말을 보냈습니다"));
  assert.ok(confirm("text", "quiet").includes("답하지 않기 — 알리지 않고 닫기"));
  const hook = confirm("allow", "notify");
  assert.ok(hook.includes("이 요청에 답하지 않겠습니까?") && hook.includes("거부로 알립니다") && hook.includes("답하지 않기 — 거부로 알림"));
  assert.ok(!hook.includes("알리지 않고 닫기"), "훅 요청은 알리지 않고 닫기가 없다([터미널에서 답하기]가 그 길)");
  const wait = confirm("wait", "quiet");
  assert.ok(wait.includes("앱에서는 세션에 알릴 수 없습니다") && !wait.includes("세션에 알리기"));
  const masked = confirm("text", "notify", "연봉 5200만원 문제라서");
  assert.ok(masked.includes("기록에 남는 사유: 연봉 [가림] 문제라서"), "민감한 값은 가린 채 남는다고 미리 보인다");
  assert.ok(!confirm("text", "notify", "연봉 문제라서").includes("기록에 남는 사유"), "낱말만 있으면 그대로 남는다");
});

test("SSR — 확인 단계의 사유 미리보기는 상한 검사를 거친다(reasonPreview) — 상한을 넘은 긴 붙여넣기에 가림을 돌리지 않는다", () => {
  // 화면은 reasonShown 을 직접 부르지 않는다(상한 검사 없이 부르면 수십만 자 붙여넣기마다 가림이 돈다)
  const ui = readFileSync(new URL("../src/components/MustAnswer.tsx", import.meta.url), "utf8");
  assert.ok(/const shown = reasonPreview\(s\.reason\);/.test(ui), "확인 단계 미리보기는 reasonPreview");
  assert.ok(!/\breasonShown\b/.test(ui), "MustAnswer 가 reasonShown 을 직접 쓴다(상한 검사 없음)");
  // 실제로 그려 본다 — 상한을 넘은 사유를 그리는 시간이 같은 글의 가림 시간의 절반도 안 된다(가림을 돌리지 않았다)
  const line = "2026-10-05 12:34:56 id=12345 비밀번호 1234 카드 4111 1111 1111 1111 PIN: 20000101 ";
  const over = line.repeat(Math.ceil(400_000 / line.length));
  assert.ok(reasonTooLong(over));
  const draw = (reason: string) =>
    render(h(M.MustDecline, { item: item({ kind: "text", live: true }), sessionId: "s1", onDone: () => {}, initial: { stage: "confirm", reason, how: "quiet", err: null } }));
  draw("준비");
  reasonShown(over.slice(0, 5_000));
  let drawn = Infinity;
  let masked = Infinity;
  for (let i = 0; i < 3; i++) {
    let t = performance.now();
    const html = draw(over);
    drawn = Math.min(drawn, performance.now() - t);
    assert.ok(html.includes("사유가 너무 깁니다") && !html.includes("기록에 남는 사유"), "상한을 넘은 사유는 안내만");
    t = performance.now();
    reasonShown(over);
    masked = Math.min(masked, performance.now() - t);
  }
  assert.ok(drawn < masked / 2, `상한을 넘은 사유를 그리는 데 ${drawn.toFixed(1)}ms — 가림(${masked.toFixed(1)}ms)을 돌렸다`);
});

test("SSR — 목록 맨 위 요약: 수 · 세션 수 · [첫 항목] · 보관됨 표시 · '!' 행", () => {
  const items = [
    item({ key: "t:1", session_id: "s1", since: ago(10) }),
    item({ key: "t:2", session_id: "s2", session_name: "문서 사이트", since: ago(90), archived: true, summary: "어느 문서를 먼저 고칠까요?" }),
  ];
  const html = unescape(render(h(M.MustQueue, { items, onOpen: () => {} })));
  assert.ok(html.includes("반드시 답해야 할 <strong>2</strong>"));
  assert.ok(html.includes("세션 2개") && html.includes("첫 항목"));
  assert.ok(html.includes("보관됨"));
  assert.ok(html.indexOf("문서 사이트") < html.indexOf("결제 리팩터링"), "오래 기다린 것 먼저");
  assert.ok(markCount(html) >= 3);
  const badge = unescape(render(h(M.MustRowBadge, { n: 2 })));
  assert.ok(badge.includes("! 2") && badge.includes('aria-label="반드시 답해야 할 2건"'));
});

test("터미널 확인 창 — 까닭마다 안내가 다르다(옛 판은 예전 한 문장)", () => {
  const cu = waitNote({ cause: "cu_access" });
  assert.ok(cu.includes("허용 확인 훅으로 넘기지 않는 창") && cu.includes("앱·폰에서 답할 수 없습니다"), cu);
  // 훅이 불리지 않는 창(Computer Use · 다른 세션 메시지 승인 · 사용량 동의 · 그 밖의 대화 상자)은 "PC 화면에서 직접"으로 안내한다
  for (const c of ["cu_access", "peer_msg", "usage", "dialog"] as const) assert.ok(waitNote({ cause: c }).includes("이 창은 PC 화면에서 직접 눌러야 합니다"), c);
  assert.ok(waitNote({ cause: "peer_msg" }).includes("다른 세션이 보낸 메시지"));
  assert.ok(!waitNote({ cause: "no_request" }).includes("PC 화면에서 직접"), "앱이 받을 수 있는 종류는 터미널 안내");
  assert.ok(!cu.includes("훅 미설치"), "Computer Use 창에 훅 미설치를 까닭으로 들면 안 된다");
  assert.ok(waitNote({ cause: "expired", wait_s: 30 }).includes("기다리는 시간(30초)이 지나"));
  assert.ok(waitNote({ cause: "expired", wait_s: 120 }).includes("(2분)"));
  assert.ok(waitNote({ cause: "no_hook" }).includes("[다시 설치]"));
  assert.ok(waitNote({ cause: "no_request" }).includes("설치하기 전에 시작한 세션"));
  assert.ok(waitNote({ cause: "plan" }).startsWith("계획 승인 창은"));
  const causes = ["cu_access", "peer_msg", "usage", "dialog", "plan", "ask_shape", "no_hook", "expired", "passed", "no_request", "unknown"] as const;
  const notes = causes.map((cause) => waitNote({ cause }));
  assert.equal(new Set(notes).size, causes.length, "까닭마다 다른 글");
  for (const n of notes) assert.ok(n.endsWith("터미널에서 답하면 이 표시는 저절로 닫힙니다."), n);
  assert.ok(waitNote({}).includes("훅 미설치 · 계획 승인"), "까닭이 없는 옛 응답");
});
