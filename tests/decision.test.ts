// 결정 영역 감지 시험 — `npm test`. 사용자에게 고르게·답하게 하는 응답 끝은 대화 카드에서 접지 않는다(src/turncard.ts decisionOf).
// 잡아야 할 것(번호·원·글자 선택지 · 물음 · 물음표 없는 "고르세요") + 잡으면 안 되는 것(끝맺음 인사 · 혼잣말 물음 · 코드 · 표 · 인용 · 목록만).
import { test } from "node:test";
import assert from "node:assert/strict";
import { chatResultView, decisionFor, decisionLabel, decisionOf, firstParagraph } from "../src/turncard.ts";

const LONG = Array.from({ length: 8 }, (_, i) => `${i + 1}번째 단락 — 조사한 내용을 길게 적었습니다. 파일 여러 개를 읽고 원인을 좁혔습니다.`).join("\n\n");

// [이름, 응답, 기대: kind · 결정 영역에 꼭 들어갈 글 · 결정 영역 앞 본문이 비었나]
const HITS: [string, string, { kind: "choice" | "question"; has: string[]; whole?: boolean }][] = [
  [
    "번호 선택지 뒤 '고르세요.'(물음표 없음 — 사용자 사례)",
    "검토를 마쳤습니다.\n\n1. A안 — 지금 표를 고친다\n2. B안 — 새 표를 만든다\n\n두 가지 중 고르세요.",
    { kind: "choice", has: ["1. A안", "2. B안", "두 가지 중 고르세요."], whole: true },
  ],
  [
    "물음 뒤 번호 선택지",
    `${LONG}\n\n어느 쪽으로 할까요?\n\n1. 옛 경로로 돌리기\n2. 새 문서 만들기`,
    { kind: "choice", has: ["어느 쪽으로 할까요?", "1. 옛 경로로 돌리기", "2. 새 문서 만들기"] },
  ],
  [
    "긴 응답 끝의 글머리 선택지 + 물음",
    `${LONG}\n\n방법은 두 가지입니다:\n\n- **A**: 스키마에 열을 더한다\n- **B**: 별도 표를 둔다\n\nA와 B 중 어느 쪽으로 진행할까요?`,
    { kind: "choice", has: ["방법은 두 가지입니다:", "- **A**", "- **B**", "어느 쪽으로 진행할까요?"] },
  ],
  [
    "영어 — 물음 뒤 글자 선택지",
    "I found two ways to fix it.\n\nWhich approach should I take?\n\nA) Patch the parser\nB) Rewrite the module",
    { kind: "choice", has: ["Which approach", "A) Patch the parser", "B) Rewrite the module"] },
  ],
  [
    "영어 — 승인을 묻는 물음 한 줄",
    `${LONG}\n\nThe migration is ready. Should I run it on the staging database now?`,
    { kind: "question", has: ["Should I run it on the staging database now?"] },
  ],
  [
    "물음표 없는 승인 요청",
    `${LONG}\n\n빌드를 돌리려면 승인이 필요합니다. 승인해 주시면 바로 진행하겠습니다.`,
    { kind: "question", has: ["승인해 주시면 바로 진행하겠습니다."] },
  ],
  [
    "원 숫자 선택지 + '원하는 쪽을 알려 주세요'",
    "① 그대로 두기\n② 지우기\n\n원하는 쪽을 알려 주세요.",
    { kind: "choice", has: ["① 그대로 두기", "② 지우기", "알려 주세요"], whole: true },
  ],
  [
    "물음 + 추천 한 문장 + 뒤 선택지",
    `${LONG}\n\n어떻게 할까요? 추천은 1번입니다.\n\n1. 빠른 길 — 캐시만 끈다\n2. 안전한 길 — 키 구조를 바꾼다`,
    { kind: "choice", has: ["추천은 1번입니다.", "1. 빠른 길", "2. 안전한 길"] },
  ],
  [
    "이름표 선택지(옵션 A:) + 영어 요청",
    "옵션 A: 캐시 끄기\n옵션 B: 캐시 키 바꾸기\n\nLet me know which one you prefer.",
    { kind: "choice", has: ["옵션 A:", "옵션 B:", "Let me know which one you prefer."], whole: true },
  ],
  [
    "선택지 뒤 물음 + 괄호 추천",
    `${LONG}\n\n1. 커밋만\n2. 커밋하고 푸시\n\n어떤 걸로 할까요? (추천: 1)`,
    { kind: "choice", has: ["1. 커밋만", "2. 커밋하고 푸시", "(추천: 1)"] },
  ],
  [
    "코드 뒤 적용 여부 — 코드는 근거로 끌어오지 않는다",
    "이렇게 고치면 됩니다.\n\n```ts\nconst a = b ?? c;\n```\n\n이대로 적용할까요?",
    { kind: "question", has: ["이대로 적용할까요?"] },
  ],
  [
    "같은 단락 앞 두 줄은 근거로",
    `${LONG}\n\n링크 두 개를 옛 경로로 돌렸습니다.\n빌드를 돌리려면 승인이 필요합니다.\n진행할까요?`,
    { kind: "question", has: ["링크 두 개를 옛 경로로 돌렸습니다.", "빌드를 돌리려면 승인이 필요합니다.", "진행할까요?"] },
  ],
  [
    "선택지 뒤 맨 끝 추천 줄",
    `${LONG}\n\n다음 중 무엇으로 할까요?\n\n1. 지금 배포\n2. 내일 배포\n\n추천은 2번입니다.`,
    { kind: "choice", has: ["1. 지금 배포", "2. 내일 배포", "추천은 2번입니다."] },
  ],
  [
    "영어 — 'or' 로 묻는 한 줄",
    "Tests pass on both branches. Do you want me to merge into main or keep it on the release branch?",
    { kind: "choice", has: ["merge into main or keep it"], whole: true },
  ],
  [
    "묻는 말이 목록 항목 자체 — 앞 머리말과 함께",
    `${LONG}\n\n진행 전에 두 가지 확인 부탁드립니다:\n\n1. 테이블 이름을 바꿔도 될까요?\n2. 옛 API 를 지워도 될까요?`,
    { kind: "question", has: ["두 가지 확인 부탁드립니다:", "1. 테이블 이름을", "2. 옛 API 를 지워도 될까요?"] },
  ],
  [
    "띄어쓰기 없는 '두가지중 고르세요'",
    `${LONG}\n\nA) 지금 표 고치기\nB) 새 표 만들기\n\n두가지중 고르세요`,
    { kind: "choice", has: ["A) 지금 표 고치기", "B) 새 표 만들기", "두가지중 고르세요"] },
  ],
  [
    "물음표 없는 고르기 부탁 뒤 알림 문장(같은 줄) — 실제 기록에서 놓치던 꼴",
    `${LONG}\n\n1. 지원서 먼저\n2. 포트폴리오 먼저\n\n진행하실 것을 골라 주세요. 조사 결론은 메모리에 남겨 두었으니 다시 조사할 필요가 없습니다.`,
    { kind: "choice", has: ["1. 지원서 먼저", "2. 포트폴리오 먼저", "골라 주세요.", "다시 조사할 필요가 없습니다."] },
  ],
  [
    "물음표 없는 부탁 뒤 알림 한 줄(다음 줄)",
    `${LONG}\n\n푸시할지, 설치 파일까지 만들지 정해 주세요.\n앱 재시작은 지시가 있을 때만 하겠습니다.`,
    { kind: "choice", has: ["정해 주세요.", "앱 재시작은 지시가 있을 때만 하겠습니다."] },
  ],
  // 물음 앞 목록은 함께 보이지만, 고르기 낱말 없는 물음이면 고르는 결정이 아니다(한 일·단계 요약 + 진행 여부)
  [
    "한 일 번호 목록 + '커밋할까요?' — 앞 목록은 선택지가 아니다",
    "수정했습니다.\n\n1. 정규식 수정\n2. 시험 3건 추가\n\n커밋할까요?",
    { kind: "question", has: ["1. 정규식 수정", "2. 시험 3건 추가", "커밋할까요?"] },
  ],
  [
    "영어 — 단계 목록 + 'Should I start with step 1?'",
    "Here's the plan:\n\n1. Back up the database\n2. Run the migration\n3. Flip the feature flag\n\nShould I start with step 1?",
    { kind: "question", has: ["1. Back up", "3. Flip the feature flag", "Should I start with step 1?"] },
  ],
  [
    "확인 순서 번호 목록 + '결과를 알려 주세요'",
    "다음 순서로 확인해 주세요.\n\n1. 앱을 완전히 종료했다가 다시 켭니다\n2. AI 작업 탭에서 세션을 엽니다\n\n결과를 알려 주세요.",
    { kind: "question", has: ["1. 앱을 완전히", "결과를 알려 주세요."] },
  ],
  [
    "앞 번호 목록 + 고르기 낱말 있는 물음 — 고르는 결정 그대로",
    "두 가지 방법이 있습니다.\n\n1. 서버에서 거른다\n2. 앱에서 거른다\n\n어느 쪽으로 할까요?",
    { kind: "choice", has: ["1. 서버에서 거른다", "2. 앱에서 거른다", "어느 쪽으로 할까요?"], whole: true },
  ],
  [
    "고르기 낱말이 든 부탁 뒤 알림 문장(같은 줄) — 부탁이 줄 끝이 아니어도 묻는 말",
    `${LONG}\n\n1. 지금 배포\n2. 내일 배포\n\n어느 쪽으로 보낼지 알려 주세요. 문서 갱신 여부도 함께 정해 주시면 됩니다.`,
    { kind: "choice", has: ["1. 지금 배포", "2. 내일 배포", "어느 쪽으로 보낼지 알려 주세요."] },
  ],
];

