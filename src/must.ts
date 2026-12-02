// 반드시 답해야 할 사항 — 화면 규칙. 무엇이 열려 있고 왜 닫혔는지는 Rust `must.rs` 가 정한다(읽음·접기·보관과 무관 — 그 값을 받지 않는다).
// 여기는 보이는 글 · 순서 · 갈래 이름 · [답하지 않겠습니다] 확인 단계만. 표식은 색에만 기대지 않는다 — 늘 '!' 글자 + "반드시 답해야 합니다" 문구.

import type { MustClosed, MustItem, WaitCause } from "./api";
// 확장자까지 — `npm test`(node 가 이 파일을 바로 읽는다)에서도 풀리게
import { isSensitive, waitLabel } from "./prompt.ts";
import { decisionOf, promptOf, type Decision, type PromptForm } from "./turncard.ts";

/** 세션에 알리는 고정 문구 — Rust `must::DECLINE_NOTE` 와 같은 글(Rust 시험이 이 줄을 대조한다). 본문 물음엔 사용자 말 한 줄로, 훅 요청엔 거부 메시지로.
 * 이 질문에만 한정한다 — 지금 하는 다른 작업을 멈추게 하거나, 꺼진 세션을 이어 실행해 "가능한 범위에서 진행"하라고 권하지 않는다 */
export const DECLINE_NOTE = "(사용자가 이 질문에는 답하지 않기로 했습니다 — 이 질문에 대해서만, 답을 가정해 진행하지 마세요. 다른 작업을 멈추라는 뜻은 아닙니다)";
/** 사유 한 줄 상한(Rust `must::REASON_MAX`) — 저장할 때 **가린 뒤에** 자른다 */
export const REASON_MAX = 200;
/** 사유 입력 상한(Rust `must::REASON_INPUT_MAX`) — 입력칸은 200자에서 자르지 않는다(붙여넣은 값이 경계에서 잘려 가림을 피하지 않게). 넘으면 보내지 않는다 */
export const REASON_INPUT_MAX = 4000;
export const MUST_TEXT = "반드시 답해야 합니다";
/** 대화창 상단 띠에 보이는 항목 줄 수 — 나머지는 "외 N건", 여러 건이면 [접기]로 머리줄만 */
export const BAND_ROWS = 2;

export type MustKind = MustItem["kind"];
/** 화면에서 가르는 갈래 — 허용 확인 · 질문 도구 · 본문 선택지 · 설문 · 자유 질문 · 터미널 확인 창 */
export type MustShape = "allow" | "ask_tool" | "pick" | "survey" | "free" | "wait";

export const SHAPE_LABEL: Record<MustShape, string> = {
  allow: "허용 확인",
  ask_tool: "질문 도구",
  pick: "본문 선택지",
  survey: "설문",
  free: "자유 질문",
  wait: "터미널 확인 창",
};

/** 본문 물음의 답 칸 — 결정 영역(선택지·설문)이 있으면 그 칸(`promptOf`), 없으면 묻는 줄 하나에 입력칸 하나(자유 질문 — 판정 신뢰가 낮다) */
export function textFormOf(response: string | null | undefined, ask: string): { form: PromptForm; decision: Decision | null; free: boolean } {
  const decision = decisionOf(response);
  const form = promptOf(decision);
  if (form && form.mode !== "fallback" && !(form.mode === "survey" && form.questions.length === 1)) return { form, decision, free: false };
  if (form) return { form, decision, free: true };
  return { form: { mode: "survey", questions: [{ text: ask, kind: "text", options: [], placeholder: null }] }, decision: null, free: true };
}

/** 항목의 갈래(본문 물음은 답 칸 꼴로 가른다) */
export function shapeOf(item: Pick<MustItem, "kind">, form?: PromptForm | null, free?: boolean): MustShape {
  if (item.kind === "allow") return "allow";
  if (item.kind === "choice") return "ask_tool";
  if (item.kind === "wait") return "wait";
  if (free || !form) return "free";
  return form.mode === "choice" ? "pick" : "survey";
}

