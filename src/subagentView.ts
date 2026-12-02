// 하위 에이전트 화면 규칙 — 요청 카드의 하위 줄 상태 글자표 · 입력칸 위 개수 알약 · 승인 카드 요청자 줄.
// 수집(Rust `subagent.rs`)이 남긴 하위 줄 상태를 그대로 보이되, 상태가 없는 옛 줄은 끝 시각으로 가늠하고 오래된 "진행 중"은 "상태 모름"으로.
import type { PromptAgentLine, SubRow } from "./api";

export type SubState = "running" | "waiting" | "completed" | "failed" | "stopped" | "unknown";

/** 상태 글자표 — 줄 머리 [실행]·[대기]·[끝]·[실패]·[중단]·[모름] */
export const SUB_GLYPH: Record<SubState, string> = {
  running: "실행",
  waiting: "대기",
  completed: "끝",
  failed: "실패",
  stopped: "중단",
  unknown: "모름",
};

/** 부모 요청이 끝난 뒤 이만큼 지나도 끝 소식이 없는 하위는 "상태 모름"(진행 중 고착 막기 — 저장값은 바꾸지 않는다) */
export const SUB_STALE_MS = 24 * 3600_000;

/** 하위 줄의 화면 상태. `waitingKeys` = 승인을 기다리는 하위 열쇠(승인 카드의 agent_id) */
export function subState(a: SubRow, turnEndedAt: string | null, now: number, waitingKeys?: ReadonlySet<string>): SubState {
  if (a.agent_key && waitingKeys?.has(a.agent_key)) return "waiting";
  const st = a.status ?? (a.ended_at ? "completed" : "running");
  if (st === "running") {
    const end = turnEndedAt ? Date.parse(turnEndedAt) : NaN;
    if (Number.isFinite(end) && now - end > SUB_STALE_MS) return "unknown";
    return "running";
  }
  if (st === "completed" || st === "failed" || st === "stopped" || st === "unknown") return st;
  return "unknown"; // 모르는 값
}

/** 토큰 수 짧게 — 980 · 22.8k · 1.2M */
export function shortTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0).replace(/\.0$/, "")}k`;
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
}

/** 하위 줄 본문(글자표 뒤) — "종류 · 설명 · 3분 12초 · 22.8k 토큰 · 백그라운드" + 결과 한 줄은 따로 */
export function subRowText(a: SubRow, state: SubState, dur: (ms: number) => string): string {
  const took = a.duration_ms != null ? dur(a.duration_ms) : state === "running" || state === "waiting" ? "진행 중" : "";
  return [
    a.agent_type ?? "-",
    (a.description ?? "").replace(/\s*\n+\s*/g, " ").trim() || "-",
    took,
    a.tokens != null && a.tokens > 0 ? `${shortTokens(a.tokens)} 토큰` : "",
    a.background ? "백그라운드" : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

/** 하위 묶음 머리 — "하위 에이전트 4 · 실행 1 · 대기 1 · 끝 1 · 중단 1"(0인 상태는 뺀다) */
export function subHeader(states: SubState[]): string {
  const order: SubState[] = ["running", "waiting", "completed", "failed", "stopped", "unknown"];
  const parts = order.map((s) => [s, states.filter((x) => x === s).length] as const).filter(([, n]) => n > 0).map(([s, n]) => `${SUB_GLYPH[s]} ${n}`);
  return [`하위 에이전트 ${states.length}`, ...parts].join(" · ");
}

/** 입력칸 위 알약의 재료 — 보이는 요청들(최근 페이지)과 승인을 기다리는 하위 요청 수 */
export interface PillTurn {
  prompt_at: string;
  ended_at: string | null;
  subagent_count: number;
  subs_live?: number;
}

/** 알약 글 — 실행·대기가 있으면 "하위 N개 실행 중 · M개 승인 대기", 없으면 오늘 띄운 "하위 에이전트 N개", 0이면 null(숨김).
 *  끝난 지 오래된(SUB_STALE_MS) 요청의 "실행 중"은 세지 않는다 — 소식이 끊긴 하위가 알약을 붙잡지 않게 */
export function subPill(turns: readonly PillTurn[], waitingAgents: number, now: number): string | null {
  let running = 0;
  let today = 0;
  const day = new Date(now);
  const sameDay = (iso: string) => {
    const d = new Date(iso);
    return d.getFullYear() === day.getFullYear() && d.getMonth() === day.getMonth() && d.getDate() === day.getDate();
  };
  for (const t of turns) {
    const live = t.subs_live ?? 0;
    const end = t.ended_at ? Date.parse(t.ended_at) : NaN;
    if (live > 0 && !(Number.isFinite(end) && now - end > SUB_STALE_MS)) running += live;
    if (t.subagent_count > 0 && sameDay(t.prompt_at)) today += t.subagent_count;
  }
  if (running > 0 || waitingAgents > 0) {
    const parts: string[] = [];
    if (running > 0) parts.push(`하위 ${running}개 실행 중`);
    if (waitingAgents > 0) parts.push(running > 0 ? `${waitingAgents}개 승인 대기` : `하위 ${waitingAgents}개 승인 대기`);
    return parts.join(" · ");
  }
  return today > 0 ? `하위 에이전트 ${today}개` : null;
}

/** 승인 카드의 요청자 줄 — "「설명」 · 깊이 1 · 백그라운드 · #3 요청에서 띄움". 설명을 모르면 null(종류·번호 줄만) */
export function requesterLine(a: PromptAgentLine | null | undefined): string | null {
  if (!a) return null;
  const parts: string[] = [];
  if (a.desc) parts.push(`「${a.desc}」`);
  if (a.depth != null) parts.push(a.depth > 1 ? `깊이 ${a.depth}(하위가 띄움)` : "깊이 1");
  if (a.shape === "background") parts.push("백그라운드");
  else if (a.shape === "foreground") parts.push("포그라운드");
  if (a.turn_seq != null) parts.push(`#${a.turn_seq} 요청에서 띄움`);
  return parts.length ? parts.join(" · ") : null;
}
