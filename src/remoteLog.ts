/**
 * 계정·원격 보안 알림 기록(이 PC 에서 본 것만, 최근 30건) — 설정 → 계정 → 코노티 계정의 "보안 알림".
 *
 * - 받는 것: `remote-security`(Rust `remote_text::security` 의 제목·본문 — 정해진 종류만) · `relay-device-hold` ·
 *   `relay-device-added` · `relay-remote-admin`(이름은 Rust 가 표준화한 값, 문구는 `remoteText.ts`).
 * - 서버가 보낸 임의 글·주소는 받지도 그리지도 않는다(종류 화이트리스트 밖이면 버린다). 링크 없음 — 글로만 그린다.
 * - 저장은 이 창의 저장소(기기마다) — 못 쓰면 메모리에만 두고 동작은 그대로.
 */
import { ALERTS } from "./remoteText";

export interface AlertItem {
  id: string;
  at: string;
  kind: string;
  title: string;
  body: string;
  read: boolean;
}

const KEY = "ai-inbox.remote-alerts";
const MAX = 30;
/** Rust 가 보내는 보안 알림 종류(remote_text.rs `security`) */
export const SECURITY_KINDS = ["env_removed", "env_suspended", "env_reactivated", "cred_reused", "taken", "clock", "inactive"] as const;

let mem: AlertItem[] | null = null;
const subs = new Set<() => void>();

function load(): AlertItem[] {
  if (mem) return mem;
  try {
    const raw = localStorage.getItem(KEY);
    const v = raw ? (JSON.parse(raw) as unknown) : [];
    mem = Array.isArray(v)
      ? v
          .filter((x): x is AlertItem => !!x && typeof x === "object" && typeof (x as AlertItem).title === "string" && typeof (x as AlertItem).at === "string")
          .slice(0, MAX)
      : [];
  } catch {
    mem = [];
  }
  return mem;
}

function save(list: AlertItem[]) {
  mem = list.slice(0, MAX);
  try {
    localStorage.setItem(KEY, JSON.stringify(mem));
  } catch {
    /* 저장소를 못 쓰면 이번 실행 동안만 */
  }
  subs.forEach((f) => f());
}

export function alerts(): AlertItem[] {
  return load();
}

export function subscribeAlerts(f: () => void): () => void {
  subs.add(f);
  return () => subs.delete(f);
}

export function markAllRead() {
  save(load().map((a) => ({ ...a, read: true })));
}

export function clearAlerts() {
  save([]);
}

function add(kind: string, title: string, body: string) {
  const list = load();
  // 같은 알림이 1분 안에 되풀이되면 하나로(서버가 같은 신호를 다시 보낼 때)
  const now = Date.now();
  if (list[0] && list[0].kind === kind && list[0].body === body && now - new Date(list[0].at).getTime() < 60_000) return;
  save([{ id: `${now}-${Math.random().toString(36).slice(2, 8)}`, at: new Date(now).toISOString(), kind, title, body, read: false }, ...list]);
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

/** 이벤트 하나를 기록으로 — 모르는 이벤트·종류는 버린다 */
export function recordEvent(event: string, p: Record<string, unknown>) {
  switch (event) {
    case "remote-security": {
      const kind = str(p.kind);
      if (!(SECURITY_KINDS as readonly string[]).includes(kind)) return;
      add(kind, str(p.title), str(p.body));
      return;
    }
    case "relay-device-hold": {
      const [t, b] = ALERTS.deviceHold(str(p.name));
      add("device_hold", t, b);
      return;
    }
    case "relay-device-added": {
      const [t, b] = ALERTS.deviceAdded(str(p.name), str(p.by));
      add("device_added", t, b);
      return;
    }
    case "relay-remote-admin": {
      const op = ALERTS.op[str(p.op)] ?? ALERTS.opOther;
      const [t, b] = ALERTS.remoteAdmin(str(p.by), op, str(p.target) || null);
      add("remote_admin", t, b);
      return;
    }
  }
}
