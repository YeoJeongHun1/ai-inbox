// 턴 카드 — 요청 하나를 칸(결과 · 응답 필요 · 원인 · 과정 · 질문 · 이해 · 비용)으로 보여 주는 규칙. 결과·원인·과정 나누기는 src/digest.ts(결과를 맨 앞에).
// 화면(TurnCard·AiBubble)과 문서(markdown.ts)가 같이 쓴다. 폰 문서(src-tauri/src/doc.rs)에 같은 규칙의 Rust 판이 있다 —
// 🚨 규칙을 바꾸면 둘을 같이 바꾸고, 공용 시험값 `src-tauri/tests/fixtures/turn_card_vectors.json` 에 사례를 더한다.
// 이 파일은 런타임 import 가 없어야 한다(`node --test tests/` 가 타입만 지우고 그대로 읽는다).

import type { Step, SubRow, Turn } from "./api";

export const SECTION = {
  prompt: "질문",
  understanding: "이해",
  result: "결과",
  attention: "응답 필요",
  cause: "원인",
  process: "과정",
  cost: "비용",
} as const;

const trimEnd = (s: string) => s.replace(/[\s.!…:~*_`)]+$/u, "");

/** 문장 나누기 — 줄바꿈과 마침표·물음표·느낌표 뒤 공백 */
export function sentences(s: string): string[] {
  return s
    .split(/\n+|(?<=[.!?。？！])\s+/u)
    .map((x) => x.trim())
    .filter(Boolean);
}

// 상태·결과를 말하는 끝맺음 — 착수 멘트가 아니다(입니다·있습니다·했습니다 …)
const STATE_END =
  /(입니다|있습니다|없습니다|됩니다|같습니다|보입니다|맞습니다|많습니다|적습니다|다릅니다|[했었았였됐]습니다|필요합니다|가능합니다|중요합니다|야 합니다)$/u;
// 착수 멘트 — "~하겠습니다 / 확인해 보겠습니다 / 확인합니다 / 살펴봅니다 / 할게요 / Let me …"
const ONSET_END = /(겠습니다|겠어요|[가-힣]게요|[가-힣]니다)$/u;
const ONSET_EN = /^(i'll|i will|let me|let's|i'm going to|first,? i'll|now i'll)\b/i;

/**
 * 화면·문서에 보일 "이해 요약". 없거나 보일 값어치가 없으면 null.
 * - 응답과 같거나 응답의 첫머리를 그대로 되풀이하면 null (중복 노출 방지)
 * - 1~2문장이고 마지막 문장이 착수 멘트(하겠습니다·확인합니다·Let me …)면 null
 */
export function understandingOf(understanding: string | null | undefined, response?: string | null): string | null {
  const u = (understanding ?? "").trim();
  if (!u) return null;
  const r = (response ?? "").trim();
  if (r && (u === r || r.startsWith(u))) return null;
  const ss = sentences(u);
  if (ss.length <= 2) {
    const last = trimEnd(ss[ss.length - 1] ?? "");
    // "겠습니다" 는 STATE_END(했습니다 …)에 걸리지 않으니 상태 검사를 먼저 해도 된다
    if (ONSET_EN.test(last) || (ONSET_END.test(last) && !STATE_END.test(last))) return null;
  }
  return u;
}

/** 한 줄로 — 화면의 이해 칸은 첫 줄만(전체는 title 로) */
export function oneLine(s: string, max = 200): string {
  const line = s.replace(/\s*\n+\s*/g, " ").trim();
  return line.length > max ? line.slice(0, max) + "…" : line;
}

/** 결과 첫 단락. 코드 블록 안의 빈 줄은 나누지 않고, 제목만 있는 단락은 다음 단락까지 붙인다. */
export function firstParagraph(md: string | null | undefined): { head: string; more: boolean } {
  const text = (md ?? "").trim();
  if (!text) return { head: "", more: false };
  const lines = text.split("\n");
  const blocks: string[][] = [];
  let cur: string[] = [];
  let fence = false;
  for (const l of lines) {
    if (/^\s*(```|~~~)/.test(l)) fence = !fence;
    if (!fence && !l.trim()) {
      if (cur.length) blocks.push(cur);
      cur = [];
      continue;
    }
    cur.push(l);
  }
  if (cur.length) blocks.push(cur);
  let take = 0;
  const head: string[] = [];
  while (take < blocks.length) {
    const b = blocks[take++];
    head.push(b.join("\n"));
    const onlyHeading = b.every((l) => /^\s*#{1,6}\s/.test(l) || /^\s*(---|\*\*\*)\s*$/.test(l));
    if (!onlyHeading) break;
  }
  return { head: head.join("\n\n"), more: take < blocks.length };
}

/** 대화 말풍선은 결과를 이만큼까지만 그린다(전체는 문서로) */
export const CHAT_CAP = 6000;

