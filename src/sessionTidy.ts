// 세션 정리(0.13.0) — 화면 규칙. 분류·권장은 Rust `session_tidy.rs` 가 **규칙으로** 정한다(모델을 부르지 않는다).
// 여기서는 분류별 묶음 · 미리 체크 · 적용할 id · 화면 문구만 — 시험: tests/sessionTidy.test.ts

/** empty = 요청이 한 번도 없어 세션 목록·폰 목록에 나오지 않는 끝난 세션(배지·요약 수에서 뺀다) */
export type TidyKind = "dup" | "unnamed" | "old" | "idle" | "empty";
export type TidyWhy = "dup_running" | "dup_newer" | "empty" | "quiet" | "old" | "idle";

/** 정리하지 않고 남는 까닭(Rust `session_tidy::Reason` — 중요한 것부터) */
export type TidyReason =
  | "pinned"
  | "running"
  | "unsure"
  | "unknown"
  | "active"
  | "db_live"
  | "must"
  | "pending"
  | "sched"
  | "unread"
  | "history"
  | "recent"
  | "latest"
  | "old_default";

export interface TidyItem {
  id: string;
  /** 사용자가 붙인 이름 — 없으면 null("이름 없음") */
  name: string | null;
  /** 목록에 보이는 이름(이름 없는 세션은 첫 요청 첫 줄·폴더 이름) */
  label: string | null;
  project: string | null;
  agent: "claude" | "codex";
  last_at: string | null;
  turns: number;
  kind: TidyKind;
  why: TidyWhy;
  /** 권장대로면 보관(미리 체크) */
  recommend: boolean;
  /** 보관을 고를 수 있나 — 실행 중(idle)은 false */
  can_tidy: boolean;
  life: "live" | "live?" | "ended" | "unknown";
  /** 기본으로 남는 까닭(오래된 세션 = 기본 해제 · 실행 중) */
  reasons: TidyReason[];
}

/** 정리할 수 없는(남는) 세션 — 체크할 수 없다 */
export interface TidyHeld {
  id: string;
  name: string | null;
  label: string | null;
  project: string | null;
  agent: "claude" | "codex";
  last_at: string | null;
  turns: number;
  /** 같은 이름 묶음의 이름(대표 이름) — 묶음이 아니면 null */
  group: string | null;
  /** 그 묶음의 대표 */
  rep: boolean;
  reasons: TidyReason[];
  life: "live" | "live?" | "ended" | "unknown";
}

export interface TidyKept {
  unread: number;
  pinned: number;
  active: number;
  pending: number;
  sched: number;
  history: number;
  must: number;
}

export interface TidyCfg {
  unnamed_days: number;
  old_days: number;
  idle_days: number;
}

export interface TidyAnalysis {
  items: TidyItem[];
  /** 남는 세션과 그 까닭(같은 이름 묶음끼리 · 대표 먼저) */
  held: TidyHeld[];
  kept: TidyKept;
  /** 안전 조건으로 뺀 세션 수 */
  excluded: number;
  cfg: TidyCfg;
  at: string;
}

export interface TidyUndo {
  n: number;
  at: string;
  until: string;
}

export interface TidyApplied {
  archived: number;
  /** 그 가운데 목록에 나오지 않는 빈 세션 수 */
  empty: number;
  skipped: number;
  changed: number;
  kept: TidyKept;
  batch: string | null;
  ids: string[];
  undo: TidyUndo | null;
}

/** 0 끄기 · 1 제안만(기본) · 2 권장 항목 자동 보관 */
export type TidyMode = 0 | 1 | 2;

export interface TidyStatus {
  mode: TidyMode;
  cfg: TidyCfg;
  badge: number;
  badge_at: string | null;
  last_run: string | null;
  last_auto: { n: number; empty?: number; at: string } | null;
  undo: TidyUndo | null;
}

