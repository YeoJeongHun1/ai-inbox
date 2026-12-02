// 알림 뒤 앱으로 돌아왔을 때 그 세션으로 옮길지 — 초안·방금 고름·설정 꺼짐이면 목록 표시만(noticePolicy.ts)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { PICK_GUARD_MS, noticeAction, noticeTarget } from "../src/noticePolicy.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const T = { session_id: "s-new", turn_id: 7, auto: true };
const idle = { selected: "s-old", draft: false, pickedAgoMs: null };

test("이벤트 값 — auto 가 없으면(이전 판) 켬, false 일 때만 끔 · 세션 ID 가 없으면 버린다", () => {
  assert.deepEqual(noticeTarget({ session_id: "a", turn_id: 3 }), { session_id: "a", turn_id: 3, auto: true });
  assert.deepEqual(noticeTarget({ session_id: "a", turn_id: null, auto: false }), { session_id: "a", turn_id: null, auto: false });
  assert.deepEqual(noticeTarget({ session_id: "a", turn_id: "x", auto: 0 }), { session_id: "a", turn_id: null, auto: true }, "false 가 아닌 값은 켬");
  assert.equal(noticeTarget({ session_id: "" }), null);
  assert.equal(noticeTarget({ turn_id: 1 }), null);
  assert.equal(noticeTarget(null), null);
  assert.equal(noticeTarget("s"), null);
});

test("평소(초안 없음·고른 지 오래·설정 켬)에는 그 세션으로 옮긴다", () => {
  assert.equal(noticeAction(T, idle), "open");
  assert.equal(noticeAction(T, { ...idle, selected: null }), "open", "아무 세션도 안 보고 있을 때");
  assert.equal(noticeAction(T, { ...idle, pickedAgoMs: PICK_GUARD_MS }), "open", "고른 지 5초가 지났으면");
  assert.equal(noticeAction(T, { ...idle, pickedAgoMs: 60_000 }), "open");
});

test("이미 그 세션을 보고 있으면 아무것도 하지 않는다", () => {
  assert.equal(noticeAction(T, { ...idle, selected: "s-new" }), "none");
  assert.equal(noticeAction({ ...T, auto: false }, { ...idle, selected: "s-new", draft: true }), "none");
});

test("쓰던 초안이 있으면 옮기지 않고 목록에서 표시만", () => {
  assert.equal(noticeAction(T, { ...idle, draft: true }), "flash");
});

test("방금(5초 안) 세션을 직접 골랐으면 표시만", () => {
  assert.equal(noticeAction(T, { ...idle, pickedAgoMs: 0 }), "flash");
  assert.equal(noticeAction(T, { ...idle, pickedAgoMs: PICK_GUARD_MS - 1 }), "flash");
  assert.equal(noticeAction(T, { ...idle, pickedAgoMs: -10 }), "open", "시계가 거꾸로면 고른 시각을 믿지 않는다");
});

test("설정을 끄면(auto: false) 늘 표시만", () => {
  assert.equal(noticeAction({ ...T, auto: false }, idle), "flash");
  assert.equal(noticeAction({ ...T, auto: false }, { ...idle, selected: null }), "flash");
});

test("연결 — 고르기마다 시각을 남기고, 지금 세션·초안을 넘기고, 목록 줄에 세션 ID, 설정에 스위치", () => {
  const app = read("src/App.tsx");
  assert.match(app, /const select = useCallback\(\(id: string\) => \{\s*notePick\(\);/, "목록·빠른 전환이 부르는 select 가 고른 시각을 남긴다");
  assert.match(app, /useNoticeOpen\(\s*\(t\) => \{[\s\S]*?select\(t\.session_id\);[\s\S]*?\},\s*\(\) => selectedRef\.current,\s*\)/);
  const jump = read("src/noticeJump.ts");
  assert.match(jump, /hasDraft\(selected\) \|\| hasAttachDraft\(selected\)/, "글과 첨부 초안 모두");
  assert.match(jump, /if \(act === "open"\) ref\.current\.open\(t\);\s*else if \(act === "flash"\) flashSessionRow\(t\.session_id\);/);
  assert.match(read("src/components/Sidebar.tsx"), /<li\s+className=\{`session [^\n]*\n\s+data-sid=\{s\.id\}/, "줄 모양 시험(<li class=\"session …)을 깨지 않게 class 뒤에");
  assert.match(read("src/components/Settings.tsx"), /checked=\{info\?\.notice_jump \?\? true\} onChange=\{\(e\) => setNum\("notice_jump"/, "기본 켬");
  assert.match(read("src/noticeFlash.css"), /\.session\.notice-flash/);
  assert.match(read("src-tauri/src/api.rs"), /"notify" \| "notify_body" \| crate::notice_jump::SETTING => value == 0 \|\| value == 1/);
});
