// 설정 창 배치 — 실제 컴포넌트를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`). 값은 가짜.
// 1) 왼쪽 목록: 묶음 머리 5개 · 탭 12개 순서 · 범주 화면마다 그 범주의 카드만(같은 항목이 두 범주에 그려지지 않는다 — 검색 이동이 숨은 범주로 가지 않게)
// 2) 폰 권한 범주 머리: 무엇에 걸리는지 · 폰 연결 › 연결된 기기로 가는 길 · 상태 요약(연결된 기기 · 기기 관리 권한 · 폰 답 받기 · "모두" 범위)
// 3) 폰 연결 절([폰] 창과 같은 화면): 연결·기기·알림·음성만 — 폰 권한 스위치 없이 "폰 권한 설정…"으로 가는 길
// 4) 폰 권한 카드: 옮긴 스위치가 같은 문구로 · 직접 연결은 빌드에 있을 때만 · 읽기 전엔 "읽는 중"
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
let S: Record<string, any>;
let CATS: { id: string; label: string; group: string }[];

before(async () => {
  // 설정 화면의 서버 칸이 읽는 빌드 상수(운영 빌드 값)
  (globalThis as Record<string, unknown>).__DEV_SERVER__ = false;
  vite = await createServer({
    root: ROOT,
    configFile: false,
    logLevel: "silent",
    appType: "custom",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    esbuild: { jsx: "automatic" },
  });
  S = await vite.ssrLoadModule("/src/components/Settings.tsx");
  CATS = (await vite.ssrLoadModule("/src/settingsIndex.ts")).SETTINGS_CATS;
});
after(async () => {
  await vite?.close();
});

