// 작업 위임(Claude ↔ Codex) 화면 — 실제 컴포넌트를 Vite SSR 로 읽어 서버 렌더한다(새 의존성 없음 · `npm test`).
// 1) 대기 요청이 없으면 그리지 않는다 2) 방향·세션·범위·작업 글·첨부·정책 추천·실행·과금·전송 고지를 보이고, 게이트에 걸리면 [허용]이 꺼진다
// 3) 쓰기 범위는 더 강한 표시 · Codex 요청은 "확인 안 됨" 4) 띠·정책 한 줄·항상 허용 문구 규칙 5) 설정 색인에 블록·항목이 있다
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
let Dialog: (p: unknown) => unknown;
let Bar: (p: unknown) => unknown;
let AutoDlg: (p: unknown) => unknown;
let Section: (p: unknown) => unknown;
let D: Record<string, any>;
let BLOCKS: { id: string; cat: string; subs: { id: string }[] }[];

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
  Dialog = (await vite.ssrLoadModule("/src/components/DelegateRequestDialog.tsx")).DelegateRequestDialog;
  const DS = await vite.ssrLoadModule("/src/components/DelegateSettings.tsx");
  Bar = DS.DelegateAutoBarView;
  Section = DS.DelegateSection;
  AutoDlg = DS.DelegateAutoDialog;
  D = await vite.ssrLoadModule("/src/delegate.ts");
  BLOCKS = (await vite.ssrLoadModule("/src/settingsIndex.ts")).SETTINGS_BLOCKS;
});
after(async () => {
  await vite?.close();
});

const job = (o: Record<string, unknown>) => ({
  id: "0123456789abcdef", from: "claude", to: "codex", session_id: "sess-x", session_name: "리뷰 세션", verified: true, folder: "proj",
  kind: "review", kind_label: "긴 검토", scope: "text", scope_note: "글만 — 위임받은 쪽은 도구·파일·명령·네트워크를 쓰지 못하고 글로만 답합니다.",
  task: "이 diff 를 검토해\n문제만 목록으로", context: "", files: [], effort: "medium", limit_min: 10, state: "pending", created_ms: Date.now(),
  result: null, out_files: [], error: null, notify: "", gate: null, billing: "ChatGPT 구독 사용량에서 차감됩니다", route: "Codex CLI 새 작업(저장 안 함) · 읽기 전용",
  privacy: "작업 글·자료·첨부 파일 내용이 OpenAI(Codex)로 전송됩니다.", policy: { best: "codex", for_caller: "delegate", rule: "kind", reasons: ["종류", "긴 코드·문서 검토는 Codex 쪽에 맡기는 규칙"] },
  ...o,
});
const noop = () => {};
const draw = (jobs: unknown[]) => render(h(Dialog, { jobs, toast: noop, onChanged: noop }));

test("대기 요청이 없으면 그리지 않는다", () => {
  assert.equal(draw([]), "");
  assert.equal(draw([job({ state: "done", notify: "delivered" })]), "");
  assert.equal(draw([job({ state: "done", notify: "file" })]), "", "Codex 요청의 결과(파일로만)는 다시 보내기 대상이 아니다");
});

test("방향·세션·범위·작업 글 전문·정책 추천·실행·과금·전송 고지를 보이고 [허용]은 켜져 있다", () => {
  const html = draw([job({})]);
  for (const s of ["작업 위임 요청 · Claude → Codex", "리뷰 세션", "이 diff 를 검토해\n문제만 목록으로", "긴 검토", "추천: Codex 에 맡기기", "Codex CLI 새 작업", "ChatGPT 구독", "OpenAI(Codex)로 전송", "글만", "제한 시간 10분"]) {
    assert.ok(html.includes(s), s);
  }
  assert.match(html, /<button class="btn primary"(?![^>]*disabled)[^>]*>허용 — 실행<\/button>/);
  assert.ok(html.includes('role="dialog"') && html.includes('aria-modal="true"'));
});

