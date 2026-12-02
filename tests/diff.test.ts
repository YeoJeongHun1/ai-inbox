// 요청별 변경 보기 — diff 파서 표본 벡터(tests/fixtures/diff-vectors.jsonl) · 나란히 · 접기 · 큰 diff
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  buildFileDiffs,
  fileLines,
  FOLD_FILE_LINES,
  HUNK_PREVIEW_LINES,
  LCS_MAX_CELLS,
  lineDiff,
  parsePatch,
  splitLines,
  splitRows,
  startsFolded,
  totals,
  visibleLines,
  type DiffLine,
  type EditOp,
} from "../src/diff.ts";

const show = (l: DiffLine) => (l.kind === "add" ? "+" : l.kind === "del" ? "-" : " ") + l.text;

interface Vec {
  note: string;
  ops: EditOp[];
  files: { path: string; kind: string; added: number; removed: number; lines?: string[]; hunks?: number; heads?: string[]; moveTo?: string }[];
}
const VECTORS: Vec[] = readFileSync(new URL("./fixtures/diff-vectors.jsonl", import.meta.url), "utf8")
  .split("\n")
  .filter((l) => l.trim())
  .map((l) => JSON.parse(l));

for (const v of VECTORS) {
  test(`벡터: ${v.note}`, () => {
    const files = buildFileDiffs(v.ops);
    assert.deepEqual(
      files.map((f) => f.path),
      v.files.map((f) => f.path),
      "파일 차례·경로",
    );
    v.files.forEach((want, i) => {
      const f = files[i];
      assert.equal(f.kind, want.kind, `${f.path} 종류`);
      assert.equal(f.added, want.added, `${f.path} 더한 줄`);
      assert.equal(f.removed, want.removed, `${f.path} 지운 줄`);
      if (want.lines) assert.deepEqual(f.hunks.flatMap((h) => h.lines.map(show)), want.lines);
      if (want.hunks !== undefined) assert.equal(f.hunks.length, want.hunks);
      if (want.heads) assert.deepEqual(f.hunks.map((h) => h.head), want.heads);
      if (want.moveTo) assert.equal(f.moveTo, want.moveTo);
    });
  });
}

test("줄 나누기 — 끝 줄바꿈 하나는 빈 줄이 아니다", () => {
  assert.deepEqual(splitLines(""), []);
  assert.deepEqual(splitLines("a"), ["a"]);
  assert.deepEqual(splitLines("a\n"), ["a"]);
  assert.deepEqual(splitLines("a\n\n"), ["a", ""]);
  assert.deepEqual(splitLines("a\r\nb"), ["a", "b"]);
});

test("줄 번호 — 바꾸기 전은 a, 뒤는 b", () => {
  const d = lineDiff("x\ny\nz", "x\nY\nz");
  assert.deepEqual(
    d.map((l) => [l.kind, l.a, l.b]),
    [
      ["ctx", 1, 1],
      ["del", 2, null],
      ["add", null, 2],
      ["ctx", 3, 3],
    ],
  );
});

test("LCS 상한을 넘으면 공통 앞뒤만 떼고 지운 줄 → 더한 줄", () => {
  const n = Math.ceil(Math.sqrt(LCS_MAX_CELLS)) + 10;
  const a = Array.from({ length: n }, (_, i) => `a${i}`).join("\n");
  const b = Array.from({ length: n }, (_, i) => `b${i}`).join("\n");
  const d = lineDiff(`top\n${a}\nend`, `top\n${b}\nend`);
  assert.equal(d[0].kind, "ctx");
  assert.equal(d[d.length - 1].kind, "ctx");
  assert.equal(d.filter((l) => l.kind === "del").length, n);
  assert.equal(d.filter((l) => l.kind === "add").length, n);
});

test("나란히 — 바뀐 덩어리는 지운 줄·더한 줄을 짝 짓고, 새 파일은 왼쪽이 빈다", () => {
  const rows = splitRows(lineDiff("a\nb\nc", "a\nB\nB2\nc"));
  assert.deepEqual(
    rows.map((r) => [r.left?.text ?? null, r.right?.text ?? null]),
    [
      ["a", "a"],
      ["b", "B"],
      [null, "B2"],
      ["c", "c"],
    ],
  );
  const fresh = splitRows(lineDiff("", "x\ny"));
  assert.ok(fresh.every((r) => r.left === null && r.right?.kind === "add"));
});

test("apply_patch — 헝크 없는 줄은 맥락, 머리 없는 헝크도 받는다", () => {
  const p = parsePatch("*** Begin Patch\n*** Update File: a\n keep\n-old\n+new\n*** End of File\n*** End Patch");
  assert.equal(p.length, 1);
  assert.deepEqual(p[0].hunks[0].lines.map(show), [" keep", "-old", "+new"]);
  assert.deepEqual(parsePatch("no patch here"), []);
});

test("큰 diff — 800줄 새 파일 파싱 · 파일이 여럿이면 접어서 연다 · 헝크는 앞부분만 그리고 나머지 줄 수", () => {
  const body = Array.from({ length: 800 }, (_, i) => `line ${i} 내용`).join("\n");
  const t0 = performance.now();
  const files = buildFileDiffs([
    { tool: "Write", path: "/w/big.md", old: null, new: body, patch: null, replace_all: false, at: null },
    { tool: "Edit", path: "/w/small.rs", old: "a", new: "b", patch: null, replace_all: false, at: null },
  ]);
  const ms = performance.now() - t0;
  assert.ok(ms < 200, `${ms}ms`);
  const big = files[0];
  assert.equal(fileLines(big), 800);
  assert.equal(startsFolded(big, files.length), 800 > FOLD_FILE_LINES);
  assert.equal(startsFolded(files[1], files.length), false);
  assert.equal(startsFolded(big, 1), false, "파일이 하나면 펼친 채");
  const v = visibleLines(big.hunks[0], false);
  assert.equal(v.lines.length, HUNK_PREVIEW_LINES);
  assert.equal(v.hidden, 800 - HUNK_PREVIEW_LINES);
  assert.equal(visibleLines(big.hunks[0], true).hidden, 0);
  assert.deepEqual(totals(files), { files: 2, added: 801, removed: 1 });
});