for (const [name, text, want] of HITS) {
  test(`결정 영역을 잡는다 — ${name}`, () => {
    const d = decisionOf(text);
    assert.ok(d, "결정 영역이 없다");
    assert.equal(d.kind, want.kind, `kind: ${d.ask}`);
    for (const s of want.has) assert.ok(d.text.includes(s), `결정 영역에 "${s}" 가 없다:\n${d.text}`);
    if (want.whole) assert.equal(d.before, "", "응답 전체가 결정 영역이어야 한다");
    // 앞 본문 + 결정 영역 = 응답 전체(잃는 글이 없다)
    assert.equal(`${d.before}\n${d.text}`.replace(/\s+/g, ""), text.replace(/\s+/g, ""));
  });
}

const MISSES: [string, string][] = [
  ["완료 보고", "배포를 마쳤습니다. 시험 64개가 모두 통과했습니다."],
  ["조건부 끝맺음 인사(한국어)", "고쳤습니다.\n\n더 필요한 게 있으면 말씀해 주세요."],
  ["조건부 끝맺음 인사(영어)", "Done. Let me know if you have any questions."],
  ["혼잣말 물음 뒤 답", "왜 느렸을까요? 캐시가 꺼져 있었습니다. 켜고 다시 쟀더니 1.8배 빨라졌습니다."],
  ["코드 블록으로 끝남(코드 안 물음표)", "고친 코드입니다.\n\n```js\nconst x = a ? b : c;\n// 됐나?\n```"],
  ["다음 단계 목록만(묻지 않음)", "## 다음 단계\n\n1. 배포\n2. 문서 갱신"],
  ["형식적인 마무리 물음(영어)", "All set.\n\nIs there anything else I can help with?"],
  ["형식적인 마무리 물음(한국어)", "정리했습니다. 더 도와드릴 일이 있을까요?"],
  ["인용으로 끝남", "사용자 메시지를 그대로 옮겼습니다.\n\n> 이대로 진행할까요?"],
  ["표로 끝남", "| 항목 | 통과? |\n|---|---|\n| 결제 | 예 |"],
  ["되짚는 물음 + 원인 목록", "원인은 무엇이었을까요?\n\n- 캐시가 꺼져 있었습니다\n- 인덱스가 없었습니다"],
  ["인라인 코드 안의 물음표", "쓴 옵션은 `--dry-run?` 입니다"],
  ["제안만 하고 묻지 않음", "필요하면 테스트를 더 추가해 드리겠습니다."],
  ["바뀐 파일 목록", "바꾼 파일:\n\n- src/a.ts\n- src/b.ts\n- src/c.ts"],
  ["영어 — 혼잣말 물음 뒤 설명", "I refactored the module.\n\nWhy did it fail before? The cache key was wrong."],
  ["본문 중간의 물음(끝이 아님)", "어느 쪽이 나을까요? 둘 다 재 봤습니다.\n\n결과는 B가 2배 빨랐고, B로 바꿔 두었습니다."],
  ["조건부 인사 뒤 알림 한 줄", "고쳤습니다.\n\n이상한 곳이 있으면 알려 주세요.\n스크린샷이 있으면 더 빨리 찾습니다."],
  ["물음표 물음 뒤 다른 글(스스로 답함)", "캐시를 꺼야 할까요?\n\n아닙니다. 키만 바꾸면 됩니다."],
  ["인사 물음", "하이! 무엇을 도와드릴까요?"],
  ["남은 일 목록(묻지 않음)", "남은 일:\n\n1. 문서 갱신\n2. 릴리스 노트"],
  ["영어 — 조건부 제안", "I updated the parser. Let me know if you'd like me to add more tests."],
  ["빈 응답", ""],
  // 물음표 없는 부탁은 줄의 마지막 문장일 때만 묻는 말 — 뒤에 할 일·알림이 이어지면 아니다
  ["부탁 뒤 같은 줄에 할 일 문장", "고쳤습니다.\n\n1. 정규식 수정\n2. 시험 추가\n\n결과를 알려 주세요. 그동안 문서를 정리해 두겠습니다."],
  ["부탁 뒤 같은 줄의 조건부 인사", "빌드는 올리지 않았습니다.\n\n실기기에서 확인해 주세요. 문제가 있으면 말씀해 주세요."],
  ["끝나면 알려 달라는 부탁 뒤 할 일", "폰 확인이 끝나면 알려 주세요. 서버 로그를 바로 확인하겠습니다."],
  // 조건부 끝맺음 — 싶으시면 · 되면 · 준비되면 · when you're ready
  ["조건부 끝맺음 — 싶으시면", "정리했습니다.\n\n1. A\n2. B\n\n다른 항목부터 하고 싶으시면 말씀해 주세요."],
  ["조건부 끝맺음 — 준비되면", "녹음 파일이 준비되면 위치만 알려 주세요."],
  ["조건부 끝맺음 — 되면", "배포가 끝나게 되면 결과를 알려 주세요."],
  ["영어 — 조건부 끝맺음 when you're ready", "The build is on TestFlight.\n\nWhen you're ready, let me know how it went."],
  ["영어 — 조건부 끝맺음 once it's done", "Install the patch first. Once it's done, let me know what the settings screen shows."],
];

