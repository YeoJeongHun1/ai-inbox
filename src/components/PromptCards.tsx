// 응답 대기 요청 카드(데스크톱만).
// - AnswerForm: 끝난 응답 끝의 선택지·설문(src/turncard.ts promptOf)에 고르고 써서 보낸다 → 기존 답장 경로(Rust prompt::submit_text)
// - PromptCard: 훅(`ai-inbox permit`)으로 받은 허용 확인 · 질문 도구 — [허용][거부][터미널에서 답하기] / [보내기][터미널에서 답하기]
//   + Claude Code 가 "항상 허용" 제안을 줬으면 그 목록 그대로의 [허용 + …](저장·모드 바꾸기·넓은 규칙은 한 번 더 확인 — Rust `prompt_always`)
// - PromptDock: 대화 아래(입력창 위)에 그 세션의 대기 카드 · PromptQueue: 세션 목록 맨 위 "응답 대기 N"(대기 N분)
// 규칙(글 짓기·민감 칸 가림·검토 필요 여부·시간 표기)은 src/prompt.ts.

import { useEffect, useMemo, useReducer, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { AlertTriangle, CircleHelp, Eye, EyeOff, PauseCircle, ShieldAlert, SquareTerminal } from "lucide-react";
import { api, type AskAnswer, type PromptAlways, type PromptItem, type SentPrompt, type Turn } from "../api";
import { activationBlocked } from "../must";
import { dialogModes, modeLabel } from "../sessionCtl";
import {
  alwaysLabel,
  askPayload,
  askReady,
  answerDraftReducer,
  answerDraftVisible,
  createAnswerDraft,
  doneLabel,
  byNote,
  hiddenBelow,
  sizeLabel,
  type AskPick,
  GRADE_LABEL,
  isSensitive,
  leftLabel,
  LONG_WAIT_MS,
  MAX_ANSWER,
  MAX_REPLY_CHARS,
  charCount,
  composeAnswer,
  missingRequired,
  needsReview,
  reviewText,
  waitLabel,
  type PAnswer,
  type PQuestion,
} from "../prompt";
import type { PromptForm } from "../turncard";
import { AgentRequester } from "./AgentRequester";

/** 1초마다 바뀌는 지금 시각 — 대기 경과·남은 시간 */
export function useNow(on: boolean, ms = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) return;
    const t = window.setInterval(() => setNow(Date.now()), ms);
    return () => window.clearInterval(t);
  }, [on, ms]);
  return now;
}

const SECRET_NOTE_UI = "민감 칸 값은 세션에 그대로 전달되고 세션 기록(대화 기록 파일)에도 남습니다. 이 앱의 화면·목록·알림·보낸 메시지 기록에서는 가립니다.";

/** 민감 칸 입력 — 기본 가림(글자는 ●), 자동 완성·맞춤법 끔, 눌러서 잠깐 보기 */
function SecretField({
  value,
  onChange,
  multiline,
  placeholder,
  label,
  disabled,
}: {
  value: string;
  onChange: (v: string) => void;
  multiline: boolean;
  placeholder?: string | null;
  label: string;
  disabled?: boolean;
}) {
  const [show, setShow] = useState(false);
  const common = {
    value,
    disabled,
    placeholder: placeholder ?? undefined,
    "aria-label": `${label} (민감 항목)`,
    autoComplete: "off",
    autoCorrect: "off",
    autoCapitalize: "off",
    spellCheck: false,
    className: `pf-input ${show ? "" : "secret"}`,
    "data-secret": "1",
  } as const;
  return (
    <div className="pf-secret">
      {multiline ? (
        <textarea {...common} rows={2} onChange={(e) => onChange(e.target.value)} />
      ) : (
        <input {...common} type={show ? "text" : "password"} onChange={(e) => onChange(e.target.value)} />
      )}
      <button type="button" className="icon-btn pf-eye" aria-pressed={show} title={show ? "가리기" : "잠깐 보기"} aria-label={show ? "가리기" : "잠깐 보기"} onClick={() => setShow(!show)}>
        {show ? <EyeOff size={14} /> : <Eye size={14} />}
      </button>
    </div>
  );
}

function SentState({ s }: { s: SentPrompt }) {
  const label =
    s.state === "delivering" || s.state === "confirm"
      ? `보냄 · 전달 대기${s.note ? ` — ${s.note}` : ""}`
      : s.state === "delivered"
        ? "보냄 · 세션에 전달됨"
        : s.state === "handled"
          ? "보냄 · 세션이 받아 처리함"
          : s.state === "rejected"
            ? `보내지 못함${s.note ? ` — ${s.note}` : ""}`
            : s.state === "gone"
              ? "보냄 · 전달 기록 없음(보낸 기록을 지움)"
              : "보냄 · 전달 확인 중";
  return (
    <p className={`pf-sent ${s.state === "rejected" ? "bad" : ""}`} role="status">
      {label}
    </p>
  );
}

