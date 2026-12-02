/**
 * 세션 명령(대화 압축 `/compact`·비우기 `/clear`)과 입력창 `/` 목록의 순수 함수 — 화면(`components/Slash.tsx`·`Composer.tsx`)이 쓴다.
 * 실행은 PC 의 고정 명령(`slash.rs`) — 입력창 글이 명령으로 쓰이지 않는다. 스킬은 고르면 입력창에 글로 들어가 여느 말처럼 간다.
 */
import type { SkillItem, SlashCmd, SlashJob, SlashView } from "./api";

export const CMD_LABEL: Record<SlashCmd, string> = { compact: "대화 압축", clear: "대화 비우기" };
export const CMD_DESC: Record<SlashCmd, string> = {
  compact: "지난 대화를 요약해 맥락을 줄입니다 — 구독 사용량을 씁니다",
  clear: "대화 맥락을 비우고 새 대화를 시작합니다 — 되돌릴 수 없습니다",
};
/** `/` 뒤에 친 글로 명령을 찾는 낱말(한글로 쳐도) */
const CMD_WORDS: Record<SlashCmd, string[]> = { compact: ["compact", "압축"], clear: ["clear", "비우기", "비우"] };

/** 입력창 글 맨 앞의 `/낱말`(아직 공백 없음 · 캐럿이 그 안) — 아니면 null */
export function slashQuery(text: string, caret: number): string | null {
  const before = text.slice(0, caret);
  const m = /^\/([\p{L}\p{N}_.:\-]*)$/u.exec(before);
  if (!m) return null;
  // 캐럿 뒤에 글이 더 있고 그게 공백이 아니면(낱말 한가운데) 아직 낱말을 치는 중 — 그대로 본다
  return m[1];
}

/**
 * 보내려는 글이 `/compact`·`/clear` 로 시작하면 그 명령 — 모델에게 글로 보내면 명령으로 처리되지 않고 사용량만 쓴다(실측).
 * 뒤에 글이 붙었으면(`/compact 지시문`) `args` — 앱의 명령은 고정 글만 넘겨 지시문을 받지 않는다
 */
export function commandOf(text: string): { cmd: SlashCmd; args: boolean } | null {
  const m = /^\/(compact|clear)(?:\s+([\s\S]*))?$/i.exec(text.trim());
  if (!m) return null;
  return { cmd: m[1].toLowerCase() as SlashCmd, args: !!m[2]?.trim() };
}

export type SlashEntry = { kind: "cmd"; cmd: SlashCmd; ok: boolean; note?: string } | { kind: "skill"; skill: SkillItem };

/** `/` 목록 — 맞는 명령(위) + 스킬(이름 앞부분 일치 먼저 · 그다음 이름·설명에 든 것). 최대 `max` 줄 */
export function slashEntries(view: SlashView | null, query: string, max = 8): SlashEntry[] {
  if (!view) return [];
  const q = query.toLowerCase();
  const out: SlashEntry[] = [];
  for (const c of view.cmds) {
    if (!q || CMD_WORDS[c.cmd].some((w) => w.startsWith(q) || (q.length > 1 && w.includes(q)))) out.push({ kind: "cmd", cmd: c.cmd, ok: c.ok, note: c.note });
  }
  const rank = (s: SkillItem) => {
    const n = s.name.toLowerCase();
    if (!q) return 1;
    if (n.startsWith(q)) return 0;
    if (n.includes(q)) return 1;
    if (q.length > 1 && s.desc.toLowerCase().includes(q)) return 2;
    return 9;
  };
  const skills = view.skills
    .map((s) => [rank(s), s] as const)
    .filter(([r]) => r < 9)
    .sort((a, b) => a[0] - b[0] || a[1].name.localeCompare(b[1].name))
    .map(([, s]) => ({ kind: "skill" as const, skill: s }));
  return [...out, ...skills].slice(0, max);
}

export const SRC_LABEL: Record<SkillItem["src"], string> = { user: "내 스킬", command: "명령", project: "프로젝트", codex: "Codex" };

/** 토큰 수 짧게 — 21300 → 21.3k */
export function tokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "")}k`;
  return String(n);
}

/** 상태 띠 한 줄 */
export function jobLine(j: SlashJob): string {
  const who = j.by === "phone" ? " · 폰에서 시작" : "";
  if (j.phase === "running") return `${CMD_LABEL[j.cmd]} 중…${who}`;
  if (j.phase === "failed") return `${j.note}${who}`;
  if (j.cmd === "compact") return `압축됨${j.pre != null && j.post != null ? ` · ${tokens(j.pre)} → ${tokens(j.post)} 토큰` : ""}${who}`;
  return `대화를 비웠습니다 — 새 대화로 이어 갑니다${who}`;
}

/** 세션 메뉴 항목의 툴팁 — 못 하면 그 까닭, 되면 설명(+ 쉬는 백그라운드 세션은 멈춘 뒤) */
export function cmdTitle(view: SlashView | null, cmd: SlashCmd): string {
  const it = view?.cmds.find((c) => c.cmd === cmd);
  if (!view || !it) return CMD_DESC[cmd];
  if (!it.ok) return it.note ?? "지금은 할 수 없습니다";
  const bg = view.where === "bg" ? " · 쉬고 있는 백그라운드 세션은 멈춘 뒤 실행합니다(다음 말을 보내면 다시 이어서 실행)" : "";
  return `${CMD_DESC[cmd]}${bg}`;
}
