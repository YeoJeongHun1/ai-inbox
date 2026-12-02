/**
 * 명령 팔레트(⌘K) 거르기 — 순수 함수(DOM·React 없음).
 *
 * - 대상: 명령 · 세션(이름 · 프로젝트·브랜치 · 최근 글 미리보기) · 설정 항목(`settingsIndex` 를 읽기만 해서 넘겨받는다).
 * - 질의를 공백으로 나눈 낱말이 **모두** 맞아야 한다(AND · 부분 일치 · 대소문자 무시 · NFC 로 맞춘다 — macOS 경로 이름은 NFD 로 온다).
 * - 띄어쓰기를 뺀 글에서도 찾는다("새작업" → "새 작업").
 * - 한글 초성: 낱말의 자음 낱자(ㄱ~ㅎ)는 그 초성으로 시작하는 글자와도 맞는다("ㅅㅈ" → "설정", "설ㅈ" → "설정").
 *   입력기가 받침으로 붙들고 있는 마지막 글자도 다음 글자의 초성으로 본다("셋" → "세션" 을 치는 중). 초성은 짧은 칸(제목·부제)에만 쓴다 —
 *   긴 본문 미리보기에 쓰면 거의 모든 글이 맞는다.
 * - 본문 미리보기는 낮은 점수로만 맞고, 맞은 자리 둘레를 조각으로 잘라 보인다. 전체 본문 검색은 사이드바 찾기(⌘F, DB 전체)로 넘긴다.
 *
 * 준비(`preparePalette`)는 목록이 바뀔 때 한 번, 거르기(`searchPalette`)는 글자마다 — 400세션 기준 측정은 `tests/palette.test.ts`.
 */

export type PaletteKind = "command" | "session" | "setting" | "body";

export interface PaletteItem {
  /** 고유 키(`c:new-task` · `s:<세션 id>` · `set:<설정 id>`) */
  key: string;
  kind: PaletteKind;
  title: string;
  /** 둘째 줄(프로젝트·브랜치 · 설정 범주) — 찾기 대상 */
  sub?: string;
  /** 낮은 점수로만 찾는 본문(최근 글 미리보기 · 설정 설명) */
  extra?: string;
  /** 화면에 안 보이는 동의어 */
  keywords?: readonly string[];
  /** 오른쪽 단축키 배지 */
  keys?: string;
  /** 실행할 때 넘길 값(본문 찾기 줄의 질의) — 찾기 대상 아님 */
  arg?: string;
}

export interface Seg {
  text: string;
  hit: boolean;
}

export interface PaletteHit {
  item: PaletteItem;
  score: number;
  title: Seg[];
  sub: Seg[];
  /** 제목·부제에는 없고 본문에만 맞은 낱말이 있을 때 그 자리 둘레 조각 */
  snippet: Seg[] | null;
  /** 동의어로만 맞은 낱말의 그 동의어 */
  via: string[];
}

export interface PaletteGroup {
  kind: PaletteKind;
  hits: PaletteHit[];
  /** 자르기 전 개수 */
  total: number;
}

export interface PaletteResult {
  groups: PaletteGroup[];
  /** 맞은 항목 수(묶음별로 자르기 전 · 본문 찾기 줄 제외) */
  total: number;
  /** 화면 순서대로 편 목록(↑↓·Enter) */
  flat: PaletteHit[];
}

// ── 한글 ──────────────────────────────────────────────────────────────────

