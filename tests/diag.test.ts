// 진단 복사 글 모양 — 가림은 Rust(diag.rs)가 하고, 여기서는 줄 짓기만(줄바꿈 섞인 값으로 가짜 줄을 끼우지 못하게)
import { test } from "node:test";
import assert from "node:assert/strict";
import { diagText } from "../src/diag.ts";
import { noticeTarget } from "../src/noticePolicy.ts";

test("키: 값 줄 + 기록 끝부분", () => {
  const txt = diagText({ rows: [{ key: "앱", value: "Conoti AI v0.14.0" }, { key: "claude", value: "2.1.299 · ~/.local/bin/claude" }], log: ["2026-11-09T00:00:00Z online"] }, "2026-11-09 09:00:00");
  assert.equal(
    txt,
    ["Conoti AI 진단 · 2026-11-09 09:00:00", "앱: Conoti AI v0.14.0", "claude: 2.1.299 · ~/.local/bin/claude", "", "폰 연결 기록(끝부분)", "2026-11-09T00:00:00Z online"].join("\n"),
  );
});

test("값 안의 줄바꿈은 한 줄로 · 기록이 없으면 그렇다고", () => {
  const txt = diagText({ rows: [{ key: "훅", value: "설치 3개\n가짜: 줄" }], log: [] }, "t");
  assert.ok(txt.includes("훅: 설치 3개 가짜: 줄"));
  assert.ok(!txt.split("\n").includes("가짜: 줄"));
  assert.ok(txt.endsWith("(기록 없음)"));
});

test("알림 이동 이벤트 값 검사", () => {
  assert.deepEqual(noticeTarget({ session_id: "abc", turn_id: 3 }), { session_id: "abc", turn_id: 3, auto: true });
  assert.deepEqual(noticeTarget({ session_id: "abc", turn_id: null, auto: false }), { session_id: "abc", turn_id: null, auto: false });
  assert.equal(noticeTarget({ session_id: 5 }), null);
  assert.equal(noticeTarget({ session_id: "" }), null);
  assert.equal(noticeTarget(null), null);
  assert.equal(noticeTarget("x"), null);
});
