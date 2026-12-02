// 작업 폴더 git 창 화면 — 실제 GitPanel.tsx 를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`)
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
let GitHead: C, GitStateNote: C, GitFileList: C, GitDiffPane: C;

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
  ({ GitHead, GitStateNote, GitFileList, GitDiffPane } = await vite.ssrLoadModule("/src/components/GitPanel.tsx"));
});
after(async () => {
  await vite?.close();
});

const file = (path: string, kind: string, o: Record<string, unknown> = {}) => ({ path, kind, staged: false, unstaged: true, xy: ".M", dir: false, sub: false, selectable: true, ...o });
const view = (o: Record<string, unknown> = {}) => ({
  state: "ok",
  message: null,
  root: "/w/proj",
  branch: "main",
  detached: false,
  initial: false,
  oid: "abc1234567",
  upstream: "origin/main",
  ahead: 2,
  behind: 1,
  files: [],
  truncated: false,
  busy: null,
  blocked: null,
  elapsed_ms: 12,
  ...o,
});
const noop = () => {};

test("머리 — 저장소·브랜치·앞섬/뒤처짐 · 분리된 HEAD", () => {
  const html = render(h(GitHead, { view: view() }));
  assert.match(html, /proj/);
  assert.match(html, /main/);
  assert.match(html, /↑2 ↓1/);
  assert.match(render(h(GitHead, { view: view({ detached: true, branch: null }) })), /분리된 HEAD abc1234567/);
  assert.equal(render(h(GitHead, { view: view({ state: "none" }) })), "");
});

test("상태 줄 — 읽는 중(취소) · 시간 초과(다시) · 저장소 아님은 조용히", () => {
  assert.match(render(h(GitStateNote, { view: null, loading: true, error: null, onCancel: noop, onRetry: noop })), /읽는 중[^]*취소/);
  const tmo = render(h(GitStateNote, { view: view({ state: "timeout" }), loading: false, error: null, onCancel: noop, onRetry: noop }));
  assert.match(tmo, /5초 안에 끝나지 않아/);
  assert.match(tmo, /다시/);
  assert.match(render(h(GitStateNote, { view: view({ state: "canceled" }), loading: false, error: null, onCancel: noop, onRetry: noop })), /취소했습니다[^]*다시/);
  const none = render(h(GitStateNote, { view: view({ state: "none" }), loading: false, error: null, onCancel: noop, onRetry: noop }));
  assert.match(none, /git 저장소가 아닙니다/);
  assert.match(none, /quiet/);
  assert.match(render(h(GitStateNote, { view: view({ state: "outside" }), loading: false, error: null, onCancel: noop, onRetry: noop })), /홈 폴더 밖/);
  assert.equal(render(h(GitStateNote, { view: view(), loading: false, error: null, onCancel: noop, onRetry: noop })), "");
});

test("파일 목록 — 종류 표시 · stage 됨 · 깨끗함 · 잘림 안내 · 읽기 전용이면 고르기 칸 없음", () => {
  const files = [file("src/a.rs", "modified"), file("new/", "untracked", { dir: true, xy: "??" }), file("gone.txt", "deleted", { staged: true, xy: "D." }), file("both.rs", "conflict", { selectable: false, xy: "UU" })];
  const html = render(h(GitFileList, { view: view({ files }), focus: "src/a.rs", onFocus: noop }));
  assert.match(html, /src\/a\.rs/);
  assert.match(html, /aria-label="새 파일"/);
  assert.match(html, /aria-label="삭제"/);
  assert.match(html, /aria-label="충돌"/);
  assert.match(html, /stage 됨/);
  assert.match(html, /git-file k-modified on/);
  assert.doesNotMatch(html, /type="checkbox"/);
  assert.match(render(h(GitFileList, { view: view({ files: [] }), focus: null, onFocus: noop })), /바뀐 파일이 없습니다/);
  assert.match(render(h(GitFileList, { view: view({ files, truncated: true }), focus: null, onFocus: noop })), /앞 4개만/);
});

const diff = (o: Record<string, unknown> = {}) => ({ path: "src/a.rs", state: "ok", message: null, text: "", listing: [], binary: false, truncated: false, redacted: false, ...o });

test("diff 칸 — 요청별 변경 보기와 같은 파일 화면 · 가림 경고 · 새 폴더 목록 · 바이너리", () => {
  const f = file("src/a.rs", "modified");
  const text = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-let a = 1;\n+let a = 2;\n ok\n";
  const html = render(h(GitDiffPane, { diff: diff({ text }), file: f, root: "/w/proj", mode: "unified", loading: false }));
  assert.match(html, /df-file/);
  assert.match(html, /let a = 2;/);
  assert.match(html, /\+1/);
  assert.doesNotMatch(html, /시크릿/);
  assert.match(render(h(GitDiffPane, { diff: diff({ text, redacted: true }), file: f, root: "/w/proj", mode: "split", loading: false })), /시크릿처럼 보이는 값을 화면에서 가렸습니다/);
  const dir = file("new/", "untracked", { dir: true });
  const listing = render(h(GitDiffPane, { diff: diff({ path: "new/", listing: ["new/a.txt", "new/b.txt"] }), file: dir, root: "/w/proj", mode: "unified", loading: false }));
  assert.match(listing, /안의 파일 2개/);
  assert.match(listing, /new\/b\.txt/);
  assert.match(render(h(GitDiffPane, { diff: diff({ binary: true }), file: f, root: null, mode: "unified", loading: false })), /바이너리/);
  assert.match(render(h(GitDiffPane, { diff: diff({ state: "timeout" }), file: f, root: null, mode: "unified", loading: false })), /5초 안에/);
  assert.match(render(h(GitDiffPane, { diff: null, file: null, root: null, mode: "unified", loading: false })), /파일을 누르면/);
});

test("diff 칸 — 나란히를 골랐지만 칸이 좁아 통합으로 그릴 때 안내 한 줄(넓으면 없음)", () => {
  const f = file("src/a.rs", "modified");
  const text = "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
  const narrow = render(h(GitDiffPane, { diff: diff({ text }), file: f, root: "/w/proj", mode: "unified", loading: false, narrow: true }));
  assert.match(narrow, /창이 좁아 통합으로 보입니다 — 나란히는 diff 칸이 칸당 300px 이상일 때/);
  assert.doesNotMatch(narrow, /df-split/, "좁으면 두 칸으로 그리지 않는다");
  assert.doesNotMatch(render(h(GitDiffPane, { diff: diff({ text }), file: f, root: "/w/proj", mode: "split", loading: false })), /창이 좁아/);
});