/** 질문 하나의 입력(선택 · 여러 개 · 글) */
function QuestionInput({
  q,
  i,
  a,
  set,
  secret,
  setSecret,
  total,
  disabled,
}: {
  q: PQuestion;
  i: number;
  a: PAnswer;
  set: (a: PAnswer) => void;
  secret: boolean;
  setSecret: (on: boolean) => void;
  total: number;
  disabled: boolean;
}) {
  const name = `pf-q-${i}`;
  const other = a.other ?? "";
  const otherOn = a.other !== null;
  return (
    <fieldset className="pf-q" aria-label={`질문 ${i + 1} / ${total}`} disabled={disabled}>
      <legend className="pf-q-text">
        {total > 1 && <span className="pf-n">{i + 1}.</span>}
        {q.text}
        {q.required && (
          <span className="pf-req" title="꼭 답해야 하는 질문">
            {" "}
            *필수
          </span>
        )}
      </legend>
      {q.kind === "text" ? (
        <>
          {secret ? (
            <SecretField value={a.text ?? ""} multiline onChange={(v) => set({ ...a, text: v, skip: false })} placeholder={q.placeholder} label={q.text} />
          ) : (
            <textarea
              className="pf-input"
              rows={2}
              value={a.text ?? ""}
              placeholder={q.placeholder ?? "답을 쓰세요"}
              aria-label={q.text}
              onChange={(e) => set({ ...a, text: e.target.value, skip: false })}
            />
          )}
          <div className="pf-q-foot">
            <label className="pf-flag" title="계좌·비밀번호처럼 이 앱에 남기지 않을 값">
              <input type="checkbox" checked={secret} onChange={(e) => setSecret(e.target.checked)} /> 민감
            </label>
            {q.required && (
              <label className="pf-flag">
                <input type="checkbox" checked={a.skip} onChange={(e) => set({ ...a, skip: e.target.checked })} /> 답 안 함
              </label>
            )}
            <span className={`pf-count ${charCount(a.text ?? "") > MAX_ANSWER ? "over" : ""}`}>
              {charCount(a.text ?? "")}/{MAX_ANSWER}
            </span>
          </div>
        </>
      ) : (
        <div className="pf-opts" role={q.kind === "single" ? "radiogroup" : "group"}>
          {q.options.map((o, k) => {
            const on = a.choice.includes(o);
            return (
              <label key={k} className={`pf-opt ${on ? "on" : ""}`}>
                <input
                  type={q.kind === "single" ? "radio" : "checkbox"}
                  name={name}
                  checked={on}
                  onChange={() =>
                    set(
                      q.kind === "single"
                        ? { ...a, choice: [o], other: null, skip: false }
                        : { ...a, choice: on ? a.choice.filter((x) => x !== o) : [...a.choice, o], skip: false },
                    )
                  }
                />
                <span className="pf-opt-n">{k + 1}</span>
                <span className="pf-opt-label">{o}</span>
              </label>
            );
          })}
          <label className={`pf-opt ${otherOn ? "on" : ""}`}>
            <input
              type={q.kind === "single" ? "radio" : "checkbox"}
              name={name}
              checked={otherOn}
              onChange={() =>
                set(q.kind === "single" ? { ...a, choice: [], other: other, skip: false } : { ...a, other: otherOn ? null : "", skip: false })
              }
            />
            <span className="pf-opt-label">기타 — 직접 입력</span>
          </label>
          {otherOn && (
            <input
              className="pf-input"
              autoFocus
              value={other}
              placeholder="직접 쓴 답"
              aria-label="기타 직접 입력"
              onChange={(e) => set({ ...a, other: e.target.value })}
            />
          )}
          {q.required && q.kind === "multi" && (
            <label className="pf-flag">
              <input type="checkbox" checked={a.skip} onChange={(e) => set({ ...a, skip: e.target.checked, choice: [], other: null })} /> 답 안 함
            </label>
          )}
        </div>
      )}
    </fieldset>
  );
}

/**
 * 본문 선택지·설문 답 카드 — 결정 영역(물음 + 선택지 원문) 바로 아래. 원문은 위에 그대로 보이고, 여기선 고르고 쓴다.
 * 설문·여러 질문·여러 개 고름은 보내기 전에 늘 검토(보낼 글 그대로 · 민감 값은 가림), 하나만 고르는 질문 하나는 바로 보낸다.
 */
