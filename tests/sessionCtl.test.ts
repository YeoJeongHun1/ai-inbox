// 세션 설정(권한 모드·모델·effort — 0.14.0) — `npm test`.
// 1) 규칙(src/sessionCtl.ts): 이름표 · 경고 · 모델 이름 형식 · Codex effort 거르기 · 새 작업 값 · 확인 창 모드 목록
// 2) 이름이 Rust 와 같다(모드·effort·모델 별칭 목록 · Tauri 명령 · 설정 키 · 색인 ↔ 화면 data-set-id · 경고 글)
// 3) 화면(Vite SSR): 허용 카드의 [허용하고 모드 바꾸기]
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import {
  BYPASS_WARN,
  CLAUDE_EFFORTS,
  appliedText,
  liveLine,
  liveNow,
  CLAUDE_MODELS,
  CLAUDE_MODES,
  CODEX_SANDBOXES,
  type CtlFieldView,
  type CtlView,
  currentLabel,
  dialogModes,
  effortChoices,
  isFull,
  modeLabel,
  modelOk,
  nowSource,
  pending,
  setLabel,
  taskChoices,
  taskPick,
  warnOf,
} from "../src/sessionCtl.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const render = renderToStaticMarkup as (el: unknown) => string;
const h = createElement as (...a: unknown[]) => unknown;
type Comp = (p: unknown) => unknown;
let vite: ViteDevServer;
let UI: Record<string, Comp>;

before(async () => {
  vite = await createServer({
    root,
    configFile: false,
    logLevel: "silent",
    appType: "custom",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
    esbuild: { jsx: "automatic" },
  });
  UI = (await vite.ssrLoadModule("/src/components/PromptCards.tsx")) as Record<string, Comp>;
});
after(async () => {
  await vite?.close();
});

const fv = (over: Partial<CtlFieldView> = {}): CtlFieldView => ({
  current: null,
  set: null,
  when: "next_start",
  note: "",
  options: [
    { v: "default", label: "기본(매번 묻기)" },
    { v: "bypassPermissions", label: "전부 허용", warn: "Rust 경고" },
  ],
  free: false,
  ...over,
});

test("이름표 · 경고 · 지금/덮어쓰기 글", () => {
  assert.equal(modeLabel("acceptEdits"), "편집 자동 허용");
  assert.equal(modeLabel("manual"), modeLabel("default"));
  assert.equal(modeLabel("새 모드"), "새 모드", "모르는 값은 그대로");
  assert.equal(modeLabel(null), "알 수 없음");
  assert.equal(setLabel("mode", null), "CLI 설정 따름");
  assert.equal(setLabel("model", "opus"), "opus");
  assert.equal(currentLabel("effort", null), "확인 전");
  assert.ok(isFull("bypassPermissions") && isFull("danger-full-access") && !isFull("auto"));
  assert.equal(warnOf(fv(), "bypassPermissions"), "Rust 경고", "Rust 가 준 경고가 앞선다");
  assert.equal(warnOf(fv({ options: [] }), "danger-full-access"), BYPASS_WARN);
  assert.equal(warnOf(fv(), "default"), null);
  assert.ok(pending(fv({ current: "default", set: "plan" })) && !pending(fv({ current: "plan", set: "plan" })) && !pending(fv()));
});

test("바로 넣은 칸 — 지금 값은 넣은 값이고 '다음 이어 실행부터' 표시는 없다(Rust in_effect 를 따른다)", () => {
  // 바로 넣은 값(새 요청이 기록을 알려 오기 전) — Rust 가 current 를 넣은 값으로 · current_src live · in_effect
  const live = fv({ current: "plan", set: "plan", current_src: "live", in_effect: true });
  assert.ok(liveNow(live) && !pending(live));
  // 그 뒤 새 요청이 별칭의 전체 이름을 알려 옴 — 글은 달라도 들어가 있음
  const alias = fv({ current: "claude-opus-5-5", set: "opus", in_effect: true });
  assert.ok(!liveNow(alias) && !pending(alias));
  // 넣지 못함(failed · pending · next_resume) — 기록 값 그대로 · 다음 이어 실행부터
  const failed = fv({ current: "auto", set: "plan", in_effect: false });
  assert.ok(!liveNow(failed) && pending(failed));
  // in_effect 가 없는 보기 — 값 비교(바로 넣은 칸은 빼고) · 덮어쓰기가 없으면 표시 없음
  assert.ok(pending(fv({ current: "auto", set: "plan" })) && !pending(fv({ current: "auto", set: "plan", current_src: "live" })));
  assert.ok(!pending(fv({ current: "auto", set: null, in_effect: false })));
  // 화면 — 바로 넣은 칸에 "바로 넣음" 표시
  const src = read("src/components/SessionCtl.tsx");
  assert.ok(src.includes("liveNow(fv) && (") && src.includes("바로 넣음") && src.includes("ctl-badge-live"));
});