export const TIDY_SETTING = {
  mode: "session_tidy_auto",
  unnamed: "session_tidy_unnamed_days",
  old: "session_tidy_old_days",
  idle: "session_tidy_idle_days",
} as const;

export const TIDY_MODES: { value: TidyMode; label: string; note: string }[] = [
  { value: 0, label: "끄기", note: "자동으로 확인하지 않습니다. 세션 목록 위 정리 단추로 언제든 직접 정리할 수 있습니다." },
  { value: 1, label: "제안만", note: "하루 한 번 규칙으로 확인해 정리 단추에 개수만 표시합니다. 아무것도 보관하지 않습니다." },
  {
    value: 2,
    label: "권장 항목 자동 보관",
    note: "하루 한 번 끝난 중복·이름 없는 세션과 목록에 나오지 않는 빈 세션을 안전 조건을 다시 확인한 뒤 보관하고, 보이는 세션과 빈 세션 수를 나눠 알림 한 줄로 알립니다. 7일 안에 되돌릴 수 있습니다.",
  },
];

export const TIDY_DAY_CHOICES = [1, 3, 7, 14, 30, 60, 90];

/** 빈 세션은 맨 아래(접힌 한 줄) */
export const KIND_ORDER: TidyKind[] = ["dup", "unnamed", "old", "idle", "empty"];

export const KIND_LABEL: Record<TidyKind, string> = {
  dup: "끝난 중복",
  unnamed: "이름 없는 세션",
  old: "이름 있는 오래된 세션",
  idle: "오래 쉬는 실행 중 세션",
  empty: "목록에 나오지 않는 빈 세션",
};

export const KIND_NOTE: Record<TidyKind, string> = {
  dup: "같은 이름의 세션이 따로 있는 끝난 세션입니다. 정리를 권합니다.",
  unnamed: "이름을 붙이지 않은 끝난 세션 가운데 오래 쓰지 않은 것입니다. 정리를 권합니다.",
  old: "이름 있는 끝난 세션 가운데 오래 쓰지 않은 것입니다. 기본은 남깁니다 — 정리하려면 체크하세요.",
  idle: "아직 실행 중이라 보관할 수 없습니다. 앱은 건드리지 않습니다 — 필요 없으면 그 터미널에서 끝내세요.",
  empty:
    "요청이 한 번도 기록되지 않아 세션 목록·폰 목록에 나오지 않는 끝난 세션입니다. 보관해도 목록은 그대로이고 쌓인 기록만 정리됩니다. 위의 정리 권장 수에는 넣지 않고, 기본으로 함께 정리합니다.",
};

const DAY = 86_400_000;

/** 마지막 활동 — "기록 없음" · "방금" · "N시간 전" · "N일 전" */
export function agoText(iso: string | null, now = Date.now()): string {
  if (!iso) return "기록 없음";
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return "기록 없음";
  const d = Math.max(0, now - t);
  if (d < 3_600_000) return "방금";
  if (d < DAY) return `${Math.floor(d / 3_600_000)}시간 전`;
  return `${Math.floor(d / DAY)}일 전`;
}

/** 줄 그리기에 쓰는 칸(정리 후보 줄 · 남는 세션 줄 공통) */
export type TidyShown = Pick<TidyItem, "name" | "label" | "project" | "agent" | "last_at" | "turns">;

/** 줄 이름 — 사용자가 붙인 이름 또는 "이름 없음" */
export function displayName(it: TidyShown): string {
  return it.name?.trim() ? it.name : "이름 없음";
}

/** 둘째 줄 — 알아보기용 이름(이름 없는 세션) · 폴더 · 도구 · 마지막 활동 · 요청 수 */
export function subLine(it: TidyShown, now = Date.now()): string {
  const parts: string[] = [];
  if (!it.name && it.label && it.label !== "이름 없는 세션" && it.label !== it.project) parts.push(`「${it.label}」`);
  if (it.project) parts.push(it.project);
  if (it.agent === "codex") parts.push("Codex");
  parts.push(it.last_at ? `마지막 활동 ${agoText(it.last_at, now)}` : "활동 기록 없음");
  parts.push(it.turns > 0 ? `요청 ${it.turns}개` : "요청 없음");
  return parts.join(" · ");
}

