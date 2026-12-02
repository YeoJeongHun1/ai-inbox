import type { ReactNode } from "react";
import { createPortal } from "react-dom";

/**
 * 답이 필요한 창·띠를 모든 앱 안 창(설정·폰 연결·예약 목록·확인 시트·크게 보기) 위에 그린다 — 문서 끝(body)에 붙인다.
 * 화면 트리의 순서(뒤에 그린 창이 위)에 기대지 않는다: 쌓임은 CSS `.modal-back.urgent`(45)·`.must-alert`(48)가 정한다.
 * 서버 렌더(시험)에는 body 가 없어 그 자리에 그린다.
 */
export function TopLayer({ children }: { children: ReactNode }) {
  if (typeof document === "undefined") return <>{children}</>;
  return createPortal(children, document.body);
}
