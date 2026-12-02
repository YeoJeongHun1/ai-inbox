// 턴 카드 — 요청 하나를 결과 · 응답 필요 · 결과 상세 · 원인 · 과정 · 질문 · 이해 · 비용 순서로(결과를 맨 앞에).
// 대화의 결과 말풍선(AiBubble)은 결과 요약 + 응답 필요를 늘 보이고 나머지는 "상세 보기"에, 문서 패널은 전부를 이 조각들로 그린다.
// 규칙은 src/turncard.ts(응답 필요·결정 영역·과정·비용)와 src/digest.ts(결과·원인·과정 나누기와 요약).

import { useLayoutEffect, useRef, useState } from "react";
import { AlertTriangle, Check, ChevronDown, ChevronRight, Circle, CircleHelp, CircleSlash, PauseCircle } from "lucide-react";
import { api, isFinished, phoneReply, quoteLabel, splitQuote, type Turn, type TurnDetail } from "../api";
import { clock, duration, fullTime, modelName, statusView, tildePath, tokens, toolName } from "../format";
import { parsePlan, shortPath } from "../markdown";
import { DiffButton } from "./TurnDiff";
import { plainModel, responseView, summaryBy, withoutTail, type ResponseView, type Summary } from "../digest";
import {
  attentionOf,
  CHAT_CAP,
  chatResultView,
  costParts,
  decisionFor,
  decisionLabel,
  emptyResultText,
  oneLine,
  processItems,
  processSummary,
  resultView,
  SECTION,
  understandingOf,
  type Attention,
  type Decision,
} from "../turncard";
import { AttStrip } from "./Attachments";
import { Markdown } from "./Markdown";
import { quiet } from "../quiet";
import { SubagentRows } from "./SubagentRows";

/** 무엇을 답·선택해야 하는지 한 줄. 모델이 만든 한 줄이면 "모델 요약" 표시를 붙인다(결과 요약과 같게) */
function AskLine({ text, model }: { text: string; model?: string | null | false }) {
  return (
    <p className="tc-ask-line">
      {model === false || model === undefined ? text : plainModel(text)}
      {model !== false && model !== undefined && <span className="tc-sum-by">{model ? `모델 요약 · ${modelName(model)}` : "모델 요약"}</span>}
    </p>
  );
}

/** 응답 필요 — 확정은 진하게, 추정은 점선·흐리게. 물음·선택지는 접지 않고 전부(높이 상한·"더 보기" 없음).
 *  `decision`(문서 패널)이 있으면 물음 줄 대신 결정 영역(물음 + 선택지)을 그대로 — 위쪽에서 바로 고를 내용이 보이게.
 *  `ask` = 모델이 만든 "답할 것" 한 줄(`askModel` = 그 모델 — 출처 표시), 없으면 결정 영역의 묻는 줄 + 선택지 수 */
export function AttentionBadge({ a, decision: given, ask, askModel }: { a: Attention; decision?: Decision | null; ask?: string | null; askModel?: string | null }) {
  // 질문 도구의 물음(확정)이 있으면 그 물음이 먼저 — 응답 글 끝의 결정 영역은 결과 칸에서 본다
  const decision = given && !(a.sure && a.items.length > 0) ? given : null;
  const Icon = a.sure ? (a.label === "권한 승인 대기" ? PauseCircle : CircleHelp) : CircleHelp;
  // 질문 도구의 물음·선택지(확정)가 있으면 그것이 정본 — 응답 글에서 뽑은 한 줄(모델·규칙)은 붙이지 않는다
  const sureItems = a.sure && a.items.length > 0;
  const modelAsk = !sureItems && ask?.trim() ? ask.trim() : null;
  const line = sureItems ? null : (modelAsk ?? (decision ? askSummary(decision, null) : null));
  return (
    <div className={`tc-attn ${a.sure ? "sure" : "guess"}`} title={a.sure ? "세션이 답을 기다립니다" : "응답 끝이 물음으로 끝나 답이 필요해 보입니다(추정)"}>
      <Icon size={14} />
      <div className="tc-attn-main">
        <span className="tc-attn-label">
          {SECTION.attention} · {decision && !a.sure ? decisionLabel(decision, a) : a.label}
          {!a.sure && <span className="tc-guess">추정</span>}
        </span>
        {line && <AskLine text={line} model={modelAsk ? (askModel ?? null) : false} />}
        {decision ? (
          <Markdown className="tc-decision-md">{decision.text}</Markdown>
        ) : a.sure ? (
          // 질문 도구의 물음과 선택지(여러 줄) — 접지 않고 그대로
          a.items.map((q, i) => (
            <Markdown key={i} className="tc-decision-md">
              {q}
            </Markdown>
          ))
        ) : (
          a.items.length > 0 && (
            <ul className="tc-attn-items">
              {a.items.map((q, i) => (
                <li key={i}>{q}</li>
              ))}
            </ul>
          )
        )}
      </div>
    </div>
  );
}

