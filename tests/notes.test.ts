// 동의·권한·경고 문구는 접지 않는다(src/components/Note.tsx 원칙) — 접는 <Note> 안에 들어가면 실패
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

/** 문구가 접는 <Note>…</Note> 안에 있나 */
export function insideNote(src: string, phrase: string): boolean {
  const at = src.indexOf(phrase);
  assert.ok(at >= 0, `문구를 찾지 못함: ${phrase}`);
  const before = src.slice(0, at);
  return before.lastIndexOf("<Note") > before.lastIndexOf("</Note>");
}

// [파일, 접으면 안 되는 문구(권한·동의 고지의 핵심 구절)]
const MUST_SHOW: [string, string][] = [
  ["src/components/Settings.tsx", "첨부 이미지 폴더 읽기 허용"], // 훅 설치 — settings.json 에 읽기 허용 규칙을 넣는다
  ["src/components/Settings.tsx", "승인은 묻지 않고"], // Codex — 꺼진 세션을 승인 없이 이어서 실행, 전권 세션은 낮춤
  ["src/components/Settings.tsx", "따로 암호화하지는 않습니다"], // 음성 대화 기록 — 이 PC DB 에만 · 암호화 없음 · 다음 요청과 함께 그 세션의 AI 로
  ["src/components/Settings.tsx", "그 세션의 AI(Claude Code·Codex)가 읽을 수"],
];

test("권한 고지는 접는 Note 에 넣지 않는다", () => {
  for (const [file, phrase] of MUST_SHOW) {
    const src = readFileSync(new URL(`../${file}`, import.meta.url), "utf8");
    assert.equal(insideNote(src, phrase), false, `${file}: "${phrase}" 가 접는 <Note> 안에 있다`);
  }
});

test("insideNote 판정", () => {
  assert.equal(insideNote("<Note>가 나</Note> <p>다</p>", "다"), false);
  assert.equal(insideNote("<p>가</p> <Note small>나 다</Note>", "다"), true);
});
