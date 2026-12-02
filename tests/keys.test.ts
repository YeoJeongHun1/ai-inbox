// 단축키 처리기가 글 입력 중의 키를 가로채지 않는지 — 입력칸·여러 줄 입력칸·편집 가능한 영역
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { isTypingTarget, modalOpen, panelTakesKey } from "../src/keys.ts";

/** 문서 대신 — `[aria-modal="true"]` 를 찾으면 그 창이 열려 있다 */
const docWith = (modal: boolean) => ({ querySelector: (sel: string) => (modal && sel === '[aria-modal="true"]' ? {} : null) });

test("모달 창(예약 창 등)이 열려 있으면 문서 패널이 Esc 를 받지 않는다 — 열린 모달 우선", () => {
  const button = { tagName: "BUTTON" };
  assert.equal(modalOpen(docWith(true)), true);
  assert.equal(modalOpen(docWith(false)), false);
  assert.equal(modalOpen(null), false);
  assert.equal(panelTakesKey(button, docWith(false)), true, "모달이 없으면 문서 패널 단축키");
  assert.equal(panelTakesKey(button, docWith(true)), false, "예약 창이 열려 있으면 그 창이 Esc 를 받는다(둘 다 닫히지 않게)");
  assert.equal(panelTakesKey({ tagName: "TEXTAREA" }, docWith(false)), false, "글 입력 중");
});

test("예약 창은 모달로 표시돼 문서 패널이 비켜 선다", () => {
  const src = readFileSync(new URL("../src/components/ScheduleDialog.tsx", import.meta.url), "utf8");
  assert.match(src, /className="modal sched-dlg"[^>]*aria-modal="true"/);
  const doc = readFileSync(new URL("../src/components/DocPanel.tsx", import.meta.url), "utf8");
  assert.match(doc, /panelTakesKey\(/, "문서 패널이 열린 모달을 확인한다");
});

test("글 입력 중인 곳은 문서 패널의 Esc·⌥↑↓ 를 받지 않는다", () => {
  assert.equal(isTypingTarget({ tagName: "INPUT" }), true);
  assert.equal(isTypingTarget({ tagName: "TEXTAREA" }), true); // 예약 창·입력창
  assert.equal(isTypingTarget({ tagName: "SELECT" }), true);
  assert.equal(isTypingTarget({ tagName: "DIV", isContentEditable: true }), true);
  assert.equal(isTypingTarget({ tagName: "BUTTON" }), false);
  assert.equal(isTypingTarget({ tagName: "DIV", isContentEditable: false }), false);
  assert.equal(isTypingTarget(null), false);
  assert.equal(isTypingTarget(undefined), false);
});
