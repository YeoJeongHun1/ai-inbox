import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { LoaderCircle } from "lucide-react";
import { api, type LoginState } from "../api";
import { LOGIN, LOGIN_OUT, LOGIN_STORE, loginErrorText, planLabel } from "../loginText";
import { localWhen, mmss } from "../remoteText";
import { EmbedGateNote, EmbedRow } from "./EmbedButton";
import { RemoteArt, type ArtName } from "./RemoteArt";
import { useConfirm } from "./RemoteSheet";

function artOf(s: LoginState): ArtName {
  switch (s.state) {
    case "signed_in":
      return "accountLink";
    case "signed_out":
      return s.reason === "reused" ? "securityAlert" : s.reason === "revoked" || s.reason === "expired" ? "accountUnlinked" : "desktopSignin";
    case "unavailable":
      return "waitingApproval";
    case "error":
      return "connectFailed";
    default:
      return "desktopSignin";
  }
}

/**
 * 설정 → 계정 → 코노티 로그인(0.13.0 · 선택). 상태는 Rust(`account_login`)가 정하고 이벤트 `login-state` 로 알린다 — 문구는 `loginText.ts` 한 곳.
 * PC 연결(설정 → 계정 → 코노티 계정, AI 작업 원격)과 **별개**다: 로그인하지 않아도 그쪽은 그대로 동작한다.
 */
