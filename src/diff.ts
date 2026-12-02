/**
 * 요청별 변경 보기(읽기 전용) — 순수 함수(DOM·React 없음).
 *
 * Rust `turn_edits` 가 대화 기록에서 다시 읽어 준 편집 도구 입력(Edit · MultiEdit · Write · NotebookEdit · Codex apply_patch)을
 * 파일별 diff 로 바꾼다. **기록 기준**이다 — 셸 명령으로 바꾼 파일은 없고, Edit 은 바꾼 조각만 있어 줄 번호는 조각 안 번호다.
 * Write 는 덮어쓰기 전 내용이 기록에 없어 전부 더한 줄로 보인다. 값의 시크릿 가림은 Rust 에서 이미 했다(`text::redact`).
 */

export interface EditOp {
  tool: string;
  path: string;
  old: string | null;
  new: string | null;
  patch: string | null;
  replace_all: boolean;
  at: string | null;
}

export interface TurnEdits {
  agent: string;
  ops: EditOp[];
  missing: string | null;
  clipped: boolean;
  cwd: string | null;
}

export type LineKind = "ctx" | "add" | "del";

export interface DiffLine {
  kind: LineKind;
  text: string;
  /** 바꾸기 전 줄 번호(조각·헝크 안) */
  a: number | null;
  /** 바꾼 뒤 줄 번호 */
  b: number | null;
}

export interface Hunk {
  /** 헝크 머리(도구 · 몇 번째 · 덧붙임) */
  head: string;
  lines: DiffLine[];
}

export type FileKind = "edit" | "write" | "add" | "delete" | "move";

export interface FileDiff {
  path: string;
  /** apply_patch 의 옮긴 곳 */
  moveTo: string | null;
  kind: FileKind;
  tools: string[];
  hunks: Hunk[];
  added: number;
  removed: number;
}

