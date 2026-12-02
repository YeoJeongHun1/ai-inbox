import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { LoaderCircle, ShieldAlert } from "lucide-react";
import { api, type RemoteStatus } from "../api";
import { fullTime } from "../format";
import { keepIfSame } from "../same";
import { alerts, clearAlerts, markAllRead, subscribeAlerts, type AlertItem } from "../remoteLog";
import { ACCOUNT, ACCOUNT_ERR_HINT, ALERTS, LIMIT, localWhen, mmss, REPLACE, roughLeft } from "../remoteText";
import { RemoteArt, type ArtName } from "./RemoteArt";
import { useConfirm } from "./RemoteSheet";
import { quiet } from "../quiet";

const LINK_SEC = 300;
/** 계정 연결을 못 쓰게 된 단계(다시 연결이 답) */
const GONE = ["none", "removed", "reused", "invalid", "broken"];

/** 403 env_limit 의 세부 — **숫자와 "pro" 여부만** 읽는다(서버가 준 이름 목록은 그리지 않는다) */
function limitOf(err: RemoteStatus["last_error"]) {
  if (!err || err.code.toUpperCase() !== "ENV_LIMIT") return null;
  const d = (err.details && typeof err.details === "object" ? err.details : {}) as Record<string, unknown>;
  const num = (v: unknown) => (typeof v === "number" && Number.isInteger(v) && v >= 0 && v < 1000 ? v : null);
  return { limit: num(d.limit), active: num(d.active), free: d.upgrade_to === "pro" };
}

function artOf(s: RemoteStatus): ArtName {
  switch (s.phase) {
    case "none":
      return "desktopSignin";
    case "suspended":
      return "envSuspended";
    case "grace":
      return "envKeepChoose";
    case "reused":
      return "keyChanged";
    case "taken":
      return "securityAlert";
    case "removed":
    case "invalid":
    case "broken":
    case "inactive":
      return "accountUnlinked";
    default:
      return "accountLink";
  }
}

/**
 * 설정 → 계정 → 코노티 계정(설계 §11-5·§11-7-5). 문구: 상태 한 줄·오류는 Rust(`remote_text.rs`), 나머지는 `remoteText.ts`.
 * 이 PC 는 사용자 로그인 토큰이 없다 — 계정 쪽에서 해야 하는 일(이름 바꾸기·다른 컴퓨터 고르기·Pro 구독)은 앱·웹으로 보낸다.
 */
