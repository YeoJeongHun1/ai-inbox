// 워크트리 — 폴더 이름 규칙(Rust `worktree::check_folder` 와 같은 결과) · 브랜치 → 폴더 이름 제안
import { test } from "node:test";
import assert from "node:assert/strict";
import { folderFromBranch, folderProblem } from "../src/gitPanel.ts";

test("폴더 이름 — 한 칸짜리 이름만(경로·`..`·숨김·옵션처럼 보이는 이름 거절)", () => {
  for (const ok of ["feat-1", "새 작업", "fix_2"]) assert.equal(folderProblem(ok), null, ok);
  for (const bad of ["", " x", "..", ".", "../x", "a/b", "a\\b", "-x", ".hidden", "c:x", "a\nb"]) assert.notEqual(folderProblem(bad), null, JSON.stringify(bad));
  assert.notEqual(folderProblem("가".repeat(81)), null);
});

test("브랜치 이름 → 폴더 이름 제안 — 구분자·빈칸은 '-', 앞의 점·대시 제거", () => {
  assert.equal(folderFromBranch("feat/새 작업"), "feat-새-작업");
  assert.equal(folderFromBranch("  fix\\a:b  "), "fix-a-b");
  assert.equal(folderFromBranch("../up"), "up");
  assert.equal(folderFromBranch("-x/"), "x");
  for (const b of ["feat/one", "a b c", "x/../y"]) assert.equal(folderProblem(folderFromBranch(b)), null, b);
});

// ── 워크트리 칸 다시 읽기 — 펼 때마다 · 펼쳐 있으면 [새로 고침]마다 · 옛 답 버리기 ──
import { readFileSync } from "node:fs";
import { openReloader } from "../src/gitPanel.ts";

function fakeFetch() {
  const calls: { resolve: (v: string) => void; reject: (e: unknown) => void }[] = [];
  const fetch = () => new Promise<string>((resolve, reject) => calls.push({ resolve, reject }));
  return { calls, fetch };
}
const tick = () => new Promise((r) => setImmediate(r));

test("다시 읽기 — 접혀 있으면 새로 고침해도 읽지 않고, 펴면 읽고, 펼친 동안 새로 고침마다 읽는다", async () => {
  const f = fakeFetch();
  const got: string[] = [];
  const r = openReloader(f.fetch, (v) => got.push(v), (e) => got.push(`오류 ${e}`));
  r.refresh();
  assert.equal(f.calls.length, 0, "접힌 칸은 읽지 않는다");
  r.toggle(true);
  assert.equal(f.calls.length, 1, "펴면 읽는다");
  f.calls[0].resolve("첫 목록");
  await tick();
  r.refresh();
  assert.equal(f.calls.length, 2, "펼친 동안 새로 고침이면 다시 읽는다(창을 다시 열지 않아도)");
  f.calls[1].resolve("새 목록");
  await tick();
  r.toggle(false);
  r.refresh();
  assert.equal(f.calls.length, 2, "접으면 새로 고침해도 읽지 않는다");
  r.toggle(true);
  assert.equal(f.calls.length, 3, "다시 펴면 또 읽는다(처음 한 번만 읽지 않는다)");
  f.calls[2].reject("막힘");
  await tick();
  assert.deepEqual(got, ["첫 목록", "새 목록", "오류 막힘"]);
});

test("다시 읽기 — 늦게 온 옛 답은 버린다", async () => {
  const f = fakeFetch();
  const got: string[] = [];
  const r = openReloader(f.fetch, (v) => got.push(v), () => got.push("오류"));
  r.toggle(true);
  r.refresh();
  f.calls[1].resolve("새");
  await tick();
  f.calls[0].resolve("옛");
  await tick();
  assert.deepEqual(got, ["새"]);
});

test("연결 — git 창의 읽기(load)가 워크트리 칸에 새로 고침 신호를 주고, 칸은 펴고 접을 때마다 알린다", () => {
  const panel = readFileSync(new URL("../src/components/GitPanel.tsx", import.meta.url), "utf8");
  const load = panel.slice(panel.indexOf("const load = useCallback("), panel.indexOf("}, [sessionId]);"));
  assert.match(load, /setWtTick\(\(t\) => t \+ 1\)/, "[새로 고침]·커밋 뒤 읽기가 워크트리도 다시 읽게");
  assert.match(panel, /<WorktreeSection sessionId=\{sessionId\} refresh=\{wtTick\} \/>/);
  const wt = readFileSync(new URL("../src/components/GitWorktree.tsx", import.meta.url), "utf8");
  assert.match(wt, /onToggle=\{\(e\) => loader\.toggle\(e\.currentTarget\.open\)\}/);
  assert.match(wt, /useEffect\(\(\) => \{\s*loader\.refresh\(\);\s*\}, \[refresh, loader\]\);/);
  assert.doesNotMatch(wt, /!wt && void load\(\)/, "처음 한 번만 읽던 조건이 없다");
});
