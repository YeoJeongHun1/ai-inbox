// git 창 배치 — CSS 값을 읽어 폭·높이 규칙을 계산한다(브라우저 없이 `npm test`)
//  · 창 폭이 뷰포트를 따라 넓어지고(.modal 의 640px 고정을 덮는다) 최소 창 폭 880px 에서도 두 칸 배치가 남는다
//  · 나란히 보기는 diff 칸이 칸당 SPLIT_MIN_COL 을 못 넘으면 통합으로 그린다
//  · 왼쪽 칸이 넘치면 자식을 줄이지 않고 칸이 스크롤한다(바뀐 파일 목록이 3px 로 눌리던 것)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { shownMode, SPLIT_MIN_COL } from "../src/diff.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
const gitCss = strip(read("src/git.css"));
const appCss = strip(read("src/App.css"));

/** 선택자 한 덩어리의 선언(@media 밖 첫 규칙) */
function block(css: string, sel: string): string {
  const i = css.search(new RegExp(`(^|\\n)${sel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{`));
  assert.ok(i >= 0, `${sel} 규칙이 있다`);
  const open = css.indexOf("{", i);
  return css.slice(open + 1, css.indexOf("}", open));
}
const decl = (body: string, prop: string) => body.match(new RegExp(`(?:^|;|\\n)\\s*${prop}\\s*:\\s*([^;]+);`))?.[1].trim();
const px = (v: string | undefined) => Number(v?.match(/(\d+(?:\.\d+)?)px/)?.[1]);

// ── 값 읽기 ──
const width = decl(block(gitCss, ".modal.git-dialog"), "width") ?? "";
const wm = width.match(/^min\((\d+)px,\s*calc\(100vw - (\d+)px\)\)$/);
const body = block(gitCss, ".git-body");
const cols = decl(body, "grid-template-columns") ?? "";
const cm = cols.match(/^minmax\((\d+)px,\s*(\d+)px\)\s+1fr$/);
const gap = px(decl(body, "gap"));
const oneCol = Number(gitCss.match(/@media \(max-width: (\d+)px\)\s*\{\s*\.git-body/)?.[1]);
const modal = block(appCss, ".modal");
const padX = Number(decl(modal, "padding")?.match(/^\d+(?:px)?\s+(\d+)px/)?.[1]);
const border = px(decl(modal, "border"));
const minWin = JSON.parse(read("src-tauri/tauri.conf.json")).app.windows.find((w: { label: string }) => w.label === "main").minWidth as number;

/** 뷰포트 폭 → diff 칸 폭(왼쪽 칸은 최대 폭까지 먼저 차고 나머지가 1fr) */
function mainWidth(vw: number, dialog = Math.min(Number(wm![1]), vw - Number(wm![2]))): number {
  const inner = dialog - 2 * padX - 2 * border;
  return inner - Number(cm![2]) - gap;
}

test("값을 읽었다 — 창 폭 식 · 두 칸 틀 · 한 칸 문턱 · 창 안쪽 여백 · 최소 창 폭", () => {
  assert.ok(wm, `창 폭은 뷰포트를 따르는 min(상한, 100vw - 여백): ${width}`);
  assert.ok(cm, `두 칸 틀: ${cols}`);
  assert.ok(gap > 0 && padX > 0 && border >= 0 && oneCol > 0, `${gap} ${padX} ${border} ${oneCol}`);
  assert.equal(minWin, 880);
});

test("창 폭 — .modal 의 640px 고정을 두 클래스로 덮는다(App.css 가 diff.css 뒤에 실려 .df-dialog 폭이 진다)", () => {
  assert.match(decl(modal, "width") ?? "", /^min\(640px/, "바탕 창은 640px 상한(덮어야 하는 값)");
  assert.ok(Number(wm![1]) > 640);
});

test("최소 창 폭 880px — 한 칸으로 무너지지 않고 diff 칸이 360px 이상", () => {
  assert.ok(minWin > oneCol, `한 칸 문턱(${oneCol}px)이 최소 창 폭보다 작다`);
  assert.ok(mainWidth(minWin) >= 360, `880px 에서 diff 칸 ${mainWidth(minWin)}px`);
});

test("기본 창 1320px — diff 칸이 나란히(칸당 SPLIT_MIN_COL)를 담는다 · 옛 640px 창은 못 담았다", () => {
  const w = mainWidth(1320);
  assert.ok(w / 2 >= SPLIT_MIN_COL, `1320px 에서 diff 칸 ${w}px`);
  assert.equal(shownMode("split", w), "split");
  const old = mainWidth(1320, 640);
  assert.ok(old < 260, `옛 폭에선 diff 칸 ${old}px(화면에서 잰 약 215px)`);
  assert.equal(shownMode("split", old), "unified");
});

test("보기 고르기 — 좁으면 통합, 폭을 모르면·통합을 골랐으면 그대로", () => {
  assert.equal(SPLIT_MIN_COL, 300);
  assert.equal(shownMode("split", 599), "unified");
  assert.equal(shownMode("split", 600), "split");
  assert.equal(shownMode("split", null), "split");
  assert.equal(shownMode("split", 0), "split", "아직 재지 못한 0 은 모르는 것으로");
  assert.equal(shownMode("unified", 2000), "unified");
});

test("왼쪽 칸 — 넘치면 자식을 줄이지 않는다(overflow 가 있는 바뀐 파일 목록만 0 으로 눌리던 것) · 칸이 스크롤", () => {
  const side = block(gitCss, ".git-side");
  assert.equal(decl(side, "display"), "flex");
  assert.equal(decl(side, "flex-direction"), "column");
  assert.match(gitCss, /\.git-side,\s*\.git-main\s*\{[^}]*overflow-y:\s*auto/);
  assert.equal(decl(block(gitCss, ".git-files"), "overflow"), "hidden", "목록은 둥근 모서리 때문에 overflow 를 쓴다 — 그래서 줄어들 수 있다");
  const kids = block(gitCss, ".git-side > *");
  assert.ok(decl(kids, "flex-shrink") === "0" || decl(kids, "flex") === "none", "왼쪽 칸 자식은 줄지 않는다");
});

test("연결 — git 창이 diff 칸 폭을 재어 보기를 고르고 좁으면 안내한다", () => {
  const panel = read("src/components/GitPanel.tsx");
  assert.match(panel, /<div className="git-main" ref=\{mainRef\}>/);
  assert.match(panel, /const \[mainRef, mainW\] = useBoxWidth<HTMLDivElement>\(\);/, "요청별 변경 보기와 같은 공용 측정");
  assert.match(panel, /const shown = shownMode\(mode, mainW\);/);
  assert.match(panel, /mode=\{shown\} loading=\{diffLoading\} narrow=\{shown !== mode\}/);
});
