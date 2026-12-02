// 명령 팔레트(⌘K) 거르기 — 표본 벡터(tests/fixtures/palette-vectors.jsonl) · 초성 · 개수·자르기 · 400세션 측정
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { choseong, composingEnter, GROUP_CAP, preparePalette, searchPalette, stepActive, trailingAlternatives, type PaletteHit, type Seg } from "../src/palette.ts";
import { bodyItem, commandItems, PALETTE_COMMANDS, sessionItems, settingItems, type SessionLike } from "../src/paletteItems.ts";
import { SETTINGS_ENTRIES, catLabel, type SettingsCat } from "../src/settingsIndex.ts";

const sess = (id: string, name: string, project: string | null, branch: string | null, preview: string, ask: string | null = null): SessionLike => ({
  id,
  name,
  project_name: project,
  git_branch: branch,
  last_preview: preview,
  last_ask: ask,
});

const SESSIONS: SessionLike[] = [
  sess("a", "세션 정리 기능", "ai-inbox", "main", "정리 규칙을 고쳤습니다"),
  sess("b", "설정 화면 개편", "ai-inbox", "feat/settings", "탭을 나눴고 시험이 통과했습니다"),
  sess("c", "Orbit 검토", "orbit-demo", null, "팔레트 속도는 0.6초였습니다", "다음 단계로 갈까요?"),
  sess("d", "결제 오류 수정", "conoti-api", "fix/pay", "영수증 검증 실패를 고침"),
  sess("e", "달걀 요리 메모", null, null, "삶는 시간"),
  sess("f", "주간 회의", null, null, "결제 화면 이야기"),
  sess("g", "읽기 시험", "한글폴더".normalize("NFD"), null, "—"),
];
const cat = (c: string) => catLabel(c as SettingsCat);
const ITEMS = [...commandItems({ pinned: false }), ...sessionItems(SESSIONS), ...settingItems(SETTINGS_ENTRIES, cat, { p2p: false })];
const PREP = preparePalette(ITEMS);

const text = (segs: Seg[]) => segs.map((s) => s.text).join("");
const marks = (segs: Seg[]) => segs.filter((s) => s.hit).map((s) => s.text);

interface Vec {
  note: string;
  q: string;
  has?: string[];
  not?: string[];
  mark?: Record<string, string>;
  snippet?: string[];
  via?: string[];
  before?: [string, string][];
  total?: number;
}

const VECTORS: Vec[] = readFileSync(new URL("./fixtures/palette-vectors.jsonl", import.meta.url), "utf8")
  .split("\n")
  .filter((l) => l.trim())
  .map((l) => JSON.parse(l));

for (const v of VECTORS) {
  test(`벡터: ${v.note} — "${v.q}"`, () => {
    const r = searchPalette(PREP, v.q, bodyItem);
    const keys = r.flat.map((h) => h.item.key);
    const hit = (k: string): PaletteHit => {
      const h = r.flat.find((x) => x.item.key === k);
      assert.ok(h, `${k} 가 결과에 있어야 한다 (결과: ${keys.slice(0, 12).join(", ")})`);
      return h!;
    };
    for (const k of v.has ?? []) hit(k);
    for (const k of v.not ?? []) assert.ok(!keys.includes(k), `${k} 는 없어야 한다`);
    for (const [k, m] of Object.entries(v.mark ?? {})) assert.ok(marks(hit(k).title).includes(m), `${k} 제목 강조 = ${m} (실제 ${JSON.stringify(marks(hit(k).title))})`);
    for (const k of v.snippet ?? []) {
      const h = hit(k);
      assert.ok(h.snippet && h.snippet.some((s) => s.hit), `${k} 본문 조각에 강조가 있어야 한다`);
    }
    for (const k of v.via ?? []) assert.ok(hit(k).via.length > 0, `${k} 는 동의어로 맞았다`);
    for (const [a, b] of v.before ?? []) assert.ok(keys.indexOf(a) < keys.indexOf(b), `${a} 가 ${b} 보다 먼저`);
    if (v.total !== undefined) assert.equal(r.total, v.total);
    // 강조 조각을 이으면 원래 제목(NFC) 그대로다
    for (const h of r.flat) assert.equal(text(h.title), h.item.title.normalize("NFC"));
  });
}

test("초성 · 받침 다른 읽기", () => {
  assert.equal(choseong("세션 정리"), "ㅅㅅ ㅈㄹ");
  assert.equal(choseong("a1 한"), "a1 ㅎ");
  assert.deepEqual(trailingAlternatives("셋"), ["세ㅅ"]);
  assert.deepEqual(trailingAlternatives("닭"), ["달ㄱ"]);
  assert.deepEqual(trailingAlternatives("세"), []);
  assert.deepEqual(trailingAlternatives("abc"), []);
  assert.deepEqual(trailingAlternatives(""), []);
});

test("명령·설정·세션 합쳐 50개 넘게 찾을 수 있다 · 설정 항목은 settingsIndex 그대로", () => {
  const settings = settingItems(SETTINGS_ENTRIES, cat, { p2p: false });
  assert.ok(settings.length >= 50, `설정 ${settings.length}`);
  assert.ok(commandItems(null).length + settings.length >= 50);
  assert.ok(settingItems(SETTINGS_ENTRIES, cat, { p2p: true }).length >= settings.length, "직접 연결 빌드는 그 항목까지");
  const ids = new Set(SETTINGS_ENTRIES.map((e) => e.id));
  for (const s of settings) assert.ok(ids.has(s.key.slice(4)), s.key);
});

