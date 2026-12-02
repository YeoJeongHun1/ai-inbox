// 스킬 카드(설정 › 스킬 탭) 시험 — `npm test`.
// 1) 규칙(src/skillPack.ts): 상태 글 · [적용하기] 글과 켜짐 · [제거] 켜짐 · 머리 표 · 결과 알림
// 2) 컴포넌트(Vite SSR): 설명 · 쓰는 기능 · SKILL.md 내용 · 도구별 상태 · 단추 / 다른 설정이 관리하는 카드는 단추 없이 안내만
// 3) 이름이 Rust 와 같다(명령 · 상태 값 · 색인 ↔ 화면 data-set-id) — 값은 가짜
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import { SKILL_STATE, applyButton, canRemove, cardBadge, opToast, stateText } from "../src/skillPack.ts";
import type { SkillCard } from "../src/api.ts";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
let vite: ViteDevServer;
let View: (p: unknown) => unknown;

const card = (o: Partial<SkillCard> = {}): SkillCard => ({
  name: "conoti-example",
  title: "예시 스킬",
  summary: "무엇을 해 주는지",
  uses: ["답 카드", "폰 알림"],
  gain: "덜 묻는다",
  caution: "형식만",
  body: "---\nname: conoti-example\ndescription: x\n---\n\n# 예시 <본문>\n",
  version: 1,
  managed: "pack",
  claude: "absent",
  codex: "absent",
  claude_dir: "/tmp/fake/.claude/skills/conoti-example",
  codex_dir: "/tmp/fake/.codex/skills/conoti-example",
  ...o,
});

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
  View = ((await vite.ssrLoadModule("/src/components/SkillsSection.tsx")) as Record<string, (p: unknown) => unknown>).SkillCardView;
});
after(async () => {
  await vite?.close();
});

test("[적용하기] — 상태별 글과 켜짐", () => {
  assert.deepEqual(applyButton(card()), { label: "적용하기", enabled: true });
  assert.deepEqual(applyButton(card({ claude: "installed", codex: "installed" })), { label: "적용됨", enabled: false });
  assert.deepEqual(applyButton(card({ claude: "installed", codex: "absent" })), { label: "나머지 도구에도 적용", enabled: true });
  assert.deepEqual(applyButton(card({ claude: "edited", codex: "installed" })), { label: "원본으로 다시 적용", enabled: true });
  assert.deepEqual(applyButton(card({ claude: "outdated", codex: "no_tool" })), { label: "새 판으로 적용", enabled: true });
  assert.deepEqual(applyButton(card({ claude: "newer", codex: "no_tool" })), { label: "새 판으로 적용", enabled: true });
  // 넣을 곳이 없음 — 도구가 없거나 남의 같은 이름 폴더뿐
  assert.equal(applyButton(card({ claude: "no_tool", codex: "no_tool" })).enabled, false);
  assert.equal(applyButton(card({ claude: "foreign", codex: "no_tool" })).enabled, false);
  assert.equal(applyButton(card({ claude: "foreign", codex: "absent" })).enabled, true, "다른 도구에는 넣을 수 있다");
  // 다른 설정이 관리하는 카드는 이 화면에서 넣지 않는다
  assert.equal(applyButton(card({ managed: "hooks", claude: "absent" })).enabled, false);
});

test("[제거] — 우리 사본이 있을 때만 · 남의 폴더만 있으면 꺼짐", () => {
  assert.equal(canRemove(card()), false);
  assert.equal(canRemove(card({ claude: "installed" })), true);
  assert.equal(canRemove(card({ codex: "edited" })), true);
  assert.equal(canRemove(card({ claude: "outdated" })), true);
  assert.equal(canRemove(card({ claude: "foreign", codex: "no_tool" })), false);
  assert.equal(canRemove(card({ managed: "image", claude: "installed" })), false);
});

test("머리 표 — 적용됨 · 일부 · 확인 필요 · 안 됨 · 도구 없음", () => {
  assert.deepEqual(cardBadge(card({ claude: "installed", codex: "installed" })), { text: "적용됨", tone: "ok" });
  assert.deepEqual(cardBadge(card({ claude: "installed", codex: "no_tool" })), { text: "적용됨", tone: "ok" });
  assert.deepEqual(cardBadge(card({ claude: "installed", codex: "n/a" })), { text: "적용됨", tone: "ok" });
  assert.deepEqual(cardBadge(card({ claude: "installed", codex: "absent" })), { text: "일부 적용", tone: "warn" });
  assert.deepEqual(cardBadge(card({ claude: "edited", codex: "installed" })), { text: "확인 필요", tone: "warn" });
  assert.deepEqual(cardBadge(card({ claude: "foreign", codex: "absent" })), { text: "확인 필요", tone: "warn" });
  assert.deepEqual(cardBadge(card()), { text: "적용 안 됨", tone: "off" });
  assert.deepEqual(cardBadge(card({ claude: "no_tool", codex: "no_tool" })), { text: "도구 없음", tone: "off" });
});

