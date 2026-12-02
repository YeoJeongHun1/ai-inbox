/**
 * 실패해도 화면에 알리지 않는 호출(폴링·보조 조회·정리 동작)의 실패를 개발 도구 콘솔에 한 줄 남긴다 — 화면 동작은 그대로다
 * (`.catch(() => {})` 처럼 실패를 삼키고 undefined 로 끝난다).
 * 앱에는 프론트 기록 파일이 없다(Rust 쪽 relay.log 만) — 배포판은 개발 도구가 꺼져 있어 사용자에게 보이지 않는다.
 * 같은 곳에서 같은 오류가 이어지면(5초 폴링 등) 처음 한 번만 남기고, 오류가 바뀌면 다시 남긴다.
 */
const last = new Map<string, string>();

/** 남길 한 줄(길면 자른다) */
export function quietLine(e: unknown): string {
  const s = e instanceof Error ? `${e.name}: ${e.message}` : String(e);
  return s.length > 300 ? `${s.slice(0, 300)}…` : s;
}

/** `.catch(quiet("어디"))` — 실패를 삼키되 디버그 기록 한 줄 */
export function quiet(where: string): (e: unknown) => void {
  return (e) => {
    const line = quietLine(e);
    if (last.get(where) === line) return;
    last.set(where, line);
    console.debug(`[무시한 실패] ${where}: ${line}`);
  };
}
