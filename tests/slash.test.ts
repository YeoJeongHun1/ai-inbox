// 세션 명령(대화 압축·비우기)과 입력창 `/` 목록 — `npm test`.
// 1) 규칙(src/slash.ts): `/` 낱말 찾기 · 명령 글 가로채기(지시문 붙음 포함) · 목록 거르기·순서 · 상태 띠 글 · 메뉴 툴팁
// 2) 이름이 Rust 와 같다(Tauri 명령 · 이벤트 · 설정 키 · 색인 ↔ 화면 data-set-id · 사유 코드)
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { cmdTitle, commandOf, jobLine, slashEntries, slashQuery, tokens } from "../src/slash.ts";
import type { SlashView } from "../src/api.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
type Comp = (p: unknown) => unknown;
let vite: ViteDevServer;
let UI: Record<string, Comp>;

before(async () => {
  vite = await createServer({
    root,
    configFile: false,
    logLevel: "silent",
    appType: "custom",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    esbuild: { jsx: "automatic" },
  });
  UI = (await vite.ssrLoadModule("/src/components/Slash.tsx")) as Record<string, Comp>;
});
after(async () => {
  await vite?.close();
});
const read = (p: string) => readFileSync(root + p, "utf8");

const view = (over: Partial<SlashView> = {}): SlashView => ({
  sid: "s1",
  session: "작업",
  agent: "claude",
  where: "ended",
  last: "7",
  cmds: [
    { cmd: "compact", ok: true },
    { cmd: "clear", ok: true },
  ],
  job: null,
  skills: [
    { name: "deploy", desc: "배포 절차", src: "command", insert: "/deploy " },
    { name: "conoti-sessions", desc: "세션 목록 보기 · 정리", src: "user", insert: "/conoti-sessions " },
    { name: "review-code", desc: "코드 리뷰 — compact 하게", src: "project", insert: "/review-code " },
  ],
  skills_more: false,
  ...over,
});

test("`/` 낱말은 글 맨 앞에서 공백 전까지만", () => {
  assert.equal(slashQuery("/", 1), "");
  assert.equal(slashQuery("/comp", 5), "comp");
  assert.equal(slashQuery("/압축", 3), "압축");
  assert.equal(slashQuery("/compact 해 줘", 12), null, "공백 뒤는 목록 아님");
  assert.equal(slashQuery("말 /compact", 10), null, "글 중간의 / 는 목록 아님");
  assert.equal(slashQuery("/comp", 2), "c", "캐럿까지만");
  assert.equal(slashQuery("//x", 3), null);
});

test("명령 글은 모델에게 보내지 않고 명령 흐름으로(지시문이 붙으면 따로 알림)", () => {
  assert.deepEqual(commandOf("/compact"), { cmd: "compact", args: false });
  assert.deepEqual(commandOf("  /CLEAR \n"), { cmd: "clear", args: false });
  assert.deepEqual(commandOf("/compact 결정 사항 위주로"), { cmd: "compact", args: true });
  assert.equal(commandOf("/compacted"), null);
  assert.equal(commandOf("compact"), null);
  assert.equal(commandOf("/deploy"), null, "스킬은 여느 말처럼 보낸다");
});

test("목록: 맞는 명령이 위 · 스킬은 이름 앞부분 일치 먼저 · 설명 일치는 두 글자부터", () => {
  const all = slashEntries(view(), "");
  assert.deepEqual(
    all.map((e) => (e.kind === "cmd" ? `/${e.cmd}` : e.skill.name)),
    ["/compact", "/clear", "conoti-sessions", "deploy", "review-code"],
  );
  const c = slashEntries(view(), "c");
  assert.deepEqual(c.map((e) => (e.kind === "cmd" ? `/${e.cmd}` : e.skill.name)), ["/compact", "/clear", "conoti-sessions", "review-code"], "이름에 든 글자도(앞부분 일치가 먼저)");
  const comp = slashEntries(view(), "comp");
  assert.deepEqual(comp.map((e) => (e.kind === "cmd" ? `/${e.cmd}` : e.skill.name)), ["/compact", "review-code"], "설명에 든 낱말도(두 글자 이상)");
  assert.deepEqual(slashEntries(view(), "압축").map((e) => (e.kind === "cmd" ? e.cmd : "")), ["compact"], "한글로 쳐도 명령");
  assert.deepEqual(slashEntries(view(), "비우기").map((e) => (e.kind === "cmd" ? e.cmd : "")), ["clear"]);
  assert.equal(slashEntries(null, "").length, 0, "목록을 못 받았으면 띄우지 않는다");
  // 못 하는 명령도 보이되(까닭과 함께) 표시만 다르게
  const term = view({ where: "terminal", cmds: [{ cmd: "compact", ok: false, why: "cmd_terminal", note: "터미널에서 직접" }, { cmd: "clear", ok: false, why: "cmd_terminal", note: "x" }] });
  const t = slashEntries(term, "comp")[0];
  assert.ok(t.kind === "cmd" && !t.ok && t.note === "터미널에서 직접");
  assert.equal(slashEntries(view(), "", 2).length, 2, "상한");
});

