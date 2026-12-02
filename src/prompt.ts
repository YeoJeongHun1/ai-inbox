// 응답 대기 요청 — 화면 쪽 규칙. 설문·선택 답 글 짓기 · 민감 칸 가림 · 민감 낱말 · 검토 필요 여부 · 대기 시간 표기.
// 🚨 글 짓기(composeAnswer)·가림(maskSecrets)·민감 낱말(isSensitive)은 Rust `src-tauri/src/prompt.rs` 와 글자 단위로 같아야 한다 —
// 공용 시험값 `src-tauri/tests/fixtures/prompt_vectors.json`(바꾸면 둘 다 고치고 시험값을 다시 만든다).
// 이 파일은 런타임 import 가 없어야 한다(`node --test tests/` 가 타입만 지우고 그대로 읽는다).

export const ANSWER_HEAD = "질문에 답합니다.";
export const SECRET_MARK = "[민감]";
export const SECRET_MASKED = "●●●● (민감 — 이 앱에는 남기지 않음)";
export const SECRET_NOTE = "※ [민감] 표시한 답은 응답에 다시 옮겨 적지 말아 주세요.";
export const NO_ANSWER = "(답 안 함)";
export const OTHER = "기타: ";
const ARROW = "   → ";
const CONT = "     ";
export const MAX_QUESTIONS = 12;
export const MAX_ANSWER = 2000;
/** 보낸 말 한 개 상한(Rust `conoti::MAX_REPLY_CHARS`) */
export const MAX_REPLY_CHARS = 4000;
const Q_CLIP = 300;

/** 공백으로 보는 글자 — Rust `WS` 와 같은 집합 */
const WS_RUN = /[ \t\n\r\v\f 　]+/;
const WS_END = /[ \t\n\r\v\f 　]+$/;
const WS_ONLY = /^[ \t\n\r\v\f 　]*$/;

export type QKind = "single" | "multi" | "text";

/** 카드의 질문 하나(Rust `prompt::Question`) */
export interface PQuestion {
  text: string;
  kind: QKind;
  options: string[];
  required: boolean;
  secret: boolean;
  /** 화면 전용 — 질문의 "(예: …)" (Rust 로 보내지 않는다) */
  placeholder?: string | null;
}

/** 질문 하나의 답(Rust `prompt::Answer`) */
export interface PAnswer {
  choice: string[];
  other: string | null;
  text: string | null;
  skip: boolean;
}

export const emptyAnswer = (): PAnswer => ({ choice: [], other: null, text: null, skip: false });

/** 글자 수 — 유니코드 코드 포인트(Rust `chars().count()` 와 같게) */
export const charCount = (s: string) => [...s].length;

function oneLine(s: string): string {
  return s.split(WS_RUN).filter(Boolean).join(" ");
}

function clip(s: string, n: number): string {
  const cs = [...s];
  return cs.length <= n ? s : cs.slice(0, n - 1).join("") + "…";
}

function valueOf(q: PQuestion, a: PAnswer): string {
  if (a.skip) return "";
  if (q.kind === "text") return a.text ?? "";
  const parts = q.options.filter((o) => a.choice.includes(o)).map(oneLine);
  const other = oneLine(a.other ?? "");
  if (other) parts.push(OTHER + other);
  return parts.join(", ");
}

function answerLines(v: string): string[] {
  return v
    .replace(/\r\n/g, "\n")
    .replace(/\r/g, "\n")
    .split("\n")
    .map((l) => l.replace(WS_END, ""))
    .filter((l) => !WS_ONLY.test(l));
}

