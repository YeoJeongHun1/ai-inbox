import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Megaphone } from "lucide-react";
import { api, type EmbedState, type LoginState } from "../api";
import { EMBED, embedGate, embedStatusText } from "../loginText";
import { quiet } from "../quiet";

/**
 * 코노티 창(웹뷰 셸, 0.13.0) — 코노티 웹 앱을 로그인한 채로 별도 창에서 연다. 상태는 Rust(`embed`)가 정하고 이벤트 `embed-state` 로 알린다.
 * 문구는 `loginText.ts` 의 `EMBED` 한 곳. 로그인한 상태에서만 켜진다(`embedGate`). 이 플랫폼에서 쓸 수 없으면(상태 `unavailable` —
 * 지금은 macOS 만) 단추는 늘 꺼지고 `EMBED.platformSoon` 만 보인다.
 */
function useEmbedState(): [EmbedState | null, (s: EmbedState) => void] {
  const [st, setSt] = useState<EmbedState | null>(null);
  useEffect(() => {
    api
      .embedState()
      .then(setSt)
      .catch(quiet("코노티 창 상태"));
    const un = listen<EmbedState>("embed-state", (e) => {
      if (e.payload) setSt(e.payload);
    });
    return () => {
      un.then((f) => f()).catch(() => {}); // 리스너 풀기 실패는 무시 — 등록이 실패했으면 풀 것도 없고, 창이 닫히는 중이면 함께 사라진다
    };
  }, []);
  return [st, setSt];
}

function useLoginState(): LoginState | null {
  const [st, setSt] = useState<LoginState | null>(null);
  useEffect(() => {
    api
      .loginState()
      .then(setSt)
      .catch(quiet("로그인 상태"));
    const un = listen<LoginState>("login-state", (e) => {
      if (e.payload) setSt(e.payload);
    });
    return () => {
      un.then((f) => f()).catch(() => {}); // 리스너 풀기 실패는 무시 — 등록이 실패했으면 풀 것도 없고, 창이 닫히는 중이면 함께 사라진다
    };
  }, []);
  return st;
}

function useOpen(setSt: (s: EmbedState) => void, toast: (m: string) => void) {
  const [busy, setBusy] = useState(false);
  const run = useCallback(
    async (f: () => Promise<EmbedState>) => {
      setBusy(true);
      try {
        setSt(await f());
      } catch (e) {
        toast(String(e));
      } finally {
        setBusy(false);
      }
    },
    [setSt, toast],
  );
  return { busy, open: () => run(api.embedOpen), close: () => run(api.embedClose) };
}

/** 설정 → 계정 → 코노티 로그인(로그인된 상태) 안의 코노티 창 줄 */
export function EmbedRow({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useEmbedState();
  const { busy, open, close } = useOpen(setSt, toast);
  const off = st?.state === "unavailable";
  const opening = busy || st?.state === "opening";
  const line = embedStatusText(st);
  const warn = st?.state === "error";
  return (
    <div className="embed-row" data-set-id="login-embed">
      <p className="set-note small rm-tight">{EMBED.intro}</p>
      {line && (
        <p className={warn ? "rm-warn" : "set-note"} role="status">
          {line}
        </p>
      )}
      <div className="rm-actions rm-actions-start">
        <button className="btn primary" disabled={off || opening} onClick={open}>
          {opening ? EMBED.opening : EMBED.open}
        </button>
        {(st?.state === "open" || st?.state === "ended") && (
          <button className="btn" disabled={opening} onClick={close}>
            {EMBED.close}
          </button>
        )}
      </div>
      {!off && <p className="set-note small rm-tight">{EMBED.boundary}</p>}
    </div>
  );
}

/** 로그인하지 않은·준비 안 된 상태에서 설정에 보이는 안내 한 줄(이 플랫폼에서 쓸 수 없으면 그 안내가 먼저) */
export function EmbedGateNote({ login }: { login: LoginState }) {
  const [st] = useEmbedState();
  const g = embedGate(login, st);
  return g.note ? <p className="set-note small rm-tight">{g.note}</p> : null;
}

/**
 * 메인 화면(사이드바 아래)의 작은 진입점 — 로그인했을 때만 켜지고, 꺼졌을 때는 마우스를 올리면 안내 한 줄만 보인다.
 * 폰 앱의 기능은 코노티 창(웹)이 제공하므로 여기는 여는 단추 하나뿐이다.
 */
export function EmbedFootButton({ toast }: { toast: (m: string) => void }) {
  const login = useLoginState();
  const [st, setSt] = useEmbedState();
  const { busy, open } = useOpen(setSt, toast);
  const gate = embedGate(login, st);
  const live = st?.state === "open";
  const opening = busy || st?.state === "opening";
  const hint = gate.enabled ? (st?.state === "error" ? embedStatusText(st) ?? EMBED.openTitle : EMBED.openTitle) : gate.note ?? EMBED.open;
  return (
    <span className="embed-foot" title={hint}>
      <button
        className={`icon-btn ${live ? "on" : ""}`}
        aria-label={EMBED.open}
        disabled={!gate.enabled || opening}
        onClick={open}
        data-testid="embed-open"
      >
        <Megaphone size={16} />
      </button>
    </span>
  );
}