/**
 * 결과 칸을 어떻게 그릴지.
 * - 문서 패널(`doc`): 자르지 않고 전부 — 문서는 전체를 보는 곳이다.
 * - 대화 말풍선: 접힌 동안은 첫 단락을 높이 상한 칸에(`clamp`), 펼치면 전체([`CHAT_CAP`] 까지).
 *   "더 보기"는 단락이 더 있을 때 **또는 칸을 실제로 넘칠 때**(`overflow` — 화면이 높이로 잰다) 나온다.
 * 단락 수만 보면 긴 한 단락·코드 블록 하나·빈 줄 없는 목록·제목 + 코드는 칸을 넘쳐도 버튼이 없어 끝까지 못 봤다.
 */
export function resultView(body: string, o: { doc?: boolean; open: boolean; overflow: boolean }): { text: string; clamp: boolean; toggle: boolean } {
  if (o.doc) return { text: body, clamp: false, toggle: false };
  if (o.open) {
    const text = body.length > CHAT_CAP ? body.slice(0, CHAT_CAP) + "\n\n…(전체는 문서로 보기)" : body;
    return { text, clamp: false, toggle: true };
  }
  const { head, more } = firstParagraph(body);
  return { text: head, clamp: true, toggle: more || o.overflow };
}

/**
 * 결과 글이 없을 때 결과 칸에 보일 말. null = 그리지 않음(대화 말풍선의 진행 중 — 상태 줄이 대신 말한다).
 * 문서 패널의 진행 중은 복사·저장·폰 문서(markdown.ts · doc.rs)와 같은 갈래 — 작업 중 → 앞 요청에 이어짐 → 응답 없음.
 * `phone` = 폰(코노티)에서 보낸 답인가(`phoneReply(prompt_text) !== null`, 부르는 쪽이 정한다 — 이 파일은 런타임 import 가 없어야 한다).
 */
export function emptyResultText(
  t: { status: string; prompt_source: string | null; api_calls: number; origin: string | null; phone: boolean },
  doc: boolean,
): string | null {
  const midTurn = t.prompt_source === "mid-turn";
  if (t.status === "running" || t.status === "background" || t.status === "waiting") {
    if (!doc) return null;
    if (t.status === "running") return "아직 작업 중";
    return midTurn ? "따로 답한 글 없이 앞 요청 안에서 이어졌습니다." : "(응답 없음)";
  }
  if (midTurn) return "따로 답한 글 없이 앞 요청 안에서 이어졌습니다.";
  if (t.api_calls === 0 && t.status !== "interrupted" && (t.origin === "inbox" || t.origin === "sched" || t.origin === "image" || t.origin === "task" || t.phone)) {
    return "답을 받지 못했습니다 — 세션이 응답 없이 끝났습니다. 다시 보내 보세요.";
  }
  return "응답 텍스트 없이 끝났습니다.";
}

/** 답이 필요한 물음(추정): 응답 끝 8줄 중 물음표·"~주세요"·"고르세요" 같은 부탁으로 끝나는 줄(Rust doc.rs `questions_of` 와 같다) */
export function questionsOf(response: string | null | undefined): string[] {
  if (!response) return [];
  const lines = response.split("\n").map((l) => l.trim()).filter(Boolean);
  return lines
    .slice(-8)
    .filter((l) => /[?？]\s*\**$/.test(l) || /(주세요|주십시오|고르세요|선택하세요|정하세요|결정하세요|부탁드립니다)\.?$/.test(l))
    .map((l) => l.replace(/^[-*]\s+/, ""));
}

export interface Attention {
  /** 확정 신호(질문 도구 대기·권한 승인 대기)인가, 글 끝을 보고 짐작한 것인가 */
  sure: boolean;
  label: string;
  /** 물음 목록(질문 도구의 물음 또는 응답 끝의 물음) */
  items: string[];
}

type TurnLike = Pick<Turn, "status" | "needs_input" | "response_text"> & { last_step?: Turn["last_step"] };

/** 마지막 도구 단계 [이름, 글] — 상세가 있으면 단계 목록에서, 없으면 목록용 last_step 에서 */
function lastTool(t: TurnLike, steps?: Step[]): [string | null, string | null] | null {
  if (steps) {
    for (let i = steps.length - 1; i >= 0; i--) {
      if (steps[i].kind === "tool") return [steps[i].name, steps[i].text];
    }
    return null;
  }
  const s = t.last_step;
  return s && s[0] === "tool" ? [s[1], s[2]] : null;
}

/**
 * 사용자 응답 필요 칸. 없으면 null.
 * - status=waiting: 확정. 마지막 도구가 AskUserQuestion 이면 "질문에 답 필요", 상세 단계에서 다른 도구면 "권한 승인 대기",
 *   목록만으로 가릴 수 없으면 "승인·답변 대기".
 * - 끝났는데 needs_input(응답 끝이 물음): 추정.
 * 작업 중에 받은 말(step kind "ask")은 다른 쪽이 보낸 말이라 여기 넣지 않는다.
 */
