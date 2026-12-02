// 입력칸 위 하위 에이전트 개수 알약 — 실행·승인 대기가 있으면 "하위 N개 실행 중 · M개 승인 대기", 없으면 오늘 띄운 수, 0이면 숨김.
// 팝오버(하위 목록)는 아직 없다
import type { PromptItem } from "../api";
import { subPill, type PillTurn } from "../subagentView";
import "../subagent.css";

export function SubagentPill({ turns, prompts, now = Date.now() }: { turns: readonly PillTurn[]; prompts: readonly PromptItem[]; now?: number }) {
  const waiting = prompts.filter((p) => p.state === "waiting" && !!p.agent_id).length;
  const text = subPill(turns, waiting, now);
  if (!text) return null;
  const live = waiting > 0 || /실행 중/.test(text);
  return (
    <div className="sub-pill-row">
      <span className={`sub-pill${waiting > 0 ? " waiting" : ""}`} role="status" aria-live="polite">
        {live && <span className="sub-dot" aria-hidden="true" />}
        {text}
      </span>
    </div>
  );
}