test("게이트에 걸리면 [허용]이 꺼지고 까닭을 보인다 · 개인정보 꼴·자동 선택 메모를 보인다", () => {
  const html = draw([job({ gate: "Codex 가 API 키로 로그인돼 있어", pii: "작업 글(email)", pick_note: "분담 자동 선택이 꺼져 있어 요청대로" })]);
  assert.match(html, /<button class="btn primary"[^>]*disabled[^>]*>허용 — 실행<\/button>/);
  assert.ok(html.includes("API 키로 로그인") && html.includes("개인정보·경로·주소처럼 보이는 글: 작업 글(email)") && html.includes("분담 자동 선택이 꺼져"));
});

test("Codex 요청은 확인 안 됨 · 쓰기 범위는 더 강한 표시 · 첨부는 목록과 크기", () => {
  const html = draw([
    job({ from: "codex", to: "claude", verified: false, session_name: "Codex 세션(확인 안 됨) · proj", scope: "write", scope_note: "쓰기 — 이 PC 에서만 허용", files: [{ path: "src/a.rs", bytes: 2048, sha256: "x", text: "fn a(){}" }] }),
  ]);
  assert.ok(html.includes("Codex → Claude") && html.includes("스레드를 알려 주지 않아"));
  assert.ok(html.includes("dlg-req write") && html.includes("파일로 받기(앱이 결과 폴더에 만듦)"));
  assert.match(html, /<button class="btn danger"[^>]*>허용 — 실행<\/button>/, "쓰기 범위의 허용은 위험 버튼");
  assert.ok(html.includes("<code>src/a.rs</code> · 2.0 KiB"));
  assert.ok(!html.includes("fn a(){}"), "첨부 내용은 [내용 보기]를 눌러야 보인다");
});

test("세션에 전하지 못한 결과는 대기 요청이 없을 때만 [다시 보내기]·[닫기]", () => {
  const held = job({ state: "done", notify: "held", result: "/d/attachments/delegate/0123/result.md" });
  const html = draw([held]);
  assert.ok(html.includes("작업 위임 결과를 세션에 전하지 못했습니다") && html.includes("result.md") && html.includes("다시 보내기"));
  assert.ok(draw([held, job({ id: "1111111111111111" })]).includes("허용 — 실행"), "대기 요청이 먼저");
});

test("Codex 대화에 넣지 않은 결과는 까닭을 보이고, 넣을 수 없는 대화면 [다시 보내기]가 없다", () => {
  const base = { from: "codex", to: "claude", verified: false, session_name: "Codex 세션(확인 안 됨) · proj", state: "done", notify: "held", result: "/d/r.md" };
  const desk = draw([job({ ...base, resend_ok: false, hold_note: "Codex 데스크톱 앱 대화에는 결과 알림을 넣지 않습니다(대기열을 가져가는지 확인 전) — 결과 파일로 확인하세요" })]);
  assert.ok(desk.includes("데스크톱 앱 대화에는 결과 알림을 넣지 않습니다") && desk.includes("r.md"));
  assert.ok(!desk.includes("다시 보내기") && desk.includes("닫기"), "다시 보낼 수 없는 대화");
  const shut = draw([job({ ...base, resend_ok: true, hold_note: "요청한 Codex 대화가 닫혀 있어 넣지 않았습니다(이어서 실행하지 않음)" })]);
  assert.ok(shut.includes("닫혀 있어") && shut.includes("다시 보내기"));
  assert.ok(shut.includes("확인 안 된 요청으로 판단하세요"), "요청 단계의 미확인 경고는 그대로");
  assert.equal(draw([job({ ...base, notify: "seen" })]), "", "받은 결과는 그리지 않는다");
  assert.equal(draw([job({ ...base, notify: "left" })]), "", "대기열에 남은 결과는 다시 보내기 대상이 아니다");
});

