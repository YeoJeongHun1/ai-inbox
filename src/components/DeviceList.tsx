import { useEffect, useId, useState } from "react";
import { Info, Server, Unplug, Wifi, Zap } from "lucide-react";
import { api, type DeviceKind, type DeviceLevel, type PathInfo, type RelayDevice, type RelayStatus } from "../api";
import { fullTime } from "../format";
import { sameJson } from "../same";
import { DEVICE, PATH } from "../remoteText";
import { KIND_LABEL, KindIcon, KindPicker, LEVEL_LABEL, LEVELS, levelAbove, raiseWarning } from "./DeviceKind";
import { RemoteArt } from "./RemoteArt";
import { useConfirm, type AskOpts } from "./RemoteSheet";
import { quiet } from "../quiet";

type Switches = RelayStatus["remote"];
type Live = "direct" | "lan" | "relay";

const short = (iso: string | null | undefined) => (iso ? fullTime(iso).slice(5, 16) : "");

function seenText(d: RelayDevice) {
  return d.last_seen ? DEVICE.seen(short(d.last_seen)) : DEVICE.joined(short(d.created_at));
}

/** 계정 기기는 서버를 거칠 때 글만 오간다(설계 §8 — QR 기기는 그대로 첨부도 된다) */
const textOnly = (d: RelayDevice) => d.origin === "account";

/** 서버 경유인 이유 한 줄(위에서부터 먼저 걸리는 것) — 판정은 Rust `p2p_enabled`, 여기는 안내만 */
function relayReason(sw: Switches): { text: string; network: boolean } {
  if (!sw.p2p_build) return { text: PATH.reason.noBuild, network: false };
  if (!sw.p2p) return { text: PATH.reason.pcOff, network: false };
  if (!sw.env_bound) return { text: PATH.reason.notBound, network: false };
  if (!sw.p2p_server) return { text: PATH.reason.server, network: false };
  return { text: PATH.reason.network, network: true };
}

function pathLabel(p: string | null | undefined, d: RelayDevice): string {
  switch (p) {
    case "direct":
      return PATH.direct;
    case "lan":
      return PATH.lan;
    case "relay":
      return textOnly(d) ? PATH.relayText : PATH.relay;
    default:
      return PATH.offline;
  }
}

/** 경로 배지 — 색이 아니라 아이콘·글자·테두리 모양(서버 경유는 점선)으로 구분한다 */
export function PathBadge({ d, live, info }: { d: RelayDevice; live: Live | null; info: PathInfo | undefined }) {
  if (!live) {
    const last = info?.last_path && info.last_path !== "offline" ? info.last_path : d.path;
    const title = last ? PATH.lastSeen(pathLabel(last, d), short(info?.since ?? d.last_seen)) : PATH.noHistory;
    return (
      <span className="rm-path" data-path="offline" title={title}>
        <Unplug size={12} aria-hidden />
        {PATH.offline}
        <span className="sr-only"> · {title}</span>
      </span>
    );
  }
  const Icon = live === "direct" ? Zap : live === "lan" ? Wifi : Server;
  const kind = live === "relay" ? (textOnly(d) ? "relay-text" : "relay") : live;
  return (
    <span className="rm-path" data-path={kind} title={info?.since ? DEVICE.since(short(info.since)) : undefined}>
      <Icon size={12} aria-hidden />
      {pathLabel(live, d)}
    </span>
  );
}

/** 기기별 경로 기록을 주기적으로 읽는다(연결 스레드 메모리 — 앱이 켜진 동안) */
function usePaths(): Map<string, PathInfo> {
  const [map, setMap] = useState<Map<string, PathInfo>>(new Map());
  useEffect(() => {
    let alive = true;
    // 3초 폴링 — 받은 목록이 앞과 같으면 지도를 새로 만들지 않는다(다시 그리지 않게)
    let last: PathInfo[] | null = null;
    const load = () =>
      api
        .relayPaths()
        .then((l) => {
          const list = l ?? [];
          if (!alive || (last && sameJson(last, list))) return;
          last = list;
          setMap(new Map(list.map((p) => [p.pid, p])));
        })
        .catch(quiet("기기 경로 기록"));
    load();
    const t = window.setInterval(load, 3000);
    return () => {
      alive = false;
      window.clearInterval(t);
    };
  }, []);
  return map;
}

