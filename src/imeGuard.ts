/**
 * 입력기(한글 등) 조합을 확정하는 Enter 거르기 — 순수 함수(DOM·React 없음). 붙이는 쪽은 `useImeGuard.ts`.
 *
 * 문제: 조합 중에 누른 Enter 가 확정과 실행을 한꺼번에 한다('ㅅ' 하나를 조합하다 누른 Enter 가 바로 실행됨 · 화면 실측).
 * 엔진마다 알려 주는 방법이 다르다:
 *  - Chromium·WebView2: keydown 이 `isComposing`·`keyCode 229` 로 온다.
 *  - compositionend 를 먼저 보내고 `isComposing=false`·`keyCode 13` keydown 을 다시 보내는 엔진.
 *  - macOS WKWebView(2벌식 실측): composition 이벤트가 **하나도 오지 않고** `isComposing` 도 늘 false 다.
 *    낱자는 `input insertText` 다음 keydown(229), 확정 Enter 는 `input insertReplacementText` 다음 keydown(Enter·13)이다.
 *    조합이 바뀔 때(ㅅ→세→셋→세+셔→션)도 `insertReplacementText` 다음 keydown(229)이 온다 — 같은 input 이 갱신인지 확정인지는 다음 keydown 이 가른다.
 *    keydown 은 input 뒤에 처리되지만 시각(`timeStamp`)은 키를 누른 때라 확정 input 보다 5~17ms 앞선다.
 *
 * 거르는 Enter(하나라도 맞으면):
 *  1. keydown 이 조합 중이라고 말할 때 — `isComposing` 또는 `keyCode 229`.
 *  2. `compositionstart` 뒤 `compositionend` 가 아직 안 왔을 때(keydown 이 먼저 오는 엔진).
 *  3. `compositionend`·확정 input 과 같은 작업(task) 안에서 온 첫 keydown — 그때 건 표식을 `setTimeout(0)`(tick)이 걷는다.
 *     한 번의 키 누름이 만든 두 이벤트는 같은 작업에서 잇달아 오고, 사람이 따로 누른 Enter 는 반드시 다음 작업이다.
 *  4. `compositionend` 와 이벤트 시각(`event.timeStamp`)이 `IME_ENTER_GRACE_MS` 안인 첫 keydown — 3 이 놓칠 때(시각은
 *     만든 때라 화면이 바빠 늦게 처리돼도 벌어지지 않는다 · 엔진에 따라 keydown 시각이 앞설 수 있어 절댓값).
 *  5. 확정 input(`IME_COMMIT_INPUT_TYPES`) 바로 다음 keydown 이고 시각이 확정보다 `IME_COMMIT_BEFORE_MS` 안으로 앞서거나
 *     `IME_COMMIT_AFTER_MS` 안으로 뒤일 때 — composition 이벤트가 없는 WebKit 용. 앞선 keydown 은 확정을 일으킨 그 누름이다.
 * 3·4·5 는 표식 바로 다음 keydown 하나에만 쓴다 — 조합이 끝난 뒤 일부러 누른 Enter 는 그대로 실행된다.
 *
 * '조합 중으로 추정'(`guess`, 화면용): composition 이벤트가 없는 엔진에서 조합 중 결과 유지를 켜려고 쓴다 —
 * 마지막 keydown 이 229 면 켜고, 229 가 아닌 키(보조 키 빼고)·compositionend·blur 에 끈다. input 은 확정 후보여도 건드리지 않는다
 * (WebKit 은 조합 갱신마다 확정과 같은 `insertReplacementText` 를 keydown 보다 먼저 보낸다 · 확정이면 곧 오는 Enter keydown 이 끈다).
 */

import type { PaletteResult } from "./palette";

/** 확정 Enter 로 볼 시각 차(ms) — 한 번 누름이 만든 두 이벤트는 몇 ms 안이고, 사람이 다시 누르는 데는 100ms 넘게 걸린다 */
export const IME_ENTER_GRACE_MS = 50;

