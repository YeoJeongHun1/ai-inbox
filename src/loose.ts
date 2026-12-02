// 제한 풀기 — 항상 허용(이미지·작업)의 더 푼 선택지와 기능별 제한 풀기(하루·열린 요청 상한 · API 키 과금 · 위임 깊이)의 화면 규칙.
// 판단·검사·경고 문구의 정본은 Rust(`allow_store`·`image_auto`·`delegate_auto`). 여기는 이름·짧은 글·미리 채울 값만.
import type { AutoPick, Limits } from "./api";

export const DEFAULT_LIMITS: Limits = { daily_off: false, open_off: false, api_key: false, depth: 1 };
/** "모두 제한 없음"의 제한 풀기(이미지는 깊이를 쓰지 않는다) */
export const ALL_OFF: Limits = { daily_off: true, open_off: true, api_key: true, depth: 0 };
/** 위임 깊이 고르기 값 — 0 = 무제한 */
export const DEPTHS = [1, 2, 3, 0] as const;

/** 옛 응답(칸 없음)도 기본값으로 */
export function limitsOf(l: Partial<Limits> | null | undefined): Limits {
  return { ...DEFAULT_LIMITS, ...(l ?? {}) };
}

export function depthLabel(d: number): string {
  if (d === 0) return "무제한";
  if (d === 1) return "1단계(다시 맡기지 못함)";
  return `${d}단계`;
}

/** 하나라도 풀었나 */
export function limitsLoose(l: Limits, task: boolean): boolean {
  return l.daily_off || l.open_off || l.api_key || (task && l.depth !== 1);
}

export const LOOSE_TEXT = {
  preset: "모두 제한 없음",
  presetDialog: "기간·횟수·과속 방지·개인정보 검사·세션 확인·상한·과금 게이트를 한 번에 풉니다. 켜기는 아래 확인 문구를 그대로 입력해야 합니다.",
  presetSettings: "이 기능의 제한 풀기를 모두 풀고, 켜져 있는 항상 허용의 옵션도 모두 풉니다(범위는 그대로). 다음 켜기 창도 모두 푼 값으로 열립니다.",
  presetDone: "모두 제한 없음으로 바꿨습니다 — 메뉴 막대·띠에 표시됩니다",
  more: "더 풀기",
  screenOff: "개인정보 검사 끄기 — 이메일·전화번호·카드번호·경로처럼 보이는 글이 든 요청도 자동 허용",
  /** 끄면 한 줄 사실(경로가 다름) — 이미지 · 작업 */
  screenOffFact: (task: boolean) =>
    `끄면 비밀번호·카드번호 같은 글이 ${task ? "작업 위임을 처리하는 외부 서비스(ChatGPT·Claude)" : "이미지를 처리하는 외부 서비스(ChatGPT)"}로 나갈 수 있습니다 — 폰↔PC 사이의 암호화와는 다른 경로입니다.`,
  unverifiedIn: "확인 안 된 세션 포함 — 프로세스로 확인하지 못한 세션의 요청도 자동 허용",
  writeIn: "쓰기 범위 포함 — 결과를 파일로 받는 요청도(앱이 결과 폴더에 만듦 · 프로젝트는 바뀌지 않음)",
  codexIn: "Codex 요청 포함 — Codex 세션이 Claude 에 맡기는 요청도('모든 세션'일 때)",
  limitsHead: "이 기능의 제한 풀기 — 허용 창으로 처리할 때도 적용",
  dailyOff: (n: number) => `하루 실행 상한(${n}회) 없음`,
  openOff: (a: number, b: number) => `열린 요청 상한(세션당 ${a} · 전체 ${b}) 없음`,
  apiKey: (cli: string) => `API 키 과금 허용 — ${cli} 가 API 키(또는 다른 공급자)로 로그인돼 있어도 실행(구독 로그인 게이트 끔)`,
  apiKeyFact: "요청마다 그 계정에 API 요금이 청구될 수 있고, 이 앱은 금액을 알 수 없습니다. 앱은 키 값을 읽거나 기록하지 않습니다.",
  depth: "위임 깊이",
  depthLoop: "두 AI 가 서로 끝없이 위임하는 루프를 막는 장치가 없습니다",
  saved: "제한 풀기를 바꿨습니다",
  looseHead: "지금 푼 것",
  noteClose: "닫기",
} as const;

