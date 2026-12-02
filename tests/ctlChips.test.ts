// 입력칸 칩 — 적용 시점을 사실대로: 바로 넣을 수 있는 세션(tmux·IDE 확장·열린 Codex)만 "지금 적용",
// 그 밖의 실행 중 세션은 "다음 실행부터". 바꿔 둔 값이 아직 안 들어갔으면 "지금 → 바꿀 값"
import { test } from "node:test";
import assert from "node:assert/strict";
import type { CtlFieldView, CtlView } from "../src/sessionCtl.ts";
import { applySummary, applyWhen, chipsOf } from "../src/ctlChips.ts";

const fv = (o: Partial<CtlFieldView> = {}): CtlFieldView => ({ current: null, set: null, when: "next_start", note: "", options: [], free: false, ...o });
const view = (o: Partial<CtlView> = {}): CtlView => ({
  sid: "s",
  agent: "claude",
  name: "n",
  place: "terminal",
  mode: fv({ current: "default" }),
  model: fv({ current: "opus" }),
  effort: fv({ current: "high" }),
  dialog: null,
  copy_risk: false,
  updated_at: null,
  updated_by: null,
  ...o,
});

test("적용 시점 — 바로 넣을 길이 있을 때만 지금 적용", () => {
  assert.equal(applyWhen({ place: "terminal", live: true }, { when: "next_start" }), "now", "tmux·IDE 확장");
  assert.equal(applyWhen({ place: "busy", live: true }, { when: "next_start" }), "when_idle", "일하는 중이면 쉬면 바로");
  assert.equal(applyWhen({ place: "terminal", live: false }, { when: "next_start" }), "next_run", "tmux·IDE 확장이 없는 실행 중 세션은 지금 적용이 아니다");
  assert.equal(applyWhen({ place: "terminal" }, { when: "next_start" }), "next_run", "모르면(옛 앱) 다음 실행부터");
  assert.equal(applyWhen({ place: "bg", live: false }, { when: "next_start" }), "next_run");
  assert.equal(applyWhen({ place: "ended", live: false }, { when: "next_start" }), "next_run");
  assert.equal(applyWhen({ place: "codex", live: true }, { when: "unsupported" }), "unsupported");
});

test("일하는 중인 tmux·IDE 터미널 세션 — place 는 terminal 이어도 Rust 가 live_wait 를 주면 '쉬면 바로 적용'", () => {
  assert.equal(applyWhen({ place: "terminal", live: true, live_wait: true }, { when: "next_start" }), "when_idle");
  assert.equal(applyWhen({ place: "terminal", live: true, live_wait: false }, { when: "next_start" }), "now", "쉬는 터미널 세션은 지금");
  assert.equal(applyWhen({ place: "terminal", live: false, live_wait: true }, { when: "next_start" }), "next_run", "넣을 길이 없으면 다음 실행부터");
});

test("칩 글 — 지금 값 · 아직 안 들어간 값은 화살표 · 요약은 가장 늦은 쪽", () => {
  const live = chipsOf(view({ live: true }));
  assert.deepEqual(
    live.map((c) => [c.field, c.text, c.when]),
    [
      ["mode", "기본(묻기)", "now"],
      ["model", "opus", "now"],
      ["effort", "high", "now"],
    ].map(([f, t, w]) => [f, f === "mode" ? live[0].text : t, w]),
  );
  assert.equal(applySummary(live), "지금 적용");
  const off = chipsOf(view({ live: false, model: fv({ current: "opus", set: "sonnet", in_effect: false }) }));
  assert.equal(off[1].text, "opus → sonnet");
  assert.equal(off[1].waiting, true);
  assert.match(off[1].title, /아직 세션에 들어가지 않았습니다/);
  assert.equal(applySummary(off), "다음 실행부터");
  assert.ok(!off.some((c) => c.when === "now"), "실행 중이어도 바로 넣을 길이 없으면 지금 적용은 하나도 없다");
  const mixed = chipsOf(view({ agent: "codex", place: "codex", live: true, mode: fv({ current: "workspace-write", when: "unsupported" }) }));
  assert.equal(applySummary(mixed), "지금 적용", "바꿀 수 없는 칸은 요약에서 뺀다");
  assert.equal(applySummary(chipsOf(view({ mode: fv({ when: "unsupported" }), model: fv({ when: "unsupported" }), effort: fv({ when: "unsupported" }) }))), "바꿀 수 없음");
  assert.equal(chipsOf(view({ effort: fv({ current: null }) }))[2].text, "확인 전");
});