/**
 * 입력기가 조합을 확정·교체했다는 input 종류 — WebKit 은 composition 이벤트 없이 확정 Enter 앞에 `insertReplacementText` 를 보낸다(실측).
 * 조합 갱신 때도 같은 것을 보내므로 확정 Enter 판정 표식(`commitAt`)만 걸고, 바로 다음 keydown 이 229 면 갱신으로 보고 걷는다.
 * `insertCompositionText`(조합 갱신)·`insertFromComposition`(Safari 확정)은 같은 뜻으로 함께 본다 — 시각창이 짧아 일부러 누른 Enter 는 걸리지 않는다.
 */
export const IME_COMMIT_INPUT_TYPES: ReadonlySet<string> = new Set(["insertReplacementText", "insertCompositionText", "insertFromComposition"]);
/** 확정 input 보다 keydown 시각이 앞선 폭(ms) — 실측 5~17ms 앞섬. 앞선 keydown 은 확정을 일으킨 누름이라 화면이 바빠 벌어져도 되게 넉넉히 */
export const IME_COMMIT_BEFORE_MS = 1000;
/** 확정 input 보다 keydown 시각이 뒤인 폭(ms) — 만든 때를 찍는 엔진에서 같은 누름이면 몇 ms. 사람이 따로 누른 Enter 는 이보다 늦다 */
export const IME_COMMIT_AFTER_MS = 20;

export interface ImeState {
  /** compositionstart 뒤 compositionend 전 */
  composing: boolean;
  /** 마지막 compositionend 의 이벤트 시각 — 그 뒤 keydown 하나를 보면 걷는다 */
  endedAt: number | null;
  /** 마지막 compositionend 와 같은 작업 안(다음 tick 에 걷힘) */
  sameTask: boolean;
  /** compositionend·확정 input 차례 번호 — 늦게 온 앞 tick 이 뒤 표식을 걷지 않게 */
  seq: number;
  /** 마지막 확정 input(`IME_COMMIT_INPUT_TYPES`)의 이벤트 시각 — 그 뒤 keydown 하나를 보면 걷는다 */
  commitAt: number | null;
  /** 조합 중으로 추정(composition 이벤트가 없는 엔진 · 화면용) — 마지막 keydown 이 229(input 으로는 꺼지지 않는다) */
  guess: boolean;
}

export const IME_IDLE: ImeState = { composing: false, endedAt: null, sameTask: false, seq: 0, commitAt: null, guess: false };

export type ImeEvent =
  | { type: "start" }
  | { type: "end"; t: number }
  /** compositionend 때 건 setTimeout(0) 이 돈 때 — 그 compositionend 의 seq */
  | { type: "tick"; seq: number }
  | { type: "blur" }
  /** input 이벤트(`InputEvent.inputType`) — 확정 종류만 표식을 건다 */
  | { type: "input"; t: number; inputType: string }
  | { type: "key"; t: number; key: string; isComposing?: boolean; keyCode?: number };

/** keydown 이 스스로 조합 중이라고 말하는가(엔진이 제대로 알려 줄 때) */
export function keyComposing(e: { isComposing?: boolean; keyCode?: number }): boolean {
  return e.isComposing === true || e.keyCode === 229;
}