export function AnswerForm({
  t,
  sessionId,
  form,
  sent = null,
  active = true,
  onSent,
}: {
  t: Pick<Turn, "id">;
  sessionId: string;
  form: PromptForm;
  sent?: SentPrompt | null;
  /** 마지막 요청 또는 이미 보낸 기록. false여도 이 폼에서 전송한 draft는 유지한다. */
  active?: boolean;
  onSent: () => void;
}) {
  const questions: PQuestion[] = useMemo(
    () => form.questions.map((q) => ({ ...q, required: true, secret: q.kind === "text" && isSensitive(q.text) })),
    [form],
  );
  const [draft, dispatch] = useReducer(answerDraftReducer, null, () => createAnswerDraft(questions, sent));
  const { answers, secrets, stage, err } = draft;
  useEffect(() => {
    if (sent) dispatch({ type: "observed", delivery: { rid: sent.rid, state: sent.state, note: sent.note } });
  }, [sent?.rid, sent?.state, sent?.note, draft.rid]);
  const rootRef = useRef<HTMLDivElement>(null);
  const qs = questions.map((q, i) => ({ ...q, secret: secrets[i] }));
  const review = needsReview(qs);
  const missing = missingRequired(qs, answers);
  const body = composeAnswer(qs, answers);
  const tooLong = charCount(body) > MAX_REPLY_CHARS;

  const send = async () => {
    dispatch({ type: "stage", stage: "sending" });
    try {
      const delivery = await api.promptSubmit(sessionId, t.id, qs, answers);
      dispatch({ type: "accepted", delivery });
      onSent();
    } catch (e) {
      // 실패해도 쓴 답은 그대로 남는다
      dispatch({ type: "failed", note: String(e) });
    }
  };
  const next = () => {
    if (missing.length) {
      dispatch({ type: "invalid", note: `${missing.join(", ")}번은 꼭 답해야 합니다 — 답하지 않으려면 "답 안 함"을 고르세요` });
      rootRef.current?.querySelectorAll<HTMLElement>(".pf-q")[missing[0] - 1]?.querySelector<HTMLElement>("input,textarea")?.focus();
      return;
    }
    if (tooLong) {
      dispatch({ type: "invalid", note: `답이 너무 깁니다 — 모두 합쳐 ${MAX_REPLY_CHARS.toLocaleString()}자까지` });
      return;
    }
    if (review) dispatch({ type: "stage", stage: "review" });
    else void send();
  };
  const onKey = (e: ReactKeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      if (stage === "review") void send();
      else if (stage === "edit") next();
    } else if (e.key === "Escape" && stage === "review") {
      e.preventDefault();
      dispatch({ type: "stage", stage: "edit" });
    }
  };

  if (!answerDraftVisible(draft, active)) return null;
  // 컴포넌트를 바꾸지 않아 전달 대기 중에도 입력 값이 메모리에 남는다.
  if (stage === "pending" || stage === "done") {
    const matching = sent?.rid === draft.rid ? sent : null;
    return <AnswerSent s={matching ?? { turn_id: t.id, rid: draft.rid, at: "", state: stage === "done" ? "delivered" : "delivering", note: null }} />;
  }

  return (
    <div className="pf" ref={rootRef} onKeyDown={onKey} aria-label="답하기" data-turn-answer={t.id}>
      <div className="pf-head">
        {form.mode === "choice" ? "골라서 답하기" : form.mode === "survey" ? (qs.length > 1 ? `질문 ${qs.length}개에 답하기` : "답하기") : "원문을 보고 답하기"}
        {form.mode === "fallback" && <span className="pf-dim"> — 질문을 칸으로 나누지 못했습니다. 위 원문을 보고 한 칸에 쓰세요</span>}
      </div>
      {stage !== "review" ? (
        qs.map((q, i) => (
          <QuestionInput
            key={i}
            q={q}
            i={i}
            total={qs.length}
            a={answers[i]}
            set={(a) => dispatch({ type: "answer", index: i, answer: a })}
            secret={secrets[i]}
            setSecret={(on) => dispatch({ type: "secret", index: i, secret: on })}
            disabled={stage === "sending"}
          />
        ))
      ) : (
        <div className="pf-review">
          <div className="pf-review-h">보낼 글 — 이 결과에 단 답장으로 세션에 들어갑니다</div>
          <pre className="pf-pre" aria-label="보낼 글 미리보기">
            {reviewText(qs, answers)}
          </pre>
        </div>
      )}
      {secrets.some(Boolean) && <p className="pf-note">{SECRET_NOTE_UI}</p>}
      {err && (
        <p className="pf-err" role="alert">
          {err}
        </p>
      )}
      {draft.deliveryFailed && <p className="pf-note">이 화면에 쓴 답은 남아 있어 고친 뒤 다시 시도할 수 있습니다. 취소하면 이 카드에 쓴 답을 지웁니다.</p>}
      {draft.deliveryFailed && secrets.some(Boolean) && (
        <p className="pf-note">명령줄 인자로 답을 넘기는 세션에서는 민감 칸이 든 답을 보낼 수 없습니다. 이 사유로 보내지 못했다면 세션을 다시 열거나 값을 빼고 보내세요.</p>
      )}
      <div className="pf-actions">
        {stage === "review" ? (
          <>
            <button className="btn primary" onClick={(e) => !activationBlocked(e.detail, Date.now()) && void send()}>
              보내기
            </button>
            <button className="btn" onClick={() => dispatch({ type: "stage", stage: "edit" })}>
              고치기
            </button>
          </>
        ) : (
          <button
            className="btn primary"
            disabled={stage === "sending"}
            onClick={(e) => !activationBlocked(e.detail, Date.now()) && next()}
            title={review ? "보낼 글을 먼저 봅니다 (⌘Enter)" : "바로 보냅니다 (⌘Enter)"}
          >
            {stage === "sending" ? "보내는 중…" : draft.deliveryFailed ? "다시 시도" : review ? "검토" : "보내기"}
          </button>
        )}
        {stage !== "sending" && (
          <button className="btn" onClick={() => dispatch({ type: "cancel" })} title="이 카드에 쓴 답을 지웁니다">
            취소
          </button>
        )}
        {missing.length > 0 && stage === "edit" && <span className="pf-dim">필수 {missing.length}개 남음</span>}
      </div>
    </div>
  );
}

