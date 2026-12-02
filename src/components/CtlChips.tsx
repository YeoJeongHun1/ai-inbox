// 입력칸 옆 모드·모델·effort 칩 — 누르면 세션 설정 창(SessionCtlDialog)을 연다. 적용 시점은 ctlChips.ts 가 사실대로 정한다
import { useEffect, useState } from "react";
import { api } from "../api";
import type { CtlView } from "../sessionCtl";
import { applySummary, chipsOf } from "../ctlChips";
import { quiet } from "../quiet";
import "../subagent.css";

/** 세션 설정 보기를 받는다 — 열 때 · 실행 상태가 바뀔 때 · 설정 창을 닫을 때만(설정 보기는 터미널을 살펴서 틱마다 부르지 않는다) */
export function useCtlView(sessionId: string, liveStatus: string | null | undefined, ctlOpen: boolean): CtlView | null {
  const [view, setView] = useState<CtlView | null>(null);
  useEffect(() => {
    if (ctlOpen) return;
    let dead = false;
    api
      .sessionCtlGet(sessionId)
      .then((v) => {
        if (!dead && v.sid === sessionId) setView(v);
      })
      .catch(quiet("입력칸 세션 설정 칩"));
    return () => {
      dead = true;
    };
  }, [sessionId, liveStatus, ctlOpen]);
  return view && view.sid === sessionId ? view : null;
}

export function CtlChips({ view, onOpen }: { view: CtlView | null; onOpen: () => void }) {
  if (!view) return null;
  const chips = chipsOf(view);
  return (
    <span className="ctl-chips">
      {chips.map((c) => (
        <button key={c.field} type="button" className={`ctl-chip${c.waiting ? " waiting" : ""}`} title={c.title} onClick={onOpen}>
          {c.text}
        </button>
      ))}
      <span className="ctl-when" title="이 세션에서 모드·모델·effort 를 바꾸면 언제 들어가는지">
        {applySummary(chips)}
      </span>
    </span>
  );
}
