import { memo } from "react";
import type { Agent } from "../api";
import { basisLabel, contextView, tokenLabel, windowLabel, type CtxTurn } from "../contextMeter";
import { CTX_TEXT } from "../uiText";
import "../hub.css";

/** 입력칸 옆 컨텍스트 사용률 칩 — 창 크기를 알면 고리 + N%, 모르면 토큰 수만. 자세한 값은 툴팁 */
export const ContextMeter = memo(function ContextMeter({ turns, agent }: { turns: readonly CtxTurn[]; agent: Agent }) {
  const v = contextView(turns, agent);
  if (!v) return null;
  const used = tokenLabel(v.tokens);
  const head = v.window && v.pct !== null ? CTX_TEXT.usedOf(used, windowLabel(v.window), v.pct) : CTX_TEXT.tokensOnly(used);
  const notes = [head, CTX_TEXT.basis(basisLabel(v.at)), agent === "codex" ? CTX_TEXT.codexNote : v.window ? null : CTX_TEXT.unknownWindow, CTX_TEXT.noSub].filter(Boolean);
  const r = 6;
  const c = 2 * Math.PI * r;
  return (
    <span className={`ctx-meter ${v.level}`} title={notes.join("\n")} aria-label={`${CTX_TEXT.label} ${head}`} role="img">
      {v.pct !== null && (
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r={r} className="ctx-track" />
          <circle cx="8" cy="8" r={r} className="ctx-fill" strokeDasharray={`${(c * v.pct) / 100} ${c}`} transform="rotate(-90 8 8)" />
        </svg>
      )}
      <span className="ctx-num">{v.pct !== null ? `${v.pct}%` : used}</span>
    </span>
  );
});