/** 보낸 뒤 — 입력 대신 전달 상태 한 줄 */
export function AnswerSent({ s }: { s: SentPrompt }) {
  return (
    <div className="pf pf-done">
      <SentState s={s} />
    </div>
  );
}

// ── 훅 요청(허용 확인 · 질문 도구) ───────────────────────────────────────

const AUTO_MODES = new Set(["auto", "bypassPermissions", "dontAsk", "acceptEdits"]);

/** 칸이 길어 보이는가 — 실제로 재기 전(첫 그림·서버 그림)의 짐작. 칸 높이(260px)에 13~14줄이 들어간다 */
const looksLong = (text: string) => text.split("\n").length > 12 || charCount(text) > 1200;

/**
 * 인자 원문 칸 — 자르지 않고 칸 안에서 스크롤(스크롤바 늘 보임). 길면 머리에 줄·글자 수, 아래에 "아래에 N줄 더 있음".
 * 넘치는지(`onOverflow`)를 카드에 알려 등급과 상관없이 "끝까지 읽고 정하세요"를 띄운다
 */
function ScrollPre({ text, label, note, onOverflow }: { text: string; label: string; note: boolean; onOverflow: (over: boolean) => void }) {
  const ref = useRef<HTMLPreElement>(null);
  const [over, setOver] = useState(() => looksLong(text));
  const [below, setBelow] = useState<number | null>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => {
      const o = el.scrollHeight > el.clientHeight + 2;
      setOver(o);
      onOverflow(o);
      const lh = parseFloat(getComputedStyle(el).lineHeight) || 20;
      setBelow(hiddenBelow(el.scrollHeight, el.scrollTop, el.clientHeight, lh));
    };
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    ro?.observe(el);
    return () => {
      el.removeEventListener("scroll", measure);
      ro?.disconnect();
    };
  }, [text, onOverflow]);
  return (
    <>
      <div className="pc-sec-h">
        {label}
        {(over || text.includes("\n")) && <span className="pc-size"> · {sizeLabel(text)}</span>}
        {note && <span className="pf-dim"> — 실행되는 것은 위 칸입니다</span>}
      </div>
      <pre ref={ref} className={`pc-pre ${over ? "over" : ""}`} tabIndex={0} aria-label={`${label} 전체`}>
        {text}
      </pre>
      {over && (
        <div className={`pc-more ${below === 0 ? "end" : ""}`} aria-live="polite">
          {below === null ? "칸 안에서 스크롤하면 끝까지 볼 수 있습니다" : below > 0 ? `▼ 아래에 ${below.toLocaleString()}줄 더 있음 — 칸 안에서 스크롤하세요` : "끝까지 봤습니다"}
        </div>
      )}
    </>
  );
}