/** 결정 영역의 한 줄 요약 — 모델 요약(무엇을 정해야 하는지)이 있으면 그것, 없으면 묻는 줄 + 선택지 수. 결정 영역이 한 줄뿐이면 되풀이라 없음 */
export function askSummary(d: Decision, modelAsk: string | null | undefined): string | null {
  if (modelAsk?.trim()) return modelAsk.trim();
  if (!d.text.includes("\n")) return null;
  return d.options >= 2 ? `${d.ask} · 선택지 ${d.options}개` : d.ask;
}

/**
 * 결정 영역 — 응답 끝의 물음 + 선택지(+ 바로 앞 근거)를 접지 않고 그대로. 규칙은 `decisionOf`(src/turncard.ts).
 * 대화 말풍선의 결과 요약 바로 아래에 붙는다 — 늘 전부 보인다(높이 상한·안쪽 스크롤 없음). 맨 위에 무엇을 정해야 하는지 한 줄.
 */
export function DecisionBlock({ d, a, ask, askModel }: { d: Decision; a: Attention | null; ask?: string | null; askModel?: string | null }) {
  const line = askSummary(d, ask);
  const fromModel = !!ask?.trim();
  return (
    <section className={`tc-decision ${a?.sure ? "sure" : ""}`} aria-label={`${SECTION.attention} — ${decisionLabel(d, a)}`}>
      <div className="tc-decision-head">
        {a?.sure && a.label === "권한 승인 대기" ? <PauseCircle size={14} /> : <CircleHelp size={14} />}
        <span>
          {SECTION.attention} · {decisionLabel(d, a)}
        </span>
        {!a?.sure && (
          <span className="tc-guess" title="응답 끝의 물음·선택지로 짐작했습니다 — 세션은 쉬고 있을 수 있습니다">
            추정
          </span>
        )}
      </div>
      {line && <AskLine text={line} model={fromModel ? (askModel ?? null) : false} />}
      <Markdown className="tc-decision-md">{d.text}</Markdown>
    </section>
  );
}

/** 요약 한 줄 — 출처(모델·Claude Code)는 작게 */
export function SummaryText({ s, className }: { s: Summary; className?: string }) {
  const by = summaryBy(s, modelName);
  return (
    <p className={`tc-sum ${className ?? ""}`}>
      <span className="tc-sum-text">{s.by === "model" ? plainModel(s.text) : s.text}</span>
      {by && <span className="tc-sum-by">{by}</span>}
    </p>
  );
}

/**
 * ⓐ 결과 요약 — 그래서 결과가 무엇인지. 대화 카드·문서 패널 맨 위.
 * 짧은 응답은 응답 그대로, 요약할 글이 없으면(코드만 있는 응답) 결과 글을 그대로(말풍선은 접는 칸 · 문서는 전부).
 */
