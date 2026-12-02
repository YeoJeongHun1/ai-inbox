/**
 * 멈춤 단추 — 화면 규칙(순수). Rust `turn_stop.rs` 가 길(claude stop · Esc)과 표식을 맡는다.
 * - 멈출 요청: 받아 둔 요청 중 맨 뒤의 진행 중(일함 · 백그라운드 · 허용 대기) 요청.
 * - 앱에서 멈춘 요청(표식)은 "중단됨"으로 그린다 — `claude stop` 은 기록에 중단 줄이 없어 수집이 "완료"로 닫기 때문이다.
 *   상태 값만 화면용으로 `interrupted` 로 바꾸고(아이콘·꼬리표가 완료와 다르게), DB·폰 상태는 그대로다.
 */
import type { Status } from "./api";

export interface StopMark {
  turn_id: number;
  at: string;
}

export const STOPPABLE: readonly Status[] = ["running", "background", "waiting"];

/** 멈출 요청 ID — 맨 뒤에서부터 찾은 첫 진행 중 요청(없으면 null) */
export function stopTarget(turns: readonly { id: number; status: Status }[]): number | null {
  for (let i = turns.length - 1; i >= 0; i--) if (STOPPABLE.includes(turns[i].status)) return turns[i].id;
  return null;
}

/**
 * 표식이 있는 요청을 화면용 "중단됨"으로. 이미 중단(interrupted)이면 그대로.
 * 표식이 붙은 뒤 아직 수집이 닫지 않은 진행 중 요청도 중단됨으로 그린다 — 표식은 멈춤을 확인한 뒤에만 남는다.
 * 바뀌지 않은 요청은 같은 객체를 돌려준다(memo 로 감싼 카드가 다시 그려지지 않게) · 표식이 없으면 목록 그대로.
 */
export function applyStops<T extends { id: number; status: Status }>(turns: T[], marks: readonly StopMark[]): (T & { stopped_at?: string })[] {
  if (!marks.length) return turns;
  const at = new Map(marks.map((m) => [m.turn_id, m.at]));
  let changed = false;
  const out = turns.map((t) => {
    const m = at.get(t.id);
    if (m === undefined || t.status === "interrupted") return t;
    changed = true;
    return { ...t, status: "interrupted" as Status, stopped_at: m };
  });
  return changed ? out : turns;
}

/** 앱에서 멈춘 시각(표식이 붙은 화면용 요청만) */
export function stoppedAt(t: object): string | undefined {
  const v = (t as { stopped_at?: unknown }).stopped_at;
  return typeof v === "string" ? v : undefined;
}
