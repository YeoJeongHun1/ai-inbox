// 작업 위임(Claude ↔ Codex) 화면 규칙 — 응답 필요 띠 항목 · 방향·범위 글 · 정책 추천 한 줄 · 항상 허용 띠/상태 한 줄.
// 허용 창은 components/DelegateRequestDialog.tsx, 설정은 components/DelegateSettings.tsx. 판단·검사의 정본은 Rust `delegate_job`·`delegate_auto`·`delegate_policy`.
import type { CodexCfgNote, DelegateAutoStatus, DelegateJob, DelegatePolicyNote, DelegateRec } from "./api";
import type { BandItem } from "./imageDelegate";
import { AUTO_TEXT, capText, leftText, periodText, phraseMatches } from "./imageAuto";
import { looseTail } from "./loose";

/** 띠 항목 열쇠 머리 — 반드시 답해야 할 사항(`p:`·`t:`·`w:`)·이미지(`img:`)와 겹치지 않는다 */
export const DELEGATE_KEY = "dlg:";

export const isDelegateKey = (key: string) => key.startsWith(DELEGATE_KEY);

/** 허용 창이 답을 기다리는 작업 위임 → 띠 항목 */
export function delegateBand(jobs: Pick<DelegateJob, "id" | "state" | "created_ms" | "session_id" | "session_name">[]): BandItem[] {
  return jobs
    .filter((j) => j.state === "pending")
    .map((j) => ({ key: `${DELEGATE_KEY}${j.id}`, since: new Date(j.created_ms).toISOString(), session_id: j.session_id, session_name: j.session_name }));
}

export const AGENT_LABEL: Record<"claude" | "codex", string> = { claude: "Claude", codex: "Codex" };

export function directionText(j: Pick<DelegateJob, "from" | "to">): string {
  return `${AGENT_LABEL[j.from] ?? j.from} → ${AGENT_LABEL[j.to] ?? j.to}`;
}

export const SCOPE_LABEL: Record<DelegateJob["scope"], string> = {
  text: "글만",
  files: "파일 첨부(읽기)",
  write: "파일로 받기(앱이 결과 폴더에 만듦)",
};

export const EFFORT_LABEL: Record<DelegateJob["effort"], string> = { low: "낮음", medium: "보통", high: "높음" };

/** "1.2 KiB" · "820 B" */
export function bytesText(n: number): string {
  if (n < 1024) return `${n} B`;
  return `${(n / 1024).toFixed(n < 10 * 1024 ? 1 : 0)} KiB`;
}

/** 정책 추천 한 줄 — 허용 창·설정 미리 보기 공용. 추천이 없으면 까닭(마지막 근거)을 그대로 */
export function policyLine(p: Pick<DelegatePolicyNote, "best" | "for_caller" | "reasons"> | null | undefined, caller: "claude" | "codex"): string {
  if (!p) return "추천 기록 없음";
  const why = p.reasons.length ? p.reasons[p.reasons.length - 1] : "";
  if (!p.best || !p.for_caller) return `추천 없음 — ${why}`;
  if (p.for_caller === "self") return `추천: 요청한 쪽(${AGENT_LABEL[caller]})이 직접 — ${why}`;
  return `추천: ${AGENT_LABEL[p.best]} 에 맡기기 — ${why}`;
}

/** 설정의 추천 미리 보기 한 줄 */
export function recLine(r: DelegateRec): string {
  return policyLine(r, r.caller);
}

