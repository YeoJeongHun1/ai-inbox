// 화면 테마 — 고른 값 풀기 · 첫 그림 전 부트 스크립트 · 다크 토큰이 라이트 색을 남기지 않는지 · 글자 대비(WCAG AA)를 CSS 값으로 계산
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { contrastRatio, parseHex, parsePref, resolveScheme, SCHEME_BG, THEME_PREFS, THEME_STORAGE_KEY } from "../src/theme/theme.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");

/** CSS 덩어리에서 `--이름: 값;` 을 모은다(주석 제거) */
function vars(css: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}
/** tokens.css 의 첫 :root(라이트 토큰) */
const tokensCss = read("src/tokens.css");
const LIGHT = vars(tokensCss.slice(tokensCss.indexOf(":root {"), tokensCss.indexOf("/* ── 예전 이름")));
const darkCss = read("src/theme/dark.css");
const DARK_ONLY = vars(darkCss.slice(darkCss.indexOf(':root[data-scheme="dark"] {'), darkCss.indexOf("/* ── 토큰을 쓰지 않는 몇 곳")));
const DARK = { ...LIGHT, ...DARK_ONLY };
const isColor = (v: string) => /^#|^rgba?\(/.test(v);

test("고른 값 풀기 — 모르는 값은 시스템 따라가기 · 시스템 따라가기는 시스템 다크 여부를 따른다", () => {
  assert.deepEqual([...THEME_PREFS], ["system", "light", "dark"]);
  assert.equal(parsePref(null), "system");
  assert.equal(parsePref("purple"), "system");
  assert.equal(parsePref("dark"), "dark");
  assert.equal(resolveScheme("system", true), "dark");
  assert.equal(resolveScheme("system", false), "light");
  assert.equal(resolveScheme("light", true), "light");
  assert.equal(resolveScheme("dark", false), "dark");
});

test("대비 계산 — 알려진 값(흰/검 21:1 · 같은 색 1:1 · #777 위 흰 4.48)", () => {
  assert.equal(Math.round(contrastRatio("#ffffff", "#000000") * 100) / 100, 21);
  assert.equal(contrastRatio("#abc", "#aabbcc"), 1);
  assert.equal(Math.round(contrastRatio("#ffffff", "#777777") * 100) / 100, 4.48);
  assert.ok(Number.isNaN(contrastRatio("rgba(0,0,0,.5)", "#fff")));
  assert.deepEqual(parseHex("#9c6b43"), [0x9c, 0x6b, 0x43]);
});

test("다크는 라이트의 색 토큰을 하나도 남기지 않는다(새 색 토큰을 라이트에만 더하면 실패)", () => {
  const colorTokens = Object.entries(LIGHT).filter(([, v]) => isColor(v)).map(([k]) => k);
  assert.ok(colorTokens.length > 40, "라이트 색 토큰을 읽었다");
  const missing = colorTokens.filter((k) => !(k in DARK_ONLY));
  assert.deepEqual(missing, [], `다크에 없는 색 토큰: ${missing.join(", ")}`);
  assert.match(darkCss, /color-scheme: dark;/);
});

// ── 글자 대비: [글자 토큰, 바탕 토큰들] — 같은 화면에서 실제로 겹치는 쌍(tokens.css 머리말·각 토큰 주석 기준) ──
const BODY_SURFACES = ["--canvas", "--paper", "--tint", "--wood", "--track", "--input", "--code"];
const TEXT_PAIRS: [string, string[]][] = [
  ["--ink", BODY_SURFACES],
  ["--ink-2", BODY_SURFACES],
  ["--ink-3", ["--paper", "--tint", "--input"]], // 코르크 위에선 ink-2 를 쓴다(tokens.css)
  ["--hint", ["--paper", "--input"]],
  ["--brand-ink", ["--paper", "--canvas", "--tint", "--input", "--code"]], // 링크·켜진 탭·코드 키워드
  ["--unread-ink", ["--paper", "--danger-bg"]],
  ["--danger-ink", ["--paper", "--danger-bg"]],
  ["--live-ink", ["--paper", "--canvas", "--live-bg", "--code"]], // 작업 중 · 코드 문자열
  ["--attn-ink", ["--paper", "--attn-bg"]],
  ["--ai-ink", ["--paper", "--ai-bg", "--code"]], // 플럼 · 코드 숫자
  ["--must-ink", ["--paper", "--must-bg"]],
  // 채운 모양 위 흰 글자(배지·단추·말풍선·바)
  ["--on-bar", ["--bar"]],
  ["--on-brand", ["--brand"]],
  ["--me-ink", ["--me"]],
  ["--me-meta", ["--me"]],
  ["--on-attn", ["--attn-fill"]],
  ["--on-must", ["--must"]],
];
const DARK_EXTRA: [string, string[]][] = [
  // git 창 훅·git 출력(.git-out — --code-bg 위 본문 글자)과 파일 종류 글자(.git-mark — 종이·고른 줄 위)
  ["--ink", ["--code"]],
  ["--live-ink", ["--paper", "--wood"]],
  ["--danger-ink", ["--paper", "--wood"]],
  ["--unread-ink", ["--paper", "--wood"]],
  ["--attn-ink", ["--paper", "--wood"]],
  ["--diff-add-ink", ["--paper", "--code", "--input"]],
  ["--diff-del-ink", ["--paper", "--code", "--input"]],
];

