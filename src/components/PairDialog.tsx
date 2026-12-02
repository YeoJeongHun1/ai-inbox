import { useEffect, useId, useRef, useState } from "react";
import { TriangleAlert } from "lucide-react";
import { api, type ClaimView, type DeviceKind, type DeviceLevel, type PairContext } from "../api";
import { ALLOW } from "../remoteText";
import { KIND_LABEL, KindIcon, KindPicker, LEVELS, raiseWarning } from "./DeviceKind";
import { RemoteArt } from "./RemoteArt";
import { useTrapFocus } from "./RemoteSheet";
import { TopLayer } from "./TopLayer";

/** 허용 창이 띄우는 요청 — 새 기기 연결(QR·코드) 또는 QR 기기를 계정 기기로 바꾸기(claim) */
export type PairRequest =
  | { mode: "pair"; name: string; sas: string; ctx: PairContext | null }
  | { mode: "claim"; claim: ClaimView };

function hintLine(device: DeviceKind | null | undefined, server: DeviceKind | null | undefined) {
  const parts: string[] = [];
  if (device && device !== "unknown") parts.push(ALLOW.hintDevice(KIND_LABEL[device]));
  if (server && server !== "unknown") parts.push(ALLOW.hintServer(KIND_LABEL[server]));
  return parts.join(" · ");
}

/**
 * PC 허용 창 — 이 PC 에서 허용해야만 연결된다(2분 안에).
 * 종류는 **사람이 고른다**(기기·서버가 알린 값으로 미리 고르지 않는다 — 고르기 전에는 [허용] 비활성), 단계는 기본 "보기만".
 * 이름은 Rust 가 표준화한 값만 온다. Esc = 거절(안전한 쪽).
 */
export function PairDialog({ req, onDone, toast }: { req: PairRequest; onDone: () => void; toast: (m: string) => void }) {
  const claim = req.mode === "claim" ? req.claim : null;
  const name = req.mode === "pair" ? req.name : req.claim.name;
  const ctx = req.mode === "pair" ? req.ctx : null;
  const [kind, setKind] = useState<DeviceKind | null>(null);
  const [level, setLevel] = useState<DeviceLevel>(claim ? claim.prefill : "view");
  const [left, setLeft] = useState(120 - (claim?.waited_sec ?? 0));
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descId = useId();
  useEffect(() => {
    const t = window.setInterval(() => setLeft((s) => s - 1), 1000);
    return () => window.clearInterval(t);
  }, []);
  useEffect(() => {
    if (left <= 0) onDone();
  }, [left, onDone]);

  const decide = async (approve: boolean) => {
    if (busy) return;
    setBusy(true);
    try {
      if (claim) await api.relayDecideClaim(claim.pid, approve, level, kind);
      else if (req.mode === "pair") await api.relayDecidePair(approve, req.sas, level, kind);
      toast(approve ? ALLOW.allowed(name, !!claim) : ALLOW.denied);
    } catch (e) {
      toast(String(e));
    }
    onDone();
  };
  useTrapFocus(box, () => decide(false));

  const hints = claim ? hintLine(null, claim.kind_hint) : hintLine(ctx?.kind_hint_device, ctx?.kind_hint_server);
  const origin = claim ? "account" : ctx?.origin === "account" ? "account" : "qr";
  const warn = raiseWarning(level);

  // 설정·폰 연결 같은 창이 떠 있어도 그 위에(답이 필요한 창 — TopLayer · .modal-back.urgent)
  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className="modal pair-dialog rm-allow" role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
          <div className="rm-allow-head">
            <div>
              <h3 id={titleId}>{claim ? ALLOW.titleClaim : ALLOW.titlePair}</h3>
              <p className="pair-name">
                <KindIcon kind={kind} size={18} /> <span className="rm-allow-name">{name}</span>
              </p>
              <span className={`rm-origin ${origin}`}>
                {origin === "account" ? ALLOW.originAccount : ALLOW.originQr}
                <span className="rm-origin-note"> — {ALLOW.originNote[origin]}</span>
              </span>
            </div>
            <RemoteArt name="deviceApprovalCompact" size={104} />
          </div>
          <div id={descId}>
            {ctx?.account_match === false && <p className="rm-warn">{ALLOW.accountMismatch}</p>}
            {ctx?.name_altered && <p className="rm-warn">{ALLOW.nameAltered}</p>}
            {ctx?.country && <p className="set-note small rm-tight">{ALLOW.country(ctx.country)}</p>}
            {req.mode === "pair" && (
              <>
                <div className="pair-sas">
                  <span className="sas-label">{ALLOW.sas}</span>
                  <span className="sas-code">{req.sas}</span>
                </div>
                <p className="set-note">{ALLOW.sasNote}</p>
              </>
            )}
            {claim && (
              <p className="set-note">
                {ALLOW.claimNote}
                {claim.drops_flags && ` ${ALLOW.claimDrops}`}
              </p>
            )}
          </div>

          <fieldset className="pair-field rm-field">
            <legend className="pair-label">{ALLOW.kind}</legend>
            <div className="rm-kind-row">
              <KindPicker value={kind} onChange={setKind} name="pair-kind" />
              <RemoteArt name="kindConfirm" size={64} className="rm-art-mini" />
            </div>
            <span className="set-note small rm-tight">{hints ? ALLOW.hint(hints) : ALLOW.hintNone}</span>
            <span className="set-note small rm-tight">{ALLOW.kindNote}</span>
          </fieldset>

          <fieldset className="pair-field rm-field">
            <legend className="pair-label">{ALLOW.level}</legend>
            <div className="level-pick" role="radiogroup" aria-label={ALLOW.level}>
              {LEVELS.map((l) => (
                <label key={l.value} className={`level-opt${level === l.value ? " on" : ""}`} title={l.note}>
                  <input type="radio" name="pair-level" checked={level === l.value} onChange={() => setLevel(l.value)} />
                  {l.label}
                </label>
              ))}
            </div>
            {!claim && <span className="set-note small rm-tight">{ALLOW.levelNote}</span>}
            {warn && <span className="rm-warn">{warn}</span>}
          </fieldset>

          <p className="rm-danger-note">
            <TriangleAlert size={14} aria-hidden />
            <span>{ALLOW.danger}</span>
          </p>

          <div className="rm-actions rm-actions-start">
            <button className="btn primary" disabled={!kind || busy} title={kind ? undefined : ALLOW.pickFirst} onClick={() => decide(true)}>
              {ALLOW.allow}
            </button>
            <button className="btn" disabled={busy} onClick={() => decide(false)}>
              {ALLOW.deny}
            </button>
            <span className="set-note small rm-tight" aria-live="off">
              {ALLOW.autoDeny(Math.max(left, 0))}
            </span>
          </div>
          {!kind && <p className="sr-only">{ALLOW.pickFirst}</p>}
        </div>
      </div>
    </TopLayer>
  );
}