/** 줄 나누기 — 끝의 줄바꿈 하나는 빈 줄로 세지 않는다. 빈 글은 줄 0개 */
export function splitLines(s: string): string[] {
  if (!s) return [];
  const t = s.replace(/\r\n/g, "\n");
  const lines = t.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/** LCS 표를 만들 최대 칸 수(넘치면 공통 앞뒤만 빼고 나머지는 지운 줄 → 더한 줄로) */
export const LCS_MAX_CELLS = 4_000_000;

/** 두 글의 줄 diff — 공통 앞·뒤를 먼저 떼고, 가운데만 LCS. 줄 번호는 1부터 */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = splitLines(before);
  const b = splitLines(after);
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const out: DiffLine[] = [];
  for (let i = 0; i < pre; i++) out.push({ kind: "ctx", text: a[i], a: i + 1, b: i + 1 });
  const am = a.slice(pre, a.length - suf);
  const bm = b.slice(pre, b.length - suf);
  const n = am.length;
  const m = bm.length;
  if (n && m && n * m <= LCS_MAX_CELLS) {
    // dp[i][j] = am[i..] 과 bm[j..] 의 LCS 길이(한 줄 배열로)
    const w = m + 1;
    const dp = new Uint32Array((n + 1) * w);
    for (let i = n - 1; i >= 0; i--) {
      for (let j = m - 1; j >= 0; j--) {
        dp[i * w + j] = am[i] === bm[j] ? dp[(i + 1) * w + j + 1] + 1 : Math.max(dp[(i + 1) * w + j], dp[i * w + j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && am[i] === bm[j]) {
        out.push({ kind: "ctx", text: am[i], a: pre + i + 1, b: pre + j + 1 });
        i++;
        j++;
      } else if (j < m && (i >= n || dp[i * w + j + 1] >= dp[(i + 1) * w + j])) {
        out.push({ kind: "add", text: bm[j], a: null, b: pre + j + 1 });
        j++;
      } else {
        out.push({ kind: "del", text: am[i], a: pre + i + 1, b: null });
        i++;
      }
    }
    // 같은 자리의 지운 줄을 더한 줄보다 앞에(읽기 쉽게) — 바뀐 덩어리마다 del 먼저
    reorderBlocks(out, pre);
  } else {
    am.forEach((t, k) => out.push({ kind: "del", text: t, a: pre + k + 1, b: null }));
    bm.forEach((t, k) => out.push({ kind: "add", text: t, a: null, b: pre + k + 1 }));
  }
  for (let k = 0; k < suf; k++) out.push({ kind: "ctx", text: a[a.length - suf + k], a: a.length - suf + k + 1, b: b.length - suf + k + 1 });
  return out;
}

function reorderBlocks(lines: DiffLine[], from: number) {
  let i = from;
  while (i < lines.length) {
    if (lines[i].kind === "ctx") {
      i++;
      continue;
    }
    let j = i;
    while (j < lines.length && lines[j].kind !== "ctx") j++;
    const block = lines.slice(i, j);
    const sorted = [...block.filter((l) => l.kind === "del"), ...block.filter((l) => l.kind === "add")];
    lines.splice(i, j - i, ...sorted);
    i = j;
  }
}

// ── Codex apply_patch ──────────────────────────────────────────────────────

export interface PatchFile {
  path: string;
  kind: FileKind;
  moveTo: string | null;
  hunks: Hunk[];
}

const P_ADD = "*** Add File: ";
const P_UPD = "*** Update File: ";
const P_DEL = "*** Delete File: ";
const P_MOVE = "*** Move to: ";

/** apply_patch 글 → 파일별 헝크. 헝크 안 줄 번호는 헝크 안에서 센다(원래 파일 줄 번호는 패치에 없다) */
export function parsePatch(text: string): PatchFile[] {
  const out: PatchFile[] = [];
  let cur: PatchFile | null = null;
  let hunk: Hunk | null = null;
  let a = 0;
  let b = 0;
  const newHunk = (head: string) => {
    hunk = { head, lines: [] };
    cur!.hunks.push(hunk);
    a = 0;
    b = 0;
  };
  for (const raw of splitLines(text)) {
    const line = raw;
    if (line.startsWith("*** Begin Patch") || line.startsWith("*** End Patch") || line.startsWith("*** End of File")) continue;
    const start = ([[P_ADD, "add"], [P_UPD, "edit"], [P_DEL, "delete"]] as const).find(([p]) => line.startsWith(p));
    if (start) {
      cur = { path: line.slice(start[0].length).trim(), kind: start[1], moveTo: null, hunks: [] };
      out.push(cur);
      hunk = null;
      continue;
    }
    if (!cur) continue;
    if (line.startsWith(P_MOVE)) {
      cur.moveTo = line.slice(P_MOVE.length).trim();
      cur.kind = "move";
      continue;
    }
    if (line.startsWith("@@")) {
      newHunk(line.slice(2).trim());
      continue;
    }
    if (!hunk) newHunk("");
    const h = hunk!;
    const c = line[0];
    if (c === "+") h.lines.push({ kind: "add", text: line.slice(1), a: null, b: ++b });
    else if (c === "-") h.lines.push({ kind: "del", text: line.slice(1), a: ++a, b: null });
    else h.lines.push({ kind: "ctx", text: c === " " ? line.slice(1) : line, a: ++a, b: ++b });
  }
  return out;
}

// ── 파일별로 모으기 ────────────────────────────────────────────────────────

function count(lines: DiffLine[]): [number, number] {
  let add = 0;
  let del = 0;
  for (const l of lines) {
    if (l.kind === "add") add++;
    else if (l.kind === "del") del++;
  }
  return [add, del];
}

/** 편집 기록 → 파일별 diff(처음 나온 차례). 같은 파일의 편집은 한 파일 아래 헝크로 쌓인다 */
export function buildFileDiffs(ops: readonly EditOp[]): FileDiff[] {
  const files = new Map<string, FileDiff>();
  const get = (path: string, kind: FileKind): FileDiff => {
    let f = files.get(path);
    if (!f) {
      f = { path, moveTo: null, kind, tools: [], hunks: [], added: 0, removed: 0 };
      files.set(path, f);
    }
    return f;
  };
  const push = (f: FileDiff, tool: string, h: Hunk) => {
    if (!f.tools.includes(tool)) f.tools.push(tool);
    f.hunks.push(h);
    const [add, del] = count(h.lines);
    f.added += add;
    f.removed += del;
  };
  for (const op of ops) {
    if (op.tool === "apply_patch") {
      for (const pf of parsePatch(op.patch ?? "")) {
        const f = get(pf.path || op.path || "(경로 없음)", pf.kind);
        if (pf.moveTo) f.moveTo = pf.moveTo;
        if (pf.kind !== "edit") f.kind = pf.kind;
        if (!pf.hunks.length) push(f, "apply_patch", { head: pf.kind === "delete" ? "파일 지움" : "", lines: [] });
        for (const h of pf.hunks) push(f, "apply_patch", h);
      }
      continue;
    }
    const path = op.path || "(경로 없음)";
    if (op.tool === "Write" || op.tool === "NotebookEdit") {
      const f = get(path, "write");
      const n = f.hunks.length + 1;
      const head = op.tool === "Write" ? `Write #${n} — 쓴 내용 전체(덮어쓰기 전 내용은 기록에 없음)` : `NotebookEdit #${n} — 새 셀 내용`;
      push(f, op.tool, { head, lines: lineDiff("", op.new ?? "") });
      continue;
    }
    const f = get(path, "edit");
    const n = f.hunks.length + 1;
    push(f, op.tool, { head: `${op.tool} #${n}${op.replace_all ? " — 모두 바꾸기" : ""}`, lines: lineDiff(op.old ?? "", op.new ?? "") });
  }
  return [...files.values()];
}

export interface DiffTotals {
  files: number;
  added: number;
  removed: number;
}

export function totals(files: readonly FileDiff[]): DiffTotals {
  return { files: files.length, added: files.reduce((s, f) => s + f.added, 0), removed: files.reduce((s, f) => s + f.removed, 0) };
}

// ── 나란히 보기 ────────────────────────────────────────────────────────────

export interface SplitRow {
  left: DiffLine | null;
  right: DiffLine | null;
}

/** 통합 줄 → 나란히 줄. 바뀐 덩어리에서 지운 줄과 더한 줄을 차례로 짝 짓는다(새 파일은 왼쪽이 빈다) */
export function splitRows(lines: readonly DiffLine[]): SplitRow[] {
  const out: SplitRow[] = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    if (l.kind === "ctx") {
      out.push({ left: l, right: l });
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind !== "ctx") {
      (lines[i].kind === "del" ? dels : adds).push(lines[i]);
      i++;
    }
    for (let k = 0; k < Math.max(dels.length, adds.length); k++) out.push({ left: dels[k] ?? null, right: adds[k] ?? null });
  }
  return out;
}

// ── 접기 ──────────────────────────────────────────────────────────────────

/** 이보다 줄이 많은 파일은 접힌 채로 연다(머리만 보인다) */
export const FOLD_FILE_LINES = 400;
/** 펼친 파일의 헝크가 이보다 길면 앞부분만 그리고 [나머지 N줄] */
export const HUNK_PREVIEW_LINES = 300;

export function fileLines(f: FileDiff): number {
  return f.hunks.reduce((s, h) => s + h.lines.length, 0);
}

/** 처음에 접어 둘 파일인가 — 파일이 여럿이고 그 파일이 크면 */
export function startsFolded(f: FileDiff, fileCount: number): boolean {
  return fileCount > 1 && fileLines(f) > FOLD_FILE_LINES;
}

/** 헝크의 처음 그릴 줄 — 모두 펼치기 전 */
export function visibleLines(h: Hunk, expanded: boolean): { lines: DiffLine[]; hidden: number } {
  if (expanded || h.lines.length <= HUNK_PREVIEW_LINES) return { lines: h.lines, hidden: 0 };
  return { lines: h.lines.slice(0, HUNK_PREVIEW_LINES), hidden: h.lines.length - HUNK_PREVIEW_LINES };
}

/** 나란히 보기에서 칸 하나의 최소 폭(px) — 더 좁으면 줄이 한 낱말씩 접혀 읽을 수 없다 */
export const SPLIT_MIN_COL = 300;
/** 실제로 그릴 보기 — 나란히를 골랐어도 diff 칸이 두 칸을 못 담으면 통합(고른 값은 그대로 두고 폭이 늘면 돌아간다) */
export function shownMode<M extends "unified" | "split">(mode: M, mainWidth: number | null): M | "unified" {
  if (mode !== "split" || mainWidth == null || mainWidth <= 0) return mode;
  return mainWidth / 2 < SPLIT_MIN_COL ? "unified" : mode;
}

export const DIFF_TEXT = {
  title: "이 요청의 변경",
  button: "변경 보기",
  basis: "기록 기준 — 대화 기록에 남은 편집 도구(Edit · MultiEdit · Write · apply_patch)만 보입니다. 셸 명령으로 바꾼 파일은 빠지고, Edit 은 바꾼 조각만 있어 줄 번호는 조각 안 번호입니다.",
  unified: "통합",
  split: "나란히",
  loading: "기록을 읽는 중…",
  none: "이 요청의 기록에 편집 도구가 없습니다 — 셸 명령으로 바꿨다면 여기에 보이지 않습니다.",
  clipped: "너무 커서 일부를 잘랐습니다.",
  more: (n: number) => `나머지 ${n}줄 보기`,
  fold: (n: number) => `${n}줄 — 펼치기`,
  sum: (t: DiffTotals) => `파일 ${t.files}개 · +${t.added} −${t.removed}`,
  moved: (to: string) => `→ ${to}`,
  close: "닫기",
  splitNarrow: `창이 좁아 통합으로 보입니다 — 나란히는 diff 칸이 칸당 ${SPLIT_MIN_COL}px 이상일 때 보입니다(창을 넓히면 돌아갑니다).`,
};