/** 세션에 넣을 답 글(Rust `prompt::compose_answer` 와 같다) */
export function composeAnswer(questions: PQuestion[], answers: PAnswer[]): string {
  const out = [ANSWER_HEAD];
  questions.forEach((q, i) => {
    const a = answers[i] ?? emptyAnswer();
    out.push(`${i + 1}. ${clip(oneLine(q.text), Q_CLIP)}${q.secret ? ` ${SECRET_MARK}` : ""}`);
    const ls = answerLines(valueOf(q, a));
    if (!ls.length) ls.push(NO_ANSWER);
    ls.forEach((l, k) => out.push((k === 0 ? ARROW : CONT) + l));
  });
  if (questions.some((q) => q.secret)) out.push("", SECRET_NOTE);
  return out.join("\n");
}

function isQuestionLine(l: string): boolean {
  return /^[0-9]{1,2}\. /.test(l);
}

/** 민감 칸 값을 가린다(Rust `prompt::mask_secrets` 와 같다) — 답 글 머리 뒤의 `[민감]` 질문 아래 답 줄들을 한 줄로 */
export function maskSecrets(text: string): string {
  const lines = text.split("\n");
  const start = lines.indexOf(ANSWER_HEAD);
  if (start < 0) return text;
  const mark = ` ${SECRET_MARK}`;
  const out = lines.slice(0, start + 1);
  let masking = false;
  let emitted = false;
  for (const l of lines.slice(start + 1)) {
    if (masking && (l.startsWith(ARROW) || l.startsWith(CONT))) {
      if (!emitted) {
        out.push(ARROW + SECRET_MASKED);
        emitted = true;
      }
      continue;
    }
    masking = isQuestionLine(l) && l.endsWith(mark);
    emitted = false;
    out.push(l);
  }
  return out.join("\n");
}

const SENSITIVE_PLAIN = [
  "연봉", "급여", "월급", "소득", "계좌", "카드번호", "카드 번호", "비밀번호", "비번", "주민", "여권", "전화번호", "휴대폰", "핸드폰", "생년월일",
  "인증번호", "보안코드", "보안 코드", "신분증", "운전면허", "토큰", "api 키", "api키", "시크릿", "패스워드", "password", "passcode", "passphrase", "api key",
  "apikey", "api_key", "salary", "account number", "bank account", "credit card", "card number", "social security", "phone number",
  "date of birth",
];
const SENSITIVE_WORDS = ["pin", "otp", "ssn", "cvv", "cvc", "iban", "token", "secret", "pw"];

/** 민감해 보이는 질문인가(Rust `prompt::is_sensitive` 와 같다) — 기본으로 "민감"을 켤 칸. 대소문자는 ASCII 만 접는다 */
export function isSensitive(text: string): boolean {
  const t = oneLine(text.replace(/[A-Z]/g, (c) => c.toLowerCase()));
  if (SENSITIVE_PLAIN.some((k) => t.includes(k))) return true;
  // "암호"(비밀번호라는 뜻) — 바로 뒤가 '화'·'학'인 "암호화"·"암호학"(기술 이름)은 빼고(Rust `has_cipher_word`)
  for (let s = t.indexOf("암호"); s >= 0; s = t.indexOf("암호", s + 1)) {
    if (t[s + 2] !== "화" && t[s + 2] !== "학") return true;
  }
  const word = (c: string | undefined) => !!c && /[a-z0-9_]/.test(c);
  return SENSITIVE_WORDS.some((w) => {
    for (let s = t.indexOf(w); s >= 0; s = t.indexOf(w, s + 1)) {
      if (!word(t[s - 1]) && !word(t[s + w.length])) return true;
    }
    return false;
  });
}

/** 보내기 전 검토를 거치나 — 설문(글 칸)·여러 질문·여러 개 고름은 늘, 하나만 고르는 질문 하나는 바로 보낸다 */
export function needsReview(questions: Pick<PQuestion, "kind">[]): boolean {
  return questions.length !== 1 || questions[0].kind !== "single";
}

/** 답이 비었나(필수 표시·보내기 단추) */
export function answered(q: PQuestion, a: PAnswer): boolean {
  if (a.skip) return true;
  return answerLines(valueOf(q, a)).length > 0;
}