export function attentionOf(t: TurnLike, steps?: Step[]): Attention | null {
  if (t.status === "waiting") {
    const tool = lastTool(t, steps);
    if (tool && tool[0] === "AskUserQuestion") return { sure: true, label: "질문에 답 필요", items: tool[1] ? [tool[1]] : [] };
    if (steps && tool) return { sure: true, label: "권한 승인 대기", items: [] };
    return { sure: true, label: "승인·답변 대기", items: [] };
  }
  if (t.status === "done" && t.needs_input) {
    return { sure: false, label: "답이 필요해 보임", items: questionsOf(t.response_text) };
  }
  return null;
}

// ── 결정 영역 ─────────────────────────────────────────────────────────────
// 응답이 사용자에게 고르게·답하게·승인하게 하고 끝나면, 그 부분(물음 + 선택지 + 바로 앞 근거 한두 줄)은 대화 카드에서 접지 않는다
// ("1. A 2. B — 두 가지 중 고르세요" 가 첫 단락 뒤 "더 보기"에 숨어 결정할 내용이 안 보였다).
// 화면 전용 규칙이다 — 복사·저장·폰 문서(markdown.ts · doc.rs)의 구성은 바꾸지 않는다.
// 오탐은 "결정 영역 없음"으로 돌아가 지금처럼 접힌 카드가 되게(안전한 쪽) — 끝맺음 인사·되묻는 척하는 물음·코드·표·인용은 잡지 않는다.

export interface Decision {
  /** 선택형(어느 쪽 · 둘 중 · 고르세요 · A 아니면 B · 물음 뒤 선택지)인가, 답·승인을 묻는 것인가 */
  kind: "choice" | "question";
  /** 결정 영역 앞의 본문 — 지금처럼 첫 단락 + "더 보기". 빈 글이면 응답 전체가 결정 영역 */
  before: string;
  /** 결정 영역(마크다운 그대로) — 접지 않는다 */
  text: string;
  /** 묻는 줄(마크다운 장식을 뗀 것) */
  ask: string;
  /** 물음 앞뒤에 붙은 목록 항목 수(선택지 후보) */
  options: number;
}

