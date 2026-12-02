import { useCallback, useEffect, useId, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type RemoteNotice } from "../api";
import { recordEvent, SECURITY_KINDS } from "../remoteLog";
import { NOTICE, roughLeft } from "../remoteText";
import { RemoteArt, type ArtName } from "./RemoteArt";
import { useTrapFocus } from "./RemoteSheet";
import { TopLayer } from "./TopLayer";
import { quiet } from "../quiet";

/** 앱 안 팝업 한 건 — 제목·본문·단추 이름은 모두 Rust(relay/remote_text.rs)가 정한 값 */
interface Item extends RemoteNotice {
  /** notice(요금제) · security(보안) · enroll(폰이 보낸 계정 등록 요청) */
  src: "notice" | "security" | "enroll";
}

const PLAN_KINDS = ["grace", "grace_ended", "reactivated"];
/** 한 번만 보이는 요금제 알림(`grace_ended`·`reactivated`)을 이 창에서 띄운 id — 앱 시작 때 상태로 다시 띄우지 않게 */
const SHOWN_KEY = "ai-inbox.remote-notice-shown";
/** 유예 팝업을 [나중에]로 닫은 뒤 창이 다시 보일 때 다시 띄우기까지(Rust 의 중계 재접속 기준과 같은 10분) */
const GRACE_REPEAT_MS = 10 * 60 * 1000;

function shownIds(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(SHOWN_KEY) ?? "[]") as unknown;
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}
function rememberShown(id: string) {
  try {
    const l = shownIds().filter((x) => x !== id);
    localStorage.setItem(SHOWN_KEY, JSON.stringify([...l, id].slice(-20)));
  } catch {
    /* 저장소를 못 쓰면 Rust 쪽 기억(remote.notice_seen)만 남는다 */
  }
}

function artOf(n: Item): ArtName {
  if (n.src === "enroll") return "accountLink";
  switch (n.kind) {
    case "grace":
    case "grace_ended":
      return "envKeepChoose";
    case "reactivated":
    case "env_reactivated":
      return "accountLink";
    case "env_suspended":
      return "envSuspended";
    case "env_removed":
    case "inactive":
      return "accountUnlinked";
    case "cred_reused":
      return "keyChanged";
    default:
      return "securityAlert";
  }
}

const graceActive = (n: RemoteNotice | null | undefined) =>
  !!n && n.kind === "grace" && (!n.grace_until || new Date(n.grace_until).getTime() > Date.now());

/**
 * 코노티 계정 연결의 앱 안 팝업 — 요금제 알림(`remote-notice`)·보안 알림(`remote-security`)·폰이 보낸 계정 등록 요청(`relay-enroll`).
 *
 * 유예(`grace`, 설계 §11-7-3): **접속할 때마다** — 중계에 다시 붙을 때(Rust 가 보냄, [나중에] 뒤 10분 안은 같은 접속) · 앱을 켤 때(상태에
 * 유예 알림이 있으면 바로) · 창이 다시 보일 때([나중에] 뒤 10분이 지났으면). 유예가 하루라 "끝나기 24시간 전"은 시작 때와 같다.
 * 유예가 끝난 직후(`grace_ended`)·다시 켜짐(`reactivated`)은 알림 id 하나에 한 번.
 *
 * 허용 창(PairDialog)이 떠 있는 동안에는 숨겨 두었다가(`hidden`) 그 뒤에 띄운다 — 그동안 온 알림도 잃지 않는다.
 * 보안 알림·원격 기기 알림은 설정 → 계정 → 코노티 계정의 "보안 알림" 기록에도 남긴다(`remoteLog`).
 */
