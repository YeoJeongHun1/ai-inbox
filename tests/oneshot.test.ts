// 1회성 요청(codex exec · claude -p) 처리 설정 — `npm test`.
// 1) 화면 선택지 = 앱 쪽 허용 값(0·1·2) · 기본 1(알림만) · 키 이름이 Rust(`src-tauri/src/oneshot.rs`)와 같다(소스마다 따로)
// 2) 설정 화면의 Claude Code 훅·Codex 카드에 항목이 있고(data-set-id) 색인·검색으로 찾힌다
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ONESHOT_CHOICES, ONESHOT_CLAUDE_KEY, ONESHOT_CODEX_KEY, ONESHOT_DEFAULT, oneShotToast, oneShotValue } from "../src/oneshot.ts";
import { SETTINGS_CATS, SETTINGS_ENTRIES } from "../src/settingsIndex.ts";
import { flatHits, searchSettings } from "../src/settingsSearch.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");

test("선택지 — 세 가지 · 기본 알림만 · Rust 와 같은 키·값", () => {
  assert.deepEqual(
    ONESHOT_CHOICES.map((c) => c.value),
    [0, 1, 2],
  );
  assert.equal(new Set(ONESHOT_CHOICES.map((c) => c.label)).size, 3);
  assert.equal(ONESHOT_DEFAULT, 1);
  assert.equal(ONESHOT_CODEX_KEY, "oneshot_codex");
  assert.equal(ONESHOT_CLAUDE_KEY, "oneshot_claude");
  const rs = read("src-tauri/src/oneshot.rs");
  assert.ok(rs.includes(`pub const KEY_CODEX: &str = "${ONESHOT_CODEX_KEY}";`), "키 이름(Codex)");
  assert.ok(rs.includes(`pub const KEY_CLAUDE: &str = "${ONESHOT_CLAUDE_KEY}";`), "키 이름(Claude)");
  assert.ok(rs.includes("pub const DEFAULT: Mode = Mode::Notify;") && rs.includes("Notify = 1,"), "기본값 1 = 알림만");
  assert.ok(rs.includes("Session = 0,") && rs.includes("Ignore = 2,"));
  assert.ok(rs.includes("(0..=2).contains(&value)"), "허용 값 0~2");
  // 서버가 준 값 → 화면 값(모르는 값은 기본)
  assert.equal(oneShotValue(0), 0);
  assert.equal(oneShotValue(2), 2);
  assert.equal(oneShotValue(undefined), 1);
  assert.equal(oneShotValue(null), 1);
  assert.equal(oneShotValue(7), 1);
  for (const c of ONESHOT_CHOICES) assert.ok(oneShotToast(c.value).includes("새로 시작하는 실행부터"), c.label);
  assert.equal(oneShotToast(9), "");
});

test("설정 화면 — Claude Code 훅·Codex 카드 안의 항목 · 색인 · 검색", () => {
  const src = read("src/components/Settings.tsx");
  assert.ok(src.includes('data-set-id="codex-oneshot"') && src.includes('data-set-id="hooks-oneshot"'));
  assert.ok(src.includes("api.setSetting(ONESHOT_CODEX_KEY, v)") && src.includes("setNum(ONESHOT_CLAUDE_KEY, v)"), "키는 한 곳(src/oneshot.ts)에서");
  assert.ok(src.includes("oneShotValue(st?.oneshot)") && src.includes("oneShotValue(info?.oneshot_claude)"), "값은 Codex 상태 · 앱 정보에서");
  const api = read("src/api.ts");
  assert.ok(api.includes("oneshot: number;") && api.includes("oneshot_claude: number;"));
  const rsApi = read("src-tauri/src/api.rs");
  assert.ok(rsApi.includes("oneshot_claude: crate::oneshot::claude_mode(&conn) as i64") && rsApi.includes("crate::oneshot::codex_mode(&conn) as i64"));
  for (const [id, block] of [["codex-oneshot", "codex"], ["hooks-oneshot", "hooks"]]) {
    const e = SETTINGS_ENTRIES.find((x) => x.id === id);
    assert.ok(e, `색인 ${id}`);
    assert.equal(e.cat, "agents");
    assert.equal(e.block, block);
  }
  const order = SETTINGS_CATS.map((c) => c.id);
  const labels = Object.fromEntries(SETTINGS_CATS.map((c) => [c.id, c.label]));
  const hits = (q: string) => flatHits(searchSettings(SETTINGS_ENTRIES, q, order, labels)).map((h) => h.entry.id);
  for (const q of ["1회성", "일회성", "one-shot", "비대화형", "알림만"]) {
    assert.deepEqual(hits(q).slice(0, 2).sort(), ["codex-oneshot", "hooks-oneshot"], q);
  }
  assert.equal(hits("sdk-cli")[0], "hooks-oneshot");
  assert.equal(hits("claude -p")[0], "hooks-oneshot");
});