function check(theme: Record<string, string>, pairs: [string, string[]][], min: number): string[] {
  const bad: string[] = [];
  for (const [fg, bgs] of pairs)
    for (const bg of bgs) {
      const r = contrastRatio(theme[fg], theme[bg]);
      if (!(r >= min)) bad.push(`${fg}(${theme[fg]}) / ${bg}(${theme[bg]}) = ${r.toFixed(2)}`);
    }
  return bad;
}

test("다크 — 본문 글자 대비 4.5:1 이상(색 쌍 목록 전부)", () => {
  assert.deepEqual(check(DARK, [...TEXT_PAIRS, ...DARK_EXTRA], 4.5), []);
});

test("다크 — 포커스 링은 종이·캔버스·입력 위 3:1 이상(글자가 아닌 표시)", () => {
  assert.deepEqual(check(DARK, [["--focus", ["--paper", "--canvas", "--input", "--tint"]]], 3), []);
});

test("라이트 — 같은 색 쌍이 그대로 4.5:1 이상(다크를 더하며 라이트 값은 바꾸지 않았다)", () => {
  assert.deepEqual(check(LIGHT, TEXT_PAIRS, 4.5), []);
});

// ── CSS 규칙의 실제 글자색 — 위 쌍 목록은 토큰끼리만 본다. 규칙이 바탕 토큰을 글자색으로 잘못 쓰면(예: `color: var(--code)`)
//    쌍 목록은 통과하고 화면에선 글자가 사라진다. 그래서 새 화면의 CSS 를 읽어 `color:` 값을 직접 푼다 ──
/** 바탕·면 토큰(글자색이 아니다) — `-bg`·`-line`·`-fill` 로 끝나는 것도 */
const SURFACE_TOKENS = new Set([...BODY_SURFACES, "--code-bg", "--bg", "--bg-soft", "--bg-sunk", "--sel-bg", "--paper-line", "--line", "--line-strong", "--scrim"]);
/** 채움 토큰 — 흰 글자를 얹는 바탕(배지·단추·점). 글자색은 같은 색의 `-ink` 를 쓴다 */
const FILL_TOKENS = new Set(["--bar", "--brand", "--brand-hover", "--me", "--unread", "--danger", "--live", "--attn", "--ai", "--must", "--accent", "--dot-idle", "--warn"]);
const notText = (t: string) => t.startsWith("정의 없음") || SURFACE_TOKENS.has(t) || FILL_TOKENS.has(t) || /-(bg|line|fill)$/.test(t);
/** 예전 이름(--accent · --code-bg · --sel-bg …) — 새 토큰으로 잇는 별칭. 규칙이 쓰므로 풀 때 함께 본다 */
const ALIASES = vars(tokensCss.slice(tokensCss.indexOf("/* ── 예전 이름"), tokensCss.indexOf("/* ── 기본")));
const RES_LIGHT = { ...LIGHT, ...ALIASES };
const RES_DARK = { ...DARK, ...ALIASES };

