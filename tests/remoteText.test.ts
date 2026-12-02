// 계정 연결 오류 안내 — 서버 확정(r4.3) 새 코드가 화면 안내를 갖고, 모르는 코드는 안내 없이(Rust 일반 오류 문장만) 둔다. `npm test`
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ACCOUNT_ERR_HINT } from "../src/remoteText.ts";

test("STEPUP_FAILED·PERMIT_UNAVAILABLE 안내(앱과 같은 말투)", () => {
  for (const code of ["STEPUP_FAILED", "PERMIT_UNAVAILABLE"]) {
    const hint = ACCOUNT_ERR_HINT[code];
    assert.ok(hint && /(니다|세요)\.$/.test(hint), `${code}: ${hint}`); // 앱 문구와 같은 말투(…합니다 · …하세요)
  }
  assert.equal(ACCOUNT_ERR_HINT["SOMETHING_NEW"], undefined);
});

test("화면 안내가 있는 코드는 Rust 오류 문장도 따로 있다", () => {
  const rust = readFileSync(new URL("../src-tauri/src/relay/remote_text.rs", import.meta.url), "utf8");
  for (const code of Object.keys(ACCOUNT_ERR_HINT)) {
    assert.ok(rust.includes(`"${code}" =>`) || rust.includes(`| "${code}"`), `remote_text.rs enroll_error 에 ${code}`);
  }
});

test("계정 연결 소개·README 가 서버로 가는 권한 사본(미러)을 알린다 — 보내는 것과 보내지 않는 것", async () => {
  const { ACCOUNT } = await import("../src/remoteText.ts");
  for (const w of ["단계", "기기 종류", "기기 관리 권한 여부", "보류 여부", "접속 경로 종류", "임의 번호", "코노티 서버에 알립니다"]) {
    assert.ok(ACCOUNT.intro.includes(w), `소개 문구에 ${w}`);
  }
  assert.match(ACCOUNT.intro, /기기 이름·대화·첨부는 보내지 않습니다\.$/);
  const readme = readFileSync(new URL("../README.md", import.meta.url), "utf8");
  const row = readme.split("\n").find((l) => l.startsWith("| **코노티 계정에 연결한 PC 만**"));
  assert.ok(row, "README 의 '서버가 보는 것' 표에 계정 연결 PC 줄");
  for (const w of ["단계", "기기 종류", "기기 관리 권한 여부", "보류 여부", "접속 경로 종류", "임의 번호", "기기 이름 · 대화 · 첨부"]) {
    assert.ok(row.includes(w), `README 줄에 ${w}`);
  }
});