export function AccountSection({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useState<RemoteStatus | null>(null);
  const [relayOn, setRelayOn] = useState(true);
  const [fail, setFail] = useState<string | null>(null);
  const [linking, setLinking] = useState(false);
  const [startedAt, setStartedAt] = useState<number | null>(null);
  const [now, setNow] = useState(Date.now());
  const [hideErr, setHideErr] = useState(false);
  const [proNote, setProNote] = useState(false);
  const [busy, setBusy] = useState(false);
  const [sheet, ask] = useConfirm();

  const load = useCallback(() => {
    api
      .remoteAccountStatus()
      .then((s) => {
        // 4초 폴링 — 그대로면 상태를 바꾸지 않는다(다시 그리지 않게)
        setSt(keepIfSame(s));
        setFail(null);
        // 폰 연결이 꺼져 있으면 계정 기기도 못 들어온다 — 계정에 연결된 때만 확인(안내 한 줄용)
        if (s.linked)
          api
            .relayStatus()
            .then((r) => setRelayOn(r.enabled))
            .catch(quiet("폰 연결 켜짐 여부"));
      })
      .catch((e) => setFail(String(e)));
  }, []);

  useEffect(() => {
    load();
    const t = window.setInterval(load, 4000);
    const uns = [
      listen<{ text?: string }>("remote-account", (e) => {
        if (e.payload?.text) toast(e.payload.text);
        load();
      }),
      listen("remote-notice", load),
      listen("remote-security", load),
    ];
    return () => {
      window.clearInterval(t);
      uns.forEach((u) => u.then((f) => f()).catch(() => {})); // 리스너 풀기 실패는 무시 — 등록이 실패했으면 풀 것도 없고, 창이 닫히는 중이면 함께 사라진다
    };
  }, [load, toast]);

  const isLinking = linking || !!st?.linking;
  useEffect(() => {
    if (!isLinking) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [isLinking]);

  if (!st) return fail ? <p className="set-err">{fail}</p> : null;

  const start = async () => {
    // 이 빌드가 지금 서버에 계정 연결을 못 하면 단추가 막혀 있다(Rust 도 서버를 부르기 전에 LINK_SOON 으로 끝낸다) — 기다림 화면으로 가지 않는다
    if (!st.can_link) return;
    setLinking(true);
    setStartedAt(Date.now());
    setNow(Date.now());
    setHideErr(false);
    setProNote(false);
    try {
      setSt(await api.remoteLinkStart());
    } catch (e) {
      // 실패 문구는 Rust 가 정한 사용자 문장(코드는 상태의 last_error 에 남는다)
      toast(String(e));
    } finally {
      setLinking(false);
      setStartedAt(null);
      load();
    }
  };
  const cancel = () => api.remoteLinkCancel().catch((e) => toast(String(e)));
  const action = async (id: "keep" | "choose") => {
    setBusy(true);
    try {
      const r = await api.remoteNoticeAction(id);
      toast(r.text || (r.open_url ? ACCOUNT.openedBrowser : ""));
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
      load();
    }
  };
  const unlink = async () => {
    const r = await ask({ title: ACCOUNT.unlinkTitle, body: ACCOUNT.unlinkBody, art: "accountUnlinked", confirm: ACCOUNT.unlink, danger: true });
    if (!r.ok) return;
    setBusy(true);
    try {
      // 끊기(forget)·다른 인스턴스의 끊기를 받아들이기(adopt_disk)는 Rust 가 지난 오류(ALREADY_LINKED 등)를 지운다 — 여기서 따로 숨기지 않는다
      // (숨기면 끊은 뒤에 새로 난 오류까지 다음 [연결] 전까지 안 보였다)
      toast(await api.remoteUnlink());
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
      load();
    }
  };
  const replace = async () => {
    const r = await ask({ title: REPLACE.title, body: REPLACE.body, points: REPLACE.points, art: "envReplace", confirm: REPLACE.go });
    if (r.ok) start();
  };

  const lim = limitOf(st.last_error);
  const gone = !st.linked && GONE.includes(st.phase);
  // 이 PC 에 계정 연결 정보가 남아 있다(다른 서버의 것 · 읽지 못한 파일 포함) — 새 연결은 ALREADY_LINKED·FILE_READ 로 거절되니 [연결 끊기]가 유일한 길
  const hasAccount = st.linked || st.phase === "other_server" || st.phase === "unreadable";
  // 지난 오류는 Rust 가 지운다(끊기·서버 해제·다른 인스턴스의 끊기를 받아들일 때). 그래서 여기 보이는 ALREADY_LINKED 는 늘 지금의 것이고,
  // 디스크에만 연결 정보가 남은 경우(gone 단계)에는 오류 상자의 [연결 끊기]가 유일한 길이다 — 숨기지 않는다(막다른 길이 됐다)
  const err = !isLinking && !hideErr && st.last_error && st.last_error.code.toUpperCase() !== "CANCELLED" ? st.last_error : null;
  const graceUntil = st.notice?.kind === "grace" ? st.notice.grace_until ?? null : null;
  const graceMs = graceUntil ? new Date(graceUntil).getTime() - Date.now() : null;
  const inGrace = st.phase === "grace" || (graceMs != null && graceMs > 0);
  const errCode = err ? err.code.toUpperCase() : null;
  const errHint = errCode ? ACCOUNT_ERR_HINT[errCode] : undefined;
  const linkLeft = startedAt ? LINK_SEC - Math.floor((now - startedAt) / 1000) : null;

  return (
    <section className="set rm-account">
      <h3>{ACCOUNT.title}</h3>

      {isLinking ? (
        <div className="rm-state" data-set-id="account-link" role="status">
          <RemoteArt name="desktopSignin" size={120} />
          <div className="rm-state-text">
            <strong className="rm-busy">
              <LoaderCircle size={15} className="spin" aria-hidden />
              {ACCOUNT.linkingTitle}
            </strong>
            <p>{ACCOUNT.linkingBody}</p>
            {linkLeft != null && <p className="rm-left">{ACCOUNT.linkingLeft(mmss(linkLeft))}</p>}
            <div className="rm-actions rm-actions-start">
              <button className="btn" onClick={cancel}>
                {ACCOUNT.cancel}
              </button>
            </div>
          </div>
        </div>
      ) : gone ? (
        <LinkStart st={st} busy={busy} onStart={start} onReplace={replace} />
      ) : (
        <div className="rm-state" data-set-id="account-status">
          <RemoteArt name={artOf(st)} size={120} />
          <div className="rm-state-text">
            <dl className="kv rm-kv">
              <dt>{ACCOUNT.rowState}</dt>
              <dd className={st.phase === "bound" ? "ok" : undefined}>{st.text}</dd>
              <dt>{ACCOUNT.rowName}</dt>
              <dd>
                {st.name}
                <span className="set-note small rm-tight rm-block">{ACCOUNT.nameNote}</span>
              </dd>
              {lim && lim.limit != null && lim.active != null && (
                <>
                  <dt>{ACCOUNT.rowCount}</dt>
                  <dd>{ACCOUNT.countLine(lim.active, lim.limit)}</dd>
                </>
              )}
            </dl>
            {st.phase === "suspended" && (
              <div className="rm-band" role="status">
                <strong>{ACCOUNT.suspendedTitle}</strong>
                <span>{ACCOUNT.suspendedBody}</span>
                <div className="rm-actions rm-actions-start">
                  <button className="btn primary" disabled={busy} onClick={() => action("keep")}>
                    {ACCOUNT.keep}
                  </button>
                  <button className="btn" disabled={busy} onClick={() => action("choose")}>
                    {ACCOUNT.choose}
                  </button>
                </div>
              </div>
            )}
            {inGrace && st.phase !== "suspended" && (
              <div className="rm-band" role="status">
                <strong>{ACCOUNT.graceTitle}</strong>
                <span>{graceUntil && graceMs != null && graceMs > 0 ? ACCOUNT.graceBody(localWhen(graceUntil), roughLeft(graceMs)) : ACCOUNT.graceBodyNoTime}</span>
                <div className="rm-actions rm-actions-start">
                  <button className="btn primary" disabled={busy} onClick={() => action("keep")}>
                    {ACCOUNT.keep}
                  </button>
                  <button className="btn" disabled={busy} onClick={() => action("choose")}>
                    {ACCOUNT.choose}
                  </button>
                </div>
              </div>
            )}
            <AccountNotes st={st} relayOn={relayOn} />
            <div className="rm-actions rm-actions-start" data-set-id="account-unlink">
              {st.linked && (
                <button className="btn" disabled={busy} onClick={() => action("choose")}>
                  {st.phase === "taken" ? ACCOUNT.openList : ACCOUNT.rename}
                </button>
              )}
              {hasAccount ? (
                <button className="btn" disabled={busy} onClick={unlink}>
                  {ACCOUNT.unlink}
                </button>
              ) : (
                <button className="btn primary" disabled={busy || !st.can_link} aria-describedby={st.can_link ? undefined : SOON_ID} onClick={start}>
                  {ACCOUNT.restart}
                </button>
              )}
            </div>
          </div>
        </div>
      )}

      {err &&
        (lim ? (
          <div className="rm-limit" data-set-id="account-limit" role="alert">
            <RemoteArt name="envLimitReached" size={120} />
            <div className="rm-state-text">
              <strong>
                {lim.limit == null ? LIMIT.anyTitle : lim.free ? LIMIT.freeTitle(lim.limit) : LIMIT.proTitle(lim.limit)}
                {lim.limit != null && lim.active != null && <span className="rm-count"> {LIMIT.count(lim.active, lim.limit)}</span>}
              </strong>
              <p>{LIMIT.body}</p>
              <div className="rm-actions rm-actions-start">
                {lim.free ? (
                  <button className="btn primary" aria-expanded={proNote} onClick={() => setProNote((v) => !v)}>
                    {LIMIT.pro}
                  </button>
                ) : (
                  <button className="btn" disabled={busy} onClick={() => action("choose")}>
                    {LIMIT.removeOther}
                  </button>
                )}
                <button className="btn" onClick={replace}>
                  {LIMIT.replace}
                </button>
                <button className="btn" onClick={() => setHideErr(true)}>
                  {ACCOUNT.dismiss}
                </button>
              </div>
              {proNote && <p className="set-note small rm-tight">{LIMIT.proNote}</p>}
            </div>
          </div>
        ) : (
          <div className="rm-err" role="alert">
            <span>{err.text}</span>
            {errHint && <span className="rm-sub rm-err-hint">{errHint}</span>}
            <span className="rm-sub">{ACCOUNT.errCode(err.code)}</span>
            {/* 위 상태 칸에 [연결 끊기]가 없을 때(연결 정보가 디스크에만 있는 등)만 여기에 — 계정 전환은 끊은 뒤에만 */}
            {errCode === "ALREADY_LINKED" && !hasAccount && (
              <button className="btn small" disabled={busy} onClick={unlink}>
                {ACCOUNT.unlink}
              </button>
            )}
            <button className="btn small" onClick={() => setHideErr(true)}>
              {ACCOUNT.dismiss}
            </button>
          </div>
        ))}

      <AlertList />
      {sheet}
    </section>
  );
}

/** 계정 연결을 아직 못 할 때의 안내 문단(막힌 단추가 이 글을 가리킨다 — aria-describedby) */
const SOON_ID = "account-link-soon";

/**
 * 연결 시작 칸(연결 안 됨 · 다시 연결이 답인 단계). 이 빌드가 지금 서버에 계정 연결을 못 하면(`can_link` 거짓 — 운영 서버 준비 전)
 * 단추를 막고 안내만 보인다 — 누르면 브라우저가 열리고 5분 기다리다 끝나는 막다른 길을 만들지 않는다. QR 연결은 위 폰 연결 칸에서 그대로.
 */
export function LinkStart({ st, busy, onStart, onReplace }: { st: RemoteStatus; busy: boolean; onStart: () => void; onReplace: () => void }) {
  const soon = !st.can_link;
  return (
    <div className="rm-state" data-set-id="account-link">
      <RemoteArt name={artOf(st)} size={120} />
      <div className="rm-state-text">
        {st.phase !== "none" ? (
          <p className="rm-warn-strong">{st.text}</p>
        ) : soon ? null : (
          <>
            <p>{ACCOUNT.intro}</p>
            <p className="set-note small rm-tight">{ACCOUNT.ways}</p>
          </>
        )}
        {soon && <p id={SOON_ID}>{ACCOUNT.soon}</p>}
        <div className="rm-actions rm-actions-start">
          <button className="btn primary" disabled={busy || soon} aria-describedby={soon ? SOON_ID : undefined} onClick={onStart}>
            {st.phase === "none" ? ACCOUNT.start : ACCOUNT.restart}
          </button>
        </div>
        {st.phase === "none" && !soon && (
          <button className="link rm-link" data-set-id="account-replace" onClick={onReplace}>
            {ACCOUNT.reinstall}
          </button>
        )}
      </div>
    </div>
  );
}

/**
 * 상태 칸의 안내 줄. 다른 서버의 연결 정보가 남은 설치본(`other_server`)은 그 정보를 쓰지 않는다 — 이 서버에 계정 연결이 아직 없으면
 * "끊고 이 서버로 다시 연결하라" 대신 남은 정보는 쓰지 않는다는 것과 곧 지원 안내를 보인다([연결 끊기]는 그대로 — 이 PC 의 파일만 지운다).
 */
export function AccountNotes({ st, relayOn }: { st: RemoteStatus; relayOn: boolean }) {
  return (
    <>
      {st.linked && !relayOn && <p className="rm-warn">{ACCOUNT.relayOff}</p>}
      {st.linked && !st.keys_pinned && <p className="rm-warn">{ACCOUNT.keysMissing}</p>}
      {st.clock_offset_s != null && Math.abs(st.clock_offset_s) > 3600 && <p className="rm-warn">{ACCOUNT.clockWarn}</p>}
      {st.phase === "other_server" && <p className="rm-warn">{st.can_link ? ACCOUNT.otherServer : ACCOUNT.otherServerKept}</p>}
      {!st.can_link && !st.linked && <p id={SOON_ID}>{ACCOUNT.soon}</p>}
    </>
  );
}

const SHOW = 5;

/** 보안 알림 기록(최근 것부터) — 글로만 그린다(링크·서버 글 없음) */
function AlertList() {
  const list = useSyncExternalStore(subscribeAlerts, alerts);
  const [all, setAll] = useState(false);
  const unread = list.filter((a) => !a.read).length;
  const shown = all ? list : list.slice(0, SHOW);
  return (
    <div className="rm-alerts" data-set-id="account-alerts">
      <div className="rm-alerts-head">
        <h4>
          <ShieldAlert size={14} aria-hidden /> {ALERTS.title}
          {unread > 0 && <span className="rm-unread">{ALERTS.unread(unread)}</span>}
        </h4>
        {unread > 0 && (
          <button className="btn small" onClick={markAllRead}>
            {ALERTS.markRead}
          </button>
        )}
        {list.length > 0 && unread === 0 && (
          <button className="btn small" onClick={clearAlerts}>
            {ALERTS.clear}
          </button>
        )}
      </div>
      {list.length === 0 ? (
        <p className="set-note small rm-tight">{ALERTS.empty}</p>
      ) : (
        <ul className="rm-alert-list">
          {shown.map((a: AlertItem) => (
            <li key={a.id} className={a.read ? undefined : "unread"}>
              <span className="rm-alert-dot" aria-hidden>
                {a.read ? "" : "●"}
              </span>
              <span className="rm-alert-main">
                <strong>
                  {!a.read && <span className="sr-only">{ALERTS.unreadMark}</span>}
                  {a.title}
                </strong>
                <span>{a.body}</span>
              </span>
              <time className="rm-sub" dateTime={a.at}>
                {fullTime(a.at).slice(5, 16)}
              </time>
            </li>
          ))}
        </ul>
      )}
      {list.length > SHOW && (
        <button className="link rm-link" aria-expanded={all} onClick={() => setAll((v) => !v)}>
          {all ? ALERTS.less : ALERTS.more(list.length - SHOW)}
        </button>
      )}
      <p className="set-note small rm-tight">{ALERTS.note}</p>
    </div>
  );
}