/** 아직 답하지 않은 필수 질문 번호(1부터) */
export function missingRequired(questions: PQuestion[], answers: PAnswer[]): number[] {
  return questions.flatMap((q, i) => (q.required && !answered(q, answers[i] ?? emptyAnswer()) ? [i + 1] : []));
}

/** 검토 화면에 보일 글 — 보낼 글 그대로, 민감 칸 값만 가린 것 */
export function reviewText(questions: PQuestion[], answers: PAnswer[]): string {
  return maskSecrets(composeAnswer(questions, answers));
}

/** 답 값은 이 상태(화면 메모리)에만 보관한다. 대기열에 넣었다는 응답은 전달 성공이 아니다. */
export interface AnswerDraft {
  answers: PAnswer[];
  secrets: boolean[];
  stage: "edit" | "review" | "sending" | "pending" | "done";
  rid: string | null;
  err: string | null;
  deliveryFailed: boolean;
  /** 이 카드에서 전송을 시작했거나 보낸 기록이 있음 — 목록 갱신으로 마지막 요청이 바뀌어도 폼을 유지한다. */
  attempted: boolean;
}

export interface AnswerDelivery {
  rid: string | null;
  state: string | null;
  note?: string | null;
}

export type AnswerDraftAction =
  | { type: "answer"; index: number; answer: PAnswer }
  | { type: "secret"; index: number; secret: boolean }
  | { type: "stage"; stage: "edit" | "review" | "sending" }
  | { type: "failed"; note: string }
  | { type: "invalid"; note: string }
  | { type: "accepted"; delivery: AnswerDelivery }
  | { type: "observed"; delivery: AnswerDelivery }
  | { type: "cancel" };

/** 보낸 말 줄이 지워졌고 전달을 본 적이 없는 답(앱 상태 `gone`) — 카드를 굳히지 않고 고치기·다시 보내기로 돌린다 */
export const GONE_NOTE = "전달 기록이 없습니다 — 전달되기 전에 보낸 기록이 지워졌습니다. 필요하면 고쳐서 다시 보내세요";

function deliveryDraft(draft: AnswerDraft, delivery: AnswerDelivery): AnswerDraft {
  const next = { ...draft, rid: delivery.rid, attempted: true };
  if (delivery.state === "delivered" || delivery.state === "handled") {
    return { ...next, answers: draft.answers.map(emptyAnswer), stage: "done", err: null, deliveryFailed: false };
  }
  if (delivery.state === "rejected") {
    return { ...next, stage: "edit", err: `보내지 못함${delivery.note ? ` — ${delivery.note}` : ""}`, deliveryFailed: true };
  }
  if (delivery.state === "gone") {
    // 이 카드에서 보낸 적이 있으면 계속 보이고(값도 메모리에 있으면 그대로), 처음 그리는 지난 카드는 마지막 요청일 때만 보인다
    return { ...next, attempted: draft.attempted, stage: "edit", err: GONE_NOTE, deliveryFailed: false };
  }
  // 상태가 사라졌거나 아직 전달 중이면 값을 남기고 성공 확인을 기다린다.
  return { ...next, stage: "pending", err: null, deliveryFailed: false };
}

export function createAnswerDraft(questions: PQuestion[], sent?: AnswerDelivery | null): AnswerDraft {
  const draft: AnswerDraft = { answers: questions.map(emptyAnswer), secrets: questions.map((q) => q.secret), stage: "edit", rid: null, err: null, deliveryFailed: false, attempted: false };
  return sent ? deliveryDraft(draft, sent) : draft;
}

/** 처음 보는 지난 질문은 숨기고, 이 카드에서 시작한 전송은 조회보다 page 갱신이 먼저 와도 유지한다. */
export function answerDraftVisible(draft: AnswerDraft, active: boolean): boolean {
  return active || draft.attempted;
}

