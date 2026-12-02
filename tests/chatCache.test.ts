// 세션 전환 깜빡임 막기 — 기억한 첫 페이지(열쇠 검사·최근 N개) · 같은 세션 동시 받기 합치기 · 바로 바꿀지 붙들지
import { test } from "node:test";
import assert from "node:assert/strict";
import type { ChatPage } from "../src/api";
import { makeChatCache, switchNow } from "../src/chatCache.ts";

const page = (id: string, n = 1) => ({ session: { id }, turns: Array.from({ length: n }, (_, i) => ({ id: i })), has_more: false }) as unknown as ChatPage;

test("기억한 페이지는 같은 세션에만 — 열쇠가 다른 페이지는 버린다", () => {
  const c = makeChatCache(4);
  c.put(page("a"));
  assert.equal(c.get("a")?.session.id, "a");
  assert.equal(c.get("b"), null);
  // 잘못 들어간 경우(다른 열쇠로 저장된 페이지)를 흉내 — put 은 session.id 로만 저장하므로 직접 바꿔 본다
  const p = page("a");
  c.put(p);
  (p.session as { id: string }).id = "x";
  assert.equal(c.get("a"), null, "열쇠가 어긋난 페이지는 쓰지 않는다");
  assert.equal(c.get("a"), null, "그리고 지운다");
});

test("최근 N개만 — 다시 쓴 세션은 가장 최근으로", () => {
  const c = makeChatCache(2);
  c.put(page("a"));
  c.put(page("b"));
  c.put(page("a")); // a 를 최근으로
  c.put(page("c")); // 가장 오래된 b 가 밀린다
  assert.ok(c.get("a"));
  assert.equal(c.get("b"), null);
  assert.ok(c.get("c"));
  assert.equal(c.size(), 2);
  c.forget("a");
  assert.equal(c.get("a"), null);
});

test("같은 세션을 동시에 두 번 받지 않는다 · 받은 페이지는 기억된다 · 실패는 기억하지 않는다", async () => {
  const c = makeChatCache();
  let calls = 0;
  let release!: () => void;
  const get = (id: string) =>
    new Promise<ChatPage>((res) => {
      calls++;
      release = () => res(page(id, 3));
    });
  const p1 = c.fetch("s", get);
  const p2 = c.fetch("s", get);
  assert.equal(p1, p2, "미리 받기와 대화 칸 첫 받기가 한 요청을 나눈다");
  release();
  await p1;
  assert.equal(calls, 1);
  assert.equal(c.get("s")?.turns.length, 3);
  // 끝난 뒤엔 새로 받는다
  const p3 = c.fetch("s", get);
  release();
  await p3;
  assert.equal(calls, 2);
  // 실패
  await assert.rejects(c.fetch("gone", () => Promise.reject(new Error("no rows"))));
  assert.equal(c.get("gone"), null);
  // 다른 세션 페이지가 오면 기억하지 않는다
  await c.fetch("y", () => Promise.resolve(page("z")));
  assert.equal(c.get("y"), null);
  assert.equal(c.get("z"), null);
});

test("바로 바꿀지 · 받는 동안 앞 화면을 붙들지", () => {
  assert.equal(switchNow("a", null, false), true, "닫기는 바로");
  assert.equal(switchNow(null, "b", false), true, "붙들 화면이 없으면 바로(빈 화면 → 채움)");
  assert.equal(switchNow("a", "a", false), true);
  assert.equal(switchNow("a", "b", true), true, "기억한 페이지가 있으면 바로 그 페이지로");
  assert.equal(switchNow("a", "b", false), false, "처음 여는 세션은 받는 동안 앞 화면을 붙든다");
});
