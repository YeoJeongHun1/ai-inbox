// 세션 정리 화면 규칙 — 묶음 · 미리 체크 · 적용할 id · 요약/결과/배지 문구. 시각은 모두 지금 기준 상대 시각, 이름은 가짜.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  agoText,
  autoLine,
  badgeText,
  buttonTitle,
  countLabel,
  countsOf,
  displayName,
  emptyLine,
  groupItems,
  groupState,
  heldGroups,
  heldLine,
  initialChecks,
  isClean,
  KIND_LABEL,
  KIND_NOTE,
  keptLine,
  modeNote,
  reasonBadges,
  reasonLine,
  REASON_HINT,
  REASON_LABEL,
  resultLine,
  subLine,
  summaryLine,
  toApply,
  toggleGroup,
  undoLine,
  TIDY_MODES,
  type TidyApplied,
  type TidyHeld,
  type TidyReason,
  type TidyItem,
  type TidyKept,
  type TidyStatus,
} from "../src/sessionTidy.ts";

const DAY = 86_400_000;
const now = Date.now();
const ago = (ms: number) => new Date(now - ms).toISOString();
const cfg = { unnamed_days: 7, old_days: 14, idle_days: 3 };
const zero: TidyKept = { unread: 0, pinned: 0, active: 0, pending: 0, sched: 0, history: 0, must: 0 };

function item(id: string, kind: TidyItem["kind"], over: Partial<TidyItem> = {}): TidyItem {
  const recommend = kind === "dup" || kind === "unnamed" || kind === "empty";
  return {
    id,
    name: kind === "unnamed" || kind === "empty" ? null : `name-${id}`,
    label: null,
    project: "proj-x",
    agent: "claude",
    last_at: ago(10 * DAY),
    turns: 2,
    kind,
    why: kind === "dup" ? "dup_newer" : kind === "unnamed" ? "quiet" : kind === "old" ? "old" : kind === "empty" ? "empty" : "idle",
    recommend,
    can_tidy: kind !== "idle",
    life: kind === "idle" ? "live" : "ended",
    reasons: kind === "old" ? ["old_default"] : kind === "idle" ? ["running"] : [],
    ...over,
  };
}

const sample = [
  item("o1", "old"),
  item("d1", "dup"),
  item("i1", "idle"),
  item("u1", "unnamed", { turns: 1 }),
  item("u2", "unnamed"),
  item("e1", "empty", { turns: 0, last_at: null }),
  item("e2", "empty", { turns: 0, last_at: ago(2 * DAY) }),
];

test("분류 순서대로 묶고 빈 분류는 뺀다", () => {
  const g = groupItems(sample);
  assert.deepEqual(
    g.map((x) => [x.kind, x.items.map((i) => i.id).join(",")]),
    [
      ["dup", "d1"],
      ["unnamed", "u1,u2"],
      ["old", "o1"],
      ["idle", "i1"],
      ["empty", "e1,e2"],
    ],
    "빈 세션은 맨 아래",
  );
  assert.deepEqual(groupItems([item("o9", "old")]).map((x) => x.kind), ["old"]);
});

test("권장 항목만 미리 체크(빈 세션 포함) — 남기기 권장·실행 중은 해제", () => {
  assert.deepEqual([...initialChecks(sample)].sort(), ["d1", "e1", "e2", "u1", "u2"]);
  assert.deepEqual(countsOf(sample), { recommend: 3, keep: 1, idle: 1, empty: 2 }, "정리 권장 수에는 빈 세션을 넣지 않는다");
});

test("권장대로는 체크와 무관하게 권장 전부, 선택한 것만은 체크한 것 — 실행 중은 어느 쪽에도 없다", () => {
  const checked = new Set(["o1", "i1", "u2"]);
  assert.deepEqual(toApply("recommended", sample, checked), ["d1", "u1", "u2", "e1", "e2"], "권장대로에는 빈 세션도 든다");
  assert.deepEqual(toApply("selected", sample, checked), ["o1", "u2"], "실행 중 i1 은 체크돼 있어도 빠진다");
  assert.deepEqual(toApply("selected", sample, new Set()), []);
});