export const DELEGATE_TEXT = {
  title: "작업 위임 요청",
  from: (name: string, dir: string) => `${name} — ${dir}`,
  unverified: "요청한 세션을 프로세스로 확인하지 못했습니다",
  codexUnverified:
    "Codex 는 요청한 스레드를 알려 주지 않아 허용할 때 세션을 확인할 수 없습니다 — 확인 안 된 요청으로 판단하세요. 결과는 파일·상태 조회로 가고, 설정이 켜져 있으면 앱이 Codex 대화 기록으로 요청한 대화를 확인한 뒤 그 대화에만 결과 알림(요청 ID·상태·결과 파일 위치)을 넣습니다",
  kind: "종류",
  scope: "범위",
  effort: "추론 강도",
  limit: "제한 시간",
  files: "첨부",
  context: "자료",
  policy: "분담 정책",
  pick: "자동 선택",
  route: "실행",
  billing: "과금",
  pii: (where: string) => `개인정보·경로·주소처럼 보이는 글: ${where} — 보내도 되는지 확인하세요`,
  allow: "허용 — 실행",
  deny: "거부",
  more: (n: number) => `대기 중인 요청 ${n}건 더`,
  allowed: "허용했습니다 — 끝나면 결과를 돌려줍니다",
  denied: "거부했습니다 — 요청한 쪽에 알립니다",
  heldTitle: "작업 위임 결과를 세션에 전하지 못했습니다",
  heldNote: "세션이 꺼져 있었거나 받을 수 없었습니다. 세션을 다시 연 뒤 [다시 보내기]를 누르거나, 결과 파일을 직접 쓰세요.",
  resend: "다시 보내기",
  dismiss: "닫기",
  autoDeny: (min: number) => `${min}분 안에 답이 없으면 취소됩니다`,
  autoNote: "작업 항상 허용",
  showFile: "내용 보기",
} as const;

/** 작업 항상 허용 문구 */
export const DAUTO_TEXT = {
  section: "작업 항상 허용",
  intro:
    "요청마다 허용 창을 누르지 않고, 미리 정한 범위·기간·상한 안의 작업 위임을 바로 실행합니다. 이미지 항상 허용과 따로 켜고, 이 PC 의 Conoti AI 화면에서만 켤 수 있습니다. 쓰기 범위·Codex 가 낸 요청·확인 안 된 세션·개인정보 꼴은 기본으로 허용 창으로 가고, 켜기 창에서 고르면 포함됩니다. 켜 둔 상태는 서명해 저장되어 앱을 다시 켜도 이어집니다.",
  off: "꺼짐",
  enable: "작업 항상 허용 켜기…",
  reEnable: "다시 켜기…",
  disable: "끄기",
  needFeature: "Claude → Codex 작업 위임을 먼저 켜야 합니다",
  dialogTitle: "작업 항상 허용 켜기",
  scope: "세션 범위",
  scopeSession: "이 세션만",
  scopeAll: "모든 세션",
  work: "작업 범위",
  workText: "글만",
  workFiles: "글 + 파일 첨부(읽기)",
  span: "유효 기간",
  cap: "자동 처리 하루 상한",
  warnTitle: "켜기 전에 꼭 읽으세요",
  typeLabel: (phrase: string) => `이해했으면 아래 칸에 「${phrase}」를 그대로 입력하세요(붙여넣기는 받지 않습니다)`,
  confirm: "작업 항상 허용 켜기",
  cancel: "취소",
  enabled: "작업 항상 허용을 켰습니다 — 앱을 다시 켜도 이어지며, 메인 창 위 띠·메뉴 막대·설정에서 언제든 끌 수 있습니다",
  disabled: "작업 항상 허용을 껐습니다 — 새 요청은 다시 허용 창으로 갑니다",
  recent: "최근 자동 처리(24시간)",
  recentEmpty: "작업 항상 허용으로 처리한 요청이 없습니다",
  reveal: "결과 폴더 열기",
  open: "자동 처리 보기",
} as const;

export const DSPAN_LABEL: Record<string, string> = { "1h": "1시간", "8h": "8시간", forever: "무기한([끄기]를 누를 때까지)" };

/** 작업 항상 허용의 과속 방지 끄기 글(1분 2회 · 10분 5회 — 이미지와 수가 다르다) */
export const DRATE_OFF = "과속 방지 끄기 — 1분·10분 안에 요청이 몰려도 멈추지 않음";

function scopeOf(s: Pick<DelegateAutoStatus, "all" | "session_name" | "files">): string {
  return `${s.all ? "모든 세션" : `${s.session_name} 세션`} · ${s.files ? "글·파일" : "글만"}`;
}

