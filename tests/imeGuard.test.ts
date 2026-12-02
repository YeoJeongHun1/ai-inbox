// 한글 조합 확정 Enter 거르기·조합 중 결과 유지 — 순수 함수 시험(src/imeGuard.ts)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { holdPaletteResult, holdWhileComposing, IME_COMMIT_AFTER_MS, IME_COMMIT_BEFORE_MS, IME_ENTER_GRACE_MS, imeStep, IME_IDLE, keyComposing, replayIme, type ImeEvent, type ImeState } from "../src/imeGuard.ts";
import { preparePalette, searchPalette } from "../src/palette.ts";
import { bodyItem, commandItems, sessionItems } from "../src/paletteItems.ts";

const start: ImeEvent = { type: "start" };
const end = (t: number): ImeEvent => ({ type: "end", t });
const tick = (seq: number): ImeEvent => ({ type: "tick", seq });
/** 조합 중 낱자 keydown(엔진이 229 로 알려 줌) */
const jamo = (t: number): ImeEvent => ({ type: "key", t, key: "Process", isComposing: true, keyCode: 229 });
/** isComposing=false · keyCode 13 인 Enter(WebKit 이 compositionend 뒤 보내는 꼴 · 사람이 따로 누른 Enter) */
const enter = (t: number): ImeEvent => ({ type: "key", t, key: "Enter", isComposing: false, keyCode: 13 });

test("compositionend 를 보내는 엔진 — 'ㅅ' 조합 중 Enter: compositionend 뒤 isComposing=false 로 온 첫 Enter 는 삼키고, 따로 누른 Enter 는 실행", () => {
  // start → ㅅ → (Enter 누름) compositionend → keydown Enter(13) → tick → 0.4초 뒤 다시 Enter
  assert.deepEqual(replayIme([start, jamo(990), end(1000), enter(1001), tick(1), enter(1400)]), [false, true, false]);
});

test("'세션' 조합 중 Enter 도 같다 — 낱자마다 compositionend/start 가 끼어도 마지막 확정 Enter 만 삼킨다", () => {
  const seq: ImeEvent[] = [start, jamo(0), jamo(100), jamo(200), end(300), tick(1), start, jamo(300), jamo(400), end(500), enter(502), tick(2), enter(900)];
  assert.deepEqual(replayIme(seq), [false, false, false, false, false, true, false]);
});

test("Chromium·WebView2 — keydown 이 isComposing/229 로 오면 그것만으로 삼킨다", () => {
  const seq: ImeEvent[] = [start, jamo(0), { type: "key", t: 100, key: "Enter", isComposing: true, keyCode: 229 }, end(101), tick(1), enter(600)];
  assert.deepEqual(replayIme(seq), [false, true, false]);
  assert.equal(keyComposing({ keyCode: 229 }), true);
  assert.equal(keyComposing({ isComposing: false, keyCode: 13 }), false);
});

test("keydown 이 compositionend 보다 먼저 오는 엔진 — 조합 중 표식으로 삼킨다", () => {
  assert.deepEqual(replayIme([start, jamo(0), enter(100), end(101), tick(1), enter(500)]), [false, true, false]);
});

test("확정 뒤 별도 Enter — 다음 작업(tick 뒤)이고 시각도 멀면 실행", () => {
  assert.deepEqual(replayIme([start, jamo(0), end(1000), tick(1), enter(1000 + IME_ENTER_GRACE_MS + 1)]), [false, false]);
});

test("시각창 경계 — tick 이 먼저 돌았어도 50ms 안의 첫 Enter 는 삼키고, 51ms 는 실행", () => {
  assert.deepEqual(replayIme([start, end(1000), tick(1), enter(1000 + IME_ENTER_GRACE_MS)]), [true]);
  assert.deepEqual(replayIme([start, end(1000), tick(1), enter(1000 + IME_ENTER_GRACE_MS + 1)]), [false]);
  // keydown 시각이 compositionend 보다 앞설 수 있다(엔진이 키를 누른 때로 찍음) — 절댓값
  assert.deepEqual(replayIme([start, end(1000), tick(1), enter(980)]), [true]);
});

test("같은 작업이면 시각이 멀어도 삼킨다(화면이 바빠 compositionend 처리가 늦은 경우)", () => {
  assert.deepEqual(replayIme([start, jamo(0), end(1000), enter(700)]), [false, true]);
});