/** 이유 한 줄 — 규칙 그대로 */
export function reasonLine(it: TidyItem, cfg: TidyCfg): string {
  switch (it.why) {
    case "dup_running":
      return "같은 이름의 세션이 실행 중입니다";
    case "dup_newer":
      return "같은 이름의 더 최근 세션이 있습니다";
    case "empty":
      return "요청 기록이 없어 목록에 나오지 않습니다";
    case "quiet":
      return `이름 없이 ${cfg.unnamed_days}일 넘게 쓰지 않았습니다`;
    case "old":
      return `${cfg.old_days}일 넘게 쓰지 않았습니다`;
    case "idle":
      return `실행 중이지만 ${cfg.idle_days}일 넘게 쉬고 있습니다${it.life === "live?" ? "(실행 확인 못 함)" : ""}`;
  }
}

export interface TidyGroup {
  kind: TidyKind;
  items: TidyItem[];
}

/** 분류 순서대로 묶는다(빈 분류는 뺀다 · 묶음 안 순서는 받은 그대로) */
export function groupItems(items: TidyItem[]): TidyGroup[] {
  return KIND_ORDER.map((kind) => ({ kind, items: items.filter((i) => i.kind === kind) })).filter((g) => g.items.length > 0);
}

/** 처음 체크 — 권장(정리) 항목만. 남기기 권장·실행 중은 해제 */
export function initialChecks(items: TidyItem[]): Set<string> {
  return new Set(items.filter((i) => i.recommend && i.can_tidy).map((i) => i.id));
}

/** 수 — recommend·keep·idle 은 목록에 보이는 세션만, 빈 세션은 따로(배지·요약에 넣지 않는다) */
export function countsOf(items: TidyItem[]): { recommend: number; keep: number; idle: number; empty: number } {
  let recommend = 0;
  let keep = 0;
  let idle = 0;
  let empty = 0;
  for (const i of items) {
    if (i.kind === "empty") {
      if (i.can_tidy) empty++;
    } else if (!i.can_tidy) idle++;
    else if (i.recommend) recommend++;
    else keep++;
  }
  return { recommend, keep, idle, empty };
}

/** 목록에 보이는 세션 가운데 정리할 것이 없다(빈 세션·실행 중 안내만 남을 수 있다) */
export function isClean(items: TidyItem[]): boolean {
  return !items.some((i) => i.can_tidy && i.kind !== "empty");
}

/** 맨 아래 접힌 한 줄 */
export function emptyLine(n: number): string {
  return `목록에 나오지 않는 빈 세션 ${n}개 · 함께 정리`;
}

/** 단추 옆 개수 — " (3개)" · " (3개 + 빈 세션 97개)" · " (빈 세션 97개)" · "" */
export function countLabel(ids: string[], items: TidyItem[]): string {
  const empty = new Set(items.filter((i) => i.kind === "empty").map((i) => i.id));
  const e = ids.filter((id) => empty.has(id)).length;
  const v = ids.length - e;
  if (v > 0 && e > 0) return ` (${v}개 + 빈 세션 ${e}개)`;
  if (v > 0) return ` (${v}개)`;
  if (e > 0) return ` (빈 세션 ${e}개)`;
  return "";
}

