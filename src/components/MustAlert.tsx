import type { MustItem } from "../api";
import { ALERT } from "../attention";
import { MustMark } from "./MustAnswer";
import { TopLayer } from "./TopLayer";

interface Props {
  /** 띠에 올릴 항목(오래 기다린 것 먼저) — `attention.alertItems` */
  items: Pick<MustItem, "key" | "session_name">[];
  /** [보기] — 가린 창을 닫고 첫 항목의 답하기 칸으로 */
  onOpen: () => void;
  /** [나중에] — 지금 올린 항목은 다시 띄우지 않는다(새로 온 것만 다시) */
  onLater: () => void;
}

/** 띠 본문(서버 렌더 시험이 그대로 그린다) */
export function MustAlertView({ items, onOpen, onLater }: Props) {
  const first = items[0];
  if (!first) return null;
  return (
    <div className="must-alert" role="alert">
      <MustMark size="sm" />
      <span className="must-alert-text">{ALERT.line(first, items.length)}</span>
      <button className="btn primary" onClick={onOpen}>
        {ALERT.open}
      </button>
      <button className="btn" onClick={onLater}>
        {ALERT.later}
      </button>
    </div>
  );
}

/**
 * 앱 안 창(설정·폰 연결 등)이 메인 화면을 가린 동안 새로 들어온 "반드시 답해야 할" 요청의 띠 — 모든 창 위 맨 윗줄.
 * 카드·목록 표시는 창 아래에 깔려 보이지 않고, 앱을 보고 있으면 macOS 는 앱 알림 배너를 띄우지 않는다 — 그래서 여기서 알린다.
 */
export function MustAlert(p: Props) {
  if (!p.items.length) return null;
  return (
    <TopLayer>
      <MustAlertView {...p} />
    </TopLayer>
  );
}
