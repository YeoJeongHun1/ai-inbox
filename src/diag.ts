/**
 * 진단 복사 — Rust `diag.rs` 가 모으고 가린 값을 한 덩어리 글로(문제 신고에 붙여 넣기).
 * 가림(홈 경로 → ~ · 메일·키·토큰 · 세션 ID 앞 8자)은 Rust 쪽 한 곳에서만 한다. 여기서는 모양만 짓는다.
 */
import { DIAG_TEXT } from "./uiText.ts";

export interface DiagReport {
  rows: { key: string; value: string }[];
  log: string[];
}

/** `키: 값` 줄 + 빈 줄 + 기록 끝부분. 줄바꿈이 섞인 값은 한 줄로 */
export function diagText(r: DiagReport, at: string): string {
  const one = (s: string) => s.replace(/\s*[\r\n]+\s*/g, " ").trim();
  const lines = [`${DIAG_TEXT.heading} · ${at}`, ...r.rows.map((x) => `${one(x.key)}: ${one(x.value)}`), "", `${DIAG_TEXT.logHeading}`];
  lines.push(...(r.log.length ? r.log.map(one) : [DIAG_TEXT.noLog]));
  return lines.join("\n");
}
