// 빠른 전환 단축키 판정 · 목록 차례 · 도움말 표가 실제 처리기와 맞는지
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { GROUP_ORDER, SHORTCUTS, filterShortcuts, nthTarget, quickAction, stepTarget, visibleOrder, type KeyLike } from "../src/shortcuts.ts";

const key = (k: Partial<KeyLike>): KeyLike => ({ key: "", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...k });

test("⌘1~9 · Ctrl+1~9 → N번째 · 한글 입력기여도 물리 키로", () => {
  assert.deepEqual(quickAction(key({ key: "3", code: "Digit3", metaKey: true }), false, false), { kind: "nth", n: 3 });
  assert.deepEqual(quickAction(key({ key: "9", code: "Digit9", ctrlKey: true }), true, false), { kind: "nth", n: 9 }, "입력칸에서도 받는다");
  assert.equal(quickAction(key({ key: "0", code: "Digit0", metaKey: true }), false, false), null);
  assert.equal(quickAction(key({ key: "1", code: "Digit1" }), false, false), null, "⌘ 없이는 아니다");
  assert.equal(quickAction(key({ key: "!", code: "Digit1", metaKey: true, shiftKey: true }), false, false), null, "⇧ 조합은 아니다");
  assert.equal(quickAction(key({ key: "1", code: "Digit1", metaKey: true, altKey: true }), false, false), null, "⌥ 조합은 아니다");
});

test("⌘[ ⌘] 이전·다음 · ⌘L 입력칸 · ⌘/ 도움말", () => {
  assert.deepEqual(quickAction(key({ key: "[", code: "BracketLeft", metaKey: true }), false, false), { kind: "step", dir: -1 });
  assert.deepEqual(quickAction(key({ key: "]", code: "BracketRight", ctrlKey: true }), false, false), { kind: "step", dir: 1 });
  assert.deepEqual(quickAction(key({ key: "ㅣ", code: "KeyL", metaKey: true }), true, false), { kind: "focusInput" }, "한글 자판의 L 자리");
  assert.deepEqual(quickAction(key({ key: "/", code: "Slash", metaKey: true }), true, false), { kind: "help" });
  assert.equal(quickAction(key({ key: "f", code: "KeyF", metaKey: true }), false, false), null, "기존 ⌘F 는 건드리지 않는다");
  assert.equal(quickAction(key({ key: "F", code: "KeyF", metaKey: true, shiftKey: true }), false, false), null, "기존 ⌘⇧F");
});

test("? 는 글 입력 중이 아닐 때만 · 모달이 열려 있거나 한글 조합 중이면 아무것도 받지 않는다", () => {
  assert.deepEqual(quickAction(key({ key: "?", shiftKey: true }), false, false), { kind: "help" });
  assert.equal(quickAction(key({ key: "?", shiftKey: true }), true, false), null, "입력칸에 ? 를 친다");
  assert.equal(quickAction(key({ key: "1", code: "Digit1", metaKey: true }), false, true), null, "모달 창이 키를 가진다");
  assert.equal(quickAction(key({ key: "1", code: "Digit1", metaKey: true, isComposing: true }), false, false), null);
});

const s = (id: string, minsAgo: number, pinned = false, must = 0) => ({ id, pinned, must, last_at: new Date(Date.UTC(2026, 10, 9, 12) - minsAgo * 60_000).toISOString() });

test("목록 차례는 사이드바 묶음 순서(반드시 답할 것 → 고정 → 시간)", () => {
  const now = new Date(Date.UTC(2026, 10, 9, 12));
  const order = visibleOrder([s("a", 1), s("b", 5, true), s("c", 3, false, 1), s("d", 60 * 30)], now);
  assert.equal(order[0], "c", "반드시 답할 것이 맨 앞");
  assert.equal(order[1], "b", "그다음 고정");
  assert.deepEqual(order.slice(2), ["a", "d"]);
});

test("N번째 · 이전·다음 — 끝에서 멈추고, 목록에 없는 세션이면 처음·끝", () => {
  const o = ["a", "b", "c"];
  assert.equal(nthTarget(o, 1), "a");
  assert.equal(nthTarget(o, 4), null);
  assert.equal(nthTarget(o, 0), null);
  assert.equal(stepTarget(o, "b", 1), "c");
  assert.equal(stepTarget(o, "c", 1), "c", "돌아가지 않는다");
  assert.equal(stepTarget(o, "a", -1), "a");
  assert.equal(stepTarget(o, "zz", 1), "a");
  assert.equal(stepTarget(o, null, -1), "c");
  assert.equal(stepTarget([], "a", 1), null);
});

