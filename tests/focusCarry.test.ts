// 세션 전환 뒤 입력칸 초점 되돌리기 — 순수 판정(src/focusCarry.ts) + 붙인 곳(App·Composer) 확인
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { armCarry, CARRY_CLICK_MS, CARRY_TTL_MS, composerHadFocus, focusKind, shouldRestore } from "../src/focusCarry.ts";

const SEL = 'textarea[data-composer="input"]';
const el = (tagName: string, composer = false, editable = false) => ({ tagName, isContentEditable: editable, matches: (s: string) => composer && s === SEL });

test("초점 종류 — 입력칸·다른 입력칸·그 밖·없음", () => {
  assert.equal(focusKind(el("TEXTAREA", true), SEL), "composer");
  assert.equal(focusKind(el("INPUT"), SEL), "typing"); // 사이드바 검색창·설정 검색
  assert.equal(focusKind(el("TEXTAREA"), SEL), "typing"); // 입력칸이 아닌 textarea(이력 찾기 등)
  assert.equal(focusKind(el("SELECT"), SEL), "typing");
  assert.equal(focusKind(el("DIV", false, true), SEL), "typing");
  assert.equal(focusKind(el("BUTTON"), SEL), "other"); // 세션 줄
  assert.equal(focusKind(el("BODY"), SEL), "none");
  assert.equal(focusKind(null, SEL), "none");
});

test("키로 전환(⌘1~9 · ⌘[ ⌘]) — 그 순간 입력칸에 있으면 옮긴다", () => {
  assert.equal(composerHadFocus("composer", null, 1000), true);
});

test("세션 줄 누르기 — 누를 때 초점을 잃으니 직전 pointerdown 때 입력칸이었으면 옮긴다", () => {
  const pd = { at: 1000, composer: true };
  assert.equal(composerHadFocus("other", pd, 1000 + 120), true);
  assert.equal(composerHadFocus("none", pd, 1000 + CARRY_CLICK_MS), true);
  // 누르고 한참 뒤의 전환은 그 누름과 상관없다
  assert.equal(composerHadFocus("none", pd, 1000 + CARRY_CLICK_MS + 1), false);
  // 입력칸이 아닌 곳에서 누른 것
  assert.equal(composerHadFocus("other", { at: 1000, composer: false }, 1100), false);
  assert.equal(composerHadFocus("other", null, 1100), false);
});

test("다른 입력칸(검색창·설정)에 있었으면 가로채지 않는다 — pointerdown 표식이 있어도", () => {
  assert.equal(composerHadFocus("typing", { at: 1000, composer: true }, 1050), false);
  assert.equal(composerHadFocus("typing", null, 1050), false);
});

test("표식 — 다른 세션으로 갈 때만 · 같은 세션을 다시 누르면 없음", () => {
  assert.deepEqual(armCarry("a", "b", true, 5), { sid: "b", at: 5 });
  assert.equal(armCarry("a", "a", true, 5), null);
  assert.equal(armCarry("a", "b", false, 5), null);
  assert.deepEqual(armCarry(null, "b", true, 5), { sid: "b", at: 5 });
});

test("새 입력칸이 그려질 때 — 표식이 그 세션이고 시간 안이고 초점이 비었거나 줄 단추에 있으면 옮긴다", () => {
  const c = { sid: "b", at: 1000 };
  assert.equal(shouldRestore(c, "b", 1200, "none", false), true);
  assert.equal(shouldRestore(c, "b", 1200, "other", false), true);
  assert.equal(shouldRestore(c, "b", 1000 + CARRY_TTL_MS, "none", false), true);
  // 다른 세션의 입력칸(붙잡아 둔 이전 화면)·너무 늦게 그려진 입력칸·표식 없음
  assert.equal(shouldRestore(c, "a", 1200, "none", false), false);
  assert.equal(shouldRestore(c, "b", 1000 + CARRY_TTL_MS + 1, "none", false), false);
  assert.equal(shouldRestore(null, "b", 1200, "none", false), false);
});

test("그사이 다른 입력칸·모달 창(설정 등)으로 갔으면 가로채지 않는다", () => {
  const c = { sid: "b", at: 1000 };
  assert.equal(shouldRestore(c, "b", 1200, "typing", false), false);
  assert.equal(shouldRestore(c, "b", 1200, "none", true), false);
  assert.equal(shouldRestore(c, "b", 1200, "composer", false), false); // 이미 입력칸
});

// ── 붙인 곳 ─────────────────────────────────────────────────────────────
const read = (p: string) => readFileSync(new URL(`../src/${p}`, import.meta.url), "utf8");

test("App — 세션을 고르는 한 곳(select)에서 표식을 건다(줄 누르기·⌘1~9·⌘[ ⌘] 모두 이 함수)", () => {
  const app = read("App.tsx");
  const sel = app.slice(app.indexOf("const select = useCallback((id: string) => {"));
  const body = sel.slice(0, sel.indexOf("}, []);"));
  assert.match(body, /noteSwitch\(selectedRef\.current, id\)/);
  // setSelected 보다 먼저(전환 직전의 초점을 본다)
  assert.ok(body.indexOf("noteSwitch(") < body.indexOf("setSelected(id)"));
  assert.match(app, /useQuickKeys\(\{ sessions, selected, onSelect: select/);
  assert.match(app, /useCarryWatch\(\);/);
});

test("Composer — 입력칸 ref 로 되돌리고, 초안은 세션별 보관(drafts)에서 그대로 온다", () => {
  const c = read("components/Composer.tsx");
  assert.match(c, /useCarryFocus\(sid, ref\);/);
  assert.match(c, /useState\(\(\) => drafts\.get\(sid\) \?\? ""\)/);
  const hook = read("useFocusCarry.ts");
  // 커서는 초안 끝
  assert.match(hook, /const end = el\.value\.length;\s*el\.setSelectionRange\(end, end\);/);
  // pointerdown 은 잡기 단계(누를 때 초점이 빠지기 전)
  assert.match(hook, /addEventListener\("pointerdown", onDown, true\)/);
});
