// 이미지 위임 허용 창의 화면 규칙 — 응답 필요 띠(MustAlert)에 올릴 항목. 허용 창 자체는 components/ImageRequestDialog.tsx.
import type { ImageJob, MustItem } from "./api";

/** 띠·목록이 쓰는 칸만 */
export type BandItem = Pick<MustItem, "key" | "since" | "session_id" | "session_name">;

/** 띠 항목 열쇠 머리 — 반드시 답해야 할 사항(`p:`·`t:`·`w:`)과 겹치지 않는다 */
export const IMAGE_KEY = "img:";

export const isImageKey = (key: string) => key.startsWith(IMAGE_KEY);

/** 허용 창이 답을 기다리는 이미지 요청 → 띠 항목(기다리기 시작한 때 = 요청이 들어온 때) */
export function imageBand(jobs: Pick<ImageJob, "id" | "state" | "created_ms" | "session_id" | "session_name">[]): BandItem[] {
  return jobs
    .filter((j) => j.state === "pending")
    .map((j) => ({ key: `${IMAGE_KEY}${j.id}`, since: new Date(j.created_ms).toISOString(), session_id: j.session_id, session_name: j.session_name }));
}
