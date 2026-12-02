// 스킬 카드(설정 › 스킬 탭)의 화면 규칙 — 상태 글 · 버튼 · 결과 알림. 화면은 components/SkillsSection.tsx, 넣고 빼기는 Rust `skill_pack.rs`.
// 이 파일은 런타임 import 가 없어야 한다(`node --test tests/` 가 타입만 지우고 그대로 읽는다).
import type { SkillCard, SkillOpResult } from "./api";

/** 도구 하나의 상태(Rust `skill_pack::state_at` · managed 카드는 그 기능의 상태 값) → 화면 글 */
export const SKILL_STATE: Record<string, string> = {
  installed: "설치됨",
  absent: "없음",
  outdated: "옛 판 — 적용하면 새 판으로",
  newer: "더 새 판이 설치됨",
  edited: "고친 사본 — 적용하면 백업 뒤 원본으로",
  foreign: "같은 이름의 다른 스킬이 있어 손대지 않음",
  no_tool: "이 PC 에 없음",
  "n/a": "해당 없음",
  error: "쓰지 못함",
};

export const stateText = (s: string) => SKILL_STATE[s] ?? s;

/** 이 카드가 넣고 뺄 수 있는 도구 상태(도구가 없거나 · 남의 폴더거나 · 해당 없음이면 빠진다) */
const ACTIONABLE = new Set(["installed", "absent", "outdated", "newer", "edited", "error"]);
/** 우리 사본이 있는 상태 — [제거] 대상 */
const OURS = new Set(["installed", "outdated", "newer", "edited", "error"]);

const toolStates = (c: Pick<SkillCard, "claude" | "codex">) => [c.claude, c.codex];

/** [적용하기] 단추 글 · 누를 수 있나 */
export function applyButton(c: Pick<SkillCard, "claude" | "codex" | "managed">): { label: string; enabled: boolean } {
  const act = toolStates(c).filter((s) => ACTIONABLE.has(s));
  if (c.managed !== "pack" || act.length === 0) return { label: "적용하기", enabled: false };
  if (act.every((s) => s === "installed")) return { label: "적용됨", enabled: false };
  if (act.some((s) => s === "edited")) return { label: "원본으로 다시 적용", enabled: true };
  if (act.some((s) => s === "absent")) return { label: act.some((s) => OURS.has(s)) ? "나머지 도구에도 적용" : "적용하기", enabled: true };
  return { label: "새 판으로 적용", enabled: true };
}

/** [제거] 를 누를 수 있나 — 우리 사본이 하나라도 있을 때 */
export const canRemove = (c: Pick<SkillCard, "claude" | "codex" | "managed">) => c.managed === "pack" && toolStates(c).some((s) => OURS.has(s));

/** 카드 머리의 상태 표 — tone: ok(넣은 도구 모두 지금 판) · warn(고친·옛 판·남의 것) · off(아직 안 넣음 · 도구 없음) */
export function cardBadge(c: Pick<SkillCard, "claude" | "codex">): { text: string; tone: "ok" | "warn" | "off" } {
  const st = toolStates(c);
  const present = st.filter((s) => s !== "no_tool" && s !== "n/a");
  if (present.length === 0) return { text: "도구 없음", tone: "off" };
  if (present.some((s) => s === "edited" || s === "outdated" || s === "newer" || s === "foreign" || s === "error")) {
    return { text: "확인 필요", tone: "warn" };
  }
  const inst = present.filter((s) => s === "installed").length;
  if (inst === 0) return { text: "적용 안 됨", tone: "off" };
  if (inst < present.length) return { text: "일부 적용", tone: "warn" };
  return { text: "적용됨", tone: "ok" };
}

/** managed 카드(다른 설정이 넣고 뺌)의 안내 */
export const MANAGED_NOTE: Record<string, string> = {
  hooks: "훅 설치·제거와 함께 넣고 빠집니다 — \"Claude Code·Codex\" 탭의 \"Claude Code 훅\"에서 관리합니다.",
  image: "이미지 위임 켜기·끄기와 함께 넣고 빠집니다 — \"위임·사용량\" 탭의 \"이미지 위임\"에서 관리합니다.",
};

const TOOL_LABEL: Record<"claude" | "codex", string> = { claude: "Claude Code", codex: "Codex" };

/** 넣기·빼기 결과 → 알림 한 줄 */
export function opToast(title: string, kind: "apply" | "remove", r: SkillOpResult): string {
  const tools = (["claude", "codex"] as const).filter((t) => (kind === "apply" ? r[t] === "installed" : r[t] === "absent"));
  const failed = (["claude", "codex"] as const).filter((t) => r[t] === "error");
  const foreign = (["claude", "codex"] as const).filter((t) => r[t] === "foreign");
  const parts: string[] = [];
  if (kind === "apply") {
    parts.push(tools.length ? `${title} — ${tools.map((t) => TOOL_LABEL[t]).join("·")} 에 넣었습니다(새로 여는 세션부터)` : `${title} — 넣은 도구가 없습니다`);
  } else {
    parts.push(`${title} — 뺐습니다`);
  }
  if (r.backups.length) parts.push(`고친 사본 ${r.backups.length}개를 데이터 폴더 skill-backups 에 백업했습니다`);
  if (foreign.length) parts.push(`${foreign.map((t) => TOOL_LABEL[t]).join("·")} 는 같은 이름의 다른 스킬이 있어 그대로 두었습니다`);
  if (failed.length) parts.push(`${failed.map((t) => TOOL_LABEL[t]).join("·")} 에는 쓰지 못했습니다`);
  return parts.join(" · ");
}
