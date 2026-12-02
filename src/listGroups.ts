// 세션 목록 묶음 — 고정 · 오늘 · 어제 · 이번 주 · 이전. 줄마다 붙던 고정 핀·날짜 정보를 묶음 머리 하나로 접는다.
// 서버 순서(고정 먼저 → 마지막 활동 최근 순)를 묶음 안에서 그대로 지킨다. 순서가 섞여 와도 머리가 두 번 나오지 않는다.

export type GroupKey = "must" | "pinned" | "today" | "yesterday" | "week" | "older";

export const GROUP_LABEL: Record<GroupKey, string> = {
  // 반드시 답해야 할 사항이 남은 세션 — 고정보다 위, 새 활동 순서에 밀려 내려가지 않는다
  must: "! 반드시 답할 것",
  pinned: "고정",
  today: "오늘",
  yesterday: "어제",
  week: "지난 7일",
  older: "이전",
};

const ORDER: GroupKey[] = ["must", "pinned", "today", "yesterday", "week", "older"];

// 지역 달력 날짜(연·월·일)를 일 번호로 — 서머타임 전환일(23·25시간)에도 하루 차이가 정확히 1 이다.
// 자정 시각에서 24시간씩 빼서 경계를 잡으면 25시간짜리 "어제"가 "지난 7일"로 샜다
const dayNo = (t: Date) => Math.round(Date.UTC(t.getFullYear(), t.getMonth(), t.getDate()) / 86_400_000);

export function groupOf(item: { pinned: boolean; last_at: string | null; must?: number }, now: Date = new Date()): GroupKey {
  if ((item.must ?? 0) > 0) return "must";
  if (item.pinned) return "pinned";
  if (!item.last_at) return "older";
  const t = new Date(item.last_at);
  if (Number.isNaN(t.getTime())) return "older";
  const ago = dayNo(now) - dayNo(t);
  if (ago <= 0) return "today";
  if (ago === 1) return "yesterday";
  if (ago <= 6) return "week";
  return "older";
}

export function groupSessions<T extends { pinned: boolean; last_at: string | null; must?: number }>(list: T[], now: Date = new Date()): { key: GroupKey; label: string; items: T[] }[] {
  const by = new Map<GroupKey, T[]>();
  for (const s of list) {
    const k = groupOf(s, now);
    const arr = by.get(k);
    if (arr) arr.push(s);
    else by.set(k, [s]);
  }
  return ORDER.filter((k) => by.has(k)).map((k) => ({ key: k, label: GROUP_LABEL[k], items: by.get(k)! }));
}
