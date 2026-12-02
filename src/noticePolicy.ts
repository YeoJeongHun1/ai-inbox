/**
 * 알림 뒤 앱으로 돌아왔을 때 그 세션으로 옮길지(순수 — 시험은 tests/noticePolicy.test.ts).
 *
 * Rust `notice_jump.rs` 는 알림을 누른 것과 사용자가 다른 일로 앱에 돌아온 것을 가르지 못한다. 그래서 화면이 한 번 더 거른다:
 * - 이미 그 세션을 보고 있으면 아무것도 하지 않는다.
 * - 설정(알림 뒤 돌아오면 그 세션 열기)이 꺼져 있으면(`auto: false`) 옮기지 않고 목록에서 그 세션을 잠깐 표시만.
 * - 지금 세션 입력칸에 쓰던 초안(글·첨부)이 있거나, 방금([`PICK_GUARD_MS`] 안) 세션을 직접 골랐으면 표시만 — 하던 일을 끊지 않는다.
 * - 그 밖에는 옮긴다(가린 창은 [보기]처럼 닫는다).
 */

export interface NoticeTarget {
  session_id: string;
  turn_id: number | null;
  /** 설정이 옮기기를 허용하나 — 값이 없으면(이전 판 백엔드) 켬 */
  auto: boolean;
}

/** 세션을 직접 고른 뒤 이 시간 안에 온 알림 이동은 표시만 */
export const PICK_GUARD_MS = 5_000;
/** 목록 표시가 남는 시간 */
export const FLASH_MS = 2_400;

export type NoticeAction = "open" | "flash" | "none";

export interface NoticeContext {
  /** 지금 보고 있는 세션 */
  selected: string | null;
  /** 지금 세션 입력칸에 보내지 않은 글·첨부가 있나 */
  draft: boolean;
  /** 마지막으로 세션을 직접 고른 뒤 지난 시간(ms) — 고른 적 없으면 null */
  pickedAgoMs: number | null;
}

/** 이벤트 값 검사 — 세션 ID 가 글이 아니면 버린다 */
export function noticeTarget(p: unknown): NoticeTarget | null {
  if (!p || typeof p !== "object") return null;
  const o = p as Record<string, unknown>;
  if (typeof o.session_id !== "string" || !o.session_id) return null;
  return { session_id: o.session_id, turn_id: typeof o.turn_id === "number" ? o.turn_id : null, auto: o.auto !== false };
}

export function noticeAction(t: NoticeTarget, c: NoticeContext): NoticeAction {
  if (c.selected === t.session_id) return "none";
  if (!t.auto) return "flash";
  if (c.draft) return "flash";
  if (c.pickedAgoMs !== null && c.pickedAgoMs >= 0 && c.pickedAgoMs < PICK_GUARD_MS) return "flash";
  return "open";
}
