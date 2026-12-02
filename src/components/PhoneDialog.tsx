import { useEffect } from "react";
import { X } from "lucide-react";
import { PhoneSection } from "./Settings";
import { OfflineBand, useOffline } from "./OfflineBand";

/** 메인 화면의 "폰 연결" 버튼 — 설정 안쪽까지 가지 않고 바로 QR·연결된 폰을 본다(설정 › 폰 연결과 같은 화면).
 * 모든 폰에 함께 걸리는 스위치는 여기 두지 않고 "폰 권한 설정…"으로 설정 › 폰 권한을 연다(`onGo`) */
export function PhoneDialog({ onClose, toast, onGo }: { onClose: () => void; toast: (m: string) => void; onGo?: (id: string) => void }) {
  const offline = useOffline();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="modal-back" role="dialog" aria-modal="true" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal">
        <header className="modal-head">
          <h2>폰 연결</h2>
          <button className="icon-btn" title="닫기" onClick={onClose}>
            <X size={18} />
          </button>
        </header>
        <OfflineBand offline={offline} />
        <PhoneSection toast={toast} autoOffer onGo={onGo} />
      </div>
    </div>
  );
}
