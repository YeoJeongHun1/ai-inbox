/**
 * 입력칸 keydown 처리기 앞에 '조합 확정 Enter 거르기'를 끼운다 — 순수 함수(DOM·React 없음). 붙이는 쪽은 `useImeEnter.ts`.
 *
 * 판정은 `imeGuard.ts` 의 `imeStep` 이 한다. 여기서는 순서만 정한다:
 *  1. 모든 keydown 을 먼저 판정기에 먹인다(Enter 가 아닌 키도 — 229 낱자·다른 키가 조합 상태를 바꾼다).
 *  2. 판정기가 "삼켜라"라고 하면(조합을 확정하는 Enter) 처리기를 부르지 않는다.
 *  3. 그 밖의 키는 처리기에 그대로 넘긴다 — 처리기의 Enter 의미(전송·이동·실행)는 바뀌지 않는다.
 * 처리기가 일찍 돌아가는 조건(예: 검색 중이 아닐 때)이 있어도 판정기는 늘 먼저 키를 본다.
 */
export function guardEnter<E>(swallow: (e: E) => boolean, handler: (e: E) => void): (e: E) => void {
  return (e: E) => {
    if (swallow(e)) return;
    handler(e);
  };
}
