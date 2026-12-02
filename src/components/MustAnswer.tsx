// 반드시 답해야 할 사항 — '!' 표식과 고정 영역.
// - MustMark: 채운 모양 + 글자 '!'(색에만 기대지 않는다) · MustFlag: 대화 카드의 "반드시 답해야 합니다" 줄(또는 닫힌 까닭)
// - MustBand: 대화창 머리 바로 아래(스크롤 밖) 띠 — 수 · 오래된 것부터 순번 · [답하기]
// - MustDock: 입력창 바로 위(스크롤 밖) 고정 칸 — 열린 항목마다 별도 카드(순번 · 대기 시간), 그 안에서 바로 답한다(허용 확인·질문 도구 카드 · 선택지·설문 칸 재사용)
// - MustDecline: [답하지 않겠습니다] → 확인 단계 한 번(사유 한 줄 선택) → Rust `must_decline`
// - MustQueue: 세션 목록 맨 위 — 모든 세션의 열린 항목(보관한 세션 포함)
// 무엇이 열려 있는지는 Rust 가 정한다. 접기·읽음은 여기서 아무것도 지우지 않는다.

import { useEffect, useMemo, useReducer, useState } from "react";
import { ChevronDown, ChevronRight, MessageSquareReply, SquareTerminal } from "lucide-react";
import { api, type MustClosed, type MustItem, type PromptItem, type SentPrompt } from "../api";
import { clock } from "../format";
import {
  activationBlocked,
  bandOf,
  closedLabel,
  DECLINE_NOTE,
  declineChoices,
  declineReducer,
  BAND_ROWS,
  dockReducer,
  dockRows,
  MUST_TEXT,
  reasonPreview,
  reasonTooLong,
  REASON_INPUT_MAX,
  REASON_MAX,
  SHAPE_LABEL,
  shapeOf,
  sidebarSummary,
  textFormOf,
  waitNote,
  whereLabel,
  type DeclineState,
  type MustShape,
} from "../must";
import { waitLabel } from "../prompt";
import { useImeEnter } from "../useImeEnter";
import { Markdown } from "./Markdown";
import { AnswerForm, PromptCard, useNow } from "./PromptCards";

/** '!' 표식 — 채운 모양 안의 글자(스크린 리더엔 "반드시 답해야 함") */
export function MustMark({ size = "md" }: { size?: "sm" | "md" }) {
  return (
    <span className={`must-mark ${size}`} role="img" aria-label="반드시 답해야 함">
      !
    </span>
  );
}

/** 대화 카드의 줄 — 열려 있으면 "! 반드시 답해야 합니다" + 답하기 칸으로, 닫혔으면 그 까닭(누가·언제·사유) */
export function MustFlag({ open, closed, onJump }: { open: MustItem | null; closed: MustClosed | null; onJump?: (key: string) => void }) {
  if (open) {
    return (
      <div className="must-flag" data-must-flag={open.key}>
        <MustMark />
        <strong>{MUST_TEXT}</strong>
        <span className="must-flag-where">{whereLabel(open)}</span>
        <span className="must-flag-hint">— 입력창 위 '!' 칸에서 답하거나 [답하지 않겠습니다]를 고르세요</span>
        {onJump && (
          <button className="more" onClick={() => onJump(open.key)}>
            답하기 칸으로
          </button>
        )}
      </div>
    );
  }
  if (closed) {
    return (
      <p className={`must-closed how-${closed.how}`} data-must-closed={closed.how}>
        {closedLabel(closed, clock)}
      </p>
    );
  }
  return null;
}

/** 대화창 상단 띠 — 스크롤과 상관없이 늘 보인다(머리 바로 아래 · 스크롤 칸 밖). 이 띠 하나만 알림 영역(aria-live)이다 — 카드마다 읽어 주지 않는다.
 * 높이 상한: 줄은 `BAND_ROWS` 개까지, 여러 건이면 [접기]로 머리줄(수 · [답하기])만 남긴다 — 낮은 창에서 대화 칸을 밀어내지 않게 */
