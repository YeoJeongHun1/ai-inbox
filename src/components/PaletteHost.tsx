import { useEffect, useMemo, useState } from "react";
import { api, type SessionItem } from "../api";
import { kbd } from "../keys";
import type { PaletteItem } from "../palette";
import { commandItems, sessionItems, settingItems, type PaletteCommandId } from "../paletteItems";
import { quiet } from "../quiet";
import { SETTINGS_ENTRIES, catLabel, type SettingsCat } from "../settingsIndex";
import { visibleOrder } from "../shortcuts";
import { CommandPalette } from "./CommandPalette";

/**
 * 명령 팔레트를 띄우는 자리 — 항목(명령·세션·설정)을 만들고, 고른 항목을 App 이 준 동작으로 넘긴다.
 * 세션은 사이드바 차례(`visibleOrder`), 설정 항목은 `SETTINGS_ENTRIES`(읽기만) — 고르면 설정 창이 그 자리로 연다(`initialJump`).
 */
export function PaletteHost({
  sessions,
  selected,
  commands,
  onSelect,
  onSetting,
  onBody,
  onClose,
}: {
  sessions: SessionItem[];
  selected: string | null;
  commands: Record<PaletteCommandId, () => void>;
  onSelect: (id: string) => void;
  onSetting: (id: string, cat: SettingsCat) => void;
  onBody: (q: string) => void;
  onClose: () => void;
}) {
  // 직접 연결 기능이 있는 빌드에서만 보이는 설정 항목이 있다(설정 창과 같은 판정)
  const [p2p, setP2p] = useState(false);
  useEffect(() => {
    api
      .relayStatus()
      .then((s) => setP2p(!!s.remote?.p2p_build))
      .catch(quiet("팔레트 — 직접 연결 빌드 여부"));
  }, []);
  // 열 때 한 번 만든다(열린 동안 목록이 바뀌어도 줄이 움직이지 않게)
  const [snap] = useState(() => ({ sessions, selected }));
  const items = useMemo<PaletteItem[]>(() => {
    const byId = new Map(snap.sessions.map((s) => [s.id, s]));
    const ordered = visibleOrder(snap.sessions).map((id) => byId.get(id)!).filter(Boolean);
    const cur = snap.selected ? byId.get(snap.selected) ?? null : null;
    return [...commandItems(cur, kbd), ...sessionItems(ordered), ...settingItems(SETTINGS_ENTRIES, (c) => catLabel(c as SettingsCat), { p2p }, kbd)];
  }, [snap, p2p]);

  const run = (it: PaletteItem) => {
    if (it.kind === "command") commands[it.key.slice(2) as PaletteCommandId]?.();
    else if (it.kind === "session") onSelect(it.key.slice(2));
    else if (it.kind === "setting") {
      const e = SETTINGS_ENTRIES.find((x) => x.id === it.key.slice(4));
      if (e) onSetting(e.id, e.cat);
    } else if (it.kind === "body" && it.arg) onBody(it.arg);
  };
  return <CommandPalette items={items} onRun={run} onClose={onClose} />;
}