export function ResultSummary({ t, v, doc }: { t: Turn; v: ResponseView; doc?: boolean }) {
  const body = t.response_text?.trim() ?? "";
  if (!body) {
    const empty = emptyResultText({ ...t, phone: phoneReply(t.prompt_text) !== null }, !!doc);
    return empty ? <div className="ai-empty">{empty}</div> : null;
  }
  if (v.whole)
    return (
      <div className="ai-body full">
        <Markdown>{body}</Markdown>
      </div>
    );
  if (!v.summary) return <ResultBlock t={t} doc={doc} />;
  return <SummaryText s={v.summary} className="tc-result-sum" />;
}

/**
 * 말풍선 기본 표시(열지 않아도 보이는 것)에서 그릴 것.
 * - 결정 영역: 질문 도구의 물음·선택지(확정)가 위 배지에 있으면 응답 끝의 결정 영역은 따로 그리지 않는다(앰버 칸 두 개 · 같은 이름표)
 * - 결과 요약: 결정 영역이 응답 전부(물음·선택지만 있는 응답)면 같은 글을 되풀이하지 않는다 — 모델 요약은 따로 보인다
 */
export function frontOf(v: ResponseView, decision: Decision | null, attention: Attention | null): { summary: boolean; decision: Decision | null } {
  const d = decision && !(attention?.sure && attention.items.length > 0) ? decision : null;
  return { summary: !d || !!d.before || v.summary?.by === "model", decision: d };
}

/** 결과 상세에 보일 글 — 결정 영역(물음 + 선택지)은 위에 따로 크게 보이니 끝에서 뺀다. 요약과 따로 있을 때만 */
export function resultDetailOf(v: ResponseView, decision: Decision | null): string {
  if (v.whole || !v.summary) return "";
  return withoutTail(v.detail, decision?.text);
}

/**
 * 상세 — 결과 상세 · 원인(요약 → 상세) · 과정(요약 → 상세 · 도구 기록). 원인은 응답이 밝혔을 때만(빈 칸 없음).
 * 대화 말풍선의 "상세 보기"와 문서 패널이 같이 쓴다. 말풍선은 결과 상세를 상한 길이까지(전체는 문서로).
 */
export function DetailSections({ t, v, decision, detail, doc }: { t: Turn; v: ResponseView; decision: Decision | null; detail?: TurnDetail | null; doc?: boolean }) {
  const rd = resultDetailOf(v, decision);
  const shown = !doc && rd.length > CHAT_CAP ? rd.slice(0, CHAT_CAP) + "\n\n…(전체는 문서로 보기)" : rd;
  return (
    <>
      {shown && (
        <section className="tc-part" aria-label="결과 상세">
          <div className="tc-part-h">{SECTION.result} 상세</div>
          <div className="ai-body full">
            <Markdown>{shown}</Markdown>
          </div>
        </section>
      )}
      {v.cause && (
        <section className="tc-part" aria-label={SECTION.cause}>
          <div className="tc-part-h">{SECTION.cause}</div>
          <SummaryText s={v.cause.summary} />
          {v.cause.detail && (
            <div className="tc-part-detail">
              <div className="tc-sub-h">상세</div>
              <Markdown>{v.cause.detail}</Markdown>
            </div>
          )}
        </section>
      )}
      <section className="tc-part" aria-label={SECTION.process}>
        <div className="tc-part-h">{SECTION.process}</div>
        {v.process && <SummaryText s={v.process.summary} />}
        {v.process?.detail && (
          <div className="tc-part-detail">
            <div className="tc-sub-h">상세</div>
            <Markdown>{v.process.detail}</Markdown>
          </div>
        )}
        {(isFinished(t.status) || t.tool_calls > 0 || !!detail) && <ProcessBlock t={t} detail={detail} label="도구 기록" />}
      </section>
    </>
  );
}

