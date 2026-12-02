// 구독 사용량(5시간·주간) 표시 규칙 — 사이드바 막대·설정·툴팁이 같이 쓴다(값은 Rust `usage.rs`, 시험 tests/usage.test.ts).
// 막대는 **남은 비율**을 채운다(배터리처럼). 값은 그 도구를 쓴 때의 것이라 관측 시각("N분 전 기준")을 늘 함께 보인다.
// 창은 그 도구가 보고할 때만 그린다 — 5시간 한도가 없는 플랜(2026-11 Claude Ultra 검증 계정 · Codex Pro)은 주간만(빈 칸·0% 를 두지 않는다).
import type { UsageTool, UsageView, UsageWin } from "./api";

export type UsageKey = "five_hour" | "weekly";
export const USAGE_KEYS: UsageKey[] = ["five_hour", "weekly"];
export const WINDOW_LABEL: Record<UsageKey, string> = { five_hour: "5시간", weekly: "주간" };
/** 사이드바 칸 이름(폭이 좁다 — 툴팁·읽기 도구는 `WINDOW_LABEL`) */
export const WINDOW_SHORT: Record<UsageKey, string> = { five_hour: "5h", weekly: "7d" };

/** 창 이름 — 창 길이(분)로: 300 = 5시간 · 10080 = 주간, 그 밖의 길이는 그 길이대로(도구가 다른 창을 보내도 틀린 이름을 붙이지 않게) */
export function windowLabel(key: UsageKey, w: UsageWin | null): string {
  const m = w?.minutes;
  if (!m || m <= 0 || m === 300 || m === 10080) return WINDOW_LABEL[key];
  if (m % 1440 === 0) return `${m / 1440}일`;
  if (m % 60 === 0) return `${m / 60}시간`;
  return `${m}분`;
}

/** 사이드바 칸 이름(짧은 꼴) — `5h` · `7d` · 그 밖의 길이는 `1d` · `12h` */
export function windowShort(key: UsageKey, w: UsageWin | null): string {
  const m = w?.minutes;
  if (!m || m <= 0 || m === 300 || m === 10080) return WINDOW_SHORT[key];
  if (m % 1440 === 0) return `${m / 1440}d`;
  if (m % 60 === 0) return `${m / 60}h`;
  return `${m}m`;
}

/** 그 도구가 보고한 창만(순서는 5시간, 주간) — 없는 창은 칸을 만들지 않는다 */
export function shownKeys(tool: UsageTool): UsageKey[] {
  return USAGE_KEYS.filter((k) => !!tool[k]);
}
export const TOOL_LABEL: Record<UsageTool["tool"], string> = { claude: "Claude", codex: "Codex" };
export const SRC_LABEL: Record<NonNullable<UsageTool["src"]>, string> = {
  statusline: "Claude Code 상태줄",
  usage_cache: "Claude Code /usage",
  rollout: "Codex 기록",
};
/** 설정이 바뀌었다 — 사이드바가 다시 읽는다 */
export const USAGE_EVENT = "conoti-usage-changed";

export type Level = "ok" | "warn" | "low";

/** 남은 비율(정수 %) */
export function leftOf(w: UsageWin): number {
  return Math.max(0, Math.min(100, Math.round(100 - w.used)));
}

/** 남은 30% 이하 주의 · 10% 이하 부족 */
export function levelOf(left: number): Level {
  return left <= 10 ? "low" : left <= 30 ? "warn" : "ok";
}

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

/** 초기화까지 남은 시간 — 짧은 꼴(막대 옆): `2:10` · `3일` · `곧` */
export function untilShort(iso: string | null, nowMs: number): string {
  if (!iso) return "";
  const ms = Date.parse(iso) - nowMs;
  if (!Number.isFinite(ms)) return "";
  if (ms <= MIN) return "곧";
  if (ms >= DAY) return `${Math.floor(ms / DAY)}일`;
  const h = Math.floor(ms / HOUR);
  const m = Math.floor((ms % HOUR) / MIN);
  return `${h}:${String(m).padStart(2, "0")}`;
}

/** 초기화까지 남은 시간 — 긴 꼴(툴팁): `2시간 10분` · `3일 4시간` · `12분` · `곧` */
export function untilLong(iso: string | null, nowMs: number): string {
  if (!iso) return "";
  const ms = Date.parse(iso) - nowMs;
  if (!Number.isFinite(ms)) return "";
  if (ms <= MIN) return "곧";
  const d = Math.floor(ms / DAY);
  const h = Math.floor((ms % DAY) / HOUR);
  const m = Math.floor((ms % HOUR) / MIN);
  if (d > 0) return h > 0 ? `${d}일 ${h}시간` : `${d}일`;
  if (h > 0) return m > 0 ? `${h}시간 ${m}분` : `${h}시간`;
  return `${m}분`;
}

