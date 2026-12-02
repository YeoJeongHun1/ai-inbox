// 명령 팔레트 Esc — 입력칸 초점이 빠져도(안내 줄 클릭·Tab) Esc 로 닫힌다 · 조합 중 동작·닫힌 뒤·다른 겹창 우선순위
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { listenPaletteEsc, paletteEscCloses, type PaletteEscKey } from "../src/palette.ts";

// ── 이벤트 전파 흉내: window 포착 → document 포착 → React 뿌리 포착 → 대상 → React 뿌리 거품 → document 거품 → window 거품 ──
// stopPropagation 은 지금 마디의 나머지 처리기까지는 돌리고 다음 마디부터 끊는다(DOM 과 같게)
type Fn = (e: Ev) => void;
class Node {
  ls: { fn: Fn; capture: boolean }[] = [];
  name: string;
  constructor(name: string) {
    this.name = name;
  }
  addEventListener(_t: "keydown", fn: Fn, capture = false) {
    this.ls.push({ fn, capture });
  }
  removeEventListener(_t: "keydown", fn: Fn, capture = false) {
    this.ls = this.ls.filter((l) => !(l.fn === fn && l.capture === capture));
  }
}
class Ev implements PaletteEscKey {
  defaultPrevented = false;
  stopped = false;
  key: string;
  target: Node;
  keyCode: number;
  isComposing: boolean;
  constructor(key: string, target: Node, keyCode: number, isComposing: boolean) {
    this.key = key;
    this.target = target;
    this.keyCode = keyCode;
    this.isComposing = isComposing;
  }
  preventDefault() {
    this.defaultPrevented = true;
  }
  stopPropagation() {
    this.stopped = true;
  }
}
function dispatch(path: Node[], ev: Ev) {
  // path = [window, document, root, ..., target]
  const target = path[path.length - 1];
  const run = (n: Node, phase: "capture" | "target" | "bubble") => {
    for (const l of [...n.ls]) if (phase === "target" || l.capture === (phase === "capture")) l.fn(ev);
    return ev.stopped;
  };
  for (const n of path.slice(0, -1)) if (run(n, "capture")) return;
  if (run(target, "target")) return;
  for (const n of path.slice(0, -1).reverse()) if (run(n, "bubble")) return;
}

/** 팔레트·문서 패널·변경 보기를 흉내 낸 한 장면 */
function scene() {
  const win = new Node("window");
  const doc = new Node("document");
  const root = new Node("#root");
  const body = new Node("body");
  const input = new Node("pal-input");
  const log: string[] = [];
  let composing = false;
  let paletteOpen = false;
  let off: (() => void) | null = null;
  // React 뿌리 — 팔레트 입력칸의 onKeyDown(지금 코드와 같은 일: Esc 면 preventDefault·stopPropagation·닫기)
  root.addEventListener("keydown", (e) => {
    if (paletteOpen && e.target === input && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      log.push("palette:input");
      closePalette();
    }
  });
  const closePalette = () => {
    paletteOpen = false;
    off?.();
    off = null;
  };
  const openPalette = () => {
    paletteOpen = true;
    off = listenPaletteEsc(doc, {
      isInput: (t) => t === input,
      composing: () => composing,
      onClose: () => {
        log.push("palette:doc");
        closePalette();
      },
    });
  };
  // 문서 패널 — 창 전체 거품(모달이 열려 있으면 받지 않는다 · panelTakesKey)
  let docPanelOpen = false;
  win.addEventListener("keydown", (e) => {
    if (!docPanelOpen || paletteOpen || diffOff) return;
    if (e.key === "Escape") {
      log.push("docpanel");
      docPanelOpen = false;
    }
  });
  // 그 밖의 창 전체 거품 처리기(모달 판정 없이 Esc 를 보는 것) — 팔레트가 전파를 끊었는지 보려고
  win.addEventListener("keydown", (e) => e.key === "Escape" && log.push("window-bubble"));
  // 변경 보기(diff) — 창 전체 포착 단계 · stopPropagation(TurnDiff.tsx)
  let diffOff: (() => void) | null = null;
  const openDiff = () => {
    const fn: Fn = (e) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      log.push("diff");
      diffOff?.();
    };
    win.addEventListener("keydown", fn, true);
    diffOff = () => {
      win.removeEventListener("keydown", fn, true);
      diffOff = null;
    };
  };
  const press = (key: string, at: Node, extra: { keyCode?: number; isComposing?: boolean } = {}) => {
    const ev = new Ev(key, at, extra.keyCode ?? (key === "Escape" ? 27 : 0), extra.isComposing ?? false);
    dispatch(at === input ? [win, doc, root, input] : [win, doc, body], ev);
    return ev;
  };
  return {
    input,
    body,
    log,
    press,
    openPalette,
    openDiff,
    openDocPanel: () => (docPanelOpen = true),
    setComposing: (v: boolean) => (composing = v),
    get paletteOpen() {
      return paletteOpen;
    },
    get docPanelOpen() {
      return docPanelOpen;
    },
    get diffOpen() {
      return diffOff !== null;
    },
    listeners: () => doc.ls.length,
  };
}