test("도움말 찾기 — 설명·키·묶음 이름·바꾼 표기로", () => {
  assert.ok(filterShortcuts(SHORTCUTS, "입력칸").some((r) => r.keys.includes("⌘L")));
  assert.ok(filterShortcuts(SHORTCUTS, "ctrl+l", (k) => k.replace("⌘", "Ctrl+")).some((r) => r.keys.includes("⌘L")), "Windows 표기로도 찾는다");
  assert.ok(filterShortcuts(SHORTCUTS, "문서 패널").length >= 2, "묶음 이름");
  assert.equal(filterShortcuts(SHORTCUTS, "").length, SHORTCUTS.length);
  assert.equal(filterShortcuts(SHORTCUTS, "없는낱말xyz").length, 0);
  for (const r of SHORTCUTS) assert.ok(GROUP_ORDER.includes(r.group));
});

test("도움말 표가 실제 처리기와 맞다 — 처리기를 바꾸면 표도", () => {
  const src = (p: string) => readFileSync(new URL(`../src/${p}`, import.meta.url), "utf8");
  const has = (k: string) => SHORTCUTS.some((r) => r.keys.includes(k));
  const pairs: [string, RegExp, string][] = [
    ["App.tsx", /e\.shiftKey && e\.key\.toLowerCase\(\) === "h"/, "⌘⇧H"],
    ["App.tsx", /e\.shiftKey && e\.key\.toLowerCase\(\) === "f"/, "⌘⇧F"],
    ["App.tsx", /\(e\.metaKey \|\| e\.ctrlKey\) && e\.key\.toLowerCase\(\) === "f"/, "⌘F"],
    ["App.tsx", /e\.key === ","/, "⌘,"],
    ["App.tsx", /e\.key\.toLowerCase\(\) === "n"/, "⌘N"],
    ["components/ChatView.tsx", /e\.shiftKey && e\.key\.toLowerCase\(\) === "o"/, "⌘⇧O"],
    ["components/ChatView.tsx", /e\.altKey && \(e\.key === "ArrowLeft"/, "⌥←"],
    ["components/DocPanel.tsx", /e\.key === "ArrowUp"\) && e\.altKey/, "⌥↑"],
    ["components/Outline.tsx", /e\.key === "j"/, "↓"],
    ["components/PromptCards.tsx", /\(e\.metaKey \|\| e\.ctrlKey\) && e\.key === "Enter"/, "⌘Enter"],
    ["components/Composer.tsx", /e\.key === "Enter" && !e\.shiftKey/, "Enter"],
    ["useQuickKeys.ts", /quickAction\(/, "⌘L"],
  ];
  for (const [file, re, k] of pairs) {
    assert.match(src(file), re, `${file} 의 처리기가 바뀌었다 — 도움말 표(shortcuts.ts)를 함께 고친다`);
    assert.ok(has(k), `표에 ${k} 가 없다`);
  }
});

test("⌘K 명령 팔레트 — 한글 자판에서도 물리 키로 · ⇧·⌥ 조합은 아니다 · 도움말 표에 있다", () => {
  assert.deepEqual(quickAction(key({ key: "k", code: "KeyK", metaKey: true }), false, false), { kind: "palette" });
  assert.deepEqual(quickAction(key({ key: "ㅏ", code: "KeyK", metaKey: true }), true, false), { kind: "palette" }, "입력칸에서도 · 한글 자판의 K 자리");
  assert.deepEqual(quickAction(key({ key: "k", code: "KeyK", ctrlKey: true }), false, false), { kind: "palette" });
  assert.equal(quickAction(key({ key: "K", code: "KeyK", metaKey: true, shiftKey: true }), false, false), null);
  assert.equal(quickAction(key({ key: "˚", code: "KeyK", metaKey: true, altKey: true }), false, false), null, "⌥K 는 문서 패널 몫");
  assert.equal(quickAction(key({ key: "k", code: "KeyK", metaKey: true }), false, true), null, "모달이 열려 있으면(팔레트 자신 포함) 받지 않는다");
  assert.ok(SHORTCUTS.some((r) => r.keys.includes("⌘K")));
  assert.ok(filterShortcuts(SHORTCUTS, "팔레트").length === 1);
});
