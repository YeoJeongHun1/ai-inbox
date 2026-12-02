import { useCallback, useEffect, useId, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { SHEET } from "../remoteText";
import { RemoteArt, type ArtName } from "./RemoteArt";

/** 열린 창 쌓임 — 맨 위 창만 키(Esc·Tab)를 받는다(확인 시트가 허용 창·설정 위에 뜰 때) */
const stack: symbol[] = [];

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * 창 안에 포커스를 가둔다: 열 때 `[data-autofocus]`(없으면 첫 단추)로 옮기고, Tab 은 창 안에서 돌고, Esc 는 `onEscape`(없으면 무시),
 * 닫을 때 원래 자리로 돌려준다. Esc 는 바깥(설정 창의 Esc 닫기 등)으로 새지 않는다.
 */
export function useTrapFocus(ref: RefObject<HTMLElement | null>, onEscape?: () => void) {
  const esc = useRef(onEscape);
  esc.current = onEscape;
  useEffect(() => {
    const me = Symbol("trap");
    stack.push(me);
    const prev = document.activeElement as HTMLElement | null;
    const root = ref.current;
    const list = () => (root ? Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((el) => el.offsetParent !== null || el === document.activeElement) : []);
    if (root) (root.querySelector<HTMLElement>("[data-autofocus]") ?? list()[0] ?? root).focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (stack[stack.length - 1] !== me || !root) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        esc.current?.();
        return;
      }
      if (e.key !== "Tab") return;
      const l = list();
      if (!l.length) return;
      const first = l[0];
      const last = l[l.length - 1];
      const inside = root.contains(document.activeElement);
      if (e.shiftKey && (document.activeElement === first || !inside)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (document.activeElement === last || !inside)) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      const i = stack.indexOf(me);
      if (i >= 0) stack.splice(i, 1);
      if (prev && document.contains(prev)) prev.focus({ preventScroll: true });
    };
  }, [ref]);
}

export interface AskOpts {
  title: string;
  body?: ReactNode;
  points?: readonly string[];
  art?: ArtName;
  confirm: string;
  cancel?: string;
  /** 되돌리기 어려운 일(해제·끊기) — 확인 단추를 경고 모양으로 */
  danger?: boolean;
  /** 함께 할지 고르는 칸(예: 들인 기기도 해제) */
  check?: { label: string; initial: boolean };
}
export interface AskResult {
  ok: boolean;
  checked: boolean;
}

/** 확인 시트(브라우저 기본 confirm 대신 — 키보드·화면 낭독기·좁은 창에서 같은 모양). [취소] 에 먼저 포커스 */
function ConfirmSheet({ o, onDone }: { o: AskOpts; onDone: (ok: boolean, checked: boolean) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [checked, setChecked] = useState(o.check?.initial ?? false);
  const titleId = useId();
  const bodyId = useId();
  useTrapFocus(ref, () => onDone(false, checked));
  return createPortal(
    <div className="modal-back rm-sheet-back" onMouseDown={(e) => e.target === e.currentTarget && onDone(false, checked)}>
      <div ref={ref} className="modal rm-sheet" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={bodyId}>
        {o.art && <RemoteArt name={o.art} size={120} className="rm-sheet-art" />}
        <h3 id={titleId}>{o.title}</h3>
        <div id={bodyId} className="rm-sheet-body">
          {o.body && <p>{o.body}</p>}
          {o.points && o.points.length > 0 && (
            <ul>
              {o.points.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
        </div>
        {o.check && (
          <label className="check rm-check">
            <input type="checkbox" checked={checked} onChange={(e) => setChecked(e.target.checked)} />
            {o.check.label}
          </label>
        )}
        <div className="rm-actions">
          <button className="btn" data-autofocus onClick={() => onDone(false, checked)}>
            {o.cancel ?? SHEET.cancel}
          </button>
          <button className={`btn primary${o.danger ? " rm-danger" : ""}`} onClick={() => onDone(true, checked)}>
            {o.confirm}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** `[시트, ask]` — 시트를 화면 어딘가에 그리고, `await ask({...})` 로 묻는다 */
export function useConfirm(): [ReactNode, (o: AskOpts) => Promise<AskResult>] {
  const [cur, setCur] = useState<{ o: AskOpts; resolve: (r: AskResult) => void } | null>(null);
  const ask = useCallback((o: AskOpts) => new Promise<AskResult>((resolve) => setCur({ o, resolve })), []);
  const el = cur ? (
    <ConfirmSheet
      o={cur.o}
      onDone={(ok, checked) => {
        cur.resolve({ ok, checked });
        setCur(null);
      }}
    />
  ) : null;
  return [el, ask];
}
