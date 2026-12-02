// 응답 구조 — 응답 글을 결과 · 원인 · 과정으로 나누고 각 요약을 뽑는 규칙(모델 없이, 이 PC 안에서).
// 대화 카드·문서 패널(TurnCard)과 복사·저장 문서(markdown.ts)가 쓰고, Rust 판(src-tauri/src/digest.rs)이 폰 문서·목록·알림에 같은 답을 낸다.
// 🚨 규칙을 바꾸면 둘을 같이 바꾸고, 공용 시험값 `src-tauri/tests/fixtures/digest_vectors.json` 에 사례를 더한다.
//
// - 원문(`response_text`)이 정본이다. 여기서 나온 것은 파생이고, 나누기는 블록을 옮길 뿐 글을 바꾸지 않는다(구조 소제목 줄만 뺀다).
// - 응답이 이미 소제목(결과·원인·과정·요약 …)으로 나뉘어 있을 때만 나눈다. 확신이 없으면 나누지 않는다 — 결과 칸에 응답 전체.
// - 원인 칸은 응답이 원인을 밝혔을 때만 생긴다(빈 칸을 만들지 않는다).
// 이 파일은 런타임 import 가 없어야 한다(`node --test tests/` 가 타입만 지우고 그대로 읽는다).

export type PartKind = "result" | "cause" | "process";

export interface Part {
  /** 한두 문장 요약(마크다운 장식을 뗀 글). 요약할 글이 없으면 "" */
  summary: string;
  /** 상세 — 마크다운 그대로(원문의 블록) */
  detail: string;
  /** 요약이 상세 전체와 같다(짧은 글) — 상세를 따로 그리지 않는다 */
  whole: boolean;
}

export interface Structure {
  /** 소제목으로 나눴나 — false 면 결과 = 응답 전체, 원인·과정 없음 */
  sectioned: boolean;
  result: Part;
  cause: Part | null;
  process: Part | null;
}

/** 요약 한 칸의 상한 — 두 문장 · 300자(첫 문장이 더 길면 300자에서 자른다) */
export const SUMMARY_MAX = 300;
export const SUMMARY_SENTENCES = 2;

/** 구조 소제목 이름(소문자·장식 뗀 꼴) — 이 밖의 소제목은 결과 쪽에 그대로 남는다 */
export const LABELS: Record<PartKind, string[]> = {
  result: [
    "결과", "결론", "요약", "결과 요약", "최종 결과", "처리 결과", "작업 결과", "한 줄 요약", "한줄 요약", "핵심", "핵심 요약", "요지", "답", "답변",
    "tl;dr", "tldr", "summary", "result", "results", "outcome", "conclusion", "bottom line", "answer", "status",
  ],
  cause: [
    "원인", "근본 원인", "원인 분석", "원인 요약", "문제 원인", "오류 원인", "실패 원인", "장애 원인", "버그 원인", "진단",
    "root cause", "root causes", "cause", "causes", "diagnosis", "what went wrong", "why it failed", "why it happened",
  ],
  process: [
    "과정", "처리 과정", "진행 과정", "작업 과정", "조사 과정", "확인 과정", "수행 과정", "해결 과정", "과정 요약", "진행 경과", "경과", "단계", "작업 단계", "작업 순서",
    "process", "steps", "steps taken", "what i did", "approach", "investigation", "timeline", "how i fixed it", "how i did it",
  ],
};

