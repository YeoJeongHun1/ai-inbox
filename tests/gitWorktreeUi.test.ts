// 워크트리 화면 — 실제 GitWorktree.tsx 를 Vite SSR 로 읽어 서버 렌더한다(`npm test`)
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
type C = (p: unknown) => unknown;
let WorktreeListView: C, WorktreeForm: C;

before(async () => {
  vite = await createServer({
    root: ROOT,
    configFile: false,
    logLevel: "silent",
    appType: "custom",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    esbuild: { jsx: "automatic" },
  });
  ({ WorktreeListView, WorktreeForm } = await vite.ssrLoadModule("/src/components/GitWorktree.tsx"));
});
after(async () => {
  await vite?.close();
});

const item = (path: string, o: Record<string, unknown> = {}) => ({ path, head: "aaa", branch: "main", main: false, detached: false, locked: false, prunable: false, head_time: null, current: false, suggest: null, ...o });
const wt = (o: Record<string, unknown> = {}) => ({
  state: "ok",
  message: null,
  items: [
    item("/w/proj", { main: true, current: true }),
    item("/w/proj.worktrees/old", { branch: "old", suggest: "이 브랜치의 커밋은 모두 main 에 들어 있습니다 — 다 썼으면 터미널에서 `git worktree remove /w/proj.worktrees/old` 로 정리할 수 있습니다" }),
    item("/w/proj.worktrees/keep", { branch: null, detached: true, locked: true }),
  ],
  base: "/w/proj.worktrees",
  from: "main",
  ...o,
});
const noop = () => {};

test("목록 — 주 작업 트리·이 세션·잠김 표시, 정리는 제안 문구만(지우는 단추 없음)", () => {
  const html = render(h(WorktreeListView, { wt: wt() }));
  assert.match(html, /주 작업 트리/);
  assert.match(html, /이 세션/);
  assert.match(html, /잠김/);
  assert.match(html, /분리된 HEAD/);
  assert.match(html, /정리 제안: 이 브랜치의 커밋은 모두 main 에/);
  assert.doesNotMatch(html, /<button/, "목록에는 단추가 없다");
  assert.doesNotMatch(html, /삭제|지우기/);
});

test("만들기 칸 — 만들 곳 미리 보기 · 지금 브랜치 · 잘못된 폴더 이름이면 단추가 막힌다", () => {
  const ok = render(h(WorktreeForm, { wt: wt(), branch: "feat/one", folder: "feat-one", running: false, result: null, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(ok, /만들 곳: \/w\/proj\.worktrees\/feat-one/);
  assert.match(ok, /지금 main 에서 새 브랜치를 만듭니다/);
  assert.match(ok, /지우기는 여기서 하지 않습니다/);
  assert.doesNotMatch(ok, /<button[^>]*disabled=""/);
  const bad = render(h(WorktreeForm, { wt: wt(), branch: "feat/one", folder: "../escape", running: false, result: null, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(bad, /<button[^>]*disabled=""/);
  assert.match(bad, /시작할 수 없습니다/);
  assert.doesNotMatch(bad, /만들 곳/, "잘못된 이름이면 경로를 미리 보이지 않는다");
  assert.match(render(h(WorktreeForm, { wt: wt(), branch: "feat/one", folder: "a/b", running: false, result: null, onBranch: noop, onFolder: noop, onAdd: noop })), /경로 구분자/);
  const empty = render(h(WorktreeForm, { wt: wt(), branch: "", folder: "", running: false, result: null, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(empty, /새 브랜치 이름을 쓰세요/);
  assert.match(empty, /<button[^>]*disabled=""/);
});

test("만들기 결과 — 성공 경로 · 막힌 까닭 · git 실패 출력", () => {
  const done = render(h(WorktreeForm, { wt: wt(), branch: "", folder: "", running: false, result: { state: "done", reason: null, path: "/w/proj.worktrees/one", branch: "feat/one", command: "git worktree add -b feat/one -- /w/proj.worktrees/one HEAD", code: 0, stderr: "" }, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(done, /만들었습니다: \/w\/proj\.worktrees\/one/);
  const blocked = render(h(WorktreeForm, { wt: wt(), branch: "feat/one", folder: "one", running: false, result: { state: "blocked", reason: "이미 있는 브랜치입니다: feat/one — 다른 이름을 쓰세요", path: null, branch: null, command: null, code: null, stderr: "" }, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(blocked, /이미 있는 브랜치입니다/);
  const failed = render(h(WorktreeForm, { wt: wt(), branch: "x", folder: "x", running: false, result: { state: "failed", reason: "워크트리를 만들지 못했습니다", path: null, branch: null, command: "git worktree add -b x -- /w/proj.worktrees/x HEAD", code: 128, stderr: "fatal: 시험 실패" }, onBranch: noop, onFolder: noop, onAdd: noop }));
  assert.match(failed, /종료 코드 128/);
  assert.match(failed, /fatal: 시험 실패/);
});