export function MustBand({ items, shapes, onAnswer }: { items: MustItem[]; shapes: Record<string, MustShape>; onAnswer: (key: string) => void }) {
  const now = useNow(items.length > 0, 15_000);
  const [folded, setFolded] = useState(false);
  if (!items.length) return null;
  const { count, rows } = bandOf(items, now, shapes);
  const first = rows[0];
  const shown = folded ? [] : rows.slice(0, BAND_ROWS);
  return (
    <div className={`must-band ${folded ? "folded" : ""}`} role="region" aria-label={`반드시 답해야 할 ${count}건`} data-must-band={count}>
      <div className="must-band-head">
        <MustMark />
        {/* 수가 바뀔 때만 읽어 준다(줄 목록·대기 시간은 읽지 않는다) */}
        <span className="must-band-title" aria-live="polite" aria-atomic="true">
          반드시 답해야 할 <strong>{count}</strong>건{count > 1 && <span className="must-dim"> — 오래된 것부터</span>}
        </span>
        {count > 1 && (
          <button className="more must-band-fold" aria-expanded={!folded} onClick={() => setFolded(!folded)} title={folded ? "항목 줄을 펼칩니다" : "머리줄만 남기고 접습니다 — 접어도 표시는 남습니다"}>
            {folded ? `펼치기 (${count})` : "접기"}
          </button>
        )}
        <button className="btn must-btn" onClick={() => onAnswer(first.key)} title="가장 오래 기다린 항목의 답하기 칸으로">
          <MessageSquareReply size={14} /> 답하기
        </button>
      </div>
      {shown.length > 0 && (
        <ol className="must-band-rows">
          {shown.map((r) => (
            <li key={r.key}>
              <button className="must-band-row" onClick={() => onAnswer(r.key)} title="이 항목의 답하기 칸으로">
                <span className="must-n">{r.order}</span>
                <span className="must-kind">{r.label}</span>
                <span className={`must-where ${r.where.startsWith("이전") ? "prev" : ""}`}>{r.where}</span>
                <span className="must-title">{r.title}</span>
                <span className="must-age">{r.sending ? "보냄 · 전달 대기" : r.age}</span>
              </button>
            </li>
          ))}
        </ol>
      )}
      {!folded && rows.length > shown.length && <div className="must-more">외 {rows.length - shown.length}건 — 입력창 위 칸에 차례로 있습니다</div>}
    </div>
  );
}

