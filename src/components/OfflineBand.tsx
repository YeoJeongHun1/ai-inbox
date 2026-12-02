import { useEffect, useState } from "react";
import { api } from "../api";
import { OFFLINE_BAND, OFFLINE_BAND_DETAIL } from "../offline";

let asked: Promise<boolean> | null = null;

/** 오프라인 스위치가 켜져 있나 — 앱이 켤 때 고정이라 한 번만 묻는다. 묻지 못하면 꺼짐으로 본다(막는 일은 Rust 진입점이 한다) */
export function offlineMode(): Promise<boolean> {
  asked ??= api.netOffline().catch(() => false);
  return asked;
}

/** 화면용 — 묻는 중이면 `null` */
export function useOffline(): boolean | null {
  const [v, setV] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    offlineMode().then((x) => live && setV(x));
    return () => {
      live = false;
    };
  }, []);
  return v;
}

/** 오프라인 스위치 안내 띠 — 켜져 있을 때만 */
export function OfflineBand({ offline }: { offline: boolean | null }) {
  if (offline !== true) return null;
  return (
    <p className="offline-band" role="status">
      <strong>{OFFLINE_BAND}</strong> — {OFFLINE_BAND_DETAIL}
    </p>
  );
}