test("확정 표식은 한 번만 — 바로 다음 keydown 이 Enter 가 아니면 걷히고, Enter 도 하나만 삼킨다", () => {
  // 스페이스로 확정 → 곧바로 Enter(같은 작업·50ms 안이어도) → 실행
  const space: ImeEvent = { type: "key", t: 1001, key: " ", isComposing: false, keyCode: 32 };
  assert.deepEqual(replayIme([start, end(1000), space, enter(1010)]), [false, false]);
  // 확정 Enter 하나를 삼킨 뒤 같은 창 안의 두 번째 Enter 는 실행
  assert.deepEqual(replayIme([start, end(1000), enter(1001), enter(1030)]), [true, false]);
});

test("Shift(ㅆ·ㅃ) 같은 보조 키는 조합 표식을 지우지 않는다", () => {
  const shift: ImeEvent = { type: "key", t: 50, key: "Shift", isComposing: false, keyCode: 16 };
  assert.deepEqual(replayIme([start, shift, enter(100)]), [false, true]);
});

test("compositionend 를 못 받아 조합 표식이 남아도 Enter 는 한 번만 먹히고 다시 산다", () => {
  assert.deepEqual(replayIme([start, enter(100), enter(900)]), [true, false]);
  // 다른 키를 보면 조합은 끝난 것으로 본다
  const down: ImeEvent = { type: "key", t: 200, key: "ArrowDown", isComposing: false, keyCode: 40 };
  assert.deepEqual(replayIme([start, down, enter(900)]), [false, false]);
});

test("늦게 온 앞 tick 은 뒤 compositionend 의 표식을 걷지 않는다 · blur 는 다 걷는다", () => {
  assert.deepEqual(replayIme([start, end(1000), start, end(2000), tick(1), enter(1500)]), [true]);
  assert.deepEqual(replayIme([start, end(1000), { type: "blur" }, enter(1001)]), [false]);
  assert.deepEqual(replayIme([start, { type: "blur" }, enter(1001)]), [false]);
});

test("Enter 가 아닌 키는 삼키지 않는다(↑↓ 는 조합 중에도 움직인다)", () => {
  const r = imeStep({ ...IME_IDLE, composing: true }, { type: "key", t: 0, key: "ArrowDown", isComposing: true, keyCode: 229 });
  assert.equal(r.swallow, false);
});

test("팔레트가 이 판정을 쓴다 — compositionstart/end·blur 를 묶고 keydown 맨 앞에서 거른다", () => {
  const src = readFileSync(new URL("../src/components/CommandPalette.tsx", import.meta.url), "utf8");
  assert.match(src, /useImeGuard\(\)/);
  assert.match(src, /\{\.\.\.ime\.bind\}/);
  assert.match(src, /const onKeyDown = [^\n]*\n\s*if \(ime\.swallowEnter\(e\)\) return;/);
  const hook = readFileSync(new URL("../src/useImeGuard.ts", import.meta.url), "utf8");
  assert.match(hook, /onCompositionStart/);
  assert.match(hook, /onCompositionEnd/);
  // 표식(compositionend·확정 input)을 건 같은 작업이 끝나면 tick 으로 걷는다
  assert.match(hook, /if \(r\.state\.seq !== seq\) \{[\s\S]*?setTimeout\(\(\) => \{\s*st\.current = imeStep\(st\.current, \{ type: "tick", seq: now \}\)\.state;\s*\}, 0\)/);
});

// ── composition 이벤트가 없는 WebKit(macOS WKWebView) — 화면 실측 원자료 재생 ─────────────────
// 시험 창(같은 OS WebKit · 입력칸 하나)에서 기록한 이벤트를 발송 순서 그대로 먹인다. ts = event.timeStamp(ms).
// keydown 은 input 뒤에 처리되지만 시각은 키를 누른 때라 확정 input 보다 앞선다. compositionstart/end 는 한 번도 없다.

type Raw = { ev: string; ts: number; key?: string; keyCode?: number; isComposing?: boolean; inputType?: string; data?: string | null; value?: string };
const loadRaw = (name: string): Raw[] =>
  readFileSync(new URL(`./fixtures/ime/${name}`, import.meta.url), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l) as Raw);

function toEvent(r: Raw): ImeEvent | null {
  switch (r.ev) {
    case "keydown":
      return { type: "key", t: r.ts, key: r.key ?? "", isComposing: r.isComposing, keyCode: r.keyCode };
    case "input":
      return { type: "input", t: r.ts, inputType: r.inputType ?? "" };
    case "compositionstart":
      return { type: "start" };
    case "compositionend":
      return { type: "end", t: r.ts };
    default:
      return null; // keyup·beforeinput 은 붙이지 않는다(훅은 input 만 본다)
  }
}