/** `var(--a, var(--b))` → 정의된 첫 토큰을 따라가 색 값까지(토큰 이름 사슬도 돌려준다) */
function resolveCss(theme: Record<string, string>, v: string, chain: string[] = []): { color?: string; chain: string[] } {
  const m = v.trim().match(/^var\(\s*(--[a-z0-9-]+)\s*(?:,\s*([\s\S]*))?\)$/);
  if (m) {
    if (m[1] in theme) return resolveCss(theme, theme[m[1]], [...chain, m[1]]);
    return m[2] ? resolveCss(theme, m[2], chain) : { chain: [...chain, `정의 없음 ${m[1]}`] };
  }
  return { color: isColor(v.trim()) ? v.trim() : undefined, chain };
}

type CssRule = { file: string; sel: string; color?: string; bg?: string };
/** 규칙마다 `color:`·`background(-color):` 값을 모은다(@media 안 규칙도 — 중괄호 한 겹씩) */
function cssRules(file: string, css: string): CssRule[] {
  const out: CssRule[] = [];
  for (const m of css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const body = `;${m[2]}`;
    const color = body.match(/;\s*color\s*:\s*([^;]+)/)?.[1];
    const bg = body.match(/;\s*background(?:-color)?\s*:\s*([^;]+)/)?.[1];
    if (color) out.push({ file, sel: m[1].trim().replace(/\s+/g, " "), color, bg });
  }
  return out;
}

/** git 창·터미널 안내 띠·다크 전용 규칙 — 이번에 새로 들인 화면의 CSS 전부 */
const NEW_CSS: [string, string][] = [
  ["src/git.css", read("src/git.css")],
  ["src/terminal.css", read("src/terminal.css")],
  ["src/theme/dark.css", darkCss.slice(darkCss.indexOf("/* ── 토큰을 쓰지 않는 몇 곳"))],
  ["src/App.css(.offline-band)", ((a: string) => a.slice(a.indexOf("/* 오프라인 스위치"), a.indexOf(".set-err {")))(read("src/App.css"))],
];

function badTextRules(rules: CssRule[]): string[] {
  const bad: string[] = [];
  for (const r of rules) {
    const darkOnly = r.sel.includes('data-scheme="dark"');
    for (const [name, theme] of darkOnly ? ([["다크", RES_DARK]] as const) : ([["라이트", RES_LIGHT], ["다크", RES_DARK]] as const)) {
      const fg = resolveCss(theme, r.color!);
      const wrong = fg.chain.find(notText);
      if (wrong) {
        bad.push(`${r.file} ${r.sel}: 글자색이 바탕/채움 토큰 ${wrong}`);
        continue;
      }
      if (!fg.color) continue; // inherit·currentColor·transparent
      const bg = r.bg ? resolveCss(theme, r.bg).color : undefined;
      const back = bg ?? theme["--paper"]; // 바탕을 안 정한 규칙은 창(종이) 위
      const ratio = contrastRatio(fg.color, back);
      if (!Number.isNaN(ratio) && ratio < 4.5) bad.push(`${r.file} ${r.sel} [${name}] ${fg.color} / ${back} = ${ratio.toFixed(2)}`);
    }
  }
  return bad;
}

test("새 화면 CSS — 글자색에 바탕·채움 토큰을 쓰지 않고, 규칙의 바탕(없으면 종이) 위 4.5:1 이상(라이트·다크)", () => {
  const rules = NEW_CSS.flatMap(([f, css]) => cssRules(f, css));
  assert.ok(rules.length > 20, `글자색 규칙을 읽었다(${rules.length})`);
  assert.ok(rules.some((r) => r.sel === ".git-out"), "훅·git 출력 칸");
  assert.ok(rules.some((r) => r.sel === ".offline-band"), "오프라인 안내 띠");
  assert.deepEqual(badTextRules(rules), []);
});