test("분류의 모두 체크 — 중간 상태와 켜고 끄기(실행 중은 건드리지 않음)", () => {
  const [, unnamed] = groupItems(sample);
  assert.equal(groupState(unnamed, new Set()), "none");
  assert.equal(groupState(unnamed, new Set(["u1"])), "some");
  assert.equal(groupState(unnamed, new Set(["u1", "u2"])), "all");
  const on = toggleGroup(unnamed, new Set(["o1"]), true);
  assert.deepEqual([...on].sort(), ["o1", "u1", "u2"]);
  const off = toggleGroup(unnamed, on, false);
  assert.deepEqual([...off], ["o1"]);
  const idle = groupItems(sample)[3];
  assert.deepEqual([...toggleGroup(idle, new Set(), true)], [], "실행 중은 체크 대상이 아니다");
});

test("요약 — 정리 권장 · 남길 만한 · 실행 중(목록에 보이는 것만), 정리할 게 없으면 깨끗합니다", () => {
  assert.equal(summaryLine(sample), "정리 권장 3개 · 남길 만한 1개 · 실행 중 1개(건드리지 않음)");
  // 빈 세션이 100개여도 요약 수는 그대로
  const many = [...sample, ...Array.from({ length: 100 }, (_, i) => item(`ex${i}`, "empty", { turns: 0 }))];
  assert.equal(summaryLine(many), "정리 권장 3개 · 남길 만한 1개 · 실행 중 1개(건드리지 않음)");
  assert.equal(countsOf(many).empty, 102);
  // 빈 세션만 있으면 목록 기준으로는 깨끗하다 — 맨 아래 한 줄만 남는다
  assert.ok(isClean([item("e9", "empty", { turns: 0 })]));
  assert.equal(summaryLine([item("e9", "empty", { turns: 0 })]), "깨끗합니다 — 정리할 세션이 없습니다");
  assert.equal(emptyLine(97), "목록에 나오지 않는 빈 세션 97개 · 함께 정리");
  assert.equal(summaryLine([item("o1", "old")]), "정리 권장 0개 · 남길 만한 1개");
  assert.equal(summaryLine([]), "깨끗합니다 — 정리할 세션이 없습니다");
  assert.ok(isClean([item("i1", "idle")]));
  assert.equal(summaryLine([item("i1", "idle")]), "깨끗합니다 — 정리할 세션이 없습니다 · 실행 중 1개(건드리지 않음)");
  assert.ok(!isClean(sample));
});

test("이유 한 줄은 규칙과 기준 일수를 그대로 — 모델 분석처럼 쓰지 않는다", () => {
  assert.equal(reasonLine(item("d", "dup", { why: "dup_running" }), cfg), "같은 이름의 세션이 실행 중입니다");
  assert.equal(reasonLine(item("d", "dup"), cfg), "같은 이름의 더 최근 세션이 있습니다");
  assert.equal(reasonLine(item("e", "empty"), cfg), "요청 기록이 없어 목록에 나오지 않습니다");
  assert.equal(KIND_LABEL.empty, "목록에 나오지 않는 빈 세션");
  assert.match(KIND_NOTE.empty, /목록에 나오지 않는/);
  assert.match(KIND_NOTE.empty, /정리 권장 수에는 넣지 않고/);
  assert.equal(reasonLine(item("u", "unnamed"), { ...cfg, unnamed_days: 3 }), "이름 없이 3일 넘게 쓰지 않았습니다");
  assert.equal(reasonLine(item("o", "old"), cfg), "14일 넘게 쓰지 않았습니다");
  assert.match(reasonLine(item("i", "idle", { life: "live?" }), cfg), /3일 넘게 쉬고 있습니다\(실행 확인 못 함\)$/);
  const all = [...sample.map((i) => reasonLine(i, cfg)), ...TIDY_MODES.map((m) => m.note), summaryLine(sample), buttonTitle(null)].join("\n");
  assert.ok(!/AI|인공지능|모델이 분석/.test(all), all);
  assert.match(buttonTitle(null), /규칙으로 분석/);
});

