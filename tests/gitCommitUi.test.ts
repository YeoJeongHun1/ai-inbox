// 로컬 커밋 화면 — 실제 GitCommit.tsx · GitPanel.tsx 를 Vite SSR 로 읽어 서버 렌더한다(`npm test`)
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
let CommitBox: C, CommitConfirmView: C, HookFailView: C, CommitDoneView: C, GitFileList: C;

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
  ({ CommitBox, CommitConfirmView, HookFailView, CommitDoneView } = await vite.ssrLoadModule("/src/components/GitCommit.tsx"));
  ({ GitFileList } = await vite.ssrLoadModule("/src/components/GitPanel.tsx"));
});
after(async () => {
  await vite?.close();
});

const file = (path: string, o: Record<string, unknown> = {}) => ({ path, kind: "modified", staged: false, unstaged: true, xy: ".M", dir: false, sub: false, selectable: true, ...o });
const view = (o: Record<string, unknown> = {}) => ({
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
  files: [file("a.txt"), file("new.txt", { kind: "untracked", xy: "??" }), file("pre.txt", { kind: "added", staged: true, xy: "A." })],
  truncated: false,
  busy: null,
  blocked: null,
  elapsed_ms: 1,
  ...o,
});
const outcome = (o: Record<string, unknown> = {}) => ({
  state: "failed",
  reason: "커밋이 실패했습니다(훅이 막았을 수 있습니다)",
  oid: null,
  branch: "main",
  command: "git commit --only -m '훅 시험' --pathspec-from-file=- --pathspec-file-nul   # 경로 1개는 표준입력으로: a.txt",
  code: 1,
  stdout: "",
  stderr: "pre-commit 시험 실패",
  staged: ["a.txt"],
  undo: 3,
  ...o,
});
const noop = () => {};
const disabledCommit = (html: string) => /<button[^>]*disabled=""[^>]*>[^]*?커밋…<\/button>/.test(html);

test("파일 목록 — 고르기 칸이 생기고 처음엔 하나도 체크되지 않는다 · 충돌은 고를 수 없다", () => {
  const v = view({ files: [file("a.txt"), file("c.rs", { kind: "conflict", selectable: false })] });
  const html = render(h(GitFileList, { view: v, focus: null, onFocus: noop, picked: new Set(), onToggle: noop }));
  assert.equal((html.match(/type="checkbox"/g) ?? []).length, 2);
  assert.doesNotMatch(html, /checked=""/);
  assert.match(html, /aria-label="c\.rs 고르기"[^>]*disabled=""|disabled=""[^>]*aria-label="c\.rs 고르기"/);
  const one = render(h(GitFileList, { view: v, focus: null, onFocus: noop, picked: new Set(["a.txt"]), onToggle: noop }));
  assert.equal((one.match(/checked=""/g) ?? []).length, 1);
});

test("커밋 칸 — 실행 중이면 단추가 막히고 까닭이 보인다", () => {
  const busy = "이 세션의 에이전트가 일하는 중입니다 — 끝난 뒤 커밋하세요";
  const html = render(h(CommitBox, { view: view({ busy }), picked: new Set(["a.txt"]), message: "m", running: false, onMessage: noop, onAsk: noop }));
  assert.ok(disabledCommit(html), html);
  assert.match(html, /일하는 중입니다/);
  const empty = render(h(CommitBox, { view: view(), picked: new Set(), message: "", running: false, onMessage: noop, onAsk: noop }));
  assert.ok(disabledCommit(empty));
  assert.match(empty, /기본은 아무것도 고르지 않습니다/);
  const ready = render(h(CommitBox, { view: view(), picked: new Set(["a.txt"]), message: "고침", running: false, onMessage: noop, onAsk: noop }));
  assert.ok(!disabledCommit(ready));
  assert.match(ready, /1개 파일/);
});