const S_BASE = 0xac00;
const S_LAST = 0xd7a3;
const CHO = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
const JONG = ["", "ㄱ", "ㄲ", "ㄳ", "ㄴ", "ㄵ", "ㄶ", "ㄷ", "ㄹ", "ㄺ", "ㄻ", "ㄼ", "ㄽ", "ㄾ", "ㄿ", "ㅀ", "ㅁ", "ㅂ", "ㅄ", "ㅅ", "ㅆ", "ㅇ", "ㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ"];
/** 겹받침 → (남는 받침, 다음 글자 초성) */
const SPLIT: Record<string, [string, string]> = {
  ㄳ: ["ㄱ", "ㅅ"], ㄵ: ["ㄴ", "ㅈ"], ㄶ: ["ㄴ", "ㅎ"], ㄺ: ["ㄹ", "ㄱ"], ㄻ: ["ㄹ", "ㅁ"], ㄼ: ["ㄹ", "ㅂ"],
  ㄽ: ["ㄹ", "ㅅ"], ㄾ: ["ㄹ", "ㅌ"], ㄿ: ["ㄹ", "ㅍ"], ㅀ: ["ㄹ", "ㅎ"], ㅄ: ["ㅂ", "ㅅ"],
};

export function isCho(ch: string): boolean {
  return ch.length === 1 && CHO.includes(ch);
}

/** 글자마다 초성으로 바꾼 글(한글 음절이 아닌 글자는 그대로 · 길이가 같다) */
export function choseong(s: string): string {
  let out = "";
  for (const ch of s) {
    const c = ch.charCodeAt(0);
    out += c >= S_BASE && c <= S_LAST && ch.length === 1 ? CHO[Math.floor((c - S_BASE) / 588)] : ch;
  }
  return out;
}

/**
 * 입력기가 마지막 글자를 받침으로 붙들고 있을 때의 다른 읽기 — "셋" → "세ㅅ", "닭" → "달ㄱ".
 * 받침 없는 글자·한글이 아닌 끝이면 빈 배열.
 */
export function trailingAlternatives(token: string): string[] {
  if (!token) return [];
  const last = token[token.length - 1];
  const c = last.charCodeAt(0);
  if (c < S_BASE || c > S_LAST) return [];
  const jong = (c - S_BASE) % 28;
  if (jong === 0) return [];
  const j = JONG[jong];
  const head = token.slice(0, -1);
  if (SPLIT[j]) {
    const [keep, next] = SPLIT[j];
    return [head + String.fromCharCode(c - jong + JONG.indexOf(keep)) + next];
  }
  if (!isCho(j)) return [];
  return [head + String.fromCharCode(c - jong) + j];
}

// ── 준비 ──────────────────────────────────────────────────────────────────

interface Field {
  /** NFC 로 맞춘 화면 글 */
  text: string;
  /** 소문자(길이가 text 와 같을 때만 강조) */
  low: string;
  cho: string;
  /** 띄어쓰기를 뺀 low 와 그 글자의 원래 자리 */
  sq: string;
  sqCho: string;
  sqMap: number[];
  /** 낱말이 시작하는 자리(앞 글자가 공백·구분 기호) */
  starts: Set<number>;
}

export interface PreparedItem {
  item: PaletteItem;
  title: Field;
  sub: Field | null;
  extra: Field | null;
  keywords: string[];
}

function field(raw: string): Field {
  const text = raw.normalize("NFC");
  const low = text.toLowerCase();
  const cho = choseong(low);
  let sq = "";
  let sqCho = "";
  const sqMap: number[] = [];
  const starts = new Set<number>([0]);
  for (let i = 0; i < low.length; i++) {
    const ch = low[i];
    if (/\s/.test(ch)) {
      starts.add(i + 1);
      continue;
    }
    if (/[·/\\\-_.:()[\]]/.test(ch)) starts.add(i + 1);
    sq += ch;
    sqCho += cho[i];
    sqMap.push(i);
  }
  return { text, low, cho, sq, sqCho, sqMap, starts };
}

export function prepareItem(item: PaletteItem): PreparedItem {
  return {
    item,
    title: field(item.title),
    sub: item.sub ? field(item.sub) : null,
    extra: item.extra ? field(item.extra) : null,
    keywords: (item.keywords ?? []).map((k) => k.normalize("NFC").toLowerCase()),
  };
}

export function preparePalette(items: readonly PaletteItem[]): PreparedItem[] {
  return items.map(prepareItem);
}

// ── 맞추기 ────────────────────────────────────────────────────────────────