const FENCE_LINE = /^\s*(```|~~~)/;
// 목록 항목 — 1. 1) ① (a) a. A) 가) - * + •
const LIST_ITEM = /^\s{0,3}(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|\(?[가나다라마바사아자차카타파하]\)|[-*+•])\s+\S/u;
// 이름표로 시작하는 선택지 — "**A안** — …", "옵션 1: …", "Option B: …"
const LABEL_ITEM = /^\s{0,3}(?:\*\*|__)?(?:(?:옵션|선택지|방안|방법|Option|Choice|Plan)\s?[A-Z0-9가나다라]|[A-Z가나다라]\s?안)(?:\*\*|__)?\s*[:：—–)-]/u;
// 묻는 문장(물음표 없이) — "고르세요 · 골라 주세요 · 선택해 주십시오 · 알려 주세요 · 승인해 주시면 진행하겠습니다 · 결정 부탁드립니다"
const ASK_KO =
  /(?:고르|골라\s?주|선택하|선택해\s?주|정하|정해\s?주|결정하|결정해\s?주|알려\s?주|말씀해\s?주|답해\s?주|지정해\s?주|확인해\s?주|승인해\s?주|지시해\s?주|회신해\s?주)(?:세요|십시오|시겠어요|실래요|시면\s?.{0,30}(?:하겠습니다|합니다|할게요|드리겠습니다|드릴게요))$/u;
const ASK_KO_REQ = /(?:선택|결정|확인|승인|회신|답변|지시|의견|검토|피드백|컨펌)\s?(?:을|를)?\s?(?:부탁드립니다|부탁합니다|부탁드려요|바랍니다)$/u;
const ASK_EN =
  /^(?:please\s+)?(?:choose|pick|select|decide|confirm|approve)\b|\blet me know (?:which|whether|what|how)\b|\bwhich (?:one|option|approach|way) (?:do|would|should)\b|\b(?:your call|up to you)\b/i;
// 끝맺음 인사(조건부) — "더 필요한 게 있으면 말씀해 주세요", "진행하고 싶으시면 알려 주세요", "준비되면 말씀해 주세요",
// "Let me know if you have any questions", "When you're ready, let me know how it went"
const CLOSER_KO =
  /(?:있으면|있다면|있으시면|필요하면|필요하시면|필요하다면|원하면|원하시면|원하신다면|궁금하면|궁금하시면|궁금한\s?점|생기면|생기시면|막히면|어려우면|다르면|틀리면|싶으면|싶으시면|싶다면|싶으시다면|되면|되시면)/u;
const CLOSER_EN =
  /\b(?:if you (?:have|need|want|wish|prefer|'d like|would like|'d prefer|would prefer|'d rather|would rather|run into)|if there(?:'s| is| are)|if anything|feel free|don't hesitate|happy to help|(?:when|once|whenever) (?:you(?:'re| are) )?ready|(?:when|once) (?:it|that|this)(?:'s| is) (?:done|ready))\b/i;
// 답을 바라지 않는 물음 — 혼잣말·되짚는 물음("왜 느렸을까요?")과 형식적인 마무리 물음("더 도와드릴 일이 있을까요?")
const RHETORICAL = /(?:[었았였했됐웠]을까요|일까요|인\s?걸까요|된\s?걸까요|한\s?걸까요)[?？]$|^(?:왜|어째서)\s|^(?:why|what (?:caused|happened|went wrong)|how (?:did|come))\b/iu;
const GENERIC_Q =
  /(?:도와\s?드릴|도움이\s?(?:되|필요)|더\s?필요한|필요한\s?(?:것|게|건|부분|작업)(?:이|은)?\s?(?:있|더)|다른\s?(?:것|건|게)(?:이|은|도)?\s?(?:있|필요)|anything else|something else|any (?:other |further |more )?questions|does (?:that|this) (?:help|make sense)|makes? sense\?)/iu;
// 물음 뒤에 붙어도 되는 한 문장 — "추천은 1번입니다", "(추천: A)"
const TRAILER = /(?:추천|권장|제안|기본값|기본으로|recommend|suggest|default|prefer|i'd go with|i would go with)/i;
// 고르는 물음 — 결정 영역 이름표를 "선택이 필요해요"로
const CHOICE =
  /(?:어느|어떤\s?(?:것|걸|쪽|안|방식|방법|버전)|(?:원하는|좋은|나은|맞는)\s?(?:쪽|것|걸|안|방식)|중\s?(?:에서\s?)?(?:하나|어느|무엇|뭘|고르|골라|선택)|두\s?가지|세\s?가지|둘\s?중|고르|골라|선택|아니면|또는|혹은|,\s?[^,?？]{1,40}까요|[가-힣]지\s?,\s?[^,]{1,40}[가-힣]지\s|할지\s?말지|\bwhich\b|\bchoose\b|\bpick\b|\bprefer\b|\boption\b|\bor\b)/iu;

/** 묻는 줄인지 보기 전에 마크다운 장식을 뗀다 — 인라인 코드는 자리표로(코드 안의 ? 는 물음이 아니다) */
function plainLine(line: string): string {
  return line
    .replace(/`[^`]*`/g, "x")
    .replace(/^\s*#{1,6}\s+/, "")
    .replace(/^\s{0,3}(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|\(?[가나다라마바사아자차카타파하]\)|[-*+•])\s+/u, "")
    .replace(/\*\*|__|~~/g, "")
    .replace(/(^|\s)[*_](\S)/g, "$1$2")
    .replace(/(\S)[*_](?=\s|$|[?？.!])/g, "$1")
    .trim()
    .replace(/[\s)\]」』"'”’]+$/u, "");
}

function askSentence(s: string): boolean {
  const q = s.trim();
  if (!q) return false;
  if (/[?？]$/.test(q)) return !RHETORICAL.test(q) && !GENERIC_Q.test(q);
  const v = q.replace(/[.!。~…]+$/u, "");
  if (CLOSER_KO.test(v) || CLOSER_EN.test(v)) return false;
  return ASK_KO.test(v) || ASK_KO_REQ.test(v) || ASK_EN.test(v);
}

/**
 * 물음표 없는 부탁("알려 주세요"·"정해 주세요")이 묻는 말인가 — 줄의 마지막 문장일 때만.
 * 고르기 낱말이 든 부탁("어느 쪽으로 할지 알려 주세요"·"골라 주세요")만은 뒤에 알림 문장이 붙어도 묻는 말이다
 * ("진행하실 것을 골라 주세요. 조사 결론은 메모리에 남겨 두었습니다." — 실제 기록에서 놓치던 꼴).
 * "결과를 알려 주세요. 그동안 문서를 고쳐 두겠습니다." 처럼 부탁 뒤에 할 일을 잇는 글은 묻는 줄이 아니다.
 */
function imperativeIn(plain: string): boolean {
  const parts = sentences(plain);
  return parts.some((s, i) => !/[?？]$/.test(s.trim()) && (i === parts.length - 1 || CHOICE.test(s)) && askSentence(s));
}

/**
 * 이 줄이 사용자에게 묻는가 — 마지막 문장, 물음 + 추천 한 문장, 또는 물음표 없는 부탁([`imperativeIn`]).
 * 물음표 물음은 끝에 있을 때만 — "왜 느렸을까요? 캐시 때문이었습니다." 처럼 스스로 답하는 글이 흔하다.
 */
function askLine(line: string): string | null {
  const c = plainLine(line);
  if (!c) return null;
  const parts = sentences(c);
  const last = parts[parts.length - 1] ?? "";
  if (askSentence(last)) return c;
  if (parts.length >= 2 && TRAILER.test(last) && !/[?？]/.test(last) && askSentence(parts[parts.length - 2])) return c;
  if (imperativeIn(c)) return c;
  return null;
}

/** 결정 영역 상한 — 넘으면 결정 영역으로 보지 않는다(접힌 카드로 돌아간다) */
const DECISION_MAX_LINES = 80;
const OPTIONS_MAX = 12;

/**
 * 응답 끝의 결정 영역. 없으면 null.
 * - 묻는 줄은 응답 끝에 있어야 한다 — 그 뒤엔 선택지 목록과 추천 한 줄만 올 수 있다(물음 뒤 다른 글이 오면 결정이 아니라 본문의 물음).
 * - 물음 바로 앞의 목록(2~9항목)은 함께 보이고(고르는 물음일 때만 선택지), 그 앞의 짧은 머리말(2줄·240자까지)이나 같은 단락의 앞 1~2줄은 근거로 붙인다.
 * - 고르는 결정(kind choice) = 물음에 고르기 낱말이 있거나 물음 뒤에 선택지가 둘 이상. 물음 앞 목록만으로는 아니다.
 * - 코드 블록·표·인용이 끝이면, 끝맺음 인사·혼잣말 물음이면, 너무 길면 null.
 */
export function decisionOf(response: string | null | undefined): Decision | null {
  const text = (response ?? "").replace(/\r\n?/g, "\n").trim();
  if (!text) return null;
  const lines = text.split("\n");
  type Kind = "blank" | "code" | "item" | "cont" | "quote" | "table" | "text";
  const kind: Kind[] = [];
  let fence = false;
  let inItem = false;
  for (const l of lines) {
    if (FENCE_LINE.test(l)) {
      fence = !fence;
      kind.push("code");
      inItem = false;
    } else if (fence) kind.push("code");
    else if (!l.trim()) kind.push("blank");
    else if (/^\s*>/.test(l)) {
      kind.push("quote");
      inItem = false;
    } else if (/^\s*\|/.test(l)) {
      kind.push("table");
      inItem = false;
    } else if (LIST_ITEM.test(l) || LABEL_ITEM.test(l)) {
      kind.push("item");
      inItem = true;
    } else if (inItem && /^(?: {2,}|\t)/.test(l)) kind.push("cont");
    else {
      kind.push("text");
      inItem = false;
    }
  }

  // 1. 끝에서부터 — 빈 줄 · 목록(물음 뒤 선택지) · 추천 한 줄을 건너 묻는 줄을 찾는다
  let after = 0;
  let trailer: "" | "weak" | "strong" | "info" = "";
  let askAt = -1;
  let ask = "";
  // 묻는 말이 목록 항목 자체인 경우("확인할 것:\n1. 이름을 바꿔도 될까요?\n2. 옛 API 를 지워도 될까요?") — 끝 목록의 묻는 항목
  let itemTop = -1;
  let itemAsk = "";
  let itemAsks = 0;
  let lastItemAsks = false;
  let fromItems = false;
  const itemsAsk = () => trailer === "" && itemTop >= 0 && (lastItemAsks || itemAsks >= 2);
  for (let i = lines.length - 1; i >= 0; i--) {
    const k = kind[i];
    if (k === "blank") continue;
    if (k === "item" || k === "cont") {
      if (k === "item") {
        const a = askLine(lines[i]);
        if (after === 0) lastItemAsks = !!a;
        if (a) {
          itemAsks++;
          if (!itemAsk) itemAsk = a;
        }
        after++;
      }
      itemTop = i;
      if (after > OPTIONS_MAX) return null;
      continue;
    }
    if (k !== "text") {
      if (itemsAsk() && k === "code") break; // 코드 뒤에 묻는 목록이 오는 경우는 목록만
      return null; // 코드·표·인용으로 끝나면 결정 영역으로 보지 않는다
    }
    const a = askLine(lines[i]);
    if (a) {
      askAt = i;
      ask = a;
      break;
    }
    // 맨 끝의 추천 한 줄("추천은 1번입니다." · "(추천: A)") — 물음 뒤에 붙는 꼬리
    const c = plainLine(lines[i]);
    if (!trailer && after === 0 && TRAILER.test(c) && !/[?？]/.test(c) && c.length <= 200) {
      trailer = /^\(?\s*(?:제\s?)?(?:추천|권장|recommend|suggest|my pick)/i.test(c) && c.length <= 80 ? "strong" : "weak";
      continue;
    }
    // 물음표 없는 부탁 바로 뒤의 알림 한 줄 — "골라 주세요.\n조사 결론은 메모리에 남겨 두었습니다."
    if (!trailer && after === 0 && c.length <= 300) {
      let j = i - 1;
      while (j >= 0 && kind[j] === "blank") j--;
      if (j >= 0 && kind[j] === "text" && imperativeIn(plainLine(lines[j]))) {
        trailer = "info";
        continue;
      }
    }
    if (itemsAsk()) break;
    return null;
  }
  if (askAt < 0) {
    if (!itemsAsk()) return null;
    askAt = itemTop;
    ask = itemAsk;
    fromItems = true;
  }
  // 물음 바로 뒤에 선택지 없이 "추천 …" 아닌 글이 오면 본문의 물음(되짚고 답하는 글)으로 본다
  if (trailer === "weak" && after === 0) return null;

  // 2. 물음 바로 앞의 목록(빈 줄 하나까지 건너뜀) — 결정 영역에 함께 보인다. 고르는 물음일 때만 선택지가 된다
  // (앞 목록은 한 일·단계 요약일 때가 많다 — "1. 고쳤다 2. 시험했다 … 커밋할까요?" 는 고르는 결정이 아니다)
  let start = askAt;
  let before = 0;
  let p = askAt - 1;
  while (p >= 0 && kind[p] === "blank") p--;
  if (p >= 0 && askAt - p <= 2 && (kind[p] === "item" || kind[p] === "cont")) {
    let m = p;
    let items = 0;
    while (m >= 0) {
      if (kind[m] === "item") items++;
      else if (kind[m] === "blank" && m > 0 && (kind[m - 1] === "item" || kind[m - 1] === "cont")) {
        // 항목 사이의 빈 줄(느슨한 목록)
      } else if (kind[m] !== "cont") break;
      m--;
    }
    // 목록이 너무 길면(바뀐 파일 40개 + "커밋할까요?") 선택지가 아니라 본문 — 물음 줄만 결정 영역으로
    if (items >= 2 && items <= 9) {
      start = m + 1;
      before = items;
    }
  }

  // 3. 근거 — 같은 단락의 앞 1~2줄, 또는 빈 줄 위의 짧은 머리말(2줄·240자까지)
  let q = start - 1;
  if (q >= 0 && kind[q] === "text") {
    let n = 0;
    let len = 0;
    while (q >= 0 && kind[q] === "text" && n < 2 && len + lines[q].length <= 280) {
      len += lines[q].length;
      n++;
      q--;
    }
    start = q + 1;
  } else if (q >= 0 && kind[q] === "blank") {
    let e = q;
    while (e >= 0 && kind[e] === "blank") e--;
    if (e >= 0 && kind[e] === "text") {
      let s = e;
      while (s - 1 >= 0 && kind[s - 1] === "text") s--;
      const para = lines.slice(s, e + 1).join(" ");
      if (e - s + 1 <= 2 && para.length <= 240) start = s;
    }
  }

  if (lines.length - start > DECISION_MAX_LINES) return null;
  const region = lines.slice(start).join("\n").trim();
  // 고르는 결정 = 물음에 고르기 낱말이 있거나(어느 · 아니면 · which · or …), 물음 뒤에 선택지가 둘 이상 올 때.
  // 물음 앞 목록만으로는 고르는 결정으로 보지 않는다(번호가 붙어 있어도)
  return {
    kind: CHOICE.test(ask) || (!fromItems && after >= 2) ? "choice" : "question",
    before: lines.slice(0, start).join("\n").trim(),
    text: region,
    ask,
    options: before + after,
  };
}

// ── 결정 영역 → 답 카드 ─────────────────────────────────────────────
// 결정 영역(물음 + 선택지)을 카드에서 고르고 쓸 수 있는 질문으로 — 질문 문구·선택지는 원문 발췌만(고쳐 쓰지 않는다).
// 애매하면 원문 그대로 + 입력 한 칸(fallback). 답은 src/prompt.ts 가 글 한 개로 지어 기존 답장 경로로 보낸다.

export interface PromptForm {
  /** choice = 선택지 고르기 · survey = 묻는 항목마다 입력칸 · fallback = 애매해서 원문 + 입력 한 칸 */
  mode: "choice" | "survey" | "fallback";
  questions: { text: string; kind: "single" | "multi" | "text"; options: string[]; placeholder: string | null }[];
}

const MULTI = /(?:여러\s?개|모두\s?(?:고르|골라|선택)|복수|중복\s?선택|하나\s?이상|multiple|all that apply|select all|one or more)/i;
const EXAMPLE = /[(（]\s*(?:예|예시|e\.g\.|ex)\s*[:：.]?\s*([^)）]{1,80})[)）]/i;
/** 줄 끝의 괄호 예시 "(예: 4,800만 원)" — 떼고 보면 묻는 줄인 항목이 있다(괄호가 물음표 뒤에 붙는다) */
const TAIL_PAREN = /\s*[(（][^()（）]{1,80}[)）]\s*$/u;

/** 묻는 항목인가 — 끝의 괄호 예시를 떼고도 본다 */
function askItem(l: string): boolean {
  return askLine(l) !== null || (TAIL_PAREN.test(l) && askLine(l.replace(TAIL_PAREN, "")) !== null);
}

/** 질문 문구와 입력칸 예시 — "(예: …)" 가 있으면 문구에서 떼어 예시로 */
function questionOf(line: string): { text: string; placeholder: string | null } {
  const ex = EXAMPLE.exec(line);
  if (!ex) return { text: clipLabel(excerptLine(line)), placeholder: null };
  return { text: clipLabel(excerptLine(line.replace(ex[0], "").replace(/\s+$/, ""))), placeholder: `예: ${ex[1].trim()}` };
}

/** 카드에 보일 발췌 — 목록 표시·강조 기호만 떼고 글은 그대로(인라인 코드는 백틱만 뗀다 · `plainLine` 처럼 코드를 자리표로 바꾸지 않는다) */
function excerptLine(line: string): string {
  return line
    .replace(/^\s*#{1,6}\s+/, "")
    .replace(/^\s{0,3}(?:\d{1,2}[.)]|[①-⑳❶-❿]|\(?[A-Za-z]\)|[A-Ha-h]\.|\(?[가나다라마바사아자차카타파하]\)|[-*+•])\s+/u, "")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/\*\*|__|~~/g, "")
    .replace(/(^|\s)[*_](\S)/g, "$1$2")
    .replace(/(\S)[*_](?=\s|$|[?？.!])/g, "$1")
    .trim();
}