for (const [name, text] of MISSES) {
  test(`결정 영역이 아니다(오탐 0) — ${name}`, () => {
    assert.equal(decisionOf(text), null, JSON.stringify(decisionOf(text)));
  });
}

test("목록이 너무 길면 선택지로 끌어오지 않는다 — 물음 줄만", () => {
  const files = Array.from({ length: 20 }, (_, i) => `- src/f${i}.ts`).join("\n");
  const d = decisionOf(`${LONG}\n\n${files}\n\n커밋할까요?`);
  assert.ok(d);
  assert.equal(d.text, "커밋할까요?");
  assert.equal(d.kind, "question");
});

test("작업 중·중단된 요청은 결정 영역을 펼치지 않는다(글이 아직 바뀐다)", () => {
  const r = "1. A\n2. B\n\n둘 중 고르세요.";
  assert.ok(decisionFor({ status: "done", response_text: r }));
  assert.ok(decisionFor({ status: "waiting", response_text: r }));
  assert.equal(decisionFor({ status: "running", response_text: r }), null);
  assert.equal(decisionFor({ status: "interrupted", response_text: r }), null);
});

test("이름표 — 확정 신호가 있으면 그 이름, 아니면 고르는 물음인지로", () => {
  const choice = decisionOf("1. A\n2. B\n\n둘 중 고르세요.")!;
  const ask = decisionOf("배포할까요?")!;
  assert.equal(decisionLabel(choice, null), "선택이 필요해요");
  assert.equal(decisionLabel(ask, null), "답이 필요해요");
  assert.equal(decisionLabel(ask, { sure: true, label: "질문에 답 필요", items: [] }), "질문에 답 필요");
});

