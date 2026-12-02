// 작업 폴더 git 창 — 순수 함수(diff 해석 · 저장소 이름)
import { test } from "node:test";
import assert from "node:assert/strict";
import { parseGitDiff, repoName } from "../src/gitPanel.ts";

const MOD = [
  "diff --git a/src/a.rs b/src/a.rs",
  "index 1111111..2222222 100644",
  "--- a/src/a.rs",
  "+++ b/src/a.rs",
  "@@ -10,4 +10,5 @@ fn main() {",
  "     let x = 1;",
  "-    let y = 2;",
  "+    let y = 3;",
  "+    let z = 4;",
  "     done();",
  "@@ -40 +41 @@",
  "-old",
  "+new",
  "\\ No newline at end of file",
  "",
].join("\n");

test("수정 diff — 헝크별 원래 줄 번호 · +/− 수 · 표식 줄 건너뜀", () => {
  const f = parseGitDiff(MOD, "src/a.rs", "수정");
  assert.equal(f.kind, "edit");
  assert.deepEqual(f.tools, ["수정"]);
  assert.equal(f.hunks.length, 2);
  assert.equal(f.added, 3);
  assert.equal(f.removed, 2);
  const h = f.hunks[0];
  assert.match(h.head, /^@@ -10,4 \+10,5 @@/);
  assert.deepEqual(
    h.lines.map((l) => [l.kind, l.a, l.b, l.text]),
    [
      ["ctx", 10, 10, "    let x = 1;"],
      ["del", 11, null, "    let y = 2;"],
      ["add", null, 11, "    let y = 3;"],
      ["add", null, 12, "    let z = 4;"],
      ["ctx", 12, 13, "    done();"],
    ],
  );
  assert.deepEqual(
    f.hunks[1].lines.map((l) => [l.kind, l.a, l.b]),
    [
      ["del", 40, null],
      ["add", null, 41],
    ],
  );
});

test("새 파일·지운 파일 — 종류", () => {
  const add = parseGitDiff("diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+one\n+two\n", "n", "새 파일");
  assert.equal(add.kind, "add");
  assert.equal(add.added, 2);
  assert.deepEqual(
    add.hunks[0].lines.map((l) => l.b),
    [1, 2],
  );
  const del = parseGitDiff("diff --git a/g b/g\ndeleted file mode 100644\n--- a/g\n+++ /dev/null\n@@ -1 +0,0 @@\n-g\n", "g", "삭제");
  assert.equal(del.kind, "delete");
  assert.equal(del.removed, 1);
  // --no-index 의 새 파일 머리(/dev/null)
  const ni = parseGitDiff("diff --git a/x b/x\nnew file mode 100644\nindex 0000000..e69de29\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+x\n", "x", "새 파일");
  assert.equal(ni.kind, "add");
});

test("빈 diff·CRLF", () => {
  const f = parseGitDiff("", "a", "수정");
  assert.equal(f.hunks.length, 0);
  const crlf = parseGitDiff("@@ -1 +1 @@\r\n-a\r\n+b\r\n", "a", "수정");
  assert.deepEqual(
    crlf.hunks[0].lines.map((l) => l.text),
    ["a", "b"],
  );
});

test("저장소 이름 — 경로 끝(슬래시·역슬래시)", () => {
  assert.equal(repoName("/w/proj"), "proj");
  assert.equal(repoName("C:\\w\\proj\\"), "proj");
  assert.equal(repoName(null), "");
});

// ── 일하는 세션 때문에 막힌 커밋 단추 — 일 상태가 바뀌면 [새로 고침] 없이 막힘 표시만 옮긴다 ──
import { readFileSync } from "node:fs";
import { oneAtATime, withBusy } from "../src/gitPanel.ts";
import type { GitView } from "../src/gitApi.ts";

const gv = (o: Partial<GitView> = {}) =>
  ({ state: "ok", message: null, root: "/w/proj", branch: "main", detached: false, initial: false, oid: "abc", upstream: null, ahead: 0, behind: 0, files: [{ path: "a" }], truncated: false, busy: "이 세션의 에이전트가 일하는 중입니다", ...o }) as unknown as GitView;

test("막힘 표시만 옮긴다 — 파일 목록은 그대로 · 같은 값이면 같은 객체 · 다른 저장소·실패한 읽기는 무시", () => {
  const cur = gv();
  const freed = withBusy(cur, gv({ busy: null, files: [] }));
  assert.equal(freed?.busy, null, "일이 끝나면 풀린다");
  assert.equal(freed?.files, cur.files, "파일 목록·diff 는 건드리지 않는다");
  assert.equal(withBusy(cur, gv()), cur, "바뀐 게 없으면 다시 그리지 않는다");
  assert.equal(withBusy(cur, gv({ busy: null, root: "/w/other" })), cur, "다른 저장소의 답");
  assert.equal(withBusy(cur, gv({ state: "canceled", busy: null })), cur, "취소·시간 초과된 읽기");
  assert.equal(withBusy(null, gv({ busy: null })), null);
  const again = withBusy(gv({ busy: null }), gv({ busy: "같은 저장소에서 다른 세션이 일하는 중입니다" }));
  assert.match(again?.busy ?? "", /다른 세션/, "다시 일을 시작하면 다시 막힌다");
});

test("한 번에 하나만 — 도는 중에 온 신호들은 끝난 뒤 한 번으로 묶고, 실패해도 다음 신호를 받는다", async () => {
  const ends: (() => void)[] = [];
  let runs = 0;
  const go = oneAtATime(
    () =>
      new Promise<void>((res, rej) => {
        runs++;
        ends.push(runs === 2 ? () => rej(new Error("x")) : res);
      }),
  );
  const flush = () => new Promise((r) => setImmediate(r));
  go();
  go();
  go();
  assert.equal(runs, 1, "겹쳐 돌지 않는다");
  ends[0]();
  await flush();
  assert.equal(runs, 2, "끝난 뒤 한 번만 더(마지막 상태를 놓치지 않게)");
  ends[1]();
  await flush();
  assert.equal(runs, 2, "더 온 신호가 없으면 멈춘다");
  go();
  assert.equal(runs, 3, "실패한 뒤에도 다음 신호를 받는다");
});

test("연결 — 막힌 동안만 세션 목록 갱신 신호를 구독해 상태를 다시 읽고 막힘만 옮긴다", () => {
  const p = readFileSync(new URL("../src/components/GitPanel.tsx", import.meta.url), "utf8");
  assert.match(p, /const busyOn = view\?\.state === "ok" && !!view\.busy;/);
  const eff = p.slice(p.indexOf("if (!busyOn) return;"), p.indexOf("}, [busyOn, sessionId]);"));
  assert.ok(eff.length > 0, "막힘이 있을 때만 도는 효과");
  assert.match(eff, /listen\("inbox-changed", \(\) => burst\.fire\(\)\)/);
  assert.match(eff, /setView\(\(cur\) => withBusy\(cur, v\)\)/);
  assert.match(eff, /n === seq\.current/, "그 사이 새로 읽었으면 옛 답을 버린다");
  assert.match(eff, /burst\.cancel\(\);/);
});
