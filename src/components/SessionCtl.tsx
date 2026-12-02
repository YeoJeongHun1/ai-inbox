import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, SlidersHorizontal, X } from "lucide-react";
import { api } from "../api";
import { keepIfSame } from "../same";
import {
  type CtlField,
  type CtlFieldView,
  type CtlView,
  FIELD_LABEL,
  appliedText,
  currentLabel,
  effortChoices,
  liveLine,
  liveNow,
  modelOk,
  nowSource,
  pending,
  placeLabel,
  setLabel,
  warnOf,
} from "../sessionCtl";
import { quiet } from "../quiet";

interface Props {
  sessionId: string;
  onClose: () => void;
  toast: (m: string) => void;
}

/** 세션 설정 — 권한 모드·모델·effort(0.14.0 · Rust `session_ctl.rs`). 고른 값은 **이 앱이 그 세션을 다음에 시작·이어 실행할 때** 붙고,
 * 그 세션이 tmux 안에서 돌면 저장한 뒤 그 터미널에 바로 넣는다(`session_live.rs` — 결과를 알림으로 · 기다리는 중이면 2초마다 다시 읽음).
 * 허용 확인 카드의 [허용하고 모드 바꾸기]로도 모드는 바로 바뀐다. 고르면 바로 저장한다(한 번 더 묻지 않음) — 전부 허용은 경고 한 줄 */