/** [답하지 않겠습니다] — 누르면 확인 단계(한 번). 세션에 알림(훅: 거부 · 본문: 고정 문구 한 줄) 또는 알리지 않고 닫기 */
export function MustDecline({
  item,
  sessionId,
  digest,
  onDone,
  initial,
}: {
  item: MustItem;
  sessionId: string;
  /** 훅 요청이면 화면에 보인 요청의 digest */
  digest?: string | null;
  onDone: () => void;
  /** 시작 단계(기본: 단추만) — 화면 시험이 확인 단계를 그릴 때 */
  initial?: DeclineState;
}) {
  const [s, dispatch] = useReducer(declineReducer, initial ?? { stage: "idle" });
  // 사유 칸: Enter = 보내기 · Esc = 취소. 한글 조합을 확정하는 Enter 는 보내지 않는다(useImeEnter · 팔레트와 같은 판정).
  // 훅이라 단계 분기 앞에 두고, send 는 아래에서 정의된다(입력칸이 그려진 뒤에만 불린다)
  const reasonKeys = useImeEnter<HTMLInputElement>((e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void send();
    } else if (e.key === "Escape") dispatch({ type: "cancel" });
  });
  const choices = declineChoices(item.kind);
  const hook = item.kind === "allow" || item.kind === "choice";
  if (s.stage === "idle") {
    return (
      <div className="must-decline">
        <button
          className="btn must-decline-btn"
          onClick={() => dispatch({ type: "open", kind: item.kind, live: item.live, replied: item.replied })}
          title="답하지 않기로 하고 이 표시를 닫습니다 — 확인 단계가 한 번 있습니다"
        >
          답하지 않겠습니다
        </button>
      </div>
    );
  }
  const busy = s.stage === "sending";
  const tooLong = reasonTooLong(s.reason);
  // 입력 상한을 넘은 글은 보내지 않으니 미리보기도 만들지 않는다(긴 붙여넣기에 입력칸이 굳지 않게 — reasonPreview)
  const shown = reasonPreview(s.reason);
  const send = async () => {
    if (tooLong) return;
    dispatch({ type: "send" });
    try {
      await api.mustDecline(sessionId, item.key, s.how === "notify", s.reason.trim() || null, digest ?? null);
      onDone();
    } catch (e) {
      dispatch({ type: "failed", err: String(e) });
    }
  };
  return (
    <div className="must-confirm" role="group" aria-label="답하지 않기 확인" data-must-confirm={item.key}>
      <div className="must-confirm-h">
        <MustMark size="sm" /> 이 {hook ? "요청" : "질문"}에 답하지 않겠습니까?
      </div>
      {choices.length > 1 ? (
        <div className="must-confirm-opts" role="radiogroup">
          <label className={`pf-opt ${s.how === "notify" ? "on" : ""}`}>
            <input type="radio" name={`mc-${item.key}`} checked={s.how === "notify"} disabled={busy} onChange={() => dispatch({ type: "how", how: "notify" })} />
            <span className="pf-opt-label">
              세션에 알리기
              <span className="pf-opt-desc">이 결과에 단 답장으로 다음 한 줄을 보냅니다: {DECLINE_NOTE}</span>
              {!item.live && <span className="pf-opt-desc must-warn">세션이 꺼져 있습니다 — 알리면 이 한 줄을 넣으려고 세션을 이어서 실행합니다(세션이 다시 움직입니다).</span>}
              {item.replied && <span className="pf-opt-desc must-warn">이 질문 뒤에 이미 세션에 말을 보냈습니다 — 그 말로 답했다면 이 한 줄은 앞뒤가 맞지 않을 수 있습니다.</span>}
            </span>
          </label>
          <label className={`pf-opt ${s.how === "quiet" ? "on" : ""}`}>
            <input type="radio" name={`mc-${item.key}`} checked={s.how === "quiet"} disabled={busy} onChange={() => dispatch({ type: "how", how: "quiet" })} />
            <span className="pf-opt-label">
              알리지 않고 닫기
              <span className="pf-opt-desc">질문이 아니거나(자동 판정이 틀림) 터미널·입력창에서 이미 답했을 때 — 세션에는 아무것도 보내지 않습니다.</span>
            </span>
          </label>
        </div>
      ) : hook ? (
        <p className="must-note">세션에 거부로 알립니다 — Claude 에게 이 한 줄이 갑니다: {DECLINE_NOTE}</p>
      ) : (
        <p className="must-note">앱에서는 세션에 알릴 수 없습니다 — 터미널 확인 창은 그대로 떠 있습니다. 이 표시만 닫습니다.</p>
      )}
      <label className="must-reason">
        <span>사유(선택 · 한 줄)</span>
        {/* 입력칸은 200자에서 자르지 않는다 — 붙여넣은 값이 경계에서 잘리면 가림을 피했다. 가린 뒤 200자로 자르는 것은 저장할 때(Rust) */}
        <input
          className="pf-input"
          value={s.reason}
          disabled={busy}
          aria-invalid={tooLong || undefined}
          placeholder="예: 다른 세션에서 정함"
          aria-label="답하지 않는 사유(선택)"
          onChange={(e) => dispatch({ type: "reason", reason: e.target.value })}
          {...reasonKeys}
        />
      </label>
      {tooLong ? (
        <p className="pf-err" role="alert">
          사유가 너무 깁니다({REASON_INPUT_MAX.toLocaleString()}자 넘음) — 한 줄로 줄여 주세요.
        </p>
      ) : (
        shown && shown !== s.reason.trim() && <p className="must-note">기록에 남는 사유: {shown}</p>
      )}
      <p className="must-note">사유는 이 앱의 기록에만 남고 세션에는 보내지 않습니다. 민감해 보이는 낱말·키·긴 숫자는 가린 뒤 앞 {REASON_MAX}자만 남깁니다.</p>
      {s.stage === "confirm" && s.err && (
        <p className="pf-err" role="alert">
          {s.err}
        </p>
      )}
      <div className="pf-actions">
        <button className="btn primary must-confirm-btn" disabled={busy || tooLong} onClick={(e) => !activationBlocked(e.detail, Date.now()) && void send()}>
          {busy ? "닫는 중…" : s.how === "notify" ? (hook ? "답하지 않기 — 거부로 알림" : "답하지 않기 — 세션에 알림") : "답하지 않기 — 알리지 않고 닫기"}
        </button>
        <button className="btn" disabled={busy} onClick={() => dispatch({ type: "cancel" })}>
          취소
        </button>
      </div>
    </div>
  );
}