/** 원자료 재생 — `separateTasks` 면 표식을 건 이벤트 바로 뒤에 tick 을 돌린다(input 과 keydown 이 다른 작업으로 올 때 · 시각 규칙만으로 거르는지) */
function replayRaw(raw: readonly Raw[], separateTasks: boolean) {
  let s: ImeState = IME_IDLE;
  const keys: { key: string; swallow: boolean }[] = [];
  const inputs: { value?: string; guess: boolean }[] = [];
  for (const r of raw) {
    const ev = toEvent(r);
    if (!ev) continue;
    const seq = s.seq;
    const x = imeStep(s, ev);
    s = x.state;
    if (ev.type === "key") keys.push({ key: ev.key, swallow: x.swallow });
    if (ev.type === "input") inputs.push({ value: r.value, guess: s.guess });
    if (separateTasks && s.seq !== seq) s = imeStep(s, { type: "tick", seq: s.seq }).state;
  }
  return { keys, inputs };
}

for (const file of ["webkit-2beol-hid.jsonl", "webkit-2beol-se.jsonl"]) {
  for (const separateTasks of [false, true]) {
    test(`WebKit 원자료(${file}${separateTasks ? " · 작업 갈림" : ""}) — 'ㅅ' 뒤 첫 Enter(확정)는 삼키고 둘째 Enter 는 실행`, () => {
      const raw = loadRaw(file);
      assert.equal(raw.filter((r) => r.ev.startsWith("composition")).length, 0, "이 엔진은 composition 이벤트를 보내지 않는다");
      assert.ok(raw.every((r) => r.isComposing === false));
      const { keys } = replayRaw(raw, separateTasks);
      assert.deepEqual(keys, [
        { key: "ㅅ", swallow: false },
        { key: "Enter", swallow: true },
        { key: "Enter", swallow: false },
      ]);
    });
  }
}

test("WebKit 원자료 — 확정 input 보다 keydown 시각이 5~17ms 앞서고, 둘째 Enter 는 수백 ms 뒤(시각창 근거)", () => {
  for (const file of ["webkit-2beol-hid.jsonl", "webkit-2beol-se.jsonl"]) {
    const raw = loadRaw(file);
    const commit = raw.find((r) => r.ev === "input" && r.inputType === "insertReplacementText");
    const enters = raw.filter((r) => r.ev === "keydown" && r.key === "Enter");
    assert.ok(commit && enters.length === 2);
    const d0 = enters[0].ts - commit.ts;
    const d1 = enters[1].ts - commit.ts;
    assert.ok(d0 < 0 && d0 >= -IME_COMMIT_BEFORE_MS, `확정 Enter ${d0}ms`);
    assert.ok(d1 > IME_COMMIT_AFTER_MS * 10, `둘째 Enter ${d1}ms`);
    // 발송 순서: 확정 input 이 확정 Enter keydown 보다 먼저
    assert.ok(raw.indexOf(commit) < raw.indexOf(enters[0]));
  }
});

test("확정 input 시각창 — 앞선 keydown 은 1000ms 까지, 뒤진 keydown 은 20ms 까지만 삼킨다 · 표식은 바로 다음 keydown 하나", () => {
  const commit = (t: number): ImeEvent => ({ type: "input", t, inputType: "insertReplacementText" });
  const run = (evs: ImeEvent[]) => {
    // 다른 작업으로 온다고 보고(같은 작업 규칙 없이) 시각만으로
    let s: ImeState = IME_IDLE;
    const out: boolean[] = [];
    for (const ev of evs) {
      const x = imeStep(s, ev);
      s = x.state;
      if (ev.type === "key") out.push(x.swallow);
      if (ev.type === "input") s = imeStep(s, { type: "tick", seq: s.seq }).state;
    }
    return out;
  };
  assert.deepEqual(run([commit(5000), enter(5000 + IME_COMMIT_AFTER_MS)]), [true]);
  assert.deepEqual(run([commit(5000), enter(5000 + IME_COMMIT_AFTER_MS + 1)]), [false]);
  assert.deepEqual(run([commit(5000), enter(5000 - IME_COMMIT_BEFORE_MS)]), [true]);
  assert.deepEqual(run([commit(5000), enter(5000 - IME_COMMIT_BEFORE_MS - 1)]), [false]);
  // 확정 Enter 를 삼킨 뒤 곧바로 누른 Enter(화면이 바빠 둘 다 확정보다 앞선 시각) — 둘째는 실행
  assert.deepEqual(run([commit(5300), enter(5000), enter(5080)]), [true, false]);
  // 스페이스 등 다른 키가 확정을 가져가면 그다음 Enter 는 실행
  const space: ImeEvent = { type: "key", t: 4995, key: " ", isComposing: false, keyCode: 32 };
  assert.deepEqual(run([commit(5000), space, enter(5005)]), [false, false]);
  // 낱자 갱신(insertText)·지우기는 표식을 걸지 않는다
  assert.deepEqual(run([{ type: "input", t: 5000, inputType: "insertText" }, enter(5001)]), [false]);
  assert.deepEqual(run([{ type: "input", t: 5000, inputType: "deleteContentBackward" }, enter(5001)]), [false]);
  // blur 는 표식을 걷는다
  assert.deepEqual(run([commit(5000), { type: "blur" }, enter(5001)]), [false]);
});

