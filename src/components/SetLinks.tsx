import type { ReactNode } from "react";

// 설정 화면 안에서 다른 항목으로 가는 글자 단추와, 기능 카드에 남기는 "폰 권한" 상태 한 줄.
// 폰이 이 PC 에 무엇을 할 수 있는지 정하는 스위치는 설정 › 폰 권한 한 곳에 모으고, 기능 카드(허용 확인 · 이미지 위임 · 작업 위임 · 폰 연결)에는 상태와 이동만 둔다.

export const onOff = (v: boolean | null | undefined) => (v == null ? "확인 중" : v ? "켜짐" : "꺼짐");

/** 설정 안의 다른 항목으로 가는 글자 단추(그 범주로 바꾸고 그 줄을 잠깐 강조) */
export function GoLink({ to, go, children }: { to: string; go?: (id: string) => void; children: ReactNode }) {
  if (!go) return null;
  return (
    <button type="button" className="link set-go" onClick={() => go(to)}>
      {children}
    </button>
  );
}

/** 기능 카드에 남기는 폰 권한 상태 한 줄 — 스위치는 폰 권한 범주 한 곳에 있다 */
export function PermLine({ label, on, to, go }: { label: string; on: boolean | null | undefined; to: string; go?: (id: string) => void }) {
  return (
    <p className="set-note small set-perm-line">
      {label}: {onOff(on)}
      {go && (
        <>
          {" — "}
          <GoLink to={to} go={go}>
            폰 권한에서 바꾸기
          </GoLink>
        </>
      )}
    </p>
  );
}