/** 응답 원문 — 나눈 칸이 틀려도 원래 글을 그대로 볼 수 있게(원문이 정본). 기본 접힘 */
export function RawResponse({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="tc-raw">
      <button className="more" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? "응답 원문 접기" : "응답 원문 보기"}
      </button>
      {open && (
        <div className="ai-body full tc-raw-body">
          <Markdown>{text}</Markdown>
        </div>
      )}
    </div>
  );
}

/** 원문을 따로 보여 줄까 — 칸을 나눴거나 결정 영역을 결과 상세에서 뺐을 때(그 밖엔 결과 상세가 곧 원문) */
export function rawNeeded(v: ResponseView, decision: Decision | null): boolean {
  return v.sectioned || (!!decision && !v.whole && !!v.summary && resultDetailOf(v, decision) !== v.detail.trimEnd());
}

/** 2. 이해 — 한 줄. 착수 멘트·응답 되풀이면 그리지 않는다 */
export function UnderstandingLine({ t }: { t: Pick<Turn, "understanding" | "response_text"> }) {
  const u = understandingOf(t.understanding, t.response_text);
  if (!u) return null;
  return (
    <div className="tc-under" title={u}>
      <span className="tc-label">{SECTION.understanding}</span>
      <span className="tc-under-text">{oneLine(u)}</span>
    </div>
  );
}

/** 칸을 넘칠 때만 아래를 흐리게 — 넘침 여부를 `onOver` 로 알려 "더 보기"를 띄우게 한다 */
function Clamp({ children, onOver }: { children: React.ReactNode; onOver: (over: boolean) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [over, setOver] = useState(false);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const check = () => {
      const o = el.scrollHeight > el.clientHeight + 2;
      setOver(o);
      onOver(o);
    };
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    // 칸은 높이 상한에 걸려 크기가 그대로라, 안의 글이 나중에 자라도(코드 강조·글꼴·이어지는 응답) 칸만 보면 모른다 — 안쪽도 본다
    for (const c of Array.from(el.children)) ro.observe(c);
    return () => ro.disconnect();
  }, [children, onOver]);
  return (
    <div ref={ref} className={`ai-body ${over ? "over" : ""}`}>
      {children}
    </div>
  );
}

/**
 * 3. 결과 — 요약 한 줄 + 본문. 규칙은 `resultView`·`chatResultView`(src/turncard.ts).
 * 대화 말풍선: 첫 단락을 높이 상한 칸에, 단락이 더 있거나 칸을 넘치면 "더 보기"(펼치면 상한 길이까지 — 전체는 문서로).
 *   응답 끝이 사용자에게 고르게·답하게 하면(`decision`) 그 결정 영역은 접는 칸 밖에서 늘 전부 보이고, 앞 본문만 접는다.
 * 문서 패널(`doc`): 자르지 않고 전부.
 */
export function ResultBlock({ t, doc, decision, attention }: { t: Turn; doc?: boolean; decision?: Decision | null; attention?: Attention | null }) {
  const [open, setOpen] = useState(false);
  const [over, setOver] = useState(false);
  const body = t.response_text?.trim() ?? "";
  const d = doc ? null : (decision ?? null);
  const v = doc ? { ...resultView(body, { doc, open, overflow: over }), decision: null } : chatResultView(body, d, { open, overflow: over });
  const empty = body ? null : emptyResultText({ ...t, phone: phoneReply(t.prompt_text) !== null }, !!doc);
  return (
    <>
      {t.summary && <p className="ai-summary">{t.summary}</p>}
      {body ? (
        v.text &&
        (v.clamp ? (
          <Clamp onOver={setOver}>
            <Markdown>{v.text}</Markdown>
          </Clamp>
        ) : (
          <div className="ai-body full">
            <Markdown>{v.text}</Markdown>
          </div>
        ))
      ) : (
        empty && <div className="ai-empty">{empty}</div>
      )}
      {body && v.toggle && (
        <button className="more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? "접기" : d ? "앞 내용 더 보기" : "더 보기"}
        </button>
      )}
      {d && <DecisionBlock d={d} a={attention ?? null} />}
    </>
  );
}