const FENCE = /^[ \t]*(`{3,}|~{3,})/;
const FENCE_CLOSE = /^[ \t]*(`{3,}|~{3,})[ \t]*$/;
const ATX = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const BOLD_ONLY = [/^\s{0,3}\*\*(.+?)\*\*\s*[:：]?\s*$/, /^\s{0,3}__(.+?)__\s*[:：]?\s*$/];
// "**원인**: 내용" · "**원인:** 내용" · "**원인** — 내용"
const BOLD_LABEL = [/^\s{0,3}\*\*([^*]+?)\*\*\s*[:：—–-]\s*(\S.*)$/, /^\s{0,3}\*\*([^*]+?)[:：]\*\*\s*(\S.*)$/];
// "원인: 내용" · "Root cause: 내용" — 목록·인용·표·숫자로 시작하는 줄은 아니다
const PLAIN_LABEL = /^\s{0,3}([^\s#*_>|`+•\-\d][^:：]{0,30}?)\s*[:：]\s*(.*)$/u;
const ITEM = /^\s*(?:[-*+•]|\d{1,2}[.)]|[①-⑳])\s+(.*)$/u;
const HR = /^\s{0,3}(?:-{3,}|\*{3,}|_{3,})\s*$/;
const KV = /^[^:：\s][^:：]{0,19}[:：]\s*\S+(?:\s+\S+){0,2}$/u;
const QUOTE = /^[ \t]*(?:>[ \t]*)+/;
/** 긴급·경고 문장 — Rust `digest::urgent` 와 같은 식 */
const URGENT =
  /즉시|반드시|긴급|⚠|🚨|주의 ?[:：!]|주의(?:하|해야|가 필요|사항)|경고 ?[:：!]|경고합니다|위험(?:합니다|해요|이 있|할 수)|지금 (?:바로|당장)|않으면[^.!?。？！]*(?:멈|중단|손실|삭제|지워|실패|장애|망가|깨지|위험)|(?:^|[^a-z])(?:must|immediately|urgent|urgently|asap)(?:[^a-z]|$)|(?:^|[^a-z])(?:warning|caution|important|danger) ?[:：!]/iu;

/** 입력 정리 — 줄바꿈은 `\n` 으로, BOM(U+FEFF)은 어디에 있든 뗀다(JS 는 trim·\s 가 BOM 을 공백으로 보고 Rust 는 아니다). Rust `norm_input` 과 같다 */
export function normInput(s: string): string {
  return s.replace(/\r\n?/g, "\n").replace(/﻿/g, "");
}

/** 코드 울타리 상태 — 여는 줄과 같은 글자로 같거나 더 긴, 뒤에 글이 없는 줄만 닫는다(CommonMark · `~~~` 안의 ``` 가 닫던 것). Rust `Fence` 와 같다 */
export class Fence {
  private open: [string, number] | null = null;
  /** 한 줄 진행 — 이 줄이 울타리 줄이거나 울타리 안이면 true */
  step(l: string): boolean {
    if (this.open) {
      const c = FENCE_CLOSE.exec(l);
      if (c && c[1][0] === this.open[0] && c[1].length >= this.open[1]) this.open = null;
      return true;
    }
    const o = FENCE.exec(l);
    if (o) {
      this.open = [o[1][0], o[1].length];
      return true;
    }
    return false;
  }
}

const indented = (l: string) => /^[ \t]/.test(l);

/** 소제목 이름 정리 — 장식·번호·이모지·끝 괄호·끝 콜론을 떼고 소문자로 */
export function normLabel(raw: string): string {
  return raw
    .replace(/\*\*|__|`/g, "")
    .trim()
    .replace(/^(?:\d{1,2}[.)]|[①-⑳])\s*/u, "")
    .replace(/^[^\p{L}\p{N}]+/u, "")
    .replace(/\s*[(（][^)）]*[)）]\s*$/u, "")
    .replace(/[\s:：.。]+$/u, "")
    .replace(/\s+/g, " ")
    .toLowerCase();
}

export function kindOf(label: string): PartKind | null {
  const n = normLabel(label);
  if (!n) return null;
  for (const k of ["result", "cause", "process"] as PartKind[]) if (LABELS[k].includes(n)) return k;
  return null;
}

/** "이름표: 내용" 한 줄 → [이름표, 내용] (굵은 이름표 먼저) */
function labelLine(line: string): [string, string] | null {
  for (const r of BOLD_LABEL) {
    const m = r.exec(line);
    if (m) return [m[1], m[2]];
  }
  const m = PLAIN_LABEL.exec(line);
  return m ? [m[1], m[2]] : null;
}

export interface Head {
  /** 1~6 = # 제목 · 7 = 굵은 줄·이름표 줄 · 8 = 이름표 목록 항목 */
  level: number;
  kind: PartKind | null;
  /** # 제목 줄의 이름표 뒤 내용("## 원인: 캐시 키 충돌") */
  rest: string;
  /** 이름표 목록 항목이 장식 없는 낱말뿐("- 원인") — 들여 쓴 다음 줄이 이어질 때만 소제목이다 */
  bare?: boolean;
}

/**
 * 소제목 줄인가 — # 제목·굵은 글만 있는 줄은 이름을 몰라도 경계다. 이름표 줄·이름표 목록 항목은 구조 이름일 때만.
 * 이름표는 그 줄에 이름표만 있고 본문이 다음 줄들에 이어질 때만 소제목이다 — `단계: 빌드`·`- Status: draft`·`답: …` 처럼
 * 콜론 뒤에 값이 붙은 "키: 값" 줄은 본문이다. # 제목 줄은 제목이라 그대로. Rust `head_of` 와 같다
 */
export function headOf(line: string): Head | null {
  const m = ATX.exec(line);
  if (m) {
    const text = m[2];
    const k = kindOf(text);
    if (k) return { level: m[1].length, kind: k, rest: "" };
    const lab = labelLine(text);
    const lk = lab ? kindOf(lab[0]) : null;
    if (lab && lk) return { level: m[1].length, kind: lk, rest: lab[1] };
    return { level: m[1].length, kind: null, rest: "" };
  }
  for (const r of BOLD_ONLY) {
    const b = r.exec(line);
    if (b && Array.from(b[1]).length <= 40) return { level: 7, kind: kindOf(b[1]), rest: "" };
  }
  const lab = labelLine(line);
  const lk = lab && !lab[1].trim() ? kindOf(lab[0]) : null;
  if (lk) return { level: 7, kind: lk, rest: "" };
  const it = ITEM.exec(line);
  if (it) {
    const body = it[1];
    for (const r of BOLD_ONLY) {
      const b = r.exec(body);
      const bk = b ? kindOf(b[1]) : null;
      if (b && bk) return { level: 8, kind: bk, rest: "" };
    }
    const il = labelLine(body);
    const ik = il && !il[1].trim() ? kindOf(il[0]) : null;
    if (ik) return { level: 8, kind: ik, rest: "" };
    const pk = kindOf(body);
    if (pk) return { level: 8, kind: pk, rest: "", bare: true };
  }
  return null;
}

interface Section {
  kind: PartKind | "other";
  /** 칸에 들어갈 줄(결과 이름의 소제목 줄은 결과 쪽에 그대로 남는다) */
  lines: string[];
  /** 결과 이름 칸의 요약 재료 — 이름표를 뗀 내용 */
  src?: string[];
}

const blank = (s: string) => !s.trim();

/** 칸 글 — 앞뒤 빈 줄을 떼고 잇는다 */
function joinSections(secs: Section[]): string {
  return secs
    .map((s) => s.lines.join("\n").replace(/^(?:[ \t]*\n)+/, "").trimEnd())
    .filter((s) => s.trim())
    .join("\n\n");
}

/** 소제목·코드·표가 아닌 내용 줄이 있나 */
function hasContent(md: string): boolean {
  let fence = false;
  for (const l of md.split("\n")) {
    if (FENCE.test(l)) {
      fence = !fence;
      return true;
    }
    if (fence || blank(l)) continue;
    if (ATX.test(l) || BOLD_ONLY.some((r) => r.test(l)) || HR.test(l)) continue;
    return true;
  }
  return false;
}

/** 문장 나누기 — 마침표·물음표·느낌표 뒤 공백(Rust `doc::sentences` 와 같다) */
export function sentencesOf(s: string): string[] {
  return s
    .split(/\n+|(?<=[.!?。？！])\s+/u)
    .map((x) => x.trim())
    .filter(Boolean);
}

/** 요약용 한 줄 — 목록 표식·링크·강조·인라인 코드 표식을 뗀다 */
export function plainOf(line: string): string {
  return line
    .replace(/^\s*(?:\d{1,2}[.)]|[①-⑳]|[-*+•])\s+/u, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\*\*|__|~~|`/g, "")
    .trim();
}

function clipChars(s: string, max: number): string {
  const a = Array.from(s);
  return a.length > max ? a.slice(0, max).join("") + "…" : s;
}

/**
 * 한두 문장 요약 — 첫 단락(소제목·코드·표·인용은 건너뜀, 콜론으로 끝나는 짧은 머리말이면 다음 단락까지)에서 문장 둘·300자까지.
 * 목록 항목은 문장 수에 세지 않고 300자 안에서 " · " 로 잇는다(목록으로 시작하는 응답·"세 가지입니다:" 뒤 목록).
 * `all` = 요약이 글 전체다(단락 하나·잘리지 않음·코드 등 없음).
 */
export function summarize(md: string): { text: string; all: boolean } {
  const lines = normInput(md).split("\n");
  const fs = new Fence();
  let skipped = false;
  const blocks: string[][] = [];
  let cur: string[] = [];
  const flush = () => {
    if (cur.length) blocks.push(cur);
    cur = [];
  };
  for (const l of lines) {
    if (fs.step(l)) {
      skipped = true;
      flush();
      continue;
    }
    if (blank(l)) {
      flush();
      continue;
    }
    if (ATX.test(l) || BOLD_ONLY.some((r) => r.test(l)) || HR.test(l) || /^\s*\|/.test(l) || /^\s*>/.test(l)) {
      skipped = true;
      flush();
      continue;
    }
    cur.push(l);
  }
  flush();
  // [문장, 목록 항목인가]
  const toks: [string, boolean][] = [];
  let used = 0;
  for (const b of blocks) {
    const before = toks.length;
    for (const l of b) {
      const item = ITEM.test(l);
      for (const s of sentencesOf(plainOf(l))) toks.push([s, item]);
    }
    used++;
    const joined = toks.slice(before).map((x) => x[0]).join(" ");
    if (!(/[:：]$/u.test(joined) && Array.from(joined).length <= 120)) break;
  }
  let out = "";
  let len = 0;
  let prose = 0;
  let taken = 0;
  let clipped = false;
  let prevItem = false;
  for (const [s, item] of toks) {
    const n = Array.from(s).length;
    if (!taken) {
      if (n > SUMMARY_MAX) {
        out = clipChars(s, SUMMARY_MAX);
        clipped = true;
        taken = 1;
        break;
      }
      out = s;
      len = n;
      taken = 1;
      prose = item ? 0 : 1;
      prevItem = item;
      continue;
    }
    const sep = item && prevItem ? " · " : " ";
    const add = Array.from(sep).length + n;
    if ((!item && prose >= SUMMARY_SENTENCES) || len + add > SUMMARY_MAX) break;
    out += sep + s;
    len += add;
    taken++;
    if (!item) prose++;
    prevItem = item;
  }
  const all = !skipped && !clipped && used === blocks.length && taken === toks.length && taken > 0;
  return { text: out, all };
}

function part(detail: string): Part {
  const s = summarize(detail);
  return { summary: s.text, detail, whole: s.all };
}

/** 요약이 의미 없는 꼴인가 — 문장 끝 부호 없이 단어 하나(12자 이하)뿐이거나, " · " 로 이은 조각이 모두 짧은 "키: 값". Rust `weak` 와 같다 */
function weak(s: string): boolean {
  const t = s.trim();
  if (!t || /[.!?。？！]$/u.test(t)) return false;
  const pieces = t.split(" · ").map((p) => p.trim());
  const oneWord = (p: string) => p.split(/\s+/).filter(Boolean).length <= 1 && Array.from(p).length <= 12;
  return (pieces.length === 1 && oneWord(pieces[0])) || pieces.every((p) => KV.test(p));
}

/** 단락(빈 줄로 나뉜 덩어리 — 울타리 안은 나누지 않는다)마다 그 뒤 글을 요약해 보고 의미 있는 첫 요약(앞 30단락까지) */
function firstMeaningful(md: string): string | null {
  const lines = md.split("\n");
  const starts: number[] = [];
  const fs = new Fence();
  let gap = true;
  lines.forEach((l, i) => {
    const code = fs.step(l);
    if (!code && blank(l)) {
      gap = true;
      return;
    }
    if (gap) starts.push(i);
    gap = false;
  });
  for (const s of starts.slice(0, 30)) {
    const t = summarize(lines.slice(s).join("\n")).text;
    if (t && !weak(t)) return t;
  }
  return null;
}

/** 긴급·경고 문장인가 — Rust `digest::urgent` 와 같다 */
export function urgent(s: string): boolean {
  return URGENT.test(s);
}

/** 응답 어디서든(원인·과정 칸 포함 — 코드·표·제목 줄은 빼고, 인용 안은 본다) 처음 나오는 긴급·경고 문장(200자까지) */
function urgentOf(md: string): string | null {
  const fs = new Fence();
  for (const l of md.split("\n")) {
    if (fs.step(l) || blank(l) || ATX.test(l) || HR.test(l) || l.trimStart().startsWith("|")) continue;
    const s = sentencesOf(plainOf(l.replace(QUOTE, ""))).find((x) => urgent(x));
    if (s) return clipChars(s, 200);
  }
  return null;
}

/** 요약에 긴급 문장을 올린다 — 요약 첫 문장 + 그 문장(300자까지) */
function withUrgent(summary: string, u: string): string {
  const first = sentencesOf(summary)[0];
  return first ? clipChars(`${first} ${u}`, SUMMARY_MAX) : u;
}

// ── 모델이 만든 글 ──────────────────────────────────────────────────────────────

/** 모델이 만든 글 → 서식 없는 한 줄(그림·링크는 글자만, HTML 꼬리표는 뗀다). Rust `plain_model` 과 같다 */
export function plainModel(s: string): string {
  return s
    .replace(/﻿/g, "")
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/<[^>]*>/g, "")
    .split(/\s+/)
    .filter(Boolean)
    .join(" ");
}

