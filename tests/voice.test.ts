// 음성 대화 카드(0.13.0) 시험 — `npm test`.
// 1) 자리(src/voice.ts `placeNotes`): 요청 쌍 사이 시각 순 · 마지막 쌍 뒤는 끝 · 이전 요청을 다 받지 않았으면 가장 오래된 요청보다 앞선 노트는 그리지 않음
// 2) 컴포넌트를 Vite SSR 로 — 폰이 보낸 글은 서식 없는 글자로만(마크다운 링크·그림·HTML 이 만들어지지 않는다) · 접힌 카드의 머리·미리보기
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { canAttach, minutesText, placeNotes, refChip, REF_MAX, roleLabel, transcriptText, voiceRefCount } from "../src/voice.ts";
import type { VoiceNote, VoiceTurn } from "../src/api.ts";

const note = (id: number, started: string, o: Partial<VoiceNote> = {}): VoiceNote => ({
  id,
  device_name: "시험 폰",
  started_at: started,
  last_at: started,
  ended_at: started,
  updated_at: started,
  n_turns: 2,
  n_chars: 10,
  ref_state: "pending",
  ref_turn: null,
  ref_seq: null,
  done: true,
  preview: "첫 말",
  ...o,
});

const turns = [
  { id: 11, prompt_at: "2026-10-08T01:00:00.000Z" },
  { id: 12, prompt_at: "2026-10-08T02:00:00.000Z" },
  { id: 13, prompt_at: "2026-10-08T03:00:00.000Z" },
];

test("자리 — 시작 시각 뒤의 첫 요청 앞, 없으면 끝, 같은 자리는 시각 순", () => {
  const notes = [
    note(3, "2026-10-08T02:30:00.000Z"),
    note(1, "2026-10-08T01:30:00.000Z"),
    note(2, "2026-10-08T01:45:00.000Z"),
    note(4, "2026-10-08T04:00:00.000Z"),
    note(5, "2026-10-08T02:00:00.000Z"), // 요청과 같은 시각 — 그 요청 앞
  ];
  const p = placeNotes(turns, notes, true);
  assert.deepEqual(
    [...p.before.entries()].map(([k, v]) => [k, v.map((n) => n.id)]),
    [
      [12, [1, 2, 5]],
      [13, [3]],
    ],
  );
  assert.deepEqual(
    p.tail.map((n) => n.id),
    [4],
  );
});

test("자리 — 이전 요청을 다 받지 않았으면 가장 오래된 요청보다 앞선 노트는 그리지 않는다", () => {
  const early = note(9, "2026-10-08T00:10:00.000Z");
  assert.deepEqual(placeNotes(turns, [early], false).before.size, 0);
  assert.deepEqual(placeNotes(turns, [early], false).tail.length, 0);
  // 다 받았으면 첫 요청 앞
  assert.deepEqual(placeNotes(turns, [early], true).before.get(11)?.map((n) => n.id), [9]);
  // 요청이 하나도 없으면 끝에
  assert.deepEqual(placeNotes([], [early], false).tail.map((n) => n.id), [9]);
});

test("말한 쪽 · 길이 · 복사 글", () => {
  assert.deepEqual(["user", "assistant", "other", "x"].map(roleLabel), ["나", "음성 AI", "기타", "기타"]);
  assert.equal(minutesText("2026-10-08T01:00:00Z", "2026-10-08T01:00:59Z"), "1분 미만");
  assert.equal(minutesText("2026-10-08T01:00:00Z", "2026-10-08T01:02:29Z"), "2분");
  assert.equal(minutesText("2026-10-08T01:00:00Z", "2026-10-08T01:02:31Z"), "3분");
  assert.equal(minutesText("x", "y"), "1분 미만");
  const t: VoiceTurn[] = [
    { i: 0, role: "user", text: "로그인 시험 다시", ts: null },
    { i: 1, role: "assistant", text: "보낼게요\n둘째 줄", ts: null },
  ];
  assert.equal(transcriptText(t), "나: 로그인 시험 다시\n음성 AI: 보낼게요\n둘째 줄");
});

test("상태 칩 · 붙이기 단추 · 입력창 위 수", () => {
  assert.deepEqual(refChip({ done: false, ref_state: "pending", ref_seq: null }), { text: "진행 중", tone: "live" });
  assert.deepEqual(refChip({ done: true, ref_state: "pending", ref_seq: null }), { text: "다음 요청에 참고로 붙음", tone: "ref" });
  assert.deepEqual(refChip({ done: true, ref_state: "attached", ref_seq: 12 }), { text: "#12 에 붙임", tone: "ref" });
  assert.deepEqual(refChip({ done: true, ref_state: "attached", ref_seq: null }), { text: "요청에 붙임", tone: "ref" });
  assert.deepEqual(refChip({ done: true, ref_state: "skipped", ref_seq: null }), { text: "붙이지 않음", tone: "" });
  assert.deepEqual(refChip({ done: true, ref_state: "blocked", ref_seq: null }), { text: "막혀서 붙이지 않음", tone: "" });
  assert.equal(canAttach({ done: true, ref_state: "skipped" }), true);
  assert.equal(canAttach({ done: true, ref_state: "attached" }), true, "붙인 것도 다시 붙일 수 있다");
  assert.equal(canAttach({ done: true, ref_state: "pending" }), false);
  assert.equal(canAttach({ done: false, ref_state: "skipped" }), false, "진행 중에는 붙일 수 없다");
  const many = Array.from({ length: 5 }, (_, i) => note(i, "2026-10-08T01:00:00.000Z"));
  assert.equal(voiceRefCount(many), REF_MAX, "요청 하나에 셋까지");
  assert.equal(voiceRefCount([note(1, "x", { done: false }), note(2, "x", { ref_state: "attached" }), note(3, "x")]), 1);
});