/** 전달 거절·호출 실패 때 값을 유지하고, 전달됨/처리됨 확인 또는 명시적 취소 때만 지운다. */
export function answerDraftReducer(draft: AnswerDraft, action: AnswerDraftAction): AnswerDraft {
  switch (action.type) {
    case "answer":
      return { ...draft, answers: draft.answers.map((a, i) => i === action.index ? action.answer : a) };
    case "secret":
      return { ...draft, secrets: draft.secrets.map((s, i) => i === action.index ? action.secret : s) };
    case "stage":
      return { ...draft, stage: action.stage, err: null, deliveryFailed: false, attempted: draft.attempted || action.stage === "sending" };
    case "failed":
      return { ...draft, stage: "edit", err: action.note, deliveryFailed: true };
    case "invalid":
      return { ...draft, stage: "edit", err: action.note, deliveryFailed: false };
    case "accepted":
      return deliveryDraft(draft, action.delivery);
    case "observed":
      // 재전송 호출 중의 옛 조회·재전송 뒤 옛 답의 거절은 새 답의 상태를 바꾸지 않는다.
      if (draft.stage === "sending" || (draft.rid !== null && action.delivery.rid !== draft.rid)) return draft;
      return deliveryDraft(draft, action.delivery);
    case "cancel":
      return { ...draft, answers: draft.answers.map(emptyAnswer), stage: "edit", err: null, deliveryFailed: false, attempted: false };
  }
}

// ── 훅 요청(허용 확인·질문 도구) 카드 ──────────────────────────────────────

/** "대기 3분" · "대기 1시간 5분" — 대기 경과 */
export function waitLabel(ms: number): string {
  const min = Math.max(0, Math.floor(ms / 60000));
  if (min < 1) return `대기 ${Math.max(0, Math.floor(ms / 1000))}초`;
  if (min < 60) return `대기 ${min}분`;
  const h = Math.floor(min / 60);
  return min % 60 ? `대기 ${h}시간 ${min % 60}분` : `대기 ${h}시간`;
}

/** 남은 시간 — "27초 남음" · "11시간 58분 남음" · 지났으면 "시간 지남" */
export function leftLabel(ms: number): string {
  if (ms <= 0) return "시간 지남";
  const s = Math.ceil(ms / 1000);
  if (s < 60) return `${s}초 남음`;
  const min = Math.floor(s / 60);
  if (min < 60) return `${min}분 남음`;
  const h = Math.floor(min / 60);
  return min % 60 ? `${h}시간 ${min % 60}분 남음` : `${h}시간 남음`;
}

/** 오래 기다리는 요청인가(목록에서 눈에 띄게) — 15분 넘게 */
export const LONG_WAIT_MS = 15 * 60_000;
/** 하위 에이전트 요청을 훅이 기다리는 상한 — Rust `prompt::WAIT_AGENT_MAX`(30분)와 같은 글(`prompt_tests` 가 대조한다) */
export const AGENT_WAIT_LABEL = "30분";

export const GRADE_LABEL: Record<string, string> = { A: "읽기", B: "편집·실행", C: "위험할 수 있음" };

/** 답한 곳 꼬리 — 폰(허용 확인 폰 답 · 규격 §4-11)이 답했으면 " · 폰에서 답함". PC 화면·옛 앱은 빈 글 */
export function byNote(by?: string | null): string {
  return by === "phone" ? " · 폰에서 답함" : "";
}

/** 결정 후 카드에 남는 한 줄. 앱에서 답했는데(`decision` 있음) 훅이 그 답을 내지 못하고 끝났으면(만료·세션 끝) 전달되지 않았다고 알린다.
 * `always` = "항상 허용"(Claude Code 의 제안 적용)으로 답함 */