/** 허용 확인 · 질문 도구 카드 하나 */
export function PromptCard({ p, now, onChanged }: { p: PromptItem; now: number; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [picks, setPicks] = useState<AskPick[]>(() => p.questions.map(() => ({ choice: [], other: null })));
  const [review, setReview] = useState(false);
  // 칸마다 넘치는지 — 하나라도 넘치면 등급과 상관없이 "끝까지 읽고 정하세요"
  const [overflow, setOverflow] = useState<Record<number, boolean>>(() => Object.fromEntries(p.sections.map((s, i) => [i, looksLong(s.text)])));
  const overflowSetters = useMemo(
    () => p.sections.map((_, i) => (o: boolean) => setOverflow((all) => (all[i] === o ? all : { ...all, [i]: o }))),
    [p.sections],
  );
  const anyOverflow = Object.values(overflow).some(Boolean);
  const created = Date.parse(p.created_at);
  const expires = p.expires_at ? Date.parse(p.expires_at) : NaN;
  const waiting = p.state === "waiting";
  const long = waiting && now - created >= LONG_WAIT_MS;

  const act = async (decision: "allow" | "deny" | "pass", answers?: AskAnswer[], always?: string) => {
    if (!p.digest) return;
    setBusy(true);
    setErr(null);
    try {
      await api.promptAnswer(p.id, p.digest, decision, answers, always);
      onChanged();
    } catch (e) {
      setErr(String(e));
      onChanged();
    } finally {
      setBusy(false);
    }
  };

  /** [허용하고 모드 바꾸기] — 허용하면서 그 세션의 권한 모드를 바꾼다(즉시 · 훅이 setMode 를 짓는다 · 이름 하나만 보낸다) */
  const actMode = async (mode: string) => {
    if (!p.digest) return;
    setBusy(true);
    setErr(null);
    try {
      await api.promptAllowWithMode(p.id, p.digest, mode);
      onChanged();
    } catch (e) {
      setErr(String(e));
      onChanged();
    } finally {
      setBusy(false);
    }
  };

  const head = (
    <div className="pc-head">
      {p.kind === "allow" ? <PauseCircle size={15} /> : <CircleHelp size={15} />}
      <span className="pc-title">
        {p.kind === "allow" ? `허용 확인 · ${p.tool_name ?? "도구"}` : `질문에 답 필요${p.questions.length > 1 ? ` · ${p.questions.length}개` : ""}`}
      </span>
      {p.kind === "allow" && p.grade && (
        <span className={`pc-grade g-${p.grade}`} title="앱이 인자 원문으로 매긴 위험 등급">
          {p.grade} · {GRADE_LABEL[p.grade]}
        </span>
      )}
      <span className="pc-session">{p.session_name}</span>
      {waiting && (
        <span className={`pc-time ${long ? "long" : ""}`}>
          {waitLabel(now - created)}
          {Number.isFinite(expires) && ` · ${leftLabel(expires - now)}`}
        </span>
      )}
    </div>
  );

  if (!waiting) {
    return (
      <section className="pc done" aria-label="처리된 요청">
        {head}
        <p className="pc-done">
          {doneLabel(p.state, p.decision, p.kind, !!p.always_applied)}
          {p.ctl_mode ? ` · 권한 모드를 ${modeLabel(p.ctl_mode)}(으)로 바꿈` : ""}
          {byNote(p.answered_by)}
        </p>
      </section>
    );
  }
  if (p.missing) {
    return (
      <section className="pc" aria-label="요청">
        {head}
        <p className="pc-note">요청 내용을 읽지 못했습니다 — 터미널에서 답하세요.</p>
      </section>
    );
  }

  // 하위 에이전트의 요청 — 비동기·모름(`blocks_terminal`)이면 터미널에 창이 아직 없을 수 있어 [터미널에서 답하기]를 눈에 띄게(누르면 훅이 끝나 창이 뜬다)
  const isAgent = !!(p.agent_type || p.agent_id);
  const agentBlocked = isAgent && p.blocks_terminal;
  const terminalBtn = (
    <button
      className={`btn ${agentBlocked ? "pc-term-hot" : ""}`}
      disabled={busy}
      onClick={() => act("pass")}
      title={agentBlocked ? "앱에서 놓고 터미널에 확인 창을 띄웁니다 — 그 하위 에이전트는 터미널 창에서 답할 때까지 기다립니다" : "이 요청을 앱에서 놓고 터미널 확인 창으로 넘깁니다"}
    >
      <SquareTerminal size={14} /> 터미널에서 답하기
    </button>
  );

  // 어디서 도는지 · 누가 묻는지 — 원문 그대로(긴 경로도 전부, 숨은 글자는 ⟨U+…⟩)
  const meta = (
    <dl className="pc-meta">
      <dt>작업 폴더</dt>
      <dd className="pc-cwd" title={p.cwd}>
        {p.cwd || "(알 수 없음)"}
      </dd>
      {(p.agent_type || p.agent_id) && (
        <>
          <dt>하위 에이전트</dt>
          <dd>
            {p.agent_type ?? "종류 모름"}
            {p.agent_id && <span className="pf-dim"> · {p.agent_id}</span>}
          </dd>
          <AgentRequester agent={p.agent} />
        </>
      )}
    </dl>
  );
  // 터미널 안내 — 하위 에이전트의 요청은 따로: 비동기·모름이면 "터미널에 창이 아직 없을 수 있음"(그 하위 에이전트는 답할 때까지 멈춰 있다),
  // 동기면 "터미널에도 같은 창"(훅이 그 하위 에이전트의 기록으로 터미널 답을 알아챈다). 세션 등록부의 상태는 본 대화의 것이라 단서로 쓰지 않는다.
  // 본 대화의 요청: 세션 등록부로 짐작한 것 · 대화 기록에서 이 요청의 호출을 고르지 못해 터미널 답을 알아챌 수 없는 것
  const terminalKind = isAgent ? (agentBlocked ? "agent" : "agent-alongside") : p.terminal_maybe ? "maybe" : "untracked";
  const terminalMaybe = (isAgent || p.terminal_maybe || p.terminal_untracked) && (
    <div className="pc-warn soft" role="status" data-pc-terminal={terminalKind}>
      <SquareTerminal size={15} />
      <div>
        {terminalKind === "agent" ? (
          <>
            <strong>하위 에이전트 요청 — 터미널에는 아직 창이 안 떠 있을 수 있습니다.</strong> 백그라운드로 도는 하위 에이전트는 여기서 답할 때까지 멈춰
            있습니다. 여기서 답하거나, 아래 [터미널에서 답하기]를 누르면 터미널 창이 뜹니다.
          </>
        ) : terminalKind === "agent-alongside" ? (
          <>
            하위 에이전트 요청 — 터미널에도 같은 확인 창이 떠 있습니다. 터미널에서 먼저 답하면 이 카드는 저절로 닫힙니다.
            {p.terminal_untracked && " 다만 이 요청은 대화 기록에서 호출을 하나로 찾지 못해 알아채지 못할 수 있습니다 — 터미널에서 답했다면 [터미널에서 답하기]로 카드를 닫으세요."}
          </>
        ) : terminalKind === "maybe" ? (
          "터미널에서 이미 처리됐을 수 있습니다 — 세션이 지금 확인을 기다리는 상태가 아닙니다. 터미널에서 답했다면 [터미널에서 답하기]로 카드를 닫으세요."
        ) : (
          "터미널에도 같은 확인 창이 떠 있습니다 — 이 요청은 터미널에서 먼저 답해도 앱이 알아채지 못할 수 있습니다(대화 기록에서 같은 호출을 하나로 찾지 못함). 터미널에서 답했다면 [터미널에서 답하기]로 카드를 닫으세요."
        )}
      </div>
    </div>
  );
  const hiddenWarn = p.hidden_chars && (
    <div className="pc-warn" role="alert">
      <AlertTriangle size={15} />
      <div>보이지 않는 글자가 들어 있습니다 — ⟨U+…⟩ 로 드러내 표시했습니다.</div>
    </div>
  );

  if (p.unreadable) {
    // 인자를 읽을 수 없다 — 카드가 실제로 실행될 것을 보일 수 없으므로 허용(답 보내기)은 없다. 거부(허용 확인만)·터미널만
    return (
      <section className={`pc ${p.kind} danger`} aria-label={p.kind === "allow" ? "허용 확인" : "질문"}>
        {head}
        {meta}
        <div className="pc-warn" role="alert">
          <ShieldAlert size={15} />
          <div>
            <strong>인자를 읽을 수 없어 앱에서 허용할 수 없습니다.</strong> 내용을 확인할 수 없는 요청입니다 — 터미널 확인 창에서 내용을 보고 정하세요.
          </div>
        </div>
        {err && (
          <p className="pf-err" role="alert">
            {err}
          </p>
        )}
        <div className="pf-actions">
          {p.kind === "allow" && (
            <button className="btn" disabled={busy} onClick={() => act("deny")}>
              거부
            </button>
          )}
          {terminalBtn}
        </div>
      </section>
    );
  }

  return (
    <section className={`pc ${p.kind} ${p.grade === "C" ? "danger" : ""}`} aria-label={p.kind === "allow" ? "허용 확인" : "질문"}>
      {head}
      {meta}
      {terminalMaybe}
      {p.kind === "allow" ? (
        <>
          {p.grade === "C" && (
            <div className="pc-warn" role="alert">
              <ShieldAlert size={15} />
              <div>
                <strong>위험할 수 있는 작업입니다.</strong> {p.reasons.join(" · ")}. 아래 내용을 끝까지 읽고 정하세요 — 모델이 쓴 설명과 실제 명령이 다를 수 있습니다.
              </div>
            </div>
          )}
          {anyOverflow && p.grade !== "C" && (
            <div className="pc-warn" role="alert" data-pc-long="1">
              <AlertTriangle size={15} />
              <div>
                <strong>내용이 길어 칸 안에서 스크롤해야 끝까지 보입니다.</strong> 끝까지 읽고 정하세요 — 모델이 쓴 설명과 실제 명령이 다를 수 있습니다.
              </div>
            </div>
          )}
          {hiddenWarn}
          <div className="pc-secs">
            {p.sections.map((s, i) => (
              <div key={i} className={`pc-sec ${s.model_note ? "note" : ""}`}>
                <ScrollPre text={s.text} label={s.label} note={s.model_note} onOverflow={overflowSetters[i]} />
              </div>
            ))}
          </div>
          {p.blocks_terminal && !isAgent && (
            <p className="pc-note">
              이 세션({p.mode ?? "알 수 없음"} 모드)은 앱의 답을 기다리는 동안 터미널 확인 창이 뜨지 않을 수 있습니다. 시간이 지나면 터미널 창이 뜹니다.
            </p>
          )}
          {err && (
            <p className="pf-err" role="alert">
              {err}
            </p>
          )}
          <div className="pf-actions">
            {/* 카드를 연 직후(띠·목록·트레이에서 고름) 키보드 누름은 무시 — 자동 초점도 주지 않는다 */}
            <button className={`btn primary ${p.grade === "C" ? "rm-danger" : ""}`} disabled={busy} onClick={(e) => !activationBlocked(e.detail, Date.now()) && void act("allow")}>
              허용
            </button>
            <button className="btn" disabled={busy} onClick={() => act("deny")}>
              거부
            </button>
            {terminalBtn}
          </div>
          {p.always && <AlwaysOffer a={p.always} busy={busy} onApply={(d) => void act("allow", undefined, d)} />}
          {!p.unreadable && !isAgent && <ModeOffer current={p.mode} busy={busy} onApply={(m) => void actMode(m)} />}
        </>
      ) : (
        <>
          {hiddenWarn}
          {!review ? (
            p.questions.map((q, i) => {
              const a = picks[i];
              const set = (x: AskPick) => setPicks((all) => all.map((y, k) => (k === i ? x : y)));
              const otherOn = a.other !== null;
              const otherLen = charCount(a.other?.trim() ?? "");
              return (
                <fieldset key={i} className="pf-q" aria-label={`질문 ${i + 1} / ${p.questions.length}`} disabled={busy}>
                  <legend className="pf-q-text">
                    {q.header && <span className="pc-chip">{q.header}</span>}
                    {q.question}
                    <span className="pf-req"> *필수</span>
                    {q.multi && <span className="pf-dim"> (여러 개 고를 수 있음)</span>}
                  </legend>
                  <div className="pf-opts" role={q.multi ? "group" : "radiogroup"}>
                    {q.options.map((o, k) => {
                      // 고른 것은 번호로 — 보이는 글(숨은 글자를 드러낸 것)이 아니라 원래 선택지를 앱이 꺼낸다
                      const on = a.choice.includes(k);
                      return (
                        <label key={k} className={`pf-opt ${on ? "on" : ""}`}>
                          <input
                            type={q.multi ? "checkbox" : "radio"}
                            name={`pc-${p.id}-${i}`}
                            checked={on}
                            onChange={() => set(q.multi ? { ...a, choice: on ? a.choice.filter((x) => x !== k) : [...a.choice, k] } : { choice: [k], other: null })}
                          />
                          <span className="pf-opt-n">{k + 1}</span>
                          <span className="pf-opt-label">
                            {o.label}
                            {o.description && <span className="pf-opt-desc">{o.description}</span>}
                          </span>
                        </label>
                      );
                    })}
                    <label className={`pf-opt ${otherOn ? "on" : ""}`}>
                      <input
                        type={q.multi ? "checkbox" : "radio"}
                        name={`pc-${p.id}-${i}`}
                        checked={otherOn}
                        onChange={() => set(q.multi ? { ...a, other: otherOn ? null : "" } : { choice: [], other: "" })}
                      />
                      <span className="pf-opt-label">기타 — 직접 입력</span>
                    </label>
                    {otherOn &&
                      (q.secret ? (
                        <SecretField value={a.other ?? ""} multiline={false} onChange={(v) => set({ ...a, other: v })} label={q.question} />
                      ) : (
                        <input className="pf-input" value={a.other ?? ""} placeholder="직접 쓴 답" aria-label="기타 직접 입력" onChange={(e) => set({ ...a, other: e.target.value })} />
                      ))}
                    {otherOn && (
                      <span className={`pf-count ${otherLen > MAX_ANSWER ? "over" : ""}`}>
                        {otherLen}/{MAX_ANSWER}
                      </span>
                    )}
                  </div>
                </fieldset>
              );
            })
          ) : (
            <div className="pf-review">
              <div className="pf-review-h">보낼 답</div>
              <ul className="pc-review">
                {p.questions.map((q, i) => (
                  <li key={i}>
                    <strong>{q.question}</strong> →{" "}
                    {q.secret && picks[i].other
                      ? "●●●●"
                      : [...q.options.filter((_, k) => picks[i].choice.includes(k)).map((o) => o.label), ...(picks[i].other?.trim() ? [`기타: ${picks[i].other!.trim()}`] : [])].join(", ")}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {p.mode && AUTO_MODES.has(p.mode) && <p className="pc-note">이 세션은 {p.mode} 모드라 답한 뒤 이어지는 작업이 추가 확인 없이 실행될 수 있습니다.</p>}
          {p.blocks_terminal && !isAgent && <p className="pc-note">앱의 답을 기다리는 동안 터미널 질문 창이 뜨지 않습니다. 시간이 지나면 터미널 창이 뜹니다.</p>}
          {err && (
            <p className="pf-err" role="alert">
              {err}
            </p>
          )}
          <div className="pf-actions">
            {review ? (
              <>
                <button className="btn primary" disabled={busy || !askReady(picks)} onClick={(e) => !activationBlocked(e.detail, Date.now()) && void act("allow", askPayload(picks))}>
                  보내기
                </button>
                <button className="btn" disabled={busy} onClick={() => setReview(false)}>
                  고치기
                </button>
              </>
            ) : (
              <button
                className="btn primary"
                disabled={busy || !askReady(picks)}
                onClick={(e) => {
                  if (activationBlocked(e.detail, Date.now())) return;
                  const multi = p.questions.length > 1 || p.questions.some((q) => q.multi);
                  if (multi) setReview(true);
                  else void act("allow", askPayload(picks));
                }}
              >
                {p.questions.length > 1 || p.questions.some((q) => q.multi) ? "검토" : "보내기"}
              </button>
            )}
            {terminalBtn}
          </div>
        </>
      )}
    </section>
  );
}

/** 대화 아래(입력창 위) — 이 세션의 대기 카드(오래된 것 먼저) */
/** "항상 허용" 선택지 — Claude Code 가 준 제안 목록 그대로(규칙 글 원문 · 저장 위치 · 경고 · 원문 JSON). 저장·모드 바꾸기·넓은 규칙은 한 번 더 누른다.
 * 앱은 규칙을 짓지 않는다: 보내는 것은 이 목록의 digest 뿐이고, 훅이 자기가 받은 제안 바이트를 그대로 Claude Code 에 돌려준다 */
export function AlwaysOffer({ a, busy, onApply }: { a: PromptAlways; busy: boolean; onApply: (digest: string) => void }) {
  const [confirming, setConfirming] = useState(false);
  return (
    <div className={`pc-always ${a.need === "pc" || a.lines.some((l) => l.broad) ? "wide" : ""}`} data-pc-always={a.need}>
      <div className="pc-always-head">터미널의 "항상 허용" 선택지 — Claude Code 가 제안한 그대로</div>
      <ul className="pc-always-lines">
        {a.lines.map((l, i) => (
          <li key={i} data-dest={l.dest}>
            <span>{l.text}</span>
            {l.items.map((it, k) => (
              <code key={k}>{it}</code>
            ))}
            {l.broad && <span className="pc-always-badge">넓은 규칙</span>}
          </li>
        ))}
      </ul>
      {a.warn.length > 0 && (
        <div className="pc-warn" role="alert">
          <AlertTriangle size={15} />
          <div>{a.warn.join(" · ")}</div>
        </div>
      )}
      <details className="pc-always-raw">
        <summary>제안 원문(JSON)</summary>
        <pre>{a.raw}</pre>
      </details>
      {a.need === "pc" && <p className="pc-note">넓은 선택지({a.pc_why.join(" · ")}) — 폰에서는 범위가 "모두"(기본)인 폰만 고를 수 있습니다.</p>}
      {confirming ? (
        <div className="pf-actions pc-always-confirm" role="group" aria-label="항상 허용 확인">
          <span>
            {a.persist ? "설정 파일에 저장되어 다음 세션에도 적용됩니다. " : ""}
            {a.mode ? `권한 모드가 ${a.mode} 로 바뀝니다. ` : ""}위 목록을 그대로 적용하고 허용할까요?
          </span>
          <button className="btn primary" disabled={busy} onClick={(e) => !activationBlocked(e.detail, Date.now()) && onApply(a.digest)}>
            적용하고 허용
          </button>
          <button className="btn" disabled={busy} onClick={() => setConfirming(false)}>
            취소
          </button>
        </div>
      ) : (
        <div className="pf-actions">
          <button className="btn" disabled={busy} onClick={(e) => !activationBlocked(e.detail, Date.now()) && (a.confirm ? setConfirming(true) : onApply(a.digest))}>
            {alwaysLabel(a)}
          </button>
        </div>
      )}
    </div>
  );
}

/** [허용하고 모드 바꾸기](세션 제어) — 이 요청을 허용하면서 그 세션의 권한 모드를 바꾼다. 실행 중인 세션의 모드를 밖에서 바로 바꾸는 유일한 길
 * (Claude Code 2.1.296 실측). 고르면 바로 적용(한 번 더 묻지 않음) — 전부 허용·묻지 않음은 경고 한 줄 */
export function ModeOffer({ current, busy, onApply }: { current: string | null; busy: boolean; onApply: (mode: string) => void }) {
  const [pick, setPick] = useState("");
  const choice = dialogModes(current).find((m) => m.v === pick);
  return (
    <div className="pc-mode" data-pc-mode="1">
      <div className="pf-actions">
        <select aria-label="허용하고 바꿀 권한 모드" value={pick} disabled={busy} onChange={(e) => setPick(e.target.value)}>
          <option value="">권한 모드 바꾸기…</option>
          {dialogModes(current).map((m) => (
            <option key={m.v} value={m.v}>
              {m.label} ({m.v})
            </option>
          ))}
        </select>
        <button className="btn" disabled={busy || !choice} onClick={(e) => choice && !activationBlocked(e.detail, Date.now()) && onApply(choice.v)}>
          허용하고 모드 바꾸기
        </button>
      </div>
      {choice?.warn && (
        <div className="pc-warn" role="alert">
          <AlertTriangle size={15} />
          <div>{choice.warn}</div>
        </div>
      )}
      <p className="pc-note">지금 {modeLabel(current)} — 이 요청을 허용하고 이 세션의 권한 모드를 바로 바꿉니다(이 세션에만 · 설정 파일에는 남지 않음).</p>
    </div>
  );
}

export function PromptDock({ items, onChanged }: { items: PromptItem[]; onChanged: () => void }) {
  const now = useNow(items.some((p) => p.state === "waiting"));
  if (!items.length) return null;
  return (
    <div className="pc-dock" role="region" aria-label="앱에서 답할 수 있는 요청">
      {items.map((p) => (
        <PromptCard key={`${p.id}-${p.state}`} p={p} now={now} onChanged={onChanged} />
      ))}
    </div>
  );
}

/** 세션 목록 맨 위 — 모든 세션의 대기 요청(오래 기다린 것 먼저 · "대기 N분") */
export function PromptQueue({ items, onOpen }: { items: PromptItem[]; onOpen: (sessionId: string) => void }) {
  const waiting = items.filter((p) => p.state === "waiting");
  const now = useNow(waiting.length > 0, 15_000);
  if (!waiting.length) return null;
  return (
    <div className="pq" role="region" aria-label={`응답 대기 ${waiting.length}`}>
      <div className="pq-head">
        응답 대기 <strong>{waiting.length}</strong>
      </div>
      <ul>
        {waiting.map((p) => {
          const age = now - Date.parse(p.created_at);
          return (
            <li key={p.id}>
              <button className={`pq-row ${age >= LONG_WAIT_MS ? "long" : ""}`} onClick={() => onOpen(p.session_id)} title="그 세션을 열어 답하기">
                {p.kind === "allow" ? <PauseCircle size={13} /> : <CircleHelp size={13} />}
                <span className="pq-name">{p.session_name}</span>
                <span className="pq-what">{p.kind === "allow" ? `허용 · ${p.tool_name ?? "도구"}` : `질문 ${p.questions.length || 1}개`}</span>
                <span className="pq-age">{waitLabel(age)}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