test("판정 — 입력칸 밖 Esc 만 닫는다 · 입력칸·조합 중·조합 키(229)·이미 처리된 키·다른 키는 안 닫는다", () => {
  const esc = { key: "Escape", keyCode: 27, isComposing: false, defaultPrevented: false };
  assert.equal(paletteEscCloses(esc, false, false), true);
  assert.equal(paletteEscCloses(esc, true, false), false, "입력칸에서 난 Esc 는 입력칸 처리기 몫");
  assert.equal(paletteEscCloses(esc, false, true), false, "조합 중으로 추정될 때");
  assert.equal(paletteEscCloses({ ...esc, keyCode: 229 }, false, false), false, "조합 키 229");
  assert.equal(paletteEscCloses({ ...esc, isComposing: true }, false, false), false, "isComposing");
  assert.equal(paletteEscCloses({ ...esc, defaultPrevented: true }, false, false), false, "이미 처리됨");
  assert.equal(paletteEscCloses({ ...esc, key: "Enter", keyCode: 13 }, false, false), false);
  assert.equal(paletteEscCloses({ ...esc, key: "k" }, false, false), false);
});

test("열림 · 입력칸이 아닌 곳에 초점(안내 줄 클릭 뒤 body) — Esc 한 번에 닫히고 창 전체 거품 처리기는 같은 Esc 를 받지 않는다", () => {
  const s = scene();
  s.openPalette();
  const ev = s.press("Escape", s.body);
  assert.equal(s.paletteOpen, false);
  assert.deepEqual(s.log, ["palette:doc"]);
  assert.equal(ev.defaultPrevented, true);
  assert.equal(s.listeners(), 0, "닫히면 듣기를 뗀다");
});

test("열림 · 입력칸 초점 — 지금처럼 입력칸 처리기가 닫는다(한 번만 · 문서 듣기는 받지 않는다)", () => {
  const s = scene();
  s.openPalette();
  s.press("Escape", s.input);
  assert.equal(s.paletteOpen, false);
  assert.deepEqual(s.log, ["palette:input"]);
});

test("조합 중으로 추정될 때 — 입력칸 Esc 는 지금 동작 그대로(입력칸 처리기), 문서 듣기는 닫지 않는다", () => {
  const s = scene();
  s.openPalette();
  s.setComposing(true);
  // 입력칸 밖에서 조합 중 추정이 남아 있는 경우(보통은 blur 가 끈다) — 문서 듣기는 손대지 않는다
  s.press("Escape", s.body);
  assert.equal(s.paletteOpen, true);
  assert.deepEqual(s.log, ["window-bubble"]);
  // 입력칸 안 Esc 는 기존 onKeyDown 이 받는다(조합 여부와 무관 — 바꾸지 않음)
  s.press("Escape", s.input);
  assert.equal(s.paletteOpen, false);
  assert.deepEqual(s.log, ["window-bubble", "palette:input"]);
});

test("조합 키로 온 Esc(229·isComposing)는 입력칸 밖에서도 닫지 않는다", () => {
  const s = scene();
  s.openPalette();
  s.press("Escape", s.body, { keyCode: 229 });
  s.press("Escape", s.body, { isComposing: true });
  assert.equal(s.paletteOpen, true);
  s.press("Escape", s.body);
  assert.equal(s.paletteOpen, false);
});

