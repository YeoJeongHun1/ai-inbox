// 이미지 위임 "항상 허용" — 화면 규칙(띠 한 줄 · 남은 시간 · 확인 문구 대조 · [켜기] 조건). 켜기 창은 components/ImageAutoDialog.tsx,
// 메인 창 위 띠는 components/ImageAutoBar.tsx, 설정 영역은 Settings.tsx 의 ImageSection. 판단·검사의 정본은 Rust `image_auto`.
import type { AutoStatus, ImageJob, Limits } from "./api";
import { limitsLoose, limitsOf, looseTail } from "./loose";

export const AUTO_TEXT = {
  section: "항상 허용",
  intro:
    "요청마다 허용 창을 누르지 않고, 미리 정한 범위·기간·상한 안의 이미지 요청을 바로 Codex 로 처리합니다. 켜기 전에 경고를 읽고 확인 문구를 직접 입력해야 하며, 이 PC 의 Conoti AI 화면에서만 켤 수 있습니다(폰·세션·도구로는 켤 수 없음). 켜 둔 상태는 데이터 폴더에 서명해 저장되어 앱을 다시 켜도 이어집니다.",
  off: "꺼짐",
  enable: "항상 허용 켜기…",
  reEnable: "다시 켜기…",
  disable: "끄기",
  needFeature: "이미지 위임을 먼저 켜야 합니다",
  dialogTitle: "이미지 항상 허용 켜기",
  scope: "범위",
  scopeSession: "이 세션만",
  scopeAll: "모든 세션",
  pickSession: "세션",
  pickPlaceholder: "세션을 고르세요",
  noSessions: "고를 수 있는 Claude Code 세션이 없습니다",
  live: "열림",
  span: "유효 기간",
  cap: "자동 처리 하루 상한",
  warnTitle: "켜기 전에 꼭 읽으세요",
  typeLabel: (phrase: string) => `이해했으면 아래 칸에 「${phrase}」를 그대로 입력하세요(붙여넣기는 받지 않습니다)`,
  confirm: "항상 허용 켜기",
  cancel: "취소",
  enabled: "항상 허용을 켰습니다 — 앱을 다시 켜도 이어지며, 메인 창 위 띠나 메뉴 막대에서 언제든 끌 수 있습니다",
  disabled: "항상 허용을 껐습니다 — 새 요청은 다시 허용 창으로 갑니다",
  recent: "최근 자동 처리(24시간)",
  recentEmpty: "항상 허용으로 처리한 요청이 없습니다",
  reveal: "결과 폴더 열기",
  open: "자동 처리 보기",
  autoNote: "항상 허용",
  capNone: "무제한",
  rate: "과속 방지",
  rateOff: "과속 방지 끄기 — 짧은 시간에 요청이 몰려도 멈추지 않음",
  rateOffOn: "과속 방지 꺼짐",
  /** 과속 방지를 끄면 켜기 창에 눈에 띄게 */
  rateWarn: "루프에 빠지면 구독 사용량이 빠르게 소모될 수 있습니다",
  /** 무기한·무제한을 고르면 켜기 창에, 설정에는 늘 */
  looseNote: "무기한·무제한은 [끄기]를 누를 때까지 고른 범위의 요청을 모두 자동 허용합니다 — 앱을 다시 켜도 이어집니다(따로 고르지 않은 검사·상한은 그대로).",
} as const;

export const SPAN_LABEL: Record<string, string> = { "1h": "1시간", "8h": "8시간", today: "오늘 하루(자정까지)", forever: "무기한([끄기]를 누를 때까지)" };

/** 켜기 창의 상한 고르기 값 — 숫자 또는 무제한 */
export type CapPick = number | "none";

/** 상한 글 — "15" · "무제한" */
export function capText(cap: number | null): string {
  return cap == null ? AUTO_TEXT.capNone : String(cap);
}