/** 연결된 기기 목록(PC 앞 사람의 관리 화면) — 권한 올리기는 여기서만 된다 */
export function DeviceList({
  devices,
  remote,
  reload,
  toast,
}: {
  devices: RelayDevice[];
  remote: Switches;
  reload: () => void;
  toast: (m: string) => void;
}) {
  const paths = usePaths();
  const [sheet, ask] = useConfirm();
  const widened = devices.some((d) => d.approve_widened);
  return (
    <>
      {widened && (
        <div className="set-banner rm-widen" role="status">
          <strong>{DEVICE.widenTitle}</strong>
          <p className="small">{DEVICE.widenBody}</p>
          <button
            className="btn small"
            onClick={() =>
              api
                .relayAckApproveWiden()
                .then(reload)
                .catch((e) => toast(String(e)))
            }
          >
            {DEVICE.widenAck}
          </button>
        </div>
      )}
      <ul className="devices rm-devices">
        {devices.map((d) => (
          <DeviceRow key={d.pid} d={d} info={paths.get(d.pid)} remote={remote} reload={reload} toast={toast} ask={ask} />
        ))}
      </ul>
      {sheet}
    </>
  );
}

function DeviceRow({
  d,
  info,
  remote,
  reload,
  toast,
  ask,
}: {
  d: RelayDevice;
  info: PathInfo | undefined;
  remote: Switches;
  reload: () => void;
  toast: (m: string) => void;
  ask: (o: AskOpts) => Promise<{ ok: boolean; checked: boolean }>;
}) {
  // 종류 미확정 기기는 올리기 전에 사람이 종류를 고른다(미리 선택 없음)
  const [kindPick, setKindPick] = useState<DeviceKind | null>(null);
  const [help, setHelp] = useState(false);
  const helpId = useId();
  const run = async (f: () => Promise<unknown>, done?: string) => {
    try {
      await f();
      if (done) toast(done);
    } catch (e) {
      toast(String(e));
    }
    reload();
  };

  // 지금 경로: 경로 기록(3초) → 상태 목록(2초)의 순. 기록에 offline 이면 연결 안 됨
  const live: Live | null = info ? (info.path === "offline" ? null : info.path) : d.live_path;

  const setLevel = async (level: DeviceLevel) => {
    // 올리기 = 꺼져 있던 값을 하나라도 켜는 것(옛 조합 답 0·관리 1 을 보기만으로 바꾸는 것은 내리기)
    const want = { reply: level !== "view", schedule: level === "schedule" || level === "manage", manage: level === "manage" };
    const raising = (want.reply && !d.stored.reply) || (want.schedule && !d.stored.schedule) || (want.manage && !d.stored.manage);
    if (raising && !d.kind_confirmed && !kindPick) {
      toast(DEVICE.pickKindFirst);
      return;
    }
    const warn = levelAbove(level, d.level) ? raiseWarning(level) : null;
    if (warn && !(await ask({ title: DEVICE.raiseTitle(d.name, LEVEL_LABEL[level]), body: warn, confirm: LEVEL_LABEL[level] })).ok) return;
    run(() => api.relaySetDeviceLevel(d.pid, level, d.kind_confirmed ? null : kindPick));
  };

  const toggleApprove = async (on: boolean) => {
    if (on) {
      if (!(await ask({ title: DEVICE.approveTitle(d.name), body: DEVICE.approveBody, confirm: DEVICE.give })).ok) return;
      if (!(await ask({ title: DEVICE.approveAgainTitle, body: DEVICE.approveAgainBody, confirm: DEVICE.give })).ok) return;
    }
    run(() => api.relaySetDeviceApprove(d.pid, on, on), on ? DEVICE.approveGiven : undefined);
  };

  const remove = async () => {
    const r = await ask({
      title: DEVICE.removeTitle(d.name),
      body: DEVICE.removeBody,
      art: "deviceRevoked",
      confirm: DEVICE.remove,
      danger: true,
      // 방법 C 로 들인 기기도 함께(기본 예 — 설계 §5-8 연쇄 해제)
      check: d.children > 0 ? { label: DEVICE.removeChildren(d.children), initial: true } : undefined,
    });
    if (!r.ok) return;
    run(async () => {
      const gone = await api.relayRemoveDevice(d.pid, d.children > 0 ? r.checked : true);
      toast(gone.length > 1 ? DEVICE.removedWith(d.name, gone.length - 1) : DEVICE.removed(d.name));
    });
  };

  const unhold = async () => {
    if ((await ask({ title: DEVICE.unholdTitle, body: DEVICE.unholdBody, art: "deviceOnHold", confirm: DEVICE.unhold })).ok) run(() => api.relayClearHold(d.pid));
  };

  const approveAllowed = d.kind_confirmed && d.level === "manage" && !d.server_hold;
  const effLower = d.eff_level !== d.level && !d.custom;
  const reason = live === "relay" && textOnly(d) ? relayReason(remote) : null;
  const blockedWhat = info?.blocked_m ?? null;

  return (
    <li className={`device rm-device${d.server_hold ? " held" : ""}${d.approve_widened ? " widened" : ""}`}>
      <div className="d-head">
        <span className="d-kind" title={d.kind_confirmed ? KIND_LABEL[d.kind] : DEVICE.kindUnconfirmed}>
          <KindIcon kind={d.kind_confirmed ? d.kind : null} />
        </span>
        <span className="d-name">{d.name}</span>
        <span className={`origin-badge ${d.origin}`}>{d.origin === "account" ? DEVICE.originAccount : DEVICE.originQr}</span>
        <PathBadge d={d} live={live} info={info} />
        <span className="d-time">{seenText(d)}</span>
      </div>

      <div className="rm-meta">
        <span>
          {DEVICE.level} {d.custom ? DEVICE.custom : LEVEL_LABEL[d.level]}
        </span>
        <span>
          {DEVICE.kind} {d.kind_confirmed ? DEVICE.kindConfirmed(KIND_LABEL[d.kind]) : DEVICE.kindUnconfirmed}
        </span>
        {d.can_approve && <span>{DEVICE.approve}</span>}
        {d.approve_widened && <span className="rm-widen-row">{DEVICE.widenRow}</span>}
        {d.expires_days != null && <span>{DEVICE.expires(d.expires_days)}</span>}
      </div>

      {reason && (
        <div className="rm-why">
          <span className="rm-why-line">
            <Info size={13} aria-hidden />
            <span>
              {PATH.reasonLabel}: {reason.text}
            </span>
            <button className="link rm-link" aria-expanded={help} aria-controls={helpId} onClick={() => setHelp((h) => !h)}>
              {help ? PATH.hideWhy : PATH.why}
            </button>
          </span>
          {help && (
            <div id={helpId} className="rm-help">
              <RemoteArt name={reason.network ? "connectFailed" : "relayTextOnly"} size={112} />
              <p>{PATH.helpText}</p>
            </div>
          )}
        </div>
      )}
      {blockedWhat && info && info.blocked_n > 0 && <p className="rm-note">{PATH.blocked(blockedWhat, info.blocked_n, short(info.blocked_at))}</p>}

      {d.server_hold && (
        <div className="rm-alert" role="status">
          <RemoteArt name="deviceOnHold" size={64} />
          <div className="rm-alert-text">
            <strong>{DEVICE.holdTitle}</strong>
            <span>
              {DEVICE.holdReason[d.hold_reason ?? ""] ?? DEVICE.holdReasonOther}
              {d.hold_at ? ` · ${short(d.hold_at)}` : ""}
            </span>
            <span>{DEVICE.holdBody}</span>
          </div>
          <div className="rm-alert-actions">
            <button className="btn small" onClick={unhold}>
              {DEVICE.unhold}
            </button>
          </div>
        </div>
      )}
      {d.reply_requested_at && (
        <div className="d-alert">
          {DEVICE.replyAsk(d.approved_by_name)}
          {/* 올리기라서 종류를 먼저 고른다(아래 종류 고르기) — 고르기 전엔 누를 수 없다 */}
          <button
            className="btn small"
            disabled={!d.kind_confirmed && !kindPick}
            title={!d.kind_confirmed && !kindPick ? DEVICE.pickKindFirst : undefined}
            onClick={() => run(() => api.relayDecideReplyRequest(d.pid, true, d.kind_confirmed ? null : kindPick))}
          >
            {DEVICE.replyAllow}
          </button>
          <button className="btn small" onClick={() => run(() => api.relayDecideReplyRequest(d.pid, false))}>
            {DEVICE.replyIgnore}
          </button>
        </div>
      )}
      {d.approved_by && (
        <p className="set-note small rm-tight">
          {DEVICE.approvedBy(d.approved_by_name)}
          {d.approver_state === "held" && ` · ${DEVICE.approverHeld}`}
          {d.approver_state === "removed" && ` · ${DEVICE.approverRemoved}`}
        </p>
      )}

      <div className="d-controls">
        {!d.kind_confirmed && (
          <span className="d-kindpick">
            <span className="set-note small rm-tight">{DEVICE.kindPick}</span>
            <KindPicker
              value={kindPick}
              name={`kind-${d.pid}`}
              onChange={(k) => {
                setKindPick(k);
                run(() => api.relayConfirmKind(d.pid, k));
              }}
            />
            {d.kind_hint && d.kind_hint !== "unknown" && <span className="set-note small rm-tight">{DEVICE.kindHint(KIND_LABEL[d.kind_hint])}</span>}
          </span>
        )}
        <label className="check inline">
          {DEVICE.level}
          <select value={d.custom ? "custom" : d.level} onChange={(e) => e.target.value !== "custom" && setLevel(e.target.value as DeviceLevel)}>
            {d.custom && <option value="custom">{DEVICE.customOld}</option>}
            {LEVELS.map((l) => (
              <option key={l.value} value={l.value}>
                {l.label}
              </option>
            ))}
          </select>
        </label>
        {effLower && <span className="set-note small rm-tight">{DEVICE.effLower(LEVEL_LABEL[d.eff_level])}</span>}
        <label className="check inline" title={approveAllowed ? DEVICE.approveTip : DEVICE.approveNeeds}>
          <input type="checkbox" checked={d.can_approve} disabled={!d.can_approve && !approveAllowed} onChange={(e) => toggleApprove(e.target.checked)} />
          {DEVICE.approve}
        </label>
        {d.origin === "account" && (
          <label className="check inline" title={DEVICE.bypassTip}>
            <input
              type="checkbox"
              checked={d.bypass_direct}
              disabled={!d.kind_confirmed}
              onChange={async (e) => {
                const on = e.target.checked;
                if (on && !(await ask({ title: DEVICE.bypassTitle, body: DEVICE.bypassBody, confirm: DEVICE.bypassOn })).ok) return;
                run(() => api.relaySetDeviceBypass(d.pid, on));
              }}
            />
            {DEVICE.bypass}
          </label>
        )}
        <button className="btn" onClick={remove}>
          {DEVICE.remove}
        </button>
      </div>
    </li>
  );
}