/** 메인 창 위 띠 한 줄 — 켜져 있을 때만 */
export function dautoBarLine(s: DelegateAutoStatus, now: number): string {
  if (!s.on) return "";
  if (s.paused) {
    const why = s.paused === "cap" ? `오늘 자동 상한 ${s.cap}회에 닿음` : `${s.burst_min}분 안 자동 처리가 ${s.burst_n}회를 넘으려 함`;
    return `작업 항상 허용 멈춤 — ${why} · 새 요청은 허용 창으로`;
  }
  return `작업 항상 허용 켜짐 — ${scopeOf(s)} · ${periodText(s.until_ms, now)} · 오늘 자동 ${s.used_today}/${capText(s.cap)}${s.rate_off ? ` · ${AUTO_TEXT.rateOffOn}` : ""}${looseTail(s, true)}`;
}

export function dautoStatusLine(s: DelegateAutoStatus | null, now: number): string {
  if (!s || !s.on) return DAUTO_TEXT.off;
  if (s.paused) return `멈춤 — ${s.pause_text ?? ""}`;
  const left = s.until_ms == null ? "" : ` · ${leftText(s.until_ms - now)} 남음`;
  return `켜짐 — ${scopeOf(s)} · ${DSPAN_LABEL[s.span] ?? s.span}${left} · 오늘 자동 ${s.used_today}/${capText(s.cap)}${s.rate_off ? ` · ${AUTO_TEXT.rateOffOn}` : ""}${looseTail(s, true)}`;
}

/** [작업 항상 허용 켜기]를 누를 수 있나 — 확인 문구 · 범위 · 경고를 받아 그렸음 · 진행 중 아님 */
export function canEnableDelegate(o: { all: boolean; sessionId: string; typed: string; phrase: string; warned: boolean; busy: boolean }): boolean {
  return o.warned && !o.busy && (o.all || o.sessionId.length > 0) && phraseMatches(o.typed, o.phrase);
}

/** Codex 설정 파일 보호 문구(정본 Rust `codex_cfg` — `codex mcp add/remove` 가 MCP 절을 다시 쓴다) */
export const CODEX_CFG_TEXT = {
  warn: "Codex CLI 가 설정 파일의 MCP 절을 다시 써 주석·서식이 바뀔 수 있습니다. 켜기 전에 사본을 남깁니다.",
  confirm: "Codex → Claude 를 켜면 앱이 codex mcp add 로 conoti-ai 를 등록합니다. Codex CLI 가 설정 파일(config.toml)의 MCP 절을 다시 써 주석·서식이 바뀔 수 있습니다(끌 때 codex mcp remove 도 같습니다). 켜기 전에 사본을 남깁니다 — 앱은 설정 파일을 되돌리지 않습니다.",
  confirmOk: "사본을 남기고 켜기",
  cancel: "취소",
  where: (dir: string, count: number, keep: number) => `사본 저장 위치: ${dir} (최근 ${keep}개까지 · 지금 ${count}개 · 본인만 읽기)`,
} as const;

/** 마지막 Codex 등록·해제 안내 한 줄 — 없으면 빈 글 */
export function codexCfgNoteLine(n: CodexCfgNote | null | undefined): string {
  if (!n) return "";
  switch (n.ev) {
    case "saved":
      return n.file ? `켜기 전 설정 파일 사본: ${n.file}` : "";
    case "differs":
      return (
        `끈 뒤 설정 파일이 켜기 전 사본(${n.file ?? "사본"})과 conoti-ai 등록 밖에서 ${n.lines > 0 ? `${n.lines}줄` : "여러 줄"} 다릅니다 — ` +
        "Codex CLI 가 다시 쓴 주석·서식일 수 있습니다. 앱은 되돌리지 않습니다. 필요하면 사본과 비교해 직접 고치세요."
      );
    case "backup_failed":
      return "설정 파일 사본을 남기지 못해 Codex 등록을 바꾸지 않았습니다 — 데이터 폴더의 쓰기 권한·남은 공간을 확인하세요.";
    default:
      return "";
  }
}

/** 설정의 설치 상태 글 */
export const INSTALL_LABEL: Record<string, string> = {
  installed: "등록됨",
  stale: "옛 경로로 등록됨 — 다시 켜면 고칩니다",
  foreign: "같은 이름의 다른 도구가 있어 손대지 않음",
  absent: "없음",
  no_tool: "도구가 이 PC 에 없음",
  error: "확인하지 못함",
};