/** 관측 시각 — `방금` · `12분 전` · `3시간 전` · `2일 전` */
export function agoText(iso: string, nowMs: number): string {
  const ms = nowMs - Date.parse(iso);
  if (!Number.isFinite(ms) || ms < MIN) return "방금";
  if (ms < HOUR) return `${Math.floor(ms / MIN)}분 전`;
  if (ms < DAY) return `${Math.floor(ms / HOUR)}시간 전`;
  return `${Math.floor(ms / DAY)}일 전`;
}

/** 이 PC 시각의 초기화 시각 — 하루 안이면 `14:20`, 아니면 `10/12 14:20` */
export function clockText(iso: string, nowMs: number): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  return d.getTime() - nowMs < DAY && d.getTime() - nowMs > -DAY ? hm : `${d.getMonth() + 1}/${d.getDate()} ${hm}`;
}

export interface Cell {
  state: "none" | "reset" | "ok";
  /** 남은 비율(%) — ok 일 때만 */
  left: number | null;
  level: Level | null;
  /** 막대 옆 글: `77%` · `초기화` · `—` */
  text: string;
  /** 막대 옆 작은 글: `2:10` · `3일` */
  until: string;
  /** 툴팁 */
  title: string;
}

/** 창 하나의 칸 */
export function cellOf(tool: UsageTool, key: UsageKey, nowMs: number): Cell {
  const w = tool[key];
  const name = `${TOOL_LABEL[tool.tool]} ${windowLabel(key, w)} 사용량`;
  if (!w) return { state: "none", left: null, level: null, text: "—", until: "", title: `${name} — 정보 없음` };
  const src = tool.src ? SRC_LABEL[tool.src] : "";
  const basis = `${agoText(w.at, nowMs)} 기준${src ? `(${src})` : ""}`;
  if (w.reset) {
    const when = w.resets_at ? ` ${clockText(w.resets_at, nowMs)}` : "";
    return {
      state: "reset",
      left: null,
      level: null,
      text: "초기화",
      until: "",
      title: `${name} — 초기화됨${when} · 새 값은 다음 사용 때 · 마지막 값 ${Math.round(w.used)}% 사용(${basis})`,
    };
  }
  const left = leftOf(w);
  const reset = w.resets_at ? ` · ${clockText(w.resets_at, nowMs)} 초기화(${untilLong(w.resets_at, nowMs)} 뒤)` : "";
  return {
    state: "ok",
    left,
    level: levelOf(left),
    text: `${left}%`,
    until: untilShort(w.resets_at, nowMs),
    title: `${name} — ${Math.round(w.used)}% 사용 · ${left}% 남음${reset} · ${basis}`,
  };
}

/** 값이 하나라도 있는 도구만(순서는 Claude, Codex) */
export function shownTools(view: UsageView | null): UsageTool[] {
  return (view?.tools ?? []).filter((t) => t.five_hour || t.weekly);
}

/** 설정 화면의 한 줄 상태 */
export function statusLine(tool: UsageTool | undefined, nowMs: number): string {
  if (!tool || (!tool.five_hour && !tool.weekly)) {
    return tool?.tool === "codex"
      ? "최근 8일의 Codex 기록에 사용량 값이 없습니다 (ChatGPT 구독으로 로그인한 Codex 를 쓰면 생깁니다)"
      : "아직 값이 없습니다 — 아래 한 줄을 Claude Code 상태줄에 이어 주세요";
  }
  const ws = USAGE_KEYS.map((k) => tool[k]).filter((w): w is UsageWin => !!w);
  const newest = ws.reduce((a, b) => (Date.parse(b.at) > Date.parse(a.at) ? b : a));
  const src = tool.src ? ` · ${SRC_LABEL[tool.src]}` : "";
  const plan = tool.plan ? ` · 플랜 ${tool.plan}` : "";
  // 5시간 한도가 없는 플랜이면 도구가 그 창을 보내지 않는다 — 빠진 까닭을 한 번 적는다(사이드바는 칸을 그리지 않을 뿐)
  const only = !tool.five_hour ? " · 5시간 한도 값 없음(주간만 표시)" : "";
  return `${agoText(newest.at, nowMs)} 기준${src}${plan}${only}`;
}