/** 질의 → 낱말(NFC·소문자·중복 제거) */
export function tokenize(query: string): string[] {
  const out: string[] = [];
  for (const t of query.normalize("NFC").toLowerCase().split(/\s+/)) if (t && !out.includes(t)) out.push(t);
  return out;
}

function hasJamo(t: string): boolean {
  for (const ch of t) if (isCho(ch)) return true;
  return false;
}

/** hay 의 from 이후에서 t 가 맞는 첫 자리(낱자는 그 초성 글자와도 맞는다) */
function findIn(hay: string, cho: string, t: string, jamo: boolean, useCho: boolean, from = 0): number {
  if (!jamo || !useCho) return hay.indexOf(t, from);
  const m = t.length;
  outer: for (let i = from; i + m <= hay.length; i++) {
    for (let k = 0; k < m; k++) {
      const q = t[k];
      if (hay[i + k] === q) continue;
      if (isCho(q) && cho[i + k] === q) continue;
      continue outer;
    }
    return i;
  }
  return -1;
}

/** 한 칸에서 낱말이 맞은 자리들(원래 글 기준 [시작, 끝)) — 없으면 빈 배열. all=false 면 첫 자리만 */
function rangesIn(f: Field, variants: readonly string[], useCho: boolean, all: boolean): [number, number][] {
  const out: [number, number][] = [];
  for (const t of variants) {
    const jamo = hasJamo(t);
    let i = findIn(f.low, f.cho, t, jamo, useCho);
    while (i !== -1) {
      out.push([i, i + t.length]);
      if (!all) return out;
      i = findIn(f.low, f.cho, t, jamo, useCho, i + t.length);
    }
    if (out.length) return out;
    // 띄어쓰기를 뺀 글에서
    let j = findIn(f.sq, f.sqCho, t, jamo, useCho);
    while (j !== -1) {
      out.push([f.sqMap[j], f.sqMap[j + t.length - 1] + 1]);
      if (!all) return out;
      j = findIn(f.sq, f.sqCho, t, jamo, useCho, j + t.length);
    }
    if (out.length) return out;
  }
  return out;
}

function variantsOf(t: string): string[] {
  return [t, ...trailingAlternatives(t)];
}

function segments(f: Field, ranges: [number, number][]): Seg[] {
  const text = f.text;
  if (!text) return [];
  // 소문자로 바꾸며 길이가 바뀐 글(드묾)은 자리가 어긋나므로 강조하지 않는다
  if (!ranges.length || f.low.length !== text.length) return [{ text, hit: false }];
  const sorted = [...ranges].sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const r of sorted) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([r[0], r[1]]);
  }
  const out: Seg[] = [];
  let at = 0;
  for (const [s, e] of merged) {
    if (s > at) out.push({ text: text.slice(at, s), hit: false });
    out.push({ text: text.slice(s, e), hit: true });
    at = e;
  }
  if (at < text.length) out.push({ text: text.slice(at), hit: false });
  return out;
}

/** 본문 조각 — 첫 맞은 자리 앞 `before` 글자부터 `width` 글자 */
function snippetOf(f: Field, ranges: [number, number][], before = 24, width = 90): Seg[] {
  const first = Math.min(...ranges.map((r) => r[0]));
  const s = Math.max(0, first - before);
  const e = Math.min(f.text.length, s + width);
  const inside = ranges.filter((r) => r[0] >= s && r[1] <= e).map(([a, b]): [number, number] => [a - s, b - s]);
  const sliced: Field = { ...f, text: f.text.slice(s, e), low: f.low.slice(s, e) };
  const segs = segments(sliced, inside);
  if (s > 0) segs.unshift({ text: "…", hit: false });
  if (e < f.text.length) segs.push({ text: "…", hit: false });
  return segs;
}