test("띠·정책 한 줄·바이트·항상 허용 문구", () => {
  const band = D.delegateBand([job({}), job({ id: "2222222222222222", state: "approved" })]);
  assert.equal(band.length, 1);
  assert.equal(band[0].key, "dlg:0123456789abcdef");
  assert.ok(D.isDelegateKey("dlg:x") && !D.isDelegateKey("img:x") && !D.isDelegateKey("p:1"));
  assert.equal(D.policyLine({ best: "claude", for_caller: "self", reasons: ["r1", "근거"] }, "claude"), "추천: 요청한 쪽(Claude)이 직접 — 근거");
  assert.equal(D.policyLine({ best: null, for_caller: null, reasons: ["Codex 의 남은 사용량 값이 없어 추천하지 않습니다"] }, "claude"), "추천 없음 — Codex 의 남은 사용량 값이 없어 추천하지 않습니다");
  assert.equal(D.policyLine(undefined, "codex"), "추천 기록 없음");
  assert.equal(D.bytesText(820), "820 B");
  assert.equal(D.bytesText(200 * 1024), "200 KiB");
  const st = { on: true, paused: null, all: false, files: true, session_name: "리뷰", until_ms: 10 * 60_000, used_today: 1, cap: 5, span: "1h", burst_n: 5, burst_min: 10, pause_text: null };
  assert.equal(D.dautoBarLine(st, 0), "작업 항상 허용 켜짐 — 리뷰 세션 · 글·파일 · 10분 남음 · 오늘 자동 1/5");
  assert.ok(D.dautoBarLine({ ...st, paused: "burst" }, 0).includes("10분 안 자동 처리가 5회"));
  assert.equal(D.dautoBarLine({ ...st, on: false }, 0), "");
  const base = { all: false, sessionId: "s", typed: "작업 항상 허용", phrase: "작업 항상 허용", warned: true, busy: false };
  assert.ok(D.canEnableDelegate(base));
  assert.ok(!D.canEnableDelegate({ ...base, typed: "항상 허용" }), "이미지 문구로는 안 된다");
  assert.ok(!D.canEnableDelegate({ ...base, sessionId: "" }));
  assert.ok(!D.canEnableDelegate({ ...base, warned: false }));
  const bar = render(h(Bar, { status: st, now: 0, onOff: noop, onOpen: noop }));
  assert.ok(bar.includes("auto-bar dlg") && bar.includes("끄기"));
  assert.equal(render(h(Bar, { status: { ...st, on: false }, now: 0, onOff: noop, onOpen: noop })), "");
});

test("설정 검색 색인에 작업 위임 블록과 항목이 있다(위임·사용량 · 폰 허용은 폰 권한)", () => {
  const b = BLOCKS.find((x) => x.id === "delegate");
  assert.ok(b && b.cat === "delegate");
  for (const id of ["delegate-status", "delegate-claude", "delegate-codex", "delegate-codex-cfg", "delegate-codex-notify", "delegate-rules", "delegate-recommend", "delegate-autopick", "delegate-auto", "delegate-limits"]) {
    assert.ok(b!.subs.some((s) => s.id === id), id);
  }
  assert.ok(!b!.subs.some((s) => s.id === "delegate-phone"), "폰 허용 스위치는 작업 위임 카드에 없다");
  const perm = BLOCKS.find((x) => x.id === "phoneperm-delegate");
  assert.ok(perm && perm.cat === "phoneperm" && perm.subs.some((s) => s.id === "delegate-phone"));
});

