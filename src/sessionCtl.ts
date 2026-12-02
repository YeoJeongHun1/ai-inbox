// 세션 설정 — 권한 모드·모델·effort(0.14.0, Rust `session_ctl.rs` · 폰 규격 docs/RELAY.md §4-13). 화면 규칙만(순수 함수 — tests/sessionCtl.test.ts).
//
// - 고른 값은 **이 앱이 그 세션을 다음에 시작·이어 실행할 때** 붙는 덮어쓰기다(`when: "next_start"`). 그 세션이 tmux 안에서 돌면 저장한 뒤
//   그 터미널에 바로 넣는다(Rust `session_live.rs` — 결과는 응답의 `applied`·`reason`, 마지막 결과는 `last_live`). 허용 확인 창이 떠 있으면
//   카드의 [허용하고 모드 바꾸기](모드만)로도 바로 바뀐다. 화면은 그 사실을 그대로 적는다.
// - 전부 허용(bypassPermissions · danger-full-access)도 고를 수 있다 — 경고 한 줄(Rust 가 준 `warn`)만 붙이고 한 번 더 묻지 않는다.

export type CtlField = "mode" | "model" | "effort";

export interface CtlOpt {
  v: string;
  label: string;
  warn?: string;
  /** Codex 모델이 받는 effort(모델 목록 캐시) */
  efforts?: string[];
}

export interface CtlFieldView {
  /** 세션이 지금 쓰는 값 — 기록(요청·훅)에서 본 값, 바로 넣은 칸은 새 기록이 오기 전까지 넣은 값(current_src "live") */
  current: string | null;
  /** "live" = current 가 이 앱이 바로 넣은 값(Rust `session_ctl::now_value`) · "screen" = tmux 화면 아래 줄에서 읽은 모드
   *  (Rust `session_ctl::seen_on_screen`) — 기록에서 본 값이면 없음 */
  current_src?: "live" | "screen";
  /** 덮어쓰기가 지금 세션에 들어가 있나(같은 값 · 모델 별칭 ↔ 전체 이름 · 바로 넣은 값 — Rust `session_ctl::agrees`) */
  in_effect?: boolean;
  set: string | null;
  when: "next_start" | "unsupported";
  note: string;
  options: CtlOpt[];
  free: boolean;
}

/** 바로 넣기 결과 — now 지금 세션에 들어감 · pending 세션이 쉬면 넣음 · next_resume 다음 이어 실행 때 · failed 바로 넣지 못함(다음 이어 실행 때) */
export type CtlApplied = "now" | "pending" | "next_resume" | "failed";

/** 바로 넣기의 마지막 결과(Rust `session_live::Last`) */
export interface CtlLast {
  field: CtlField;
  value: string | null;
  applied: CtlApplied;
  reason: string | null;
  at: string;
}

export interface CtlView {
  sid: string;
  agent: "claude" | "codex";
  name: string;
  place: "ended" | "bg" | "terminal" | "busy" | "codex" | "running";
  mode: CtlFieldView;
  model: CtlFieldView;
  effort: CtlFieldView;
  dialog: { id: string; tool: string | null } | null;
  copy_risk: boolean;
  updated_at: string | null;
  updated_by: string | null;
  /** 실행 중인 세션의 터미널(tmux · Cursor · VS Code · iTerm2 · Terminal …) */
  term?: string;
  /** 바꾸면 지금 그 세션에 바로 넣을 수 있나 */
  live?: boolean;
  /** 바로 넣을 수 있는 터미널 세션이 지금 일하는 중 — 바꾸면 이 턴이 끝나 쉴 때 넣는다(Rust `CtlView.live_wait` · 참일 때만 온다) */
  live_wait?: boolean;
  /** VS Code 계열 IDE 터미널에서 도는 Claude 세션의 IDE 확장 연결(Rust `session_live::TermInfo::ide_ext`) — 그 밖의 터미널은 없음 */
  ide_ext?: IdeExt;
  last_live?: CtlLast;
  /** session_ctl_set 응답에만 — 이번 바꾸기의 바로 넣기 결과 */
  applied?: CtlApplied;
  reason?: string;
  via?: string;
}

/** 새 작업에서 고른 값(빈 칸 = 설정 그대로) — Rust `session_ctl::Ov` */
export interface CtlPick {
  mode?: string | null;
  model?: string | null;
  effort?: string | null;
}

/** Claude Code 권한 모드(Rust `session_ctl::CLAUDE_MODES` 와 같은 순서) */
export const CLAUDE_MODES = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"] as const;
export const CLAUDE_EFFORTS = ["low", "medium", "high", "xhigh", "max"] as const;
export const CODEX_SANDBOXES = ["read-only", "workspace-write", "danger-full-access"] as const;
/** Claude Code 모델 별칭(Rust `session_ctl::CLAUDE_MODELS`) — 전체 이름도 받는다 */
export const CLAUDE_MODELS = ["opus", "sonnet", "haiku", "fable", "best", "opusplan", "opus[1m]", "sonnet[1m]", "fable[1m]"] as const;
/** Codex effort(Rust `session_ctl::CODEX_EFFORTS` 의 화면 목록 — none·minimal 은 옛 값이라 빼고) */
export const CODEX_EFFORTS = ["low", "medium", "high", "xhigh", "max", "ultra"] as const;