/** [답하지 않겠습니다]에서 고를 수 있는 것 — notify = 세션에 알림(훅 요청은 거부로, 본문 물음은 고정 문구 한 줄) · quiet = 알리지 않고 닫기 */
export function declineChoices(kind: MustKind): ("notify" | "quiet")[] {
  if (kind === "allow" || kind === "choice") return ["notify"];
  if (kind === "wait") return ["quiet"];
  return ["notify", "quiet"];
}

/** 확인 단계를 열 때 미리 고른 것 — 본문 물음은 다음이면 "알리지 않고 닫기"(세션에 알리기는 사람이 직접 고를 때만):
 *  꺼진 세션(알리면 그 한 줄을 넣으려고 세션을 이어서 실행한다) · 그 물음 뒤에 입력창·폰으로 말을 이미 보냄(`replied` — 이미 답했을 수 있다,
 *  "답을 가정하지 마세요" 고정 문구가 어색하다). 그 밖의 켜진 세션은 세션에 알리기 */
export function declineDefault(item: Pick<MustItem, "kind" | "live" | "replied">): "notify" | "quiet" {
  const choices = declineChoices(item.kind);
  if (item.kind === "text" && (!item.live || item.replied)) return "quiet";
  return choices[0];
}

/** 확인 단계 — 처음 누르면 확인(사유 한 줄은 선택), 확인에서만 보낸다. 실패하면 확인 단계로 돌아가 이유를 보인다 */
export type DeclineState =
  | { stage: "idle" }
  | { stage: "confirm"; reason: string; how: "notify" | "quiet"; err: string | null }
  | { stage: "sending"; reason: string; how: "notify" | "quiet" };

/** 사유가 입력 상한을 넘었나 — 넘으면 확인 단추를 막고 안내한다(Rust 도 거절) */
export function reasonTooLong(reason: string): boolean {
  return [...reason].length > REASON_INPUT_MAX;
}

export type DeclineAction =
  | { type: "open"; kind: MustKind; live?: boolean; replied?: boolean }
  | { type: "reason"; reason: string }
  | { type: "how"; how: "notify" | "quiet" }
  | { type: "send" }
  | { type: "failed"; err: string }
  | { type: "cancel" };

export function declineReducer(s: DeclineState, a: DeclineAction): DeclineState {
  switch (a.type) {
    case "open":
      return s.stage === "idle"
        ? { stage: "confirm", reason: "", how: declineDefault({ kind: a.kind, live: a.live ?? true, replied: a.replied ?? false }), err: null }
        : s;
    case "reason":
      // 자르지 않는다 — 200자 자르기는 저장할 때 가린 뒤에(Rust `clean_reason`). 입력 상한을 넘으면 보내기만 막는다
      return s.stage === "confirm" ? { ...s, reason: a.reason } : s;
    case "how":
      return s.stage === "confirm" ? { ...s, how: a.how } : s;
    case "send":
      // 확인 단계를 거치지 않고는 보내지 않는다 · 입력 상한을 넘은 사유는 보내지 않는다
      return s.stage === "confirm" && !reasonTooLong(s.reason) ? { stage: "sending", reason: s.reason, how: s.how } : s;
    case "failed":
      return s.stage === "sending" ? { stage: "confirm", reason: s.reason, how: s.how, err: a.err } : s;
    case "cancel":
      return s.stage === "sending" ? s : { stage: "idle" };
  }
}

// ── 사유 가림(Rust `must::clean_reason` 과 같은 규칙 — 키·토큰 꼴(`text::redact`)은 저장할 때 Rust 가 더 가린다) ──
// 순서: 고르기(보이지 않는 글자 빼기 · 전각 숫자 · 여러 줄표) → 민감 낱말이 있으면 값처럼 보이는 낱말만 → 긴 숫자열(날짜·버전 제외) → **가린 뒤에** 200자로 자르기

/** 보이지 않는 글자(폭 없는 공백·이음 · 방향 표시 · 소프트 하이픈 등) — 숫자 사이에 끼워 가림을 피하지 못하게 판정 전에 뺀다 */
const INVISIBLE = new Set([0x00ad, 0x180e, 0x200b, 0x200c, 0x200d, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0x2066, 0x2067, 0x2068, 0x2069, 0xfeff]);