test("화면에서 읽은 모드(current_src screen) — '바로 넣음' 표시 없이 in_effect 를 따르고, 출처 글이 다르다", () => {
  const screen = fv({ current: "acceptEdits", set: "plan", current_src: "screen", in_effect: false });
  assert.ok(!liveNow(screen) && pending(screen));
  assert.ok(!pending(fv({ current: "plan", set: "plan", current_src: "screen", in_effect: true })));
  assert.match(nowSource(screen), /화면 아래 줄/);
  assert.match(nowSource(fv({ current: "plan", current_src: "live" })), /바로 넣은/);
  assert.match(nowSource(fv({ current: "plan" })), /훅·기록/);
  assert.ok(read("src/components/SessionCtl.tsx").includes("title={nowSource(fv)}"));
});

test("모델 이름 형식 — Rust session_ctl::model_ok 와 같은 규칙", () => {
  for (const ok of ["opus", "sonnet[1m]", "claude-opus-5-5", "gpt-6.1-sol", "us.anthropic.claude-sonnet-5-5:0"]) assert.ok(modelOk(ok), ok);
  for (const bad of ["", "--dangerously-skip-permissions", "a b", 'x"y', "모델", "m".repeat(65), "a;rm"]) assert.ok(!modelOk(bad), bad);
});

test("Codex 는 고른 모델이 받는 effort 만", () => {
  const view = {
    agent: "codex",
    model: fv({ current: "gpt-a", options: [{ v: "gpt-a", label: "A", efforts: ["low", "ultra"] }, { v: "gpt-b", label: "B" }] }),
    effort: fv({ options: ["low", "medium", "ultra"].map((v) => ({ v, label: v })) }),
  } as unknown as CtlView;
  assert.deepEqual(effortChoices(view, null).map((o) => o.v), ["low", "ultra"], "지금 모델");
  assert.deepEqual(effortChoices(view, "gpt-b").map((o) => o.v), ["low", "medium", "ultra"], "목록이 없으면 전체");
  assert.deepEqual(effortChoices({ ...view, agent: "claude" } as CtlView, "gpt-a").length, 3);
});

test("새 작업 값 — 빈 칸은 빼고, 셋 다 비면 null · 모델 형식 오류는 거절", () => {
  assert.equal(taskPick("", " ", ""), null);
  assert.deepEqual(taskPick("plan", " sonnet ", "high"), { mode: "plan", model: "sonnet", effort: "high" });
  assert.deepEqual(taskPick("", "", "max"), { effort: "max" });
  assert.throws(() => taskPick("", "--x", ""));
  assert.deepEqual(taskChoices("codex").modes, CODEX_SANDBOXES);
  assert.deepEqual(taskChoices("claude").efforts, CLAUDE_EFFORTS);
});

test("확인 창 모드 목록 — 지금 모드는 빼고, 전부 허용·묻지 않음은 경고", () => {
  assert.deepEqual(dialogModes("default").map((m) => m.v), ["acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"]);
  assert.deepEqual(dialogModes("manual").map((m) => m.v), dialogModes("default").map((m) => m.v));
  assert.equal(dialogModes(null).length, CLAUDE_MODES.length);
  const warned = dialogModes("plan").filter((m) => m.warn).map((m) => m.v);
  assert.deepEqual(warned, ["dontAsk", "bypassPermissions"]);
  assert.ok(dialogModes("plan").find((m) => m.v === "bypassPermissions")!.warn!.includes("시작했을 때만"));
});

