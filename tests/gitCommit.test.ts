// 로컬 커밋 — 순수 규칙(단추 막기 · 고르기 · 확인 창 주의 · 훅 실패 기록 보존)
import { test } from "node:test";
import assert from "node:assert/strict";
import { commitGate, confirmNotes, dismissFailure, failureFor, failureText, keepListed, rememberFailure, selectable, toggle } from "../src/gitPanel.ts";
import type { CommitOutcome, GitFile, GitView } from "../src/gitApi.ts";

const file = (path: string, o: Partial<GitFile> = {}): GitFile => ({ path, kind: "modified", staged: false, unstaged: true, xy: ".M", dir: false, sub: false, selectable: true, ...o });
const view = (o: Partial<GitView> = {}): GitView => ({
  state: "ok",
  message: null,
  root: "/w/proj",
  branch: "main",
  detached: false,
  initial: false,
  oid: "abc",
  upstream: null,
  ahead: null,
  behind: null,
  files: [file("a.txt"), file("b.txt")],
  truncated: false,
  busy: null,
  blocked: null,
  elapsed_ms: 1,
  ...o,
});
const fail = (o: Partial<CommitOutcome> = {}): CommitOutcome => ({
  state: "failed",
  reason: "커밋이 실패했습니다(훅이 막았을 수 있습니다)",
  oid: null,
  branch: "main",
  command: "git commit --only -m m --pathspec-from-file=- --pathspec-file-nul",
  code: 1,
  stdout: "",
  stderr: "pre-commit 시험 실패\n",
  staged: ["a.txt"],
  undo: 7,
  ...o,
});

test("커밋 단추 — 실행 중이면 무엇보다 먼저 막고 그 까닭을 보인다", () => {
  const busy = "이 세션의 에이전트가 일하는 중입니다 — 끝난 뒤 커밋하세요";
  const g = commitGate(view({ busy }), new Set(["a.txt"]), "메시지", false);
  assert.deepEqual(g, { ok: false, reason: busy });
  assert.equal(commitGate(view({ blocked: "병합이 진행 중입니다" }), new Set(["a.txt"]), "m", false).reason, "병합이 진행 중입니다");
  assert.equal(commitGate(view(), new Set(["a.txt"]), "m", true).ok, false, "커밋하는 동안 다시 누를 수 없다");
  assert.equal(commitGate(null, new Set(["a.txt"]), "m", false).ok, false);
  assert.equal(commitGate(view({ state: "timeout" }), new Set(["a.txt"]), "m", false).ok, false);
});

test("커밋 단추 — 기본은 아무것도 고르지 않아 막혀 있고, 고르고 메시지를 써야 열린다", () => {
  assert.match(commitGate(view(), new Set(), "m", false).reason ?? "", /고르세요/);
  assert.match(commitGate(view(), new Set(["a.txt"]), "  \n ", false).reason ?? "", /메시지/);
  assert.deepEqual(commitGate(view(), new Set(["a.txt"]), "고침", false), { ok: true, reason: null });
});

test("고르기 — 토글 · 다시 읽은 목록에 없거나 고를 수 없는 것은 빠진다", () => {
  let s = toggle(new Set(), "a.txt");
  assert.deepEqual([...s], ["a.txt"]);
  s = toggle(s, "a.txt");
  assert.equal(s.size, 0);
  const files = [file("a.txt"), file("c.rs", { kind: "conflict", selectable: false })];
  assert.deepEqual([...keepListed(new Set(["a.txt", "gone.txt", "c.rs"]), files)], ["a.txt"]);
  assert.deepEqual(
    selectable(files).map((f) => f.path),
    ["a.txt"],
  );
});

test("확인 창 주의 — 폴더째 들어감 · 미리 stage 된 다른 파일은 넣지 않고 남긴다", () => {
  const v = view({ files: [file("a.txt"), file("new/", { kind: "untracked", dir: true }), file("pre.txt", { staged: true, kind: "added" })] });
  const notes = confirmNotes(v, new Set(["a.txt", "new/"]));
  assert.equal(notes.length, 2);
  assert.match(notes[0], /폴더 1개[^]*new\//);
  assert.match(notes[1], /이미 stage 된 다른 파일 1개는 이번 커밋에 넣지 않고/);
  assert.deepEqual(confirmNotes(v, new Set(["a.txt", "pre.txt"])), []);
});

test("훅 실패 — 전문(명령·종료 코드·stderr·stage 한 파일)을 복사할 수 있다", () => {
  const t = failureText(fail({ stdout: "훅 표준출력\n" }));
  assert.match(t, /명령: git commit --only/);
  assert.match(t, /종료 코드: 1/);
  assert.match(t, /stage 한 파일: a\.txt/);
  assert.match(t, /\[stderr\]\npre-commit 시험 실패/);
  assert.match(t, /\[stdout\]\n훅 표준출력/);
  assert.match(failureText(fail({ state: "timeout", code: null })), /시간 제한으로 끊음/);
});

test("훅 실패 기록 — 사용자가 닫을 때까지 저장소별로 남는다(창을 닫았다 열어도)", () => {
  rememberFailure("/w/proj", fail());
  assert.equal(failureFor("/w/proj")?.code, 1);
  assert.equal(failureFor("/w/other"), null);
  assert.equal(failureFor(null), null);
  // 시간이 지나도 저절로 사라지지 않는다
  assert.equal(failureFor("/w/proj")?.stderr, "pre-commit 시험 실패\n");
  dismissFailure("/w/proj");
  assert.equal(failureFor("/w/proj"), null);
});