/** 새 작업 창의 선택지(에이전트별) */
export function taskChoices(agent: "claude" | "codex"): { modes: readonly string[]; efforts: readonly string[]; models: readonly string[] } {
  return agent === "codex"
    ? { modes: CODEX_SANDBOXES, efforts: CODEX_EFFORTS, models: [] }
    : { modes: CLAUDE_MODES, efforts: CLAUDE_EFFORTS, models: CLAUDE_MODELS };
}

/** 새 작업에 보낼 값 — 빈 칸은 빼고, 셋 다 비면 null(설정 그대로). 모델 이름 형식이 틀리면 Error */
export function taskPick(mode: string, model: string, effort: string): CtlPick | null {
  const m = model.trim();
  if (m && !modelOk(m)) throw new Error("모델 이름 형식이 맞지 않습니다");
  const out: CtlPick = {};
  if (mode) out.mode = mode;
  if (m) out.model = m;
  if (effort) out.effort = effort;
  return Object.keys(out).length ? out : null;
}

const MODE_LABEL: Record<string, string> = {
  default: "기본(매번 묻기)",
  manual: "기본(매번 묻기)",
  acceptEdits: "편집 자동 허용",
  plan: "계획 모드(실행 안 함)",
  auto: "자동(분류기가 판단)",
  dontAsk: "묻지 않음(미리 허용한 것만)",
  bypassPermissions: "전부 허용",
  "read-only": "읽기만",
  "workspace-write": "작업 폴더 쓰기",
  "danger-full-access": "전권(샌드박스 없음)",
};

/** 전부 허용 값의 경고(Rust `session_ctl::BYPASS_WARN` 과 같은 글) */
export const BYPASS_WARN = "전부 허용 — 이 뒤로 이 세션은 어떤 도구 실행도 묻지 않고 합니다";

export function modeLabel(m: string | null | undefined): string {
  if (!m) return "알 수 없음";
  return MODE_LABEL[m] ?? m;
}

export function isFull(v: string | null | undefined): boolean {
  return v === "bypassPermissions" || v === "danger-full-access";
}

export const FIELD_LABEL: Record<CtlField, string> = { mode: "권한 모드", model: "모델", effort: "effort" };

/** 칸의 값 글 — 덮어쓰기가 없으면 "CLI 설정 따름" */
export function setLabel(f: CtlField, v: string | null): string {
  if (!v) return "CLI 설정 따름";
  return f === "mode" ? modeLabel(v) : v;
}

/** 지금 값 글 — 모르면 "확인 전" */
export function currentLabel(f: CtlField, v: string | null): string {
  if (!v) return "확인 전";
  return f === "mode" ? modeLabel(v) : v;
}

/** 덮어쓰기가 아직 세션에 들어가지 않아 다음 이어 실행부터 붙는가 — Rust 가 준 in_effect 를 따른다(없으면 값 비교 · 바로 넣은 칸은 아님) */
export function pending(fv: CtlFieldView): boolean {
  if (!fv.set) return false;
  if (fv.in_effect !== undefined) return !fv.in_effect;
  return fv.current_src !== "live" && fv.set !== fv.current;
}

/** 이 칸의 지금 값이 이 앱이 바로 넣은 값인가(새 요청이 값을 알려 오기 전) */
export function liveNow(fv: CtlFieldView): boolean {
  return fv.current_src === "live";
}

/** 지금 값의 출처 설명(마우스를 올리면 보이는 글) */
export function nowSource(fv: CtlFieldView): string {
  if (fv.current_src === "live") return "이 앱이 지금 세션에 바로 넣은 값 — 다음 요청부터 기록에서 본 값으로 바뀝니다";
  if (fv.current_src === "screen") return "터미널(tmux) 화면 아래 줄에서 지금 읽은 모드";
  return "세션이 마지막으로 쓴 값(훅·기록에서 본 것)";
}

/** 고른 값의 경고(전부 허용 등) — 목록에 있으면 그 경고, 목록 밖이면 없음 */
export function warnOf(fv: CtlFieldView, v: string | null): string | null {
  if (!v) return null;
  return fv.options.find((o) => o.v === v)?.warn ?? (isFull(v) ? BYPASS_WARN : null);
}

const MODEL_RE = /^[A-Za-z0-9._:/[\]-]{1,64}$/;

/** 모델 이름 형식(Rust `session_ctl::model_ok` 와 같은 규칙) */
export function modelOk(v: string): boolean {
  return MODEL_RE.test(v) && !v.startsWith("-");
}