export function doneLabel(state: string, decision: string | null, kind: string, always = false): string {
  const undelivered = decision !== null && decision !== "pass";
  // [답하지 않겠습니다] — 훅에 거부로 알린다. 훅이 그 답을 내지 못하고 끝났으면(옛 훅·시간 초과·세션 끝) 전달되지 않았다고
  if (decision === "decline") {
    if (state === "answered") return "답하지 않기로 했습니다 — Claude Code 에 거부로 알렸습니다";
    if (state === "gone") return "답하지 않기로 했지만 세션이 끝나 전달되지 않았습니다";
    if (state === "expired") return "답하지 않기로 했지만 전달되지 않았습니다 — 터미널에서 답하세요";
  }
  switch (state) {
    case "answered":
      if (decision === "deny") return "거부함 — Claude Code 에 넘겼습니다";
      if (always) return "항상 허용함 — Claude Code 의 제안을 그대로 적용하도록 넘겼습니다";
      return kind === "allow" ? "허용함 — Claude Code 에 넘겼습니다" : "답을 보냈습니다 — Claude Code 에 넘겼습니다";
    case "cancelled":
      return "터미널에서 답하도록 넘겼습니다";
    case "elsewhere":
      return "터미널에서 먼저 답했습니다";
    case "expired":
      return undelivered ? "답이 전달되지 않았습니다 — 터미널에서 답하세요" : "시간이 지나 이제 터미널에서만 답할 수 있습니다";
    case "gone":
      return undelivered ? "세션이 끝나 답이 전달되지 않았습니다" : "세션이 끝났습니다";
    default:
      return "";
  }
}

/** "항상 허용" 단추 글 — 무엇이 바뀌는지 짧게(자세한 것은 카드의 목록). Rust `prompt_always::Offer` 의 칸으로만 짓는다 */
export function alwaysLabel(a: { lines: { type: string; persist: boolean; behavior: string | null }[]; mode: string | null }): string {
  const parts: string[] = [];
  const rules = a.lines.filter((l) => l.type === "addRules");
  if (rules.length) {
    const allow = rules.some((l) => (l.behavior ?? "allow") === "allow");
    const saved = rules.some((l) => l.persist);
    parts.push(allow ? (saved ? "앞으로 묻지 않기(설정에 저장)" : "이 세션 동안 묻지 않기") : saved ? "규칙 저장" : "이 세션 규칙 더하기");
  }
  if (a.lines.some((l) => l.type === "addDirectories")) parts.push("폴더 접근 더하기");
  if (a.mode) parts.push(`${a.mode} 모드로 바꾸기`);
  return `허용 + ${parts.join(" · ")}`;
}

/** 질문 도구 카드의 고른 것(질문마다 선택지 번호 · 직접 입력) */
export interface AskPick {
  choice: number[];
  other: string | null;
}

/** 카드의 고른 것 → Rust 로 보낼 답(질문·선택지는 번호 — 화면 글은 숨은 글자를 드러낸 것이라 원문과 다르다). 빈 직접 입력은 없음으로 */
export function askPayload(picks: AskPick[]): { index: number; choice: number[]; other: string | null }[] {
  return picks.map((p, index) => ({ index, choice: [...p.choice].sort((a, b) => a - b), other: p.other?.trim() ? p.other : null }));
}

/** 질문마다 답이 있고 직접 입력이 상한(`MAX_ANSWER`) 안인가 — Rust `ask_answers` 와 같은 검사(훅이 버릴 답을 보내지 않게) */
export function askReady(picks: AskPick[]): boolean {
  return picks.every((x) => (x.choice.length > 0 || !!x.other?.trim()) && charCount(x.other?.trim() ?? "") <= MAX_ANSWER);
}

/** 긴 칸 표시 — "37줄 · 2,345자" */
export function sizeLabel(text: string): string {
  const lines = text.length ? text.split("\n").length : 0;
  return `${lines.toLocaleString()}줄 · ${charCount(text).toLocaleString()}자`;
}

/** 스크롤 칸 아래에 가려진 줄 수(어림) — 0 이면 끝까지 보임 */
export function hiddenBelow(scrollHeight: number, scrollTop: number, clientHeight: number, lineHeight: number): number {
  const rest = scrollHeight - scrollTop - clientHeight;
  return rest <= 2 || lineHeight <= 0 ? 0 : Math.ceil(rest / lineHeight);
}
