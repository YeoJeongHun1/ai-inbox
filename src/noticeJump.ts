/**
 * OS 알림 → 그 세션 열기. Rust `notice_jump.rs` 가 알림 뒤 30초 안에 앱이 앞으로 오면 `notice-open` 을 보낸다
 * (알림 플러그인이 데스크톱에서 클릭 콜백을 주지 않아 창 초점으로 대신한다 — 그 모듈 머리말).
 * 옮길지·목록 표시만 할지는 `noticePolicy.ts` 가 정한다(초안이 있거나 방금 세션을 골랐거나 설정이 꺼졌으면 표시만).
 */
import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { FLASH_MS, noticeAction, noticeTarget, type NoticeTarget } from "./noticePolicy";
import { hasDraft } from "./components/Composer";
import { hasAttachDraft } from "./components/Attachments";
import "./noticeFlash.css";

export { noticeTarget, type NoticeTarget };

let pickedAt: number | null = null;

/** 세션을 직접 골랐다(목록·빠른 전환) — 방금 고른 세션을 알림이 덮지 않게 */
export function notePick() {
  pickedAt = Date.now();
}

/** 목록에서 그 세션 줄을 잠깐 표시(보이게 스크롤) — 줄이 없으면(접힌 묶음·걸러짐) 조용히 넘어간다 */
export function flashSessionRow(id: string) {
  const row = Array.from(document.querySelectorAll<HTMLElement>(".session[data-sid]")).find((el) => el.dataset.sid === id);
  if (!row) return;
  row.classList.remove("notice-flash");
  void row.offsetWidth; // 같은 줄을 거듭 표시할 때 애니메이션을 다시 시작
  row.classList.add("notice-flash");
  row.scrollIntoView({ block: "nearest" });
  window.setTimeout(() => row.classList.remove("notice-flash"), FLASH_MS);
}

/** `open` — 옮기기로 정했을 때만 부른다 · `current` — 지금 보고 있는 세션 */
export function useNoticeOpen(open: (t: NoticeTarget) => void, current: () => string | null) {
  const ref = useRef({ open, current });
  ref.current = { open, current };
  useEffect(() => {
    const un = listen("notice-open", (e) => {
      const t = noticeTarget(e.payload);
      if (!t) return;
      const selected = ref.current.current();
      const draft = !!selected && (hasDraft(selected) || hasAttachDraft(selected));
      const act = noticeAction(t, { selected, draft, pickedAgoMs: pickedAt === null ? null : Date.now() - pickedAt });
      if (act === "open") ref.current.open(t);
      else if (act === "flash") flashSessionRow(t.session_id);
    });
    return () => {
      un.then((f) => f());
    };
  }, []);
}
