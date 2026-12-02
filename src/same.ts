/**
 * 다시 받아 온 값이 앞의 값과 같은가 — 폴링·이벤트로 통째로 다시 받는 목록이 그대로면 상태를 바꾸지 않아
 * 화면을 다시 그리지 않게 한다(React 는 같은 객체를 넣으면 다시 그리지 않는다).
 *
 * `JSON.stringify(a) === JSON.stringify(b)` 와 같은 판정을 문자열을 만들지 않고, 처음 다른 곳에서 멈추며 한다.
 * - invoke 결과(JSON 으로 풀린 값)에 쓴다 — 함수·Date·Map·NaN 은 다루지 않는다.
 * - 값이 `undefined` 인 키는 없는 키로 본다(JSON 과 같다).
 * - 키 순서는 보지 않는다(같은 Rust 구조체에서 나와 늘 같은 순서다 — 순서만 다른 같은 값이면 앞의 것을 그대로 쓴다).
 */
export function sameJson(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  const arr = Array.isArray(a);
  if (arr !== Array.isArray(b)) return false;
  if (arr) {
    const x = a as unknown[];
    const y = b as unknown[];
    if (x.length !== y.length) return false;
    for (let i = 0; i < x.length; i++) if (!sameJson(x[i], y[i])) return false;
    return true;
  }
  const x = a as Record<string, unknown>;
  const y = b as Record<string, unknown>;
  let n = 0;
  for (const k in x) {
    if (!Object.prototype.hasOwnProperty.call(x, k) || x[k] === undefined) continue;
    n++;
    if (!sameJson(x[k], y[k])) return false;
  }
  let m = 0;
  for (const k in y) if (Object.prototype.hasOwnProperty.call(y, k) && y[k] !== undefined) m++;
  return n === m;
}

/** 상태 갱신 함수에 넘기는 꼴 — 같으면 앞의 값을 그대로(다시 그리지 않음): `setX(keepIfSame(next))`.
 *  앞의 값이 null 일 수 있는 상태(`useState<T | null>`)에도 그대로 넘긴다 */
export function keepIfSame<T>(next: T): <P>(prev: P) => P | T {
  return (prev) => (sameJson(prev, next) ? prev : next);
}

/**
 * 새로 받은 목록에서 내용이 그대로인 항목은 앞의 객체를 다시 쓴다 — memo 로 감싼 줄·카드가 바뀐 것만 다시 그리게.
 * 순서·개수까지 같고 모든 항목이 그대로면 앞의 배열 자체를 돌려준다.
 */
export function keepSameItems<T, K>(prev: T[], next: T[], keyOf: (t: T) => K, same: (a: T, b: T) => boolean = sameJson): T[] {
  if (!prev.length) return next;
  const old = new Map<K, T>();
  for (const t of prev) old.set(keyOf(t), t);
  let all = prev.length === next.length;
  const out = next.map((t, i) => {
    const o = old.get(keyOf(t));
    if (o !== undefined && same(o, t)) {
      if (prev[i] !== o) all = false;
      return o;
    }
    all = false;
    return t;
  });
  return all ? prev : out;
}

/** 요청(turn)의 자주 바뀌는 칸 — 진행 중인 요청은 활동 시각·상태·응답 길이가 먼저 바뀐다 */
interface TurnLike {
  id: number;
  status?: unknown;
  last_activity_at?: unknown;
  ended_at?: unknown;
  read_at?: unknown;
  starred?: unknown;
  response_text?: string | null;
}

/**
 * 요청 두 개가 같은가 — 자주 바뀌는 칸(id·활동 시각·상태·끝난 시각·읽음·별표·응답 길이)이 다르면 바로 다르다고 하고,
 * 그것이 모두 같을 때만 전체를 구조로 비교한다(응답 전문 문자열을 새로 만들지 않는다).
 * 갱신 시각만으로 가르지 않는 것은 읽음·별표·태그·요약처럼 활동 시각을 바꾸지 않는 사용자 상태 변화도 놓치지 않기 위해서다.
 */
export function sameTurn(a: TurnLike, b: TurnLike): boolean {
  if (a === b) return true;
  if (
    a.id !== b.id ||
    a.last_activity_at !== b.last_activity_at ||
    a.status !== b.status ||
    a.ended_at !== b.ended_at ||
    a.read_at !== b.read_at ||
    a.starred !== b.starred ||
    (a.response_text?.length ?? -1) !== (b.response_text?.length ?? -1)
  )
    return false;
  return sameJson(a, b);
}

/** 대화는 수집기가 알릴 때마다(작업 중이면 1.5초마다) 통째로 다시 받는다 — 그대로인 요청은 앞의 객체를 */
export function keepSameTurns<T extends TurnLike>(prev: T[], next: T[]): T[] {
  return keepSameItems(prev, next, (t) => t.id, sameTurn);
}