test("ABC 입력기 — keydown(65) → input insertText → Enter(13): 첫 Enter 가 실행된다(원자료 · 명시 inputType 둘 다)", () => {
  const raw = loadRaw("webkit-sesyeon-abc.jsonl");
  const abcStart = raw.findIndex((r) => r.ev === "keydown" && r.key === "a" && r.ts > 10000);
  const abc = raw.slice(abcStart);
  assert.deepEqual(replayRaw(abc, false).keys, [
    { key: "a", swallow: false },
    { key: "Enter", swallow: false },
  ]);
  const typed = abc.map((r) => (r.ev === "input" || r.ev === "beforeinput" ? { ...r, inputType: "insertText" } : r));
  assert.deepEqual(replayRaw(typed, true).keys.map((k) => k.swallow), [false, false]);
  // 조합(한글) 뒤 확정 → 별도 Enter 다음에 ABC 로 친 글의 Enter 도 실행
  const hid = loadRaw("webkit-2beol-hid.jsonl");
  const shifted = typed.map((r) => ({ ...r, ts: r.ts - 10000 + 4000 }));
  assert.deepEqual(replayRaw([...hid, ...shifted], false).keys.map((k) => k.swallow), [false, true, false, false, false]);
});

test("WebKit '세션' 원자료 — 낱자 keydown(229)로 '조합 중으로 추정'이 켜져 '세셔' 때 켜져 있고, ABC 로 바꾸면 꺼진다", () => {
  const raw = loadRaw("webkit-sesyeon-abc.jsonl");
  const { inputs } = replayRaw(raw, true);
  const at = (v: string) => inputs.filter((x) => x.value === v).map((x) => x.guess);
  // '셋' → '세'(받침이 넘어감) → '세셔' 두 input 은 'ㅕ' keydown 보다 먼저 오지만, 앞 'ㅅ'(229)로 이미 켜져 있다
  assert.deepEqual(at("세셔"), [true]);
  assert.deepEqual(at("셋"), [true]);
  // 첫 낱자는 아직 229 를 못 봤다(그때 결과는 0 이 아니라 상관없다)
  assert.equal(inputs.find((x) => x.value === "ㅅ")?.guess, false);
  // ABC 'a' keydown(65)이 끈다
  assert.deepEqual(at("세a"), [false]);
});

test("'조합 중으로 추정' — 229 로 켜지고 다른 키·compositionend·blur 로 꺼진다 · input 은 확정 후보여도 그대로(Shift 도 그대로)", () => {
  const on = imeStep(IME_IDLE, jamo(0)).state;
  assert.equal(on.guess, true);
  // WebKit 은 조합 갱신마다 insertReplacementText 를 keydown 보다 먼저 보낸다 — input 으로 끄면 '세셔'가 추정 없이 그려진다
  for (const inputType of ["insertReplacementText", "insertCompositionText", "insertFromComposition", "insertText", "deleteContentBackward"]) {
    const x = imeStep(on, { type: "input", t: 1, inputType });
    assert.equal(x.state.guess, true, inputType);
  }
  // 확정 후보 input 은 표식만 건다
  assert.equal(imeStep(on, { type: "input", t: 1, inputType: "insertReplacementText" }).state.commitAt, 1);
  assert.equal(imeStep(on, { type: "key", t: 1, key: "ArrowDown", isComposing: false, keyCode: 40 }).state.guess, false);
  assert.equal(imeStep(on, { type: "key", t: 1, key: "Shift", isComposing: false, keyCode: 16 }).state.guess, true);
  assert.equal(imeStep(on, end(1)).state.guess, false);
  assert.equal(imeStep(on, { type: "blur" }).state.guess, false);
});

