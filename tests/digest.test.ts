// 응답 구조 시험 — `npm test`. 응답 글을 결과 · 원인 · 과정으로 나누고 요약을 뽑는 규칙(src/digest.ts).
// 공용 시험값(src-tauri/tests/fixtures/digest_vectors.json)은 Rust 판(src-tauri/src/digest.rs)도 같은 답을 내야 한다.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { headOf, responseView, structureOf, summarize, SUMMARY_MAX, withoutTail, type ModelDigest } from "../src/digest.ts";

const vectors = JSON.parse(readFileSync(new URL("../src-tauri/tests/fixtures/digest_vectors.json", import.meta.url), "utf8")) as {
  structure: { name: string; r: string; want: unknown }[];
};

test("공용 시험값이 40개 이상 — 한국어·영어 섞임(오분류·울타리·BOM·NUL 포함)", () => {
  assert.ok(vectors.structure.length >= 40);
  assert.ok(vectors.structure.some((c) => /[가-힣]/.test(c.r)) && vectors.structure.some((c) => /^[\x00-\x7F]*$/.test(c.r) && c.r.length > 0));
});

for (const c of vectors.structure) {
  test(`구조 나누기 — ${c.name}`, () => {
    const s = structureOf(c.r);
    assert.deepEqual({ sectioned: s.sectioned, result: s.result, cause: s.cause, process: s.process }, c.want);
  });
}

const squash = (s: string) => s.replace(/\s+/g, "");

test("원문 보존 — 구조 소제목 줄만 빠지고(이름표 뒤 내용은 남는다) 나머지 모든 줄은 결과·원인·과정 어딘가에 그대로", () => {
  for (const c of vectors.structure) {
    const s = structureOf(c.r);
    const all = squash(s.result.detail + (s.cause?.detail ?? "") + (s.process?.detail ?? ""));
    for (const l of c.r.replace(/\r\n?/g, "\n").replace(/﻿/g, "").split("\n").filter((x) => x.trim())) {
      const h = headOf(l);
      const probe = h?.kind && s.sectioned && !all.includes(squash(l)) ? h.rest : l;
      assert.ok(all.includes(squash(probe)), `${c.name}: 줄이 사라짐 — ${l}`);
    }
  }
});

test("확신이 없으면 나누지 않는다 — 결과 = 응답 전체", () => {
  for (const r of [
    "## 변경 사항\n- a\n\n## 다음 단계\n배포는 나중에.",
    "## Why this choice\nIt is simpler.", // 'Why' 는 원인 이름이 아니다
    "원인과 해결을 정리했습니다: 키가 겹쳤고 고쳤습니다.", // 문장 속 콜론
    "## 원인\nA 때문입니다.\n\n## 과정\nB 를 했습니다.", // 결과 쪽에 남는 글이 없다
  ]) {
    const s = structureOf(r);
    assert.equal(s.sectioned, false, r);
    assert.equal(s.result.detail, r.trim());
    assert.equal(s.cause, null);
    assert.equal(s.process, null);
  }
});

test("요약 — 두 문장·300자, 첫 문장이 길면 300자에서 자른다, 코드만 있으면 빈 요약", () => {
  assert.deepEqual(summarize("하나. 둘. 셋."), { text: "하나. 둘.", all: false });
  const long = "가".repeat(400);
  const s = summarize(long);
  assert.equal(Array.from(s.text).length, SUMMARY_MAX + 1);
  assert.ok(s.text.endsWith("…") && !s.all);
  assert.deepEqual(summarize("```\nx\n```"), { text: "", all: false });
  // 목록은 " · " 로, 콜론 머리말 뒤 목록까지
  assert.equal(summarize("세 가지입니다:\n\n- 하나\n- 둘\n- 셋").text, "세 가지입니다: 하나 · 둘 · 셋");
  // 이모지·한글은 글자(코드 포인트) 단위로 센다
  assert.equal(summarize("🎉 완료!").text, "🎉 완료!");
});

const LONG_OPTIONS = [
  "조사 결과를 정리했습니다. 두 방법 모두 가능합니다.",
  ...Array.from({ length: 12 }, (_, i) => `${i + 1}번째 근거 — 파일을 여러 개 읽고 비교했습니다.`),
  "",
  "1. A안 — 지금 표를 고친다",
  "2. B안 — 새 표를 만든다",
  "",
  "두 가지 중 고르세요.",
].join("\n");