test("줄 이름과 둘째 줄 — 이름 없음 · 알아보기용 이름 · 활동 없음", () => {
  assert.equal(displayName(item("u", "unnamed")), "이름 없음");
  assert.equal(displayName(item("d", "dup")), "name-d");
  assert.equal(displayName(item("d", "dup", { name: "  " })), "이름 없음");
  const u = item("u", "unnamed", { label: "로그 정리 요청", agent: "codex", last_at: ago(3 * DAY + 60_000) });
  assert.equal(subLine(u, now), "「로그 정리 요청」 · proj-x · Codex · 마지막 활동 3일 전 · 요청 2개");
  const empty = item("e", "unnamed", { label: "proj-x", last_at: null, turns: 0 });
  assert.equal(subLine(empty, now), "proj-x · 활동 기록 없음 · 요청 없음", "폴더 이름과 같은 알아보기 이름은 한 번만");
  assert.equal(agoText(null, now), "기록 없음");
  assert.equal(agoText(ago(10 * 60_000), now), "방금");
  assert.equal(agoText(ago(5 * 3_600_000), now), "5시간 전");
  assert.equal(agoText(ago(DAY - 60_000), now), "23시간 전");
  assert.equal(agoText(ago(DAY + 60_000), now), "1일 전");
  assert.equal(agoText("not a date", now), "기록 없음");
});

test("결과 한 줄 — 보관 수 · 건너뛴 까닭", () => {
  const r: TidyApplied = { archived: 4, empty: 0, skipped: 0, changed: 0, kept: zero, batch: "b1", ids: [], undo: null };
  assert.equal(resultLine(r), "4개를 보관했습니다");
  assert.equal(resultLine({ ...r, archived: 100, empty: 97 }), "100개를 보관했습니다(목록에 나오지 않는 빈 세션 97개 포함)");
  assert.equal(
    resultLine({ ...r, archived: 2, skipped: 3, changed: 1, kept: { ...zero, pinned: 1, must: 1 } }),
    "2개를 보관했습니다 · 3개는 건너뜀(상태가 바뀜 1 · 고정 1 · 반드시 답할 사항 1)",
  );
  assert.equal(resultLine({ ...r, archived: 0, skipped: 1, changed: 1 }), "보관한 세션이 없습니다 · 1개는 건너뜀(상태가 바뀜 1)");
  assert.equal(keptLine(zero), "");
  assert.equal(keptLine({ ...zero, unread: 2, active: 1, sched: 1 }), "안 읽은 결과 2 · 실행·진행 중 1 · 걸린 예약 1");
});

test("단추 개수 — 보이는 세션과 빈 세션을 나눠", () => {
  assert.equal(countLabel(["d1", "u1", "e1", "e2"], sample), " (2개 + 빈 세션 2개)");
  assert.equal(countLabel(["d1"], sample), " (1개)");
  assert.equal(countLabel(["e1"], sample), " (빈 세션 1개)");
  assert.equal(countLabel([], sample), "");
});

