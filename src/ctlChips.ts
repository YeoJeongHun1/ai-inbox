// 입력칸 옆 모드·모델·effort 칩 — 세션 설정(SessionCtl) 보기를 짧게 보이고, 바꾸면 **언제 적용되는지를 사실대로** 붙인다.
// "지금 적용"은 Rust 가 바로 넣을 수 있다고 한 세션(`CtlView.live` — tmux · 화면을 읽는 IDE 확장 · 열린 Codex)일 때만이다.
// 그 밖의 실행 중 세션은 "다음 실행부터"(이어 실행할 때 붙는다) — 거짓 "지금 적용"을 내지 않는다.
import { currentLabel, pending, type CtlField, type CtlFieldView, type CtlView } from "./sessionCtl.ts";

export type ApplyWhen = "now" | "when_idle" | "next_run" | "unsupported";

export const APPLY_LABEL: Record<ApplyWhen, string> = {
  now: "지금 적용",
  when_idle: "쉬면 바로 적용",
  next_run: "다음 실행부터",
  unsupported: "바꿀 수 없음",
};

export const APPLY_HINT: Record<ApplyWhen, string> = {
  now: "바꾸면 지금 그 세션에 바로 넣습니다",
  when_idle: "세션이 일하는 중이라 지금 하는 일이 끝나면 바로 넣습니다",
  next_run: "지금 도는 세션에는 바로 넣을 길이 없습니다 — 다음에 이어 실행할 때부터 붙습니다",
  unsupported: "이 세션에서는 이 값을 바꿀 수 없습니다",
};

/** 이 칸을 바꾸면 언제 적용되나 */
export function applyWhen(view: Pick<CtlView, "place" | "live" | "live_wait">, fv: Pick<CtlFieldView, "when">): ApplyWhen {
  if (fv.when === "unsupported") return "unsupported";
  // 터미널 세션(place terminal)은 일하는 중이어도 terminal 이다 — 바로 넣기가 쉴 때까지 기다리는지는 Rust 가 `live_wait` 로 알린다
  if (view.live) return view.place === "busy" || view.place === "running" || view.live_wait === true ? "when_idle" : "now";
  return "next_run";
}

export interface Chip {
  field: CtlField;
  /** 칩 글 — 지금 값(바꿔 둔 값이 아직 안 들어갔으면 "지금 → 바꿀 값") */
  text: string;
  when: ApplyWhen;
  /** 바꿔 둔 값이 아직 세션에 안 들어감(다음 이어 실행 대기) */
  waiting: boolean;
  title: string;
}

const FIELDS: CtlField[] = ["mode", "model", "effort"];
const NAME: Record<CtlField, string> = { mode: "모드", model: "모델", effort: "effort" };

export function chipsOf(view: CtlView): Chip[] {
  return FIELDS.map((field) => {
    const fv = view[field];
    const when = applyWhen(view, fv);
    const now = currentLabel(field, fv.current);
    const waiting = pending(fv);
    const set = fv.set ? currentLabel(field, fv.set) : null;
    const text = waiting && set ? `${now} → ${set}` : now;
    const title = [`${NAME[field]}: ${now}`, waiting && set ? `바꿔 둔 값 ${set} — 아직 세션에 들어가지 않았습니다(${APPLY_LABEL.next_run})` : null, `바꾸면: ${APPLY_HINT[when]}`]
      .filter(Boolean)
      .join("\n");
    return { field, text, when, waiting, title };
  });
}

/** 칩 줄 끝의 적용 시점 한 마디 — 세 칸이 모두 같으면 하나로, 다르면 가장 늦은 쪽(사실보다 빠르게 말하지 않는다) */
export function applySummary(chips: Chip[]): string {
  const order: ApplyWhen[] = ["unsupported", "next_run", "when_idle", "now"];
  const usable = chips.filter((c) => c.when !== "unsupported");
  if (!usable.length) return APPLY_LABEL.unsupported;
  const worst = order.find((w) => usable.some((c) => c.when === w)) ?? "next_run";
  return APPLY_LABEL[worst];
}