test("화면 보기 — 요약은 모델 → Claude Code 요약 → 규칙, 원인 칸은 밝혔을 때만", () => {
  const r = "캐시를 고쳤습니다. 키에 사용자 ID 를 넣었습니다. 옛 캐시는 지워집니다.";
  let v = responseView({ response_text: r });
  assert.equal(v.summary?.by, "rule");
  assert.equal(v.summary?.text, "캐시를 고쳤습니다. 키에 사용자 ID 를 넣었습니다.");
  assert.equal(v.cause, null, "원인 정보가 없는 응답엔 원인 칸이 없다");
  assert.equal(v.process, null);
  v = responseView({ response_text: r, summary: "세션 요약" });
  assert.equal(v.summary?.by, "agent");
  const d: ModelDigest = { model: "haiku", result: "캐시 버그를 고쳤다", cause: "키 충돌", process: "", ask: "" };
  v = responseView({ response_text: r, summary: "세션 요약", digest: d });
  assert.deepEqual(v.summary, { text: "캐시 버그를 고쳤다", by: "model", model: "haiku" });
  assert.equal(v.cause?.summary.text, "키 충돌");
  assert.equal(v.cause?.detail, "", "모델만 찾은 원인은 요약만(상세는 결과 쪽 원문에)");
  assert.equal(v.detail, r, "원문은 결과 상세에 그대로");
});

test("화면 보기 — 짧은 응답은 응답 그대로, 나눈 응답의 짧은 결과 칸은 요약만(응답 전체를 다시 그리지 않는다)", () => {
  const v = responseView({ response_text: "배포했습니다.", summary: "세션 요약" });
  assert.ok(v.whole && !v.summary && !v.detail);
  const s = responseView({ response_text: "테스트를 고쳤습니다.\n\n## 과정\n- 로그를 읽음" });
  assert.equal(s.whole, false);
  assert.equal(s.summary?.text, "테스트를 고쳤습니다.");
  assert.equal(s.detail, "", "요약이 결과 칸 전부면 결과 상세를 두지 않는다");
  assert.equal(s.process?.summary.text, "로그를 읽음");
});

test("긴 응답 — 결과 상세는 자르지 않고 전부, 결정 영역은 끝에서만 뗀다", () => {
  const v = responseView({ response_text: LONG_OPTIONS });
  assert.equal(v.detail, LONG_OPTIONS, "결과 상세 = 원문 전체");
  const tail = "1. A안 — 지금 표를 고친다\n2. B안 — 새 표를 만든다\n\n두 가지 중 고르세요.";
  const cut = withoutTail(v.detail, tail);
  assert.ok(!cut.includes("두 가지 중 고르세요.") && cut.includes("12번째 근거"));
  assert.equal(withoutTail(v.detail, "끝에 없는 글"), v.detail.trimEnd(), "끝에 없으면 그대로");
  assert.equal(withoutTail(v.detail, null), v.detail.trimEnd());
});

test("영어 응답 — Summary / Root cause / What I did", () => {
  const r = "## Summary\nFixed the login loop; all 48 tests pass.\n\n## Root cause\nThe cookie lacked SameSite.\n\n## What I did\n- Added SameSite=Lax\n- Wrote a regression test";
  const v = responseView({ response_text: r });
  assert.equal(v.summary?.text, "Fixed the login loop; all 48 tests pass.");
  assert.equal(v.cause?.summary.text, "The cookie lacked SameSite.");
  assert.equal(v.process?.summary.text, "Added SameSite=Lax · Wrote a regression test");
  assert.ok(v.sectioned);
});

// ── 독립 리뷰 지적(오분류·내용 사라짐·울타리·BOM) ────────────────────────────────

/** 모든 내용 줄이 결과·원인·과정 어딘가에 있다(구조 소제목 줄만 빠질 수 있다) */
function keepsEveryLine(r: string) {
  const s = structureOf(r);
  const all = squash(s.result.detail + (s.cause?.detail ?? "") + (s.process?.detail ?? ""));
  for (const l of r.replace(/\r\n?/g, "\n").replace(/﻿/g, "").split("\n").filter((x) => x.trim())) {
    const h = headOf(l);
    const probe = h?.kind && s.sectioned && !all.includes(squash(l)) ? h.rest : l;
    assert.ok(all.includes(squash(probe)), `줄이 사라짐 — ${l}`);
  }
}

test("본문이 구조 이름뿐인 목록 항목(`2. 진단`)은 소제목이 아니다 — 원래 줄이 남는다", () => {
  const r = "## 원인\n토큰 만료\n\n## 과정\n1. 재현\n2. 진단\n3. 수정\n\n## 결과\n고쳤습니다.";
  keepsEveryLine(r);
  const s = structureOf(r);
  assert.ok(s.sectioned);
  assert.ok(s.process?.detail.includes("2. 진단"), s.process?.detail);
  assert.equal(s.cause?.detail, "토큰 만료");
  for (const r2 of ["- 원인\n- 단계\n- 경과\n\n정리했습니다.", "확인했습니다.\n\n- 경과\n- 단계"]) {
    keepsEveryLine(r2);
    assert.equal(structureOf(r2).sectioned, false, r2);
  }
});