test("이름이 Rust 와 같다 — 목록 · 명령 · 설정 · 색인 · 경고 글", () => {
  const rs = read("src-tauri/src/session_ctl.rs");
  const list = (name: string) => {
    const m = rs.match(new RegExp(`pub const ${name}: \\[&str; \\d+\\] = \\[(.*?)\\];`));
    assert.ok(m, name);
    return [...m![1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
  };
  assert.deepEqual(list("CLAUDE_MODES"), [...CLAUDE_MODES]);
  assert.deepEqual(list("CLAUDE_EFFORTS"), [...CLAUDE_EFFORTS]);
  assert.deepEqual(list("CLAUDE_MODELS"), [...CLAUDE_MODELS]);
  assert.deepEqual(list("CODEX_SANDBOXES"), [...CODEX_SANDBOXES]);
  assert.ok(rs.includes(`"${BYPASS_WARN}"`), "경고 글이 같다");
  const api = read("src/api.ts");
  const lib = read("src-tauri/src/lib.rs");
  for (const cmd of ["session_ctl_get", "session_ctl_set"]) {
    assert.ok(api.includes(`"${cmd}"`), cmd);
    assert.ok(lib.includes(`session_ctl::${cmd}`), `lib.rs 에 등록: ${cmd}`);
  }
  assert.ok(read("src-tauri/src/relay/ctl_rpc.rs").includes('pub const SETTING: &str = "ctl_phone";'));
  assert.ok(read("src/components/Settings.tsx").includes('setNum("ctl_phone"'));
  assert.ok(read("src/components/Settings.tsx").includes('data-set-id="prompts-ctl-phone"') && read("src/settingsIndex.ts").includes('id: "prompts-ctl-phone"'));
  // 바로 넣기 설정 — Rust 키 · 화면 · 색인 · 허용 목록
  assert.ok(read("src-tauri/src/session_live.rs").includes('pub const SETTING: &str = "ctl_live";'));
  assert.ok(read("src/components/Settings.tsx").includes('setNum("ctl_live"'));
  assert.ok(read("src/components/Settings.tsx").includes('data-set-id="prompts-ctl-live"') && read("src/settingsIndex.ts").includes('id: "prompts-ctl-live"'));
  assert.ok(read("src/components/Settings.tsx").includes('data-set-id="prompts-ide-ext"') && read("src/settingsIndex.ts").includes('id: "prompts-ide-ext"'));
  assert.ok(read("src-tauri/src/api.rs").includes("crate::session_live::setting_ok(k, value)"));
  // 화면은 모드 이름만 보낸다 — 규칙·updatedPermissions 를 짓는 곳이 없다
  for (const f of ["src/sessionCtl.ts", "src/components/SessionCtl.tsx", "src/components/PromptCards.tsx"]) {
    assert.ok(!read(f).includes("updatedPermissions") && !read(f).includes('"setMode"'), f);
  }
});

test("세션 설정·실행 옵션 화면의 ctl-* 클래스는 모두 App.css 에 규칙이 있다", () => {
  const css = read("src/App.css");
  const used = new Set<string>();
  for (const f of ["src/components/SessionCtl.tsx", "src/components/NewTaskDialog.tsx", "src/components/PromptCards.tsx"]) {
    for (const m of read(f).matchAll(/className=(?:"([^"]*)"|\{([^}]*)\})/g)) {
      for (const c of (m[1] ?? m[2]).matchAll(/\bctl-[\w-]+/g)) used.add(c[0]);
    }
  }
  assert.ok(used.size >= 8, `찾은 클래스: ${[...used].join(" ")}`);
  for (const c of used) {
    assert.ok(new RegExp(`\\.${c}(?![\\w-])`).test(css), `App.css 에 .${c} 규칙이 없다`);
  }
  // 머리줄은 띄어 놓는다(이름 · 지금 값 · 배지가 붙어 보이지 않게)
  const head = css.slice(css.indexOf("\n.ctl-row-head {"));
  assert.ok(/^[^}]*display:\s*flex[^}]*gap:/.test(head.slice(1)), ".ctl-row-head 는 flex + gap");
  assert.ok(/\n\.ctl-badge \{[^}]*border-radius:\s*var\(--r-pill\)/.test(css), "배지는 알약 모양");
});

test("새 작업 실행 옵션 — Codex 면 샌드박스·모델·effort", async () => {
  const g = globalThis as { localStorage?: unknown };
  const saved = g.localStorage;
  const mod = (await vite.ssrLoadModule("/src/components/NewTaskDialog.tsx")) as Record<string, Comp>;
  const draw = (agent: string) => {
    g.localStorage = { getItem: (k: string) => (k === "ai-inbox.new-task-agent" ? agent : null), setItem: () => {}, removeItem: () => {} };
    try {
      return render(h(mod.NewTaskDialog, { toast: () => {}, onClose: () => {}, onStarted: () => {} }));
    } finally {
      g.localStorage = saved;
    }
  };
  const codex = draw("codex");
  assert.ok(codex.includes("실행 옵션 — 샌드박스·모델·effort") && codex.includes('aria-label="샌드박스"'), "Codex");
  const claude = draw("claude");
  assert.ok(claude.includes("실행 옵션 — 권한 모드·모델·effort") && claude.includes('aria-label="권한 모드"'), "Claude");
});

