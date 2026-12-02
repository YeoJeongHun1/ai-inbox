// 요청별 변경 보기 창 배치 — CSS 값을 읽어 폭을 계산한다(브라우저 없이 `npm test`)
//  · 창 폭이 뷰포트를 따라 넓어진다(.modal 의 640px 고정을 두 클래스로 덮는다 — git 창과 같은 식)
//  · 최소 창 폭 880px 에서도 diff 칸이 나란히(칸당 SPLIT_MIN_COL)를 담고, 좁으면 통합으로 그리고 안내한다(공용 shownMode)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { shownMode, SPLIT_MIN_COL, DIFF_TEXT } from "../src/diff.ts";
import { boxWidth } from "../src/useBoxWidth.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
const diffCss = strip(read("src/diff.css"));
const appCss = strip(read("src/App.css"));

function block(css: string, sel: string): string | null {
  const i = css.search(new RegExp(`(^|\\n)${sel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{`));
  if (i < 0) return null;
  const open = css.indexOf("{", i);
  return css.slice(open + 1, css.indexOf("}", open));
}
const decl = (body: string | null, prop: string) => body?.match(new RegExp(`(?:^|;|\\n)\\s*${prop}\\s*:\\s*([^;]+);`))?.[1].trim();
const px = (v: string | undefined) => Number(v?.match(/(\d+(?:\.\d+)?)px/)?.[1]);

const dialog = block(diffCss, ".modal.df-dialog");
const width = decl(dialog, "width") ?? "";
const wm = width.match(/^min\((\d+)px,\s*calc\(100vw - (\d+)px\)\)$/);
const modal = block(appCss, ".modal");
const padX = Number(decl(modal, "padding")?.match(/^\d+(?:px)?\s+(\d+)px/)?.[1]);
const border = px(decl(modal, "border"));
// .df-view 좌우 안쪽 여백 — `0 var(--sp-6, 16px) …` 꼴
const viewPad = Number(decl(block(diffCss, ".df-view"), "padding")?.match(/^0\s+(?:var\([^,]+,\s*)?(\d+)px/)?.[1]);
const minWin = JSON.parse(read("src-tauri/tauri.conf.json")).app.windows.find((w: { label: string }) => w.label === "main").minWidth as number;

/** 뷰포트 폭 → diff 칸(.df-view 안쪽) 폭 */
function viewWidth(vw: number, dlg = Math.min(Number(wm![1]), vw - Number(wm![2]))): number {
  return dlg - 2 * padX - 2 * border - 2 * viewPad;
}

test("창 폭 — .modal.df-dialog 가 뷰포트를 따르는 min(상한, 100vw - 여백)으로 .modal 의 640px 를 덮는다", () => {
  assert.ok(dialog, ".modal.df-dialog 규칙이 있다(한 클래스 .df-dialog 폭은 뒤에 실린 App.css 의 .modal 에 진다)");
  assert.ok(wm, `창 폭 식: ${width}`);
  assert.match(decl(modal, "width") ?? "", /^min\(640px/, "바탕 창은 640px 상한(덮어야 하는 값)");
  assert.ok(Number(wm![1]) > 640);
  assert.ok(padX > 0 && border >= 0 && viewPad > 0, `${padX} ${border} ${viewPad}`);
  assert.equal(minWin, 880);
});

test("최소 창 폭 880px · 기본 1320px — diff 칸이 나란히를 담는다 · 옛 640px 창은 못 담았다", () => {
  for (const vw of [minWin, 1320]) {
    const w = viewWidth(vw);
    assert.ok(w / 2 >= SPLIT_MIN_COL, `${vw}px 에서 diff 칸 ${w}px`);
    assert.equal(shownMode("split", w), "split");
  }
  const old = viewWidth(1320, 640);
  assert.ok(old / 2 < SPLIT_MIN_COL, `옛 폭에선 diff 칸 ${old}px`);
  assert.equal(shownMode("split", old), "unified");
});

test("잰 폭 — offsetWidth 에서 좌우 안쪽 여백만 뺀다(스크롤바 유무로 흔들리지 않게) · 못 읽으면 0", () => {
  assert.equal(boxWidth(700, "16px", "16px"), 668);
  assert.equal(boxWidth(700, "0px", "0px"), 700, "git 칸(여백 없음)은 예전 offsetWidth 그대로");
  assert.equal(boxWidth(700, "", "auto"), 700);
  assert.equal(boxWidth(10, "16px", "16px"), 0);
  assert.equal(shownMode("split", boxWidth(631, "16px", "16px")), "unified");
  assert.equal(shownMode("split", boxWidth(632, "16px", "16px")), "split");
});

test("연결 — 요청별 변경 창이 git 창과 같은 공용 측정·판정을 쓰고 좁으면 안내한다", () => {
  const td = read("src/components/TurnDiff.tsx");
  assert.match(td, /const \[viewRef, viewW\] = useBoxWidth<HTMLDivElement>\(\);/);
  assert.match(td, /const shown = shownMode\(mode, viewW\);/);
  assert.match(td, /<DiffView edits=\{edits\} mode=\{shown\} narrow=\{shown !== mode\} boxRef=\{viewRef\} \/>/);
  assert.match(td, /<div className="df-view" ref=\{boxRef\}>/);
  assert.match(DIFF_TEXT.splitNarrow, new RegExp(`칸당 ${SPLIT_MIN_COL}px`));
  // 판정 함수는 한 곳에만 — git 쪽에 복제본이 다시 생기지 않게
  assert.doesNotMatch(read("src/gitPanel.ts"), /function shownMode|SPLIT_MIN_COL\s*=/);
});
