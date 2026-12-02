import { useEffect, useState } from "react";
import { applyCap, capSavedMessage, capUsage, type CapAction } from "../dailyCap";

/** 설정 — 모델 호출 하루 한도 한 줄: 숫자 입력 · 제한 없음(확인 창) · 기본값으로 되돌리기 + 오늘 사용량.
 *  이력 검색(태그 제안과 함께 셈)과 응답 요약(따로 셈)이 각자 하나씩 쓴다 — 두 한도는 서로 독립이다 */
export function DailyCap(p: {
  /** 설정 검색이 찾아오는 칸 이름(data-set-id) */
  id: string;
  /** 확인 창·입력 이름에 쓰는 기능 이름 */
  name: string;
  calls: number;
  /** null = 제한 없음 */
  cap: number | null;
  def: number;
  max: number;
  /** 사용량 뒤의 설명(무엇과 함께·따로 세는지) */
  note: string;
  busy?: boolean;
  save: (value: string) => Promise<void>;
  /** 저장한 뒤 — 알림 + 다시 읽기 */
  onDone: (msg: string) => void;
  onError: (msg: string) => void;
  /** 시험용 — 기본은 window.confirm */
  confirm?: (msg: string) => boolean;
}) {
  const [text, setText] = useState(String(p.cap ?? p.def));
  const [busy, setBusy] = useState(false);
  useEffect(() => setText(String(p.cap ?? p.def)), [p.cap, p.def]);
  const unlimited = p.cap == null;
  const off = busy || !!p.busy;
  const same = !unlimited && text.trim() === String(p.cap);
  const run = async (a: CapAction) => {
    setBusy(true);
    try {
      const r = await applyCap(a, { max: p.max, name: p.name, confirm: p.confirm ?? ((m) => window.confirm(m)), save: p.save });
      if ("saved" in r) p.onDone(capSavedMessage(r.saved, p.def));
      else if ("error" in r) p.onError(r.error);
    } catch (e) {
      p.onError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div data-set-id={p.id}>
      <div className="set-line cap-line">
        <span>하루 호출 한도</span>
        <input
          className="text-in cap-in"
          type="number"
          inputMode="numeric"
          min={1}
          max={p.max}
          step={1}
          value={unlimited ? "" : text}
          placeholder={unlimited ? "제한 없음" : undefined}
          disabled={off || unlimited}
          aria-label={`${p.name} 하루 호출 한도(회)`}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !same) run({ kind: "number", text });
          }}
        />
        <span className="cap-unit">회</span>
        <button className="btn" disabled={off || unlimited || same} onClick={() => run({ kind: "number", text })}>
          저장
        </button>
        <label className="check cap-free">
          <input type="checkbox" checked={unlimited} disabled={off} onChange={(e) => run(e.target.checked ? { kind: "unlimited" } : { kind: "default" })} />
          제한 없음
        </label>
        <button className="btn" disabled={off || p.cap === p.def} onClick={() => run({ kind: "default" })}>
          기본값({p.def.toLocaleString("en-US")}회)으로
        </button>
      </div>
      <p className="set-note small">
        {capUsage(p.calls, p.cap)} 사용{unlimited ? " · 제한 없음(호출한 만큼 구독 사용량이 쓰입니다)" : ""} — {p.note}
      </p>
    </div>
  );
}