/** 본문 물음 카드 몸통 — 물음(결정 영역 원문) + 선택지·설문 칸(재사용) */
function TextBody({ item, sessionId, sent, onChanged, onShow }: { item: MustItem; sessionId: string; sent: SentPrompt | null; onChanged: () => void; onShow?: (turnId: number) => void }) {
  const { form, decision, free } = useMemo(() => textFormOf(item.response, item.summary), [item.response, item.summary]);
  return (
    <>
      {decision ? (
        <div className="must-q">
          <Markdown className="tc-decision-md">{decision.text}</Markdown>
        </div>
      ) : (
        <p className="must-q plain">{item.summary}</p>
      )}
      {free && <p className="must-note">응답 끝의 물음을 규칙으로 찾은 것이라 질문이 아닐 수 있습니다 — 아니면 [답하지 않겠습니다] › 알리지 않고 닫기.</p>}
      {item.turn_id != null && (
        <AnswerForm key={item.key} t={{ id: item.turn_id }} sessionId={sessionId} form={form} sent={sent} active onSent={onChanged} />
      )}
      {onShow && item.turn_id != null && (
        <button className="more must-show" onClick={() => onShow(item.turn_id!)}>
          대화에서 보기
        </button>
      )}
    </>
  );
}

/**
 * 입력창 바로 위 고정 칸 — 열린 항목마다 별도 카드(오래된 것 먼저 · 순번/전체 · 대기 시간). 접어도 머리줄('!' · 순번)은 남는다.
 * 훅 요청이 끝난 카드(2분 동안 까닭 표시)는 열린 항목 뒤에.
 */
