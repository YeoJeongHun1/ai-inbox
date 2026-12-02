// 요청 카드의 하위 줄 — 상태 글자표 · 종류 · 설명 · 걸린 시간 · 토큰 · 결과 한 줄. 50개 넘으면 접는다
import { useState } from "react";
import type { SubRow } from "../api";
import { SUB_GLYPH, subHeader, subRowText, subState } from "../subagentView";
import "../subagent.css";

const MAX_ROWS = 50;

export function SubagentRows({
  subs,
  turnEndedAt,
  waitingKeys,
  dur,
  followups = 0,
  now = Date.now(),
}: {
  subs: SubRow[];
  turnEndedAt: string | null;
  waitingKeys?: ReadonlySet<string>;
  dur: (ms: number) => string;
  /** 하위 완료 뒤 부모가 자동으로 이어 쓴 횟수 — 글은 지금처럼 결과·시간순에 있다(따로 모은 칸은 아직 없다) */
  followups?: number;
  now?: number;
}) {
  const [all, setAll] = useState(false);
  if (!subs.length) return null;
  const states = subs.map((a) => subState(a, turnEndedAt, now, waitingKeys));
  const shown = all ? subs : subs.slice(0, MAX_ROWS);
  return (
    <div className="tc-sub">
      <div className="tc-sub-h">
        {subHeader(states)}
        {followups > 0 && <span className="tc-dim"> · 후속 정리 {followups}회</span>}
      </div>
      <ul className="sub-rows">
        {shown.map((a, i) => {
          const st = states[i];
          return (
            <li key={i} className={`st-${st}`}>
              <span className={`sub-glyph g-${st}`} title={st === "unknown" ? "끝 소식을 받지 못했습니다(상태 모름)" : undefined}>
                {SUB_GLYPH[st]}
              </span>
              <span>{subRowText(a, st, dur)}</span>
              {a.result && <span className="sub-result">{a.result}</span>}
            </li>
          );
        })}
      </ul>
      {!all && subs.length > MAX_ROWS && (
        <button type="button" className="more" onClick={() => setAll(true)}>
          {subs.length - MAX_ROWS}개 더
        </button>
      )}
    </div>
  );
}
