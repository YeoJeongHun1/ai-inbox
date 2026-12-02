/** 작업 도구 명령(멈춤 · 진단) — Rust `turn_stop.rs` · `diag.rs`. 폰에는 열지 않는다 */
import { invoke } from "@tauri-apps/api/core";
import type { StopMark } from "./turnStop";
import type { DiagReport } from "./diag";

export interface StopCan {
  can: boolean;
  /** bg = claude stop · tmux · ide = Esc */
  via: "bg" | "tmux" | "ide" | null;
  why: string | null;
}

export interface StopDone {
  stopped: boolean;
  via: StopCan["via"];
  note: string;
}

export const hubApi = {
  stopCheck: (sessionId: string) => invoke<StopCan>("turn_stop_check", { sessionId }),
  stop: (sessionId: string, turnId: number) => invoke<StopDone>("turn_stop", { sessionId, turnId }),
  stopMarks: (sessionId: string) => invoke<StopMark[]>("turn_stop_marks", { sessionId }),
  diag: () => invoke<DiagReport>("diag_report"),
};