/** 묻는 줄의 발췌 — 결정 영역에서 그 줄을 찾아 코드까지 그대로(못 찾으면 묻는 줄 그대로) */
function askExcerpt(d: Decision): string {
  const line = d.text.split("\n").find((l) => plainLine(l) === d.ask);
  return line ? excerptLine(line) : d.ask;
}
/** 선택지 라벨·질문 문구 상한(Rust `prompt::OPTION_MAX` 와 같게 — 넘으면 자른다) */
const LABEL_MAX = 300;
const SURVEY_MAX = 12;

function clipLabel(s: string): string {
  const cs = [...s];
  return cs.length <= LABEL_MAX ? s : cs.slice(0, LABEL_MAX - 1).join("") + "…";
}

/** 결정 영역 → 답 카드의 질문들. 결정 영역이 없으면 null(지금처럼 답장 입력창만) */
export function promptOf(d: Decision | null): PromptForm | null {
  if (!d) return null;
  const items: string[] = [];
  let fence = false;
  for (const l of d.text.split("\n")) {
    if (FENCE_LINE.test(l)) {
      fence = !fence;
      continue;
    }
    if (!fence && (LIST_ITEM.test(l) || LABEL_ITEM.test(l))) items.push(l);
  }
  const asks = items.filter(askItem);
  const fallback: PromptForm = { mode: "fallback", questions: [{ text: clipLabel(askExcerpt(d)), kind: "text", options: [], placeholder: null }] };
  // 묻는 항목이 둘 이상 — 항목마다 입력칸(설문)
  if (asks.length >= 2) {
    if (asks.length > SURVEY_MAX) return fallback;
    return {
      mode: "survey",
      questions: asks.map((l) => ({ ...questionOf(l), kind: "text" as const, options: [] })),
    };
  }
  // 고르는 물음 + 선택지 2~9개 — 하나 고르기(물음에 "여러 개"가 있으면 여러 개)
  if (d.kind === "choice") {
    const opts = items.filter((l) => !askItem(l)).map((l) => clipLabel(excerptLine(l))).filter(Boolean);
    if (opts.length >= 2 && opts.length <= 9 && new Set(opts).size === opts.length) {
      return { mode: "choice", questions: [{ text: clipLabel(askExcerpt(d)), kind: MULTI.test(d.ask) ? "multi" : "single", options: opts, placeholder: null }] };
    }
  }
  // 목록 없이 묻는 줄 하나 — 그 물음에 입력칸 하나(설문 한 칸)
  if (!items.length) return { mode: "survey", questions: [{ ...questionOf(d.text.split("\n").find((l) => plainLine(l) === d.ask) ?? d.ask), kind: "text", options: [] }] };
  // 목록은 있는데 선택지로도 묻는 항목으로도 못 읽었다 — 원문을 보고 직접 쓴다
  return fallback;
}