/** 사유 한 줄로 고르기 — 보이지 않는 글자를 빼고, 전각 숫자는 보통 숫자로, 여러 가지 줄표(‐‑‒–—―−﹘﹣－)는 '-' 로, 공백·줄바꿈은 한 칸으로 */
export function normalizeReason(raw: string): string {
  let s = "";
  for (const c of raw) {
    const cp = c.codePointAt(0)!;
    if (INVISIBLE.has(cp)) continue;
    if (cp >= 0xff10 && cp <= 0xff19) s += String.fromCharCode(cp - 0xff10 + 48);
    else if ((cp >= 0x2010 && cp <= 0x2015) || cp === 0x2212 || cp === 0xfe58 || cp === 0xfe63 || cp === 0xff0d) s += "-";
    else s += c;
  }
  // eslint-disable-next-line no-control-regex
  return s.split(/\s+/).filter(Boolean).join(" ").replace(/[\u0000-\u001f\u007f-\u009f]/g, "").trim();
}

const isDigit = (c: string | undefined) => c !== undefined && c >= "0" && c <= "9";
/** 숫자 사이에 끼어도 이어진 것으로 보는 구분자(한 자리에 최대 5글자 — " - " · " -- " 까지) */
const DIGIT_SEP = new Set(["-", " ", ".", "_", "/", ","]);
const SEP_MAX = 5;

const isYear = (s: string) => s.length === 4 && /^(19|20)/.test(s);
/** 날짜 8자리(YYYYMMDD) */
const compactDate = (s: string) => s.length === 8 && isYear(s.slice(0, 4)) && +s.slice(4, 6) >= 1 && +s.slice(4, 6) <= 12 && +s.slice(6, 8) >= 1 && +s.slice(6, 8) <= 31;

/** 숫자열 바로 앞에 붙은 민감 낱말(Rust `must::SECRET_LEAD`) — 그 숫자는 날짜·버전 꼴이어도 가린다("암호 20000101" · "PIN:20000101") */
const SECRET_LEAD = [
  "암호", "패스워드", "비밀번호", "비번", "코드", "번호", "인증", "토큰", "시크릿", "키", "카드", "계좌", "pin", "otp", "pw", "pwd", "password", "passcode",
  "passphrase", "code", "token", "secret", "key", "card", "account",
];
const PARTICLES = ["으로", "은", "는", "이", "가", "을", "를", "도", "로", "의"];

/** 민감 낱말 판정에 넘길 앞 글자 — 숫자열 바로 앞의 구분자(공백·`:`·`=`·`#`)를 건너뛴 자리에서 16자(가장 긴 낱말 10자 + 조사 2자 + 영문 경계 1자).
 *  앞 글 전체를 넘기면 숫자열마다 처음부터 다시 이어 붙여 긴 입력에서 화면이 멈췄다(Rust `lead_window` 와 같다) */
