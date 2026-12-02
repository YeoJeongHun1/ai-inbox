import { useEffect, useId, useRef, useState } from "react";
import { TriangleAlert } from "lucide-react";
import { api, type AutoSessionPick, type AutoStatus, type AutoWarning, type Limits } from "../api";
import { AUTO_TEXT, SPAN_LABEL, canEnable, isLoose, type CapPick } from "../imageAuto";
import { LOOSE_TEXT as L, limitsOf, presetPick } from "../loose";
import { ExtraFields, LimitFields } from "./LooseFields";
import { useTrapFocus } from "./RemoteSheet";
import { TopLayer } from "./TopLayer";

type Span = "1h" | "8h" | "today" | "forever";

export interface AutoDialogProps {
  /** 처음 고른 값(다시 켜기 · 지난번 고른 값 · 시험) — cap "none" = 무제한 */
  initial?: { all?: boolean; sessionId?: string; span?: string; cap?: CapPick; rateOff?: boolean; screenOff?: boolean; unverifiedIn?: boolean; limits?: Limits };
  /** 시험: 경고·세션 목록을 미리 넣는다(넣으면 불러오지 않는다) */
  preset?: { warning?: AutoWarning; sessions?: AutoSessionPick[] };
  caps?: number[];
  capDefault?: number;
  /** 제한 풀기 글에 쓰는 수 — 하루 실행 상한 · 열린 요청 상한(세션당, 전체) */
  daily?: number;
  open?: [number, number];
  onClose: () => void;
  onEnabled: (s: AutoStatus) => void;
  toast: (m: string) => void;
}

const SPANS: Span[] = ["1h", "8h", "today", "forever"];

/**
 * 이미지 항상 허용 켜기 창 — 범위(이 세션만 · 모든 세션) · 유효 기간(1시간 · 8시간 · 오늘 하루 · 무기한) · 자동 처리 하루 상한(무제한 포함) ·
 * 과속 방지(기본 켬) · 더 풀기(개인정보 검사 끄기 · 확인 안 된 세션 포함) · 이 기능의 제한 풀기(하루·열린 요청 상한 · API 키 과금)를 고른다.
 * [모두 제한 없음]은 위를 한 번에 푼다. 고른 것마다 Rust 가 준 경고가 붙고, 확인 문구를 **직접 입력**해야 [항상 허용 켜기]가 켜진다
 * (붙여넣기·끌어 놓기 받지 않음). Esc = 취소. 같은 검사를 Rust `image_auto_enable` 이 다시 한다 — 이 창은 화면일 뿐이다.
 */
