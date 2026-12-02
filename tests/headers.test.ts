// 폰 답 머리말 — 새 이름(Conoti AI)으로 보내고, 옛 이름(AI Inbox) 기록도 계속 읽는다. `npm test`
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { LEGACY_REPLY_HEADER, phoneReply, REPLY_HEADER } from "../src/headers.ts";

const rust = readFileSync(new URL("../src-tauri/src/conoti.rs", import.meta.url), "utf8");

test("머리말이 Rust 상수와 글자 그대로 같다", () => {
  assert.ok(rust.includes(`pub const REPLY_HEADER: &str = "${REPLY_HEADER}";`));
  assert.ok(rust.includes(`pub const LEGACY_REPLY_HEADER: &str = "${LEGACY_REPLY_HEADER}";`));
  assert.ok(REPLY_HEADER.includes("Conoti AI") && LEGACY_REPLY_HEADER.includes("AI Inbox"));
});

test("새·옛 머리말 모두 같은 모양으로 푼다", () => {
  for (const h of [REPLY_HEADER, LEGACY_REPLY_HEADER]) {
    assert.deepEqual(phoneReply(`${h}\n요청: 빌드\n\n배포해 줘`), { title: "빌드", body: "배포해 줘" });
    assert.deepEqual(phoneReply(`${h}\n요청: 사진만`), { title: "사진만", body: "" });
  }
  assert.equal(phoneReply("그냥 친 말"), null);
  assert.equal(phoneReply(null), null);
  // 머리말이 글 중간에 있으면 폰 답이 아니다
  assert.equal(phoneReply(`앞말 ${REPLY_HEADER}\n요청: x\n\ny`), null);
});