test("작업 항상 허용 — 무기한·무제한·과속 방지 끄기 선택지와 경고 · 띠 표시", () => {
  const warn = {
    strong: ["작업 위임은 이미지보다 위험합니다: …"],
    loose: [
      "무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다(고른 범위 안 — 개인정보·경로 꼴 검사, 세션 확인, 하루 실행 상한 20회는 그대로입니다).",
      "과속 방지 끄기: 짧은 시간에 요청이 몰려도 멈추지 않습니다. 루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다.",
    ],
    lines: ["켜 두는 동안 …"],
    limits: "무기한 — [끄기]를 누르거나 앱을 끌 때까지 켜져 있습니다.",
    phrase: "작업 항상 허용",
  };
  const props = { preset: { warning: warn, sessions: [] }, onClose: noop, onEnabled: noop, toast: noop };
  // 기본: 선택지는 보이지만 고르지 않은 상태 — 경고 줄·과속 경고 없음
  const plain = render(h(AutoDlg, props));
  for (const s of ["1시간", "8시간", "무기한([끄기]를 누를 때까지)", ">무제한<", "과속 방지 끄기"]) assert.ok(plain.includes(s), s);
  assert.ok(!plain.includes("auto-rate-warn") && !plain.includes("auto-warn-loose") && !plain.includes("auto-loose-note"), "고르기 전엔 추가 경고 없음");
  assert.match(plain, /<option value="5" selected="">5회<\/option>/, "기본 상한 5 그대로");
  // 셋 다 고름: 눈에 띄는 경고(과속 · 무기한·무제한) + Rust 경고 줄 · 문구 전에는 켜기 꺼짐
  const loose = render(h(AutoDlg, { ...props, initial: { span: "forever", cap: "none", rateOff: true } }));
  assert.ok(loose.includes("auto-rate-warn") && loose.includes("루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다"));
  assert.ok(loose.includes("auto-loose-note") && loose.includes("무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다"));
  for (const l of warn.loose) assert.ok(loose.includes(l), l);
  assert.match(loose, /<option value="none" selected="">무제한<\/option>/);
  assert.match(loose, /<button class="btn danger" disabled=""[^>]*>작업 항상 허용 켜기<\/button>/);
  // 띠·상태 한 줄: 무기한 · 무제한 · 과속 방지 꺼짐 — NaN 없음
  const st = { on: true, paused: null, all: true, files: false, session_name: "", until_ms: null, used_today: 7, cap: null, rate_off: true, span: "forever", burst_n: 5, burst_min: 10, pause_text: null };
  assert.equal(D.dautoBarLine(st, 0), "작업 항상 허용 켜짐 — 모든 세션 · 글만 · 무기한 · 오늘 자동 7/무제한 · 과속 방지 꺼짐");
  assert.equal(D.dautoStatusLine(st, 0), "켜짐 — 모든 세션 · 글만 · 무기한([끄기]를 누를 때까지) · 오늘 자동 7/무제한 · 과속 방지 꺼짐");
  const bar = render(h(Bar, { status: st, now: Date.now(), onOff: noop, onOpen: noop }));
  assert.ok(bar.includes("과속 방지 꺼짐") && bar.includes(">끄기<") && !bar.includes("NaN"));
});

test("Codex 설정 파일 보호 — 켜기 옆 경고·확인 문구·사본 위치·끈 뒤 안내(내용 없이 이름·줄 수만)", () => {
  const html = render(h(Section, { toast: () => {} }));
  assert.ok(html.includes("Codex CLI 가 설정 파일의 MCP 절을 다시 써 주석·서식이 바뀔 수 있습니다. 켜기 전에 사본을 남깁니다."), "켜기 옆 경고는 늘 보인다");
  // 폰 허용은 폰 권한 한 곳 — 작업 위임 카드에는 상태 한 줄과 이동만(스위치 없음)
  assert.ok(!html.includes('data-set-id="delegate-phone"') && html.includes("폰에서도 허용·거부: 확인 중"));
  const on = render(h(Section, { toast: () => {}, phone: true, go: () => {} }));
  assert.ok(on.includes("폰에서도 허용·거부: 켜짐") && on.includes("폰 권한에서 바꾸기"));
  assert.ok(html.includes('data-set-id="delegate-codex-cfg"'));
  const C = D.CODEX_CFG_TEXT;
  assert.ok(C.confirm.includes("MCP 절을 다시 써 주석·서식이 바뀔 수 있습니다") && C.confirm.includes("켜기 전에 사본을 남깁니다") && C.confirm.includes("되돌리지 않습니다"));
  assert.equal(C.where("/d/config-backups", 2, 5), "사본 저장 위치: /d/config-backups (최근 5개까지 · 지금 2개 · 본인만 읽기)");
  assert.equal(D.codexCfgNoteLine(null), "");
  assert.equal(D.codexCfgNoteLine({ ev: "saved", file: "codex-config-20261012-063045-123Z-add.toml", lines: 0 }), "켜기 전 설정 파일 사본: codex-config-20261012-063045-123Z-add.toml");
  assert.equal(D.codexCfgNoteLine({ ev: "saved", file: null, lines: 0 }), "");
  const diff = D.codexCfgNoteLine({ ev: "differs", file: "codex-config-a-add.toml", lines: 5 });
  assert.ok(diff.includes("5줄") && diff.includes("codex-config-a-add.toml") && diff.includes("되돌리지 않습니다"));
  assert.ok(D.codexCfgNoteLine({ ev: "differs", file: null, lines: 0 }).includes("여러 줄"));
  assert.ok(D.codexCfgNoteLine({ ev: "backup_failed", file: null, lines: 0 }).includes("바꾸지 않았습니다"));
});