test("대화 카드 — 긴 응답에서도 끝쪽 결정 영역은 접힌 상태에서 전부 보이고, 앞 본문만 첫 단락으로 접힌다", () => {
  const body = `${LONG}\n\n어느 쪽으로 할까요?\n\n1. 옛 경로로 돌리기\n2. 새 문서 만들기\n3. 둘 다 두기`;
  const d = decisionOf(body);
  const closed = chatResultView(body, d, { open: false, overflow: false });
  assert.equal(closed.text, firstParagraph(LONG).head, "접힌 앞 본문 = 첫 단락");
  assert.equal(closed.clamp, true);
  assert.equal(closed.toggle, true, "앞 본문이 더 있으니 더 보기");
  assert.ok(closed.decision?.includes("3. 둘 다 두기"), "마지막 선택지까지 접히지 않는다");
  assert.ok(!closed.text.includes("어느 쪽으로"), "결정 영역은 접히는 칸에 들어가지 않는다");
  const open = chatResultView(body, d, { open: true, overflow: false });
  assert.ok(!open.text.includes("1. 옛 경로로"), "펼쳐도 결정 영역을 두 번 그리지 않는다");
  assert.equal(open.decision, closed.decision);
  // 결정 영역이 없으면 지금 규칙 그대로(첫 단락에서 끝까지 접힘)
  const plain = chatResultView(LONG, null, { open: false, overflow: false });
  assert.equal(plain.decision, null);
  assert.equal(plain.text, firstParagraph(LONG).head);
});

test("응답 전체가 결정이면 접는 칸 없이 결정 영역만", () => {
  const body = "1. A안\n2. B안\n\n두 가지 중 고르세요.";
  const v = chatResultView(body, decisionOf(body), { open: false, overflow: false });
  assert.deepEqual([v.text, v.clamp, v.toggle], ["", false, false]);
  assert.equal(v.decision, body);
});