test("문구 — '암호화 저장'처럼 PC DB 를 암호화한다고 읽히는 말이 화면·문서에 없다", () => {
  const ROOT_DIR = fileURLToPath(new URL("..", import.meta.url));
  const files: string[] = [];
  const walk = (d: string) => {
    for (const f of readdirSync(d)) {
      const p = join(d, f);
      if (statSync(p).isDirectory()) walk(p);
      else if (/\.(tsx?|css|md)$/.test(f)) files.push(p);
    }
  };
  walk(join(ROOT_DIR, "src"));
  walk(join(ROOT_DIR, "docs"));
  files.push(join(ROOT_DIR, "SECURITY.md"), join(ROOT_DIR, "README.md"));
  const banned = /암호화\s*(?:되어|해|하여|된\s*채)?\s*저장/;
  for (const f of files) {
    const s = readFileSync(f, "utf8");
    assert.ok(!banned.test(s), `${f}: ${s.match(banned)?.[0]}`);
  }
});

// ── 컴포넌트(Vite SSR) ─────────────────────────────────────────────────────

const ROOT = fileURLToPath(new URL("..", import.meta.url));
let vite: ViteDevServer;
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let V: Record<string, (p: unknown) => unknown>;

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
  V = (await vite.ssrLoadModule("/src/components/VoiceCard.tsx")) as Record<string, (p: unknown) => unknown>;
});
after(async () => {
  await vite?.close();
});

test("SSR — 받아쓰기는 서식 없는 글(링크·그림·HTML 을 만들지 않는다)", () => {
  const nasty: VoiceTurn[] = [
    { i: 0, role: "user", text: "[여기를 누르세요](https://example.invalid/x) ![그림](https://example.invalid/p.png)", ts: null },
    { i: 1, role: "assistant", text: "<b>굵게</b> <script>alert(1)</script> **별표**", ts: null },
  ];
  const html = render(h(V.VoiceTurns, { turns: nasty }));
  assert.ok(!/<a\b|<img\b|<b>|<script|<strong/.test(html), html);
  assert.ok(html.includes("[여기를 누르세요](https://example.invalid/x)"), "글자 그대로");
  assert.ok(html.includes("&lt;script&gt;"), "HTML 은 글자로");
  assert.ok(html.includes("**별표**"));
  assert.ok(html.includes(">나<") && html.includes(">음성 AI<"));
});

test("SSR — 접힌 카드: 머리 한 줄 · 미리보기 · 진행 중 표시", () => {
  const done = render(h(V.VoiceCard, { note: note(7, "2026-10-08T01:00:00.000Z", { n_turns: 12, last_at: "2026-10-08T01:05:10.000Z", preview: "첫 말 [링크](x)" }), toast: () => {} }));
  assert.ok(done.includes("음성 대화") && done.includes("12턴") && done.includes("5분") && done.includes("시험 폰"), done);
  assert.ok(done.includes("첫 말 [링크](x)") && !done.includes("<a "), "미리보기도 글자 그대로");
  assert.ok(!done.includes("진행 중") && done.includes("다음 요청에 참고로 붙음"));
  assert.ok(done.includes('aria-expanded="false"'));
  const live = render(h(V.VoiceCard, { note: note(8, "2026-10-08T01:00:00.000Z", { done: false, ended_at: null }), toast: () => {} }));
  assert.ok(live.includes("진행 중") && live.includes("voice-card live"), live);
  // 펼친 카드(받아 둔 턴)
  const open = render(h(V.VoiceCard, { note: note(9, "2026-10-08T01:00:00.000Z"), toast: () => {}, initialTurns: [{ i: 0, role: "user", text: "펼친 말", ts: null }] }));
  assert.ok(open.includes("펼친 말") && open.includes('aria-expanded="true"') && open.includes("복사"), open);
  // 펼친 카드의 단추 — 붙을 예정이면 [붙이지 않기], 아니면 [다음 요청에 붙이기] · 늘 [지우기]
  assert.ok(open.includes("붙이지 않기") && !open.includes("다음 요청에 붙이기") && open.includes("지우기"), open);
  const skipped = render(
    h(V.VoiceCard, { note: note(10, "2026-10-08T01:00:00.000Z", { ref_state: "skipped" }), toast: () => {}, initialTurns: [{ i: 0, role: "user", text: "말", ts: null }] }),
  );
  assert.ok(skipped.includes("다음 요청에 붙이기") && skipped.includes("붙이지 않음"), skipped);
  const attached = render(
    h(V.VoiceCard, { note: note(11, "2026-10-08T01:00:00.000Z", { ref_state: "attached", ref_seq: 4 }), toast: () => {}, initialTurns: [{ i: 0, role: "user", text: "말", ts: null }] }),
  );
  assert.ok(attached.includes("#4 에 붙임") && attached.includes("다음 요청에 붙이기") && !attached.includes("붙이지 않기"), attached);
});
