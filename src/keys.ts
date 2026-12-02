export const IS_MAC = navigator.userAgent.includes("Mac");

/**
 * 창 손잡이 = 맨 위 오크 바 전체(사이드바 첫 줄 · 대화 머리 · 문서 머리 · 빈 화면 머리). 바에 `data-tauri-drag-region="deep"` 을 단다 —
 * Tauri 2.11 드래그 스크립트가 바 아래 어디를 눌러도 창을 끌고(두 번 누르면 최대화·되돌리기), 단추·링크·입력·label·tabindex 요소는 스스로 빠진다.
 * 바 안에 떠 그려지는 메뉴·창(더보기 메뉴·셸 고르기·복사 실패 창)은 `data-tauri-drag-region="false"` 로 막는다(메뉴 여백·구분선을 누르면 창이 끌리던 것).
 * 예전엔 속성 값 없이 달아 **바 자신**을 누를 때만 끌렸다 — 제목·앱 이름이 바 폭 대부분을 덮어 잡히는 곳이 여백 몇 px 뿐이었다.
 */
export const DRAG_HINT = "끌어서 창 옮기기 · 두 번 눌러 창 크게/원래대로";

/**
 * 글을 쓰는 중인 곳인가 — 입력칸·여러 줄 입력칸(입력창·예약 창)·고르기·편집 가능한 영역.
 * 창 전체에 건 단축키(문서 패널의 Esc·⌥↑↓ 등)는 여기서 난 키를 건드리지 않는다
 * (예약 창 textarea 에서 Esc 를 누르면 예약 창과 함께 뒤의 문서 패널까지 닫혔다).
 */
export function isTypingTarget(el: { tagName?: string; isContentEditable?: boolean } | null | undefined): boolean {
  if (!el) return false;
  const tag = (el.tagName ?? "").toUpperCase();
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el.isContentEditable === true;
}

/** 문서처럼 `querySelector` 만 있으면 되는 것(시험은 가짜를 넘긴다) */
type Root = { querySelector(selector: string): unknown } | null | undefined;

/** 모달 창(`aria-modal="true"` — 예약·설정·새 작업·이미지 보기 등)이 열려 있나 */
export function modalOpen(root: Root): boolean {
  return !!root?.querySelector('[aria-modal="true"]');
}

/**
 * 창 전체에 건 패널 단축키(문서 패널의 Esc·⌥↑↓)가 이 키를 받아도 되나 — 글 입력 중이거나 모달 창이 열려 있으면 받지 않는다.
 * 열린 모달이 먼저: 예약 창(창 전체 keydown 으로 Esc 를 받는다)이 떠 있을 때 Esc 한 번에 뒤의 문서 패널까지 닫히던 것.
 * 리스너는 건 순서대로 불려 먼저 열린 문서 패널이 모달보다 먼저 받기 때문에 "이미 처리됐나"로는 못 가린다 — 열림 상태로 가린다.
 */
export function panelTakesKey(target: Parameters<typeof isTypingTarget>[0], root: Root): boolean {
  return !isTypingTarget(target) && !modalOpen(root);
}

/** 단축키 표기 — macOS 는 그대로(⌘⇧F), 그 밖은 Ctrl+Shift+F. 처리기는 metaKey·ctrlKey 둘 다 받는다 */
export function kbd(keys: string): string {
  if (IS_MAC) return keys;
  return keys.replace(/⌘/g, "Ctrl+").replace(/⇧/g, "Shift+").replace(/⌥/g, "Alt+");
}