test("검사기 자체 — 바탕 토큰을 글자색으로 쓴 규칙(옛 .git-out)과 채움 토큰 글자를 잡는다", () => {
  assert.ok("--accent" in RES_DARK && "--code-bg" in RES_LIGHT, "별칭 토큰도 푼다");
  const old = cssRules("x.css", ".git-out { background: var(--code-bg); color: var(--code, var(--ink)); } .m { color: var(--danger); } .a { color: var(--accent); } .u { color: var(--no-such); }");
  const bad = badTextRules(old);
  assert.ok(bad.some((b) => b.includes(".git-out") && b.includes("--code")), bad.join("\n"));
  assert.ok(bad.some((b) => b.includes(".m") && b.includes("--danger")), bad.join("\n"));
  assert.ok(bad.some((b) => b.includes(".a") && b.includes("--accent")), "별칭을 거친 채움 토큰");
  assert.ok(bad.some((b) => b.includes(".u") && b.includes("정의 없음")), "정의 없는 토큰");
  // 라이트·다크 모두에서 --code 위 --code 는 1:1 — 쌍 목록이 아니라 규칙을 봐야 잡힌다
  assert.equal(contrastRatio(DARK["--code"], DARK["--code"]), 1);
  assert.deepEqual(badTextRules(cssRules("y.css", ".ok { background: var(--code-bg); color: var(--ink); }")), []);
});

test("다크 diff 표시 — 라이트에서 직접 쓴 초록·빨강 글자를 다크에선 밝은 값으로 덮는다", () => {
  // 라이트 값(#1a7f37·#cf222e)은 다크 종이 위 4.5:1 미만이라 그대로 두면 안 읽힌다
  assert.ok(contrastRatio("#1a7f37", DARK["--paper"]) < 4.5);
  assert.ok(contrastRatio("#cf222e", DARK["--paper"]) < 4.5);
  for (const sel of [".df-row.add .df-sign", ".df-row.del .df-sign", ".df-stat .add", ".df-stat .del", ".df-row.add", ".df-row.del"])
    assert.ok(darkCss.includes(`:root[data-scheme="dark"] ${sel}`), sel);
});

// ── App.css 에서 채움·바탕 토큰을 글자색으로 쓰는 곳 — 규칙의 실제 색을 풀어 실제 바탕 위 대비를 본다(라이트·다크) ──
//    [선택자, 최소 대비(글자 4.5 · 아이콘 3), 바탕 — "종이" 면 놓이는 칸(카드·창)이 종이, 아니면 규칙 자기 바탕(반전 색)]
//    .toast·.draft-x 는 어두운 바탕에 밝은 글자를 얹는 반전이 의도다(둘 다 13:1 이상) — 바탕 토큰 글자색이어도 통과
const FILL_AS_TEXT: [string, number, "종이" | "자기 바탕"][] = [
  [".star", 3, "종이"], // 결과 카드(.ai — 종이) 머리의 별표 아이콘
  [".rm-widen-row", 4.5, "종이"], // 기기 목록(설정 창) 글자
  [".rm-danger-note svg", 3, "종이"], // 설정·허용 창의 경고 아이콘
  [".pc-always-badge", 4.5, "종이"], // 허용 카드(.pc — 종이) 안 "넓은 규칙" 글자
  [".toast", 4.5, "자기 바탕"],
  [".draft-x", 3, "자기 바탕"],
];
const APP_RULES = cssRules("src/App.css", read("src/App.css"));
const DARK_RULES = cssRules("src/theme/dark.css", darkCss);
function fillAsTextBad(): string[] {
  const bad: string[] = [];
  for (const [sel, min, where] of FILL_AS_TEXT)
    for (const [name, theme] of [["라이트", RES_LIGHT], ["다크", RES_DARK]] as const) {
      const base = APP_RULES.filter((r) => r.sel === sel).at(-1);
      if (!base) {
        bad.push(`${sel}: 규칙이 없다`);
        continue;
      }
      const rule = (name === "다크" && DARK_RULES.filter((r) => r.sel === `:root[data-scheme="dark"] ${sel}`).at(-1)) || base;
      const fg = resolveCss(theme, rule.color!).color;
      const bg = where === "종이" ? theme["--paper"] : resolveCss(theme, base.bg ?? "").color;
      const ratio = fg && bg ? contrastRatio(fg, bg) : NaN;
      if (!(ratio >= min)) bad.push(`${sel} [${name}] ${fg} / ${bg} = ${ratio.toFixed(2)} < ${min}`);
    }
  return bad;
}

