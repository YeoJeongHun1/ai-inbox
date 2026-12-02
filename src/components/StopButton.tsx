import { useCallback, useEffect, useRef, useState } from "react";
import { Loader2, Square } from "lucide-react";
import { hubApi, type StopCan } from "../hubApi";
import type { StopMark } from "../turnStop";
import { keepIfSame } from "../same";
import { quiet } from "../quiet";
import { STOP_TEXT } from "../uiText";

/** 이 세션에서 앱으로 멈춘 요청들 — 대화를 다시 읽을 때마다(refreshKey) 함께 */
export function useStopMarks(sessionId: string, refreshKey: number): StopMark[] {
  const [marks, setMarks] = useState<StopMark[]>([]);
  const load = useCallback(() => {
    hubApi
      .stopMarks(sessionId)
      .then((m) => setMarks(keepIfSame(m)))
      .catch(quiet("멈춘 요청 표식"));
  }, [sessionId]);
  useEffect(load, [load, refreshKey]);
  return marks;
}

/**
 * 입력칸 옆 멈춤 단추 — 진행 중인 요청이 있을 때만 보인다. 길이 없으면(Codex · 넣을 길 없는 터미널 등) 흐리게 두고 까닭을 툴팁에.
 * 부모 세션 전체를 멈춘다(하위 에이전트 하나만 멈추는 길은 없다).
 */
export function StopButton({ sessionId, turnId, onStopped, toast }: { sessionId: string; turnId: number | null; onStopped: () => void; toast: (m: string) => void }) {
  const [can, setCan] = useState<StopCan | null>(null);
  const [busy, setBusy] = useState(false);
  const checkedAt = useRef(0);
  const check = useCallback(() => {
    checkedAt.current = Date.now();
    hubApi
      .stopCheck(sessionId)
      .then((c) => setCan(keepIfSame(c)))
      .catch((e) => setCan({ can: false, via: null, why: String(e) }));
  }, [sessionId]);
  useEffect(() => {
    setCan(null);
    if (turnId !== null) check();
  }, [turnId, check]);
  if (turnId === null) return null;
  const title = busy ? STOP_TEXT.stopping : !can ? STOP_TEXT.checking : can.can ? STOP_TEXT.title(can.via) : can.why ?? "";
  return (
    // 흐린 단추는 마우스 이벤트를 받지 않는다 — 감싼 칸에서 받는다. 화면이 바뀌었을 수 있으니(허용 창이 떴다 사라짐 등) 3초 지난 판정이면 다시 본다
    <span className="stop-wrap" title={title} onMouseEnter={() => Date.now() - checkedAt.current > 3000 && !busy && check()}>
    <button
      type="button"
      className="attach-btn stop-btn"
      aria-label={STOP_TEXT.button}
      disabled={busy || !can?.can}
      onClick={async () => {
        setBusy(true);
        try {
          const r = await hubApi.stop(sessionId, turnId);
          toast(r.note);
          if (r.stopped) onStopped();
          else check();
        } catch (e) {
          toast(STOP_TEXT.failed(String(e)));
        } finally {
          setBusy(false);
        }
      }}
    >
      {busy ? <Loader2 size={15} className="spin" /> : <Square size={14} />}
    </button>
    </span>
  );
}