test("닫힌 상태 — Esc 는 팔레트 쪽에서 아무 일도 안 한다(듣기를 뗐다) · 다른 키도 그대로 지나간다", () => {
  const s = scene();
  s.openPalette();
  s.press("Escape", s.body);
  s.log.length = 0;
  s.press("Escape", s.body);
  assert.deepEqual(s.log, ["window-bubble"], "팔레트가 전파를 끊지 않는다");
  s.openPalette();
  s.press("ArrowDown", s.body);
  s.press("a", s.body);
  assert.equal(s.paletteOpen, true, "Esc 가 아닌 키로는 안 닫힌다");
});

test("문서 패널 + 변경 보기(diff) — 팔레트가 닫혀 있으면 Esc 1번에 diff 만 닫힌다(기존 동작) · 다음 Esc 에 문서 패널", () => {
  const s = scene();
  s.openPalette();
  s.press("Escape", s.body); // 한 번 열고 닫아 둔다(뗀 듣기가 남지 않았는지도 함께)
  s.log.length = 0;
  s.openDocPanel();
  s.openDiff();
  s.press("Escape", s.body);
  assert.equal(s.diffOpen, false);
  assert.equal(s.docPanelOpen, true, "diff 만 닫힘");
  assert.deepEqual(s.log, ["diff"]);
  s.press("Escape", s.body);
  assert.equal(s.docPanelOpen, false);
  assert.deepEqual(s.log, ["diff", "docpanel", "window-bubble"]);
});

test("창 전체 포착 단계에서 Esc 를 먹는 겹창(diff)이 떠 있으면 그 겹창이 먼저 — 팔레트는 그 Esc 로 닫히지 않는다", () => {
  const s = scene();
  s.openPalette();
  s.openDiff();
  s.press("Escape", s.body);
  assert.equal(s.diffOpen, false);
  assert.equal(s.paletteOpen, true);
  assert.deepEqual(s.log, ["diff"]);
  s.press("Escape", s.body);
  assert.equal(s.paletteOpen, false);
  assert.deepEqual(s.log, ["diff", "palette:doc"]);
});

test("문서 패널이 열린 채 팔레트 — 입력칸 밖 Esc 1번에 팔레트만 닫힌다(문서 패널은 남는다)", () => {
  const s = scene();
  s.openDocPanel();
  s.openPalette();
  s.press("Escape", s.body);
  assert.equal(s.paletteOpen, false);
  assert.equal(s.docPanelOpen, true);
  assert.deepEqual(s.log, ["palette:doc"]);
});

test("팔레트가 이 듣기를 쓴다 — 열린 동안 document 에 걸고(정리 함수로 뗀다) · 팔레트 안 mousedown 은 입력칸 초점을 지킨다", () => {
  const src = readFileSync(new URL("../src/components/CommandPalette.tsx", import.meta.url), "utf8");
  // useEffect 가 listenPaletteEsc 의 반환(떼는 함수)을 그대로 정리 함수로 돌려준다 — window 가 아니라 document(거품 단계)
  assert.match(src, /useEffect\(\s*\(\) => listenPaletteEsc\(document, \{ isInput: \(t\) => t === input\.current, composing: \(\) => composingRef\.current, onClose \}\),\s*\[onClose\],?\s*\)/);
  assert.match(src, /composingRef\.current = ime\.composing;/);
  // 입력칸에서 난 Esc 는 지금 처리기가 받고 전파를 끊는다(문서 듣기와 겹치지 않게)
  assert.match(src, /e\.key === "Escape"\) \{\s*e\.preventDefault\(\);\s*e\.stopPropagation\(\);\s*onClose\(\);/);
  // 팔레트 안 빈 곳을 눌러도 입력칸 초점이 빠지지 않는다(입력칸 자체를 누를 때만 기본 동작)
  assert.match(src, /<div className="pal" onMouseDown=\{\(e\) => e\.target !== input\.current && e\.preventDefault\(\)\}>/);
});