test("채움·바탕 토큰을 글자색으로 쓰는 App.css 규칙 — 실제 바탕 위 글자 4.5:1 · 아이콘 3:1(라이트·다크)", () => {
  assert.deepEqual(fillAsTextBad(), []);
  // 고친 곳: 기기 목록 글자는 라이트·다크 모두 글자 토큰, "넓은 규칙" 배지는 라이트(통과)는 그대로 두고 다크만 덮는다
  assert.ok(contrastRatio(RES_LIGHT["--attn"], RES_LIGHT["--paper"]) < 4.5, "채움색 --attn 은 종이 위 글자로 못 쓴다");
  assert.ok(contrastRatio(RES_DARK["--danger"], RES_DARK["--paper"]) < 4.5, "다크 종이 위 --danger 글자는 미달");
  assert.equal(APP_RULES.find((r) => r.sel === ".pc-always-badge")?.color, "var(--danger, #c0392b)", "라이트 겉모습 그대로");
});

// ── 첫 그림 전 — public/theme-boot.js 를 가짜 창에서 돌린다 ─────────────────────────
const BOOT = read("public/theme-boot.js");

function runBoot(stored: string | null | Error, systemDark: boolean) {
  const attrs: Record<string, string> = {};
  const style: Record<string, string> = {};
  const window = {
    localStorage: {
      getItem: (k: string) => {
        if (stored instanceof Error) throw stored;
        return k === THEME_STORAGE_KEY ? stored : null;
      },
    },
    matchMedia: (q: string) => ({ matches: q === "(prefers-color-scheme: dark)" && systemDark }),
  };
  const document = { documentElement: { setAttribute: (k: string, v: string) => (attrs[k] = v), style } };
  vm.runInNewContext(BOOT, { window, document });
  return { attrs, style };
}

test("부트 스크립트 — 저장된 값·시스템 다크로 data-theme·data-scheme·첫 그림 바탕을 건다", () => {
  const a = runBoot(null, true);
  assert.deepEqual(a.attrs, { "data-theme": "system", "data-scheme": "dark" });
  assert.equal(a.style.background, SCHEME_BG.dark);
  assert.equal(a.style.colorScheme, "dark");
  const b = runBoot("light", true);
  assert.deepEqual(b.attrs, { "data-theme": "light", "data-scheme": "light" });
  assert.equal(b.style.background, SCHEME_BG.light);
  const c = runBoot("dark", false);
  assert.equal(c.attrs["data-scheme"], "dark");
  // 저장소를 못 읽거나 모르는 값이면 시스템 따라가기
  assert.equal(runBoot(new Error("막힘"), false).attrs["data-theme"], "system");
  assert.equal(runBoot("purple", false).attrs["data-scheme"], "light");
});

test("부트 스크립트·theme.ts·토큰의 저장 키와 바탕색이 같다", () => {
  assert.ok(BOOT.includes(`var KEY = "${THEME_STORAGE_KEY}";`));
  assert.ok(BOOT.includes(`light: "${SCHEME_BG.light}"`) && BOOT.includes(`dark: "${SCHEME_BG.dark}"`));
  assert.equal(LIGHT["--paper"], SCHEME_BG.light);
  assert.equal(DARK["--paper"], SCHEME_BG.dark);
  const html = read("index.html");
  assert.ok(html.indexOf('<script src="/theme-boot.js"></script>') < html.indexOf('src="/src/main.tsx"'));
  assert.ok(!/<body[^>]*background/.test(html), "body 인라인 바탕은 테마 규칙을 덮는다");
  assert.match(html, /<meta name="color-scheme" content="light dark" \/>/);
  const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
  const main = conf.app.windows.find((w: { label: string }) => w.label === "main");
  assert.equal(main.theme, undefined, "창 테마를 라이트로 고정하지 않는다");
  assert.equal(main.backgroundColor, SCHEME_BG.light);
});

test("설정 — 일반 범주에 화면 테마 블록(검색 색인과 화면이 같은 id)", () => {
  const idx = read("src/settingsIndex.ts");
  assert.match(idx, /id: "theme",\s*cat: "general",\s*title: "화면 테마"/);
  const s = read("src/components/Settings.tsx");
  assert.match(s, /theme: \(\) => <ThemeSection \/>,/);
  const sec = read("src/components/ThemeSection.tsx");
  assert.match(sec, /role="radiogroup" aria-label="화면 테마"/);
  assert.match(sec, /onClick=\{\(\) => setThemePref\(p\)\}/);
});
