import { useEffect, useRef, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { Copy, Timer } from "lucide-react";
import { api, type RelayOffer, type RelayStatus } from "../api";
import { tryCopy } from "../clipboard";
import { mmss, PAIR } from "../remoteText";
import { KindIcon } from "./DeviceKind";
import { RemoteArt } from "./RemoteArt";
import { quiet } from "../quiet";

const OFFER_SEC = 300;

/**
 * 새 기기 연결(이 PC 앞에서 연다) — 방법 A(QR 찍기) · 방법 B(12자 코드 입력, 계정에 연결한 PC 만) 가 같은 제안이고 5분·한 번만 쓴다.
 * 방법 C(기기 관리 권한 기기가 원격으로 들이기)는 여기서 여는 게 아니라, 들어오기를 기다리는 제안(PC 전체 3개)을 보이고 거둘 수 있게만 한다.
 * 어느 방법이든 들어오는 기기는 이 PC 허용 창(PairDialog — 종류를 사람이 고름·기본 보기만)을 거친다(방법 C 는 보기만으로 자동).
 */
export function PairPanel({
  st,
  offer,
  setOffer,
  reload,
  toast,
}: {
  st: RelayStatus;
  offer: RelayOffer | null;
  setOffer: (o: RelayOffer | null) => void;
  reload: () => void;
  toast: (m: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  // 지금 보이는 제안의 끝 시각 — 상태를 새로 읽을 때마다 Rust 의 남은 초로 맞춘다
  const [deadline, setDeadline] = useState<number | null>(null);
  const [now, setNow] = useState(Date.now());
  // 닫지 않았는데 제안이 사라졌으면(시간 지남·쓰임) 그 사실을 보인다
  const [gone, setGone] = useState<null | "expired" | "used">(null);
  const lastUri = useRef<string | null>(null);
  const warned = useRef(false);
  const [announce, setAnnounce] = useState("");

  useEffect(() => {
    if (offer) {
      if (lastUri.current !== offer.uri) warned.current = false;
      lastUri.current = offer.uri;
      setDeadline(Date.now() + offer.expires_in * 1000);
      setGone(null);
    } else if (lastUri.current) {
      setGone(deadline != null && Date.now() >= deadline - 1500 ? "expired" : "used");
      lastUri.current = null;
    }
    // deadline 은 제안이 사라질 때 "시간 지남/쓰임"을 가르는 데만 쓴다(바뀔 때마다 다시 돌 필요 없음)
  }, [offer?.uri, offer?.expires_in, offer == null]);

  useEffect(() => {
    if (!offer) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [offer]);

  const left = offer && deadline ? Math.max(0, Math.round((deadline - now) / 1000)) : 0;
  useEffect(() => {
    if (offer && left > 0 && left <= 60 && !warned.current) {
      warned.current = true;
      setAnnounce(PAIR.oneMinute);
    }
  }, [offer, left]);

  const make = async () => {
    setBusy(true);
    setErr(null);
    try {
      setOffer(await api.relayNewOffer());
      reload();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };
  const close = async () => {
    await api.relayCancelOffer().catch(quiet("연결 QR 거두기"));
    lastUri.current = null;
    setGone(null);
    setOffer(null);
  };
  const copy = async (text: string, done: string) => {
    if (await tryCopy(text, writeText)) toast(done);
    else toast(PAIR.copyFail);
  };

  const attempts = st.offer?.attempts ?? offer?.attempts ?? 0;
  const pct = offer ? Math.min(100, Math.max(0, (left / OFFER_SEC) * 100)) : 0;

  return (
    <div className="rm-pair">
      <div className="set-row">
        <button className="btn primary" disabled={busy} onClick={make}>
          {st.devices.length ? PAIR.openMore : PAIR.openFirst}
        </button>
      </div>
      <p className="sr-only" aria-live="polite">
        {announce}
      </p>

      {!offer && gone && (
        <div className="rm-pair-gone" role="status">
          <span>{gone === "expired" ? PAIR.expired : PAIR.used}</span>
          <button className="btn small" disabled={busy} onClick={make}>
            {PAIR.regenerate}
          </button>
          <button className="btn small" onClick={() => setGone(null)}>
            {PAIR.close}
          </button>
        </div>
      )}

      {offer && (
        <div className="pair-box rm-pair-box">
          <div className="rm-pair-qr">
            <div className="qr" dangerouslySetInnerHTML={{ __html: offer.svg }} />
            <div className="rm-timer" title={PAIR.timerLabel}>
              <Timer size={13} aria-hidden />
              <span>{PAIR.left(mmss(left))}</span>
            </div>
            <div className="rm-bar" role="progressbar" aria-label={PAIR.timerLabel} aria-valuemin={0} aria-valuemax={OFFER_SEC} aria-valuenow={left} aria-valuetext={mmss(left)}>
              <span style={{ width: `${pct}%` }} />
            </div>
          </div>
          <div className="pair-side rm-pair-side">
            <section className="rm-method">
              <RemoteArt name="approveQrScan" size={72} className="rm-art-mini" />
              <div>
                <h4>{PAIR.methodA}</h4>
                <p>{PAIR.methodAText}</p>
              </div>
            </section>
            {offer.code && (
              <section className="rm-method">
                <RemoteArt name="approveCodeEntry" size={72} className="rm-art-mini" />
                <div>
                  <h4>{PAIR.methodB}</h4>
                  <p>{PAIR.methodBText}</p>
                  <div className="rm-code" aria-label={`${PAIR.codeLabel} ${offer.code.split("").join(" ")}`}>
                    <code>{offer.code}</code>
                    <button className="icon-btn" title={PAIR.copyCode} aria-label={PAIR.copyCode} onClick={() => copy(offer.code!, PAIR.codeCopied)}>
                      <Copy size={15} />
                    </button>
                  </div>
                  <p className="set-note small rm-tight">{PAIR.codeWarn}</p>
                </div>
              </section>
            )}
            <p className="set-note small rm-tight">{PAIR.paste}</p>
            <div className="copy-line">
              <code>{offer.uri}</code>
              <button className="icon-btn" title={PAIR.copyUri} aria-label={PAIR.copyUri} onClick={() => copy(offer.uri, PAIR.copied)}>
                <Copy size={15} />
              </button>
            </div>
            <p className="set-note small rm-tight">{PAIR.after}</p>
            {attempts > 0 && <p className="rm-warn">{PAIR.attempts(attempts)}</p>}
            {st.windows_blocked && <p className="rm-warn">{PAIR.blocked}</p>}
            <div className="rm-actions rm-actions-start">
              <button className="btn" disabled={busy} onClick={make}>
                {PAIR.regenerate}
              </button>
              <button className="btn" onClick={close}>
                {PAIR.close}
              </button>
            </div>
          </div>
        </div>
      )}
      {err && <p className="set-err">{err}</p>}

      {st.account_env && <RemoteApprove st={st} toast={toast} reload={reload} />}
    </div>
  );
}

/** 방법 C — 기기 관리 권한 기기가 들이는 중인 새 기기(PC 전체 3개, 120초). 이 PC 는 거둘 수만 있다 */
function RemoteApprove({ st, toast, reload }: { st: RelayStatus; toast: (m: string) => void; reload: () => void }) {
  const on = st.remote.link;
  const list = st.bound ?? [];
  return (
    <div className="rm-remote" data-set-id="phone-pair-remote">
      <div className="rm-remote-head">
        <RemoteArt name={on ? "approveByPhone" : "allowlistOnly"} size={88} className="rm-art-mini" />
        <div>
          <h4>{PAIR.remoteTitle}</h4>
          <p className="set-note small rm-tight">{on ? PAIR.remoteOn : PAIR.remoteOff}</p>
        </div>
      </div>
      {on && (
        <div className="rm-waiting">
          <p className="rm-waiting-head">
            {list.length > 0 && <RemoteArt name="waitingApproval" size={64} className="rm-art-mini" />}
            <span>{list.length ? PAIR.waiting(list.length) : PAIR.waitingNone}</span>
          </p>
          {list.length > 0 && (
            <ul className="rm-waiting-list">
              {list.map((b) => (
                <li key={b.id}>
                  <KindIcon kind={b.kind_hint} />
                  <span className="d-name">{b.name}</span>
                  <span className="rm-sub">{PAIR.waitingBy(b.by_name)}</span>
                  {b.want_reply && <span className="d-tag">{PAIR.waitingReply}</span>}
                  <span className="rm-sub">{PAIR.left(mmss(b.expires_in))}</span>
                  <button
                    className="btn small"
                    onClick={async () => {
                      try {
                        await api.relayCancelBound(b.id);
                        toast(PAIR.waitingCancelled);
                      } catch (e) {
                        toast(String(e));
                      }
                      reload();
                    }}
                  >
                    {PAIR.waitingCancel}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