const noop = () => {};
const ids = (html: string) => [...html.matchAll(/data-set-id="([^"]+)"/g)].map((m) => m[1]);
const unescape = (s: string) => s.replace(/&quot;/g, '"').replace(/&#x27;/g, "'").replace(/&amp;/g, "&").replace(/&lt;/g, "<").replace(/&gt;/g, ">");

const device = (o: Record<string, unknown>) => ({
  pid: "p1", name: "폰 하나", can_reply: true, can_manage: false, can_schedule: false, created_at: "2026-10-01T00:00:00Z", last_seen: null,
  stored: { reply: true, schedule: false, manage: false }, level: "reply", custom: false, eff_level: "reply", origin: "qr", kind: "phone",
  kind_confirmed: true, kind_hint: null, can_approve: false, ...o,
});
const relay = (o: Record<string, unknown> = {}) => ({
  enabled: true, env: "prod", host: "relay.example", status: { state: "online", error: null, since: null, phones_online: 1 },
  devices: [device({}), device({ pid: "p2", name: "폰 둘", can_approve: true })], offer: null, pending: null, claim: null, windows_blocked: false,
  account_env: false, bound: [],
  remote: { account: true, link: false, p2p: false, p2p_build: false, notify: null, qr_perm_confirm: true, env_bound: false, p2p_server: true },
  push: true, paused: false, confirm: false, bg_resume: true, voice: true, voice_auto: true, voice_notes: 0, pending_confirm: 0, replies: [],
  mcp_add_command: "claude mcp add x", channel_stale: null, start_command: "claude --channels x", ...o,
});
const perm = (o: Record<string, unknown> = {}) => ({
  relay: relay(), loadErr: null, image: true, delegate: false, busy: false, err: null,
  phones: [{ pid: "p2", name: "폰 둘", scope: 3, eligible: true }, { pid: "p1", name: "폰 하나", scope: 3, eligible: false }], ...o,
});
const acts = { flag: noop, relaySet: noop, setImage: noop, setDelegate: noop, setScope: noop };

test("설정 창 — 묶음 머리 · 탭 순서 · 범주 화면마다 그 범주의 카드만", () => {
  const html = render(h(S.Settings, { onClose: noop, onHooksChanged: noop, onTags: noop, toast: noop, initialCat: "phoneperm" }));
  const groups = [...html.matchAll(/class="set-tab-group" aria-hidden="true">([^<]+)</g)].map((m) => m[1]);
  assert.deepEqual(groups, ["기본", "AI 세션", "폰·계정", "기록", "정보"]);
  const tabs = [...html.matchAll(/id="set-tab-([a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(tabs, CATS.map((c) => c.id));
  assert.match(html, /id="set-tab-phoneperm" role="tab" aria-selected="true"/, "고른 범주로 연다");
  // 범주 화면 잘라 보기
  const panel: Record<string, string[]> = {};
  const starts = CATS.map((c) => ({ id: c.id, at: html.indexOf(`id="set-panel-${c.id}"`) }));
  starts.forEach((s, i) => {
    assert.ok(s.at > 0, s.id);
    panel[s.id] = ids(html.slice(s.at, i + 1 < starts.length ? starts[i + 1].at : undefined));
  });
  const has = (cat: string, list: string[]) => list.forEach((id) => assert.ok(panel[cat].includes(id), `${cat} 에 ${id}`));
  const lacks = (cat: string, list: string[]) => list.forEach((id) => assert.ok(!panel[cat].includes(id), `${cat} 에 ${id} 가 남음`));
  has("agents", ["hooks", "hooks-permit-note", "codex", "prompts-ctl-live", "prompts-ide-ext", "cli", "prompts-permit-auto"]);
  has("permit", ["prompts", "prompts-status", "prompts-agent-first", "prompts-wait", "prompts-wait-manual", "prompts-away", "prompts-always"]);
  lacks("permit", ["prompts-phone", "prompts-cmd-phone", "prompts-cmd-clear", "prompts-ctl-phone", "prompts-ctl-phone-confirm", "prompts-ctl-live", "prompts-ide-ext"]);
  has("delegate", ["image", "image-status", "image-toggle", "image-auto", "delegate", "delegate-codex-cfg", "delegate-auto", "usage"]);
  lacks("delegate", ["image-phone", "delegate-phone"]);
  has("phoneperm", ["phoneperm-reply", "phoneperm-prompts", "prompts-phone", "prompts-cmd-phone", "prompts-cmd-clear", "prompts-ctl-phone", "prompts-ctl-phone-confirm", "phoneperm-delegate", "image-phone", "delegate-phone", "phone-remote"]);
  has("login", ["login", "account"]);
  has("history", ["collect", "clear", "session-tidy", "tags"]);
  // 같은 항목이 두 범주 화면에 그려지지 않는다
  const where = new Map<string, string>();
  for (const [cat, list] of Object.entries(panel))
    for (const id of new Set(list)) {
      assert.ok(!where.has(id), `${id} 가 ${where.get(id)} 와 ${cat} 에 함께`);
      where.set(id, cat);
    }
  // 폰 권한 범주 머리
  const head = unescape(html.slice(html.indexOf('id="set-panel-phoneperm"'), html.indexOf('data-set-id="phoneperm-reply"')));
  assert.ok(head.includes("연결된 모든 폰에 함께 걸립니다") && head.includes("폰 연결 › 연결된 기기"));
  assert.ok(head.includes("상태를 읽는 중"), "읽기 전");
  // 허용 확인 카드의 폰 상태 줄 · 이미지/작업 위임 카드의 상태 줄
  const permit = unescape(html.slice(html.indexOf('id="set-panel-permit"'), html.indexOf('id="set-panel-delegate"')));
  assert.ok(permit.includes("폰에서 받기 — 허용 확인") && permit.includes("폰 권한에서 바꾸기"));
  const dlg = unescape(html.slice(html.indexOf('id="set-panel-delegate"'), html.indexOf('id="set-panel-skills"')));
  assert.equal(dlg.split("폰에서도 허용·거부: ").length - 1, 2, "이미지·작업 위임 카드에 하나씩");
});

test("폰 권한 범주 머리 — 상태 요약", () => {
  const go: string[] = [];
  const html = unescape(render(h(S.PhonePermHead, { d: perm(), alwaysOn: true, go: (id: string) => go.push(id) })));
  assert.ok(html.includes('폰 연결 켜짐 · 연결된 기기 2대 · 기기 관리 권한 1대 · 폰 답 받기 받는 중 · "항상 허용" 범위 "모두" 1대'), html);
  const off = unescape(render(h(S.PhonePermHead, { d: perm({ relay: relay({ paused: true, enabled: false }) }), alwaysOn: false })));
  assert.ok(off.includes("폰 연결 꺼짐") && off.includes("폰 답 받기 모두 멈춤") && off.includes('"항상 허용" 선택지 꺼짐'));
  assert.ok(!off.includes("<button"), "이동 길이 없으면 글자만");
  const bad = render(h(S.PhonePermHead, { d: perm({ relay: null, loadErr: "IPC 실패" }), alwaysOn: true }));
  assert.ok(bad.includes("폰 연결 정보를 읽지 못했습니다: IPC 실패"));
});

test("폰 연결 절([폰] 창과 같은 화면) — 연결·기기·알림·음성만, 폰 권한 스위치 없이 이동 길", () => {
  const html = unescape(render(h(S.PhoneSection, { toast: noop, preset: relay(), onGo: noop })));
  for (const s of ["폰 연결 켜기", "새 결과가 나오면 폰에 알림", "폰 음성 대화 기록 받기", "끝난 음성 대화를 다음 요청에 참고로 붙이기", "실행 중인 세션에 폰 답 넣기"]) assert.ok(html.includes(s), s);
  for (const s of ["폰 답 받기 모두 멈춤", "폰 답을 데스크톱에서 확인한 뒤 전달", "꺼진 세션은 백그라운드로 이어서 실행", "계정 기기 접속 허용", "원격으로 새 기기 들이기 허용", "QR 기기도 전권 세션으로", "기본 (계정 기기가 답 이상이면)"])
    assert.ok(!html.includes(s), `폰 연결 절에 남음: ${s}`);
  assert.ok(html.includes("폰 답 받기 받는 중") && html.includes("폰 권한 설정…"), "상태 한 줄 + 폰 권한으로");
  assert.ok(html.includes("폰 권한 › 원격 접속") && html.includes(">계정</button>"), "원격 접속 · 계정으로 가는 길");
  for (const id of ["phone-pair", "phone-devices", "phone-options", "phone-voice", "phone-channel"]) assert.ok(ids(html).includes(id), id);
  // 이동 길이 없으면(예전처럼 단독으로 쓰면) 링크를 그리지 않는다
  const bare = unescape(render(h(S.PhoneSection, { toast: noop, preset: relay({ paused: true }) })));
  assert.ok(bare.includes("폰 답 받기 모두 멈춤") && !bare.includes("폰 권한 설정…") && !bare.includes("폰 권한 › 원격 접속"), "상태는 보이고 링크는 없다");
});

test("폰 권한 카드 — 옮긴 스위치 · 직접 연결은 빌드에 있을 때만 · 읽기 전", () => {
  const reply = unescape(render(h(S.PermReplyCard, { d: perm(), a: acts })));
  for (const s of ["폰 답 받기 모두 멈춤", "폰 답을 데스크톱에서 확인한 뒤 전달", "꺼진 세션은 백그라운드로 이어서 실행 (Claude Code 는 claude --bg --resume"]) assert.ok(reply.includes(s), s);
  assert.deepEqual(ids(reply), ["phone-paused", "phone-confirm", "phone-bg-resume"]);
  const remote = unescape(render(h(S.PermRemoteCard, { d: perm(), a: acts })));
  assert.deepEqual(ids(remote), ["phone-remote-account", "phone-remote-link", "phone-remote-notify"]);
  assert.ok(remote.includes("계정 기기 접속 허용 (끄면 계정 기기만 모두 끊김 · QR 연결 기기는 그대로)") && remote.includes("원격으로 새 기기 들이기 허용"));
  const p2p = render(h(S.PermRemoteCard, { d: perm({ relay: relay({ remote: { ...relay().remote, p2p_build: true } }) }), a: acts }));
  assert.ok(ids(p2p).includes("phone-p2p"), "직접 연결 기능이 있는 빌드만");
  const dl = unescape(render(h(S.PermDelegateCard, { d: perm(), a: acts })));
  assert.deepEqual(ids(dl), ["image-phone", "delegate-phone"]);
  assert.match(dl, /<input type="checkbox" checked=""\/>이미지 위임 — 폰에서도 허용·거부 받기/);
  assert.match(dl, /<input type="checkbox"\/>작업 위임 — 폰에서도 허용·거부 받기/);
  assert.ok(dl.includes("기기 관리 권한") && dl.includes("거부만 할 수 있습니다"), "폰 허용 안내가 스위치와 함께 옮겨 왔다");
  const wait = unescape(render(h(S.PermReplyCard, { d: perm({ relay: null }), a: acts })));
  assert.ok(wait.includes("상태를 읽는 중") && !wait.includes("<input"));
  const err = unescape(render(h(S.PermRemoteCard, { d: perm({ err: { at: "remote", msg: "바꾸지 못했습니다" } }), a: acts })));
  assert.ok(err.includes("바꾸지 못했습니다"));
  assert.ok(!unescape(render(h(S.PermReplyCard, { d: perm({ err: { at: "remote", msg: "바꾸지 못했습니다" } }), a: acts }))).includes("바꾸지 못했습니다"), "오류는 그 카드에만");
});