export function SessionCtlDialog({ sessionId, onClose, toast }: Props) {
  const [view, setView] = useState<CtlView | null>(null);
  const [busy, setBusy] = useState(false);
  const [custom, setCustom] = useState("");

  const load = useCallback(() => {
    api.sessionCtlGet(sessionId).then(setView).catch((e) => toast(String(e)));
  }, [sessionId, toast]);
  useEffect(load, [load]);
  // 세션이 쉬기를 기다렸다 넣는 중이면 결과가 나올 때까지 다시 읽는다
  const waiting = view?.last_live?.applied === "pending";
  useEffect(() => {
    if (!waiting) return;
    const t = window.setInterval(() => {
      api
        .sessionCtlGet(sessionId)
        .then((v) => {
          setView(keepIfSame(v));
          const l = v.last_live;
          if (l && l.applied !== "pending") toast(appliedText(FIELD_LABEL[l.field], setLabel(l.field, l.value), l.applied, l.reason));
        })
        .catch(quiet("세션 설정 적용 대기"));
    }, 2000);
    return () => window.clearInterval(t);
  }, [waiting, sessionId, toast]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Codex 세션의 "모드" 칸은 샌드박스다
  const label = (field: CtlField) => (field === "mode" && view?.agent === "codex" ? "샌드박스" : FIELD_LABEL[field]);

  const save = async (field: CtlField, value: string | null) => {
    if (busy) return;
    setBusy(true);
    try {
      const v = await api.sessionCtlSet(sessionId, field, value);
      setView(v);
      toast(value ? appliedText(label(field), setLabel(field, value), v.applied, v.reason) : `${label(field)}: CLI 설정을 따릅니다(다음 이어 실행부터)`);
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const row = (field: CtlField, fv: CtlFieldView) => {
    const choices = field === "effort" && view ? effortChoices(view, view.model.set) : fv.options;
    const inList = !fv.set || choices.some((o) => o.v === fv.set);
    const warn = warnOf(fv, fv.set);
    return (
      <div className="ctl-row" key={field} data-ctl-field={field}>
        <div className="ctl-row-head">
          <strong>{label(field)}</strong>
          <span
            className="ctl-now"
            title={nowSource(fv)}
          >
            지금 {currentLabel(field, fv.current)}
          </span>
          {liveNow(fv) && (
            <span className="ctl-badge ctl-badge-live" data-ctl-live>
              바로 넣음
            </span>
          )}
          {pending(fv) && <span className="ctl-badge">다음 이어 실행부터 {setLabel(field, fv.set)}</span>}
        </div>
        <div className="set-row wrap">
          <select
            aria-label={`${label(field)} 덮어쓰기`}
            value={fv.set ?? ""}
            disabled={busy}
            onChange={(e) => void save(field, e.target.value || null)}
          >
            <option value="">CLI 설정 따름</option>
            {!inList && fv.set && <option value={fv.set}>{fv.set}</option>}
            {choices.map((o) => (
              <option key={o.v} value={o.v}>
                {o.label === o.v ? o.v : `${o.label} (${o.v})`}
              </option>
            ))}
          </select>
          {fv.free && (
            <>
              <input
                className="ctl-custom"
                placeholder="전체 이름(예: claude-opus-5-5)"
                value={custom}
                maxLength={64}
                onChange={(e) => setCustom(e.target.value.trim())}
              />
              <button className="btn" disabled={busy || !modelOk(custom)} onClick={() => void save(field, custom).then(() => setCustom(""))}>
                이 이름으로
              </button>
            </>
          )}
        </div>
        {warn && (
          <div className="pc-warn" role="alert">
            <AlertTriangle size={15} />
            <div>{warn}</div>
          </div>
        )}
        <p className="set-note">{fv.note}</p>
      </div>
    );
  };

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label="세션 설정" onClick={onClose}>
      <div className="modal ctl-dialog" onClick={(e) => e.stopPropagation()}>
        <header className="modal-head">
          <h2>
            <SlidersHorizontal size={16} /> 세션 설정 — 모드·모델·effort
          </h2>
          <button className="icon-btn" onClick={onClose} title="닫기">
            <X size={18} />
          </button>
        </header>
        {!view ? (
          <p className="set-note">읽는 중…</p>
        ) : (
          <>
            <p className="set-note">
              {view.name} · {placeLabel(view.place)}
              {view.agent === "codex" ? " · Codex" : ""}. 여기서 고른 값은 이 앱이 이 세션을 다음에 이어 실행할 때(폰·예약·입력창에서 보낸 말을 넣으려고
              이을 때, 대화 압축·비우기) 붙습니다. 실행 중인 Claude Code 터미널 세션은 그 입력 칸에 /model · /effort · Shift+Tab 을 넣어야 바뀌는데, 이 앱은
              tmux 안의 세션에만 넣을 수 있습니다. 열린 Codex 화면은 Codex 앱 서버로 바로 바꿉니다(다음 턴부터).
            </p>
            {liveLine(view) && (
              <p className="set-note ctl-dialog-hint" role="status" data-ctl-live={view.live ? "1" : "0"}>
                {liveLine(view)}
              </p>
            )}
            {view.last_live && (
              <p className="set-note dim" data-ctl-last={view.last_live.applied}>
                마지막 바로 넣기: {appliedText(FIELD_LABEL[view.last_live.field], setLabel(view.last_live.field, view.last_live.value), view.last_live.applied, view.last_live.reason)}
              </p>
            )}
            {view.dialog && (
              <p className="set-note ctl-dialog-hint" role="status">
                지금 이 세션에 허용 확인({view.dialog.tool ?? "도구"})이 떠 있습니다 — 그 카드의 [허용하고 모드 바꾸기]로 권한 모드를 바로 바꿀 수 있습니다.
              </p>
            )}
            {view.copy_risk && (
              <div className="pc-warn" role="note">
                <AlertTriangle size={15} />
                <div>
                  이 세션은 백그라운드로 돈 적이 있습니다. 그때와 다른 옵션으로 이어 실행하면 Claude Code 가 복사본(새 ID)을 만들 수 있고, 이 앱은 복사본을 멈추고
                  알립니다.
                </div>
              </div>
            )}
            {row("mode", view.mode)}
            {row("model", view.model)}
            {row("effort", view.effort)}
            {view.updated_at && (
              <p className="set-note dim">
                마지막으로 바꾼 곳: {view.updated_by === "phone" ? "폰" : "이 PC"} · {view.updated_at}
              </p>
            )}
          </>
        )}
      </div>
    </div>
  );
}
