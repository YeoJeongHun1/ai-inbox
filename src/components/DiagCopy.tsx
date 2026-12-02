import { useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { Check, Stethoscope } from "lucide-react";
import { hubApi } from "../hubApi";
import { diagText } from "../diag";
import { fullTime } from "../format";
import { DIAG_TEXT } from "../uiText";

/** 정보 창의 [진단 복사] — 앱 판·CLI·훅·폰 연결 상태·연결 기록 끝부분을 가린 채 한 번에 복사 */
export function DiagCopy({ toast }: { toast?: (m: string) => void }) {
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  return (
    <button
      className="about-copy"
      title={DIAG_TEXT.title}
      disabled={busy}
      onClick={async () => {
        setBusy(true);
        try {
          const r = await hubApi.diag();
          await writeText(diagText(r, fullTime(new Date().toISOString())));
          setDone(true);
          window.setTimeout(() => setDone(false), 1800);
          toast?.(DIAG_TEXT.toastOk);
        } catch {
          toast?.(DIAG_TEXT.toastFail);
        } finally {
          setBusy(false);
        }
      }}
    >
      {done ? <Check size={13} /> : <Stethoscope size={13} />}
      {done ? DIAG_TEXT.copied : DIAG_TEXT.button}
    </button>
  );
}
