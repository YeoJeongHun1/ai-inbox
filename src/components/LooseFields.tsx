import { TriangleAlert } from "lucide-react";
import type { Limits } from "../api";
import { DEPTHS, LOOSE_TEXT as L, depthLabel } from "../loose";

/**
 * 기능의 제한 풀기(하루 실행 상한 · 열린 요청 상한 · API 키 과금 · 작업만 위임 깊이) — 켜기 창과 설정이 같이 쓴다.
 * 고른 것마다 눈에 띄는 사실 한 줄을 붙인다(문구의 정본 경고는 Rust 가 짓는다 — 켜기 창 경고·설정의 "지금 푼 것").
 */
export function LimitFields({
  task,
  value,
  onChange,
  disabled,
  daily,
  open,
  cli,
}: {
  task: boolean;
  value: Limits;
  onChange: (l: Limits) => void;
  disabled?: boolean;
  daily: number;
  open: [number, number];
  cli: string;
}) {
  return (
    <fieldset className="auto-field loose-limits" data-set-id={task ? "delegate-limits" : "image-limits"}>
      <legend>{L.limitsHead}</legend>
      <label className="check">
        <input type="checkbox" checked={value.daily_off} disabled={disabled} onChange={(e) => onChange({ ...value, daily_off: e.target.checked })} />
        {L.dailyOff(daily)}
      </label>
      <label className="check">
        <input type="checkbox" checked={value.open_off} disabled={disabled} onChange={(e) => onChange({ ...value, open_off: e.target.checked })} />
        {L.openOff(open[0], open[1])}
      </label>
      <label className="check">
        <input type="checkbox" checked={value.api_key} disabled={disabled} onChange={(e) => onChange({ ...value, api_key: e.target.checked })} />
        {L.apiKey(cli)}
      </label>
      {value.api_key && (
        <p className="rm-danger-note loose-fact" role="alert">
          <TriangleAlert size={14} aria-hidden />
          <span>{L.apiKeyFact}</span>
        </p>
      )}
      {task && (
        <label className="auto-cap">
          {L.depth}{" "}
          <select aria-label={L.depth} value={String(value.depth)} disabled={disabled} onChange={(e) => onChange({ ...value, depth: Number(e.target.value) })}>
            {DEPTHS.map((d) => (
              <option key={d} value={d}>
                {depthLabel(d)}
              </option>
            ))}
          </select>
        </label>
      )}
      {task && value.depth === 0 && (
        <p className="rm-danger-note loose-fact" role="alert">
          <TriangleAlert size={14} aria-hidden />
          <span>{L.depthLoop}</span>
        </p>
      )}
    </fieldset>
  );
}

/** 항상 허용의 더 푼 선택지(개인정보 검사 끄기 · 확인 안 된 세션 포함 · 작업만 쓰기 범위·Codex 요청 포함) — 켜기 창 */
export function ExtraFields({
  task,
  screenOff,
  unverifiedIn,
  writeIn,
  codexIn,
  onChange,
}: {
  task: boolean;
  screenOff: boolean;
  unverifiedIn: boolean;
  writeIn?: boolean;
  codexIn?: boolean;
  onChange: (o: { screenOff: boolean; unverifiedIn: boolean; writeIn: boolean; codexIn: boolean }) => void;
}) {
  const cur = { screenOff, unverifiedIn, writeIn: !!writeIn, codexIn: !!codexIn };
  return (
    <fieldset className="auto-field loose-extra">
      <legend>{L.more}</legend>
      <label className="check">
        <input type="checkbox" checked={screenOff} onChange={(e) => onChange({ ...cur, screenOff: e.target.checked })} />
        {L.screenOff}
      </label>
      {screenOff && (
        <p className="rm-danger-note loose-fact" role="alert">
          <TriangleAlert size={14} aria-hidden />
          <span>{L.screenOffFact(task)}</span>
        </p>
      )}
      <label className="check">
        <input type="checkbox" checked={unverifiedIn} onChange={(e) => onChange({ ...cur, unverifiedIn: e.target.checked })} />
        {L.unverifiedIn}
      </label>
      {task && (
        <>
          <label className="check">
            <input type="checkbox" checked={!!writeIn} onChange={(e) => onChange({ ...cur, writeIn: e.target.checked })} />
            {L.writeIn}
          </label>
          <label className="check">
            <input type="checkbox" checked={!!codexIn} onChange={(e) => onChange({ ...cur, codexIn: e.target.checked })} />
            {L.codexIn}
          </label>
        </>
      )}
    </fieldset>
  );
}

/** 지금 푼 것의 경고 줄(Rust 가 지은 글 그대로) — 없으면 그리지 않는다 */
export function LooseList({ lines }: { lines: string[] | undefined }) {
  if (!lines || lines.length === 0) return null;
  return (
    <div className="auto-warn loose-now" role="status">
      <strong className="auto-warn-title">{L.looseHead}</strong>
      {lines.map((l) => (
        <p key={l} className="auto-warn-strong auto-warn-loose">
          {l}
        </p>
      ))}
    </div>
  );
}

/** 저장 안내(복원 거절 · 저장 실패) — 닫을 수 있다 */
export function PersistNote({ note, onClose }: { note: string | null | undefined; onClose: () => void }) {
  if (!note) return null;
  return (
    <p className="rm-danger-note persist-note" role="alert">
      <TriangleAlert size={14} aria-hidden />
      <span>{note}</span>
      <button className="btn small" onClick={onClose}>
        {L.noteClose}
      </button>
    </p>
  );
}