test("상태 띠 글", () => {
  assert.equal(tokens(21300), "21.3k");
  assert.equal(tokens(3000), "3k");
  assert.equal(tokens(950), "950");
  assert.equal(tokens(1_250_000), "1.3M");
  const base = { at: "2026-10-11T00:00:00Z", by: "desktop" as const, mine: true, note: "" };
  assert.equal(jobLine({ ...base, cmd: "compact", phase: "running" }), "대화 압축 중…");
  assert.equal(jobLine({ ...base, cmd: "compact", phase: "done", pre: 21300, post: 3100 }), "압축됨 · 21.3k → 3.1k 토큰");
  assert.equal(jobLine({ ...base, cmd: "clear", phase: "done", by: "phone", new_sid: "n" }), "대화를 비웠습니다 — 새 대화로 이어 갑니다 · 폰에서 시작");
  assert.equal(jobLine({ ...base, cmd: "clear", phase: "failed", note: "비우지 못했습니다 — x" }), "비우지 못했습니다 — x");
});

test("메뉴 툴팁 — 못 하면 까닭, 쉬는 백그라운드 세션은 멈춘 뒤라고", () => {
  assert.match(cmdTitle(view({ where: "bg" }), "compact"), /멈춘 뒤/);
  assert.equal(cmdTitle(view({ cmds: [{ cmd: "compact", ok: false, note: "세션이 일하는 중" }, { cmd: "clear", ok: true }] }), "compact"), "세션이 일하는 중");
  assert.match(cmdTitle(null, "clear"), /되돌릴 수 없습니다/);
});

test("이름이 Rust 와 같다 — 명령 · 이벤트 · 설정 키 · 색인 ↔ 화면 · 사유 코드", () => {
  const api = read("src/api.ts");
  const lib = read("src-tauri/src/lib.rs");
  const slashRs = read("src-tauri/src/slash.rs");
  const rpc = read("src-tauri/src/relay/cmd_rpc.rs");
  for (const cmd of ["slash_list", "slash_run"]) {
    assert.ok(api.includes(`"${cmd}"`), cmd);
    assert.ok(lib.includes(`slash::${cmd}`), `lib.rs 에 등록: ${cmd}`);
  }
  assert.ok(lib.includes('"slash-changed"') && read("src/components/Slash.tsx").includes('"slash-changed"'));
  for (const key of ["cmd_phone", "cmd_phone_clear"]) {
    assert.ok(rpc.includes(`"${key}"`), key);
    assert.ok(read("src/components/Settings.tsx").includes(`setNum("${key}"`), key);
  }
  const settings = read("src/components/Settings.tsx");
  const index = read("src/settingsIndex.ts");
  for (const id of ["prompts-cmd-phone", "prompts-cmd-clear"]) {
    assert.ok(settings.includes(`data-set-id="${id}"`) && index.includes(`id: "${id}"`), id);
  }
  // 화면이 아는 사유 코드(터미널 안내)는 Rust 와 같은 이름
  assert.ok(slashRs.includes('"cmd_terminal"') && read("src/components/Slash.tsx").includes('"cmd_terminal"'));
  // 앱은 명령 이름표만 보낸다 — 화면 어디에도 `claude` 명령줄을 만드는 곳이 없다
  assert.ok(!read("src/components/Slash.tsx").includes("--resume") && !read("src/slash.ts").includes("--resume"));
});