test("확인 창 — 저장소·브랜치·고른 파일만·메시지·주의·로컬만", () => {
  const html = render(h(CommitConfirmView, { view: view(), picked: new Set(["a.txt", "new.txt"]), message: "고침\n\n본문", running: false, onGo: noop, onBack: noop }));
  assert.match(html, /로컬 커밋 확인/);
  assert.match(html, /\/w\/proj/);
  assert.match(html, /<code>main<\/code>/);
  assert.match(html, /파일 2개/);
  assert.match(html, /a\.txt/);
  assert.match(html, /new\.txt[^<]*<span[^>]*>\(새 파일\)/);
  assert.doesNotMatch(html, /<li>pre\.txt/, "고르지 않은 파일은 목록에 없다");
  assert.match(html, /이미 stage 된 다른 파일 1개는 이번 커밋에 넣지 않고/);
  assert.match(html, /고침\n\n본문/);
  assert.match(html, /푸시하지 않습니다/);
  // 그 사이 실행이 시작됐으면 확인 창에서도 막는다
  const busy = render(h(CommitConfirmView, { view: view({ busy: "이 세션의 에이전트가 일하는 중입니다" }), picked: new Set(["a.txt"]), message: "m", running: false, onGo: noop, onBack: noop }));
  assert.match(busy, /<button[^>]*disabled=""[^>]*>커밋<\/button>/);
});

test("훅 실패 패널 — 명령·종료 코드·stderr 가 남고, 복사·닫기·stage 되돌리기 물음이 있다", () => {
  const html = render(h(HookFailView, { fail: outcome(), undo: null, copied: null, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop }));
  assert.match(html, /role="alert"/);
  assert.match(html, /git commit --only -m/);
  assert.match(html, /<code>1<\/code>/);
  assert.match(html, /pre-commit 시험 실패/);
  assert.match(html, /전문 복사/);
  assert.match(html, /aria-label="닫기"/);
  assert.match(html, /고른 파일 1개를 stage 했습니다. stage 를 되돌릴까요\?/);
  assert.match(html, /stage 되돌리기/);
  assert.match(html, /그대로 두기/);
  // 답한 뒤: 물음은 사라지고 결과가 남는다(패널은 그대로)
  const kept = render(h(HookFailView, { fail: outcome(), undo: "kept", copied: true, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop }));
  assert.doesNotMatch(kept, /되돌릴까요/);
  assert.match(kept, /stage 된 채 두었습니다/);
  assert.match(kept, /복사했습니다/);
  assert.match(kept, /pre-commit 시험 실패/);
  const undone = render(h(HookFailView, { fail: outcome(), undo: { state: "done", message: null, paths: ["a.txt"] }, copied: false, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop }));
  assert.match(undone, /커밋 전으로 되돌렸습니다/);
  assert.match(undone, /복사하지 못했습니다/);
  const stale = render(h(HookFailView, { fail: outcome(), undo: { state: "stale", message: "그 사이 stage 가 바뀌어 되돌리지 않았습니다", paths: [] }, copied: null, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop }));
  assert.match(stale, /그 사이 stage 가 바뀌어/);
  // stage 가 바뀌지 않았으면(되돌릴 것 없음) 묻지 않는다
  assert.doesNotMatch(render(h(HookFailView, { fail: outcome({ undo: null }), undo: null, copied: null, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop })), /되돌릴까요/);
  assert.match(render(h(HookFailView, { fail: outcome({ state: "timeout", code: null }), undo: null, copied: null, onCopy: noop, onUndo: noop, onKeep: noop, onClose: noop })), /시간 제한으로 끊음/);
});

test("커밋 성공 — 새 커밋·브랜치·파일 수, 훅 출력은 접어서", () => {
  const html = render(h(CommitDoneView, { done: outcome({ state: "done", oid: "1a2b3c4", code: 0, stderr: "lint ok", undo: null }) }));
  assert.match(html, /커밋했습니다 1a2b3c4 \(main\) · 파일 1개/);
  assert.match(html, /<details>[^]*lint ok/);
  assert.doesNotMatch(render(h(CommitDoneView, { done: outcome({ state: "done", oid: "1a2b3c4", stderr: "", undo: null }) })), /<details>/);
});