/** 과정의 도구 기록 — 기본 접힘 + 요약 한 줄. 오류·중단은 접혀 있어도 배지. 상세가 없으면 펼칠 때 불러온다 */
export function ProcessBlock({ t, detail: given, startOpen, label = SECTION.process }: { t: Turn; detail?: TurnDetail | null; startOpen?: boolean; label?: string }) {
  const [open, setOpen] = useState(!!startOpen);
  const [loaded, setLoaded] = useState<TurnDetail | null>(null);
  const detail = given ?? loaded;
  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next && !detail) api.getTurn(t.id).then(setLoaded).catch(quiet("요청 상세"));
  };
  const summary = processSummary(
    {
      toolCalls: t.tool_calls,
      tools: detail?.tools,
      files: detail ? detail.files.length : t.files_changed,
      subagents: detail ? detail.subagents.length : t.subagent_count,
      errors: 0, // 오류는 배지로 따로
    },
    toolName,
  );
  const interrupted = t.status === "interrupted";
  return (
    <div className={`tc-proc ${open ? "open" : ""}`}>
      <button className="tc-proc-head" onClick={toggle} aria-expanded={open} title={open ? "과정 접기" : "과정 펼치기"}>
        {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        <span className="tc-label">{label}</span>
        <span className="tc-proc-sum">{summary}</span>
        {t.error_count > 0 && (
          <span className="tc-badge err">
            <AlertTriangle size={11} /> 오류 {t.error_count}
          </span>
        )}
        {interrupted && (
          <span className="tc-badge">
            <CircleSlash size={11} /> 중단
          </span>
        )}
      </button>
      {open && (detail ? <ProcessBody d={detail} /> : <div className="tc-proc-body tc-dim">불러오는 중…</div>)}
    </div>
  );
}

function ProcessBody({ d }: { d: TurnDetail }) {
  const t = d.turn;
  const plan = parsePlan(t.plan_json);
  const items = processItems(d.steps, t.response_text, understandingOf(t.understanding, t.response_text));
  const [allTexts, setAllTexts] = useState<Set<number>>(new Set());
  return (
    <div className="tc-proc-body">
      {plan.length > 0 && (
        <div className="tc-sub">
          <div className="tc-sub-h">계획</div>
          <ul className="tc-list">
            {plan.map((p, i) => (
              <li key={i} className={p.status === "completed" ? "tc-done" : ""}>
                {p.status === "completed" ? <Check size={11} /> : <Circle size={9} />}
                {p.text}
              </li>
            ))}
          </ul>
        </div>
      )}
      {d.files.length > 0 && (
        <div className="tc-sub">
          <div className="tc-sub-h">
            바뀐 파일 {d.files.length}
            {/* 요청별 변경 보기(기록 기준 diff) */}
            <DiffButton turnId={t.id} />
          </div>
          <ul className="tc-list mono">
            {d.files.map(([p, n]) => (
              <li key={p}>
                {shortPath(p, t.cwd)}
                {n > 1 && <span className="tc-dim"> ({n}번 수정)</span>}
              </li>
            ))}
          </ul>
        </div>
      )}
      <SubagentRows subs={d.subagents} turnEndedAt={t.ended_at} dur={duration} followups={t.followups ?? 0} />
      {items.length > 0 && (
        <div className="tc-sub">
          <div className="tc-sub-h">시간순</div>
          <ol className="tc-steps">
            {items.map((it, i) => (
              <li key={i} className={it.kind === "error" ? "tc-warn err" : it.kind === "interrupt" ? "tc-warn" : ""}>
                <time>{clock(it.at)}</time>
                {it.kind === "tools" ? (
                  <span className="tc-step-text">
                    <code>{toolName(it.name)}</code>
                    {it.count > 1 && <b> ×{it.count}</b>}{" "}
                    {it.count === 1 ? (
                      it.texts[0] ?? ""
                    ) : (
                      <>
                        {(allTexts.has(i) ? it.texts : it.texts.slice(0, 3)).map((x, k) => (
                          <span key={k} className="tc-step-sub">
                            {x}
                          </span>
                        ))}
                        {it.texts.length > 3 && !allTexts.has(i) && (
                          <button className="more" onClick={() => setAllTexts(new Set(allTexts).add(i))}>
                            외 {it.texts.length - 3}개
                          </button>
                        )}
                      </>
                    )}
                  </span>
                ) : (
                  <span className="tc-step-text">{stepText(it.kind, it.name, it.text)}</span>
                )}
              </li>
            ))}
          </ol>
        </div>
      )}
      {!plan.length && !d.files.length && !d.subagents.length && !items.length && <div className="tc-dim">기록된 과정이 없습니다.</div>}
    </div>
  );
}