/** 점수 — 제목 맨 앞 10 · 제목 낱말 머리 8 · 제목 안 6(초성으로만 맞으면 5) · 부제 3 · 동의어 2.5 · 본문 1 */
export function matchItem(p: PreparedItem, tokens: readonly string[]): PaletteHit | null {
  if (!tokens.length) return null;
  let score = 0;
  const tR: [number, number][] = [];
  const sR: [number, number][] = [];
  const xR: [number, number][] = [];
  const via: string[] = [];
  let onlyExtra = false;
  for (const t of tokens) {
    const vs = variantsOf(t);
    const inTitle = rangesIn(p.title, vs, true, true);
    if (inTitle.length) {
      const first = inTitle[0][0];
      score += first === 0 ? 10 : p.title.starts.has(first) ? 8 : hasJamo(t) ? 5 : 6;
      tR.push(...inTitle);
      continue;
    }
    const inSub = p.sub ? rangesIn(p.sub, vs, true, true) : [];
    if (inSub.length) {
      score += 3;
      sR.push(...inSub);
      continue;
    }
    const kw = p.keywords.filter((k) => vs.some((v) => k.includes(v)));
    if (kw.length) {
      score += 2.5;
      for (const k of kw) if (!via.includes(k)) via.push(k);
      continue;
    }
    const inExtra = p.extra ? rangesIn(p.extra, vs, false, true) : [];
    if (inExtra.length) {
      score += 1;
      xR.push(...inExtra);
      onlyExtra = true;
      continue;
    }
    return null;
  }
  return {
    item: p.item,
    score,
    title: segments(p.title, tR),
    sub: p.sub ? segments(p.sub, sR) : [],
    snippet: onlyExtra && p.extra ? snippetOf(p.extra, xR) : null,
    via,
  };
}

/** 묶음 순서(점수가 같을 때) */
export const KIND_ORDER: PaletteKind[] = ["command", "session", "setting"];
/** 묶음마다 보이는 최대 줄 수(개수 표시는 자르기 전 전체) */
export const GROUP_CAP: Record<PaletteKind, number> = { command: 40, session: 40, setting: 30, body: 1 };
/** 빈 질의일 때 보이는 최근 세션 수 */
export const RECENT_SESSIONS = 6;

function plain(p: PreparedItem): PaletteHit {
  return { item: p.item, score: 0, title: segments(p.title, []), sub: p.sub ? segments(p.sub, []) : [], snippet: null, via: [] };
}

/**
 * 거르기 — 묶음은 가장 잘 맞은 항목 점수가 높은 묶음부터(같으면 명령 → 세션 → 설정), 묶음 안은 점수 높은 순(같으면 준 순서 = 세션은 목록 차례).
 * 빈 질의: 최근 세션 몇 개와 명령 전부. 질의가 있으면 맨 끝에 "본문까지 찾기" 줄을 붙인다(개수에는 넣지 않는다).
 */
export function searchPalette(prepared: readonly PreparedItem[], query: string, bodyRow?: (q: string) => PaletteItem): PaletteResult {
  const tokens = tokenize(query);
  const byKind = new Map<PaletteKind, { h: PaletteHit; i: number }[]>();
  if (!tokens.length) {
    let recent = 0;
    prepared.forEach((p, i) => {
      if (p.item.kind === "setting" || p.item.kind === "body") return;
      if (p.item.kind === "session" && recent++ >= RECENT_SESSIONS) return;
      const list = byKind.get(p.item.kind) ?? [];
      list.push({ h: plain(p), i });
      byKind.set(p.item.kind, list);
    });
  } else {
    prepared.forEach((p, i) => {
      if (p.item.kind === "body") return;
      const h = matchItem(p, tokens);
      if (!h) return;
      const list = byKind.get(p.item.kind) ?? [];
      list.push({ h, i });
      byKind.set(p.item.kind, list);
    });
  }
  const groups: PaletteGroup[] = [...byKind.entries()].map(([kind, list]) => {
    const sorted = list.sort((a, b) => b.h.score - a.h.score || a.i - b.i).map((x) => x.h);
    return { kind, hits: sorted.slice(0, GROUP_CAP[kind]), total: sorted.length };
  });
  const rank = (k: PaletteKind) => KIND_ORDER.indexOf(k);
  if (tokens.length) groups.sort((a, b) => b.hits[0].score - a.hits[0].score || rank(a.kind) - rank(b.kind));
  else groups.sort((a, b) => rank(a.kind) - rank(b.kind));
  const total = groups.reduce((n, g) => n + g.total, 0);
  if (tokens.length && bodyRow) {
    const b = prepareItem(bodyRow(query.trim()));
    groups.push({ kind: "body", hits: [plain(b)], total: 1 });
  }
  return { groups, total, flat: groups.flatMap((g) => g.hits) };
}