/** 띠·상태 한 줄에 붙일 이름 — 고른 것만(옛 응답의 빈 칸은 고르지 않은 것) */
export function looseNames(o: { screen_off?: boolean; unverified_in?: boolean; write_in?: boolean; codex_in?: boolean; limits?: Partial<Limits> | null }, task: boolean): string[] {
  const l = limitsOf(o.limits);
  const v: string[] = [];
  if (o.screen_off) v.push("개인정보 검사 꺼짐");
  if (o.unverified_in) v.push("확인 안 된 세션 포함");
  if (task && o.write_in) v.push("쓰기 범위 포함");
  if (task && o.codex_in) v.push("Codex 요청 포함");
  if (l.daily_off) v.push("하루 상한 없음");
  if (l.open_off) v.push("열린 요청 상한 없음");
  if (l.api_key) v.push("API 키 과금 허용");
  if (task && l.depth !== 1) v.push(`위임 깊이 ${depthLabel(l.depth)}`);
  return v;
}

/** 풀 수 있는 것을 모두 풀었나(트레이·띠의 "제한 없음") */
export function allLoose(
  s: { until_ms: number | null; cap: number | null; rate_off: boolean; screen_off?: boolean; unverified_in?: boolean; files?: boolean; write_in?: boolean; codex_in?: boolean; limits?: Partial<Limits> | null },
  task: boolean,
): boolean {
  const l = limitsOf(s.limits);
  const base = s.until_ms == null && s.cap == null && s.rate_off && !!s.screen_off && !!s.unverified_in && l.daily_off && l.open_off && l.api_key;
  return task ? base && !!s.files && !!s.write_in && !!s.codex_in && l.depth === 0 : base;
}

/** 띠·상태 한 줄의 꼬리 — " · 제한 없음" 또는 " · 개인정보 검사 꺼짐 · 하루 상한 없음 …"(없으면 빈 글) */
export function looseTail(s: Parameters<typeof allLoose>[0] & Parameters<typeof looseNames>[0], task: boolean): string {
  if (allLoose(s, task)) return " · 제한 없음";
  return looseNames(s, task)
    .map((n) => ` · ${n}`)
    .join("");
}

/** 켜기 창 값 — 이미지 · 작업 공용(작업만 쓰는 칸은 이미지에서 무시) */
export interface DialogPick {
  all: boolean;
  sessionId: string;
  span: string;
  cap: number | "none";
  rateOff: boolean;
  screenOff: boolean;
  unverifiedIn: boolean;
  files: boolean;
  writeIn: boolean;
  codexIn: boolean;
}

/** 마지막으로 고른 값(Rust `Pick`) → 켜기 창 값. 없으면 undefined(창의 기본값) */
export function pickToDialog(p: AutoPick | null | undefined): Partial<DialogPick> | undefined {
  if (!p) return undefined;
  return {
    all: p.all,
    sessionId: p.session_id,
    span: p.span,
    cap: p.cap == null ? "none" : p.cap,
    rateOff: p.rate_off,
    screenOff: p.screen_off,
    unverifiedIn: p.unverified_in,
    files: p.files,
    writeIn: p.write_in,
    codexIn: p.codex_in,
  };
}

/** "모두 제한 없음"의 켜기 창 값 */
export function presetPick(task: boolean): DialogPick {
  return { all: true, sessionId: "", span: "forever", cap: "none", rateOff: true, screenOff: true, unverifiedIn: true, files: task, writeIn: task, codexIn: task };
}