export function MustDock({
  sessionId,
  items,
  closed,
  prompts,
  sentByTurn,
  focus,
  onChanged,
  onShowTurn,
}: {
  sessionId: string;
  items: MustItem[];
  closed: MustClosed[];
  prompts: PromptItem[];
  sentByTurn: Map<number, SentPrompt>;
  /** 띠·목록에서 고른 항목 — 펼쳐 둔다 */
  focus: string | null;
  onChanged: () => void;
  onShowTurn?: (turnId: number) => void;
}) {
  const now = useNow(items.length > 0 || prompts.some((p) => p.state === "waiting"));
  const [ui, dispatch] = useReducer(dockReducer, { collapsed: [] });
  // 띠·목록에서 고른 항목은 접혀 있었어도 펼친다(고른 표시가 사라진 뒤에도 펼친 채로)
  useEffect(() => {
    if (focus) dispatch({ type: "expand", key: focus });
  }, [focus]);
  const rows = dockRows(items, ui);
  const byId = new Map(prompts.map((p) => [p.id, p]));
  const done = prompts.filter((p) => p.state !== "waiting");
  if (!rows.length && !done.length) return null;
  const all = rows.length;
  return (
    <div className="must-dock" role="region" aria-label={all ? `반드시 답해야 할 ${all}건 — 답하기 칸` : "처리된 요청"} data-must-dock={all}>
      {all > 0 && (
        <div className="must-dock-head">
          <MustMark size="sm" />
          <span>
            반드시 답해야 할 <strong>{all}</strong>건{all > 1 && " — 오래된 것부터 차례로"}
          </span>
          {all > 1 && (
            <button className="more" onClick={() => dispatch(ui.collapsed.length ? { type: "expandAll" } : { type: "collapseAll", keys: items.map((i) => i.key) })}>
              {ui.collapsed.length ? "모두 펼치기" : "모두 접기"}
            </button>
          )}
        </div>
      )}
      {rows.map(({ item, order, collapsed }) => {
        const p = item.prompt_id ? byId.get(item.prompt_id) : undefined;
        const text = item.kind === "text" ? textFormOf(item.response, item.summary) : null;
        const shape = shapeOf(item, text?.form, text?.free);
        const age = waitLabel(Math.max(0, now - Date.parse(item.since)));
        return (
          // 카드 칸 자체가 초점 자리(tabindex=-1 · data-must-focus) — 띠·목록·트레이에서 열 때 단추([허용]·[보내기])로 초점을 주지 않는다
          <section
            key={item.key}
            className={`must-card ${collapsed ? "collapsed" : ""} ${focus === item.key ? "focus" : ""}`}
            data-must-key={item.key}
            data-must-focus=""
            tabIndex={-1}
            aria-label={`${order}/${all} ${SHAPE_LABEL[shape]} — ${MUST_TEXT}`}
          >
            <button className="must-card-head" aria-expanded={!collapsed} onClick={() => dispatch({ type: "toggle", key: item.key })} title={collapsed ? "펼치기" : "접기 — 접어도 이 표시는 남습니다"}>
              {collapsed ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
              <MustMark size="sm" />
              <span className="must-n">
                {order}/{all}
              </span>
              <span className="must-kind">{SHAPE_LABEL[shape]}</span>
              <span className={`must-where ${item.latest ? "" : "prev"}`}>{whereLabel(item)}</span>
              {collapsed && <span className="must-title">{item.summary}</span>}
              <span className="must-age">{item.sending ? "보냄 · 전달 대기" : age}</span>
            </button>
            {!collapsed && (
              <div className="must-card-body">
                <p className="must-req">{MUST_TEXT}</p>
                {(item.kind === "allow" || item.kind === "choice") &&
                  (p ? <PromptCard key={`${p.id}-${p.state}`} p={p} now={now} onChanged={onChanged} /> : <p className="must-note">요청 내용을 불러오는 중입니다…</p>)}
                {item.kind === "text" && <TextBody item={item} sessionId={sessionId} sent={item.turn_id != null ? (sentByTurn.get(item.turn_id) ?? null) : null} onChanged={onChanged} onShow={onShowTurn} />}
                {item.kind === "wait" && (
                  <div className="pc-warn soft">
                    <SquareTerminal size={15} />
                    <div>
                      {item.summary} — {waitNote(item)}
                    </div>
                  </div>
                )}
                <MustDecline item={item} sessionId={sessionId} digest={p?.digest ?? null} onDone={onChanged} />
              </div>
            )}
          </section>
        );
      })}
      {done.map((p) => {
        const c = closed.find((x) => x.prompt_id === p.id);
        return (
          <div key={`${p.id}-${p.state}`} className="must-done">
            <PromptCard p={p} now={now} onChanged={onChanged} />
            {c && <p className="must-closed">{closedLabel(c, clock)}</p>}
          </div>
        );
      })}
    </div>
  );
}

/** 세션 목록 맨 위 — 모든 세션의 열린 항목(오래 기다린 것 먼저 · 보관한 세션 포함). 누르면 그 세션의 그 항목으로 */
export function MustQueue({ items, onOpen }: { items: MustItem[]; onOpen: (sessionId: string, key: string) => void }) {
  const now = useNow(items.length > 0, 15_000);
  if (!items.length) return null;
  const sum = sidebarSummary(items);
  const first = sum.sessions[0].first;
  const rows = [...items].sort((a, b) => Date.parse(a.since) - Date.parse(b.since));
  const shown = rows.slice(0, 6);
  return (
    <div className="must-queue" role="region" aria-label={`반드시 답해야 할 ${sum.total}`} data-must-queue={sum.total}>
      <div className="must-queue-head">
        <MustMark size="sm" />
        <span>
          반드시 답해야 할 <strong>{sum.total}</strong>
          {sum.sessions.length > 1 && <span className="must-dim"> · 세션 {sum.sessions.length}개</span>}
        </span>
        <button className="list-bar-btn" onClick={() => onOpen(first.session_id, first.key)} title="가장 오래 기다린 항목으로">
          첫 항목
        </button>
      </div>
      <ul>
        {shown.map((it) => (
          <li key={it.key}>
            <button className="must-queue-row" onClick={() => onOpen(it.session_id, it.key)} title={`${it.session_name} — ${it.summary}`}>
              <MustMark size="sm" />
              <span className="must-queue-name">{it.session_name}</span>
              <span className="must-queue-what">
                {/* 목록엔 응답 원문이 없어 본문 물음의 갈래(선택지·설문·자유 질문)를 가르지 않는다 */}
                {it.kind === "text" ? "본문 물음" : SHAPE_LABEL[shapeOf(it)]}
                {it.archived ? " · 보관됨" : ""} · {it.summary}
              </span>
              <span className="must-age">{waitLabel(Math.max(0, now - Date.parse(it.since)))}</span>
            </button>
          </li>
        ))}
      </ul>
      {rows.length > shown.length && <div className="must-more">외 {rows.length - shown.length}건</div>}
    </div>
  );
}

/** 세션 목록 줄의 '!' 배지(수) — 모양 + 글자 */
export function MustRowBadge({ n }: { n: number }) {
  return (
    <span className="badge must" title={`반드시 답해야 할 ${n}건`} aria-label={`반드시 답해야 할 ${n}건`}>
      ! {n}
    </span>
  );
}