/** 대화 카드에서 결정 영역을 펼쳐 둘 요청 — 끝났거나(답이 다 나온 뒤) 세션이 답을 기다릴 때만. 작업 중 글은 아직 바뀐다 */
export function decisionFor(t: Pick<Turn, "status" | "response_text">): Decision | null {
  if (t.status !== "done" && t.status !== "waiting" && t.status !== "background") return null;
  return decisionOf(t.response_text);
}

/** 결정 영역의 이름표 — 확정 신호(질문 도구·승인 대기)가 있으면 그 이름을, 아니면 고르는 물음인지로 */
export function decisionLabel(d: Decision, a: Attention | null): string {
  if (a?.sure) return a.label;
  return d.kind === "choice" ? "선택이 필요해요" : "답이 필요해요";
}

/**
 * 대화 말풍선의 결과 칸 — 결정 영역이 있으면 그 앞 본문만 접고(첫 단락 + "더 보기") 결정 영역은 늘 전부 보인다.
 * 결정 영역이 없으면 지금 규칙(`resultView`) 그대로.
 */
export function chatResultView(
  body: string,
  d: Decision | null,
  o: { open: boolean; overflow: boolean },
): { text: string; clamp: boolean; toggle: boolean; decision: string | null } {
  if (!d) return { ...resultView(body, o), decision: null };
  if (!d.before) return { text: "", clamp: false, toggle: false, decision: d.text };
  return { ...resultView(d.before, o), decision: d.text };
}