test("결과 알림 — 넣은 도구 · 백업 수 · 남의 폴더 · 실패", () => {
  assert.equal(
    opToast("예시 스킬", "apply", { name: "x", claude: "installed", codex: "installed", backups: [] }),
    "예시 스킬 — Claude Code·Codex 에 넣었습니다(새로 여는 세션부터)",
  );
  assert.equal(
    opToast("예시 스킬", "apply", { name: "x", claude: "installed", codex: "foreign", backups: ["/d/skill-backups/a.md"] }),
    "예시 스킬 — Claude Code 에 넣었습니다(새로 여는 세션부터) · 고친 사본 1개를 데이터 폴더 skill-backups 에 백업했습니다 · Codex 는 같은 이름의 다른 스킬이 있어 그대로 두었습니다",
  );
  assert.equal(opToast("예시 스킬", "apply", { name: "x", claude: "error", codex: "no_tool", backups: [] }), "예시 스킬 — 넣은 도구가 없습니다 · Claude Code 에는 쓰지 못했습니다");
  assert.equal(opToast("예시 스킬", "remove", { name: "x", claude: "absent", codex: "no_tool", backups: [] }), "예시 스킬 — 뺐습니다");
  assert.equal(stateText("모르는 값"), "모르는 값", "모르는 상태는 그대로");
});

test("SSR — 묶음 카드: 설명·기능·내용·상태·단추 / 관리 카드: 안내만", () => {
  const html = render(h(View, { card: card({ claude: "installed", codex: "edited" }), busy: null, onApply: () => {}, onRemove: () => {} }));
  assert.match(html, /<li class="skill-card">/);
  assert.match(html, /<strong>예시 스킬<\/strong><code>conoti-example<\/code>/);
  assert.match(html, /<span class="skill-badge warn">확인 필요<\/span>/);
  assert.match(html, /<dt>쓰는 기능<\/dt><dd>답 카드 · 폰 알림<\/dd>/);
  assert.match(html, /<dd class="ok" title="\/tmp\/fake\/.claude\/skills\/conoti-example">설치됨<\/dd>/);
  assert.match(html, /<dd title="\/tmp\/fake\/.codex\/skills\/conoti-example">고친 사본 — 적용하면 백업 뒤 원본으로<\/dd>/);
  assert.match(html, /<details class="skill-md"><summary>SKILL.md 내용 보기 \(판 1\)<\/summary><pre>---\nname: conoti-example\n/);
  assert.ok(html.includes("# 예시 &lt;본문&gt;"), "본문은 글로(마크업으로 풀지 않는다)");
  assert.match(html, /<button class="btn primary">원본으로 다시 적용<\/button><button class="btn">제거<\/button>/);
  // 다른 카드가 처리 중이면 모든 단추가 잠긴다
  const busy = render(h(View, { card: card(), busy: "other", onApply: () => {}, onRemove: () => {} }));
  assert.match(busy, /<button class="btn primary" disabled="">적용하기<\/button><button class="btn" disabled="">제거<\/button>/);
  const mine = render(h(View, { card: card(), busy: "conoti-example", onApply: () => {}, onRemove: () => {} }));
  assert.match(mine, />처리 중…<\/button>/);
  const managed = render(h(View, { card: card({ managed: "hooks", claude: "installed", codex: "absent" }), busy: null, onApply: () => {}, onRemove: () => {} }));
  assert.match(managed, /<li class="skill-card managed">/);
  assert.ok(!managed.includes("<button"), "관리 카드에는 단추가 없다");
  assert.match(managed, /Claude Code 훅/);
});

test("이름이 Rust 와 같다 — 명령 · 상태 값 · 색인 ↔ 화면", () => {
  const lib = read("src-tauri/src/lib.rs");
  const rs = read("src-tauri/src/skill_pack.rs");
  const api = read("src/api.ts");
  for (const cmd of ["skill_pack_list", "skill_pack_apply", "skill_pack_remove"]) {
    assert.ok(lib.includes(`skill_pack::${cmd},`), `등록 ${cmd}`);
    assert.ok(rs.includes(`pub fn ${cmd}(`), `Rust ${cmd}`);
    assert.ok(api.includes(`("${cmd}"`), `api ${cmd}`);
  }
  // Rust 상태 값마다 화면 글이 있다
  for (const st of ["no_tool", "absent", "installed", "outdated", "newer", "edited", "foreign", "error", "n/a"]) {
    assert.ok(rs.includes(`"${st}"`), `Rust 상태 ${st}`);
    assert.ok(st in SKILL_STATE, `화면 글 ${st}`);
  }
  for (const m of ['managed: "pack"', 'managed: "hooks"', 'managed: "image"']) assert.ok(rs.includes(m), m);
  // 색인 ↔ 화면
  const idx = read("src/settingsIndex.ts");
  const ui = read("src/components/SkillsSection.tsx");
  assert.ok(idx.includes('id: "skills",\n    cat: "skills"'), "스킬 블록은 자기 탭(스킬)에");
  for (const id of ["skills-list", "skills-backup"]) {
    assert.ok(idx.includes(`id: "${id}"`), `색인 ${id}`);
    assert.ok(ui.includes(`data-set-id="${id}"`), `화면 ${id}`);
  }
  assert.ok(read("src/components/Settings.tsx").includes("skills: () => <SkillsSection toast={toast} />"));
  // 문구가 사실과 맞는다 — 권한을 넓히지 않고 settings.json 을 고치지 않는다(Rust 시험이 allowed-tools 없음을 지킨다)
  assert.match(ui, /도구 권한을 넓히지 않고\(허용 도구 목록 없음\), <code>settings\.json<\/code> 도 고치지 않습니다/);
  assert.ok(rs.includes(`pub const BACKUP_DIR: &str = "skill-backups";`) && ui.includes("skill-backups"));
  assert.ok(rs.includes('use crate::skill::MARKER;') && ui.includes(".conoti-ai-skill"));
});