test("팔레트 훅이 input 을 묶고, 화면용 조합 상태는 composition 또는 추정", () => {
  const hook = readFileSync(new URL("../src/useImeGuard.ts", import.meta.url), "utf8");
  assert.match(hook, /onInput: \(e: SyntheticEvent\) => \{\s*feed\(\{ type: "input", t: e\.timeStamp, inputType: \(e\.nativeEvent as InputEvent\)\.inputType \?\? "" \}\);/);
  assert.match(hook, /setGuess\(r\.state\.guess\)/);
  assert.match(hook, /composing: composing \|\| guess/);
});

// ── 조합 중 결과 유지 ─────────────────────────────────────────────────────

const ITEMS = [
  ...commandItems({ pinned: false }),
  ...sessionItems([
    { id: "a", name: "세션 정리 규칙", project_name: "ai-inbox", git_branch: "main", last_preview: "끝난 세션을 치웠습니다", last_ask: null },
    { id: "b", name: "결제 오류", project_name: null, git_branch: null, last_preview: null, last_ask: null },
  ]),
];
const P = preparePalette(ITEMS);
const find = (q: string) => searchPalette(P, q, bodyItem);

test("'세셔'(조합 중간) 0개 — 조합 중이면 직전('셋') 결과를 두고, 본문 찾기 줄만 지금 글로", () => {
  const prev = find("셋");
  const next = find("세셔");
  assert.ok(prev.total > 0, "'셋' 은 받침을 다음 초성으로 읽어 맞는다");
  assert.equal(next.total, 0);
  const held = holdPaletteResult(prev, next, true);
  assert.equal(held.total, prev.total);
  assert.deepEqual(
    held.flat.filter((h) => h.item.kind !== "body").map((h) => h.item.key),
    prev.flat.filter((h) => h.item.kind !== "body").map((h) => h.item.key),
  );
  const body = held.flat.filter((h) => h.item.kind === "body");
  assert.equal(body.length, 1);
  assert.equal(body[0].item.arg, "세셔");
});

test("확정된 뒤의 0개는 그대로 '맞는 항목 없음' · 직전이 없거나 직전도 0개면 그대로", () => {
  const prev = find("셋");
  const next = find("세셔");
  assert.equal(holdPaletteResult(prev, next, false), next);
  assert.equal(holdPaletteResult(null, next, true), next);
  assert.equal(holdPaletteResult(find("없는말쀍"), next, true), next);
  // 결과가 있으면 조합 중이어도 새 결과
  const fresh = find("세션");
  assert.equal(holdPaletteResult(prev, fresh, true), fresh);
  assert.equal(holdWhileComposing<number[] | null>([1], [], true, (r) => !r || r.length === 0)?.length, 1);
});

test("팔레트가 조합 중 결과 유지를 쓴다 — 빈 결과 문구는 유지된 결과 기준", () => {
  const src = readFileSync(new URL("../src/components/CommandPalette.tsx", import.meta.url), "utf8");
  assert.match(src, /holdPaletteResult\(shown\.current, found, ime\.composing\)/);
  assert.match(src, /result\.total === 0 && q\.trim\(\)/);
});

test("WebKit '세셔' — 추정 상태로 0개 대신 직전 결과를 두고, 확정(insertReplacementText + Enter) 뒤 0개는 그대로", () => {
  const raw = loadRaw("webkit-sesyeon-abc.jsonl");
  let s: ImeState = IME_IDLE;
  let shown: ReturnType<typeof find> | null = null;
  const totals: [string, number][] = [];
  for (const r of raw) {
    const ev = toEvent(r);
    if (!ev) continue;
    s = imeStep(s, ev).state;
    if (ev.type === "input" && r.value && r.ts > 5800 && r.ts < 7300) {
      shown = holdPaletteResult(shown, find(r.value), s.guess);
      totals.push([r.value, shown.total]);
    }
  }
  assert.ok(totals.every(([, n]) => n > 0), JSON.stringify(totals));
  assert.equal(find("세셔").total, 0);
  // 확정 input 만으로는 꺼지지 않고(조합 갱신과 같은 종류) 확정을 일으킨 Enter keydown 이 꺼서 진짜 0개('맞는 항목 없음')로
  const commitOnly = imeStep({ ...IME_IDLE, guess: true }, { type: "input", t: 100, inputType: "insertReplacementText" });
  assert.equal(commitOnly.state.guess, true);
  const after = imeStep(commitOnly.state, enter(94));
  assert.equal(after.swallow, true);
  assert.equal(after.state.guess, false);
  assert.equal(holdPaletteResult(find("셋"), find("세셔"), after.state.guess).total, 0);
});

// ── WebKit 2차 실측 — inputType 까지 기록(같은 macOS WKWebView · 2벌식) ─────────────────
// sesyeo-types: 'ㅅ ㅔ ㅅ ㅕ ㄴ'(Enter 없음).
// trials: ('ㅅ' → 확정 Enter → 따로 누른 Enter)×10 → '세션' → 확정 Enter → '세션' → 확정 Enter. 따로 누른 Enter 앞에는 확정 input 이 없다.
// 이 엔진은 조합이 바뀔 때마다(세·셋·세+셔·션) insertReplacementText 를 보내고, 그 input 이 keydown(229)보다 먼저 온다.
// 마지막 갱신('세셔'→'세션', data '션')과 확정('세션'→'세션', data '션')은 inputType·data 가 같다 — 바로 다음 keydown(229 / Enter)이 가른다.

const SESYEO = loadRaw("webkit-2beol-sesyeo-types.jsonl");
const TRIALS = loadRaw("webkit-2beol-trials.jsonl");
/** 앞 ABC 원자료(inputType 없이 기록)의 ABC 부분 — 'a' keydown(65) → input → Enter(13) · inputType 을 insertText 로 채운다 */
const ABC = (() => {
  const raw = loadRaw("webkit-sesyeon-abc.jsonl");
  return raw.slice(raw.findIndex((r) => r.ev === "keydown" && r.key === "a" && r.ts > 10000)).map((r) => (r.ev === "input" || r.ev === "beforeinput" ? { ...r, inputType: "insertText" } : r));
})();

type Frame = { ev: string; inputType?: string; key?: string; value: string; guess: boolean; total: number; swallow: boolean };
/**
 * 원자료를 발송 순서대로 먹이며 이벤트마다 팔레트를 다시 그린다(React 는 input·keydown 처리마다 그린다) — 화면 재생.
 * `separateTasks` 면 표식을 건 이벤트 바로 뒤에 tick(같은 작업 규칙 없이 시각 규칙만).
 */
function renderRaw(raw: readonly Raw[], separateTasks: boolean, init: ImeState = IME_IDLE, shownAt: ReturnType<typeof find> | null = null) {
  let s = init;
  let shown = shownAt;
  const frames: Frame[] = [];
  for (const r of raw) {
    const ev = toEvent(r);
    if (!ev) continue;
    const seq = s.seq;
    const x = imeStep(s, ev);
    s = x.state;
    shown = holdPaletteResult(shown, find(r.value ?? ""), s.guess);
    frames.push({ ev: r.ev, inputType: r.inputType, key: r.key, value: r.value ?? "", guess: s.guess, total: shown.total, swallow: x.swallow });
    if (separateTasks && s.seq !== seq) s = imeStep(s, tick(s.seq)).state;
  }
  return { frames, state: s, shown };
}
const keysOf = (frames: Frame[]) => frames.filter((f) => f.ev === "keydown").map((f) => ({ key: f.key, swallow: f.swallow }));

test("2차 원자료 사실 — composition 0건 · 조합 갱신마다 insertReplacementText 가 keydown(229)보다 먼저 · 마지막 갱신과 확정은 종류·글자가 같다", () => {
  for (const raw of [SESYEO, TRIALS]) {
    assert.equal(raw.filter((r) => r.ev.startsWith("composition")).length, 0);
    assert.ok(raw.every((r) => r.isComposing === false));
  }
  const seq = SESYEO.filter((r) => r.ev === "input" || r.ev === "keydown").map((r) => (r.ev === "input" ? `${r.inputType}:${r.data}` : `kd${r.keyCode}`));
  assert.deepEqual(seq, [
    "insertText:ㅅ", "kd229",
    "insertReplacementText:세", "kd229",
    "insertReplacementText:셋", "kd229",
    "insertReplacementText:세", "insertText:셔", "kd229",
    "insertReplacementText:션", "kd229",
  ]);
  // trials 의 '세션' 끝: 갱신(세셔→세션) 다음 229, 확정(세션→세션) 다음 Enter — input 만으로는 못 가른다
  const ev = TRIALS.filter((r) => r.ev === "input" || r.ev === "keydown");
  const pairs = ev.flatMap((r, i) => (r.ev === "input" && r.inputType === "insertReplacementText" && r.data === "션" ? [{ value: r.value, next: ev[i + 1]?.keyCode }] : []));
  assert.equal(pairs.length, 4);
  assert.deepEqual(pairs.map((p) => p.next), [229, 13, 229, 13]);
  assert.equal(pairs[0].value, pairs[1].value);
});

test("갱신/확정 가르기 — 교체 input 의 표식은 바로 다음 keydown 이 가져간다: 229 면 걷고(갱신) 추정 유지, Enter 면 삼키고(확정) 추정 끔", () => {
  const repl = (t: number): ImeEvent => ({ type: "input", t, inputType: "insertReplacementText" });
  const on = imeStep(IME_IDLE, jamo(0)).state;
  // 갱신: 교체 input → 229(같은 누름) → 다음 작업에서 시각창 안 Enter 가 와도 표식이 없어 실행
  let s = imeStep(on, repl(1000)).state;
  s = imeStep(s, jamo(994)).state;
  assert.equal(s.commitAt, null);
  assert.equal(s.guess, true);
  s = imeStep(s, tick(s.seq)).state;
  assert.equal(imeStep(s, enter(1010)).swallow, false);
  // 확정: 교체 input → Enter(같은 누름 · 6ms 앞섬) → 삼키고 끔
  const x = imeStep(imeStep(on, repl(2000)).state, enter(1994));
  assert.equal(x.swallow, true);
  assert.equal(x.state.guess, false);
});

for (const separateTasks of [false, true]) {
  test(`(a) 조합 갱신마다 insertReplacementText 가 와도 추정이 켜진 채 — '세셔' 0개 대신 직전 결과(sesyeo-types${separateTasks ? " · 작업 갈림" : ""})`, () => {
    const { frames } = renderRaw(SESYEO, separateTasks);
    assert.equal(find("세셔").total, 0, "'세셔' 자체는 0개");
    // 첫 낱자 input 은 229 를 아직 못 봤다(그때 결과는 0 이 아니라 상관없다) — 그 뒤 모든 그림은 추정이 켜져 있다
    assert.equal(frames[0].guess, false);
    assert.ok(frames.slice(1).every((f) => f.guess), JSON.stringify(frames.map((f) => [f.value, f.guess])));
    // 화면 실측 표(ㅅ 322 · 세 279 · 셋 63 · 세셔 0 · 세션 277)에서 '세셔'만 0 이던 것이 이제 어느 그림에서도 0 이 아니다
    assert.ok(frames.every((f) => f.total > 0), JSON.stringify(frames.map((f) => [f.value, f.total])));
    const sesyeo = frames.filter((f) => f.value === "세셔");
    assert.ok(sesyeo.length >= 2 && sesyeo.every((f) => f.guess && f.total > 0));
    // 낱자 229 는 하나도 삼키지 않는다
    assert.ok(keysOf(frames).every((k) => !k.swallow));
  });

  test(`(b)(c) trials — 확정 Enter 12회는 삼키고 따로 누른 Enter 10회는 실행 · 갱신 input 은 추정을 끄지 않는다${separateTasks ? " · 작업 갈림" : ""}`, () => {
    const { frames } = renderRaw(TRIALS, separateTasks);
    const f = (key: string) => ({ key, swallow: false });
    const word = ["ㅅ", "ㅔ", "ㅅ", "ㅕ", "ㄴ"].map(f);
    const expected = [
      ...Array.from({ length: 10 }, () => [f("ㅅ"), { key: "Enter", swallow: true }, f("Enter")]).flat(),
      ...word, { key: "Enter", swallow: true },
      ...word, { key: "Enter", swallow: true },
    ];
    assert.deepEqual(keysOf(frames), expected);
    // 확정 후보(insertReplacementText) input 을 그린 때는 앞 229 로 켜진 추정이 그대로다 — 갱신이든 확정이든
    const repl = frames.filter((x) => x.ev === "input" && x.inputType === "insertReplacementText");
    assert.equal(repl.length, 20);
    assert.ok(repl.every((x) => x.guess));
    // '세셔'(insertText '셔')를 그린 때도 켜져 있다
    assert.ok(frames.filter((x) => x.ev === "input" && x.value.endsWith("세셔")).every((x) => x.guess));
    // Enter keydown(확정이든 따로든)을 처리하면 꺼진다
    assert.ok(frames.filter((x) => x.key === "Enter").every((x) => !x.guess));
  });
}

test("(b) trials 시각 — 확정 Enter keydown 은 바로 앞 확정 input 보다 5~29ms 앞서고(규칙 창 -1000~+20ms 안), 따로 누른 Enter 앞에는 확정 input 이 없다", () => {
  const ev = TRIALS.filter((r) => r.ev === "input" || r.ev === "keydown");
  const diffs: number[] = [];
  let separate = 0;
  ev.forEach((r, i) => {
    if (r.key !== "Enter") return;
    const prev = ev[i - 1];
    if (prev.ev === "input" && prev.inputType === "insertReplacementText") diffs.push(r.ts - prev.ts);
    else separate++;
  });
  assert.equal(diffs.length, 12);
  assert.equal(separate, 10);
  assert.ok(diffs.every((d) => d >= -29 && d <= -5), JSON.stringify(diffs));
  assert.ok(diffs.every((d) => d >= -IME_COMMIT_BEFORE_MS && d <= IME_COMMIT_AFTER_MS));
});

test("(c) 한글 확정·따로 누른 Enter 뒤 ABC 로 바꿔 친 글의 첫 Enter 는 실행 · ABC 에서는 추정이 꺼져 있다", () => {
  const last = TRIALS[TRIALS.length - 1].ts;
  const shifted = ABC.map((r) => ({ ...r, ts: r.ts - ABC[0].ts + last + 700 }));
  for (const separateTasks of [false, true]) {
    const { frames } = renderRaw([...TRIALS, ...shifted], separateTasks);
    const tail = keysOf(frames).slice(-2);
    assert.deepEqual(tail, [
      { key: "a", swallow: false },
      { key: "Enter", swallow: false },
    ]);
    assert.ok(frames.slice(-4).every((x) => !x.guess));
  }
  // sesyeo(Enter 없이 조합 중) 다음 바로 ABC — 'a'(65) 가 추정을 끄고 Enter 는 실행
  const after = SESYEO[SESYEO.length - 1].ts;
  const { frames } = renderRaw([...SESYEO, ...ABC.map((r) => ({ ...r, ts: r.ts - ABC[0].ts + after + 700 }))], false);
  assert.deepEqual(keysOf(frames).slice(-2).map((k) => k.swallow), [false, false]);
});

test("(d) '세셔' 조합을 마치고 다른 키를 누르거나 blur 하면 추정이 꺼져 '맞는 항목 없음'(0개)이 그대로 보인다", () => {
  // 'ㅕ' keydown 까지 — 화면에는 '세셔' 로 직전 결과가 유지돼 있다
  const upto = SESYEO.slice(0, SESYEO.findIndex((r) => r.ev === "keydown" && r.key === "ㅕ") + 1);
  const base = renderRaw(upto, false);
  assert.equal(base.state.guess, true);
  assert.ok(base.shown && base.shown.total > 0);
  const t = upto[upto.length - 1].ts + 400;
  const kd = (key: string, keyCode: number, ts = t): Raw => ({ ev: "keydown", ts, key, keyCode, isComposing: false, value: "세셔" });
  const cases: [string, Raw[], boolean | null][] = [
    // 확정 Enter — 원자료 꼴(교체 input 'ㅅ'→'ㅅ' 처럼 글자 그대로, keydown 이 6ms 앞섬): 삼키고 꺼짐
    ["확정 Enter", [{ ev: "input", ts: t, inputType: "insertReplacementText", data: "셔", value: "세셔", isComposing: false }, kd("Enter", 13, t - 6)], true],
    ["Escape", [kd("Escape", 27)], false],
    ["ArrowDown", [kd("ArrowDown", 40)], false],
    ["Tab", [kd("Tab", 9)], false],
    ["Space", [kd(" ", 32)], false],
    // 지우기 — 앞 원자료처럼 keyCode 8 로 온다(화면 실측: 지우기 뒤 0개는 맞다)
    ["Backspace", [kd("Backspace", 8)], false],
    ["blur", [{ ev: "blur", ts: t, value: "세셔" }], null],
  ];
  for (const [name, evs, swallow] of cases) {
    let s = base.state;
    let shown = base.shown;
    for (const r of evs) {
      const ev: ImeEvent | null = r.ev === "blur" ? { type: "blur" } : toEvent(r);
      assert.ok(ev);
      const x = imeStep(s, ev);
      s = x.state;
      shown = holdPaletteResult(shown, find(r.value ?? ""), s.guess);
      if (ev.type === "key" && ev.key !== "Shift") assert.equal(x.swallow, swallow === true, name);
    }
    assert.equal(s.guess, false, name);
    assert.equal(shown.total, 0, `${name} 뒤 '맞는 항목 없음'`);
  }
  // Shift(ㅆ·ㅃ)는 조합을 끝내지 않는다 — 유지
  const sh = imeStep(base.state, { type: "key", t, key: "Shift", isComposing: false, keyCode: 16 }).state;
  assert.equal(sh.guess, true);
  assert.ok(holdPaletteResult(base.shown, find("세셔"), sh.guess).total > 0);
});

test("확정 input 과 같은 작업의 Enter 는 시각이 창 밖이어도 삼키고(시각 기준이 다른 엔진), tick 뒤면 실행", () => {
  const commit: ImeEvent = { type: "input", t: 1000, inputType: "insertReplacementText" };
  assert.deepEqual(replayIme([commit, enter(1000 + IME_COMMIT_AFTER_MS + 500)]), [true]);
  assert.deepEqual(replayIme([commit, tick(1), enter(1000 + IME_COMMIT_AFTER_MS + 500)]), [false]);
});
