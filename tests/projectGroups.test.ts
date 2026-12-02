// 사이드바 프로젝트별 묶음 — 묶음 순서·이름 · 워크트리 → 저장소 · 반드시 답할 것·고정은 위 · 서버 목록을 바꾸지 않음(폰 session_list 무관)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { groupByProject, projectOf, projectRoot } from "../src/projectGroups.ts";

const s = (id: string, dir: string | null, o: Partial<{ pinned: boolean; must: number; project_name: string | null }> = {}) => ({
  id,
  pinned: false,
  must: 0,
  project_dir: dir,
  project_name: dir ? dir.split("/").pop()! : null,
  ...o,
});

test("워크트리는 저장소 묶음으로 · 그 밖은 폴더 그대로", () => {
  assert.equal(projectRoot("/w/app/.claude/worktrees/agent-x"), "/w/app");
  assert.equal(projectRoot("/w/app/.worktrees/fix"), "/w/app");
  assert.equal(projectRoot("C:\\w\\app\\.claude\\worktrees\\a"), "C:/w/app");
  assert.equal(projectRoot("/w/app/"), "/w/app");
  assert.deepEqual(projectOf(s("1", "/w/app/.claude/worktrees/agent-x", { project_name: "agent-x" })), { key: "/w/app", label: "app" });
  assert.deepEqual(projectOf(s("2", "/w/app", { project_name: "앱" })), { key: "/w/app", label: "앱" });
  assert.deepEqual(projectOf(s("3", null)), { key: "", label: "폴더 모름" });
});

test("묶음 — 반드시 답할 것·고정이 위, 프로젝트는 최근 활동 순(서버 순서), 묶음 안 순서 그대로", () => {
  const list = [
    s("a1", "/w/a"),
    s("b1", "/w/b"),
    s("m", "/w/b", { must: 1 }),
    s("a2", "/w/a/.claude/worktrees/t"),
    s("p", "/w/c", { pinned: true }),
    s("n", null),
    s("b2", "/w/b"),
  ];
  const before = JSON.stringify(list);
  const g = groupByProject(list);
  assert.deepEqual(
    g.map((x) => [x.label, x.items.map((i) => i.id)]),
    [
      ["! 반드시 답할 것", ["m"]],
      ["고정", ["p"]],
      ["a", ["a1", "a2"]],
      ["b", ["b1", "b2"]],
      ["폴더 모름", ["n"]],
    ],
  );
  assert.equal(JSON.stringify(list), before, "서버 목록(순서·값)을 바꾸지 않는다");
  assert.equal(g[2].items[0], list[0], "같은 객체 — memo 줄이 다시 그려지지 않는다");
});

test("같은 이름의 다른 폴더는 상위 폴더로 가른다", () => {
  const g = groupByProject([s("1", "/x/one/app"), s("2", "/y/two/app")]);
  assert.deepEqual(
    g.map((x) => x.label),
    ["app · one", "app · two"],
  );
});

test("토글은 화면에서만 — 앱 명령을 부르지 않는다(폰 session_list 응답 바이트와 무관)", () => {
  const src = readFileSync(new URL("../src/projectGroups.ts", import.meta.url), "utf8");
  assert.doesNotMatch(src, /invoke\(|from "\.\/api"|@tauri-apps/);
});