export function ImageAutoDialog({ initial, preset, caps = [5, 10, 15, 20, 30], capDefault = 15, daily = 30, open = [3, 10], onClose, onEnabled, toast }: AutoDialogProps) {
  const [all, setAll] = useState(!!initial?.all);
  const [sessionId, setSessionId] = useState(initial?.sessionId ?? "");
  const [span, setSpan] = useState<Span>(SPANS.includes(initial?.span as Span) ? (initial?.span as Span) : "1h");
  const [cap, setCap] = useState<CapPick>(initial?.cap ?? capDefault);
  const [rateOff, setRateOff] = useState(!!initial?.rateOff);
  const [screenOff, setScreenOff] = useState(!!initial?.screenOff);
  const [unverifiedIn, setUnverifiedIn] = useState(!!initial?.unverifiedIn);
  const [limits, setLimits] = useState<Limits>(limitsOf(initial?.limits));
  const [typed, setTyped] = useState("");
  const [warning, setWarning] = useState<AutoWarning | null>(preset?.warning ?? null);
  const [sessions, setSessions] = useState<AutoSessionPick[]>(preset?.sessions ?? []);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descId = useId();
  const typeId = useId();
  useTrapFocus(box, onClose);

  useEffect(() => {
    if (preset?.sessions) return;
    api.imageAutoSessions().then(setSessions).catch(() => setSessions([]));
  }, [preset?.sessions]);
  const unlimited = cap === "none";
  const capNum = typeof cap === "number" ? cap : capDefault;
  const lim: Limits = { ...limits, depth: 1 };
  const limKey = `${lim.daily_off}${lim.open_off}${lim.api_key}`;
  // 경고 글은 범위·상한·기간·과속 방지·검사·제한 풀기에 따라 Rust 가 짓는다 — 바뀌면 다시 받고, 친 문구는 비운다(다른 경고에 대한 확인이 되지 않게)
  useEffect(() => {
    setTyped("");
    if (preset?.warning) return;
    setWarning(null);
    api
      .imageAutoWarning(all, capNum, span, unlimited, rateOff, { screen_off: screenOff, unverified_in: unverifiedIn, limits: lim })
      .then(setWarning)
      .catch(() => setWarning(null));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [all, capNum, span, unlimited, rateOff, screenOff, unverifiedIn, limKey, preset?.warning]);

  const allOff = () => {
    const p = presetPick(false);
    setAll(p.all);
    setSpan("forever");
    setCap("none");
    setRateOff(true);
    setScreenOff(true);
    setUnverifiedIn(true);
    setLimits({ daily_off: true, open_off: true, api_key: true, depth: 1 });
  };

  const phrase = warning?.phrase ?? "";
  const ok = canEnable({ all, sessionId, typed, phrase, warned: !!warning, busy });
  const submit = async () => {
    if (!ok) return;
    setBusy(true);
    setErr(null);
    try {
      const s = await api.imageAutoEnable({
        all,
        session_id: all ? null : sessionId,
        span,
        cap: capNum,
        unlimited,
        rate_off: rateOff,
        screen_off: screenOff,
        unverified_in: unverifiedIn,
        limits: lim,
        typed,
      });
      toast(AUTO_TEXT.enabled);
      onEnabled(s);
    } catch (e) {
      setErr(String(e));
    }
    setBusy(false);
  };

  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className="modal auto-dlg" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
          <h3 id={titleId} className="img-req-head">
            <TriangleAlert size={18} aria-hidden /> {AUTO_TEXT.dialogTitle}
          </h3>
          <p className="set-note small">{AUTO_TEXT.intro}</p>
          <div className="rm-actions rm-actions-start loose-preset">
            <button className="btn" onClick={allOff}>
              {L.preset}
            </button>
            <span className="set-note small">{L.presetDialog}</span>
          </div>

          <fieldset className="auto-field">
            <legend>{AUTO_TEXT.scope}</legend>
            <label className="check">
              <input type="radio" name="auto-scope" checked={!all} onChange={() => setAll(false)} data-autofocus />
              {AUTO_TEXT.scopeSession}
            </label>
            {!all && (
              <select className="auto-session" aria-label={AUTO_TEXT.pickSession} value={sessionId} onChange={(e) => setSessionId(e.target.value)}>
                <option value="">{sessions.length ? AUTO_TEXT.pickPlaceholder : AUTO_TEXT.noSessions}</option>
                {sessions.map((s) => (
                  <option key={s.id} value={s.id}>
                    {(s.name || `세션 ${s.id.slice(0, 6)}`) + (s.live ? ` · ${AUTO_TEXT.live}` : "")}
                  </option>
                ))}
              </select>
            )}
            <label className="check">
              <input type="radio" name="auto-scope" checked={all} onChange={() => setAll(true)} />
              {AUTO_TEXT.scopeAll}
            </label>
          </fieldset>

          <fieldset className="auto-field auto-row">
            <legend>{AUTO_TEXT.span}</legend>
            {SPANS.map((v) => (
              <label key={v} className="check inline">
                <input type="radio" name="auto-span" checked={span === v} onChange={() => setSpan(v)} />
                {SPAN_LABEL[v]}
              </label>
            ))}
          </fieldset>

          <label className="auto-field auto-cap">
            {AUTO_TEXT.cap}{" "}
            <select value={String(cap)} onChange={(e) => setCap(e.target.value === "none" ? "none" : Number(e.target.value))}>
              {caps.map((c) => (
                <option key={c} value={c}>
                  {c}회
                </option>
              ))}
              <option value="none">{AUTO_TEXT.capNone}</option>
            </select>
          </label>

          <fieldset className="auto-field">
            <legend>{AUTO_TEXT.rate}</legend>
            <label className="check">
              <input type="checkbox" checked={rateOff} onChange={(e) => setRateOff(e.target.checked)} />
              {AUTO_TEXT.rateOff}
            </label>
          </fieldset>
          {rateOff && (
            <p className="rm-danger-note auto-rate-warn" role="alert">
              <TriangleAlert size={14} aria-hidden />
              <span>{AUTO_TEXT.rateWarn}</span>
            </p>
          )}
          {(span === "forever" || unlimited) && (
            <p className="rm-danger-note auto-loose-note" role="alert">
              <TriangleAlert size={14} aria-hidden />
              <span>{AUTO_TEXT.looseNote}</span>
            </p>
          )}

          <ExtraFields
            task={false}
            screenOff={screenOff}
            unverifiedIn={unverifiedIn}
            onChange={(o) => {
              setScreenOff(o.screenOff);
              setUnverifiedIn(o.unverifiedIn);
            }}
          />
          <LimitFields task={false} value={lim} onChange={setLimits} daily={daily} open={open} cli="Codex" />

          <div id={descId} className="auto-warn" role="alert">
            <strong className="auto-warn-title">{AUTO_TEXT.warnTitle}</strong>
            {warning?.strong && <p className="auto-warn-strong">{warning.strong}</p>}
            {isLoose({ span, cap, rateOff, screenOff, unverifiedIn, limits: lim }) &&
              warning?.loose?.map((l) => (
                <p key={l} className="auto-warn-strong auto-warn-loose">
                  {l}
                </p>
              ))}
            {warning ? (
              <ol>
                {warning.lines.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ol>
            ) : (
              <p>…</p>
            )}
          </div>
          {warning && <p className="set-note small">{warning.limits}</p>}

          <label className="auto-type" htmlFor={typeId}>
            {phrase ? AUTO_TEXT.typeLabel(phrase) : "…"}
          </label>
          <input
            id={typeId}
            className="auto-type-input"
            value={typed}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            disabled={!warning}
            onChange={(e) => setTyped(e.target.value)}
            onPaste={(e) => e.preventDefault()}
            onDrop={(e) => e.preventDefault()}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) submit();
            }}
          />
          {err && (
            <p className="rm-danger-note">
              <TriangleAlert size={14} aria-hidden />
              <span>{err}</span>
            </p>
          )}
          <div className="rm-actions rm-actions-start">
            <button className="btn danger" disabled={!ok} onClick={submit}>
              {AUTO_TEXT.confirm}
            </button>
            <button className="btn" onClick={onClose}>
              {AUTO_TEXT.cancel}
            </button>
          </div>
        </div>
      </div>
    </TopLayer>
  );
}