export function RemoteNoticeHost({
  toast,
  hidden = false,
  onOpenChange,
}: {
  toast: (msg: string) => void;
  hidden?: boolean;
  /** 팝업이 화면에 떠 있는지 — App 의 가림 판정(attention.ts)에 쓴다 */
  onOpenChange?: (open: boolean) => void;
}) {
  const [queue, setQueue] = useState<Item[]>([]);
  const [busy, setBusy] = useState(false);
  const graceRef = useRef<{ notice: RemoteNotice; closedAt: number } | null>(null);
  const showing = queue.length > 0 && !hidden;
  useEffect(() => {
    onOpenChange?.(showing);
  }, [showing, onOpenChange]);

  const push = useCallback((n: Item) => {
    if (!n || !n.title || !Array.isArray(n.actions)) return;
    if (n.src === "notice" && !PLAN_KINDS.includes(n.kind)) return;
    if (n.src === "security" && !(SECURITY_KINDS as readonly string[]).includes(n.kind)) return;
    if (n.src === "notice" && n.id && n.kind !== "grace") rememberShown(n.id);
    if (n.kind === "grace") graceRef.current = { notice: n, closedAt: graceRef.current?.closedAt ?? 0 };
    // 같은 알림은 하나만(앞의 것을 새 내용으로 바꾼다 — 남은 시간이 갱신되게)
    setQueue((q) => {
      const i = q.findIndex((x) => x.src === n.src && x.kind === n.kind);
      if (i < 0) return [...q, n];
      const c = q.slice();
      c[i] = n;
      return c;
    });
  }, []);

  // 이벤트 — 보안·원격 기기 알림은 기록에도 남긴다(허용 창이 떠 있어도 잃지 않게 이 컴포넌트는 늘 붙어 있다)
  useEffect(() => {
    const uns = [
      listen<RemoteNotice>("remote-notice", (e) => push({ ...e.payload, src: "notice" })),
      listen<RemoteNotice>("remote-security", (e) => {
        recordEvent("remote-security", e.payload as unknown as Record<string, unknown>);
        push({ ...e.payload, src: "security" });
      }),
      listen<RemoteNotice>("relay-enroll", (e) => push({ ...e.payload, kind: "enroll", src: "enroll" })),
      ...(["relay-device-hold", "relay-device-added", "relay-remote-admin"] as const).map((ev) =>
        listen<Record<string, unknown>>(ev, (e) => recordEvent(ev, e.payload ?? {})),
      ),
    ];
    return () => uns.forEach((u) => u.then((f) => f()).catch(() => {})); // 리스너 풀기 실패는 무시 — 등록이 실패했으면 풀 것도 없고, 창이 닫히는 중이면 함께 사라진다
  }, [push]);

  // 앱을 켤 때 — 연결 스레드가 화면보다 먼저 알렸을 수 있다(그때 놓친 것을 상태로 다시 본다)
  useEffect(() => {
    api
      .remoteAccountStatus()
      .then((s) => {
        const n = s?.notice;
        if (!n) return;
        if (graceActive(n)) push({ ...n, src: "notice" });
        else if (n.kind !== "grace" && n.id && !shownIds().includes(n.id)) push({ ...n, src: "notice" });
      })
      .catch(quiet("계정 알림"));
  }, [push]);

  // 창이 다시 보일 때(최소화·트레이에서 돌아옴) — 유예 중이고 [나중에] 뒤 10분이 지났으면 다시
  useEffect(() => {
    const onVis = () => {
      const g = graceRef.current;
      if (document.visibilityState !== "visible" || !g || !graceActive(g.notice)) return;
      if (Date.now() - g.closedAt < GRACE_REPEAT_MS) return;
      push({ ...g.notice, src: "notice" });
    };
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
  }, [push]);

  const cur = queue[0];
  if (!cur || hidden) return null;

  const act = async (id: string) => {
    setBusy(true);
    try {
      if (id === "enroll_yes" || id === "enroll_no") {
        toast(await api.remoteEnrollDecide(id === "enroll_yes"));
      } else {
        const r = await api.remoteNoticeAction(id);
        if (r.text) toast(r.text);
        else if (r.open_url) toast(NOTICE.openedBrowser);
        // 이 컴퓨터를 남기기로 정했으면 창이 다시 보일 때마다 띄우지는 않는다(중계 재접속 때의 알림은 Rust 규칙 그대로)
        if (id === "keep" && r.ok) graceRef.current = null;
      }
    } catch (e) {
      toast(String(e));
    } finally {
      if (cur.kind === "grace" && graceRef.current) graceRef.current.closedAt = Date.now();
      setBusy(false);
      setQueue((q) => q.slice(1));
    }
  };

  return <NoticeModal key={`${cur.src}-${cur.kind}`} n={cur} busy={busy} act={act} />;
}

export function NoticeModal({ n, busy, act }: { n: Item; busy: boolean; act: (id: string) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const bodyId = useId();
  const [, tick] = useState(0);
  useEffect(() => {
    if (!n.grace_until) return;
    const t = window.setInterval(() => tick((x) => x + 1), 30_000);
    return () => window.clearInterval(t);
  }, [n.grace_until]);
  // Esc = [나중에]/[닫기](있을 때만) — 등록 요청처럼 답이 필요한 창은 Esc 로 닫지 않는다
  const later = n.actions.find(([id]) => id === "later");
  useTrapFocus(box, later && !busy ? () => act("later") : undefined);
  const left = n.grace_until ? new Date(n.grace_until).getTime() - Date.now() : null;
  // 처음 포커스는 상태를 바꾸지 않는 단추에(엔터 한 번으로 남기기·등록이 되지 않게)
  const safe = n.actions.find(([id]) => id === "later" || id === "enroll_no")?.[0] ?? n.actions[n.actions.length - 1]?.[0];

  // 설정·폰 연결 같은 창이 떠 있어도 그 위에(답이 필요한 창 — 등록 확인은 Esc 로도 닫히지 않는다)
  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className="modal pair-dialog rm-notice" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={bodyId}>
          <RemoteArt name={artOf(n)} size={136} className="rm-notice-art" />
          <h3 id={titleId}>{n.title}</h3>
          <p id={bodyId} className="set-note">
            {n.body}
          </p>
          {n.kind === "grace" && left != null && left > 0 && <p className="rm-left">{NOTICE.graceLeft(roughLeft(left))}</p>}
          <div className="rm-actions rm-actions-start">
            {n.actions.map(([id, label], i) => (
              <button key={id} className={i === 0 ? "btn primary" : "btn"} data-autofocus={id === safe ? true : undefined} disabled={busy} onClick={() => act(id)}>
                {label}
              </button>
            ))}
          </div>
        </div>
      </div>
    </TopLayer>
  );
}