test("항상 허용 띠가 떠 있으면 맨 위 오크 바가 띠 높이만큼 늘어 띠가 제목·상태 줄을 가리지 않는다", () => {
  const css = read("src/App.css");
  const rule = (sel: string) => {
    const at = css.indexOf(`\n${sel} {`);
    assert.ok(at >= 0, `${sel} 규칙이 없다`);
    return css.slice(at, css.indexOf("}", at));
  };
  assert.ok(/--auto-band:\s*\d+px/.test(rule("body:has(.auto-bar)")));
  assert.ok(/--auto-band:\s*\d+px/.test(rule("body:has(.auto-bar:not(.dlg)):has(.auto-bar.dlg)")), "띠 두 개");
  assert.ok(/padding-top:\s*var\(--auto-band\)/.test(rule("body:has(.auto-bar) :is(.side-head, .doc-head)")));
  assert.ok(/padding-top:\s*calc\(8px \+ var\(--auto-band\)\)/.test(rule("body:has(.auto-bar) .chat-head")));
  // 띠 자체는 그대로 모든 창 위(fixed · TopLayer)
  assert.ok(/position:\s*fixed/.test(rule(".auto-bar")));
  assert.ok(read("src/components/ImageAutoBar.tsx").includes("<TopLayer>"));
});

test("허용 카드 — [허용하고 모드 바꾸기]", () => {
  const out = render(h(UI.ModeOffer, { current: "default", busy: false, onApply: () => {} }));
  assert.ok(out.includes("허용하고 모드 바꾸기") && out.includes('data-pc-mode="1"'));
  assert.ok(out.includes("(acceptEdits)") && !out.includes("(default)"), "지금 모드는 목록에 없다");
  assert.ok(out.includes("disabled"), "고르기 전에는 단추가 꺼져 있다");
  assert.ok(out.includes("기본(매번 묻기)"), "지금 모드를 보인다");
});

test("바로 넣기 결과 글 — now · pending · failed · next_resume", () => {
  assert.equal(appliedText("모델", "opus", "now", null), "모델: opus — 지금 세션에 넣었습니다");
  assert.ok(appliedText("모델", "opus", "now", "쓰던 글을 되돌리지 못했을 수 있습니다").endsWith("(쓰던 글을 되돌리지 못했을 수 있습니다)"));
  assert.equal(appliedText("effort", "high", "pending", "일하는 중 — 이 턴이 끝나 세션이 쉬면 넣습니다"), "effort: high — 일하는 중 — 이 턴이 끝나 세션이 쉬면 넣습니다");
  assert.ok(appliedText("권한 모드", "계획", "failed", "Cursor에서 도는 세션에는…").includes("바로 넣지 못함: Cursor"));
  assert.ok(appliedText("모델", "opus", "next_resume", null).includes("다음에 이어 실행할 때부터"));
  assert.ok(appliedText("모델", "opus", undefined, null).includes("다음에 이어 실행할 때부터"), "옛 PC 응답(applied 없음)");
  // 터미널 줄 — Claude · 터미널에서 돌 때만
  assert.equal(liveLine({ agent: "claude" }), null);
  assert.ok(liveLine({ agent: "codex", term: "Codex", live: true })!.includes("다음 턴부터"));
  assert.equal(liveLine({ agent: "codex", term: "Codex", live: false }), null);
  assert.ok(liveLine({ agent: "claude", term: "tmux", live: true })!.includes("바로 넣습니다"));
  assert.ok(liveLine({ agent: "claude", term: "tmux", live: false })!.includes("꺼 두어"));
  assert.ok(liveLine({ agent: "claude", term: "Cursor", live: false })!.startsWith("Cursor에서 실행 중"));
  // IDE 확장(VS Code 계열) — 연결되면 live, 아니면 까닭마다 다른 안내
  assert.ok(liveLine({ agent: "claude", term: "Cursor", live: true, ide_ext: "ok" })!.includes("바로 넣습니다"));
  assert.ok(liveLine({ agent: "claude", term: "Cursor", live: false, ide_ext: "missing" })!.includes("확장을 설치하면"));
  assert.ok(liveLine({ agent: "claude", term: "VS Code", live: false, ide_ext: "untracked" })!.includes("다시 시작하면"));
  assert.ok(liveLine({ agent: "claude", term: "Cursor", live: false, ide_ext: "ok" })!.includes("꺼 두어"));
  assert.ok(liveLine({ agent: "claude", term: "Windsurf", live: false, ide_ext: "no_shell_integration" })!.includes("셸 통합"));
  assert.ok(liveLine({ agent: "claude", term: "iTerm2", live: false })!.includes("tmux 안에서 실행하면"));
});