/** 이벤트 하나를 먹이고 다음 상태와 "이 Enter 를 삼켜라"를 돌려준다(Enter 가 아닌 키는 늘 false) */
export function imeStep(s: ImeState, ev: ImeEvent, graceMs = IME_ENTER_GRACE_MS): { state: ImeState; swallow: boolean } {
  switch (ev.type) {
    case "start":
      return { state: { ...s, composing: true }, swallow: false };
    case "end":
      return { state: { ...s, composing: false, endedAt: ev.t, sameTask: true, seq: s.seq + 1, guess: false }, swallow: false };
    case "tick":
      return { state: ev.seq === s.seq ? { ...s, sameTask: false } : s, swallow: false };
    case "blur":
      return { state: { ...s, composing: false, endedAt: null, sameTask: false, commitAt: null, guess: false }, swallow: false };
    case "input": {
      if (!IME_COMMIT_INPUT_TYPES.has(ev.inputType)) return { state: s, swallow: false };
      // 확정 후보 표식만 건다 — '조합 중으로 추정'(guess)은 건드리지 않는다. WebKit 은 조합이 바뀔 때마다(세·셋·세+셔·션)도
      // insertReplacementText 를 보내고 그 input 이 keydown(229)보다 먼저 와서, 여기서 끄면 '세셔' 같은 중간 글이 추정 없이 그려진다(화면 실측).
      // 갱신인지 확정인지는 바로 다음 keydown 이 가른다 — 229 면 갱신(표식을 걷고 추정 유지), Enter 등 다른 키면 확정(삼키고 추정 끔)
      return { state: { ...s, commitAt: ev.t, sameTask: true, seq: s.seq + 1 }, swallow: false };
    }
    case "key": {
      const selfSays = keyComposing(ev);
      const enter = ev.key === "Enter";
      const justEnded = s.sameTask || (s.endedAt !== null && Math.abs(ev.t - s.endedAt) <= graceMs);
      const dc = s.commitAt === null ? null : ev.t - s.commitAt;
      const justCommitted = dc !== null && dc >= -IME_COMMIT_BEFORE_MS && dc <= IME_COMMIT_AFTER_MS;
      const swallow = enter && (selfSays || s.composing || justEnded || justCommitted);
      // 조합 중 키(229)는 조합 표식을 두고 '조합 중으로 추정'을 켠다 — 확정 input 표식은 그 누름이 가져갔으니 걷는다
      if (selfSays) return { state: { ...s, commitAt: null, guess: true }, swallow };
      // 보조 키는 상태를 바꾸지 않는다
      if (MODIFIER.has(ev.key)) return { state: s, swallow };
      // 그 밖의 keydown 을 하나 보면 확정 표식은 끝(그다음 Enter 는 사람이 따로 누른 것)이고, 조합도 끝난 것으로 본다 —
      // compositionend 를 못 받아 표식이 남아도 Enter 가 한 번만 먹히고 다시 살아난다
      return { state: { ...s, composing: false, endedAt: null, sameTask: false, commitAt: null, guess: false }, swallow };
    }
  }
}

/** 조합을 끝내지 않는 보조 키(Shift 로 ㅆ·ㅃ 를 칠 때 등) */
const MODIFIER = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock", "Fn", "Process", "Unidentified", "Dead", "Hyper", "Super", "OS", "AltGraph"]);

/** 이벤트 줄을 차례로 먹여 keydown 마다 삼켰는지 — 시험·진단용 */
export function replayIme(events: readonly ImeEvent[], graceMs = IME_ENTER_GRACE_MS): boolean[] {
  let s = IME_IDLE;
  const out: boolean[] = [];
  for (const ev of events) {
    const r = imeStep(s, ev, graceMs);
    s = r.state;
    if (ev.type === "key") out.push(r.swallow);
  }
  return out;
}

/**
 * 조합 중간 글자(예: '세션'을 치다 '세셔')로 결과가 0개가 되면 직전 결과를 그대로 둔다 — 목록이 비었다 다시 차며 높이가 깜빡이지 않게.
 * 조합이 끝나 확정된 뒤의 0개는 그대로(그때 '맞는 항목 없음').
 */
export function holdWhileComposing<T>(prev: T | null, next: T, composing: boolean, isEmpty: (r: T) => boolean): T {
  if (composing && prev !== null && isEmpty(next) && !isEmpty(prev)) return prev;
  return next;
}

/**
 * 팔레트용 — 직전 결과를 두되 맨 끝 "본문까지 찾기" 줄만은 지금 질의로 바꾼다(눌렀을 때 화면의 글로 찾게).
 * 빈 결과 = 맞은 항목 0개(본문 찾기 줄은 개수에 없다).
 */
export function holdPaletteResult(prev: PaletteResult | null, next: PaletteResult, composing: boolean): PaletteResult {
  const kept = holdWhileComposing(prev, next, composing, (r) => r.total === 0);
  if (kept === next) return next;
  const groups = [...kept.groups.filter((g) => g.kind !== "body"), ...next.groups.filter((g) => g.kind === "body")];
  return { groups, total: kept.total, flat: groups.flatMap((g) => g.hits) };
}