/** 많이 쓴 도구 상위 k 종 */
export function topTools(tools: [string, number][], k = 3): [string, number][] {
  return [...tools].sort((a, b) => b[1] - a[1]).slice(0, k);
}

export interface ProcessCounts {
  toolCalls: number;
  /** [이름, 횟수] — 상세가 있을 때만(목록에서는 모른다) */
  tools?: [string, number][];
  files: number;
  subagents: number;
  errors: number;
}

/** 과정 요약 한 줄 — "도구 12회(Bash 5, Read 4, Edit 2) · 파일 3 · 서브에이전트 1 · 오류 1" */
export function processSummary(c: ProcessCounts, name: (n: string) => string = (n) => n): string {
  const parts: string[] = [];
  if (c.toolCalls > 0) {
    const top = c.tools?.length ? topTools(c.tools).map(([n, k]) => `${name(n)} ${k}`).join(", ") : "";
    parts.push(`도구 ${c.toolCalls}회${top ? `(${top})` : ""}`);
  }
  if (c.files > 0) parts.push(`파일 ${c.files}`);
  if (c.subagents > 0) parts.push(`서브에이전트 ${c.subagents}`);
  if (c.errors > 0) parts.push(`오류 ${c.errors}`);
  return parts.length ? parts.join(" · ") : "도구 없이 답함";
}

