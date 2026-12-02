/**
 * 단축키 — 도움말 시트(`?`)에 보이는 표와 빠른 전환(⌘1~9 · ⌘[ ⌘] · ⌘L) 판정.
 * 표는 앱에 실제로 걸린 처리기를 모은 것이다(App · ChatView · Composer · DocPanel · Outline · PromptCards · NewTaskDialog · CommandPalette).
 * 처리기를 더하거나 바꾸면 이 표도 고친다 — `tests/shortcuts.test.ts` 가 처리기 쪽 글자와 표를 대조한다.
 * 표기는 macOS 글자(⌘⇧⌥)로 적고 화면에서 `kbd()` 로 바꾼다(Windows 는 Ctrl+ · Shift+ · Alt+).
 */
import { groupSessions } from "./listGroups.ts";
import { KEYS_TEXT } from "./uiText.ts";

export type KeyGroup = keyof typeof KEYS_TEXT.groups;

export interface ShortcutRow {
  keys: string[];
  desc: string;
  group: KeyGroup;
}

export const SHORTCUTS: ShortcutRow[] = [
  { group: "global", keys: ["⌘K"], desc: "명령 팔레트 — 명령·세션·설정 찾아 실행(초성도)" },
  { group: "global", keys: ["⌘N"], desc: "새 작업" },
  { group: "global", keys: ["⌘F"], desc: "세션 이름·요청·응답에서 찾기" },
  { group: "global", keys: ["⌘⇧F"], desc: "기록 — 지난 대화 검색·보낸 메시지·이미지·세션 정리" },
  { group: "global", keys: ["⌘⇧H"], desc: "대화 이력 찾기 열기·닫기" },
  { group: "global", keys: ["⌘,"], desc: "설정" },
  { group: "global", keys: ["⌘1", "…", "⌘9"], desc: "목록의 1~9번째 세션 열기" },
  { group: "global", keys: ["⌘[", "⌘]"], desc: "목록의 이전·다음 세션" },
  { group: "global", keys: ["⌘L"], desc: "입력칸으로" },
  { group: "global", keys: ["?"], desc: "단축키 도움말(글 입력 중에는 ⌘/)" },
  { group: "global", keys: ["Esc"], desc: "열린 창 닫기" },
  { group: "chat", keys: ["⌘⇧O"], desc: "요청 목록(목차) 열기·닫기" },
  { group: "chat", keys: ["⌥←", "⌥→"], desc: "하나만 보기에서 앞·뒤 요청" },
  { group: "chat", keys: ["⌘Enter"], desc: "답하기 카드에서 다음·보내기" },
  { group: "composer", keys: ["Enter"], desc: "보내기" },
  { group: "composer", keys: ["⇧Enter"], desc: "줄바꿈" },
  { group: "composer", keys: ["/"], desc: "글 맨 앞에서 — 세션 명령(대화 압축·비우기)·스킬 고르기" },
  { group: "composer", keys: ["#"], desc: "태그 붙이기(이미 있는 태그를 제안)" },
  { group: "composer", keys: ["↑", "↓", "Tab"], desc: "제안 목록에서 고르기" },
  { group: "composer", keys: ["Esc"], desc: "제안 목록·답장 닫기" },
  { group: "composer", keys: ["⌘V"], desc: "이미지 붙여넣기(새 작업 창에서도)" },
  { group: "composer", keys: ["⌘Enter"], desc: "새 작업 창에서 시작" },
  { group: "doc", keys: ["⌥↑", "⌥↓"], desc: "이전·다음 요청 문서(⌥K ⌥J 도)" },
  { group: "doc", keys: ["Esc"], desc: "패널 닫기" },
  { group: "outline", keys: ["↑", "↓"], desc: "줄 옮기기(j k 도)" },
  { group: "outline", keys: ["Enter"], desc: "그 요청으로 가기" },
  { group: "outline", keys: ["Esc"], desc: "목록 닫기" },
];

export const GROUP_ORDER: KeyGroup[] = ["global", "chat", "composer", "doc", "outline"];

/** 도움말 시트의 찾기 — 설명·키·묶음 이름에 낱말이 모두 들어간 줄(대소문자 무시). 키 비교는 kbd 로 바꾼 표기로도 */
export function filterShortcuts(rows: readonly ShortcutRow[], query: string, shown: (k: string) => string = (k) => k): ShortcutRow[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [...rows];
  return rows.filter((r) => {
    const hay = [r.desc, KEYS_TEXT.groups[r.group], ...r.keys, ...r.keys.map(shown)].join(" ").toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}

// ── 빠른 전환 ────────────────────────────────────────────────────────────────

export type QuickAction = { kind: "nth"; n: number } | { kind: "step"; dir: -1 | 1 } | { kind: "focusInput" } | { kind: "help" } | { kind: "palette" };

export interface KeyLike {
  key: string;
  code?: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  isComposing?: boolean;
}

/**
 * 키 → 빠른 전환 동작. ⌘ 조합은 글 입력 중에도 받는다(입력칸에서 바로 다른 세션으로). `?` 는 글 입력 중이 아닐 때만.
 * 모달 창이 열려 있으면 아무것도 받지 않는다(그 창의 키). 한글 입력기에서도 되게 물리 키(`code`)를 먼저 본다.
 */
export function quickAction(e: KeyLike, typing: boolean, modal: boolean): QuickAction | null {
  if (e.isComposing || modal) return null;
  const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
  const code = e.code ?? "";
  if (mod && !e.shiftKey) {
    const digit = /^Digit([1-9])$/.exec(code)?.[1] ?? (/^[1-9]$/.test(e.key) ? e.key : null);
    if (digit) return { kind: "nth", n: Number(digit) };
    if (code === "BracketLeft" || e.key === "[") return { kind: "step", dir: -1 };
    if (code === "BracketRight" || e.key === "]") return { kind: "step", dir: 1 };
    if (code === "KeyL" || e.key.toLowerCase() === "l") return { kind: "focusInput" };
    if (code === "Slash" || e.key === "/") return { kind: "help" };
    if (code === "KeyK" || e.key.toLowerCase() === "k") return { kind: "palette" };
  }
  if (!typing && !e.metaKey && !e.ctrlKey && !e.altKey && e.key === "?") return { kind: "help" };
  return null;
}

/** 사이드바에 보이는 차례(묶음 순서 그대로 — `Sidebar` 와 같은 `groupSessions`) */
export function visibleOrder<T extends { id: string; pinned: boolean; last_at: string | null; must?: number }>(sessions: readonly T[], now: Date = new Date()): string[] {
  return groupSessions([...sessions], now).flatMap((g) => g.items.map((s) => s.id));
}

/** 목록에서 옮겨 갈 세션 — 끝에서 멈춘다(돌아가지 않는다). 지금 세션이 목록에 없으면 다음은 맨 앞, 이전은 맨 뒤 */
export function stepTarget(order: readonly string[], current: string | null, dir: -1 | 1): string | null {
  if (!order.length) return null;
  const i = current ? order.indexOf(current) : -1;
  if (i < 0) return dir > 0 ? order[0] : order[order.length - 1];
  return order[Math.min(order.length - 1, Math.max(0, i + dir))];
}

export function nthTarget(order: readonly string[], n: number): string | null {
  return n >= 1 ? order[n - 1] ?? null : null;
}
