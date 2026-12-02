/**
 * 명령 팔레트(⌘K)의 항목 만들기 — 명령 표 · 세션 → 항목 · 설정 항목 → 항목.
 * 설정 항목은 `settingsIndex` 의 `SETTINGS_ENTRIES` 를 **읽기만** 한다(설정 화면 검색과 같은 정의 · 이동은 설정 창의 `initialJump`).
 * 명령을 더하면 App 의 실행 표(`Record<PaletteCommandId, …>`)가 타입 검사로 빠진 것을 막는다.
 */
import type { PaletteItem } from "./palette.ts";

export interface PaletteCommandDef {
  id: string;
  title: string;
  keys?: string;
  keywords: readonly string[];
  /** session = 열린 세션이 있을 때만 · unpinned/pinned = 열린 세션의 고정 여부에 따라 */
  needs?: "session" | "unpinned" | "pinned";
}

export const PALETTE_COMMANDS = [
  { id: "new-task", title: "새 작업 시작", keys: "⌘N", keywords: ["new", "task", "start", "만들기", "백그라운드"] },
  { id: "find", title: "세션 찾기 — 이름·요청·응답", keys: "⌘F", keywords: ["find", "search", "검색", "찾기"] },
  { id: "archive", title: "기록 — 지난 대화 검색·보낸 메시지·이미지·세션 정리", keys: "⌘⇧F", keywords: ["archive", "history", "보관함", "이미지", "검색"] },
  { id: "history-chat", title: "대화 이력 찾기(AI 에게 묻기)", keys: "⌘⇧H", keywords: ["history", "ai", "이력", "물어보기"] },
  { id: "settings", title: "설정 열기", keys: "⌘,", keywords: ["settings", "preferences", "환경설정", "옵션"] },
  { id: "keys", title: "단축키 도움말", keys: "?", keywords: ["shortcut", "keyboard", "keys", "help", "단축키", "키보드"] },
  { id: "focus-input", title: "입력칸으로", keys: "⌘L", keywords: ["input", "composer", "focus", "글쓰기"], needs: "session" },
  { id: "prev", title: "이전 세션", keys: "⌘[", keywords: ["previous", "prev", "위"] },
  { id: "next", title: "다음 세션", keys: "⌘]", keywords: ["next", "아래"] },
  { id: "read-all", title: "모든 세션 읽음으로 표시", keywords: ["read", "mark", "unread", "안 읽음", "모두 읽음"] },
  { id: "tidy", title: "끝난 세션 정리", keywords: ["tidy", "clean", "정리", "치우기", "보관"] },
  { id: "sched", title: "예약 전송 목록", keywords: ["schedule", "예약", "보내기", "시각"] },
  { id: "phone", title: "폰 연결", keywords: ["phone", "mobile", "코노티", "기기", "pair"] },
  { id: "tags", title: "태그 관리", keywords: ["tag", "tags", "label", "태그", "규칙"] },
  { id: "decide", title: "/clear 로 끝난 대화 정하기", keywords: ["clear", "keep", "이력", "보관", "결정"] },
  { id: "filter-all", title: "목록: 전체", keywords: ["filter", "all", "보기", "필터"] },
  { id: "filter-unread", title: "목록: 안 읽음만", keywords: ["filter", "unread", "보기", "필터"] },
  { id: "filter-attention", title: "목록: 확인 필요만", keywords: ["filter", "attention", "답", "보기", "필터"] },
  { id: "filter-active", title: "목록: 진행 중만", keywords: ["filter", "active", "running", "실행", "보기", "필터"] },
  { id: "filter-history", title: "목록: 이력(/clear 뒤 보관)", keywords: ["filter", "history", "clear", "보기", "필터"] },
  { id: "session-pin", title: "이 세션 고정", keywords: ["pin", "고정", "맨 위"], needs: "unpinned" },
  { id: "session-unpin", title: "이 세션 고정 풀기", keywords: ["unpin", "고정 해제"], needs: "pinned" },
  { id: "session-read", title: "이 세션 읽음으로 표시", keywords: ["read", "mark", "읽음"], needs: "session" },
  { id: "session-archive", title: "이 세션 보관", keywords: ["archive", "hide", "숨기기", "보관함"], needs: "session" },
] as const satisfies readonly PaletteCommandDef[];

export type PaletteCommandId = (typeof PALETTE_COMMANDS)[number]["id"];

/** 지금 상태에서 쓸 수 있는 명령 → 항목 */
export function commandItems(current: { pinned: boolean } | null, shown: (k: string) => string = (k) => k): PaletteItem[] {
  return (PALETTE_COMMANDS as readonly PaletteCommandDef[])
    .filter((c) => !c.needs || (current && (c.needs === "session" || (c.needs === "pinned") === current.pinned)))
    .map((c) => ({ key: `c:${c.id}`, kind: "command" as const, title: c.title, keys: c.keys ? shown(c.keys) : undefined, keywords: c.keywords }));
}

export interface SessionLike {
  id: string;
  name: string;
  project_name: string | null;
  git_branch: string | null;
  last_preview: string;
  last_ask?: string | null;
  agent?: string;
}

/** 세션 → 항목. 부제 = 프로젝트 · 브랜치, 본문 = 묻는 줄 · 최근 글 미리보기 */
export function sessionItems(sessions: readonly SessionLike[]): PaletteItem[] {
  return sessions.map((s) => ({
    key: `s:${s.id}`,
    kind: "session" as const,
    title: s.name || "(이름 없음)",
    sub: [s.project_name, s.git_branch].filter(Boolean).join(" · ") || undefined,
    extra: [s.last_ask, s.last_preview].filter(Boolean).join(" · ") || undefined,
    keywords: s.agent ? [s.agent] : undefined,
  }));
}

export interface SettingLike {
  id: string;
  cat: string;
  title: string;
  desc: string;
  keywords: readonly string[];
  requires?: string;
}

/** 설정 항목 → 항목. 부제 = "설정 › 범주", 본문 = 설명. `requires` 가 붙은 항목은 그 기능이 있는 빌드에서만 */
export function settingItems(entries: readonly SettingLike[], catLabel: (c: string) => string, features: { p2p: boolean }, shown: (k: string) => string = (k) => k): PaletteItem[] {
  return entries
    .filter((e) => !e.requires || (e.requires === "p2p" && features.p2p))
    .map((e) => ({ key: `set:${e.id}`, kind: "setting" as const, title: shown(e.title), sub: `설정 › ${catLabel(e.cat)}`, extra: shown(e.desc), keywords: e.keywords }));
}

/** 맨 끝 "본문까지 찾기" 줄 — 사이드바 찾기(DB 의 모든 요청·응답 글)로 넘긴다 */
export function bodyItem(q: string): PaletteItem {
  return { key: "body", kind: "body", title: `본문까지 찾기: “${q}”`, sub: "사이드바 찾기 — 모든 요청·응답 글에서(⌘F)", arg: q };
}

export const PALETTE_TEXT = {
  title: "명령 팔레트",
  placeholder: "명령 · 세션 · 설정 찾기 (초성도 됩니다)",
  count: (n: number) => `결과 ${n}개`,
  empty: "맞는 항목이 없습니다 — Enter 로 본문까지 찾습니다",
  groups: { command: "명령", session: "세션", setting: "설정", body: "본문" } as Record<PaletteItem["kind"], string>,
  hint: "↑↓ 고르기 · Enter 실행 · Esc 닫기",
  more: (n: number) => `외 ${n}개 — 더 좁혀 찾으세요`,
};
