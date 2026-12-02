import { useCallback, useSyncExternalStore, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle, SquareTerminal } from "lucide-react";
import type { MenuEntry } from "./Menu";
import { parseTerminalApp, TERMINAL_APPS, TERMINAL_STORAGE_KEY, TERMINAL_TEXT, termFails, type TerminalAppId } from "../terminalOpen";
import "../terminal.css";

// ── 고른 터미널 앱(이 기기 화면 설정 · 웹뷰 저장소) ─────────────────────────────
const subs = new Set<() => void>();
function readApp(): TerminalAppId {
  try {
    return parseTerminalApp(window.localStorage.getItem(TERMINAL_STORAGE_KEY));
  } catch {
    return "terminal";
  }
}
function setApp(id: TerminalAppId) {
  try {
    window.localStorage.setItem(TERMINAL_STORAGE_KEY, id);
  } catch {
    /* 저장소를 못 쓰면 기본 앱 */
  }
  subs.forEach((f) => f());
}
function useTerminalApp(): TerminalAppId {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    readApp,
    () => "terminal",
  );
}

/**
 * 대화 머리 › 더보기의 "터미널에서 작업 폴더 열기" 항목과 실패 안내 띠.
 * 폴더는 Rust 가 세션 id 로 찾는다(화면은 경로를 넘기지 않는다). 실패하면 띠가 [닫기]를 누를 때까지 남는다(잠깐 떴다 사라지는 알림이 아니다).
 * 안내는 세션별 저장소(`termFails`)에 둔다 — 다른 세션에 다녀와도(대화 화면을 새로 그려도) 그 세션으로 돌아오면 그대로 보인다.
 */
export function useTerminalOpen(sessionId: string): { item: MenuEntry; notice: ReactNode } {
  const err = useSyncExternalStore(
    termFails.subscribe,
    () => termFails.get(sessionId),
    () => null,
  );
  const setErr = useCallback((m: string | null) => termFails.set(sessionId, m), [sessionId]);
  const open = useCallback(async () => {
    setErr(null);
    try {
      await invoke<string>("open_in_terminal", { sessionId, app: readApp() });
    } catch (e) {
      setErr(String(e));
    }
  }, [sessionId, setErr]);
  const item: MenuEntry = { label: TERMINAL_TEXT.menu, icon: <SquareTerminal size={14} />, title: TERMINAL_TEXT.menuTitle, onClick: () => void open() };
  const notice = err && (
    <div className="term-fail" role="alert">
      <AlertTriangle size={14} aria-hidden />
      <span className="term-fail-msg">
        {TERMINAL_TEXT.failHead} — {err}
      </span>
      <button className="text-btn" onClick={() => void open()}>
        {TERMINAL_TEXT.retry}
      </button>
      <button className="text-btn" onClick={() => setErr(null)}>
        {TERMINAL_TEXT.close}
      </button>
    </div>
  );
  return { item, notice };
}

/** 설정 › 일반 › 터미널 앱 — macOS 에서 작업 폴더를 열 앱 */
export function TerminalAppSection() {
  const cur = useTerminalApp();
  return (
    <section className="set">
      <h3>터미널 앱</h3>
      <div className="set-row">
        <div className="seg" role="radiogroup" aria-label="터미널 앱">
          {TERMINAL_APPS.map((a) => (
            <button key={a.id} role="radio" aria-checked={cur === a.id} className={cur === a.id ? "on" : ""} onClick={() => setApp(a.id)}>
              {a.label}
            </button>
          ))}
        </div>
      </div>
      <p className="set-note">
        대화 머리의 더보기 › 「{TERMINAL_TEXT.menu}」가 이 앱으로 세션의 작업 폴더를 엽니다(macOS). Windows 는 새 명령 창을 그 폴더에서 엽니다.
      </p>
    </section>
  );
}
