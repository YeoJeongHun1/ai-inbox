// 승인 카드의 요청자 줄 — 하위 에이전트가 무슨 일을 하다 물었나: 「설명」 · 깊이 · 백그라운드 · #N 요청에서 띄움
import type { PromptAgentLine } from "../api";
import { requesterLine } from "../subagentView";
import "../subagent.css";

export function AgentRequester({ agent }: { agent?: PromptAgentLine | null }) {
  const line = requesterLine(agent);
  if (!line) return null;
  return (
    <>
      <dt>요청한 하위</dt>
      <dd className="pc-requester">{line}</dd>
    </>
  );
}