const LEAD_WINDOW = 16;
const LEAD_SEP = /[\s:=#：]/u;
function leadWindow(cs: string[], i: number): string {
  let e = i;
  while (e > 0 && LEAD_SEP.test(cs[e - 1])) e--;
  return cs.slice(Math.max(0, e - LEAD_WINDOW), i).join("");
}

/** 숫자열 앞이 민감 낱말로 끝나나(Rust `secret_lead`) — 사이의 공백·`:`·`=`·`#` 과 조사 하나는 건너뛴다. 영문 낱말은 앞이 영문·숫자가 아닐 때만 */
function secretLead(before: string): boolean {
  const t = before.replace(/[\s:=#：]+$/u, "").replace(/[A-Z]/g, (c) => c.toLowerCase());
  const cands = [t];
  const p = PARTICLES.find((x) => t.endsWith(x));
  if (p) cands.push(t.slice(0, t.length - p.length));
  return cands.some((w) =>
    SECRET_LEAD.some((k) => {
      if (!w.endsWith(k)) return false;
      if (!/^[\x00-\x7f]+$/.test(k)) return true;
      const prev = w[w.length - k.length - 1];
      return prev === undefined || !/[A-Za-z0-9]/.test(prev);
    }),
  );
}

/** 같은 구분자로 이은 세 무리가 날짜인가 — 연.월.일 · 일.월.연(05.10.2026) · 월/일/연(10/05/2026) (Rust `date3`) */
function date3(a: string, b: string, c: string): boolean {
  const small = (x: string, y: string) => x.length <= 2 && y.length <= 2;
  const in1 = (x: string, hi: number) => +x >= 1 && +x <= hi;
  return (isYear(a) && small(b, c) && in1(b, 12) && in1(c, 31)) || (isYear(c) && small(a, b) && in1(a, 31) && in1(b, 31) && (+a <= 12 || +b <= 12));
}

/** 세지 않는 무리 표시(Rust `safe_groups` 와 같은 규칙) — 날짜(YYYY-MM-DD · YYYY.MM.DD · YYYY/MM/DD · DD.MM.YYYY · MM/DD/YYYY · 홀로 선 YYYYMMDD) · 연도 범위(2025-2026) ·
 *  버전·IP('.' 로만 이은 무리가 모두 3자리 이하이고, 합쳐 8자리 미만이거나 넷이 모두 255 이하인 IPv4). "010.123.4567"·"123.456.789.012" 는 가린다.
 *  바로 앞에 민감 낱말이 붙은 숫자열 · 같은 구분자(-·.·/)로 넷 이상 이어지고 4자리 무리가 있으며 합이 11자리 이상인 숫자열(계좌·카드 길이 —
 *  "11-22-2019-3344" · "110-11-22-2019")은 아무것도 빼지 않는다(가림 우선) */
function safeGroups(groups: string[], seps: string[], secret: boolean): boolean[] {
  const n = groups.length;
  const safe = groups.map(() => false);
  if (secret) return safe;
  const total = groups.reduce((m, g) => m + g.length, 0);
  // 연-월-일로 시작하고 뒤가 4자리 이하 무리 한둘(시각·순번)뿐이면 파일 이름·시각(Rust `safe_groups` 의 dated_name)
  const datedName = n >= 4 && n <= 5 && date3(groups[0], groups[1], groups[2]) && isYear(groups[0]) && groups.slice(3).every((g) => g.length <= 4);
  if (n >= 4 && seps.every((s) => s === seps[0]) && ["-", ".", "/"].includes(seps[0]) && groups.some((g) => g.length >= 4) && total >= 11 && !datedName) return safe;
  if (n === 1 && compactDate(groups[0])) return [true];
  if (n === 2 && isYear(groups[0]) && isYear(groups[1]) && seps[0].trim() === "-") return [true, true];
  for (let a = 0; a + 2 < n; a++) {
    if (seps[a] === seps[a + 1] && ["-", ".", "/"].includes(seps[a]) && date3(groups[a], groups[a + 1], groups[a + 2])) {
      safe[a] = safe[a + 1] = safe[a + 2] = true;
      a += 2;
    }
  }
  let a = 0;
  while (a < n) {
    if (safe[a]) {
      a++;
      continue;
    }
    // '.' 로만 이어진 무리(길이와 상관없이 끝까지) — 하나라도 4자리 이상이면 버전·IP 가 아니다
    let b = a;
    while (b + 1 < n && !safe[b + 1] && seps[b] === ".") b++;
    const run = groups.slice(a, b + 1);
    const short = run.every((g) => g.length <= 3);
    const digits = run.reduce((m, g) => m + g.length, 0);
    const ipv4 = run.length === 4 && run.every((g) => +g <= 255);
    if (b > a && short && (digits < 8 || ipv4)) for (let x = a; x <= b; x++) safe[x] = true;
    a = b + 1;
  }
  return safe;
}

/** 숫자 8자리 이상이 이어진 토막(사이의 구분자 `-`·공백·`.`·`_`·`/`·`,` 최대 5글자는 이어진 것으로)을 가린다. 날짜·버전 무리는 세지 않고 토막을 끊는다.
 *  민감 낱말 바로 뒤("암호 20000101")는 날짜 꼴이어도 가린다 */
export function maskDigitRuns(s: string): string {
  const cs = [...s];
  let out = "";
  let i = 0;
  while (i < cs.length) {
    if (!isDigit(cs[i])) {
      out += cs[i++];
      continue;
    }
    const spans: [number, number][] = [];
    const seps: string[] = [];
    let j = i;
    for (;;) {
      const gs = j;
      while (isDigit(cs[j])) j++;
      spans.push([gs, j]);
      let k = j;
      while (k < cs.length && k - j < SEP_MAX && DIGIT_SEP.has(cs[k])) k++;
      if (k > j && isDigit(cs[k])) {
        seps.push(cs.slice(j, k).join(""));
        j = k;
      } else break;
    }
    const safe = safeGroups(
      spans.map(([a, b]) => cs.slice(a, b).join("")),
      seps,
      secretLead(leadWindow(cs, i)),
    );
    let cursor = i;
    let g = 0;
    while (g < spans.length) {
      if (safe[g]) {
        out += cs.slice(cursor, spans[g][1]).join("");
        cursor = spans[g][1];
        g++;
        continue;
      }
      let h = g;
      let digits = 0;
      while (h < spans.length && !safe[h]) digits += spans[h][1] - spans[h++][0];
      out += cs.slice(cursor, spans[g][0]).join("");
      out += digits >= 8 ? "[숫자 가림]" : cs.slice(spans[g][0], spans[h - 1][1]).join("");
      cursor = spans[h - 1][1];
      g = h;
    }
    i = cursor;
  }
  return out;
}

const EDGE_PUNCT = new Set([...".,;:!?()[]{}<>\"'「」『』“”‘’"]);
/** 값처럼 보이는 낱말인가 — 숫자 4개 이상 · 두 자리 이상 숫자만(조사가 붙어도 — "PIN 12" · "12야") · 한글 없는 4자 이상 낱말에 숫자나 기호 ·
 *  12자 이상 키 꼴. 날짜·버전과 "10번"·"2자리" 같은 수량은 아니다(Rust `value_like`) */
function valueLike(core: string): boolean {
  if (/^(19|20)\d{2}([-./])\d{1,2}\2\d{1,2}$/.test(core) || /^v?\d{1,3}(\.\d{1,3})+$/.test(core)) return false;
  const digits = (core.match(/[0-9]/g) ?? []).length;
  if (digits >= 4) return true;
  if (/^\d{2,}(은|는|이|가|을|를|야|요|이야|이고|이며|입니다|이에요|예요|임|로|으로|와|과|랑|이랑)?$/.test(core)) return true;
  if (/[ㄱ-ㆎ가-힣]/.test(core)) return false;
  const n = [...core].length;
  if (n >= 4 && (digits > 0 || /[!@#$%^&*+=_~]/.test(core))) return true;
  return n >= 12 && /^[A-Za-z0-9_\-+/=.]+$/.test(core);
}

/** 민감 낱말("비밀번호"·"토큰"·"PIN" …)이 있는 사유 — 사유 전체가 아니라 **값처럼 보이는 낱말만** 가린다("토큰 만료"·"주민센터"는 그대로) */
export function maskValueTokens(s: string): string {
  return s
    .split(" ")
    .map((tok) => {
      const cs = [...tok];
      let st = 0;
      let en = cs.length;
      while (st < en && EDGE_PUNCT.has(cs[st])) st++;
      while (en > st && EDGE_PUNCT.has(cs[en - 1])) en--;
      const core = cs.slice(st, en).join("");
      if (!core || core.includes("[가림]") || !valueLike(core)) return tok;
      return cs.slice(0, st).join("") + "[가림]" + cs.slice(en).join("");
    })
    .join(" ");
}

/** 저장될 사유 미리보기 — 한 줄 · 가린 뒤 200자(Rust `must::clean_reason` 과 같은 순서) */
export function reasonShown(raw: string): string | null {
  const flat = normalizeReason(raw);
  if (!flat) return null;
  const masked = maskDigitRuns(isSensitive(flat) ? maskValueTokens(flat) : flat);
  const cs = [...masked];
  return cs.length <= REASON_MAX ? masked : cs.slice(0, REASON_MAX).join("") + "…";
}

/** 확인 단계의 사유 미리보기 — 입력 상한([`REASON_INPUT_MAX`])을 넘은 글은 보내지 않으니 미리보기도 만들지 않는다(가림을 돌리지 않고 null —
 *  긴 붙여넣기에 입력칸이 굳지 않게). 상한 안이면 저장될 글([`reasonShown`]) */
export function reasonPreview(reason: string): string | null {
  return reasonTooLong(reason) ? null : reasonShown(reason);
}

// ── 카드를 열 때의 초점 · 실수 방지 ──

/** 카드를 열 때 초점을 줄 곳 — 카드 칸 자체(tabindex=-1 · 이름표가 붙은 칸). **단추·입력칸은 고르지 않는다**([허용]·[보내기]에 초점이 가면
 *  띠의 [답하기]·목록 요약·트레이 "첫 항목 열기" 직후 Enter/Space 한 번에 도구가 허용됐다) */
export const MUST_FOCUS_SELECTOR = "[data-must-focus]";

export function mustFocusTarget<T extends { matches(sel: string): boolean; querySelector(sel: string): T | null }>(card: T): T | null {
  return card.matches(MUST_FOCUS_SELECTOR) ? card : card.querySelector(MUST_FOCUS_SELECTOR);
}

/** 카드를 연 직후 이 시간 동안은 키보드(Enter/Space)로 누른 [허용]·[보내기] 같은 주 단추를 무시한다 */
export const ACTIVATION_GUARD_MS = 800;
let guardUntil = 0;

/** 카드를 열었다(띠·목록·트레이에서 골라 초점을 옮김) — 지금부터 `ACTIVATION_GUARD_MS` 동안 키보드 누름을 막는다 */
export function armActivationGuard(now: number): void {
  guardUntil = now + ACTIVATION_GUARD_MS;
}

/** 주 단추 누름을 무시할까 — `detail` 은 클릭 이벤트의 값(키보드 Enter/Space·스크립트 클릭 = 0, 마우스 = 1 이상). 마우스 누름은 막지 않는다 */
export function activationBlocked(detail: number, now: number): boolean {
  return detail === 0 && now < guardUntil;
}

/** 어느 요청의 것인가 — 세션의 마지막 요청이 아니면 "이전 요청 #N 의 답 필요"(밀린 작업에 묻히지 않게) */
export function whereLabel(item: Pick<MustItem, "kind" | "seq" | "latest">): string {
  if (item.seq == null) return "지금 요청";
  return item.latest ? `#${item.seq} 요청` : `이전 요청 #${item.seq} 의 답 필요`;
}

const since = (it: Pick<MustItem, "since">) => {
  const t = Date.parse(it.since);
  return Number.isFinite(t) ? t : Number.MAX_SAFE_INTEGER;
};

/** 오래 기다린 것 먼저(서버 순서를 믿되 섞여 와도) */
export function oldestFirst<T extends Pick<MustItem, "since" | "key">>(items: T[]): T[] {
  return [...items].sort((a, b) => since(a) - since(b) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}

export interface BandRow {
  key: string;
  order: number;
  shape: MustShape;
  label: string;
  title: string;
  where: string;
  age: string;
  sending: boolean;
}

/** 대화창 상단 띠 — 수 · 오래된 것부터 순번 · 갈래 · 한 줄 · 어느 요청 · 대기 시간. `shapes` = 화면이 본문 물음 칸으로 가른 갈래(없으면 기본) */
export function bandOf(items: MustItem[], now: number, shapes: Record<string, MustShape> = {}): { count: number; rows: BandRow[] } {
  const rows = oldestFirst(items).map((it, i) => {
    const shape = shapes[it.key] ?? shapeOf(it);
    return {
      key: it.key,
      order: i + 1,
      shape,
      label: SHAPE_LABEL[shape],
      title: it.summary,
      where: whereLabel(it),
      age: waitLabel(Math.max(0, now - since(it))),
      sending: it.sending,
    };
  });
  return { count: rows.length, rows };
}

/** 사이드바 요약 — 세션별로 묶어(가장 오래된 항목의 세션 먼저) 수와 첫 항목 */
export function sidebarSummary(items: MustItem[]): { total: number; sessions: { session_id: string; session_name: string; n: number; first: MustItem; archived: boolean }[] } {
  const by = new Map<string, { session_id: string; session_name: string; n: number; first: MustItem; archived: boolean }>();
  for (const it of oldestFirst(items)) {
    const g = by.get(it.session_id);
    if (g) g.n += 1;
    else by.set(it.session_id, { session_id: it.session_id, session_name: it.session_name, n: 1, first: it, archived: it.archived });
  }
  return { total: items.length, sessions: [...by.values()] };
}

/** 카드의 '!' — 그 요청의 열린 항목과 닫힌 까닭. 읽음·별표·접기 같은 화면 상태는 받지 않는다(그것으로 바뀌지 않는다) */
export function turnFlag(turnId: number, items: MustItem[], closed: MustClosed[]): { open: MustItem | null; closed: MustClosed | null } {
  const open = items.find((i) => i.turn_id === turnId && i.kind === "text") ?? null;
  return { open, closed: open ? null : (closed.find((c) => c.turn_id === turnId) ?? null) };
}

/** 닫힌 까닭 한 줄 — 카드에 남긴다(누가·언제·사유) */
export function closedLabel(c: MustClosed, clock: (iso: string) => string = (s) => s): string {
  const at = c.at ? ` · ${clock(c.at)}` : "";
  const reason = c.reason ? ` · 사유: ${c.reason}` : "";
  switch (c.how) {
    case "answer":
      return `답이 세션에 전달되어 닫혔습니다${at}`;
    case "decline": {
      const d =
        c.delivery === "delivered" || c.delivery === "handled"
          ? "세션에 알렸습니다"
          : c.delivery === "rejected"
            ? "세션에 알리지 못했습니다(보내지 못함)"
            : c.prompt_id
              ? "세션에 거부로 알렸습니다"
              : "세션에 알리는 중";
      return `답하지 않기로 했습니다 — ${d}${at} · Conoti AI${reason}`;
    }
    case "quiet":
      return `알리지 않고 닫았습니다${at} · Conoti AI${reason}`;
    case "clear":
      return `대화가 /clear 로 끝나 저절로 닫혔습니다${at}`;
    case "end":
      return `세션이 끝나 저절로 닫혔습니다${at}`;
    case "terminal":
      return `터미널에서 다음 요청${c.next_seq != null ? ` #${c.next_seq}` : ""}을 보내 저절로 닫혔습니다${at}`;
  }
}

/** 입력창 위 고정 칸의 접기 상태 — 접어도 항목은 그대로(머리줄의 '!'·순번은 남는다). 사라지는 길은 Rust 의 닫힘뿐 */
export interface DockUi {
  collapsed: string[];
}
export type DockAction = { type: "toggle"; key: string } | { type: "expand"; key: string } | { type: "collapseAll"; keys: string[] } | { type: "expandAll" };

export function dockReducer(s: DockUi, a: DockAction): DockUi {
  switch (a.type) {
    case "toggle":
      return { collapsed: s.collapsed.includes(a.key) ? s.collapsed.filter((k) => k !== a.key) : [...s.collapsed, a.key] };
    case "expand":
      return s.collapsed.includes(a.key) ? { collapsed: s.collapsed.filter((k) => k !== a.key) } : s;
    case "collapseAll":
      return { collapsed: [...a.keys] };
    case "expandAll":
      return { collapsed: [] };
  }
}

/** 고정 칸에 그릴 줄 — 열린 항목 전부(오래된 것 먼저) · 접힘 여부만 붙인다 */
export function dockRows(items: MustItem[], ui: DockUi): { item: MustItem; order: number; collapsed: boolean }[] {
  return oldestFirst(items).map((item, i) => ({ item, order: i + 1, collapsed: ui.collapsed.includes(item.key) }));
}

/** 터미널 확인 창(wait) 카드의 안내 — 까닭(Rust `wait_cause`)마다 실제로 무엇이 막혔고 무엇을 하면 되는지. 옛 판(까닭 없음)은 예전 한 문장.
 * 하위 에이전트의 창이면 요약(Rust `wait_cause::summary`)이 이미 "하위 에이전트(종류) …"로 시작한다 */
export function waitNote(item: Pick<MustItem, "cause" | "wait_s">): string {
  const end = " 터미널에서 답하면 이 표시는 저절로 닫힙니다.";
  const body: Record<WaitCause, string> = {
    cu_access:
      "Computer Use 의 앱 허용 창(Allow for this session · Deny)은 Claude Code 가 허용 확인 훅으로 넘기지 않는 창이라 앱·폰에서 답할 수 없습니다 — 이 창은 PC 화면에서 직접 눌러야 합니다.",
    peer_msg:
      "다른 세션이 보낸 메시지를 받을지 묻는 창입니다. Claude Code 가 허용 확인 훅으로 넘기지 않는 창이라 앱·폰에서 답할 수 없습니다 — 이 창은 PC 화면에서 직접 눌러야 합니다.",
    usage:
      "사용량 크레딧으로 계속할지 · 모델을 바꿀지 묻는 창입니다. 허용 확인 훅으로 넘어오지 않는 창이라 앱·폰에서 답할 수 없습니다 — 이 창은 PC 화면에서 직접 눌러야 합니다.",
    dialog:
      "도구 실행 허용이 아닌 Claude Code 대화 상자입니다(설정 검토 · 연결 · 입력 요청 등). 허용 확인 훅으로 넘어오지 않아 앱·폰에서 답할 수 없습니다 — 이 창은 PC 화면에서 직접 눌러야 합니다.",
    plan: "계획 승인 창은 앱에서 답하지 않습니다(계획 전문과 다음 권한 모드를 터미널에서 고릅니다).",
    ask_shape: "앱이 받지 않는 질문 꼴입니다(글 입력 · 질문 13개 이상 · 긴 선택지 등) — 터미널에서 답하세요.",
    no_hook: "허용 확인 훅이 설치돼 있지 않아 앱이 이 창을 받지 못했습니다 — 설정 → Claude Code 훅 → [다시 설치] 뒤에 뜨는 창부터 앱에서 답할 수 있습니다.",
    expired: `앱이 이 창을 받았지만 기다리는 시간${item.wait_s ? `(${item.wait_s >= 60 && item.wait_s % 60 === 0 ? `${item.wait_s / 60}분` : `${item.wait_s}초`})` : ""}이 지나 터미널로 넘겼습니다 — 하위 에이전트·백그라운드 세션의 요청은 설정 → 허용 확인의 짧은 대기 시간만큼만 기다립니다(자리 비움이면 하위 에이전트는 30분).`,
    passed: "앱에서 [터미널에서 답하기]로 넘긴 창입니다.",
    no_request:
      "허용 확인 훅은 설치돼 있지만 이 창의 요청이 앱에 오지 않았습니다 — 훅을 설치하기 전에 시작한 세션(설정 → [다시 설치]를 한 번 더 누르면 실행 중인 세션도 다시 읽습니다) · 앱이 꺼져 있던 때 뜬 창 · 대기 시간 '기다리지 않음' · 편집기 확장처럼 터미널이 아닌 곳에서 도는 세션일 수 있습니다.",
    unknown: "무엇을 묻는 창인지 앱이 알 수 없습니다(설정 · 연결 같은 Claude Code 대화 상자일 수 있습니다) — 터미널에서 답하세요.",
  };
  if (!item.cause) return `앱이 받지 못한 확인 창입니다(훅 미설치 · 계획 승인 · 앱이 받지 않는 질문 꼴).${end}`;
  return `${body[item.cause]}${end}`;
}