const MISCLASSIFIED: { name: string; r: string; summary: string }[] = [
  {
    name: "본문 중간 `단계: 빌드` + 긴급 경고",
    r: "빌드 설정을 정리했습니다.\n\n단계: 빌드\n로그 폴더가 가득 찼습니다.\n\n지금 로그 폴더를 비우지 않으면 서비스가 멈춥니다.",
    summary: "빌드 설정을 정리했습니다. 지금 로그 폴더를 비우지 않으면 서비스가 멈춥니다.",
  },
  {
    name: "본문 중간 `진단: 포트 충돌`",
    r: "점검을 마쳤습니다. 서버가 다시 뜹니다.\n\n진단: 포트 충돌\n8080 포트를 다른 프로세스가 쓰고 있었습니다.\n\n다른 포트로 옮겼습니다.",
    summary: "점검을 마쳤습니다. 서버가 다시 뜹니다.",
  },
  {
    name: "`- Status: draft` 메타 목록",
    r: "- Status: draft\n- Owner: platform team\n\nThe release notes are ready for review. Publishing waits for sign-off.",
    summary: "The release notes are ready for review. Publishing waits for sign-off.",
  },
  {
    name: "FAQ `답: …`",
    r: "자주 묻는 질문을 정리했습니다.\n\n질문: 설치 없이 쓸 수 있나요?\n답: 네, 웹에서 바로 됩니다.\n\n질문: 요금이 드나요?\n답: 기본 기능은 무료입니다.",
    summary: "자주 묻는 질문을 정리했습니다.",
  },
  {
    name: "영어 `Steps: 3`·`Diagnosis: …` + must/immediately",
    r: "Updated the CI config.\n\nSteps: 3\nDiagnosis: flaky network on the runner.\n\nYou must re-run the nightly job immediately or the release will be blocked.",
    summary: "Updated the CI config. You must re-run the nightly job immediately or the release will be blocked.",
  },
  {
    name: "목록 `- 단계: 빌드`·`- 결과: 실패`",
    r: "- 단계: 빌드\n- 결과: 실패\n\n빌드가 실패했습니다. 의존성 버전이 맞지 않습니다.",
    summary: "빌드가 실패했습니다. 의존성 버전이 맞지 않습니다.",
  },
];

for (const c of MISCLASSIFIED) {
  test(`인라인 "키: 값" 은 소제목이 아니다 — ${c.name}`, () => {
    const s = structureOf(c.r);
    assert.equal(s.sectioned, false, "나누지 않는다");
    assert.equal(s.cause, null);
    assert.equal(s.process, null);
    assert.equal(s.result.summary, c.summary);
    keepsEveryLine(c.r);
  });
}

test("긴급·경고 문장은 과정 칸 안에 있어도 결과 요약에 올라온다", () => {
  const r = "## 결과\n배포를 마쳤습니다.\n\n## 과정\n1. 이미지를 올렸습니다.\n2. 주의: 운영 DB 백업이 어제 것이라 오늘 안에 반드시 새로 떠야 합니다.";
  const s = structureOf(r);
  assert.ok(s.sectioned);
  assert.equal(s.result.summary, "배포를 마쳤습니다. 주의: 운영 DB 백업이 어제 것이라 오늘 안에 반드시 새로 떠야 합니다.");
  assert.ok(s.process?.detail.includes("주의: 운영 DB"), "과정 원문은 그대로");
  // "경고 0개" 같은 보고는 경고가 아니다
  assert.equal(structureOf("시험이 모두 통과했습니다.\n\n- 빌드 통과\n- 경고 0개").result.summary, "시험이 모두 통과했습니다.");
});

test("`~~~` 울타리 안의 ``` 줄은 울타리를 닫지 않는다", () => {
  const r = "설명을 붙였습니다.\n\n~~~md\n```\n## 원인\n가짜 소제목\n~~~\n\n## 과정\n문서를 고쳤습니다.";
  const s = structureOf(r);
  assert.equal(s.cause, null, "울타리 안의 ## 원인 은 소제목이 아니다");
  assert.ok(s.result.detail.includes("## 원인\n가짜 소제목"));
  assert.equal(s.process?.detail, "문서를 고쳤습니다.");
});

test("BOM(U+FEFF)으로 시작하는 응답은 BOM 없는 응답과 같은 판정", () => {
  for (const r of ["﻿## 원인\n키가 겹쳤습니다.\n\n## 결과\n고쳤습니다.", "﻿배포를 마쳤습니다.", "﻿결과: 배포했습니다."]) {
    assert.deepEqual(structureOf(r), structureOf(r.replace(/﻿/g, "")), JSON.stringify(r));
  }
});
