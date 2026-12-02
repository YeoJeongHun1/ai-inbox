import { useEffect, useState } from "react";
import { TriangleAlert } from "lucide-react";
import type { AutoStatus } from "../api";
import { AUTO_TEXT, barLine } from "../imageAuto";
import { TopLayer } from "./TopLayer";

/** 띠 본문(서버 렌더 시험이 그대로 그린다) */
export function ImageAutoBarView({ status, now, onOff, onOpen }: { status: AutoStatus | null; now: number; onOff: () => void; onOpen: () => void }) {
  if (!status?.on) return null;
  return (
    <div className={status.paused ? "auto-bar paused" : "auto-bar"} role="status">
      <TriangleAlert size={15} aria-hidden />
      <span className="auto-bar-text">{barLine(status, now)}</span>
      <button className="btn" onClick={onOpen}>
        {AUTO_TEXT.open}
      </button>
      <button className="btn danger" onClick={onOff}>
        {AUTO_TEXT.disable}
      </button>
    </div>
  );
}

/**
 * 이미지 항상 허용이 켜져 있거나 멈춘 동안 메인 창 맨 위에 늘 보이는 띠 — 모든 앱 안 창 위(TopLayer).
 * [끄기]는 확인 없이 바로 끈다(안전한 쪽). [자동 처리 보기]는 설정 › 이미지 위임의 최근 자동 처리 목록으로.
 */
export function ImageAutoBar(p: { status: AutoStatus | null; onOff: () => void; onOpen: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!p.status?.on) return;
    const t = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(t);
  }, [p.status?.on]);
  if (!p.status?.on) return null;
  return (
    <TopLayer>
      <ImageAutoBarView {...p} now={now} />
    </TopLayer>
  );
}