/** 위 요약 — "정리 권장 N개 · 남길 만한 M개 · 실행 중 K개(건드리지 않음)" */
export function summaryLine(items: TidyItem[]): string {
  const c = countsOf(items);
  if (isClean(items)) return c.idle > 0 ? `깨끗합니다 — 정리할 세션이 없습니다 · 실행 중 ${c.idle}개(건드리지 않음)` : "깨끗합니다 — 정리할 세션이 없습니다";
  const parts = [`정리 권장 ${c.recommend}개`];
  if (c.keep > 0) parts.push(`남길 만한 ${c.keep}개`);
  if (c.idle > 0) parts.push(`실행 중 ${c.idle}개(건드리지 않음)`);
  return parts.join(" · ");
}

/** 적용할 id — "권장대로"는 체크와 무관하게 권장 항목 전부, "선택한 것만"은 체크한 것. 실행 중은 어느 쪽에도 넣지 않는다 */
export function toApply(how: "recommended" | "selected", items: TidyItem[], checked: ReadonlySet<string>): string[] {
  return items.filter((i) => i.can_tidy && (how === "recommended" ? i.recommend : checked.has(i.id))).map((i) => i.id);
}

/** 한 분류의 체크 상태 — all · none · some */
export function groupState(g: TidyGroup, checked: ReadonlySet<string>): "all" | "none" | "some" {
  const can = g.items.filter((i) => i.can_tidy);
  const n = can.filter((i) => checked.has(i.id)).length;
  if (n === 0) return "none";
  return n === can.length ? "all" : "some";
}

/** 한 분류를 모두 체크하거나 모두 해제한 새 집합 */
export function toggleGroup(g: TidyGroup, checked: ReadonlySet<string>, on: boolean): Set<string> {
  const next = new Set(checked);
  for (const i of g.items) {
    if (!i.can_tidy) continue;
    if (on) next.add(i.id);
    else next.delete(i.id);
  }
  return next;
}

/** 안전 조건으로 남긴 까닭(0 인 것은 뺀다) */
export function keptLine(k: TidyKept): string {
  const parts: [number, string][] = [
    [k.pinned, "고정"],
    [k.unread, "안 읽은 결과"],
    [k.active, "실행·진행 중"],
    [k.pending, "전달 대기"],
    [k.sched, "걸린 예약"],
    [k.history, "이력 보관"],
    [k.must, "반드시 답할 사항"],
  ];
  return parts
    .filter(([n]) => n > 0)
    .map(([n, l]) => `${l} ${n}`)
    .join(" · ");
}

/** 적용 결과 한 줄 */
export function resultLine(r: TidyApplied): string {
  const head =
    r.archived > 0 ? `${r.archived}개를 보관했습니다${r.empty > 0 ? `(목록에 나오지 않는 빈 세션 ${r.empty}개 포함)` : ""}` : "보관한 세션이 없습니다";
  if (r.skipped <= 0) return head;
  const why: string[] = [];
  if (r.changed > 0) why.push(`상태가 바뀜 ${r.changed}`);
  const kept = keptLine(r.kept);
  if (kept) why.push(kept);
  return `${head} · ${r.skipped}개는 건너뜀${why.length ? `(${why.join(" · ")})` : ""}`;
}

/** 버튼 배지 — 끄기·0 이면 없음 */
export function badgeText(st: TidyStatus | null): string | null {
  if (!st || st.mode === 0 || st.badge <= 0) return null;
  return st.badge > 99 ? "99+" : String(st.badge);
}

export function buttonTitle(st: TidyStatus | null): string {
  const base = "세션 정리 — 규칙으로 분석해 정리(보관)할 세션을 고릅니다";
  const b = badgeText(st);
  return b ? `${base} · 정리 권장 ${b}개` : base;
}

/** 되돌리기 안내 — 남은 것이 없거나 기한이 지났으면 null */
export function undoLine(u: TidyUndo | null, now = Date.now()): string | null {
  if (!u || u.n <= 0) return null;
  const until = Date.parse(u.until);
  if (Number.isNaN(until) || until <= now) return null;
  const d = new Date(until);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `마지막 정리 ${u.n}개를 ${d.getMonth() + 1}/${d.getDate()} ${pad(d.getHours())}:${pad(d.getMinutes())}까지 되돌릴 수 있습니다`;
}

