// 세션에 들어간 폰 답의 머리말 — Rust `conoti.rs` 의 `REPLY_HEADER`·`LEGACY_REPLY_HEADER` 와 글자 그대로 같아야 한다
// (`tests/headers.test.ts` 가 대조한다). 의존성 없는 모듈이라 `npm test` 가 그대로 불러 시험한다.

/** 폰 답이 세션에 들어갈 때 붙는 머리말 */
export const REPLY_HEADER = "폰에서 온 사용자 답 (Conoti AI · 코노티)";
/** 0.11 이하(옛 이름 AI Inbox)가 넣은 머리말 — 기록에 영구히 남아 계속 알아본다(새로 보내지 않는다) */
export const LEGACY_REPLY_HEADER = "폰에서 온 사용자 답 (AI Inbox · 코노티)";
const REPLY_HEADERS = [REPLY_HEADER, LEGACY_REPLY_HEADER];

/** 폰에서 온 요청이면 머리말(새·옛)을 떼고 (요청 제목, 답 본문) */
export function phoneReply(prompt: string | null): { title: string | null; body: string } | null {
  if (!prompt) return null;
  const head = REPLY_HEADERS.find((h) => prompt.startsWith(h));
  if (head === undefined) return null;
  const rest = prompt.slice(head.length).replace(/^\n/, "");
  const m = rest.match(/^요청: (.*)\n\n([\s\S]*)$/);
  if (m) return { title: m[1], body: m[2] };
  // 이미지만 보낸 답: 경로 목록을 떼면 본문 없이 제목 줄만 남는다
  const only = rest.match(/^요청: ([^\n]*)$/);
  return only ? { title: only[1].trim(), body: "" } : { title: null, body: rest.trim() };
}