export function LoginSection({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useState<LoginState | null>(null);
  const [fail, setFail] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(Date.now());
  const [sheet, ask] = useConfirm();

  const load = useCallback(() => {
    api
      .loginState()
      .then((s) => {
        setSt(s);
        setFail(null);
      })
      .catch((e) => setFail(String(e)));
  }, []);

  useEffect(() => {
    load();
    const un = listen<LoginState>("login-state", (e) => {
      if (e.payload) setSt(e.payload);
    });
    return () => {
      un.then((f) => f()).catch(() => {}); // 리스너 풀기 실패는 무시 — 등록이 실패했으면 풀 것도 없고, 창이 닫히는 중이면 함께 사라진다
    };
  }, [load]);

  const waiting = st?.state === "signing_in" && !st.silent;
  useEffect(() => {
    if (!waiting) return;
    setNow(Date.now());
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [waiting]);

  if (!st) return fail ? <p className="set-err">{fail}</p> : null;

  const run = async (f: () => Promise<LoginState>) => {
    setBusy(true);
    try {
      setSt(await f());
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };
  const logout = async () => {
    const r = await ask({ title: LOGIN.logoutTitle, body: LOGIN.logoutBody, art: "accountUnlinked", confirm: LOGIN.logout, danger: true });
    if (r.ok) await run(api.logout);
  };

  const startBtn = (label: string) => (
    <button className="btn primary" disabled={busy} onClick={() => run(api.loginStart)}>
      {label}
    </button>
  );
  const guide = (
    <>
      <p className="set-note small rm-tight">{LOGIN.googleOnly}</p>
      <p className="set-note small rm-tight">{LOGIN.vsLink}</p>
    </>
  );

  let body;
  if (st.state === "signing_in" && st.silent) {
    body = (
      <p className="rm-busy" role="status">
        <LoaderCircle size={15} className="spin" aria-hidden />
        {LOGIN.restoring}
      </p>
    );
  } else if (st.state === "signing_in") {
    const left = st.until_ms != null ? Math.max(0, Math.floor((st.until_ms - now) / 1000)) : null;
    body = (
      <div role="status">
        <strong className="rm-busy">
          <LoaderCircle size={15} className="spin" aria-hidden />
          {LOGIN.signingTitle}
        </strong>
        <p>{LOGIN.signingBody}</p>
        {left != null && <p className="rm-left">{LOGIN.signingLeft(mmss(left))}</p>}
        <div className="rm-actions rm-actions-start">
          <button className="btn" onClick={() => run(api.loginCancel)}>
            {LOGIN.cancel}
          </button>
        </div>
      </div>
    );
  } else if (st.state === "signed_in") {
    body = (
      <>
        <dl className="kv rm-kv">
          <dt>{LOGIN.rowAccount}</dt>
          <dd className="ok">
            {st.account.name || st.account.email ? (
              <>
                {st.account.name && <span className="login-name">{st.account.name}</span>}
                {st.account.email && <span className="login-email">{st.account.email}</span>}
              </>
            ) : (
              LOGIN.signedIn
            )}
          </dd>
          <dt>{LOGIN.rowPlan}</dt>
          <dd>
            {planLabel(st.plan)}
            <span className="set-note small rm-tight rm-block">{LOGIN.planNote}</span>
          </dd>
          <dt>{LOGIN.rowStore}</dt>
          <dd data-set-id="login-store">
            {LOGIN_STORE[st.store_location]}
            {st.store_location === "file" && <span className="set-note small rm-tight rm-block">{LOGIN.fileNote}</span>}
          </dd>
          <dt>{LOGIN.rowSession}</dt>
          <dd>{st.offline ? <span className="rm-warn-inline">{LOGIN.sessionOffline}</span> : st.expires ? LOGIN.sessionLine(localWhen(st.expires)) : "—"}</dd>
        </dl>
        {st.store_location === "memory" && <p className="rm-warn">{LOGIN.memoryWarn}</p>}
        {st.refresh_stuck && (
          <p className="rm-warn" role="status">
            {LOGIN.stuckWarn}
          </p>
        )}
        {st.link_mismatch && (
          <p className="rm-warn" role="status">
            {LOGIN.linkMismatch}
          </p>
        )}
        <div className="rm-actions rm-actions-start" data-set-id="login-logout">
          <button className="btn" disabled={busy} onClick={() => run(api.loginRefreshNow)}>
            {LOGIN.refreshNow}
          </button>
          <button className="btn" disabled={busy} onClick={logout}>
            {LOGIN.logout}
          </button>
        </div>
        <p className="set-note small rm-tight">{LOGIN.vsLink}</p>
        <EmbedRow toast={toast} />
      </>
    );
  } else if (st.state === "unavailable") {
    body = (
      <>
        <p className="rm-warn-strong">{LOGIN.unavailableTitle}</p>
        <p>{LOGIN.unavailableBody}</p>
        <div className="rm-actions rm-actions-start">{startBtn(LOGIN.tryAgain)}</div>
        {guide}
        <EmbedGateNote login={st} />
      </>
    );
  } else {
    const notice = st.state === "signed_out" && st.reason ? LOGIN_OUT[st.reason] : null;
    const err = st.state === "error" ? loginErrorText(st.code) : null;
    // 로그아웃 뒤 저장 값을 지우지 못함 — 다시 로그인이 아니라 지우기(서버 폐기 포함)를 다시 한다
    const delFail = st.state === "error" && st.code === "STORE_DELETE";
    body = (
      <>
        {err && (
          <p className="rm-warn" role="alert">
            {err}
          </p>
        )}
        {notice && (
          <p className={st.state === "signed_out" && (st.reason === "reused" || st.reason === "revoked") ? "rm-warn" : "set-note"} role="status">
            {notice}
          </p>
        )}
        <p>{LOGIN.intro}</p>
        <div className="rm-actions rm-actions-start" data-set-id="login-start">
          {delFail ? (
            <button className="btn primary" disabled={busy} onClick={() => run(api.logout)}>
              {LOGIN.tryAgain}
            </button>
          ) : (
            startBtn(err || (st.state === "signed_out" && st.reason && st.reason !== "logged_out") ? LOGIN.retry : LOGIN.start)
          )}
        </div>
        {guide}
        <EmbedGateNote login={st} />
      </>
    );
  }

  return (
    <section className="set rm-account login-account">
      <h3>{LOGIN.title}</h3>
      <div className="rm-state" data-set-id="login-status">
        <RemoteArt name={artOf(st)} size={120} />
        <div className="rm-state-text">{body}</div>
      </div>
      {sheet}
    </section>
  );
}