/** Codex 모델을 고르면 그 모델이 받는 effort 만(모르는 모델이면 전체) */
export function effortChoices(view: CtlView, model: string | null): CtlOpt[] {
  if (view.agent !== "codex") return view.effort.options;
  const m = view.model.options.find((o) => o.v === (model ?? view.model.current));
  if (!m?.efforts?.length) return view.effort.options;
  return view.effort.options.filter((o) => m.efforts!.includes(o.v));
}

/** 세션이 있는 곳 → 짧은 글 */
export function placeLabel(p: CtlView["place"]): string {
  switch (p) {
    case "terminal":
      return "터미널에서 실행 중";
    case "busy":
      return "백그라운드에서 일하는 중";
    case "bg":
      return "백그라운드에서 쉬는 중";
    case "running":
      return "이 앱이 명령을 돌리는 중";
    case "codex":
      return "Codex 세션";
    default:
      return "꺼짐";
  }
}

/** 허용 확인 카드의 [허용하고 모드 바꾸기] 선택지 — 지금 모드는 뺀다(바꿀 것이 없음) */
export function dialogModes(current: string | null | undefined): { v: string; label: string; warn: string | null }[] {
  const cur = current === "manual" ? "default" : current;
  return CLAUDE_MODES.filter((m) => m !== cur).map((m) => ({
    v: m,
    label: modeLabel(m),
    warn:
      m === "bypassPermissions"
        ? `${BYPASS_WARN}(세션이 전부 허용을 쓸 수 있게 시작했을 때만 Claude Code 가 받습니다 — 아니면 이번 요청만 허용)`
        : m === "dontAsk"
          ? "묻지 않음 — 미리 허용한 것 밖의 도구는 묻지 않고 거부합니다"
          : null,
  }));
}

/** 바로 넣기 결과 → 알림 한 줄 */
export function appliedText(label: string, valueLabel: string, applied: CtlApplied | undefined, reason?: string | null): string {
  switch (applied) {
    case "now":
      return `${label}: ${valueLabel} — 지금 세션에 넣었습니다${reason ? ` (${reason})` : ""}`;
    case "pending":
      return `${label}: ${valueLabel} — ${reason ?? "세션이 쉬면 넣습니다"}`;
    case "failed":
      return `${label}: ${valueLabel} — 바로 넣지 못함: ${reason ?? "까닭 모름"}`;
    default:
      return `${label}: ${valueLabel} — ${reason ?? "이 앱이 다음에 이어 실행할 때부터"}`;
  }
}

/** IDE 확장 연결 — ok(화면을 읽음) · missing(확장이 연결되지 않음) · untracked(확장이 켜지기 전에 시작한 세션) · no_shell_integration · unreadable */
export type IdeExt = "ok" | "missing" | "untracked" | "no_shell_integration" | "unreadable";

/** 실행 중인 세션에 바로 넣을 수 있는지 한 줄(보기의 term·live·ide_ext) — 터미널에서 돌지 않으면 null */
export function liveLine(v: Pick<CtlView, "term" | "live" | "agent" | "ide_ext">): string | null {
  if (!v.term) return null;
  if (v.agent === "codex") return v.live ? "열린 Codex 화면이 있습니다 — 바꾸면 바로 바뀝니다(다음 턴부터)." : null;
  if (v.live) return `${v.term} 안에서 실행 중 — 바꾸면 그 터미널에 바로 넣습니다(쉬는 중일 때 · 일하는 중이면 턴이 끝난 뒤).`;
  if (v.term === "tmux") return "tmux 안에서 실행 중이지만 설정에서 '바로 넣기'를 꺼 두어 다음 이어 실행 때 붙습니다.";
  if (v.ide_ext === "ok") return `${v.term}에서 실행 중 — IDE 확장이 연결돼 있지만 설정에서 '바로 넣기'를 꺼 두어 다음 이어 실행 때 붙습니다.`;
  if (v.ide_ext === "missing")
    return `${v.term}에서 실행 중 — 다음 이어 실행 때 붙습니다. 설정 › Claude Code·Codex › '세션 설정 바로 넣기'의 'IDE 확장'에서 ${v.term}에 확장을 설치하면, 그 뒤 시작한 세션부터 바로 넣습니다.`;
  if (v.ide_ext === "untracked")
    return `${v.term}에서 실행 중 — IDE 확장이 켜지기 전에 시작한 세션이라 다음 이어 실행 때 붙습니다(그 터미널에서 Claude Code 를 다시 시작하면 바로 넣습니다).`;
  if (v.ide_ext === "no_shell_integration")
    return `${v.term}에서 실행 중 — 그 터미널의 셸 통합이 꺼져 있어 IDE 확장이 화면을 읽지 못합니다. 다음 이어 실행 때 붙습니다.`;
  if (v.ide_ext === "unreadable") return `${v.term}에서 실행 중 — IDE 확장이 그 터미널 화면을 읽지 못해 다음 이어 실행 때 붙습니다.`;
  return `${v.term}에서 실행 중 — 이 앱이 입력을 넣을 길이 없어 다음 이어 실행 때 붙습니다(tmux 안에서 실행하면 바로 넣습니다).`;
}