export type ProcessItem =
  | { kind: "tools"; at: string | null; name: string | null; count: number; texts: string[] }
  | { kind: Exclude<Step["kind"], "tool">; at: string | null; name: string | null; text: string };

/**
 * 과정 칸의 시간순 목록. 같은 도구가 이어지면 한 묶음, 응답·이해 칸과 같은 글 단계는 뺀다(중복 노출 방지).
 */
export function processItems(steps: Step[], response?: string | null, understanding?: string | null): ProcessItem[] {
  const skip = new Set([(response ?? "").trim(), (understanding ?? "").trim()].filter(Boolean));
  const out: ProcessItem[] = [];
  for (const s of steps) {
    if (s.kind === "tool") {
      const last = out[out.length - 1];
      if (last && last.kind === "tools" && last.name === s.name) {
        last.count++;
        if (s.text) last.texts.push(s.text);
      } else {
        out.push({ kind: "tools", at: s.at, name: s.name, count: 1, texts: s.text ? [s.text] : [] });
      }
      continue;
    }
    const text = (s.text ?? "").trim();
    if (s.kind === "text" && skip.has(text)) continue;
    out.push({ kind: s.kind, at: s.at, name: s.name, text });
  }
  return out;
}

/** 서브에이전트 한 줄 — "general-purpose · 설명 · 3분 12초 · 백그라운드" */
export function subagentLine(a: SubRow, dur: (ms: number) => string): string {
  const took = a.duration_ms != null ? dur(a.duration_ms) : a.ended_at ? "—" : "진행 중";
  return [a.agent_type ?? "-", (a.description ?? "").replace(/\s*\n+\s*/g, " ").trim() || "-", took, a.background ? "백그라운드" : ""]
    .filter(Boolean)
    .join(" · ");
}

type CostTurn = Pick<
  Turn,
  "model" | "effort" | "input_tokens" | "output_tokens" | "cache_read" | "cache_create_5m" | "cache_create_1h" | "active_ms" | "tool_calls"
>;

/**
 * 비용 칸 한 줄. 캐시는 입력과 합치지 않고 따로(합치면 입력이 수십 배로 부푼다). 달러는 넣지 않는다.
 * 각 조각은 [이름, 값] — 화면은 조각마다 칸을, 문서는 " · " 로 잇는다.
 */
export function costParts(
  t: CostTurn,
  f: { model: (m: string | null) => string; tokens: (n: number) => string; duration: (ms: number) => string },
): string[] {
  const out: string[] = [];
  if (t.model) out.push(`${f.model(t.model)}${t.effort ? ` · effort ${t.effort}` : ""}`);
  if (t.input_tokens || t.output_tokens) out.push(`입력 ${f.tokens(t.input_tokens)} / 출력 ${f.tokens(t.output_tokens)}`);
  const write = (t.cache_create_5m ?? 0) + (t.cache_create_1h ?? 0);
  if (t.cache_read || write) out.push(`캐시 읽기 ${f.tokens(t.cache_read)} · 쓰기 ${f.tokens(write)}`);
  if (t.active_ms != null && t.active_ms > 0) out.push(`작업 ${f.duration(t.active_ms)}`);
  if (t.tool_calls > 0) out.push(`도구 ${t.tool_calls}회`);
  return out;
}