test("열린 세션이 없으면 세션 명령은 빠지고, 고정 여부에 따라 고정/풀기 하나만", () => {
  const none = commandItems(null).map((c) => c.key);
  assert.ok(!none.includes("c:session-pin") && !none.includes("c:focus-input"));
  const unpinned = commandItems({ pinned: false }).map((c) => c.key);
  assert.ok(unpinned.includes("c:session-pin") && !unpinned.includes("c:session-unpin"));
  const pinned = commandItems({ pinned: true }).map((c) => c.key);
  assert.ok(pinned.includes("c:session-unpin") && !pinned.includes("c:session-pin"));
  assert.equal(new Set(PALETTE_COMMANDS.map((c) => c.id)).size, PALETTE_COMMANDS.length, "명령 id 중복 없음");
});

test("본문까지 찾기 줄은 맨 끝 · 개수에 넣지 않는다 · 묶음 자르기", () => {
  const many = preparePalette(sessionItems(Array.from({ length: 100 }, (_, i) => sess(`m${i}`, `세션 ${i}`, null, null, ""))));
  const r = searchPalette(many, "세션", bodyItem);
  assert.equal(r.total, 100);
  const g = r.groups.find((x) => x.kind === "session")!;
  assert.equal(g.hits.length, GROUP_CAP.session);
  assert.equal(g.total, 100);
  assert.equal(r.flat[r.flat.length - 1].item.key, "body");
  assert.equal(searchPalette(many, "  ", bodyItem).flat.some((h) => h.item.key === "body"), false, "빈 질의엔 없다");
});

test("↑↓ 는 끝에서 돈다 · 조합 중 Enter 는 실행하지 않는다", () => {
  assert.equal(stepActive(0, 3, -1), 2);
  assert.equal(stepActive(2, 3, 1), 0);
  assert.equal(stepActive(1, 3, 1), 2);
  assert.equal(stepActive(0, 0, 1), 0);
  assert.equal(composingEnter({ key: "Enter", isComposing: true }), true);
  assert.equal(composingEnter({ key: "Enter", keyCode: 229 }), true);
  assert.equal(composingEnter({ key: "Enter", isComposing: false, keyCode: 13 }), false);
});

test("400세션 측정 — 준비 1번 + 글자마다 거르기", (t) => {
  const words = ["세션", "정리", "설정", "화면", "결제", "오류", "Orbit", "비교", "팔레트", "시험", "배포", "로그", "알림", "폰", "연결", "태그"];
  const pick = (i: number, k: number) => words[(i * 7 + k * 3) % words.length];
  const big: SessionLike[] = Array.from({ length: 400 }, (_, i) =>
    sess(
      `x${i}`,
      `${pick(i, 0)} ${pick(i, 1)} 작업 ${i}`,
      `project-${i % 23}`,
      i % 3 ? `feat/${pick(i, 2)}-${i}` : "main",
      `${pick(i, 3)}을 고쳤고 ${pick(i, 4)} 시험이 통과했습니다. 다음은 ${pick(i, 5)} 입니다. `.repeat(2).slice(0, 120),
      i % 9 === 0 ? `${pick(i, 6)} 할까요?` : null,
    ),
  );
  const items = [...commandItems({ pinned: false }), ...sessionItems(big), ...settingItems(SETTINGS_ENTRIES, cat, { p2p: true })];
  const t0 = performance.now();
  const prep = preparePalette(items);
  const prepMs = performance.now() - t0;
  // 한글 2벌식으로 "세션 정리" · "설정 알림" 을 칠 때 입력칸에 차례로 보이는 글 + 초성 + 본문 낱말
  const typing = ["ㅅ", "세", "셋", "세셔", "세션", "세션 ", "세션 ㅈ", "세션 정", "세션 정리", "ㅅ", "서", "설", "설ㅈ", "설저", "설정", "설정 ㅇ", "설정 아", "설정 알", "설정 알림", "ㅅㅈ", "통과", "project-7", "zzz"];
  const times: number[] = [];
  for (let round = 0; round < 20; round++) {
    for (const q of typing) {
      const a = performance.now();
      searchPalette(prep, q, bodyItem);
      times.push(performance.now() - a);
    }
  }
  times.sort((a, b) => a - b);
  const avg = times.reduce((s, x) => s + x, 0) / times.length;
  const p95 = times[Math.floor(times.length * 0.95)];
  const max = times[times.length - 1];
  t.diagnostic(`항목 ${items.length}개(세션 400) · 준비 ${prepMs.toFixed(1)}ms · 거르기 평균 ${avg.toFixed(2)}ms · p95 ${p95.toFixed(2)}ms · 최대 ${max.toFixed(2)}ms (${times.length}회)`);
  // 목표 응답 시간 0.8초 — 코노티는 로컬이라 글자당 50ms 안(넉넉히 잡은 상한, 실제는 훨씬 작다)
  assert.ok(prepMs < 200, `준비 ${prepMs}ms`);
  assert.ok(p95 < 50, `p95 ${p95}ms`);
});
