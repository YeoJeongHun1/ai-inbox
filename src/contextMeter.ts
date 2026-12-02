/**
 * 입력칸 옆 컨텍스트 사용률 — 수집이 요청마다 이미 모으는 `context_tokens`(마지막 호출의 입력 + 캐시 쓰기 + 캐시 읽기)를 쓴다.
 * DB 에 남은 값이라 앱을 다시 켜도 마지막 값과 그 시각이 보인다. 하위 에이전트 토큰은 더하지 않는다(부모 기록의 마지막 호출만 센다).
 * 창 크기는 모델 이름으로 정하고, 모르면 토큰 수만 보인다. Codex 는 뜻이 다를 수 있어 늘 토큰 수만.
 */
import type { Agent } from "./api";
import { clock, listTime, tokens } from "./format.ts";

export const K200 = 200_000;
export const M1 = 1_000_000;

/** 모델 이름 앞부분(정규화 뒤) → 창 크기. 먼저 맞는 것이 정한다 · null = 1M 을 고를 수 있어 이름만으로는 모름 */
const WINDOWS: [string, number | null][] = [
  ["claude-fable-5", M1],
  ["claude-mythos-5", M1],
  ["claude-opus-5", M1],
  ["claude-opus-4-8", M1],
  ["claude-opus-4-7", M1],
  ["claude-opus-4-6", M1],
  ["claude-opus-4-5", K200],
  ["claude-opus-4-1", K200],
  ["claude-opus-4-2", K200], // claude-opus-4-20250514
  ["claude-sonnet-5", M1],
  ["claude-sonnet-4-6", M1],
  ["claude-sonnet-4-5", null],
  ["claude-sonnet-4-2", null], // claude-sonnet-4-20250514
  ["claude-haiku-5", M1],
  ["claude-haiku-4-5", K200],
  ["claude-3", K200],
];

/** `us.anthropic.claude-opus-4-6-v1:0` · `claude-opus-4-6@20260101` · `Claude-Opus-5-5[1m]` → `claude-opus-4-6…` 꼴 소문자 */
export function normModel(model: string | null | undefined): { id: string; oneM: boolean } {
  let s = (model ?? "").trim().toLowerCase();
  const oneM = /\[1m\]$/.test(s);
  s = s.replace(/\[1m\]$/, "");
  const at = s.indexOf("claude-");
  if (at > 0) s = s.slice(at);
  return { id: s, oneM };
}

/**
 * 창 크기 — 모르면 null(토큰 수만 보인다).
 * - Codex 는 null.
 * - 이 세션에서 본 값이 200k 를 넘었으면 1M(넘을 수 있었다는 증거).
 * - 이름 끝 `[1m]` 은 1M.
 */
export function windowOf(model: string | null | undefined, agent: Agent, maxSeen = 0): number | null {
  if (agent === "codex") return null;
  const { id, oneM } = normModel(model);
  if (!id.startsWith("claude-")) return null;
  if (oneM || maxSeen > K200) return M1;
  for (const [prefix, w] of WINDOWS) if (id.startsWith(prefix)) return w;
  return null;
}

export interface CtxTurn {
  status: string;
  model: string | null;
  context_tokens: number;
  last_activity_at: string | null;
  ended_at: string | null;
  prompt_at: string;
}

export interface CtxView {
  tokens: number;
  window: number | null;
  /** 0~100 반올림 · 창을 모르면 null */
  pct: number | null;
  /** 값이 나온 시각(마지막 활동 → 끝 → 요청 순) */
  at: string;
  model: string | null;
  /** 색 — 70% 넘으면 warn, 90% 넘으면 high */
  level: "ok" | "warn" | "high";
}

/** 받아 둔 요청들(오래된 것 → 새것)에서 마지막으로 값이 있는 요청 */
export function contextView(turns: readonly CtxTurn[], agent: Agent): CtxView | null {
  let last: CtxTurn | null = null;
  for (let i = turns.length - 1; i >= 0; i--) {
    if (turns[i].context_tokens > 0) {
      last = turns[i];
      break;
    }
  }
  if (!last) return null;
  const sameModel = normModel(last.model).id;
  const maxSeen = turns.reduce((m, t) => (t.context_tokens > m && normModel(t.model).id === sameModel ? t.context_tokens : m), 0);
  const window = windowOf(last.model, agent, maxSeen);
  const pct = window ? Math.min(100, Math.max(0, Math.round((last.context_tokens / window) * 100))) : null;
  const level = pct === null ? "ok" : pct >= 90 ? "high" : pct >= 70 ? "warn" : "ok";
  return { tokens: last.context_tokens, window, pct, at: last.last_activity_at ?? last.ended_at ?? last.prompt_at, model: last.model, level };
}

/** 200k · 1M */
export function windowLabel(n: number): string {
  return n >= M1 ? `${+(n / M1).toFixed(1)}M` : `${Math.round(n / 1000)}k`;
}

export const tokenLabel = tokens;

/** 값의 시각 — 오늘이면 시:분, 그 전이면 "어제 14:05" · "3/2 14:05" */
export function basisLabel(iso: string, now: Date = new Date()): string {
  const t = new Date(iso);
  if (Number.isNaN(t.getTime())) return "";
  const same = t.getFullYear() === now.getFullYear() && t.getMonth() === now.getMonth() && t.getDate() === now.getDate();
  return same ? clock(iso) : `${listTime(iso)} ${clock(iso)}`;
}
