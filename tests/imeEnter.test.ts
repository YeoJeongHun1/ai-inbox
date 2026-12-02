// 조합 확정 Enter 거르기를 다른 한 줄 입력칸으로 넓힌 것 — 순서 함수(src/imeEnter.ts) + 붙인 곳(사유·설정 검색·요청 찾기) 확인
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { guardEnter } from "../src/imeEnter.ts";
import { IME_IDLE, imeStep, type ImeEvent, type ImeState } from "../src/imeGuard.ts";

type Raw = { ev: string; ts: number; key?: string; keyCode?: number; isComposing?: boolean; inputType?: string };
const loadRaw = (name: string): Raw[] =>
  readFileSync(new URL(`./fixtures/ime/${name}`, import.meta.url), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l) as Raw);

type Key = { key: string; t: number; isComposing?: boolean; keyCode?: number };

/** useImeGuard 의 판정 경로를 그대로 흉내 낸 입력칸 — input 은 판정기에, keydown 은 guardEnter 로 감싼 처리기에 */
function fakeInput(handler: (e: Key) => void) {
  let s: ImeState = IME_IDLE;
  const feed = (ev: ImeEvent) => {
    const r = imeStep(s, ev);
    s = r.state;
    return r.swallow;
  };
  const onKeyDown = guardEnter<Key>((e) => feed({ type: "key", t: e.t, key: e.key, isComposing: e.isComposing, keyCode: e.keyCode }), handler);
  return {
    input: (t: number, inputType: string) => feed({ type: "input", t, inputType }),
    key: onKeyDown,
  };
}

/** 실측 원자료를 발송 순서대로 먹이고 처리기에 닿은 키를 돌려준다 */
function replay(file: string): string[] {
  const got: string[] = [];
  const el = fakeInput((e) => got.push(e.key));
  for (const r of loadRaw(file)) {
    if (r.ev === "input") el.input(r.ts, r.inputType ?? "");
    else if (r.ev === "keydown") el.key({ key: r.key ?? "", t: r.ts, isComposing: r.isComposing, keyCode: r.keyCode });
  }
  return got;
}

for (const file of ["webkit-2beol-hid.jsonl", "webkit-2beol-se.jsonl"]) {
  test(`WebKit 원자료(${file}) — 'ㅅ' 조합을 확정하는 첫 Enter 는 처리기에 닿지 않고, 따로 누른 둘째 Enter 만 닿는다`, () => {
    // 낱자 keydown(229)은 처리기에 그대로 간다(처리기가 무시한다) — Enter 는 하나만
    assert.deepEqual(replay(file), ["ㅅ", "Enter"]);
  });
}

test("조합이 없는 Enter·Esc·화살표는 처리기에 그대로 간다(Enter 의미는 바뀌지 않음)", () => {
  const got: string[] = [];
  const el = fakeInput((e) => got.push(e.key));
  el.key({ key: "a", t: 100, keyCode: 65 });
  el.key({ key: "Enter", t: 400, keyCode: 13 });
  el.key({ key: "ArrowDown", t: 600, keyCode: 40 });
  el.key({ key: "Escape", t: 800, keyCode: 27 });
  assert.deepEqual(got, ["a", "Enter", "ArrowDown", "Escape"]);
});

test("판정기는 처리기보다 먼저, 모든 키를 본다 — 처리기가 일찍 돌아가도 조합 상태가 이어진다", () => {
  const order: string[] = [];
  const wrapped = guardEnter<string>(
    (k) => (order.push(`판정:${k}`), false),
    (k) => order.push(`처리:${k}`),
  );
  wrapped("ㅅ");
  wrapped("Enter");
  assert.deepEqual(order, ["판정:ㅅ", "처리:ㅅ", "판정:Enter", "처리:Enter"]);
  const swallowed = guardEnter<string>(() => true, () => assert.fail("삼킨 키는 처리기에 닿으면 안 된다"));
  swallowed("Enter");
});

test("Chromium·WebView2 처럼 keydown 이 229 로 오는 Enter 도 처리기에 닿지 않는다", () => {
  const got: string[] = [];
  const el = fakeInput((e) => got.push(e.key));
  el.key({ key: "Enter", t: 100, isComposing: true, keyCode: 229 });
  el.key({ key: "Enter", t: 600, keyCode: 13 });
  assert.deepEqual(got, ["Enter"]);
});

// ── 붙인 곳 — 세 입력칸이 처리기를 직접 달지 않고 거른 묶음을 펼치는지(소스 확인) ─────────────────
const src = (p: string) => readFileSync(new URL(`../src/components/${p}`, import.meta.url), "utf8");

/** `<input ... />` 덩어리 중 `marker` 를 품은 것 */
function inputTag(code: string, marker: string): string {
  const at = code.indexOf(marker);
  assert.ok(at >= 0, `${marker} 가 있어야 한다`);
  const open = code.lastIndexOf("<input", at);
  const close = code.indexOf("/>", at);
  return code.slice(open, close);
}

const SITES = [
  { file: "MustAnswer.tsx", marker: 'aria-label="답하지 않는 사유(선택)"', spread: "{...reasonKeys}", hook: "const reasonKeys = useImeEnter" },
  { file: "Settings.tsx", marker: 'aria-label="설정 검색"', spread: "{...searchKeys}", hook: "const searchKeys = useImeEnter" },
  { file: "Outline.tsx", marker: 'placeholder="요청 찾기"', spread: "{...findKeys}", hook: "const findKeys = useImeEnter" },
];

for (const s of SITES) {
  test(`${s.file} — 입력칸이 조합 거르기 묶음을 펼치고 onKeyDown 을 따로 달지 않는다`, () => {
    const code = src(s.file);
    const tag = inputTag(code, s.marker);
    assert.ok(tag.includes(s.spread), `${s.spread} 가 입력칸에 있어야 한다`);
    assert.ok(!/\bonKeyDown=/.test(tag), "onKeyDown 을 직접 달면 거르기를 건너뛴다");
    // 묶음이 덮어쓰는 처리기가 입력칸에 따로 있으면 조합 추적이 끊긴다
    assert.ok(!/\bon(Blur|Input|CompositionStart|CompositionEnd)=/.test(tag), "onBlur·onInput·onComposition* 를 따로 달지 않는다");
    assert.ok(code.includes(s.hook), "useImeEnter 로 만든 묶음이어야 한다");
  });
}

test("거른 처리기의 Enter 의미는 그대로 — 사유 Enter=보내기, 요청 찾기 Enter=첫 결과, 설정 검색 Enter=고른 결과", () => {
  const must = src("MustAnswer.tsx");
  const m = must.slice(must.indexOf("const reasonKeys = useImeEnter"), must.indexOf("const choices"));
  assert.match(m, /e\.key === "Enter"[\s\S]*void send\(\)/);
  assert.match(m, /e\.key === "Escape"\) dispatch\(\{ type: "cancel" \}\)/);
  const out = src("Outline.tsx");
  const o = out.slice(out.indexOf("const findKeys = useImeEnter"));
  assert.match(o.slice(0, 400), /e\.key === "Enter" && shown\[0\][\s\S]*onPick\(shown\[0\]\.id\)/);
  assert.match(src("Settings.tsx"), /const searchKeys = useImeEnter<HTMLInputElement>\(onSearchKey\)/);
});