/** 남은 기간 — 무기한이면 "무기한", 아니면 "42분 남음" */
export function periodText(untilMs: number | null, now: number): string {
  return untilMs == null ? "무기한" : `${leftText(untilMs - now)} 남음`;
}

/** 하나라도 풀었나 — 무기한 · 무제한 · 과속 방지 끄기 · 개인정보 검사 끄기 · 확인 안 된 세션 · (작업) 쓰기·Codex 요청 · 제한 풀기(켜기 창의 경고 줄을 보일지) */
export function isLoose(
  o: { span: string; cap: CapPick | number | null; rateOff: boolean; screenOff?: boolean; unverifiedIn?: boolean; writeIn?: boolean; codexIn?: boolean; limits?: Limits },
  task = false,
): boolean {
  return (
    o.span === "forever" || o.cap === "none" || o.cap === null || o.rateOff || !!o.screenOff || !!o.unverifiedIn || !!o.writeIn || !!o.codexIn || limitsLoose(limitsOf(o.limits), task)
  );
}

export const STATE_LABEL: Record<ImageJob["state"], string> = {
  pending: "허용 창",
  approved: "대기",
  running: "만드는 중",
  done: "완료",
  failed: "실패",
  denied: "거부",
  expired: "만료",
};

/** 남은 시간 — "1분 미만" · "42분" · "7시간 5분" */
export function leftText(ms: number): string {
  if (ms < 60_000) return "1분 미만";
  const m = Math.floor(ms / 60_000);
  if (m < 60) return `${m}분`;
  const h = Math.floor(m / 60);
  return m % 60 ? `${h}시간 ${m % 60}분` : `${h}시간`;
}

export function scopeText(s: Pick<AutoStatus, "all" | "session_name">): string {
  return s.all ? "모든 세션" : `${s.session_name} 세션`;
}

/** 메인 창 위 띠 한 줄 — 켜져 있을 때만 */
export function barLine(s: AutoStatus, now: number): string {
  if (!s.on) return "";
  if (s.paused) {
    const why = s.paused === "cap" ? `오늘 자동 상한 ${s.cap}회에 닿음` : `${s.burst_min}분 안 자동 처리가 ${s.burst_n}회를 넘으려 함`;
    return `이미지 항상 허용 멈춤 — ${why} · 새 요청은 허용 창으로`;
  }
  return `이미지 항상 허용 켜짐 — ${scopeText(s)} · ${periodText(s.until_ms, now)} · 오늘 자동 ${s.used_today}/${capText(s.cap)}${s.rate_off ? ` · ${AUTO_TEXT.rateOffOn}` : ""}${looseTail(s, false)}`;
}

/** 설정의 상태 한 줄 */
export function statusLine(s: AutoStatus | null, now: number): string {
  if (!s || !s.on) return AUTO_TEXT.off;
  if (s.paused) return `멈춤 — ${s.pause_text ?? ""}`;
  const left = s.until_ms == null ? "" : ` · ${leftText(s.until_ms - now)} 남음`;
  return `켜짐 — ${scopeText(s)} · ${SPAN_LABEL[s.span] ?? s.span}${left} · 오늘 자동 ${s.used_today}/${capText(s.cap)}${s.rate_off ? ` · ${AUTO_TEXT.rateOffOn}` : ""}${looseTail(s, false)}`;
}

/** 확인 문구 — 앞뒤 공백만 무시(Rust `image_auto::phrase_ok` 와 같은 규칙) */
export function phraseMatches(typed: string, phrase: string): boolean {
  return phrase.length > 0 && typed.trim() === phrase;
}

/** [항상 허용 켜기]를 누를 수 있나 — 확인 문구 · 범위(세션 하나면 고른 세션) · 경고를 받아 그렸음 · 진행 중 아님 */
export function canEnable(o: { all: boolean; sessionId: string; typed: string; phrase: string; warned: boolean; busy: boolean }): boolean {
  return o.warned && !o.busy && (o.all || o.sessionId.length > 0) && phraseMatches(o.typed, o.phrase);
}