function stepText(kind: string, name: string | null, text: string): string {
  switch (kind) {
    case "task":
      return `백그라운드 알림 — ${text}`;
    case "ask":
      return `${name ? `${name} 이 보냄` : "작업 중에 받은 말"} — ${oneLine(text, 400)}`;
    case "summary":
      return `요약 — ${text}`;
    case "error":
      return `오류 — ${text}`;
    case "interrupt":
      return "사용자가 중단함";
    case "compact":
      return "대화 압축";
    default:
      return text.length > 600 ? text.slice(0, 600) + "…" : text;
  }
}

/** 6. 비용 — 모델 · 토큰(입력/출력, 캐시 따로) · 작업 시간 · 도구 호출 수. 달러 없음 */
export function CostLine({ t }: { t: Turn }) {
  const parts = costParts(t, { model: modelName, tokens, duration });
  return (
    <span className="tc-cost" title={SECTION.cost}>
      {parts.map((p, i) => (
        <span key={i}>{p}</span>
      ))}
    </span>
  );
}

/** 문서 패널의 카드 — 결과(요약) · 응답 필요 · 결과 상세 · 원인 · 과정 · 질문 · 이해 · 비용. 마크다운 복사·저장·폰 문서와 같은 순서 */
export function TurnCard({ detail, onOpenImages }: { detail: TurnDetail; onOpenImages: (ids: string[], index: number) => void }) {
  const t = detail.turn;
  const s = detail.session;
  const st = statusView(t.status, t.needs_input, t.pending_bg);
  const att = attentionOf(t, detail.steps);
  // 결정 영역(응답 끝의 물음 + 선택지)은 결과 요약 바로 아래 응답 필요 칸에 그대로 — 끝까지 내려가지 않고 고를 내용이 보이게
  const decision = decisionFor(t);
  const attn: Attention | null = att ?? (decision ? { sure: false, label: decisionLabel(decision, null), items: [] } : null);
  const v = responseView(t);
  const phone = phoneReply(t.prompt_text);
  const { quote, rest } = splitQuote((phone ? phone.body : t.prompt_text) ?? "");
  const text = rest.trim();
  const long = text.length > 600 || text.split("\n").length > 12;
  const [moreQ, setMoreQ] = useState(false);
  const branch = s.git_branch && s.git_branch !== "HEAD" ? s.git_branch : null;
  const origin =
    t.origin === "peer"
      ? `다른 세션 ${t.peer_name ?? "?"} 이 보냄`
      : t.origin === "inbox"
        ? "Conoti AI 앱에서 보냄"
        : t.origin === "sched"
          ? "Conoti AI 예약 전송"
          : t.origin === "image"
            ? "Conoti AI 이미지 위임 결과(앱이 자동 전달)"
          : t.origin === "task"
            ? "Conoti AI 작업 위임 결과(앱이 자동 전달)"
          : phone
            ? `폰(코노티)에서 보낸 답${phone.title ? ` — 원래 요청: ${phone.title}` : ""}`
            : null;
  const ask = t.digest?.ask?.trim() || null;

  return (
    <article className={`tc-doc tone-${st.tone}`}>
      <header className="tc-doc-head">
        <div className="tc-doc-where">{[s.name, s.project_name, branch].filter(Boolean).join(" · ")}</div>
        <div className="tc-doc-meta">
          <span className="ai-status">{st.label}</span>
          <span>{fullTime(t.prompt_at)}</span>
          <span>{duration(t.duration_ms)}</span>
        </div>
      </header>

      {/* 1. 결과 — 그래서 결과가 무엇인지 먼저 */}
      <section className="tc-sec">
        <div className="tc-label">{SECTION.result}{detail.files.length > 0 && <DiffButton turnId={t.id} />}</div>
        <ResultSummary t={t} v={v} doc />
      </section>

      {/* 2. 응답 필요 — 결과 바로 뒤, 물음·선택지 전부 */}
      {attn && <AttentionBadge a={attn} decision={decision} ask={ask} askModel={t.digest?.model} />}

      {/* 3~5. 결과 상세 · 원인 · 과정 */}
      <DetailSections t={t} v={v} decision={decision} detail={detail} doc />

      {/* 6. 질문 — 보낸 원래 말 */}
      <section className="tc-sec">
        <div className="tc-label">{SECTION.prompt}</div>
        {(origin || t.prompt_source === "mid-turn") && (
          <div className="tc-dim tc-origin">{[origin, t.prompt_source === "mid-turn" ? "앞 요청이 진행되는 중에 보낸 말" : null].filter(Boolean).join(" · ")}</div>
        )}
        {quote && (
          <div className="quote-block">
            <span className="q-label">{quoteLabel(quote)}에 답장</span>
            <span className="q-text">{quote.text}</span>
          </div>
        )}
        {t.slash_command && <code className="slash">{t.slash_command}</code>}
        {text ? (
          <div className={`user-text tc-prompt ${long && !moreQ ? "clamp" : ""}`}>{text}</div>
        ) : (
          !t.slash_command && <div className="tc-dim">{t.atts?.length ? "(이미지만 보냄)" : "(본문 없음)"}</div>
        )}
        {long && (
          <button className="more" onClick={() => setMoreQ(!moreQ)}>
            {moreQ ? "접기" : "더 보기"}
          </button>
        )}
        <AttStrip ids={t.atts ?? []} onOpen={onOpenImages} />
      </section>

      {/* 7. 이해 */}
      {understandingOf(t.understanding, t.response_text) && (
        <section className="tc-sec tc-sec-line">
          <UnderstandingLine t={t} />
        </section>
      )}

      {/* 8. 비용 */}
      <footer className="tc-sec tc-foot">
        <span className="tc-label">{SECTION.cost}</span>
        <CostLine t={t} />
      </footer>
      <div className="tc-where tc-dim">
        {t.ended_at && <span>끝 {fullTime(t.ended_at)}</span>}
        {t.cwd && <span>{tildePath(t.cwd)}</span>}
        <span>
          {s.name} ({s.id})
        </span>
      </div>

      {t.response_text?.trim() && rawNeeded(v, decision) && (
        <section className="tc-sec">
          <RawResponse text={t.response_text.trim()} />
        </section>
      )}

      <section className="tc-sec tc-next">
        <div className="tc-label">이어진 요청</div>
        {detail.next_id ? (
          <>
            <div className="tc-dim">{fullTime(detail.next_at)} · 같은 세션의 다음 요청</div>
            <div className="user-text clamp tc-next-text">{(detail.next_prompt ?? "").trim() || "(본문 없음)"}</div>
          </>
        ) : (
          <div className="tc-dim">{isFinished(t.status) ? "아직 이어진 요청이 없습니다." : "작업이 끝나면 다음 요청이 여기에 이어집니다."}</div>
        )}
      </section>
    </article>
  );
}