export function modeNote(mode: TidyMode): string {
  return TIDY_MODES.find((m) => m.value === mode)?.note ?? TIDY_MODES[1].note;
}

/** 자동 보관 알림(화면) — 보이는 세션과 빈 세션을 나눠(Rust `session_tidy::auto_line` 과 같은 꼴) */
export function autoLine(visible: number, empty: number): string {
  const parts: string[] = [];
  if (visible > 0) parts.push(`목록의 세션 ${visible}개`);
  if (empty > 0) parts.push(`목록에 나오지 않는 빈 세션 ${empty}개`);
  return `세션 정리 규칙으로 ${parts.join(" · ")}를 보관했습니다 — 7일 안에 되돌릴 수 있습니다`;
}

/** 남는 까닭 배지(짧게 — 규칙 그대로) */
export const REASON_LABEL: Record<TidyReason, string> = {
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

/** 배지 풍선 도움말 — 무엇을 하면 정리 대상이 되는지 */
export const REASON_HINT: Record<TidyReason, string> = {
  pinned: "고정한 세션은 정리하지 않습니다 — 고정을 풀면 다음 분석에 들어갑니다",
  running: "지금 실행 중인 세션은 보관하지 않습니다",
  unsure: "실행 중인 것 같지만 같은 프로세스인지 확인할 수 없어 정리를 보류합니다(Windows 등)",
  unknown: "이 PC 에서는 실행 중인지 판정할 수 없어 정리를 보류합니다(Windows 의 Codex 등)",
  active: "진행 중인 요청이 있어 끝난 뒤에 정리합니다",
  db_live: "앱 기록에 아직 실행 중으로 남아 있습니다 — 다음 수집에서 끝남이 반영되면 정리 대상이 됩니다",
  must: "반드시 답해야 할 사항이 있습니다 — 답하거나 닫은 뒤에 정리합니다",
  pending: "아직 전달하지 않은 말이 있습니다",
  sched: "걸려 있는 예약이 있습니다",
  unread: "안 읽은 결과가 있습니다 — 읽은 뒤에 정리합니다",
  history: "/clear 뒤 이력으로 보관한 대화입니다",
  recent: "막 끝난 세션은 이어서 실행될 수 있어 30분 기다립니다",
  latest: "같은 이름의 세션 가운데 가장 최근 것이라 남깁니다",
  old_default: "이름 있는 오래된 세션은 기본으로 남깁니다 — 체크하면 정리합니다",
};

/** 보일 배지 문구 — 둘까지(엔진이 중요한 것부터 준다) */
export function reasonBadges(reasons: readonly TidyReason[]): string[] {
  return reasons.slice(0, 2).map((r) => REASON_LABEL[r] ?? r);
}

export interface HeldGroup {
  /** 같은 이름 묶음의 이름 — null 이면 묶음이 아닌 세션들 */
  group: string | null;
  items: TidyHeld[];
}

/** 같은 이름 묶음끼리(받은 순서 그대로 · 대표 먼저) — 묶음이 아닌 것은 맨 뒤 하나로 */
export function heldGroups(held: readonly TidyHeld[]): HeldGroup[] {
  const out: HeldGroup[] = [];
  const loose: TidyHeld[] = [];
  for (const h of held) {
    if (h.group == null) {
      loose.push(h);
      continue;
    }
    const last = out[out.length - 1];
    if (last && last.group === h.group) last.items.push(h);
    else out.push({ group: h.group, items: [h] });
  }
  if (loose.length) out.push({ group: null, items: loose });
  return out;
}

/** 요약 아래 링크 — "남는 세션 N개 · 남는 이유 보기" */
export function heldLine(n: number): string {
  return `정리하지 않는 세션 ${n}개 · 남는 이유 보기`;
}
