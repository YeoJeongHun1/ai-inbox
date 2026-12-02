// 앱 안 창(설정·폰 연결·예약 목록 등)이 메인 화면을 가린 동안의 알림 규칙 — 화면(App.tsx)·Rust(OS 알림)가 같은 판정을 쓴다.
//
// 메인 화면의 카드·"반드시 답해야 합니다" 표시는 앱 안 창의 스크림(.modal-back) 아래에 깔린다. 그래서
// 1) 창이 떠 있는 동안 새로 들어온 "반드시 답해야 할" 항목은 창 위의 띠(MustAlert)로 알리고,
// 2) Rust 는 "앱을 보고 있으면 OS 알림을 건너뛴다"를 "앱을 보고 있고 **가린 창이 없으면**"으로 읽는다(`ui_covered`).
import type { MustItem } from "./api";
import { oldestFirst } from "./must.ts";

/** 메인 화면을 가리는 앱 안 창 */
export type CoverName =
  | "settings"
  | "phone"
  | "sched"
  | "archive"
  | "tagMgr"
  | "tidy"
  | "clear"
  | "newTask"
  | "whatsNew"
  | "pair"
  | "notice";

/** 열려 있는 가림 창 이름(정해진 순서) */
export function coveredBy(open: Partial<Record<CoverName, boolean>>): CoverName[] {
  const order: CoverName[] = ["settings", "phone", "sched", "archive", "tagMgr", "tidy", "clear", "newTask", "whatsNew", "pair", "notice"];
  return order.filter((n) => !!open[n]);
}

/**
 * [보기]·트레이 "반드시 답해야 할 첫 항목 열기"가 그 항목을 보여 주려고 닫는 창인가.
 * - 새 작업 창은 닫지 않는다 — 쓰던 글이 저장되지 않고 사라진다(띠는 그대로 남아 닫은 뒤 답하게 한다)
 * - 허용 창·계정 알림(pair·notice)은 닫지 않는다 — 그 자체가 답을 기다리는 창이다(답하면 닫힌다)
 */
export function closesForMust(n: CoverName): boolean {
  return n !== "newTask" && n !== "pair" && n !== "notice";
}

/**
 * 가림이 바뀔 때 "이미 본" 항목을 고친다(App 이 가림이 바뀐 그 렌더에서 부른다 — 띠가 한 번도 잘못 깜박이지 않게).
 * - 가림이 시작되면 그때 있던 항목은 본 것으로 친다(창을 열기 전 목록·카드에 보였다) — 창을 열자마자 띠가 뜨지 않게
 * - 가림이 끝나면 비운다(다음에 가릴 때 다시 센다)
 * - 가린 채 창만 바뀌면(설정 → 태그 관리) 그대로
 */
export function nextSeen(wasCovered: boolean, covered: boolean, items: Pick<MustItem, "key">[], seen: ReadonlySet<string>): Set<string> {
  if (!covered) return new Set();
  if (!wasCovered) return new Set(items.map((i) => i.key));
  return new Set(seen);
}

/** 띠에 올릴 항목 — 가린 동안 새로 들어온 것(오래 기다린 것 먼저). 가리지 않았으면 없다(목록·카드가 보인다) */
export function alertItems<T extends Pick<MustItem, "key" | "since">>(covered: boolean, items: T[], seen: ReadonlySet<string>): T[] {
  if (!covered) return [];
  return oldestFirst(items.filter((i) => !seen.has(i.key)));
}

export const ALERT = {
  /** 띠 한 줄 — 세션 이름(표준화된 값)과 수만. 명령·질문 내용은 싣지 않는다(OS 알림 규칙과 같다) */
  line: (first: Pick<MustItem, "session_name"> & { key?: string }, n: number) =>
    n > 1
      ? `반드시 답해야 할 요청 ${n}건 — ${first.session_name || "세션"} 외`
      : first.key?.startsWith("img:")
        ? `이미지 생성 요청 — ${first.session_name || "세션"} (허용해야 만듭니다)`
        : `반드시 답해야 할 요청 — ${first.session_name || "세션"}`,
  open: "보기",
  later: "나중에",
  /** 새 작업 창이 떠 있어 [보기]로 닫지 않았을 때 */
  newTaskOpen: "새 작업 창을 닫으면 그 요청에 답할 수 있습니다",
} as const;
