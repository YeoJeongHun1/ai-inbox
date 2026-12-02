// 모델 호출 하루 상한 설정 — 설정 화면의 입력 검증 · "제한 없음" 확인 창 · 사용량 표시.
// 저장 규칙은 Rust `llm::store_cap` 과 같다: 빈 값 = 기본값으로 되돌림 · "unlimited" = 제한 없음 · 1~최댓값 정수.
// 이 설정은 이 PC 의 설정 화면에서만 바꾼다 — 폰 rpc 에는 이 설정을 쓰는 길이 없다(relay/daily_cap_tests.rs).

export const CAP_UNLIMITED = "unlimited";

/** 사용량 한 줄 — "오늘 37/100회" · 제한 없음이면 "오늘 37회" */
export function capUsage(calls: number, cap: number | null): string {
  return cap == null ? `오늘 ${calls}회` : `오늘 ${calls}/${cap}회`;
}

const fmt = (n: number) => n.toLocaleString("en-US");

/** 숫자 입력 검증 — 1~max 정수만(앞뒤 공백은 무시, 앞자리 0 은 정리). 소수·음수·지수·글자·빈 값은 오류 */
export function checkCapInput(text: string, max: number): { value: string } | { error: string } {
  const t = text.trim();
  const n = /^\d{1,9}$/.test(t) ? Number(t) : NaN;
  if (!(n >= 1 && n <= max)) return { error: `하루 호출 한도는 1~${fmt(max)}회 사이의 정수로 넣으세요` };
  return { value: String(n) };
}

/** "제한 없음"을 고를 때의 확인 창 문구 */
export function unlimitedConfirm(name: string): string {
  return `${name}의 하루 호출 한도를 없애면 호출한 만큼 구독 사용량이 쓰입니다. 계속하시겠습니까?`;
}

export type CapAction = { kind: "number"; text: string } | { kind: "unlimited" } | { kind: "default" };
export type CapResult = { saved: string } | { cancelled: true } | { error: string };

/** 저장할 값을 정해 저장한다 — 숫자는 검증(틀리면 저장하지 않음), 제한 없음은 확인을 받은 뒤에만, 기본값은 빈 값("") */
export async function applyCap(
  a: CapAction,
  o: { max: number; name: string; confirm: (msg: string) => boolean; save: (value: string) => Promise<void> },
): Promise<CapResult> {
  let value: string;
  if (a.kind === "number") {
    const c = checkCapInput(a.text, o.max);
    if ("error" in c) return c;
    value = c.value;
  } else if (a.kind === "unlimited") {
    if (!o.confirm(unlimitedConfirm(o.name))) return { cancelled: true };
    value = CAP_UNLIMITED;
  } else {
    value = "";
  }
  await o.save(value);
  return { saved: value };
}

/** 저장한 뒤의 알림 문구 */
export function capSavedMessage(value: string, def: number): string {
  if (value === "") return `하루 호출 한도를 기본값(${fmt(def)}회)으로 되돌렸습니다`;
  if (value === CAP_UNLIMITED) return "하루 호출 한도를 없앴습니다 — 호출한 만큼 구독 사용량이 쓰입니다";
  return `하루 호출 한도를 ${fmt(Number(value))}회로 바꿨습니다`;
}
