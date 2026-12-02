// 세션 전환 깜빡임 막기 — 대화 칸은 세션마다 새로 마운트되고(App `key={세션}`) 첫 페이지를 받을 때까지 비어 있었다(1200턴 세션 약 70ms).
// 1. 최근 본 세션의 첫 페이지를 몇 개 기억해 두고, 다시 열면 그것부터 그린 뒤 새로 받는다.
// 2. 처음 여는 세션은 받는 동안 앞 세션 화면을 그대로 둔다(입력 막음) — 받아 오면 바꾼다. 상한(capMs)을 넘기면 그냥 바꾼다.
// 어느 경우든 **세션 열쇠가 맞는 페이지만** 그린다: 기억한 페이지의 session.id 가 연 세션과 다르면 쓰지 않는다.
import type { ChatPage } from "./api";

/** 기억해 둘 세션 수 — 첫 페이지(최대 80요청)만이라 메모리는 몇 MB 안쪽 */
export const CHAT_CACHE_MAX = 8;

export interface ChatCache {
  get(sessionId: string): ChatPage | null;
  put(page: ChatPage): void;
  forget(sessionId: string): void;
  /** 같은 세션을 동시에 두 번 받지 않는다 — 미리 받기와 대화 칸의 첫 받기가 한 요청을 나눈다 */
  fetch(sessionId: string, get: (id: string) => Promise<ChatPage>): Promise<ChatPage>;
  size(): number;
}

export function makeChatCache(max = CHAT_CACHE_MAX): ChatCache {
  const pages = new Map<string, ChatPage>();
  const inflight = new Map<string, Promise<ChatPage>>();
  const cache: ChatCache = {
    get(id) {
      const p = pages.get(id);
      if (!p) return null;
      // 열쇠 검사 — 다른 세션 페이지가 섞여 들어갔으면 버린다
      if (p.session.id !== id) {
        pages.delete(id);
        return null;
      }
      return p;
    },
    put(page) {
      const id = page.session.id;
      pages.delete(id); // 맨 뒤(가장 최근)로
      pages.set(id, page);
      while (pages.size > max) {
        const oldest = pages.keys().next().value as string;
        pages.delete(oldest);
      }
    },
    forget(id) {
      pages.delete(id);
    },
    fetch(id, get) {
      const running = inflight.get(id);
      if (running) return running;
      const p = get(id)
        .then((page) => {
          if (page.session.id === id) cache.put(page);
          return page;
        })
        .finally(() => inflight.delete(id));
      inflight.set(id, p);
      return p;
    },
    size: () => pages.size,
  };
  return cache;
}

/** 앱 전체가 함께 쓰는 하나 */
export const chatCache = makeChatCache();

/** 대화 칸이 보일 세션 — 고른 세션(selected)과 다를 수 있다(받는 동안 앞 세션을 붙들고 있을 때) */
export interface ShownState {
  shown: string | null;
  /** 고른 세션을 받는 중이라 앞 세션을 붙들고 있다 — 그 화면은 입력을 막는다 */
  holding: boolean;
}

/** 고른 세션이 바뀌었을 때 곧바로 바꿀지(true) 받는 동안 앞 화면을 붙들지(false) */
export function switchNow(prevShown: string | null, selected: string | null, cached: boolean): boolean {
  if (selected == null) return true; // 닫기
  if (prevShown == null) return true; // 붙들 화면이 없다
  if (prevShown === selected) return true;
  return cached; // 기억한 페이지가 있으면 바로 그 페이지로
}