/** 문서(복사·저장·폰 — 마크다운)에 넣는 모델 글 — 서식 글자를 escape 하고 맨 주소의 자동 링크를 끊는다. Rust `model_text_md` 와 같다 */
export function modelTextMd(s: string): string {
  return plainModel(s)
    .replace(/[\\`*_[\]<>~|]/g, (c) => `\\${c}`)
    .replace(/:\/\//g, "\\://")
    .replace(/www\./g, "www\\.");
}

/**
 * 응답 → 결과 · 원인 · 과정. 소제목(# 제목 · 굵은 줄 · "이름표: 내용" 줄 · "- **이름표**: 내용" 항목)의 이름이 원인·과정이면 그 칸으로 옮기고
 * (그 소제목 줄은 뺀다), 결과 이름의 소제목·이름을 모르는 소제목·첫 소제목 앞 글은 결과 쪽에 원래 순서·원래 글 그대로 남긴다.
 * 구조 소제목 아래의 더 깊은 소제목은 그 칸을 이어 간다. 이름표 목록 항목은 그 항목(이어지는 줄까지)만 옮긴다.
 * 원인·과정이 하나도 없거나 결과 쪽에 내용이 남지 않으면 나누지 않는다(결과 = 응답 전체).
 * 결과 요약은 결과 이름의 칸(결과·요약·결론·TL;DR …)이 있으면 그 첫 칸에서, 없으면 결과 쪽 글의 첫 단락에서.
 */
export function structureOf(response: string | null | undefined): Structure {
  const text = normInput(response ?? "").trim();
  if (!text) return { sectioned: false, result: { summary: "", detail: "", whole: false }, cause: null, process: null };
  const lines = text.split("\n");
  const secs: Section[] = [];
  let cur: Section = { kind: "other", lines: [] };
  let anchor: { kind: PartKind; level: number } | null = null;
  const fs = new Fence();
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    if (fs.step(l)) {
      cur.lines.push(l);
      cur.src?.push(l);
      continue;
    }
    const h = headOf(l);
    if (!h) {
      cur.lines.push(l);
      cur.src?.push(l);
      continue;
    }
    if (h.level === 8) {
      // 이름표 목록 항목 — 그 항목(이어지는 줄까지)만 그 칸으로, 다음 줄부터는 앞 칸으로 돌아간다.
      // 장식 없는 낱말 항목("- 원인")은 들여 쓴 줄이 이어질 때만
      const raw = [l];
      const body: string[] = [];
      let j = i + 1;
      while (
        j < lines.length &&
        !blank(lines[j]) &&
        !ITEM.test(lines[j]) &&
        !FENCE.test(lines[j]) &&
        !headOf(lines[j]) &&
        (!h.bare || indented(lines[j]))
      ) {
        raw.push(lines[j]);
        body.push(lines[j].replace(/^\s+/, ""));
        j++;
      }
      if (!body.length) {
        // 본문 없는 이름표 항목(`2. 진단` · `- 원인`)은 소제목이 아니라 그냥 목록 줄이다 — 원래 줄 그대로(줄이 사라지던 것)
        cur.lines.push(l);
        cur.src?.push(l);
        continue;
      }
      const item: Section = h.kind === "result" ? { kind: "result", lines: raw, src: body } : { kind: h.kind!, lines: body };
      secs.push(cur, item);
      cur = { kind: cur.kind, lines: [], src: cur.src ? [] : undefined };
      i = j - 1;
      continue;
    }
    secs.push(cur);
    if (h.kind === "result") {
      // 결과 이름의 제목 줄은 뺀다(문서의 "결과" 칸과 겹친다) — "결과: 내용"처럼 내용이 붙은 이름표 줄은 원래 글 그대로
      anchor = { kind: h.kind, level: h.level };
      const keep = h.level === 7 && !!h.rest;
      cur = { kind: "result", lines: keep ? [l] : h.rest ? [h.rest] : [], src: h.rest ? [h.rest] : [] };
    } else if (h.kind) {
      anchor = { kind: h.kind, level: h.level };
      cur = { kind: h.kind, lines: h.rest ? [h.rest] : [] };
    } else if (anchor && h.level > anchor.level) {
      cur = { kind: anchor.kind, lines: [l], src: anchor.kind === "result" ? [l] : undefined };
    } else {
      anchor = null;
      cur = { kind: "other", lines: [l] };
    }
  }
  secs.push(cur);

  const causeText = joinSections(secs.filter((s) => s.kind === "cause"));
  const processText = joinSections(secs.filter((s) => s.kind === "process"));
  const resultText = joinSections(secs.filter((s) => s.kind === "other" || s.kind === "result"));
  const sectioned = !!(causeText || processText) && hasContent(resultText);
  const detail = sectioned ? resultText : text;
  // 결과 요약의 재료 — 결과 이름의 첫 칸(이름표를 뗀 내용)
  const named = secs.find((s) => s.kind === "result" && (s.src ?? []).some((l) => !blank(l)));
  const sum = summarize(named ? joinSections([{ kind: "result", lines: named.src ?? [] }]) : detail);
  let summary = sum.text;
  let changed = false;
  // 요약 후보가 단어 하나·짧은 "키: 값" 뿐이면 결과 쪽 글의 첫 의미 문장으로
  if (weak(summary)) {
    const fb = firstMeaningful(detail);
    if (fb && fb !== summary) {
      summary = fb;
      changed = true;
    }
  }
  // 긴급·경고 문장이 요약 밖(원인·과정 칸 포함)에 있으면 요약에 올린다 — 카드·목록·알림에서 묻히지 않게
  const u = urgentOf(text);
  if (u && !summary.includes(u)) {
    summary = withUrgent(summary, u);
    changed = true;
  }
  // 짧은 결과(단락 하나) = 요약이 곧 결과 — 결과 칸에 그대로 그리고 상세를 따로 두지 않는다
  const whole = !changed && (named ? summarize(detail).all : sum.all);
  return {
    sectioned,
    result: { summary, detail, whole },
    cause: sectioned && causeText ? part(causeText) : null,
    process: sectioned && processText ? part(processText) : null,
  };
}

// ── 화면·문서가 보일 꼴 — 규칙 구조 + 모델 요약(있으면) ─────────────────────────────

/** 가벼운 모델이 만든 요약(설정에서 켰을 때만 — src-tauri/src/digest.rs). 빈 글 = 그 칸 없음 */
export interface ModelDigest {
  model: string;
  result: string;
  cause: string;
  process: string;
  ask: string;
}

export interface Summary {
  text: string;
  /** rule = 이 규칙 · model = 가벼운 모델 · agent = Claude Code 가 남긴 요약(away_summary) */
  by: "rule" | "model" | "agent";
  model?: string;
}

export interface ResponseView {
  /** 결과 요약. 요약할 글이 없으면 null */
  summary: Summary | null;
  /** 나누지 않은 짧은 응답(요약 = 응답 전체) — 결과 칸에 응답을 그대로 그리고 결과 상세가 없다 */
  whole: boolean;
  /** 결과 상세(마크다운). 없으면 ""(짧아서 요약이 곧 결과일 때도) */
  detail: string;
  cause: { summary: Summary; detail: string } | null;
  /** 응답 글에 적힌 과정(도구 기록은 따로) */
  process: { summary: Summary; detail: string } | null;
  sectioned: boolean;
}

type ViewTurn = { response_text: string | null; summary?: string | null; digest?: ModelDigest | null };

/**
 * 결과 · 원인 · 과정을 어떻게 보일지. 요약은 모델 요약 → Claude Code 요약(away_summary) → 규칙 순.
 * 원인·과정은 응답이 그 칸을 밝혔을 때만(규칙이 나눴거나 모델이 찾았을 때) — 모델만 찾았으면 요약만 있고 상세는 결과 쪽 원문에 있다.
 */
export function responseView(t: ViewTurn): ResponseView {
  const st = structureOf(t.response_text);
  const d = t.digest ?? null;
  const by = (text: string): Summary => ({ text, by: "model", model: d?.model });
  const agent = (t.summary ?? "").trim();
  // 응답을 그대로 그리는 것은 나누지 않은 짧은 응답뿐 — 나눈 응답의 짧은 결과 칸은 요약으로(상세 없음)
  const whole = !st.sectioned && st.result.whole && !d?.result;
  let summary: Summary | null = null;
  if (!whole) {
    if (d?.result) summary = by(d.result);
    else if (agent) summary = { text: agent, by: "agent" };
    else if (st.result.summary) summary = { text: st.result.summary, by: "rule" };
  }
  // 규칙 요약이 결과 칸과 글자까지 같으면 결과 상세를 따로 두지 않는다(목록·코드 표시가 있으면 원문 꼴을 상세에 남긴다)
  const detail = whole || (summary?.by === "rule" && st.result.detail.trim() === summary.text) ? "" : st.result.detail;
  const piece = (p: Part | null, m: string | undefined) => {
    // 상세가 요약과 글자까지 같을 때만 생략 — 목록 번호·코드 표시 같은 원문 꼴은 상세에 남는다
    if (p) return { summary: m ? by(m) : ({ text: p.summary, by: "rule" } as Summary), detail: !m && p.detail.trim() === p.summary ? "" : p.detail };
    return m ? { summary: by(m), detail: "" } : null;
  };
  return {
    summary,
    whole,
    detail,
    cause: piece(st.cause, d?.cause || undefined),
    process: piece(st.process, d?.process || undefined),
    sectioned: st.sectioned,
  };
}

/** 결과 상세에서 끝의 결정 영역(물음 + 선택지 — 따로 크게 보인다)을 뺀 글. 결정 영역이 끝에 없으면 그대로 */
export function withoutTail(detail: string, tail: string | null | undefined): string {
  const d = detail.trimEnd();
  const t = (tail ?? "").trim();
  if (!t || !d.endsWith(t)) return d;
  return d.slice(0, d.length - t.length).trimEnd();
}

/** 요약 출처 이름표 — 규칙 요약은 붙이지 않는다 */
export function summaryBy(s: Summary, modelName: (m: string | null) => string = (m) => m ?? ""): string | null {
  if (s.by === "model") return `모델 요약 · ${modelName(s.model ?? null)}`;
  if (s.by === "agent") return "Claude Code 요약";
  return null;
}