test("자동 보관 알림 — 보이는 세션과 빈 세션을 나눠 적는다(Rust auto_line 과 같은 글)", () => {
  assert.equal(autoLine(1, 6), "세션 정리 규칙으로 목록의 세션 1개 · 목록에 나오지 않는 빈 세션 6개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
  assert.equal(autoLine(0, 6), "세션 정리 규칙으로 목록에 나오지 않는 빈 세션 6개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
  assert.equal(autoLine(2, 0), "세션 정리 규칙으로 목록의 세션 2개를 보관했습니다 — 7일 안에 되돌릴 수 있습니다");
});

test("배지 — 끄기·0 이면 없음, 100 이상은 99+", () => {
  const st: TidyStatus = { mode: 1, cfg, badge: 5, badge_at: ago(0), last_run: ago(0), last_auto: null, undo: null };
  assert.equal(badgeText(st), "5");
  assert.equal(badgeText({ ...st, badge: 0 }), null);
  assert.equal(badgeText({ ...st, mode: 0 }), null);
  assert.equal(badgeText({ ...st, mode: 2, badge: 150 }), "99+");
  assert.equal(badgeText(null), null);
  assert.match(buttonTitle(st), /정리 권장 5개$/);
});

test("되돌리기 안내 — 기한 안에서만", () => {
  const until = new Date(now + 6 * DAY);
  const line = undoLine({ n: 3, at: ago(DAY), until: until.toISOString() }, now);
  assert.ok(line?.startsWith("마지막 정리 3개를 ") && line.endsWith("까지 되돌릴 수 있습니다"), String(line));
  assert.equal(undoLine({ n: 3, at: ago(8 * DAY), until: ago(DAY) }, now), null, "7일이 지났다");
  assert.equal(undoLine({ n: 0, at: ago(0), until: until.toISOString() }, now), null);
  assert.equal(undoLine(null, now), null);
});

test("자동 정리 기본값은 제안만이고 자동 보관은 사용자가 고를 때만", () => {
  assert.deepEqual(
    TIDY_MODES.map((m) => [m.value, m.label]),
    [
      [0, "끄기"],
      [1, "제안만"],
      [2, "권장 항목 자동 보관"],
    ],
  );
  assert.match(modeNote(1), /아무것도 보관하지 않습니다/);
  assert.match(modeNote(2), /되돌릴 수 있습니다/);
  assert.match(modeNote(2), /빈 세션/);
});

// ── 남는 세션과 그 까닭 ──

function held(id: string, group: string | null, rep: boolean, reasons: TidyReason[], over: Partial<TidyHeld> = {}): TidyHeld {
  return { id, name: group, label: null, project: "proj-x", agent: "claude", last_at: ago(DAY), turns: 2, group, rep, reasons, life: "ended", ...over };
}

test("까닭 코드마다 짧은 배지 문구 — 요청된 낱말 그대로, 모델 분석처럼 쓰지 않는다", () => {
  const want: Record<TidyReason, string> = {
    pinned: "고정됨",
    running: "실행 중",
    unsure: "실행 중인지 확인할 수 없음",
    unknown: "실행 여부를 판정할 수 없음",
    active: "진행 중",
    db_live: "실행 중으로 기록됨",
    must: "반드시 답할 사항",
    pending: "전달 대기",
    sched: "예약 걸림",
    unread: "안 읽은 결과 있음",
    history: "이력 보관",
    recent: "최근 30분 안 활동",
    latest: "가장 최근 세션(남김)",
    old_default: "기본 해제(오래됨)",
  };
  assert.deepEqual(REASON_LABEL, want);
  for (const k of Object.keys(want) as TidyReason[]) assert.ok(REASON_HINT[k]?.length > 0, k);
  const all = [...Object.values(REASON_LABEL), ...Object.values(REASON_HINT)].join("\n");
  assert.ok(!/AI|인공지능|모델이/.test(all), all);
  assert.match(REASON_HINT.unsure, /Windows/);
});

test("배지는 둘까지 — 받은 순서(중요한 것부터) 그대로", () => {
  assert.deepEqual(reasonBadges(["pinned", "sched", "unread"]), ["고정됨", "예약 걸림"]);
  assert.deepEqual(reasonBadges(["latest"]), ["가장 최근 세션(남김)"]);
  assert.deepEqual(reasonBadges([]), []);
  // 정리 후보 줄: 기본 해제·실행 중만 까닭이 붙는다
  assert.deepEqual(reasonBadges(item("o", "old").reasons), ["기본 해제(오래됨)"]);
  assert.deepEqual(reasonBadges(item("d", "dup").reasons), []);
});

test("남는 세션은 같은 이름끼리 대표 먼저, 묶음이 아닌 것은 맨 뒤 하나로", () => {
  const list = [
    held("a1", "alpha", true, ["running"]),
    held("a2", "alpha", false, ["pinned"]),
    held("b1", "beta", true, ["latest"]),
    held("x1", null, false, ["unread"]),
    held("x2", null, false, ["unknown"], { agent: "codex", life: "unknown" }),
  ];
  const g = heldGroups(list);
  assert.deepEqual(
    g.map((x) => [x.group, x.items.map((i) => i.id).join(",")]),
    [
      ["alpha", "a1,a2"],
      ["beta", "b1"],
      [null, "x1,x2"],
    ],
  );
  assert.ok(g[0].items[0].rep);
  assert.deepEqual(heldGroups([]), []);
  assert.equal(heldLine(5), "정리하지 않는 세션 5개 · 남는 이유 보기");
  // 남는 세션 줄도 같은 이름·둘째 줄 꼴
  assert.equal(displayName(held("n", null, false, ["unread"])), "이름 없음");
  assert.equal(subLine(held("n", null, false, ["unread"], { last_at: ago(2 * DAY + 60_000) }), now), "proj-x · 마지막 활동 2일 전 · 요청 2개");
});
