// 음성 대화 받아쓰기 카드(0.13.0) — 화면 규칙만. 저장·검사·붙이기는 Rust `voice.rs`.
// 폰이 보낸 글이라 **서식 없는 텍스트로만** 그린다(마크다운·링크·그림을 만들지 않는다 — 카드는 React 글자 노드만 쓴다).

import type { VoiceNote, VoiceTurn } from "./api";

/** 말한 쪽 이름 — Rust `voice::label` 과 같은 말 */
export function roleLabel(role: string): string {
  if (role === "user") return "나";
  if (role === "assistant") return "음성 AI";
  return "기타";
}

/** 첫 턴부터 마지막 턴까지의 길이 — Rust `voice::minutes` 와 같은 반올림(1분 미만 · N분) */
export function minutesText(start: string, end: string): string {
  const ms = Date.parse(end) - Date.parse(start);
  if (!Number.isFinite(ms) || ms < 60_000) return "1분 미만";
  return `${Math.floor((ms + 30_000) / 60_000)}분`;
}

/** 카드의 상태 칩 — 진행 중 · 다음 요청에 참고로 붙음 · #N 에 붙임 · 붙이지 않음 · 막혀서 붙이지 않음. `ref` 는 강조(붙을 예정·붙음) */
export function refChip(n: Pick<VoiceNote, "done" | "ref_state" | "ref_seq">): { text: string; tone: "live" | "ref" | "" } {
  if (!n.done) return { text: "진행 중", tone: "live" };
  switch (n.ref_state) {
    case "pending":
      return { text: "다음 요청에 참고로 붙음", tone: "ref" };
    case "attached":
      return { text: n.ref_seq != null ? `#${n.ref_seq} 에 붙임` : "요청에 붙임", tone: "ref" };
    case "blocked":
      return { text: "막혀서 붙이지 않음", tone: "" };
    default:
      return { text: "붙이지 않음", tone: "" };
  }
}

/** [다음 요청에 붙이기] 를 보일까 — 끝났고 지금 붙을 예정이 아닐 때(붙인 것도 다시 붙일 수 있다) */
export function canAttach(n: Pick<VoiceNote, "done" | "ref_state">): boolean {
  return n.done && n.ref_state !== "pending";
}

/** 요청 하나에 붙는 노트 수 — Rust `voice::REF_MAX` */
export const REF_MAX = 3;

/** 입력창 위 "음성 대화 N건이 참고로 함께 가요" — 끝났고 붙을 예정인 노트(최대 [REF_MAX]) */
export function voiceRefCount(notes: Pick<VoiceNote, "done" | "ref_state">[]): number {
  return Math.min(REF_MAX, notes.filter((n) => n.done && n.ref_state === "pending").length);
}

/** 복사할 받아쓰기 — 한 줄에 한 말(`나: …`) */
export function transcriptText(turns: VoiceTurn[]): string {
  return turns.map((t) => `${roleLabel(t.role)}: ${t.text}`).join("\n");
}

/**
 * 대화 화면에서 노트를 끼울 자리 — 노트의 시작 시각보다 늦게(같거나) 시작한 첫 요청 **앞**. 그런 요청이 없으면 끝(보낸 말 대기열 앞).
 * 이전 요청을 다 받아 오지 않았으면(`complete` 거짓) 받아 둔 가장 오래된 요청보다 먼저 시작한 노트는 그리지 않는다(그 사이 요청이 빠져 순서가 틀린다).
 */
export function placeNotes<T extends { id: number; prompt_at: string }>(
  turns: T[],
  notes: VoiceNote[],
  complete: boolean,
): { before: Map<number, VoiceNote[]>; tail: VoiceNote[] } {
  const before = new Map<number, VoiceNote[]>();
  const tail: VoiceNote[] = [];
  const sorted = [...notes].sort((a, b) => a.started_at.localeCompare(b.started_at) || a.id - b.id);
  const at = turns.map((t) => Date.parse(t.prompt_at));
  for (const n of sorted) {
    const s = Date.parse(n.started_at);
    const i = at.findIndex((p) => p >= s);
    if (i < 0) {
      tail.push(n);
      continue;
    }
    if (i === 0 && !complete) continue;
    const id = turns[i].id;
    const list = before.get(id);
    if (list) list.push(n);
    else before.set(id, [n]);
  }
  return { before, tail };
}