// ── 화면(Vite SSR) — 띠 · 비우기 확인 · `/` 목록 ──
const fakeState = (over: Record<string, unknown> = {}) => ({
  view: view(),
  job: null,
  run: async () => {},
  confirm: false,
  closeConfirm: () => {},
  dismiss: () => {},
  reload: () => {},
  ...over,
});

test("SSR — 상태 띠: 도는 중은 닫기 없음 · 끝나면 토큰 수와 닫기 · 비운 뒤 [새 대화 열기]", () => {
  const base = { at: "2026-10-11T00:00:00Z", by: "desktop", mine: true, note: "" };
  assert.equal(render(h(UI.SlashBar, { s: fakeState(), onOpenSession: () => {} })), "", "명령이 없으면 띠도 없다");
  const run = render(h(UI.SlashBar, { s: fakeState({ job: { ...base, cmd: "compact", phase: "running" } }), onOpenSession: () => {} }));
  assert.match(run, /대화 압축 중…/);
  assert.match(run, /role="status"/);
  assert.doesNotMatch(run, /aria-label="닫기"/);
  const done = render(h(UI.SlashBar, { s: fakeState({ job: { ...base, cmd: "compact", phase: "done", pre: 17805, post: 1197 } }), onOpenSession: () => {} }));
  assert.match(done, /압축됨 · 17\.8k → 1\.2k 토큰/);
  assert.match(done, /aria-label="닫기"/);
  const cleared = render(h(UI.SlashBar, { s: fakeState({ job: { ...base, cmd: "clear", phase: "done", new_sid: "n1", by: "phone", mine: false } }), onOpenSession: () => {} }));
  assert.match(cleared, /새 대화 열기/);
  assert.match(cleared, /폰에서 시작/);
  const failed = render(h(UI.SlashBar, { s: fakeState({ job: { ...base, cmd: "clear", phase: "failed", note: "비우지 못했습니다 — 까닭" } }), onOpenSession: () => {} }));
  assert.match(failed, /ph-failed/);
  assert.match(failed, /비우지 못했습니다 — 까닭/);
});

test("SSR — 비우기 확인: 되돌릴 수 없음 · 처리 규칙 · 백그라운드는 멈춘 뒤 · 빨간 단추와 [취소]", () => {
  const html = render(h(UI.ClearConfirm, { s: fakeState({ view: view({ where: "bg" }) }), name: "결제 리팩터링" }));
  assert.match(html, /role="alertdialog"/);
  assert.match(html, /「결제 리팩터링」의 대화 맥락을 비우고/);
  assert.match(html, /되돌릴 수 없습니다/);
  assert.match(html, /\/clear 로 끝난 대화/);
  assert.match(html, /멈춘 뒤 비웁니다/);
  assert.match(html, /class="btn danger"[^>]*>대화 비우기</);
  assert.match(html, />취소</);
  assert.doesNotMatch(render(h(UI.ClearConfirm, { s: fakeState(), name: "x" })), /멈춘 뒤 비웁니다/, "꺼진 세션은 그 줄이 없다");
});

test("SSR — `/` 목록: 명령은 /이름 · 못 하면 흐리게 · 스킬은 넣을 글·설명·출처", () => {
  const term = view({ where: "terminal", cmds: [{ cmd: "compact", ok: false, why: "cmd_terminal", note: "터미널에서 직접" }, { cmd: "clear", ok: true }] });
  const html = render(h(UI.SlashSuggest, { entries: slashEntries(term, ""), pick: 0, onPick: () => {} }));
  assert.match(html, /role="listbox"/);
  assert.match(html, /\/compact/);
  assert.match(html, /aria-disabled="true"[^>]*class="on off"|class="on off"/);
  assert.match(html, /지금은 안 됨/);
  assert.match(html, /\/conoti-sessions/);
  assert.match(html, /내 스킬/);
  assert.match(html, /스킬은 말로 보내면/);
  assert.equal(render(h(UI.SlashSuggest, { entries: [], pick: 0, onPick: () => {} })), "");
});