/** ↑↓ — 끝에서 반대 끝으로 돈다 */
export function stepActive(active: number, len: number, dir: -1 | 1): number {
  if (len <= 0) return 0;
  return (((active + dir) % len) + len) % len;
}

/** 입력기 조합 중의 Enter(한글 마지막 글자 확정용) — 실행하지 않는다 */
export function composingEnter(e: { key: string; isComposing?: boolean; keyCode?: number }): boolean {
  return e.key === "Enter" && (e.isComposing === true || e.keyCode === 229);
}

/** 팔레트 Esc 듣기가 보는 keydown 모양(시험은 가짜를 넘긴다) */
export interface PaletteEscKey {
  key: string;
  isComposing?: boolean;
  keyCode?: number;
  defaultPrevented?: boolean;
  target?: unknown;
  preventDefault(): void;
  stopPropagation(): void;
}

/**
 * 입력칸 밖에서 난 Esc 로 팔레트를 닫을까 — 안내 줄을 누르거나 Tab 으로 입력칸 초점이 빠져도 Esc 로 닫히게.
 * 입력칸에서 난 키는 입력칸 처리기(onKeyDown)가 지금처럼 받는다(같은 Esc 로 두 번 닫지 않고, 조합 중 Esc 동작도 그쪽 그대로).
 * 입력기가 조합 중이라고 말하는 키(`isComposing`·229)·조합 중으로 추정될 때·이미 다른 곳이 처리한 키(`defaultPrevented`)는 닫지 않는다.
 */
export function paletteEscCloses(e: Pick<PaletteEscKey, "key" | "isComposing" | "keyCode" | "defaultPrevented">, fromInput: boolean, composing: boolean): boolean {
  if (e.key !== "Escape" || fromInput || composing || e.defaultPrevented) return false;
  return !(e.isComposing === true || e.keyCode === 229);
}

/** keydown 을 걸고 뗄 수 있는 곳(`document` · 시험은 가짜) */
export interface KeydownTarget {
  addEventListener(type: "keydown", fn: (e: PaletteEscKey) => void): void;
  removeEventListener(type: "keydown", fn: (e: PaletteEscKey) => void): void;
}

/**
 * 팔레트가 열린 동안 Esc 를 받는다 — 건 것을 떼는 함수를 돌려준다(열릴 때 걸고 닫힐 때 뗀다 · 닫힌 동안 Esc 는 아무 일도 안 한다).
 * `document` 의 거품 단계에 건다: 입력칸 처리기(React 뿌리)보다 뒤, 창 전체(window) 듣기보다 앞이다.
 * 창 전체 포착 단계에서 Esc 를 먹는 겹창(변경 보기 diff)이 먼저 받아 전파를 끊으면 여기까지 오지 않는다.
 * 닫을 때는 전파를 끊는다 — 입력칸 처리기와 같게, 창 전체에 건 뒤쪽 처리기(문서 패널 등)가 같은 Esc 를 또 받지 않게.
 */
export function listenPaletteEsc(doc: KeydownTarget, o: { isInput: (t: unknown) => boolean; composing: () => boolean; onClose: () => void }): () => void {
  const onKey = (e: PaletteEscKey) => {
    if (!paletteEscCloses(e, o.isInput(e.target), o.composing())) return;
    e.preventDefault();
    e.stopPropagation();
    o.onClose();
  };
  doc.addEventListener("keydown", onKey);
  return () => doc.removeEventListener("keydown", onKey);
}
